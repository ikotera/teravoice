//! macOS 標準の音声認識（SpeechAnalyzer）。Swift の補助プロセス（../apple/teravoice-apple.swift）を録音ごとに動かす。
use crate::pcm16;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use teravoice_core::stabilizer::separator;
use teravoice_core::{Engine, EngineEvent, EngineSession, EventSink, Stabilizer};

/// 話し終わってから結果が出そろうまでの上限。
const FINISH_TIMEOUT: Duration = Duration::from_secs(15);
/// 途中結果の末尾で確定させない文字数。書き換えは 697 回中 4 回だけだった（docs/measurements.md §6）。
const HOLD: usize = 1;
const GATHER: Duration = Duration::from_millis(50);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);

pub struct Apple {
    /// 補助プロセスの実行ファイル。
    pub program: PathBuf,
    /// 認識する言語（例: `ja-JP`）。
    pub language: String,
}

enum Message {
    Audio(Vec<f32>),
    Finish,
    Cancel,
    /// 補助プロセスの出力。None は終了。
    Line(Option<String>),
}

struct Session(Sender<Message>);

impl EngineSession for Session {
    fn push(&mut self, samples: &[f32]) {
        let _ = self.0.send(Message::Audio(samples.to_vec()));
    }
    fn finish(self: Box<Self>) {
        let _ = self.0.send(Message::Finish);
    }
    fn cancel(self: Box<Self>) {
        let _ = self.0.send(Message::Cancel);
    }
}

struct Helper(Child);

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Engine for Apple {
    fn begin(&self, sink: EventSink) -> Box<dyn EngineSession> {
        let (sender, receiver) = channel();
        let mut command = Command::new(&self.program);
        command.arg(&self.language).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        match command.spawn() {
            Ok(mut child) => {
                let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
                let lines = sender.clone();
                std::thread::spawn(move || {
                    for line in stdout.into_iter().flat_map(|s| BufReader::new(s).lines()).map_while(Result::ok) {
                        let _ = lines.send(Message::Line(Some(line)));
                    }
                    let _ = lines.send(Message::Line(None));
                });
                std::thread::spawn(move || {
                    let _helper = Helper(child);
                    if let Some(event) = follow(&receiver, stdin, &sink) {
                        sink(event);
                    }
                });
            }
            Err(e) => sink(EngineEvent::Failed(format!("could not start macOS speech recognition: {e}"))),
        }
        Box::new(Session(sender))
    }
}

/// 音声を送り、結果を確定した続きに直して送る。戻り値は最後に送るイベント（取り消しなら None）。
fn follow(messages: &Receiver<Message>, mut input: Option<impl Write>, sink: &EventSink) -> Option<EngineEvent> {
    let mut stabilizer = Stabilizer::with_hold(HOLD);
    let mut last = String::new();
    // 途中結果は 1 文字ずつ増えながら続けて届くので、少しためてから送る
    let mut waiting = String::new();
    let mut flush_at: Option<Instant> = None;
    let mut patience = FINISH_TIMEOUT;
    let mut finished: Option<Instant> = None;
    let outcome = loop {
        let deadline = [flush_at, finished.map(|at| at + patience)].into_iter().flatten().min();
        let message = match deadline {
            None => messages.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(at) => messages.recv_timeout(at.saturating_duration_since(Instant::now())),
        };
        let mut write = |bytes: &[u8]| {
            // 書けないのは補助プロセスが終わったとき。理由は Line で届く
            input.as_mut().map(|i| i.write_all(bytes).and_then(|()| i.flush()))
        };
        let mut added = String::new();
        match message {
            Ok(Message::Audio(samples)) if finished.is_none() && !samples.is_empty() => {
                let pcm = pcm16(&samples);
                write(&(pcm.len() as u32).to_le_bytes());
                write(&pcm);
            }
            Ok(Message::Audio(_)) => {}
            Ok(Message::Finish) => {
                write(&0_u32.to_le_bytes());
                finished = Some(Instant::now());
            }
            Ok(Message::Cancel) | Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) => {
                if finished.is_some_and(|at| at.elapsed() >= patience) {
                    break EngineEvent::Failed("macOS speech recognition did not answer in time".into());
                }
            }
            Ok(Message::Line(None)) => {
                break EngineEvent::Failed("macOS speech recognition stopped unexpectedly".into());
            }
            Ok(Message::Line(Some(line))) => {
                let Ok(answer) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                let text = tidy(answer["text"].as_str().unwrap_or_default());
                match answer["type"].as_str() {
                    Some("partial") => added = stabilizer.update(&text),
                    Some("final") => added = stabilizer.split(&text),
                    Some("installing") => {
                        patience = INSTALL_TIMEOUT;
                        sink(EngineEvent::Notice("Preparing the macOS speech model…".into()));
                    }
                    Some("ready") => patience = FINISH_TIMEOUT,
                    Some("end") => break EngineEvent::Done,
                    Some("error") => break EngineEvent::Failed(text),
                    _ => {}
                }
            }
        }
        if !added.is_empty() {
            waiting.push_str(separator(&last, &added));
            waiting.push_str(&added);
            last = added;
            flush_at.get_or_insert_with(|| Instant::now() + GATHER);
        }
        if flush_at.is_some_and(|at| Instant::now() >= at) {
            flush_at = None;
            sink(EngineEvent::Append(std::mem::take(&mut waiting)));
        }
    };
    if !waiting.is_empty() {
        sink(EngineEvent::Append(waiting));
    }
    Some(outcome)
}

