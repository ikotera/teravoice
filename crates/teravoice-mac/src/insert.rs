//! カーソルの位置に文字を入れる。
//!
//! 利用者はショートカットの修飾キーを押したままのことがあるので、送るイベントの修飾キーは毎回明示する。
//! 削除のキーは、整形の結果に直すとき（`Editor`）だけ使う（PLAN §4.5）。
use crate::ffi::{self, P};
use crate::on_main;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardContentsOptions, NSPasteboardItem, NSPasteboardWriting, NSWorkspace};
use objc2_foundation::{NSArray, NSData, NSString};
use std::time::{Duration, Instant};

const PRIVATE_STATE: i32 = -1; // kCGEventSourceStatePrivate: 実際のキーボードの修飾キーと混ぜない
/// イベントを入れる位置（kCGAnnotatedSessionEventTap）。HID（0）やセッション（1）の入口に入れると、修飾キー無しの
/// イベントで「cmd が離れた」と OS が記録し、押している間だけの録音がそこで終わってしまう（examples/insert_check.rs）。
const TAP: u32 = 2;
const FLAG_COMMAND: u64 = 1 << 20;
const KEY_SPACE: u16 = 49;
const KEY_V: u16 = 9;
const KEY_DELETE: u16 = 51;
const KEY_LEFT: u16 = 123;
const KEY_RIGHT: u16 = 124;
/// 実際の矢印キーに付いている印（kCGEventFlagMaskNumericPad・SecondaryFn）。
const FLAG_ARROW: u64 = 1 << 21 | 1 << 23;
/// 1 つのイベントに載せる UTF-16 の長さ。これを超えると切り捨てるアプリがある。
const CHUNK: usize = 20;

/// 文字を入れる相手。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub pid: i32,
    pub bundle_id: Option<String>,
}

/// 最前面のアプリ。メインスレッド以外から呼ぶ。
pub fn frontmost() -> Option<Target> {
    on_main(|| {
        let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        Some(Target { pid: app.processIdentifier(), bundle_id: app.bundleIdentifier().map(|id| id.to_string()) })
    })
    .flatten()
}

/// パスワード欄などで、保護された入力が有効か。
pub fn is_secure_input() -> bool {
    // SAFETY: 引数の無い問い合わせ。
    unsafe { ffi::IsSecureEventInputEnabled() != 0 }
}

struct Source(P);

impl Source {
    fn new() -> Self {
        // SAFETY: 公開 API。破棄するときに解放する。
        Self(unsafe { ffi::CGEventSourceCreate(PRIVATE_STATE) })
    }

    fn key(&self, key: u16, down: bool, flags: u64, text: &[u16]) {
        // SAFETY: 作ったイベントを送って解放する。text は呼び出しの間有効。
        unsafe {
            let event = ffi::CGEventCreateKeyboardEvent(self.0, key, down);
            if event.is_null() {
                return;
            }
            ffi::CGEventSetFlags(event, flags);
            if !text.is_empty() {
                ffi::CGEventKeyboardSetUnicodeString(event, text.len(), text.as_ptr());
            }
            ffi::CGEventPost(TAP, event);
            ffi::CFRelease(event);
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: 自分で作った参照を 1 回だけ解放する。
            unsafe { ffi::CFRelease(self.0) };
        }
    }
}

/// 文字をキー入力として送る。
pub fn type_text(text: &str) {
    let source = Source::new();
    for (i, chunk) in chunks(text).iter().enumerate() {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
        source.key(KEY_SPACE, true, 0, chunk);
        source.key(KEY_SPACE, false, 0, chunk);
    }
}

/// 制御文字を除き、1 文字を分割しないように区切る。
fn chunks(text: &str) -> Vec<Vec<u16>> {
    let mut chunks: Vec<Vec<u16>> = Vec::new();
    for c in text.chars().filter(|c| !c.is_control()) {
        let mut buffer = [0; 2];
        let units = c.encode_utf16(&mut buffer);
        match chunks.last_mut() {
            Some(last) if last.len() + units.len() <= CHUNK => last.extend_from_slice(units),
            _ => chunks.push(units.to_vec()),
        }
    }
    chunks
}

/// 入れた文章の一部を直すためのキー操作。
pub struct Editor(Source);

impl Default for Editor {
    fn default() -> Self {
        Self(Source::new())
    }
}

