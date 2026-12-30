//! ショートカットを押したまま文字を入れても、押している状態が保たれ、文字がそのまま入ることを確かめる。
//!
//! 合成のキー入力を送るので、GitHub Actions でだけ動かす（手元で動かすと、使っているアプリに入力が届く）。
#![allow(unsafe_code, clippy::unwrap_used)] // 実際のキーボードの代わりに CGEvent を送るため

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSMenu, NSMenuItem, NSPasteboard, NSTextView,
    NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::Mutex;
use std::time::Duration;
use teravoice_core::Hotkey;
use teravoice_mac::{hotkey, insert};

type P = *mut c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreateKeyboardEvent(source: P, keycode: u16, down: bool) -> P;
    fn CGEventSetFlags(event: P, flags: u64);
    fn CGEventPost(tap: u32, event: P);
    fn CGEventSourceCreate(state: i32) -> P;
}

const CMD: u64 = 1 << 20;
const KEY_CMD: u16 = 55;
const KEY_DELETE: u16 = 51;

static EVENTS: Mutex<Vec<bool>> = Mutex::new(Vec::new());
thread_local! {
    static VIEW: RefCell<Option<(Retained<NSTextView>, Retained<NSWindow>)>> = const { RefCell::new(None) };
}

fn nap(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// 実際のキーボードの代わり（HID の入口に送る）。
fn physical(key: u16, down: bool, flags: u64) {
    // SAFETY: 公開 API。短い試験なので解放しない。
    unsafe {
        let event = CGEventCreateKeyboardEvent(CGEventSourceCreate(1), key, down);
        CGEventSetFlags(event, flags);
        CGEventPost(0, event);
    }
    nap(50);
}

fn press() {
    physical(KEY_CMD, true, CMD);
    physical(KEY_DELETE, true, CMD);
    nap(200);
}

fn events() -> Vec<bool> {
    std::mem::take(&mut *EVENTS.lock().unwrap())
}

fn on_main<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    let mut result = None;
    dispatch2::DispatchQueue::main().exec_sync(|| result = Some(work()));
    result.unwrap()
}

fn content() -> String {
    nap(300);
    on_main(|| VIEW.with(|v| v.borrow().as_ref().unwrap().0.string().to_string()))
}

fn clear() {
    on_main(|| VIEW.with(|v| v.borrow().as_ref().unwrap().0.setString(&NSString::from_str(""))));
}

fn main() {
    if std::env::var_os("GITHUB_ACTIONS").is_none() {
        eprintln!("GitHub Actions でだけ動かす");
        std::process::exit(2);
    }
    let mtm = MainThreadMarker::new().unwrap();
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let frame = NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(500.0, 300.0));
    let view = NSTextView::initWithFrame(NSTextView::alloc(mtm), frame);
    // SAFETY: 標準の初期化子。窓は終わるまで保持する。
    let window = unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            NSWindowStyleMask::Titled,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window
    };
    window.setContentView(Some(&view));
    window.makeKeyAndOrderFront(None);
    window.makeFirstResponder(Some(&view));
    // cmd+V は Edit メニューの Paste を通して届く
    let (bar, edit, holder) = (NSMenu::new(mtm), NSMenu::new(mtm), NSMenuItem::new(mtm));
    // SAFETY: paste: は NSTextView が受ける標準のアクション。
    unsafe {
        edit.addItemWithTitle_action_keyEquivalent(
            &NSString::from_str("Paste"),
            Some(sel!(paste:)),
            &NSString::from_str("v"),
        );
    }
    holder.setSubmenu(Some(&edit));
    bar.addItem(&holder);
    app.setMainMenu(Some(&bar));
    VIEW.with(|v| *v.borrow_mut() = Some((view, window)));

    let key: Hotkey = "cmd+delete".parse().unwrap();
    hotkey::install(|down| EVENTS.lock().unwrap().push(down)).unwrap();
    std::mem::forget(hotkey::register(key).unwrap());
    std::thread::spawn(move || {
        nap(1500);
        #[allow(deprecated)]
        on_main(|| {
            NSApplication::sharedApplication(MainThreadMarker::new().unwrap()).activateIgnoringOtherApps(true);
        });
        nap(1000);
        let front = insert::frontmost().unwrap();
        println!("最前面: {front:?}");
        assert_eq!(front.pid, std::process::id() as i32, "試験の窓が最前面");

        println!("押したまま文字を送る");
        press();
        assert_eq!(events(), [true]);
        for text in ["今日は", "晴れです。", "これは二十文字を超える長い文字列なので二回に分けて送られます😀"] {
            insert::type_text(text);
            nap(200);
            assert!(hotkey::is_held(key), "「{text}」の後も押している");
        }
        assert_eq!(events(), [], "解放の通知は来ない");
        assert_eq!(content(), "今日は晴れです。これは二十文字を超える長い文字列なので二回に分けて送られます😀");

        println!("cmd だけ先に離す");
        physical(KEY_CMD, false, 0);
        nap(100);
        assert!(!hotkey::is_held(key), "離したと分かる");
        physical(KEY_DELETE, false, 0);
        events();
        clear();

        println!("押したまま貼り付ける");
        on_main(|| insert::copy("元の内容"));
        press();
        events();
        let mut paster = insert::Paster::default();
        for text in ["貼り付け", "その二"] {
            paster.paste(text);
            nap(200);
            assert!(hotkey::is_held(key), "「{text}」の後も押している");
        }
        assert_eq!(events(), []);
        assert_eq!(content(), "貼り付けその二");
        paster.restore();
        let board = on_main(|| {
            let kind = NSString::from_str("public.utf8-plain-text");
            NSPasteboard::generalPasteboard().stringForType(&kind).map(|s| s.to_string())
        });
        assert_eq!(board.as_deref(), Some("元の内容"));
        physical(KEY_DELETE, false, CMD);
        physical(KEY_CMD, false, 0);
        nap(100);
        assert_eq!(events(), [false], "delete を先に離すと通知が来る");

        println!("離した後に文字を送る");
        clear();
        insert::type_text("離した後");
        assert_eq!(content(), "離した後");
        println!("すべて成功");
        std::process::exit(0);
    });
    std::panic::set_hook(Box::new(|info| {
        eprintln!("{info}");
        std::process::exit(1);
    }));
    app.run();
}
