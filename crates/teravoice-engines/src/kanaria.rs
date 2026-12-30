//! Kanaria v1.0。録音の先頭から繰り返し認識し直し、変わらなくなった部分から確定する（PLAN §4.2）。
//!
//! Metal（GPU）は速いが、実行ファイルが新しくなった直後の 1 回だけ起動に 10〜30 秒かかる（docs/measurements.md）。
//! 待たせないよう、すぐに用意できなければ CPU で始め、GPU の準備ができたら乗り換える。
use crate::worker::{Device, MODEL, Worker, command};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use teravoice_core::audio::{RATE, cut_point, is_voiced};
use teravoice_core::stabilizer::separator;
use teravoice_core::{Engine, EngineEvent, EngineSession, EventSink, Stabilizer};

/// GPU の用意をこれだけ待ってから CPU を立ち上げる。
const GPU_PATIENCE: Duration = Duration::from_millis(1500);
const GPU_TIMEOUT: Duration = Duration::from_secs(180);
const CPU_TIMEOUT: Duration = Duration::from_secs(20);
/// 認識し直す間隔。
const INTERVAL: Duration = Duration::from_millis(300);

pub struct Options {
    /// speech.cpp の実行ファイル。
    pub program: PathBuf,
    pub min_level_db: f32,
}

pub struct Kanaria {
    options: Options,
    pool: Arc<Mutex<Pool>>,
    model: Arc<Mutex<Option<PathBuf>>>,
}

/// モデルが無いときの失敗の理由。
pub const NO_MODEL: &str = "the Kanaria model is not downloaded yet";

/// speech.cpp への問い合わせに 0.3 秒ほどかかるので、場所は 1 回だけ聞いて覚えておく。
fn has_model(model: &Mutex<Option<PathBuf>>, program: &Path) -> bool {
    let mut model = model.lock().unwrap_or_else(PoisonError::into_inner);
    if model.is_none() {
        *model = locate(program);
    }
    model.as_ref().is_some_and(|path| path.exists())
}

/// 取得済みのモデルの場所を speech.cpp に聞く。
fn locate(program: &Path) -> Option<PathBuf> {
    let output = command(program).args(["models", "--json"]).output().ok()?;
    model_path(&serde_json::from_slice(&output.stdout).ok()?)
}

fn model_path(list: &serde_json::Value) -> Option<PathBuf> {
    let model = list["models"].as_array()?.iter().find(|m| m["name"] == MODEL)?;
    let file = model["files"].as_array()?.iter().find(|f| f["type"] == model["type"])?;
    Some(Path::new(list["directory"].as_str()?).join(file["path"].as_str()?))
}

struct Pool {
    program: PathBuf,
    gpu: Option<Worker>,
    cpu: Option<Worker>,
    starting: Option<Receiver<Result<Worker, String>>>,
    gpu_failed: bool,
    last_used: Instant,
}

impl Kanaria {
    pub fn new(options: Options) -> Self {
        let pool = Pool {
            program: options.program.clone(),
            gpu: None,
            cpu: None,
            starting: None,
            gpu_failed: false,
            last_used: Instant::now(),
        };
        Self { options, pool: Arc::new(Mutex::new(pool)), model: Arc::default() }
    }

    /// モデルのファイルが手元にあるか。
    pub fn has_model(&self) -> bool {
        has_model(&self.model, &self.options.program)
    }

    /// 確認用: いま動いている装置。
    pub fn device(&self) -> Option<&'static str> {
        let pool = lock(&self.pool);
        if pool.gpu.is_some() { Some("gpu") } else { pool.cpu.as_ref().map(|_| "cpu") }
    }
}

