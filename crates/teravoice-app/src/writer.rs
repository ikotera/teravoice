//! 文字を入れる・直す役。順番を守るため 1 つのスレッドで行う。貼り付けの待ちや直す時間で、次の録音の開始を遅らせない。
use crate::controller::update;
use crate::files;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use teravoice_core::session::SessionId;
use teravoice_core::{InsertMethod, text};
use teravoice_mac::activity::Activity;
use teravoice_mac::insert::{self, Paster, Target};
use teravoice_mac::{caret, permissions};
use teravoice_mac::revise::{Outcome, revise};
use teravoice_mac::touch::Touch;

pub enum Job {
    Begin(SessionId, Start),
    Insert(SessionId, String),
    Revise { id: SessionId, from: String, to: String },
    Cancel(SessionId),
    End { id: SessionId, released: Option<Instant>, transcript: String, error: Option<String> },
    /// クリップボードを戻してから知らせる。
    Quit(Sender<()>),
}

pub struct Start {
    pub pressed: Instant,
    /// 押した時に最前面だったアプリ。
    pub target: Option<Target>,
    pub method: InsertMethod,
    /// 記録用のエンジンの名前。
    pub engine: String,
    /// 離した後に、入れた文章を直すことがある。
    pub revises: bool,
    /// 押した時の `Touch::count`。
    pub touches: u32,
    /// 終わるまで、macOS に間引かれないようにする。
    pub _activity: Activity,
}

struct Session {
    start: Start,
    paster: Paster,
    blocked: bool,
    first_insert: Option<Duration>,
    inserts: u32,
}

/// `print` は確認用。文字を入れずに標準出力に出す。
pub fn start(touch: Arc<Touch>, print: bool) -> Sender<Job> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || Writer { touch, print, sessions: HashMap::new() }.run(&receiver));
    sender
}

struct Writer {
    touch: Arc<Touch>,
    print: bool,
    sessions: HashMap<SessionId, Session>,
}

impl Writer {
    fn run(mut self, jobs: &Receiver<Job>) {
        for job in jobs {
            match job {
                Job::Begin(id, start) => {
                    if let Some(target) = start.target.as_ref().filter(|_| start.revises) {
                        caret::wake(target);
                    }
                    let paster = Paster::default();
                    self.sessions.insert(id, Session { start, paster, blocked: false, first_insert: None, inserts: 0 });
                }
                Job::Insert(id, text) => self.insert(id, &text),
                Job::Revise { id, from, to } => self.revise(id, &from, &to),
                Job::Cancel(id) => drop(self.sessions.remove(&id)),
                Job::End { id, released, transcript, error } => self.end(id, released, transcript, error),
                Job::Quit(done) => {
                    self.sessions.values_mut().for_each(|s| s.paster.restore());
                    let _ = done.send(());
                    return;
                }
            }
        }
    }

    fn insert(&mut self, id: SessionId, text: &str) {
        let Some(session) = self.sessions.get_mut(&id) else { return };
        session.first_insert.get_or_insert_with(|| session.start.pressed.elapsed());
        session.inserts += 1;
        if self.print {
            println!("{:6.2}  {text}", session.start.pressed.elapsed().as_secs_f32());
        } else if session.may_write() {
            session.write(text);
        }
    }

    fn revise(&mut self, id: SessionId, from: &str, to: &str) {
        let Some(session) = self.sessions.get_mut(&id) else { return };
        if self.print {
            println!("{:6.2}  revise: {to}", session.start.pressed.elapsed().as_secs_f32());
            return;
        }
        if !session.may_write() {
            return;
        }
        let started = Instant::now();
        let (target, touches) = (session.start.target.clone(), session.start.touches);
        // 次の録音のために押したショートカットは、数えないようにするまで一瞬だけ数に入るので、少し待って確かめ直す
        let untouched = || {
            self.touch.count() == touches || {
                std::thread::sleep(Duration::from_millis(40));
                self.touch.count() == touches
            }
        };
        let pid = target.map_or(0, |t| t.pid);
        let write = |text: &str| {
            session.write(text);
            session.paster.wait();
        };
        let outcome = revise(pid, from, to, write, untouched);
        files::log(&format!("revised id={id} outcome={outcome:?} ms={}", started.elapsed().as_millis()));
        let note = match outcome {
            Outcome::Done { .. } => return,
            Outcome::Touched => text::REVISE_TOUCHED,
            Outcome::Mismatch => text::REVISE_MISMATCH,
        };
        update(|s| s.note = Some(note.into()));
    }

    fn end(&mut self, id: SessionId, released: Option<Instant>, transcript: String, error: Option<String>) {
        if let Some(mut session) = self.sessions.remove(&id) {
            let ms = |d: Option<Duration>| d.map_or(-1, |d| d.as_millis() as i64);
            files::log(&format!(
                "finished id={id} engine={} first_insert_ms={} after_release_ms={} inserts={} chars={} failed={}",
                session.start.engine,
                ms(session.first_insert),
                ms(released.map(|r| r.elapsed())),
                session.inserts,
                transcript.chars().count(),
                error.is_some(),
            ));
            session.paster.restore();
        }
        if self.print {
            println!("done: {transcript} {error:?}");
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
}

impl Session {
    /// 入れてよいか。だめなら、この録音ではもう入れない（全文は「直前の結果」から取り出せる）。
    fn may_write(&mut self) -> bool {
        let reason = if self.blocked {
            return false;
        } else if !permissions::accessibility() {
            text::NEEDS_ACCESSIBILITY
        } else if insert::is_secure_input() {
            text::SECURE_INPUT
        } else if self.start.target.is_none() || insert::frontmost() != self.start.target {
            text::APP_CHANGED
        } else {
            return true;
        };
        self.blocked = true;
        update(|s| s.note = Some(reason.into()));
        false
    }

    fn write(&mut self, text: &str) {
        match self.start.method {
            InsertMethod::Type => insert::type_text(text),
            InsertMethod::Paste => self.paster.paste(text),
        }
    }
}
