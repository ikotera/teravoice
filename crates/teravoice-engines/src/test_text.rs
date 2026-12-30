//! 決まった文を少しずつ返す。認識の不具合と挿入の不具合を分けて調べるためのもの。
use teravoice_core::{Engine, EngineEvent, EngineSession, EventSink};

const PIECES: [&str; 8] =
    ["これは", "文字を入れる", "テストです。", "漢字とカタカナ、", "English words", "と数字の123", "も入ります。", "絵文字は😀です。"];
const STEP: usize = teravoice_core::audio::RATE * 6 / 10;

pub struct TestText;

struct Session {
    sink: EventSink,
    heard: usize,
    sent: usize,
}

impl Engine for TestText {
    fn begin(&self, sink: EventSink) -> Box<dyn EngineSession> {
        Box::new(Session { sink, heard: 0, sent: 0 })
    }
}

impl EngineSession for Session {
    fn push(&mut self, samples: &[f32]) {
        self.heard += samples.len();
        while self.heard >= STEP * (self.sent + 1) {
            (self.sink)(EngineEvent::Append(PIECES[self.sent % PIECES.len()].into()));
            self.sent += 1;
        }
    }
    fn finish(self: Box<Self>) {
        (self.sink)(EngineEvent::Append("（おわり）".into()));
        (self.sink)(EngineEvent::Done);
    }
    fn cancel(self: Box<Self>) {}
}