impl Editor {
    fn press(&self, key: u16, flags: u64) {
        self.0.key(key, true, flags, &[]);
        self.0.key(key, false, flags, &[]);
    }
    pub fn left(&self) {
        self.press(KEY_LEFT, FLAG_ARROW);
    }
    pub fn right(&self) {
        self.press(KEY_RIGHT, FLAG_ARROW);
    }
    /// カーソルの前の 1 文字を消す。
    pub fn delete(&self) {
        self.press(KEY_DELETE, 0);
    }
}

type Saved = Vec<Vec<(String, Vec<u8>)>>;

/// クリップボードを使って貼り付ける。1 回の録音の間に使い回し、終わったら元の内容に戻す。
#[derive(Default)]
pub struct Paster {
    saved: Option<Saved>,
    written: isize,
    last: Option<Instant>,
}

impl Paster {
    pub fn paste(&mut self, text: &str) {
        self.settle(Duration::from_millis(150)); // 前の貼り付けをアプリが読み終えるのを待つ
        let keep = self.saved.is_none();
        let text = text.to_owned();
        if let Some((saved, written)) = on_main(move || (keep.then(save), write(&text))) {
            if let Some(saved) = saved {
                self.saved = Some(saved);
            }
            self.written = written;
        }
        let source = Source::new();
        source.key(KEY_V, true, FLAG_COMMAND, &[]);
        source.key(KEY_V, false, FLAG_COMMAND, &[]);
        self.last = Some(Instant::now());
    }

    /// 最後の貼り付けをアプリが済ませるまで待つ。続けてカーソルを動かすときに使う。
    pub fn wait(&self) {
        self.settle(Duration::from_millis(150));
    }

    /// 元の内容に戻す。その間に利用者が何かをコピーしていたら触らない。
    pub fn restore(&mut self) {
        let Some(saved) = self.saved.take() else { return };
        self.settle(Duration::from_millis(400));
        let written = self.written;
        on_main(move || {
            if NSPasteboard::generalPasteboard().changeCount() == written {
                put_back(&saved);
            }
        });
    }

    fn settle(&self, wait: Duration) {
        if let Some(last) = self.last {
            std::thread::sleep(wait.saturating_sub(last.elapsed()));
        }
    }
}

fn save() -> Saved {
    let Some(items) = NSPasteboard::generalPasteboard().pasteboardItems() else { return Vec::new() };
    items
        .iter()
        .map(|item| {
            let types = item.types();
            types.iter().filter_map(|t| Some((t.to_string(), item.dataForType(&t)?.to_vec()))).collect()
        })
        .collect()
}

/// 履歴のアプリに「一時的なもの」と知らせる印（nspasteboard.org の慣習）を付け、他の端末にも送らない。
fn write(text: &str) -> isize {
    let board = NSPasteboard::generalPasteboard();
    board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
    let item = NSPasteboardItem::new();
    item.setString_forType(&NSString::from_str(text), &NSString::from_str("public.utf8-plain-text"));
    for mark in ["org.nspasteboard.TransientType", "org.nspasteboard.ConcealedType", "org.nspasteboard.AutoGeneratedType"] {
        item.setString_forType(&NSString::from_str(""), &NSString::from_str(mark));
    }
    board.writeObjects(&NSArray::from_retained_slice(&[ProtocolObject::from_retained(item)]));
    board.changeCount()
}

fn put_back(saved: &Saved) {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    let items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = saved
        .iter()
        .map(|types| {
            let item = NSPasteboardItem::new();
            for (kind, data) in types {
                item.setData_forType(&NSData::with_bytes(data), &NSString::from_str(kind));
            }
            ProtocolObject::from_retained(item)
        })
        .collect();
    if !items.is_empty() {
        board.writeObjects(&NSArray::from_retained_slice(&items));
    }
}

/// 利用者の操作で、文字をクリップボードに置く。メインスレッドで呼ぶ。
pub fn copy(text: &str) {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    board.setString_forType(&NSString::from_str(text), &NSString::from_str("public.utf8-plain-text"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_split_without_breaking_a_character() {
        let lengths = |s: &str| chunks(s).iter().map(Vec::len).collect::<Vec<_>>();
        assert_eq!(lengths(&"あ".repeat(41)), [20, 20, 1]);
        assert_eq!(lengths(&format!("{}😀", "あ".repeat(19))), [19, 2]);
        assert_eq!(lengths(""), []);
        let text = "改行\nタブ\t混じり😀です";
        assert_eq!(String::from_utf16(&chunks(text).concat()).expect("正しい UTF-16"), "改行タブ混じり😀です");
    }
}
