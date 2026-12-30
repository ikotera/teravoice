//! 設定・記録のファイル。記録には時間と大きさだけを書き、音声と認識した文字は書かない。
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use teravoice_core::Config;

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

pub fn config_path() -> PathBuf {
    home().join(".config/teravoice/config.toml")
}

pub fn log_path() -> PathBuf {
    home().join("Library/Logs/teravoice/teravoice.log")
}

fn prepared_path() -> PathBuf {
    home().join("Library/Application Support/teravoice/prepared")
}

/// 同梱した speech.cpp の実行ファイル。
pub fn speech_path() -> PathBuf {
    bundled("speech")
}

/// 同梱した、macOS 標準の認識の補助プロセス。
pub fn apple_path() -> PathBuf {
    bundled("teravoice-apple")
}

fn bundled(name: &str) -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(name))).unwrap_or_default()
}

/// 設定を読む。誤りがあれば既定値と理由を返す。
pub fn load_config() -> (Config, Option<String>) {
    match read_config() {
        Ok(config) => (config, None),
        Err(reason) => (Config::default(), Some(reason)),
    }
}

pub fn read_config() -> Result<Config, String> {
    match fs::read_to_string(config_path()) {
        Ok(text) => Config::parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e.to_string()),
    }
}

/// 途中で落ちても壊れないよう、別名で書いてから置き換える。
pub fn save_config(config: &Config) -> Result<(), String> {
    write(&config_path(), &config.to_toml()?)
}

fn write(path: &PathBuf, text: &str) -> Result<(), String> {
    let temporary = path.with_extension("new");
    path.parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(&temporary, text))
        .and_then(|()| fs::rename(&temporary, path))
        .map_err(|e| e.to_string())
}

/// Metal の初回の準備が済んだ条件の目印。speech.cpp か macOS が新しくなったら、もう一度準備する。
fn stamp() -> String {
    let Ok(meta) = fs::metadata(speech_path()) else { return String::new() };
    let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let system = fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist").unwrap_or_default();
    format!("{} {modified}\n{system}", meta.len())
}

pub fn is_prepared() -> bool {
    fs::read_to_string(prepared_path()).is_ok_and(|s| s == stamp())
}

pub fn set_prepared() {
    let _ = write(&prepared_path(), &stamp());
}

/// 1 行追記する。1 MB を超えたら作り直す。失敗しても本体は止めない。
pub fn log(line: &str) {
    let path = log_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if fs::metadata(&path).is_ok_and(|m| m.len() > 1_000_000) {
        let _ = fs::rename(&path, path.with_extension("old.log"));
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{now} {line}");
    }
}
