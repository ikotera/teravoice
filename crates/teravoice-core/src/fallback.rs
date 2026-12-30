//! 主のエンジン（クラウド）が失敗したら、手元に残した音声を予備のエンジンで認識し直す。
//! すでに入れた文字は重ねない: 予備の全文がそろってから、続きに当たる部分だけを足す。
use crate::engine::{Engine, EngineEvent, EngineSession, EventSink};
use crate::stabilizer::Stabilizer;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

pub struct Fallback {
    pub primary: Box<dyn Engine>,
    pub local: Arc<dyn Engine>,
    /// 予備のエンジンの名前（知らせに使う）。
    pub local_name: &'static str,
}

enum Message {
    Audio(Vec<f32>),
    Finish,
    Cancel,
    Primary(EngineEvent),
    Local(EngineEvent),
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

impl Engine for Fallback {
    fn begin(&self, sink: EventSink) -> Box<dyn EngineSession> {
        let (sender, receiver) = channel();
        let events = sender.clone();
        let primary = self.primary.begin(Box::new(move |event| {
            let _ = events.send(Message::Primary(event));
        }));
        let (local, name, events) = (Arc::clone(&self.local), self.local_name, sender.clone());
        std::thread::spawn(move || {
            follow(&receiver, primary, &sink, |reason| {
                sink(EngineEvent::Notice(format!("{reason}. Used {name} instead")));
                let events = events.clone();
                local.begin(Box::new(move |event| {
                    let _ = events.send(Message::Local(event));
                }))
            });
        });
        Box::new(Session(sender))
    }
}

fn follow(
    messages: &Receiver<Message>,
    primary: Box<dyn EngineSession>,
    sink: &EventSink,
    mut begin_local: impl FnMut(&str) -> Box<dyn EngineSession>,
) {
    let mut active = Some(primary); // 話し終わったら None
    let mut on_local = false;
    let mut audio: Vec<f32> = Vec::new();
    let mut sent = String::new(); // 主のエンジンで入れた文字
    let mut local = String::new();
    while let Ok(message) = messages.recv() {
        match message {
            Message::Audio(samples) => {
                if let Some(session) = &mut active {
                    session.push(&samples);
                }
                if !on_local {
                    audio.extend(samples);
                }
            }
            Message::Finish => {
                if let Some(session) = active.take() {
                    session.finish();
                }
            }
            Message::Cancel => {
                if let Some(session) = active.take() {
                    session.cancel();
                }
                return;
            }
            Message::Primary(_) if on_local => {}
            Message::Primary(EngineEvent::Failed(reason)) => {
                on_local = true;
                let mut session = begin_local(&reason);
                session.push(&std::mem::take(&mut audio));
                match active.take() {
                    Some(failed) => {
                        failed.cancel();
                        active = Some(session);
                    }
                    None => session.finish(),
                }
            }
            Message::Primary(EngineEvent::Append(text)) => {
                sent.push_str(&text);
                sink(EngineEvent::Append(text));
            }
            Message::Local(EngineEvent::Append(text)) if !sent.is_empty() => local.push_str(&text),
            Message::Local(EngineEvent::Done) => {
                let mut stabilizer = Stabilizer::new();
                stabilizer.accept(&sent);
                let rest = stabilizer.finish(&local);
                if !rest.is_empty() {
                    sink(EngineEvent::Append(rest));
                }
                return sink(EngineEvent::Done);
            }
            Message::Primary(event) | Message::Local(event) => {
                let ended = matches!(event, EngineEvent::Done | EngineEvent::Failed(_));
                sink(event);
                if ended {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// 決まった数の音声を受け取るごとに、決まったイベントを出す。
    struct Fake(Vec<(usize, EngineEvent)>, Option<EngineEvent>);
    struct FakeSession {
        script: Vec<(usize, EngineEvent)>,
        last: Option<EngineEvent>,
        heard: usize,
        sink: EventSink,
    }
    impl Engine for Fake {
        fn begin(&self, sink: EventSink) -> Box<dyn EngineSession> {
            Box::new(FakeSession { script: self.0.clone(), last: self.1.clone(), heard: 0, sink })
        }
    }
    impl EngineSession for FakeSession {
        fn push(&mut self, samples: &[f32]) {
            self.heard += samples.len();
            while self.script.first().is_some_and(|(at, _)| *at <= self.heard) {
                (self.sink)(self.script.remove(0).1);
            }
        }
        fn finish(self: Box<Self>) {
            self.last.into_iter().for_each(|e| (self.sink)(e));
        }
        fn cancel(self: Box<Self>) {}
    }

    fn append(text: &str) -> EngineEvent {
        EngineEvent::Append(text.into())
    }

    fn run(primary: Fake, local: Fake) -> Vec<EngineEvent> {
        let (out, events) = channel();
        let engine = Fallback { primary: Box::new(primary), local: Arc::new(local), local_name: "Local" };
        let mut session = engine.begin(Box::new(move |e| {
            let _ = out.send(e);
        }));
        for _ in 0..4 {
            session.push(&[0.0; 10]);
            std::thread::sleep(Duration::from_millis(5));
        }
        session.finish();
        events.iter().collect()
    }

    #[test]
    fn a_working_primary_is_used_as_it_is() {
        let primary = Fake(vec![(10, append("今日は"))], Some(EngineEvent::Done));
        assert_eq!(run(primary, Fake(vec![], None)), [append("今日は"), EngineEvent::Done]);
    }

    #[test]
    fn a_failure_before_any_text_streams_the_local_text() {
        let primary = Fake(vec![(20, EngineEvent::Failed("No key".into()))], None);
        // 失敗までの音声もまとめて渡るので、40 まで届く
        let local = Fake(vec![(20, append("今日は")), (40, append("晴れ"))], Some(EngineEvent::Done));
        let notice = EngineEvent::Notice("No key. Used Local instead".into());
        assert_eq!(run(primary, local), [notice, append("今日は"), append("晴れ"), EngineEvent::Done]);
    }

    #[test]
    fn a_failure_midway_adds_only_the_rest() {
        let primary = Fake(vec![(10, append("今日は、")), (20, EngineEvent::Failed("Lost".into()))], None);
        let local = Fake(vec![(30, append("今日は晴れ")), (40, append("です。"))], Some(EngineEvent::Done));
        let notice = EngineEvent::Notice("Lost. Used Local instead".into());
        assert_eq!(run(primary, local), [append("今日は、"), notice, append("晴れです。"), EngineEvent::Done]);
    }

    #[test]
    fn a_failure_after_release_still_recognizes_everything() {
        let primary = Fake(vec![], Some(EngineEvent::Failed("Timeout".into())));
        let local = Fake(vec![(40, append("全部"))], Some(EngineEvent::Done));
        let notice = EngineEvent::Notice("Timeout. Used Local instead".into());
        assert_eq!(run(primary, local), [notice, append("全部"), EngineEvent::Done]);
    }
}
