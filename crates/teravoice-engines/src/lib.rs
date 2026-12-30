//! 認識エンジン。Kanaria（speech.cpp の子プロセス）、macOS 標準（Swift の補助プロセス）、挿入だけを確かめるための固定文。
mod apple;
mod kanaria;
mod test_text;
mod worker;

pub use apple::Apple;
pub use kanaria::{Kanaria, NO_MODEL, Options};
pub use test_text::TestText;

/// 16 ビット PCM（リトルエンディアン）にする。
fn pcm16(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|s| ((s * 32768.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes()).collect()
}
