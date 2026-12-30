//! 設定（`~/.config/teravoice/config.toml`）。書いていない項目は既定値になる。
use crate::hotkey::Hotkey;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EngineKind {
    Kanaria,
    /// macOS 標準の音声認識（SpeechAnalyzer）。
    Apple,
    Gemini,
    OpenAi,
    /// 決まった文を返す。挿入だけを確かめるためのもの。
    Test,
}

/// 認識した文章を整える先。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PolishWith {
    Off,
    Claude,
    Gemini,
    OpenAi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InsertMethod {
    /// 文字を直接送る。
    Type,
    /// クリップボードに置いて貼り付ける。
    Paste,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InsertTiming {
    /// 話している間に、確定した分から入れる。
    WhileSpeaking,
    /// 離した後にまとめて入れる。
    OnRelease,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub hotkey: String,
    pub engine: EngineKind,
    /// 話す言語（BCP 47。例: `ja-JP`、`en-US`）。Kanaria は日本語だけなので使わない。
    pub language: String,
    /// 整形。`off` 以外なら、離した後に整えた文章をまとめて入れる。
    pub polish: PolishWith,
    pub insert: Insert,
    pub recording: Recording,
    pub kanaria: Kanaria,
    /// v0.3.0 での言語の置き場所。読んだら `language` に移す。
    #[serde(skip_serializing)]
    apple: Option<Apple>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Insert {
    pub method: InsertMethod,
    pub timing: InsertTiming,
    /// アプリごとの方法。バンドル ID → 方法。
    pub apps: BTreeMap<String, InsertMethod>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Recording {
    /// これより短い押下は誤操作とみなす（ミリ秒）。
    pub min_hold_ms: u64,
    /// 1 回の録音の上限（秒）。
    pub max_seconds: u64,
    /// これより小さい音は話し声とみなさない（dBFS）。
    pub min_level_db: f32,
    /// マイクの名前。空なら macOS の既定の入力。
    pub microphone: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Kanaria {
    /// 最後の使用からこの時間でモデルをメモリから降ろす（分）。
    pub unload_after_minutes: u64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Apple {
    language: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: "cmd+delete".into(),
            engine: EngineKind::Kanaria,
            language: "ja-JP".into(),
            polish: PolishWith::Off,
            insert: Insert::default(),
            recording: Recording::default(),
            kanaria: Kanaria::default(),
            apple: None,
        }
    }
}

impl Default for Insert {
    fn default() -> Self {
        Self { method: InsertMethod::Type, timing: InsertTiming::WhileSpeaking, apps: BTreeMap::new() }
    }
}

impl Default for Recording {
    fn default() -> Self {
        Self { min_hold_ms: 300, max_seconds: 300, min_level_db: -50.0, microphone: String::new() }
    }
}

impl Default for Kanaria {
    fn default() -> Self {
        Self { unload_after_minutes: 5 }
    }
}

const HEADER: &str = "# teravoice configuration. Choose \"Reload Configuration\" in the menu after editing.\n\
# hotkey: cmd, shift, option, control and a key, such as \"cmd+delete\" or \"f13\"\n\
# engine: \"kanaria\", \"apple\" (macOS speech recognition), \"gemini\", \"open-ai\" or \"test\"\n\
# polish: \"off\", \"claude\", \"gemini\" or \"open-ai\"    insert.method: \"type\" or \"paste\"    insert.timing: \"while-speaking\" or \"on-release\"\n\
# [insert.apps] sets the method for one app: \"com.apple.Terminal\" = \"paste\"\n\n";

fn is_language(tag: &str) -> bool {
    tag.starts_with(|c: char| c.is_ascii_alphabetic()) && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self = toml::from_str(text).map_err(|e| e.message().to_string())?;
        if let Some(apple) = config.apple.take() {
            config.language = apple.language;
        }
        config.hotkey()?;
        let r = &config.recording;
        if !(1..=1800).contains(&r.max_seconds) {
            return Err("recording.max_seconds must be 1 to 1800".into());
        }
        if r.min_hold_ms > 5_000 {
            return Err("recording.min_hold_ms must be 5000 or less".into());
        }
        if !(-90.0..=0.0).contains(&r.min_level_db) {
            return Err("recording.min_level_db must be -90 to 0".into());
        }
        if !(1..=1440).contains(&config.kanaria.unload_after_minutes) {
            return Err("kanaria.unload_after_minutes must be 1 to 1440".into());
        }
        if !is_language(&config.language) {
            return Err("language must be a tag such as ja-JP or en-US".into());
        }
        Ok(config)
    }

    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string(self).map(|body| format!("{HEADER}{body}")).map_err(|e| e.to_string())
    }

    pub fn hotkey(&self) -> Result<Hotkey, String> {
        self.hotkey.parse()
    }

    pub fn method_for(&self, bundle_id: Option<&str>) -> InsertMethod {
        bundle_id.and_then(|id| self.insert.apps.get(id)).copied().unwrap_or(self.insert.method)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_survive_a_round_trip() {
        let text = Config::default().to_toml().expect("書ける");
        assert_eq!(Config::parse(&text), Ok(Config::default()));
        assert_eq!(Config::parse(""), Ok(Config::default()));
    }

    #[test]
    fn a_partial_file_keeps_the_other_defaults() {
        let c = Config::parse("hotkey = \"f13\"\n[insert.apps]\n\"com.apple.Terminal\" = \"paste\"").expect("読める");
        assert_eq!(c.recording, Recording::default());
        assert_eq!(c.method_for(Some("com.apple.Terminal")), InsertMethod::Paste);
        assert_eq!(c.method_for(Some("com.apple.TextEdit")), InsertMethod::Type);
        assert_eq!(c.method_for(None), InsertMethod::Type);
    }

    #[test]
    fn the_language_of_an_older_file_is_moved() {
        let c = Config::parse("engine = \"apple\"\n[apple]\nlanguage = \"en-US\"").expect("読める");
        assert_eq!(c.language, "en-US");
        assert!(!c.to_toml().expect("書ける").contains("[apple]"));
    }

    #[test]
    fn mistakes_are_refused() {
        for bad in ["hotkey = \"a\"", "engin = \"kanaria\"", "engine = \"x\"", "[recording]\nmax_seconds = 0", "[recording]\nmin_level_db = 5.0", "[kanaria]\nunload_after_minutes = 0", "language = \"--x\"", "not toml"] {
            assert!(Config::parse(bad).is_err(), "{bad}");
        }
    }
}
