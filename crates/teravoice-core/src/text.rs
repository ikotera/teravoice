//! 画面の文言（英語）。ここ以外に文言を書かない。
pub const APP: &str = "teravoice";
pub const ENGINE: &str = "Engine";
pub const ENGINE_KANARIA: &str = "Kanaria v1.0";
pub const ENGINE_APPLE: &str = "macOS Speech Recognition";
pub const ENGINE_GEMINI: &str = "Gemini (Cloud)";
pub const ENGINE_OPENAI: &str = "OpenAI (Cloud)";
pub const ENGINE_TEST: &str = "Test Text (No Recognition)";
pub const INSERT: &str = "Insert Text";
pub const INSERT_TYPE: &str = "While Speaking, by Typing";
pub const INSERT_PASTE: &str = "While Speaking, by Pasting";
pub const INSERT_ON_RELEASE: &str = "After Release, by Pasting";
pub const POLISH: &str = "Polish Text";
pub const POLISH_OFF: &str = "Off";
pub const POLISH_CLAUDE: &str = "With Claude";
pub const POLISH_GEMINI: &str = "With Gemini";
pub const POLISH_OPENAI: &str = "With OpenAI";
pub const SETTINGS: &str = "Settings…";
pub const COPY_LAST: &str = "Copy Last Transcript";
pub const OPEN_CONFIG: &str = "Open Configuration File";
pub const RELOAD_CONFIG: &str = "Reload Configuration";
pub const OPEN_LOG: &str = "Show Log in Finder";
pub const ALLOW_MICROPHONE: &str = "Allow Microphone…";
pub const ALLOW_ACCESSIBILITY: &str = "Allow Accessibility…";
pub const QUIT: &str = "Quit teravoice";

pub const LISTENING: &str = "Listening…";
pub const FINISHING: &str = "Finishing…";
pub const PREPARING: &str = "Preparing Kanaria… (first launch or update)";
pub const NEEDS_MICROPHONE: &str = "Microphone access is needed";
pub const NEEDS_ACCESSIBILITY: &str = "Accessibility access is needed to insert text";
pub const APP_CHANGED: &str = "Stopped: the active app changed. Use Copy Last Transcript";
pub const SECURE_INPUT: &str = "Stopped: a password field is active";
pub const REVISE_TOUCHED: &str = "Polishing stopped: you typed or clicked. Use Copy Last Transcript";
pub const REVISE_MISMATCH: &str = "Not polished: the text at the cursor is different. Use Copy Last Transcript";
pub const NO_SPEECH: &str = "No speech was heard";

pub fn ready(hotkey: &str) -> String {
    format!("Hold {hotkey} to talk")
}
pub fn hotkey_failed(hotkey: &str) -> String {
    format!("{hotkey} is in use by another app")
}
pub fn config_kept(reason: &str) -> String {
    format!("Configuration not applied: {reason}")
}

// ---- 設定画面 ----
pub const SETTINGS_TITLE: &str = "teravoice Settings";
pub const TAB_GENERAL: &str = "General";
pub const TAB_ENGINES: &str = "Engines";
pub const TAB_CLOUD: &str = "Cloud";
pub const TAB_PERMISSIONS: &str = "Permissions";
pub const SHORTCUT: &str = "Shortcut:";
pub const SHORTCUT_HINT: &str = "Hold it to talk. It does nothing else in any app while teravoice runs.";
pub const SHORTCUT_RECORDING: &str = "Press a Shortcut… (esc to cancel)";
pub const MICROPHONE: &str = "Microphone:";
pub const MICROPHONE_DEFAULT: &str = "System Default";
pub const INSERT_LABEL: &str = "Insert text:";
pub const LOGIN: &str = "Open at login";
pub const ENGINE_LABEL: &str = "Engine:";
pub const LANGUAGE: &str = "Language:";
pub const LANGUAGE_HINT: &str = "For macOS and cloud engines. Kanaria is for Japanese only.";
pub const KANARIA_MODEL: &str = "Kanaria model:";
pub const UNLOAD: &str = "Unload Kanaria after:";
pub const DOWNLOAD: &str = "Download (282 MB)";
pub const DOWNLOADING: &str = "Downloading…";
pub const REMOVE: &str = "Remove…";
pub const REMOVE_TITLE: &str = "Remove the Kanaria model?";
pub const REMOVE_BODY: &str =
    "It frees 282 MB. Other apps that use speech.cpp share this file and will have to download it again.";
pub const REMOVE_CONFIRM: &str = "Remove";
pub const CANCEL: &str = "Cancel";
pub const INSTALLED: &str = "Downloaded";
pub const NOT_INSTALLED: &str = "Not downloaded";
pub const ACCESS_MICROPHONE: &str = "Microphone:";
pub const ACCESS_MICROPHONE_HINT: &str = "To hear you. It is open only while you hold the shortcut.";
pub const ACCESS_ACCESSIBILITY: &str = "Accessibility:";
pub const ACCESS_ACCESSIBILITY_HINT: &str = "To type the text at the cursor.";
pub const ALLOWED: &str = "Allowed";
pub const NOT_ALLOWED: &str = "Not allowed";
pub const OPEN_SYSTEM_SETTINGS: &str = "Open System Settings…";

pub fn minutes(n: u64) -> String {
    if n == 1 { "1 minute".into() } else { format!("{n} minutes") }
}

pub const POLISH_LABEL: &str = "Polish text:";
pub const POLISH_HINT: &str = "The recognized text appears first. After you release the shortcut, mistakes and fillers are corrected in place. With After Release, only the corrected text is inserted.";
pub const KEY_SAVE: &str = "Save";
pub const KEY_HINT: &str = "Keys are kept in your login keychain. To remove one, save an empty field.";
pub const KEY_CHECKING: &str = "Checking…";
pub const KEY_WORKS: &str = "Saved. The key works";
pub const KEY_REMOVED: &str = "Removed";
pub const KEY_SAVED: &str = "Saved in Keychain";
pub const KEY_NOT_SET: &str = "Not set";
pub const CLOUD_HINT: &str = "Your voice is sent to Google or OpenAI only while you use that engine. Polishing sends only the text. If it fails, macOS recognizes the \
speech instead. With a Gemini key without billing, Google may use your voice to improve its products and people may review it.";

pub fn api_key(service: &str) -> String {
    format!("{service} API key:")
}
