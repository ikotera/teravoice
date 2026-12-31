//! 録音の状態。押す・離す・認識の結果を受け取り、すること（`Action`）を順に返す。OS の処理は持たない。
//!
//! 前の録音の仕上げの間に次を押しても、話し始めを失わないよう録音はすぐ始める。文字は押した順に入れる。
use crate::config::{InsertTiming, Recording};
use crate::engine::EngineEvent;
use std::collections::VecDeque;
use std::time::Duration;

pub type SessionId = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// マイクを開き、エンジンに音声を渡し始める。
    Start(SessionId),
    /// マイクを閉じ、残りを認識させる。
    Finish(SessionId),
    /// マイクを閉じ、何も入れずに捨てる。
    Cancel(SessionId),
    Insert(SessionId, String),
    /// 入れた文章 `from` を `to` に直す。
    Revise { id: SessionId, from: String, to: String },
    /// 全部終わった。文字は「直前の結果」として取っておく。
    Finished { id: SessionId, transcript: String, error: Option<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Recording,
    Finishing,
}

struct Session {
    id: SessionId,
    pressed: Duration,
    recording: bool,
    transcript: String,
    /// まだ入れていない文字（前の録音の終わりか、離すのを待っている）。
    waiting: String,
    /// もう入れた文字。
    inserted: String,
    revised: Option<String>,
    ended: Option<Option<String>>,
}

pub struct Machine {
    min_hold: Duration,
    max: Duration,
    timing: InsertTiming,
    sessions: VecDeque<Session>,
    next: SessionId,
}

impl Machine {
    pub fn new(recording: &Recording, timing: InsertTiming) -> Self {
        let mut machine =
            Self { min_hold: Duration::ZERO, max: Duration::ZERO, timing, sessions: VecDeque::new(), next: 1 };
        machine.configure(recording, timing);
        machine
    }

    pub fn configure(&mut self, recording: &Recording, timing: InsertTiming) {
        self.min_hold = Duration::from_millis(recording.min_hold_ms);
        self.max = Duration::from_secs(recording.max_seconds);
        self.timing = timing;
    }

    pub fn phase(&self) -> Phase {
        match self.sessions.back() {
            None => Phase::Idle,
            Some(s) if s.recording => Phase::Recording,
            Some(_) => Phase::Finishing,
        }
    }

    /// `now` は、どの呼び出しでも同じ起点からの時間。
    pub fn press(&mut self, now: Duration) -> Vec<Action> {
        if self.phase() == Phase::Recording {
            return Vec::new(); // キーの自動リピート
        }
        let id = self.next;
        self.next += 1;
        self.sessions.push_back(Session {
            id,
            pressed: now,
            recording: true,
            transcript: String::new(),
            waiting: String::new(),
            inserted: String::new(),
            revised: None,
            ended: None,
        });
        vec![Action::Start(id)]
    }

    pub fn release(&mut self, now: Duration) -> Vec<Action> {
        let Some(session) = self.sessions.back_mut().filter(|s| s.recording) else { return Vec::new() };
        session.recording = false;
        let id = session.id;
        if now.saturating_sub(session.pressed) < self.min_hold {
            self.sessions.pop_back();
            return vec![Action::Cancel(id)];
        }
        let mut actions = Vec::new();
        if session.ended.is_none() {
            actions.push(Action::Finish(id));
        }
        actions.extend(self.advance());
        actions
    }

    /// 定期的に呼ぶ。録音が長すぎたら終わらせる。
    pub fn tick(&mut self, now: Duration) -> Vec<Action> {
        match self.sessions.back() {
            Some(s) if s.recording && now.saturating_sub(s.pressed) >= self.max => self.release(now),
            _ => Vec::new(),
        }
    }

    pub fn engine(&mut self, id: SessionId, event: EngineEvent) -> Vec<Action> {
        let Some(session) = self.sessions.iter_mut().find(|s| s.id == id && s.ended.is_none()) else {
            return Vec::new(); // 捨てた録音の遅れた結果
        };
        match event {
            EngineEvent::Append(text) => {
                session.transcript.push_str(&text);
                session.waiting.push_str(&text);
            }
            EngineEvent::Revise(text) => {
                session.transcript.clone_from(&text);
                session.revised = Some(text);
            }
            EngineEvent::Notice(_) => {}
            EngineEvent::Done => session.ended = Some(None),
            EngineEvent::Failed(reason) => session.ended = Some(Some(reason)),
        }
        self.advance()
    }

