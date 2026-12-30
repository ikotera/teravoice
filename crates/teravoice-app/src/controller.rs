//! 録音の進行。状態の判断は `teravoice_core::Machine` に任せ、ここでは OS とエンジンを動かす。
//! 1 つのスレッドで順に処理するので、文字が入る順番が入れ替わらない。
use crate::capture::{self, Capture, Stats};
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
use teravoice_mac::insert::{self, Paster, Target};
use teravoice_mac::permissions::{self, Access};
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

fn update(change: impl FnOnce(&mut Status)) {
    change(&mut status());
    dispatch2::DispatchQueue::main().exec_async(ui::refresh);
}

struct Running {
    capture: Capture,
    pressed: Instant,
    released: Option<Instant>,
    target: Option<Target>,
    paster: Paster,
    first_insert: Option<Duration>,
    inserts: u32,
    _activity: Activity,
}

struct Controller {
    config: Config,
    hotkey: Option<Hotkey>,
    machine: Machine,
    kanaria: Arc<Kanaria>,
    running: HashMap<SessionId, Running>,
    play: Option<PathBuf>,
    sender: Sender<Message>,
    origin: Instant,
    /// 実際のキーが押されているのを一度でも見たか。見ていなければ、離れたという判定も信用しない。
    seen_held: bool,
    /// モデルがメモリに載っているかもしれない。
    loaded: bool,
}

pub fn start(config: Config, play: Option<PathBuf>, sender: Sender<Message>, receiver: Receiver<Message>) {
    let controller = Controller {
        hotkey: config.hotkey().ok(),
        machine: Machine::new(&config.recording, config.insert.timing),
        kanaria: Arc::new(Kanaria::new(Options {
            program: files::speech_path(),
            min_level_db: config.recording.min_level_db,
        })),
        config,
        running: HashMap::new(),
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
                    let actions = self.machine.press(self.origin.elapsed());
                    self.perform(actions);
                }
                Ok(Message::Key(false)) => self.release(),
                Ok(Message::Engine(_, EngineEvent::Notice(text))) => update(|s| s.note = Some(text)),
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
                    self.running.values_mut().for_each(|r| r.paster.restore());
                    self.kanaria.shutdown();
                    let _ = done.send(());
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
                }
                Action::Insert(id, text) => self.insert(id, &text),
                Action::Finished { id, transcript, error } => self.finished(id, transcript, error),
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
        let capture = capture::start(id, pressed, self.play.clone(), self.config.recording.microphone.clone(), session, self.sender.clone());
        let target = if self.play.is_some() { None } else { insert::frontmost() };
        self.running.insert(
            id,
            Running { capture, pressed, released: None, target, paster: Paster::default(), first_insert: None, inserts: 0, _activity: activity },
        );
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

    fn insert(&mut self, id: SessionId, text: &str) {
        let Some(running) = self.running.get_mut(&id) else { return };
        running.first_insert.get_or_insert_with(|| running.pressed.elapsed());
        running.inserts += 1;
        if self.play.is_some() {
            println!("{:6.2}  {text}", running.pressed.elapsed().as_secs_f32());
            return;
        }
        let blocked = if !permissions::accessibility() {
            Some(text::NEEDS_ACCESSIBILITY)
        } else if insert::is_secure_input() {
            Some(text::SECURE_INPUT)
        } else if running.target.is_none() || insert::frontmost() != running.target {
            Some(text::APP_CHANGED)
        } else {
            None
        };
        if let Some(reason) = blocked {
            self.machine.block(id);
            update(|s| s.note = Some(reason.into()));
            return;
        }
        let bundle_id = running.target.as_ref().and_then(|t| t.bundle_id.as_deref());
        let method = match self.config.insert.timing {
            InsertTiming::OnRelease => InsertMethod::Paste,
            InsertTiming::WhileSpeaking => self.config.method_for(bundle_id),
        };
        match method {
            InsertMethod::Type => insert::type_text(text),
            InsertMethod::Paste => running.paster.paste(text),
        }
    }

    fn finished(&mut self, id: SessionId, transcript: String, error: Option<String>) {
        if let Some(mut running) = self.running.remove(&id) {
            running.paster.restore();
            let ms = |d: Option<Duration>| d.map_or(-1, |d| d.as_millis() as i64);
            files::log(&format!(
                "finished id={id} engine={:?} first_insert_ms={} after_release_ms={} inserts={} chars={} failed={}",
                self.config.engine,
                ms(running.first_insert),
                ms(running.released.map(|r| r.elapsed())),
                running.inserts,
                transcript.chars().count(),
                error.is_some(),
            ));
        }
        if self.play.is_some() {
            println!("done: {transcript} {error:?}");
        }
        if error.as_deref() == Some(NO_MODEL) {
            prepare();
        }
        update(|s| {
            if let Some(error) = error {
                s.note = Some(error);
            } else if transcript.is_empty() {
                s.note = Some(text::NO_SPEECH.into());
            }
            if !transcript.is_empty() {
                s.last = transcript;
            }
        });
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
