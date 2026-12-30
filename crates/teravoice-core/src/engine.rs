//! 認識エンジンの共通の形。途中の認識を後から書き換える手段を**持たせない**（`Append` だけ）ので、
//! どのエンジンを足しても「入れた文字を消さない」（PLAN §4.3）が型で守られる。

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineEvent {
    /// 確定した文字。前の `Append` の続きに足す。
    Append(String),
    /// 利用者に見せる知らせ（英語）。認識は続く。
    Notice(String),
    /// この録音の認識が終わった。以後のイベントは無い。
    Done,
    /// 失敗した。以後のイベントは無い。文言は利用者に見せる（英語）。
    Failed(String),
}

pub type EventSink = Box<dyn Fn(EngineEvent) + Send + Sync>;

/// 1 回の録音。音声は 16 kHz モノラル、-1.0〜1.0。
pub trait EngineSession: Send {
    fn push(&mut self, samples: &[f32]);
    /// 話し終わり。残りを確定して `Done` を送る（待たずに戻る）。
    fn finish(self: Box<Self>);
    /// 捨てる。イベントは送らない。
    fn cancel(self: Box<Self>);
}

pub trait Engine: Send + Sync {
    /// 録音を始める。モデルの読み込みを待たずに戻る（読み込み中の音声はためておく）。
    fn begin(&self, sink: EventSink) -> Box<dyn EngineSession>;
    /// 初めて使う前の準備（モデルの取得など）。時間がかかるので UI のスレッドで呼ばない。
    fn prepare(&self) -> Result<(), String> {
        Ok(())
    }
    /// 最後の使用から `idle` 以上たっていれば、抱えている資源を手放す。手放したら true。
    fn release_if_idle(&self, _idle: std::time::Duration) -> bool {
        false
    }
    fn shutdown(&self) {}
}

/// 共有しているエンジンも、そのまま包めるようにする。
impl<T: Engine + ?Sized> Engine for std::sync::Arc<T> {
    fn begin(&self, sink: EventSink) -> Box<dyn EngineSession> {
        (**self).begin(sink)
    }
    fn prepare(&self) -> Result<(), String> {
        (**self).prepare()
    }
    fn release_if_idle(&self, idle: std::time::Duration) -> bool {
        (**self).release_if_idle(idle)
    }
    fn shutdown(&self) {
        (**self).shutdown();
    }
}
