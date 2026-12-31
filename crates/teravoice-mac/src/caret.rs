//! カーソルの前の文字を、アクセシビリティで読む。読めないアプリもある。
use crate::ffi::{self, P};
use crate::insert::Target;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::NSString;
use std::ffi::c_void;
use std::ptr::null_mut;

const RANGE: u32 = 4; // kAXValueCFRangeType
/// 答えないアプリを待つ上限（秒）。
const TIMEOUT: f32 = 0.3;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Range {
    location: isize,
    length: isize,
}

/// 作った・受け取った CF のオブジェクト。破棄するときに解放する。
struct Owned(P);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: 所有している参照を 1 回だけ解放する。null は作らない。
        unsafe { ffi::CFRelease(self.0) };
    }
}

fn owned(pointer: P) -> Option<Owned> {
    (!pointer.is_null()).then_some(Owned(pointer))
}

fn attribute(element: &Owned, name: &str) -> Option<Owned> {
    let name = NSString::from_str(name);
    let mut value = null_mut();
    // SAFETY: NSString は CFString と互換。value には所有権つきの参照が入る。
    let status = unsafe {
        ffi::AXUIElementCopyAttributeValue(element.0, Retained::as_ptr(&name).cast::<c_void>(), &mut value)
    };
    if status == 0 { owned(value) } else { None }
}

/// 後で `text_before` で読めるようにしておく。ブラウザーなどは、頼まれてから内容を出すまでに 2 秒ほどかかる。
pub fn wake(target: &Target) {
    let id = target.bundle_id.as_deref().unwrap_or_default();
    if matches!(text_before(target.pid, 1), Before::Text(_)) || NO_WAKE.iter().any(|prefix| id.starts_with(prefix)) {
        return;
    }
    // Electron のアプリは前者で応じる（ほかのアプリでは何も起きない）。Chromium のブラウザーは、エラーを返しつつ後者で応じる
    set(target.pid, "AXManualAccessibility");
    if CHROMIUM.iter().any(|prefix| id.starts_with(prefix)) {
        set(target.pid, "AXEnhancedUserInterface");
    }
}

/// VS Code とその派生は、頼むと画面読み上げ用の表示に変わってしまう。
const NO_WAKE: [&str; 3] = ["com.microsoft.VSCode", "com.todesktop.", "com.exafunction.windsurf"];

const CHROMIUM: [&str; 7] = [
    "com.google.Chrome",
    "com.microsoft.edgemac",
    "com.brave.Browser",
    "com.vivaldi.Vivaldi",
    "com.operasoftware.Opera",
    "company.thebrowser.",
    "org.chromium.",
];

fn set(pid: i32, name: &str) {
    let name = NSString::from_str(name);
    // SAFETY: 公開 API。作った参照は Owned が解放する。kCFBooleanTrue は定数。
    unsafe {
        if let Some(app) = owned(ffi::AXUIElementCreateApplication(pid)) {
            ffi::AXUIElementSetMessagingTimeout(app.0, TIMEOUT);
            ffi::AXUIElementSetAttributeValue(app.0, Retained::as_ptr(&name).cast::<c_void>(), ffi::kCFBooleanTrue);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Before {
    /// カーソルの前の文字。文字を選択しているときは空。
    Text(String),
    /// 選ばれているのは、文字を入れる欄ではない（一覧・ボタンなど）。
    NotText,
    /// 何が選ばれているかを答えないアプリ。
    Unknown,
}

/// 入力欄のカーソルの前にある `length`（UTF-16 の数）文字を読む。
pub fn text_before(pid: i32, length: usize) -> Before {
    // SAFETY: 公開 API。作った参照は Owned が解放する。
    let Some(app) = owned(unsafe { ffi::AXUIElementCreateApplication(pid) }) else { return Before::Unknown };
    unsafe { ffi::AXUIElementSetMessagingTimeout(app.0, TIMEOUT) };
    let Some(field) = attribute(&app, "AXFocusedUIElement") else { return Before::Unknown };
    unsafe { ffi::AXUIElementSetMessagingTimeout(field.0, TIMEOUT) };
    read(&field, length).map_or(Before::NotText, Before::Text)
}

fn read(field: &Owned, length: usize) -> Option<String> {
    let selected = attribute(field, "AXSelectedTextRange")?;
    let mut caret = Range::default();
    // SAFETY: 種類が違えば false が返り、caret は変わらない。
    if !unsafe { ffi::AXValueGetValue(selected.0, RANGE, (&raw mut caret).cast()) } {
        return None;
    }
    if caret.length > 0 {
        return Some(String::new());
    }
    let length = isize::try_from(length).ok()?.min(caret.location);
    let range = Range { location: caret.location - length, length };
    // SAFETY: range は呼び出しの間有効。
    let range = owned(unsafe { ffi::AXValueCreate(RANGE, (&raw const range).cast()) })?;
    let name = NSString::from_str("AXStringForRange");
    let mut value = null_mut();
    // SAFETY: attribute と同じ。
    let status = unsafe {
        ffi::AXUIElementCopyParameterizedAttributeValue(
            field.0,
            Retained::as_ptr(&name).cast::<c_void>(),
            range.0,
            &mut value,
        )
    };
    if status != 0 {
        return None;
    }
    // SAFETY: 所有権つきの参照。CF のオブジェクトは Objective-C のオブジェクトとして扱える。
    let value = unsafe { Retained::from_raw(value.cast::<AnyObject>()) }?;
    value.downcast::<NSString>().ok().map(|s| s.to_string())
}
