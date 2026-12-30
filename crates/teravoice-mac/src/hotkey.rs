//! ショートカットの押下と解放（Carbon の `RegisterEventHotKey`。許可は要らない）。
//! 登録した組み合わせは、起動中はどのアプリにも届かなくなる。
use crate::ffi::{self, P};
use std::ptr::null_mut;
use std::sync::OnceLock;
use teravoice_core::Hotkey;

const CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const PRESSED: u32 = 5;
const RELEASED: u32 = 6;
const HID_STATE: i32 = 1; // kCGEventSourceStateHIDSystemState: 実際のキーボードの状態

static HANDLER: OnceLock<Box<dyn Fn(bool) + Send + Sync>> = OnceLock::new();

pub struct Registration(P);

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: RegisterEventHotKey が返した参照を 1 回だけ解除する。
        unsafe { ffi::UnregisterEventHotKey(self.0) };
    }
}

extern "C" fn on_event(_next: P, event: P, _user: P) -> i32 {
    // SAFETY: Carbon が渡した有効なイベント。
    let kind = unsafe { ffi::GetEventKind(event) };
    if let Some(handler) = HANDLER.get() {
        handler(kind == PRESSED);
    }
    0 // 処理した
}

/// 押下（true）と解放（false）を受け取る関数を決める。プロセスで 1 回だけ、メインスレッドで呼ぶ。
pub fn install(handler: impl Fn(bool) + Send + Sync + 'static) -> Result<(), i32> {
    if HANDLER.set(Box::new(handler)).is_err() {
        return Ok(());
    }
    let kinds = [PRESSED, RELEASED].map(|event_kind| ffi::EventTypeSpec { event_class: CLASS_KEYBOARD, event_kind });
    let mut out = null_mut();
    // SAFETY: 公開 API。kinds は呼び出しの間有効。
    let status = unsafe {
        ffi::InstallEventHandler(ffi::GetApplicationEventTarget(), on_event, kinds.len(), kinds.as_ptr(), null_mut(), &mut out)
    };
    if status == 0 { Ok(()) } else { Err(status) }
}

/// 登録する。メインスレッドで呼ぶ。Err は OS のエラー番号（-9878 は他のアプリが使用中）。
pub fn register(hotkey: Hotkey) -> Result<Registration, i32> {
    let m = hotkey.modifiers;
    let modifiers = [(m.cmd, 1 << 8), (m.shift, 1 << 9), (m.option, 1 << 11), (m.control, 1 << 12)];
    let modifiers = modifiers.iter().filter(|(on, _)| *on).map(|(_, bit)| bit).sum::<u32>();
    let id = ffi::HotKeyId { signature: u32::from_be_bytes(*b"tvox"), id: 1 };
    let mut out = null_mut();
    // SAFETY: 公開 API。out は出力先。
    let status = unsafe {
        ffi::RegisterEventHotKey(u32::from(hotkey.key), modifiers, id, ffi::GetApplicationEventTarget(), 0, &mut out)
    };
    if status == 0 { Ok(Registration(out)) } else { Err(status) }
}

/// ショートカットのキーが今すべて押されているか。修飾キーを先に離すと解放の通知が来ないので、録音中はこれを見る。
pub fn is_held(hotkey: Hotkey) -> bool {
    let m = hotkey.modifiers;
    let needed = [(m.shift, 1 << 17), (m.control, 1 << 18), (m.option, 1 << 19), (m.cmd, 1 << 20)];
    let needed = needed.iter().filter(|(on, _)| *on).map(|(_, bit)| bit).sum::<u64>();
    // SAFETY: 状態を読むだけの公開 API。
    unsafe {
        ffi::CGEventSourceKeyState(HID_STATE, hotkey.key) && ffi::CGEventSourceFlagsState(HID_STATE) & needed == needed
    }
}
