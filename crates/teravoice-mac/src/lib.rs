//! macOS 固有の処理。OS の C API を呼ぶため、このクレートでは unsafe を許可する（各呼び出しに理由を書く）。
#![allow(unsafe_code)]

pub mod activity;
pub mod caret;
mod ffi;
pub mod hotkey;
pub mod insert;
pub mod login;
pub mod mic;
pub mod permissions;
pub mod revise;
pub mod secrets;
pub mod touch;

/// メインスレッドで実行して結果を待つ。AppKit の状態を他のスレッドから読むときに使う。
/// メインスレッドから呼ぶと固まるので呼ばないこと。
fn on_main<T: Send>(work: impl FnOnce() -> T + Send) -> Option<T> {
    let mut result = None;
    dispatch2::DispatchQueue::main().exec_sync(|| result = Some(work()));
    result
}
