//! メニューバーの項目（objc2 で AppKit を直接。terahid の ui.rs を元にした）。文言は `teravoice_core::text` から出す。
#![allow(unsafe_code)] // objc2 の AppKit の呼び出し（target-action）のため

use crate::controller::{self, Message, status};
use crate::{files, settings};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSControlStateValueOff, NSControlStateValueOn, NSImage, NSMenu,
    NSMenuDelegate, NSMenuItem, NSStatusBar, NSStatusItem, NSWorkspace,
};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSString, NSURL};
use std::cell::RefCell;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;
use teravoice_core::{Config, EngineKind, InsertMethod, InsertTiming, Phase, PolishWith, text, version_label};
use teravoice_mac::permissions::{self, Access};
use teravoice_mac::{hotkey, insert};

pub const ENGINES: [(EngineKind, &str); 5] = [
    (EngineKind::Kanaria, text::ENGINE_KANARIA),
    (EngineKind::Apple, text::ENGINE_APPLE),
    (EngineKind::Gemini, text::ENGINE_GEMINI),
    (EngineKind::OpenAi, text::ENGINE_OPENAI),
    (EngineKind::Test, text::ENGINE_TEST),
];
pub const POLISHES: [(PolishWith, &str); 4] = [
    (PolishWith::Off, text::POLISH_OFF),
    (PolishWith::Claude, text::POLISH_CLAUDE),
    (PolishWith::Gemini, text::POLISH_GEMINI),
    (PolishWith::OpenAi, text::POLISH_OPENAI),
];
pub const INSERTS: [(InsertMethod, InsertTiming, &str); 3] = [
    (InsertMethod::Type, InsertTiming::WhileSpeaking, text::INSERT_TYPE),
    (InsertMethod::Paste, InsertTiming::WhileSpeaking, text::INSERT_PASTE),
    (InsertMethod::Paste, InsertTiming::OnRelease, text::INSERT_ON_RELEASE),
];

/// いまの設定が `INSERTS` のどれに当たるか。離した後に入れるときは、常に貼り付ける。
pub fn insert_index(config: &Config) -> Option<usize> {
    INSERTS.iter().position(|(method, timing, _)| {
        config.insert.timing == *timing && (config.insert.method == *method || *timing == InsertTiming::OnRelease)
    })
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

struct Ui {
    config: Config,
    config_error: Option<String>,
    hotkey_error: Option<String>,
    hotkey: Option<hotkey::Registration>,
    check: bool,
    sender: Sender<Message>,
    item: Retained<NSStatusItem>,
    state: Retained<NSMenuItem>,
    note: Retained<NSMenuItem>,
    engines: Vec<Retained<NSMenuItem>>,
    inserts: Vec<Retained<NSMenuItem>>,
    polishes: Vec<Retained<NSMenuItem>>,
    copy: Retained<NSMenuItem>,
    microphone: Retained<NSMenuItem>,
    accessibility: Retained<NSMenuItem>,
    symbol: &'static str,
    _target: Retained<MenuTarget>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TeravoiceMenuTarget"]
    #[ivars = ()]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(chooseEngine:))]
        fn choose_engine(&self, sender: &NSMenuItem) {
            if let Some((engine, _)) = usize::try_from(sender.tag()).ok().and_then(|i| ENGINES.get(i)) {
                change(|config| config.engine = *engine);
            }
        }
        #[unsafe(method(chooseInsert:))]
        fn choose_insert(&self, sender: &NSMenuItem) {
            if let Some((method, timing, _)) = usize::try_from(sender.tag()).ok().and_then(|i| INSERTS.get(i)) {
                change(|config| (config.insert.method, config.insert.timing) = (*method, *timing));
            }
        }
        #[unsafe(method(choosePolish:))]
        fn choose_polish(&self, sender: &NSMenuItem) {
            if let Some((polish, _)) = usize::try_from(sender.tag()).ok().and_then(|i| POLISHES.get(i)) {
                change(|config| config.polish = *polish);
            }
        }
        #[unsafe(method(copyLast:))]
        fn copy_last(&self, _sender: Option<&AnyObject>) {
            insert::copy(&status().last);
        }
        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            settings::open();
        }
        #[unsafe(method(openConfig:))]
        fn open_config(&self, _sender: Option<&AnyObject>) {
            let path = files::config_path();
            if !path.exists() {
                let _ = files::save_config(&Config::default());
            }
            NSWorkspace::sharedWorkspace().openURL(&NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy())));
        }
        #[unsafe(method(reloadConfig:))]
        fn reload_config(&self, _sender: Option<&AnyObject>) {
            apply(files::read_config());
        }
        #[unsafe(method(openLog:))]
        fn open_log(&self, _sender: Option<&AnyObject>) {
            files::log("log opened"); // まだ無ければ作る
            let url = NSURL::fileURLWithPath(&NSString::from_str(&files::log_path().to_string_lossy()));
            NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
        }
        #[unsafe(method(allowMicrophone:))]
        fn allow_microphone(&self, _sender: Option<&AnyObject>) {
            if permissions::microphone() == Access::NotAsked {
                ask_microphone();
            } else {
                open_pane(permissions::MICROPHONE_PANE);
            }
        }
        #[unsafe(method(allowAccessibility:))]
        fn allow_accessibility(&self, _sender: Option<&AnyObject>) {
            permissions::request_accessibility(); // 一覧にこのアプリを載せる
            open_pane(permissions::ACCESSIBILITY_PANE);
        }
        #[unsafe(method(quitApp:))]
        fn quit_app(&self, _sender: Option<&AnyObject>) {
            quit();
        }
    }

    unsafe impl NSObjectProtocol for MenuTarget {}

    unsafe impl NSMenuDelegate for MenuTarget {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, _menu: &NSMenu) {
            refresh();
        }
    }
);

