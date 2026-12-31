//! 録音の進行。状態の判断は `teravoice_core::Machine` に任せ、ここでは OS とエンジンを動かす。
//! 文字を入れる・直すのは `writer` に頼む（時間がかかっても、次の録音の開始を遅らせないため）。
use crate::capture::{self, Capture, Stats};
use crate::writer::{self, Job};
use crate::{files, settings, ui};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use teravoice_core::session::SessionId;
use teravoice_core::{Action, Config, Engine, EngineEvent, EngineKind, Fallback, Hotkey, InsertMethod, InsertTiming, Machine, Phase, PolishWith, text};
use teravoice_engines::{Apple, Cloud, Kanaria, NO_MODEL, Options, Polish, Service, TestText};
use teravoice_mac::activity::Activity;
use teravoice_mac::insert;
use teravoice_mac::permissions::{self, Access};
use teravoice_mac::touch::Touch;
use teravoice_mac::{hotkey, secrets};

pub enum Message {
    /// ショートカットの押下（true）と解放（false）。
    Key(bool),
    Engine(SessionId, EngineEvent),
    Captured(SessionId, Stats),
    Configure(Config),
    /// 終了する。子プロセスを止めてから知らせる。
    Quit(Sender<()>),
}

/// メニューに出す状態。
pub struct Status {
    pub phase: Phase,
    pub preparing: bool,
    pub note: Option<String>,
    pub last: String,
}

static STATUS: Mutex<Status> =
    Mutex::new(Status { phase: Phase::Idle, preparing: false, note: None, last: String::new() });

pub fn status() -> MutexGuard<'static, Status> {
    STATUS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn update(change: impl FnOnce(&mut Status)) {
    change(&mut status());
    dispatch2::DispatchQueue::main().exec_async(ui::refresh);
}

struct Running {
    capture: Capture,
    pressed: Instant,
    released: Option<Instant>,
}

struct Controller {
    config: Config,
    hotkey: Option<Hotkey>,
    machine: Machine,
    kanaria: Arc<Kanaria>,
    running: HashMap<SessionId, Running>,
    writer: Sender<Job>,
    touch: Arc<Touch>,
    play: Option<PathBuf>,
    sender: Sender<Message>,
    origin: Instant,
    /// 実際のキーが押されているのを一度でも見たか。見ていなければ、離れたという判定も信用しない。
    seen_held: bool,
    /// モデルがメモリに載っているかもしれない。
    loaded: bool,
}

pub fn start(config: Config, play: Option<PathBuf>, sender: Sender<Message>, receiver: Receiver<Message>) {
    let touch = Arc::new(Touch::default());
    touch.released();
    let controller = Controller {
        hotkey: config.hotkey().ok(),
        machine: Machine::new(&config.recording, config.insert.timing),
        kanaria: Arc::new(Kanaria::new(Options {
            program: files::speech_path(),
            min_level_db: config.recording.min_level_db,
        })),
        config,
        running: HashMap::new(),
        writer: writer::start(Arc::clone(&touch), play.is_some()),
        touch,
        play,
        sender,
        origin: Instant::now(),
        seen_held: false,
        loaded: false,
    };
    std::thread::spawn(move || controller.run(&receiver));
}

/// 起動時に呼ぶ。モデルの取得と GPU の初回の準備が済んでいなければ行う。
pub fn prepare_if_needed() {
    std::thread::spawn(|| {
        let kanaria = Kanaria::new(Options { program: files::speech_path(), min_level_db: 0.0 });
        if !files::is_prepared() || !kanaria.has_model() {
            prepare();
        }
    });
}

/// モデルの取得と GPU の初回の準備。
pub fn prepare() {
    if std::mem::replace(&mut status().preparing, true) {
        return; // もう始めている
    }
    update(|_| {});
    std::thread::spawn(|| {
        let started = Instant::now();
        let kanaria = Kanaria::new(Options { program: files::speech_path(), min_level_db: 0.0 });
        let result = kanaria.prepare();
        files::log(&format!("prepare ok={} seconds={:.1}", result.is_ok(), started.elapsed().as_secs_f32()));
        if result.is_ok() {
            files::set_prepared();
        }
        settings::send(&format!("prepared {}", result.as_ref().err().map_or("", |e| e)));
        update(|s| {
            s.preparing = false;
            s.note = result.err();
        });
    });
}