fn lock(pool: &Mutex<Pool>) -> MutexGuard<'_, Pool> {
    pool.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Pool {
    fn start_gpu(&mut self) {
        if self.gpu.is_none() && self.starting.is_none() && !self.gpu_failed {
            let (sender, receiver) = channel();
            let program = self.program.clone();
            std::thread::spawn(move || {
                // 受け手がいなければ、送れなかった Worker はここで破棄されて終わる
                let _ = sender.send(Worker::start(&program, Device::Gpu, GPU_TIMEOUT));
            });
            self.starting = Some(receiver);
        }
    }

    fn check_gpu(&mut self, wait: Duration) {
        let Some(starting) = &self.starting else { return };
        let result = if wait.is_zero() {
            match starting.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("the engine did not start".into()),
            }
        } else {
            match starting.recv_timeout(wait) {
                Ok(result) => result,
                Err(_) => return,
            }
        };
        self.starting = None;
        match result {
            Ok(worker) => {
                self.gpu = Some(worker);
                self.cpu = None;
            }
            Err(_) => self.gpu_failed = true, // 以後は CPU で動かす（降ろすときに戻す）
        }
    }

    fn worker(&mut self) -> Result<&mut Worker, String> {
        if self.gpu.as_mut().is_some_and(|w| !w.alive()) {
            self.gpu = None;
        }
        if self.cpu.as_mut().is_some_and(|w| !w.alive()) {
            self.cpu = None;
        }
        self.start_gpu();
        self.check_gpu(if self.cpu.is_some() { Duration::ZERO } else { GPU_PATIENCE });
        if self.gpu.is_none() && self.cpu.is_none() {
            self.cpu = Some(Worker::start(&self.program, Device::Cpu, CPU_TIMEOUT)?);
        }
        self.gpu.as_mut().or(self.cpu.as_mut()).ok_or_else(|| "the Kanaria engine is not running".into())
    }

    fn recognize(&mut self, samples: &[f32]) -> Result<String, String> {
        let result = self.worker().and_then(|w| w.recognize(samples));
        let result = match result {
            Ok(text) => Ok(text),
            Err(_) => {
                // 子プロセスが落ちた・固まった。立ち上げ直して 1 回だけやり直す（音声は手元にある）
                self.gpu = None;
                self.cpu = None;
                self.worker().and_then(|w| w.recognize(samples))
            }
        };
        self.last_used = Instant::now();
        result
    }

    fn unload(&mut self) {
        self.gpu = None;
        self.cpu = None;
        self.starting = None;
        self.gpu_failed = false;
    }
}

impl Engine for Kanaria {
    fn begin(&self, sink: EventSink) -> Box<dyn EngineSession> {
        let (sender, receiver) = channel();
        let (pool, model) = (Arc::clone(&self.pool), Arc::clone(&self.model));
        let program = self.options.program.clone();
        let min_level_db = self.options.min_level_db;
        std::thread::spawn(move || {
            if !has_model(&model, &program) {
                return sink(EngineEvent::Failed(NO_MODEL.into()));
            }
            // 話し始めるのを待たずに、読み込みだけ先に始める
            let mut guard = lock(&pool);
            guard.last_used = Instant::now();
            guard.start_gpu();
            drop(guard);
            let recognize = |samples: &[f32]| lock(&pool).recognize(samples);
            match listen(&receiver, &sink, min_level_db, recognize) {
                Outcome::Cancelled => {}
                Outcome::Done => sink(EngineEvent::Done),
                Outcome::Failed(reason) => sink(EngineEvent::Failed(reason)),
            }
        });
        Box::new(Session { sender })
    }

    /// モデルを（無ければ）取得し、GPU の初回の準備を済ませて、メモリから降ろす。
    fn prepare(&self) -> Result<(), String> {
        let output = command(&self.options.program)
            .args(["pull", MODEL])
            .output()
            .map_err(|e| format!("could not start the Kanaria engine: {e}"))?;
        if !output.status.success() {
            return Err("the Kanaria model could not be downloaded".into());
        }
        // 準備の間に録音が始まっても待たせないよう、共有の Pool とは別に動かす
        let mut worker = Worker::start(&self.options.program, Device::Gpu, GPU_TIMEOUT)?;
        worker.recognize(&vec![0.0; RATE]).map(drop)
    }

    fn release_if_idle(&self, idle: Duration) -> bool {
        // 認識の最中なら待たない
        let Ok(mut pool) = self.pool.try_lock() else { return false };
        let loaded = pool.gpu.is_some() || pool.cpu.is_some() || pool.starting.is_some();
        if !loaded || pool.last_used.elapsed() < idle {
            return false;
        }
        pool.unload();
        true
    }

    fn shutdown(&self) {
        lock(&self.pool).unload();
    }
}

enum Message {
    Audio(Vec<f32>),
    Finish,
    Cancel,
}

struct Session {
    sender: Sender<Message>,
}

