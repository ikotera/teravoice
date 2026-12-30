//! 認識エンジン。Kanaria（speech.cpp の子プロセス）、macOS 標準（Swift の補助プロセス）、クラウド（Gemini・OpenAI）、挿入だけを確かめるための固定文。
mod apple;
mod cloud;
mod http;
mod kanaria;
mod polish;
mod test_text;
mod worker;

pub use apple::Apple;
pub use cloud::Cloud;
pub use http::{Service, check_key};
pub use kanaria::{Kanaria, NO_MODEL, Options};
pub use polish::Polish;
pub use test_text::TestText;

/// 16 ビット PCM（リトルエンディアン）にする。
fn pcm16(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|s| ((s * 32768.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes()).collect()
}

/// 日本語の文字の隣に入る空白を除く（「午後 3時」→「午後3時」）。
fn tidy(text: &str) -> String {
    let chars: Vec<char> = text.trim().chars().collect();
    let japanese = |c: Option<&char>| c.is_some_and(|c| matches!(*c as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x323AF));
    (0..chars.len())
        .filter(|&i| chars[i] != ' ' || !(japanese(chars.get(i.wrapping_sub(1))) || japanese(chars.get(i + 1))))
        .map(|i| chars[i])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_stay_only_between_words() {
        assert_eq!(tidy(" 午後 3時に open the door して "), "午後3時にopen the doorして");
    }
}