/// 日本語の文字の隣に入る空白を除く（「午後 3時」→「午後3時」）。
fn tidy(text: &str) -> String {
    let chars: Vec<char> = text.trim().chars().collect();
    let japanese = |c: Option<&char>| c.is_some_and(|c| matches!(*c as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x323AF));
    (0..chars.len())
        .filter(|&i| chars[i] != ' ' || !(japanese(chars.get(i.wrapping_sub(1))) || japanese(chars.get(i + 1))))
        .map(|i| chars[i])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(messages: Vec<Message>) -> (Option<EngineEvent>, Vec<EngineEvent>, Vec<u8>) {
        let (sender, receiver) = channel();
        let (out, events) = channel();
        messages.into_iter().for_each(|m| sender.send(m).expect("受け手がいる"));
        let sink: EventSink = Box::new(move |e| {
            let _ = out.send(e);
        });
        let mut written = Vec::new();
        let last = follow(&receiver, Some(&mut written), &sink);
        drop(sink);
        (last, events.iter().collect(), written)
    }
    fn line(json: &str) -> Message {
        Message::Line(Some(json.into()))
    }

    #[test]
    fn partial_results_are_appended_and_never_rewritten() {
        let (last, events, written) = run(vec![
            Message::Audio(vec![0.5, -1.0]),
            line(r#"{"type":"ready"}"#),
            line(r#"{"type":"partial","text":"明日の会議は午後 3"}"#),
            line(r#"{"type":"partial","text":"明日の会議は午後 3時から"}"#),
            Message::Finish,
            line(r#"{"type":"final","text":"明日の会議は午後 3時からです。"}"#),
            line(r#"{"type":"final","text":"よろしく。"}"#),
            line(r#"{"type":"end"}"#),
        ]);
        assert_eq!(last, Some(EngineEvent::Done));
        let text: String =
            events.iter().map(|e| if let EngineEvent::Append(t) = e { t.as_str() } else { panic!("{e:?}") }).collect();
        assert_eq!(text, "明日の会議は午後3時からです。よろしく。");
        assert_eq!(written, [4, 0, 0, 0, 0, 64, 0, 128, 0, 0, 0, 0]);
    }

    #[test]
    fn errors_and_cancel_end_the_recording() {
        let failed = |t: &str| Some(EngineEvent::Failed(t.into()));
        assert_eq!(run(vec![line(r#"{"type":"error","text":"no"}"#)]).0, failed("no"));
        assert_eq!(run(vec![Message::Line(None)]).0, failed("macOS speech recognition stopped unexpectedly"));
        assert_eq!(run(vec![Message::Cancel]).0, None);
    }

    #[test]
    fn spaces_stay_only_between_words() {
        assert_eq!(tidy(" 午後 3時に open the door して "), "午後3時にopen the doorして");
    }
}
