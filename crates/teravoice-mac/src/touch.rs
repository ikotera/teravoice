//! 録音の後に、利用者がキーを打ったかクリックしたか。入れた文字を直す前に、カーソルが動いていないことを確かめる。
//! 数だけを見て、どのキーかは調べない（許可も要らない）。自分が送るキーは数に入らない。
use crate::ffi;
use std::sync::{Mutex, MutexGuard, PoisonError};

const HID_STATE: i32 = 1; // kCGEventSourceStateHIDSystemState
const KEY_DOWN: u32 = 10;
const MOUSE_DOWNS: [u32; 3] = [1, 3, 25]; // 左・右・その他のボタン

#[derive(Default)]
struct State {
    /// ショートカット以外で押されたキーの数（押している間は増やさない）。
    keys: u32,
    /// 最後に離した時のキーの数。None はショートカットを押している間。
    since: Option<u32>,
}

#[derive(Default)]
pub struct Touch(Mutex<State>);

fn counter(kind: u32) -> u32 {
    // SAFETY: 数を読むだけの公開 API。
    unsafe { ffi::CGEventSourceCounterForEventType(HID_STATE, kind) }
}

impl Touch {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// ショートカットが押された。ここから離すまでのキーは、その自動の繰り返しとみなす。
    pub fn pressed(&self) {
        let mut state = self.state();
        if let Some(since) = state.since.take() {
            // 押したキー自身の 1 回を引く
            state.keys = state.keys.wrapping_add(counter(KEY_DOWN).wrapping_sub(since).saturating_sub(1));
        }
    }

    /// ショートカットが離された。
    pub fn released(&self) {
        self.state().since = Some(counter(KEY_DOWN));
    }

    /// 前と違う値なら、その間に利用者が何かした。
    pub fn count(&self) -> u32 {
        let state = self.state();
        let keys = state.since.map_or(0, |since| counter(KEY_DOWN).wrapping_sub(since));
        MOUSE_DOWNS.iter().fold(state.keys.wrapping_add(keys), |sum, kind| sum.wrapping_add(counter(*kind)))
    }
}
