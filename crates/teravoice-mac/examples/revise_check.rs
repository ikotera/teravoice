//! 話しながら入れた文章を、離した後にその場で直せることを、実際のアプリで確かめる。
//!
//! 合成のキー入力を送るので、GitHub Actions でだけ動かす（手元で動かすと、使っているアプリに入力が届く）。
#![allow(unsafe_code, clippy::unwrap_used)] // 実際のキーボードの代わりに CGEvent を送るため

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use teravoice_core::Hotkey;
use teravoice_mac::revise::{Outcome, revise};
use teravoice_mac::touch::Touch;
use teravoice_mac::{caret, hotkey, insert};

type P = *mut c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreateKeyboardEvent(source: P, keycode: u16, down: bool) -> P;
    fn CGEventSetFlags(event: P, flags: u64);
    fn CGEventPost(tap: u32, event: P);
    fn CGEventSourceCreate(state: i32) -> P;
    fn CGEventCreateMouseEvent(source: P, kind: u32, position: Point, button: u32) -> P;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}

/// ページの真ん中あたりをクリックして、入力欄にカーソルを置く。
fn click() {
    let position = Point { x: 500.0, y: 450.0 };
    for kind in [5, 1, 2] {
        // SAFETY: 公開 API。短い試験なので解放しない。
        unsafe { CGEventPost(0, CGEventCreateMouseEvent(CGEventSourceCreate(1), kind, position, 0)) };
        nap(100);
    }
}

const CMD: u64 = 1 << 20;
const PIECES: [&str; 3] = ["えーと来週の火曜日に大阪へ", "出頭するので新幹線の切符を", "予約しておいてもらえますか"];
const POLISHED: &str = "来週の火曜日に大阪へ出張するので、新幹線の切符を予約しておいてもらえますか？";

static TOUCH: LazyLock<Touch> = LazyLock::new(Touch::default);
/// ブラウザーの入力欄の内容。
static PAGE: Mutex<String> = Mutex::new(String::new());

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
    physical(55, true, CMD);
    physical(51, true, CMD);
    nap(200);
}
fn release() {
    physical(51, false, CMD);
    physical(55, false, 0);
    nap(200);
}

/// 入力欄に入った内容をサーバーに送るページ。
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
            let mut request = Vec::new();
            let mut buffer = [0; 4096];
            while let Ok(n) = stream.read(&mut buffer) {
                request.extend_from_slice(&buffer[..n]);
                if n == 0 || request.starts_with(b"GET") {
                    break;
                }
            }
            let request = String::from_utf8_lossy(&request).into_owned();
            let page = "<!doctype html><meta charset=utf-8><textarea id=t autofocus style=position:fixed;inset:0;width:100%;height:100%></textarea>\
                <script>const send=()=>fetch('/',{method:'POST',body:t.value||'(ready)'});\
                t.oninput=send;t.onfocus=()=>document.hasFocus()&&send();t.focus()</script>";
            if let Some((_, body)) = request.strip_prefix("POST").and_then(|r| r.split_once("\r\n\r\n")) {
                *PAGE.lock().unwrap() = body.into();
            }
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}",
                page.len()
            );
        }
    });
    url
}

fn run(program: &str, arguments: &[&str]) {
    println!("{program} {arguments:?}");
    let mut command = Command::new(program);
    command.args(arguments);
    std::thread::spawn(move || command.status()); // 起動を待たない
}