fn open_pane(url: &str) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

fn ask_microphone() {
    permissions::request_microphone(|| dispatch2::DispatchQueue::main().exec_async(refresh));
}

fn menu_item(mtm: MainThreadMarker, title: &str, action: Option<(Sel, &MenuTarget)>, key: &str) -> Retained<NSMenuItem> {
    // SAFETY: 標準の初期化子。action は MenuTarget に定義したセレクタ。
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            action.map(|(selector, _)| selector),
            &NSString::from_str(key),
        )
    };
    match action {
        // SAFETY: target は UI が保持し、メニューより長く生きる。
        Some((_, target)) => unsafe { item.setTarget(Some(target)) },
        None => item.setEnabled(false),
    }
    item
}

fn submenu(mtm: MainThreadMarker, title: &str, items: &[Retained<NSMenuItem>]) -> Retained<NSMenuItem> {
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    items.iter().for_each(|item| menu.addItem(item));
    let parent = menu_item(mtm, title, None, "");
    parent.setEnabled(true);
    parent.setSubmenu(Some(&menu));
    parent
}

/// メニューバーに出して、終わるまで動かし続ける。
pub fn run(config: Config, config_error: Option<String>, check: bool, sender: Sender<Message>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory); // Dock に出さない
    let target: Retained<MenuTarget> = {
        let this = MenuTarget::alloc(mtm).set_ivars(());
        // SAFETY: NSObject の init。
        unsafe { msg_send![super(this), init] }
    };

    let item = |title: &str, selector: Sel, key: &str| menu_item(mtm, title, Some((selector, &target)), key);
    let tagged = |title: &str, selector: Sel, tag: usize| {
        let item = item(title, selector, "");
        item.setTag(tag as isize);
        item
    };
    let engines: Vec<_> = ENGINES.iter().enumerate().map(|(i, e)| tagged(e.1, sel!(chooseEngine:), i)).collect();
    let inserts: Vec<_> = INSERTS.iter().enumerate().map(|(i, e)| tagged(e.2, sel!(chooseInsert:), i)).collect();
    let polishes: Vec<_> = POLISHES.iter().enumerate().map(|(i, e)| tagged(e.1, sel!(choosePolish:), i)).collect();
    let state = menu_item(mtm, "", None, "");
    let note = menu_item(mtm, "", None, "");
    let copy = item(text::COPY_LAST, sel!(copyLast:), "c");
    let microphone = item(text::ALLOW_MICROPHONE, sel!(allowMicrophone:), "");
    let accessibility = item(text::ALLOW_ACCESSIBILITY, sel!(allowAccessibility:), "");

    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    let separator = || NSMenuItem::separatorItem(mtm);
    for item in [
        &menu_item(mtm, &format!("{} {}", text::APP, version_label()), None, ""),
        &state,
        &note,
        &microphone,
        &accessibility,
        &separator(),
        &copy,
        &separator(),
        &submenu(mtm, text::ENGINE, &engines),
        &submenu(mtm, text::INSERT, &inserts),
        &submenu(mtm, text::POLISH, &polishes),
        &item(text::SETTINGS, sel!(openSettings:), ","),
        &item(text::OPEN_CONFIG, sel!(openConfig:), ""),
        &item(text::RELOAD_CONFIG, sel!(reloadConfig:), "r"),
        &item(text::OPEN_LOG, sel!(openLog:), ""),
        &separator(),
        &item(text::QUIT, sel!(quitApp:), "q"),
    ] {
        menu.addItem(item);
    }
    let status_item = NSStatusBar::systemStatusBar().statusItemWithLength(-2.0); // 正方形
    status_item.setMenu(Some(&menu));

    let keys = sender.clone();
    let installed = check
        || hotkey::install(move |pressed| {
            let _ = keys.send(Message::Key(pressed));
        })
        .is_ok();
    UI.with(|ui| {
        *ui.borrow_mut() = Some(Ui {
            config,
            config_error,
            hotkey_error: (!installed).then(|| "the shortcut could not be set up".into()),
            hotkey: None,
            check,
            sender,
            item: status_item,
            state,
            note,
            engines,
            inserts,
            polishes,
            copy,
            microphone,
            accessibility,
            symbol: "",
            _target: target.clone(),
        });
    });
    register();
    refresh();
    if check {
        for item in menu.itemArray().iter().filter(|i| !i.isHidden() && !i.isSeparatorItem()) {
            println!("menu: {}", item.title());
        }
    } else {
        controller::prepare_if_needed();
        if permissions::microphone() == Access::NotAsked {
            ask_microphone();
        }
        if !permissions::accessibility() {
            permissions::request_accessibility();
        }
    }
    app.run();
}

