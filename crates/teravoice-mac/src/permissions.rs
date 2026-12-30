//! 許可の判定と案内。`request_*` だけが macOS のダイアログを出す。
use crate::ffi;
use objc2::runtime::Bool;
use objc2::{class, msg_send};
use objc2_foundation::NSString;
use std::ptr::null_mut;

pub const MICROPHONE_PANE: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone";
pub const ACCESSIBILITY_PANE: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Granted,
    Denied,
    NotAsked,
}

fn audio() -> objc2::rc::Retained<NSString> {
    NSString::from_str("soun") // AVMediaTypeAudio
}

pub fn microphone() -> Access {
    // SAFETY: AVCaptureDevice の公開のクラスメソッド。NSInteger を返す。
    let status: isize = unsafe { msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: &*audio()] };
    match status {
        3 => Access::Granted,
        0 => Access::NotAsked,
        _ => Access::Denied,
    }
}

/// まだ聞いていなければ、マイクの許可のダイアログを出す。答えは `done` に届く（任意のスレッド）。
pub fn request_microphone(done: impl Fn() + Send + 'static) {
    let block = block2::RcBlock::new(move |_granted: Bool| done());
    // SAFETY: 公開のクラスメソッド。ブロックは AVFoundation が複製して保持する。
    unsafe {
        let _: () = msg_send![class!(AVCaptureDevice), requestAccessForMediaType: &*audio(), completionHandler: &*block];
    }
}

pub fn accessibility() -> bool {
    // SAFETY: 引数の無い問い合わせ。
    unsafe { ffi::AXIsProcessTrusted() }
}

/// 許可が無ければ、システム設定へ案内するダイアログを出す。
pub fn request_accessibility() {
    // SAFETY: 公開 API。辞書は作って直後に解放する。
    unsafe {
        let options = ffi::CFDictionaryCreate(
            null_mut(),
            &ffi::kAXTrustedCheckOptionPrompt,
            &ffi::kCFBooleanTrue,
            1,
            &raw const ffi::kCFTypeDictionaryKeyCallBacks,
            &raw const ffi::kCFTypeDictionaryValueCallBacks,
        );
        ffi::AXIsProcessTrustedWithOptions(options);
        if !options.is_null() {
            ffi::CFRelease(options);
        }
    }
}