/// 使うときに初めてキーチェーンから読む（録音の開始を待たせない）。
fn key_of(service: Service) -> Arc<dyn Fn() -> Option<String> + Send + Sync> {
    Arc::new(move || secrets::get(service.account()))
}

impl Controller {
    fn run(mut self, receiver: &Receiver<Message>) {
        if self.play.is_some() {
            self.play_once();
        }
        loop {
            let recording = self.machine.phase() == Phase::Recording;
            let message = if recording {
                receiver.recv_timeout(Duration::from_millis(25))
            } else if self.loaded {
                receiver.recv_timeout(Duration::from_secs(10))
            } else {
                receiver.recv().map_err(|_| RecvTimeoutError::Disconnected) // 待機中は起きない
            };
            match message {
                Ok(Message::Key(true)) => {
                    self.seen_held = false;
                    self.touch.pressed();
                    let actions = self.machine.press(self.origin.elapsed());
                    self.perform(actions);
                }
                Ok(Message::Key(false)) => self.release(),
                Ok(Message::Engine(id, EngineEvent::Notice(text))) => {
                    files::log(&format!("notice id={id} {text}")); // 失敗の理由だけで、話した内容は入らない
                    update(|s| s.note = Some(text));
                }
                Ok(Message::Engine(id, event)) => {
                    if let (EngineEvent::Failed(_), Some(running)) = (&event, self.running.get(&id)) {
                        running.capture.cancel(); // 認識できないなら、離すのを待たずにマイクを閉じる
                    }
                    let actions = self.machine.engine(id, event);
                    self.perform(actions);
                }
                Ok(Message::Captured(id, stats)) => files::log(&format!(
                    "captured id={id} first_audio_ms={} seconds={:.1} peak_db={:.0}",
                    stats.first_audio.map_or(-1, |d| d.as_millis() as i64),
                    stats.seconds,
                    stats.peak_db
                )),
                Ok(Message::Configure(config)) => self.configure(config),
                Ok(Message::Quit(done)) => {
                    self.running.values().for_each(|r| r.capture.cancel());
                    self.kanaria.shutdown();
                    let _ = self.writer.send(Job::Quit(done));
                    return;
                }
                Err(RecvTimeoutError::Timeout) if recording => self.watch(),
                Err(RecvTimeoutError::Timeout) => {
                    let idle = Duration::from_secs(self.config.kanaria.unload_after_minutes * 60);
                    if self.kanaria.release_if_idle(idle) {
                        self.loaded = false;
                        files::log("unloaded");
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn release(&mut self) {
        self.touch.released();
        if let Some(running) = self.running.values_mut().filter(|r| r.released.is_none()).max_by_key(|r| r.pressed) {
            running.released = Some(Instant::now());
        }
        let actions = self.machine.release(self.origin.elapsed());
        self.perform(actions);
    }

    /// 解放の通知が来なかったときの保険と、長すぎる録音の打ち切り。
    fn watch(&mut self) {
        if let Some(hotkey) = self.hotkey {
            let held = hotkey::is_held(hotkey);
            if self.seen_held && !held {
                return self.release();
            }
            self.seen_held |= held;
        }
        let actions = self.machine.tick(self.origin.elapsed());
        self.perform(actions);
    }

    fn configure(&mut self, config: Config) {
        self.machine.configure(&config.recording, config.insert.timing);
        self.hotkey = config.hotkey().ok();
        if config.recording.min_level_db != self.config.recording.min_level_db {
            self.kanaria = Arc::new(Kanaria::new(Options {
                program: files::speech_path(),
                min_level_db: config.recording.min_level_db,
            }));
        }
        self.config = config;
    }

    fn perform(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Start(id) => self.begin(id),
                Action::Finish(id) => {
                    if let Some(running) = self.running.get(&id) {
                        running.capture.finish();
                    }
                }
                Action::Cancel(id) => {
                    if let Some(running) = self.running.remove(&id) {
                        running.capture.cancel();
                    }
                    self.write(Job::Cancel(id));
                }
                Action::Insert(id, text) => self.write(Job::Insert(id, text)),
                Action::Revise { id, from, to } => self.write(Job::Revise { id, from, to }),
                Action::Finished { id, transcript, error } => {
                    if error.as_deref() == Some(NO_MODEL) {
                        prepare();
                    }
                    let released = self.running.remove(&id).and_then(|r| r.released);
                    self.write(Job::End { id, released, transcript, error });
                }
            }
        }
        let phase = self.machine.phase();
        if status().phase != phase {
            update(|s| s.phase = phase);
        }
    }

    fn begin(&mut self, id: SessionId) {
        let pressed = Instant::now();
        update(|s| s.note = None);
        let sender = self.sender.clone();
        let sink = Box::new(move |event| {
            let _ = sender.send(Message::Engine(id, event));
        });
        if self.play.is_none() && permissions::microphone() != Access::Granted {
            sink(EngineEvent::Failed(text::NEEDS_MICROPHONE.into()));
            if permissions::microphone() == Access::NotAsked {
                permissions::request_microphone(|| update(|_| {}));
            }
            return;
        }
        let engine: Box<dyn Engine> = match self.config.engine {
            EngineKind::Kanaria => {
                self.loaded = true;
                Box::new(Arc::clone(&self.kanaria))
            }
            EngineKind::Apple => Box::new(self.apple()),
            EngineKind::Gemini => Box::new(self.cloud(Service::Gemini)),
            EngineKind::OpenAi => Box::new(self.cloud(Service::OpenAi)),
            EngineKind::Test => Box::new(TestText),
        };
        let polish = match self.config.polish {
            PolishWith::Off => None,
            PolishWith::Claude => Some(Service::Claude),
            PolishWith::Gemini => Some(Service::Gemini),
            PolishWith::OpenAi => Some(Service::OpenAi),
        };
        let session = match polish {
            Some(service) => Polish { inner: engine, service, key: key_of(service), endpoint: None }.begin(sink),
            None => engine.begin(sink),
        };
        let activity = Activity::begin();
        let microphone = self.config.recording.microphone.clone();
        let capture = capture::start(id, pressed, self.play.clone(), microphone, session, self.sender.clone());
        self.running.insert(id, Running { capture, pressed, released: None });
        let target = if self.play.is_some() { None } else { insert::frontmost() };
        let method = match self.config.insert.timing {
            InsertTiming::OnRelease => InsertMethod::Paste,
            InsertTiming::WhileSpeaking => self.config.method_for(target.as_ref().and_then(|t| t.bundle_id.as_deref())),
        };
        let engine = format!("{:?}", self.config.engine);
        let revises = polish.is_some() && self.config.insert.timing == InsertTiming::WhileSpeaking;
        let touches = self.touch.count();
        self.write(Job::Begin(id, writer::Start { pressed, target, method, engine, revises, touches, _activity: activity }));
    }

    fn write(&self, job: Job) {
        let _ = self.writer.send(job); // 受け手は終了するまでいる
    }

    fn apple(&self) -> Apple {
        Apple { program: files::apple_path(), language: self.config.language.clone() }
    }

    /// クラウドの認識。失敗したら macOS 標準で認識し直す（言語を選べて、メモリも小さいため）。
    fn cloud(&self, service: Service) -> Fallback {
        let primary = Cloud {
            service,
            key: key_of(service),
            language: self.config.language.clone(),
            min_level_db: self.config.recording.min_level_db,
            endpoint: None,
        };
        Fallback { primary: Box::new(primary), local: Arc::new(self.apple()), local_name: text::ENGINE_APPLE }
    }

    /// 確認用: 音声ファイルの長さだけ押したことにする。
    fn play_once(&self) {
        let seconds = self
            .play
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .map_or(0.0, |m| m.len() as f64 / 32_000.0);
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let _ = sender.send(Message::Key(true));
            std::thread::sleep(Duration::from_secs_f64(seconds + 0.3));
            let _ = sender.send(Message::Key(false));
        });
    }
}