/// 子プロセスを止め、クリップボードを戻してから終わる。固まっても 3 秒で終わる。
pub fn quit() {
    let sender = UI.with(|ui| ui.borrow().as_ref().map(|ui| ui.sender.clone()));
    std::thread::spawn(move || {
        let (done, finished) = channel();
        if sender.is_some_and(|s| s.send(Message::Quit(done)).is_ok()) {
            let _ = finished.recv_timeout(Duration::from_secs(3));
        }
        std::process::exit(0);
    });
}

fn change(edit: impl FnOnce(&mut Config)) {
    let Some(mut config) = UI.with(|ui| ui.borrow().as_ref().map(|ui| ui.config.clone())) else { return };
    edit(&mut config);
    let saved = files::save_config(&config);
    settings::send("changed");
    apply(Ok(config));
    if let Err(reason) = saved {
        with_ui(|ui| ui.config_error = Some(reason));
        refresh();
    }
}

/// 新しい設定を使う。誤りがあれば今の設定のまま続ける。
fn apply(result: Result<Config, String>) {
    with_ui(|ui| match result {
        Ok(config) => {
            ui.config_error = None;
            ui.config = config.clone();
            let _ = ui.sender.send(Message::Configure(config));
        }
        Err(reason) => ui.config_error = Some(reason),
    });
    register();
    refresh();
}

/// 設定画面からの知らせ。メインスレッドで呼ぶ。
pub fn on_settings(line: &str) {
    match line {
        "reload" => apply(files::read_config()),
        "suspend" => with_ui(|ui| ui.hotkey = None),
        "resume" => register(),
        _ => {}
    }
}

fn with_ui(work: impl FnOnce(&mut Ui)) {
    UI.with(|ui| {
        if let Some(ui) = ui.borrow_mut().as_mut() {
            work(ui);
        }
    });
}

fn register() {
    with_ui(|ui| {
        if ui.check {
            return;
        }
        ui.hotkey = None; // 先に古い登録を外す
        ui.hotkey_error = None;
        let Ok(key) = ui.config.hotkey() else { return };
        match hotkey::register(key) {
            Ok(registration) => ui.hotkey = Some(registration),
            Err(status) => {
                files::log(&format!("hotkey status={status}"));
                ui.hotkey_error = Some(text::hotkey_failed(&key.to_string()));
            }
        }
    });
}

/// 状態の表示を更新する。メインスレッドで呼ぶ。
pub fn refresh() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let microphone = permissions::microphone();
    let accessibility = permissions::accessibility();
    with_ui(|ui| {
        let status = status();
        let set = |item: &NSMenuItem, title: Option<&str>| {
            item.setHidden(title.is_none());
            item.setTitle(&NSString::from_str(title.unwrap_or_default()));
        };
        let ready = text::ready(&ui.config.hotkey().map(|k| k.to_string()).unwrap_or_default());
        set(
            &ui.state,
            Some(match status.phase {
                Phase::Recording => text::LISTENING,
                Phase::Finishing => text::FINISHING,
                Phase::Idle if status.preparing => text::PREPARING,
                Phase::Idle => &ready,
            }),
        );
        let config_note = ui.config_error.as_deref().map(text::config_kept);
        let problem = ui.hotkey_error.as_deref().or(config_note.as_deref());
        set(&ui.note, problem.or(status.note.as_deref()));
        ui.microphone.setHidden(microphone == Access::Granted);
        ui.accessibility.setHidden(accessibility);
        ui.copy.setEnabled(!status.last.is_empty());
        let mark = |on: bool| if on { NSControlStateValueOn } else { NSControlStateValueOff };
        for (item, (engine, _)) in ui.engines.iter().zip(ENGINES) {
            item.setState(mark(ui.config.engine == engine));
        }
        for (item, (polish, _)) in ui.polishes.iter().zip(POLISHES) {
            item.setState(mark(ui.config.polish == polish));
        }
        let insert = insert_index(&ui.config);
        for (i, item) in ui.inserts.iter().enumerate() {
            item.setState(mark(insert == Some(i)));
        }

        let missing = microphone != Access::Granted || !accessibility;
        let (symbol, label) = match status.phase {
            Phase::Recording => ("mic.fill", text::LISTENING),
            Phase::Finishing => ("ellipsis", text::FINISHING),
            Phase::Idle if missing || problem.is_some() => ("mic.slash", text::APP),
            Phase::Idle if status.preparing => ("arrow.down.circle", text::PREPARING),
            Phase::Idle => ("mic", text::APP),
        };
        if ui.symbol != symbol
            && let Some(button) = ui.item.button(mtm)
        {
            ui.symbol = symbol;
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(symbol),
                Some(&NSString::from_str(label)),
            );
            button.setImage(image.as_deref());
        }
    });
}
