//! C API の宣言。引数・戻り値は Apple の公開ヘッダーに合わせる（terahid の ffi.rs を元にした）。
use std::ffi::c_void;

pub type P = *mut c_void;

#[repr(C)]
pub struct EventTypeSpec {
    pub event_class: u32,
    pub event_kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HotKeyId {
    pub signature: u32,
    pub id: u32,
}

pub type CarbonHandler = extern "C" fn(P, P, P) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    pub fn GetApplicationEventTarget() -> P;
    pub fn InstallEventHandler(
        target: P,
        handler: CarbonHandler,
        count: usize,
        list: *const EventTypeSpec,
        user_data: P,
        out_ref: *mut P,
    ) -> i32;
    pub fn GetEventKind(event: P) -> u32;
    pub fn RegisterEventHotKey(key: u32, modifiers: u32, id: HotKeyId, target: P, options: u32, out: *mut P) -> i32;
    pub fn UnregisterEventHotKey(hotkey: P) -> i32;
    pub fn IsSecureEventInputEnabled() -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGEventCreateKeyboardEvent(source: P, keycode: u16, key_down: bool) -> P;
    pub fn CGEventKeyboardSetUnicodeString(event: P, length: usize, string: *const u16);
    pub fn CGEventSetFlags(event: P, flags: u64);
    pub fn CGEventPost(tap: u32, event: P);
    pub fn CGEventSourceCreate(state: i32) -> P;
    pub fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
    pub fn CGEventSourceFlagsState(state: i32) -> u64;
    pub fn CGEventSourceCounterForEventType(state: i32, event_type: u32) -> u32;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    pub fn AXIsProcessTrusted() -> bool;
    pub fn AXIsProcessTrustedWithOptions(options: P) -> bool;
    pub static kAXTrustedCheckOptionPrompt: P;
    pub fn AXUIElementCreateApplication(pid: i32) -> P;
    pub fn AXUIElementSetMessagingTimeout(element: P, seconds: f32) -> i32;
    pub fn AXUIElementCopyAttributeValue(element: P, attribute: *const c_void, value: *mut P) -> i32;
    pub fn AXUIElementSetAttributeValue(element: P, attribute: *const c_void, value: P) -> i32;
    pub fn AXUIElementCopyParameterizedAttributeValue(
        element: P,
        attribute: *const c_void,
        parameter: P,
        value: *mut P,
    ) -> i32;
    pub fn AXValueCreate(kind: u32, value: *const c_void) -> P;
    pub fn AXValueGetValue(value: P, kind: u32, out: *mut c_void) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub fn CFRelease(object: P);
    pub fn CFDictionaryCreate(
        alloc: P,
        keys: *const P,
        values: *const P,
        count: isize,
        key_callbacks: *const u8,
        value_callbacks: *const u8,
    ) -> P;
    pub static kCFBooleanTrue: P;
    pub static kCFTypeDictionaryKeyCallBacks: u8;
    pub static kCFTypeDictionaryValueCallBacks: u8;
}

#[repr(C)]
pub struct AudioPropertyAddress {
    pub selector: u32,
    pub scope: u32,
    pub element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    pub fn AudioObjectGetPropertyDataSize(
        object: u32,
        address: *const AudioPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    pub fn AudioObjectGetPropertyData(
        object: u32,
        address: *const AudioPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: P,
    ) -> i32;
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}
