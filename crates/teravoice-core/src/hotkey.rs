//! ショートカットの表記（例: `cmd+delete`）と、macOS の仮想キーコードへの変換。
use std::fmt;
use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub cmd: bool,
    pub shift: bool,
    pub option: bool,
    pub control: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub modifiers: Modifiers,
    /// macOS の仮想キーコード（物理的な位置）。
    pub key: u16,
}

/// 名前、仮想キーコード、メニューに出す記号。英字と数字は US 配列での位置。
const KEYS: &[(&str, u16, &str)] = &[
    ("delete", 51, "⌫"), ("forwarddelete", 117, "⌦"), ("space", 49, "Space"), ("return", 36, "↩"),
    ("tab", 48, "⇥"), ("escape", 53, "⎋"), ("left", 123, "←"), ("right", 124, "→"), ("down", 125, "↓"), ("up", 126, "↑"),
    ("home", 115, "↖"), ("end", 119, "↘"), ("pageup", 116, "⇞"), ("pagedown", 121, "⇟"),
    ("f1", 122, "F1"), ("f2", 120, "F2"), ("f3", 99, "F3"), ("f4", 118, "F4"), ("f5", 96, "F5"), ("f6", 97, "F6"),
    ("f7", 98, "F7"), ("f8", 100, "F8"), ("f9", 101, "F9"), ("f10", 109, "F10"), ("f11", 103, "F11"), ("f12", 111, "F12"),
    ("f13", 105, "F13"), ("f14", 107, "F14"), ("f15", 113, "F15"), ("f16", 106, "F16"), ("f17", 64, "F17"),
    ("f18", 79, "F18"), ("f19", 80, "F19"), ("f20", 90, "F20"),
    ("a", 0, "A"), ("b", 11, "B"), ("c", 8, "C"), ("d", 2, "D"), ("e", 14, "E"), ("f", 3, "F"), ("g", 5, "G"),
    ("h", 4, "H"), ("i", 34, "I"), ("j", 38, "J"), ("k", 40, "K"), ("l", 37, "L"), ("m", 46, "M"), ("n", 45, "N"),
    ("o", 31, "O"), ("p", 35, "P"), ("q", 12, "Q"), ("r", 15, "R"), ("s", 1, "S"), ("t", 17, "T"), ("u", 32, "U"),
    ("v", 9, "V"), ("w", 13, "W"), ("x", 7, "X"), ("y", 16, "Y"), ("z", 6, "Z"),
    ("0", 29, "0"), ("1", 18, "1"), ("2", 19, "2"), ("3", 20, "3"), ("4", 21, "4"), ("5", 23, "5"), ("6", 22, "6"),
    ("7", 26, "7"), ("8", 28, "8"), ("9", 25, "9"),
];

impl Hotkey {
    /// 押されたキーから作る。使えない組み合わせなら理由を返す。
    pub fn from_press(key: u16, modifiers: Modifiers) -> Result<Self, String> {
        let hotkey = Self { modifiers, key };
        hotkey.to_config().ok_or_else(|| "this key cannot be used".to_string())?.parse()
    }

    /// 設定に書く形（例: `cmd+delete`）。
    pub fn to_config(self) -> Option<String> {
        let name = KEYS.iter().find(|k| k.1 == self.key)?.0;
        let m = self.modifiers;
        let mut text = String::new();
        for (on, modifier) in [(m.control, "control+"), (m.option, "option+"), (m.shift, "shift+"), (m.cmd, "cmd+")] {
            if on {
                text.push_str(modifier);
            }
        }
        Some(text + name)
    }
}

impl FromStr for Hotkey {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let lower = text.to_ascii_lowercase();
        let mut parts: Vec<&str> = lower.split('+').map(str::trim).collect();
        let name = parts.pop().unwrap_or_default();
        let name = match name {
            "backspace" => "delete",
            "enter" => "return",
            "esc" => "escape",
            other => other,
        };
        let key = KEYS.iter().find(|k| k.0 == name).ok_or_else(|| format!("unknown key \"{name}\" in \"{text}\""))?.1;
        let mut modifiers = Modifiers::default();
        for part in parts {
            let slot = match part {
                "cmd" | "command" => &mut modifiers.cmd,
                "shift" => &mut modifiers.shift,
                "option" | "opt" | "alt" => &mut modifiers.option,
                "control" | "ctrl" => &mut modifiers.control,
                other => return Err(format!("unknown modifier \"{other}\" in \"{text}\"")),
            };
            if std::mem::replace(slot, true) {
                return Err(format!("modifier \"{part}\" is repeated in \"{text}\""));
            }
        }
        let function_key = name.len() > 1 && name.starts_with('f') && name[1..].parse::<u8>().is_ok();
        // 修飾キー無し・shift だけの普通のキーを取ると、その文字が打てなくなる
        if !(modifiers.cmd || modifiers.option || modifiers.control || function_key) {
            return Err(format!("\"{text}\" needs cmd, option or control"));
        }
        Ok(Self { modifiers, key })
    }
}

/// メニューに出す形（例: `⌘⌫`）。
impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.modifiers;
        for (on, symbol) in [(m.control, "⌃"), (m.option, "⌥"), (m.shift, "⇧"), (m.cmd, "⌘")] {
            if on {
                f.write_str(symbol)?;
            }
        }
        f.write_str(KEYS.iter().find(|k| k.1 == self.key).map_or("?", |k| k.2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_shows() {
        let key: Hotkey = "cmd+delete".parse().expect("既定のキー");
        assert_eq!((key.key, key.modifiers.cmd, key.modifiers.shift), (51, true, false));
        assert_eq!(key.to_string(), "⌘⌫");
        assert_eq!("Ctrl + Option + Space".parse::<Hotkey>().expect("空白と大文字").to_string(), "⌃⌥Space");
        assert_eq!("f13".parse::<Hotkey>().expect("ファンクションキー").key, 105);
    }

    #[test]
    fn a_pressed_key_becomes_a_setting() {
        let cmd = Modifiers { cmd: true, ..Modifiers::default() };
        assert_eq!(Hotkey::from_press(51, cmd).expect("使える").to_config().as_deref(), Some("cmd+delete"));
        assert!(Hotkey::from_press(0, Modifiers::default()).is_err()); // 文字が打てなくなる
        assert!(Hotkey::from_press(200, cmd).is_err()); // 知らないキー
        for (_, key, _) in KEYS {
            let all = Modifiers { cmd: true, shift: true, option: true, control: true };
            let hotkey = Hotkey::from_press(*key, all).expect("表のキー");
            assert_eq!(hotkey.to_config().and_then(|t| t.parse().ok()), Some(hotkey));
        }
    }

    #[test]
    fn refuses_what_would_block_typing() {
        for bad in ["", "a", "shift+a", "f", "delete", "cmd", "cmd+", "cmd+cmd+a", "hyper+a", "cmd+nokey"] {
            assert!(bad.parse::<Hotkey>().is_err(), "{bad}");
        }
    }
}