/// 前面の入力欄に、話しながら入れて、離してから直す。`read` は結果の読み方。
fn check(name: &str, bundle_id: &str, page: Option<&str>, read: &dyn Fn(i32) -> String) -> bool {
    println!("== {name}");
    for _ in 0..40 {
        if insert::frontmost().is_some_and(|t| t.bundle_id.as_deref() == Some(bundle_id)) {
            break;
        }
        nap(500);
    }
    let front = insert::frontmost().unwrap();
    println!("  最前面: {front:?}");
    nap(2000);
    if let Some(url) = page {
        for i in 0..40 {
            if PAGE.lock().unwrap().contains("(ready)") {
                break;
            }
            if i % 10 == 9 {
                run("open", &["-b", bundle_id, url]); // 初めての起動ではページが開かないことがある
                nap(3000);
            }
            click();
            nap(1000);
        }
    }
    nap(1000);
    press();
    let touches = TOUCH.count();
    caret::wake(&front);
    PIECES.iter().for_each(|p| {
        insert::type_text(p);
        nap(300);
    });
    release();
    nap(1500); // 整形の答えを待つ間
    let from = PIECES.concat();
    let started = Instant::now();
    let write = |text: &str| insert::type_text(text);
    let outcome = revise(front.pid, &from, POLISHED, write, || TOUCH.count() == touches);
    println!("  {outcome:?} {} ms", started.elapsed().as_millis());
    // 続けて押したまま直す（次を話し始めたとき）
    press();
    let again = revise(front.pid, POLISHED, &from, write, || TOUCH.count() == touches);
    release();
    println!("  押したまま: {again:?}");
    insert::type_text("。続き");
    nap(1000);
    let text = read(front.pid);
    println!("  結果: {text:?}");
    let ok = text.ends_with(&format!("{from}。続き"));
    // 利用者がキーを打ったら直さない
    physical(0, true, 0);
    physical(0, false, 0);
    let touched = revise(front.pid, "続き", "x", write, || TOUCH.count() == touches);
    println!("  {}（{touched:?}）", if ok { "成功" } else { "失敗" });
    ok && touched == Outcome::Touched
}

fn main() {
    if std::env::var_os("GITHUB_ACTIONS").is_none() {
        eprintln!("GitHub Actions でだけ動かす");
        std::process::exit(2);
    }
    let mtm = MainThreadMarker::new().unwrap();
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let key: Hotkey = "cmd+delete".parse().unwrap();
    TOUCH.released();
    hotkey::install(|down| if down { TOUCH.pressed() } else { TOUCH.released() }).unwrap();
    std::mem::forget(hotkey::register(key).unwrap());
    std::thread::spawn(|| {
        let mut failed = Vec::new();
        let mut note = |name: &'static str, ok: bool| {
            if !ok {
                failed.push(name);
            }
        };
        std::fs::write("/tmp/revise.txt", "").unwrap();
        run("open", &["-a", "TextEdit", "/tmp/revise.txt"]);
        note("TextEdit", check("TextEdit", "com.apple.TextEdit", None, &|pid| {
            match caret::text_before(pid, 200) {
                caret::Before::Text(text) => text,
                other => format!("{other:?}"),
            }
        }));

        let url = serve();
        let content = |_| PAGE.lock().unwrap().clone();
        run("open", &["-a", "Safari", &url]);
        note("Safari", check("Safari", "com.apple.Safari", Some(&url), &content));
        PAGE.lock().unwrap().clear();
        run("open", &["-na", "Google Chrome", "--args", "--no-first-run", "--no-default-browser-check", "--user-data-dir=/tmp/chrome", &url]);
        note("Chrome", check("Chrome", "com.google.Chrome", Some(&url), &content));

        let script = "#!/bin/zsh\nexport LANG=en_US.UTF-8\nsetopt combining_chars\nx=''\nvared -p '> ' x\nprint -r -- $x > /tmp/terminal.txt\nsleep 60\n";
        std::fs::write("/tmp/revise.command", script).unwrap();
        run("chmod", &["+x", "/tmp/revise.command"]);
        nap(300);
        run("open", &["-a", "Terminal", "/tmp/revise.command"]);
        note("Terminal", check("Terminal", "com.apple.Terminal", None, &|_| {
            physical(36, true, 0);
            physical(36, false, 0);
            nap(1000);
            std::fs::read_to_string("/tmp/terminal.txt").unwrap_or_default().trim().into()
        }));
        // 入力欄の無い所では、キーを送らない
        run("open", &["-a", "Finder", "/tmp"]);
        nap(4000);
        let finder = insert::frontmost().unwrap();
        let outcome = revise(finder.pid, "あ", "い", |_| (), || true);
        println!("== {finder:?}\n  {:?} {outcome:?}", caret::text_before(finder.pid, 1));
        note("Finder", outcome == Outcome::Mismatch);
        println!("失敗: {failed:?}");
        std::process::exit(i32::from(!failed.is_empty()));
    });
    std::panic::set_hook(Box::new(|info| {
        eprintln!("{info}");
        std::process::exit(1);
    }));
    app.run();
}