    fn advance(&mut self) -> Vec<Action> {
        let mut actions = Vec::new();
        while let Some(session) = self.sessions.front_mut() {
            let over = session.ended.is_some() && !session.recording;
            // まだ何も入れていなければ、初めから整えた文章を入れる
            if session.inserted.is_empty()
                && let Some(text) = session.revised.take()
            {
                session.waiting = text;
            }
            if over || self.timing == InsertTiming::WhileSpeaking {
                let text = std::mem::take(&mut session.waiting);
                if !text.is_empty() {
                    session.inserted.push_str(&text);
                    actions.push(Action::Insert(session.id, text));
                }
                if let Some(to) = session.revised.take()
                    && to != session.inserted
                {
                    let from = std::mem::replace(&mut session.inserted, to.clone());
                    actions.push(Action::Revise { id: session.id, from, to });
                }
            }
            if !over {
                break;
            }
            if let Some(session) = self.sessions.pop_front() {
                actions.push(Action::Finished {
                    id: session.id,
                    transcript: session.transcript,
                    error: session.ended.flatten(),
                });
            }
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use EngineEvent::{Append, Done, Failed, Revise};

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }
    fn machine(timing: InsertTiming) -> Machine {
        Machine::new(&Recording::default(), timing)
    }
    fn finished(id: u64, transcript: &str, error: Option<&str>) -> Action {
        Action::Finished { id, transcript: transcript.into(), error: error.map(Into::into) }
    }

    #[test]
    fn inserts_while_speaking() {
        let mut m = machine(InsertTiming::WhileSpeaking);
        assert_eq!(m.press(ms(0)), [Action::Start(1)]);
        assert_eq!(m.press(ms(50)), []); // 自動リピート
        assert_eq!(m.engine(1, Append("今日は".into())), [Action::Insert(1, "今日は".into())]);
        assert_eq!(m.phase(), Phase::Recording);
        assert_eq!(m.release(ms(2000)), [Action::Finish(1)]);
        assert_eq!(m.release(ms(2001)), []); // 解放の通知が 2 つ来ても 1 回
        assert_eq!(m.phase(), Phase::Finishing);
        assert_eq!(m.engine(1, Append("晴れ。".into())), [Action::Insert(1, "晴れ。".into())]);
        assert_eq!(m.engine(1, Done), [finished(1, "今日は晴れ。", None)]);
        assert_eq!(m.phase(), Phase::Idle);
    }

    #[test]
    fn a_short_tap_is_dropped() {
        let mut m = machine(InsertTiming::WhileSpeaking);
        m.press(ms(0));
        assert_eq!(m.release(ms(299)), [Action::Cancel(1)]);
        assert_eq!(m.phase(), Phase::Idle);
        assert_eq!(m.engine(1, Append("あ".into())), []);
    }

    #[test]
    fn on_release_inserts_once() {
        let mut m = machine(InsertTiming::OnRelease);
        m.press(ms(0));
        assert_eq!(m.engine(1, Append("一".into())), []);
        m.release(ms(1000));
        assert_eq!(m.engine(1, Append("二".into())), []);
        assert_eq!(m.engine(1, Done), [Action::Insert(1, "一二".into()), finished(1, "一二", None)]);
    }

    #[test]
    fn a_new_press_records_at_once_but_its_text_waits_its_turn() {
        let mut m = machine(InsertTiming::WhileSpeaking);
        m.press(ms(0));
        m.release(ms(1000));
        assert_eq!(m.press(ms(1100)), [Action::Start(2)]);
        assert_eq!(m.engine(2, Append("後".into())), []);
        assert_eq!(m.engine(1, Append("先".into())), [Action::Insert(1, "先".into())]);
        assert_eq!(m.engine(1, Done), [finished(1, "先", None), Action::Insert(2, "後".into())]);
        assert_eq!(m.phase(), Phase::Recording);
    }

    #[test]
    fn a_long_recording_stops_by_itself() {
        let mut m = machine(InsertTiming::WhileSpeaking);
        m.press(ms(0));
        assert_eq!(m.tick(ms(299_999)), []);
        assert_eq!(m.tick(ms(300_000)), [Action::Finish(1)]);
        assert_eq!(m.tick(ms(300_100)), []);
        assert_eq!(m.release(ms(301_000)), []);
    }

    #[test]
    fn polished_text_corrects_what_was_inserted() {
        let mut m = machine(InsertTiming::WhileSpeaking);
        m.press(ms(0));
        assert_eq!(m.engine(1, Append("えーと今日は".into())), [Action::Insert(1, "えーと今日は".into())]);
        m.release(ms(1000));
        assert_eq!(m.engine(1, Append("晴れ".into())), [Action::Insert(1, "晴れ".into())]);
        let (from, to) = ("えーと今日は晴れ".to_string(), "今日は晴れ。".to_string());
        assert_eq!(m.engine(1, Revise(to.clone())), [Action::Revise { id: 1, from, to }]);
        assert_eq!(m.engine(1, Done), [finished(1, "今日は晴れ。", None)]);
    }

    #[test]
    fn polished_text_is_inserted_as_it_is_when_nothing_was_inserted_yet() {
        let mut m = machine(InsertTiming::OnRelease);
        m.press(ms(0));
        m.engine(1, Append("えーと一".into()));
        m.release(ms(1000));
        assert_eq!(m.engine(1, Revise("一。".into())), []);
        assert_eq!(m.engine(1, Done), [Action::Insert(1, "一。".into()), finished(1, "一。", None)]);

        // 前の録音の仕上げを待っている間に、整えた文章まで届いた
        let mut m = machine(InsertTiming::WhileSpeaking);
        m.press(ms(0));
        m.release(ms(1000));
        m.press(ms(1100));
        m.release(ms(2000));
        for event in [Append("えーと二".into()), Revise("二。".into()), Done] {
            assert_eq!(m.engine(2, event), []);
        }
        assert_eq!(
            m.engine(1, Done),
            [finished(1, "", None), Action::Insert(2, "二。".into()), finished(2, "二。", None)]
        );
    }

    #[test]
    fn a_failure_while_the_key_is_down_ends_after_release() {
        let mut m = machine(InsertTiming::WhileSpeaking);
        m.press(ms(0));
        m.engine(1, Append("一".into()));
        assert_eq!(m.engine(1, Failed("broken".into())), []);
        assert_eq!(m.press(ms(500)), []);
        assert_eq!(m.release(ms(1000)), [finished(1, "一", Some("broken"))]);
        assert_eq!(m.phase(), Phase::Idle);
    }
}