impl EngineSession for Session {
    fn push(&mut self, samples: &[f32]) {
        let _ = self.sender.send(Message::Audio(samples.to_vec()));
    }
    fn finish(self: Box<Self>) {
        let _ = self.sender.send(Message::Finish);
    }
    fn cancel(self: Box<Self>) {
        let _ = self.sender.send(Message::Cancel);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Done,
    Cancelled,
    Failed(String),
}

/// 1 回の録音の認識。音声がたまるたびに今の区間を先頭から認識し直し、確定した続きを送る。
fn listen(
    messages: &Receiver<Message>,
    sink: &EventSink,
    min_level_db: f32,
    mut recognize: impl FnMut(&[f32]) -> Result<String, String>,
) -> Outcome {
    let mut audio: Vec<f32> = Vec::new();
    let mut read = 0; // 前回の認識に使った長さ
    let mut spent = Duration::ZERO;
    let mut stabilizer = Stabilizer::new();
    let mut last = String::new(); // 直前に送った文字
    let mut send = |text: String| {
        if !text.is_empty() {
            let text = format!("{}{text}", separator(&last, &text));
            last.clone_from(&text);
            sink(EngineEvent::Append(text));
        }
    };
    loop {
        // 届いている分を全部受け取ってから認識する（遅れをためない）
        let mut finishing = false;
        let mut next = messages.recv().ok();
        loop {
            match next {
                Some(Message::Audio(samples)) => audio.extend(samples),
                Some(Message::Finish) => finishing = true,
                Some(Message::Cancel) | None => return Outcome::Cancelled,
            }
            match messages.try_recv() {
                Ok(message) => next = Some(message),
                Err(_) => break,
            }
        }
        while let Some(cut) = cut_point(&audio) {
            if is_voiced(&audio[..cut], min_level_db) {
                match recognize(&audio[..cut]) {
                    Ok(text) => send(stabilizer.split(&text)),
                    Err(reason) => return Outcome::Failed(reason),
                }
            }
            audio.drain(..cut);
            read = 0;
        }
        if finishing {
            if is_voiced(&audio, min_level_db) {
                match recognize(&audio) {
                    Ok(text) => send(stabilizer.finish(&text)),
                    Err(reason) => return Outcome::Failed(reason),
                }
            }
            return Outcome::Done;
        }
        // 認識に時間がかかるときは間隔を延ばし、計算資源を使い続けないようにする
        let interval = INTERVAL.max(spent * 2);
        if audio.len() - read < (interval.as_secs_f32() * RATE as f32) as usize || !is_voiced(&audio, min_level_db) {
            continue;
        }
        let started = Instant::now();
        match recognize(&audio) {
            Ok(text) => send(stabilizer.update(&text)),
            Err(reason) => return Outcome::Failed(reason),
        }
        spent = started.elapsed();
        read = audio.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech(seconds: f32) -> Vec<f32> {
        let mut audio = vec![0.0; RATE / 10];
        audio.extend((0..(seconds * RATE as f32) as usize).map(|i| 0.1 * (i as f32 * 0.08).sin()));
        audio
    }

    fn hear(messages: Vec<Message>, recognize: impl FnMut(&[f32]) -> Result<String, String>) -> (Outcome, String) {
        let (sender, receiver) = channel();
        let (out, events) = channel();
        let sink: EventSink = Box::new(move |event| {
            let _ = out.send(event);
        });
        messages.into_iter().for_each(|m| sender.send(m).expect("受け手がいる"));
        let outcome = listen(&receiver, &sink, -50.0, recognize);
        drop(sink);
        let text = events
            .iter()
            .map(|e| if let EngineEvent::Append(t) = e { t } else { panic!("終わりは呼び出し側が送る") })
            .collect();
        (outcome, text)
    }

    #[test]
    fn the_default_model_file_is_found() {
        let list = serde_json::json!({"directory": "/m", "models": [
            {"name": "other", "type": "q8_0", "files": []},
            {"name": MODEL, "type": "q8_0", "files": [{"type": "f16", "path": "a/f16.gguf"}, {"type": "q8_0", "path": "b/q8.gguf"}]},
        ]});
        assert_eq!(model_path(&list), Some(PathBuf::from("/m/b/q8.gguf")));
        assert_eq!(model_path(&serde_json::json!({})), None);
    }

    #[test]
    fn silence_is_not_recognized() {
        let messages = vec![Message::Audio(vec![0.0; RATE * 2]), Message::Finish];
        let result = hear(messages, |_| panic!("無音は認識しない"));
        assert_eq!(result, (Outcome::Done, String::new()));
    }

    #[test]
    fn speech_is_recognized_once_more_at_the_end() {
        let messages = vec![Message::Audio(speech(1.0)), Message::Finish];
        assert_eq!(hear(messages, |_| Ok("はい。".into())), (Outcome::Done, "はい。".into()));
    }

    #[test]
    fn cancel_and_failure_end_the_recording() {
        let messages = vec![Message::Audio(speech(1.0)), Message::Cancel];
        assert_eq!(hear(messages, |_| Ok("はい".into())).0, Outcome::Cancelled);
        let messages = vec![Message::Audio(speech(1.0)), Message::Finish];
        assert_eq!(hear(messages, |_| Err("broken".into())).0, Outcome::Failed("broken".into()));
    }

    #[test]
    fn a_long_recording_is_recognized_in_parts() {
        let mut audio = speech(8.0);
        audio.extend(vec![0.0; RATE]);
        audio.extend(speech(8.0));
        let mut parts = Vec::new();
        let (outcome, text) = hear(vec![Message::Audio(audio), Message::Finish], |samples| {
            parts.push(samples.len());
            Ok(["前の文。", "後の文。"][parts.len() - 1].into())
        });
        assert_eq!((outcome, text.as_str()), (Outcome::Done, "前の文。後の文。"));
        assert!(parts.iter().all(|p| *p < RATE * 10), "{parts:?}");
    }
}
