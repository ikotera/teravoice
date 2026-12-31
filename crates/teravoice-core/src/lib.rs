//! OS に依存しない部分。確定の判定、録音の状態、設定、音声の区切りと変換、画面の文言。
pub mod audio;
pub mod config;
pub mod engine;
pub mod fallback;
pub mod hotkey;
pub mod revise;
pub mod session;
pub mod stabilizer;
pub mod text;

pub use config::{Config, EngineKind, InsertMethod, InsertTiming, PolishWith};
pub use engine::{Engine, EngineEvent, EngineSession, EventSink};
pub use fallback::Fallback;
pub use hotkey::Hotkey;
pub use session::{Action, Machine, Phase};
pub use stabilizer::Stabilizer;

/// 画面に出す版（例: `v0.5.0`）。
pub fn version_label() -> String {
    format!("v{}", env!("CARGO_PKG_VERSION"))
}
