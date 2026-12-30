//! 設定画面のプロセス（`--settings`）。窓を閉じるか、常駐側が終わると終了する。
#![allow(unsafe_code)] // objc2 の AppKit の呼び出し（target-action・初期化子）のため

use crate::{files, ui};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSApplicationActivationPolicy, NSBackingStoreType,
    NSBitmapImageFileType, NSButton, NSColor, NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSEventMask,
    NSEventModifierFlags, NSFont, NSGridCellPlacement, NSGridRowAlignment, NSGridView, NSLayoutConstraint, NSMenu, NSMenuItem,
    NSPopUpButton, NSSecureTextField, NSStackView, NSTabView, NSTabViewItem, NSTextField, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
    NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSTimer,
    NSURL,
};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::ptr::null_mut;
use teravoice_core::hotkey::Modifiers;
use teravoice_core::{Config, Hotkey, text, version_label};
use teravoice_engines::{Kanaria, Options, Service, check_key};
use teravoice_mac::permissions::{self, Access};
use teravoice_mac::{login, mic, secrets};

const WIDTH: f64 = 560.0;
const HEIGHT: f64 = 400.0;
const LANGUAGES: [&str; 2] = ["ja-JP", "en-US"];
const UNLOAD_MINUTES: [u64; 5] = [1, 5, 15, 30, 60];

thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
    static RECORDING: Cell<bool> = const { Cell::new(false) };
}

/// 1 つの提供者の API キー。`Service::ALL` と同じ順。
struct KeyRow {
    field: Retained<NSSecureTextField>,
    state: Retained<NSTextField>,
}

struct Window {
    window: Retained<NSWindow>,
    tabs: Retained<NSTabView>,
    shortcut: Retained<NSButton>,
    microphone: Retained<NSPopUpButton>,
    insert: Retained<NSPopUpButton>,
    polish: Retained<NSPopUpButton>,
    login: Retained<NSButton>,
    engine: Retained<NSPopUpButton>,
    language: Retained<NSPopUpButton>,
    unload: Retained<NSPopUpButton>,
    model: Retained<NSTextField>,
    model_button: Retained<NSButton>,
    mic_state: Retained<NSTextField>,
    accessibility_state: Retained<NSTextField>,
    problem: Retained<NSTextField>,
    keys: Vec<KeyRow>,
    kanaria: Kanaria,
    downloading: Cell<bool>,
    _target: Retained<Target>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "TeravoiceSettingsTarget"]
    #[ivars = ()]
    struct Target;

    impl Target {
        #[unsafe(method(recordShortcut:))]
        fn record_shortcut(&self, _sender: Option<&AnyObject>) {
            set_recording(!RECORDING.get());
        }
        #[unsafe(method(chooseMicrophone:))]
        fn choose_microphone(&self, sender: &NSPopUpButton) {
            let name = match sender.indexOfSelectedItem() {
                0 => String::new(),
                _ => sender.titleOfSelectedItem().map(|t| t.to_string()).unwrap_or_default(),
            };
            change(|c| c.recording.microphone = name);
        }
        #[unsafe(method(chooseInsert:))]
        fn choose_insert(&self, sender: &NSPopUpButton) {
            if let Some((method, timing, _)) = chosen(sender, &ui::INSERTS) {
                change(|c| (c.insert.method, c.insert.timing) = (method, timing));
            }
        }
        #[unsafe(method(choosePolish:))]
        fn choose_polish(&self, sender: &NSPopUpButton) {
            if let Some((polish, _)) = chosen(sender, &ui::POLISHES) {
                change(|c| c.polish = polish);
            }
        }
        #[unsafe(method(toggleLogin:))]
        fn toggle_login(&self, sender: &NSButton) {
            if let Err(reason) = login::set_enabled(sender.state() == NSControlStateValueOn) {
                show_problem(&reason);
            }
            refresh();
        }
        #[unsafe(method(chooseEngine:))]
        fn choose_engine(&self, sender: &NSPopUpButton) {
            if let Some((engine, _)) = chosen(sender, &ui::ENGINES) {
                change(|c| c.engine = engine);
            }
        }
        #[unsafe(method(chooseLanguage:))]
        fn choose_language(&self, sender: &NSPopUpButton) {
            if let Some(language) = sender.titleOfSelectedItem() {
                change(|c| c.language = language.to_string());
            }
        }
        #[unsafe(method(chooseUnload:))]
        fn choose_unload(&self, sender: &NSPopUpButton) {
            if let Ok(minutes) = u64::try_from(sender.selectedTag()) {
                change(|c| c.kanaria.unload_after_minutes = minutes);
            }
        }
        #[unsafe(method(modelAction:))]
        fn model_action(&self, _sender: Option<&AnyObject>) {
            model_action(self.mtm());
        }
        #[unsafe(method(saveKey:))]
        fn save_key(&self, sender: &NSButton) {
            save_key(usize::try_from(sender.tag()).unwrap_or(usize::MAX));
        }
        #[unsafe(method(openMicrophonePane:))]
        fn open_microphone_pane(&self, _sender: Option<&AnyObject>) {
            if permissions::microphone() == Access::NotAsked {
                permissions::request_microphone(|| dispatch2::DispatchQueue::main().exec_async(refresh));
            } else {
                open_pane(permissions::MICROPHONE_PANE);
            }
        }
        #[unsafe(method(openAccessibilityPane:))]
        fn open_accessibility_pane(&self, _sender: Option<&AnyObject>) {
            permissions::request_accessibility(); // 一覧にこのアプリを載せる
            open_pane(permissions::ACCESSIBILITY_PANE);
        }
    }

    unsafe impl NSObjectProtocol for Target {}

    unsafe impl NSWindowDelegate for Target {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            std::process::exit(0);
        }
        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _notification: &NSNotification) {
            set_recording(false);
        }
    }
);

fn chosen<T: Copy>(popup: &NSPopUpButton, items: &[T]) -> Option<T> {
    usize::try_from(popup.indexOfSelectedItem()).ok().and_then(|i| items.get(i)).copied()
}

fn open_pane(url: &str) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

/// 常駐側へ知らせる。
fn tell(line: &str) {
    println!("{line}"); // 標準出力は行ごとに送られる
}

fn with<T>(work: impl FnOnce(&Window) -> T) -> Option<T> {
    WINDOW.with(|w| w.borrow().as_ref().map(work))
}

fn show_problem(reason: &str) {
    with(|w| w.problem.setStringValue(&NSString::from_str(reason)));
}

/// 設定ファイルを読み直してから 1 か所だけ変える（メニューや手での編集を消さない）。
fn change(edit: impl FnOnce(&mut Config)) {
    let result = files::read_config().and_then(|mut config| {
        edit(&mut config);
        files::save_config(&config)
    });
    refresh();
    match result {
        Ok(()) => tell("reload"),
        Err(reason) => show_problem(&text::config_kept(&reason)),
    }
}

fn set_recording(on: bool) {
    if RECORDING.replace(on) != on {
        // 録っている間は、いまのショートカットを押しても録音が始まらないようにする
        tell(if on { "suspend" } else { "resume" });
        refresh();
    }
}

/// ショートカットを録っている間に押されたキー。
fn on_key(key: u16, flags: NSEventModifierFlags) {
    let modifiers = Modifiers {
        cmd: flags.contains(NSEventModifierFlags::Command),
        shift: flags.contains(NSEventModifierFlags::Shift),
        option: flags.contains(NSEventModifierFlags::Option),
        control: flags.contains(NSEventModifierFlags::Control),
    };
    const ESCAPE: u16 = 53;
    if key == ESCAPE && modifiers == Modifiers::default() {
        return set_recording(false);
    }
    match Hotkey::from_press(key, modifiers).map(Hotkey::to_config) {
        Ok(name) => {
            set_recording(false);
            change(|c| c.hotkey = name.unwrap_or_default());
        }
        Err(reason) => show_problem(&reason),
    }
}

fn model_action(mtm: MainThreadMarker) {
    let installed = with(|w| w.kanaria.has_model()).unwrap_or(false);
    if !installed {
        with(|w| w.downloading.set(true));
        tell("prepare");
        return refresh();
    }
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(text::REMOVE_TITLE));
    alert.setInformativeText(&NSString::from_str(text::REMOVE_BODY));
    alert.addButtonWithTitle(&NSString::from_str(text::REMOVE_CONFIRM)).setHasDestructiveAction(true);
    alert.addButtonWithTitle(&NSString::from_str(text::CANCEL));
    if alert.runModal() == NSAlertFirstButtonReturn {
        let result = with(|w| w.kanaria.remove_model());
        refresh();
        if let Some(Err(reason)) = result {
            show_problem(&reason);
        }
    }
}

/// 入力されたキーをキーチェーンに置き、使えるかを裏で確かめる。
fn save_key(index: usize) {
    let Some(service) = Service::ALL.get(index).copied() else { return };
    let Some(key) = with(|w| w.keys.get(index).map(|r| r.field.stringValue().to_string())).flatten() else { return };
    let key = key.trim().to_string();
    let show = move |text: &str| {
        with(|w| w.keys.get(index).map(|r| r.state.setStringValue(&NSString::from_str(text))));
    };
    if let Err(reason) = secrets::set(service.account(), &key) {
        return show(&reason);
    }
    with(|w| w.keys.get(index).map(|r| r.field.setStringValue(&NSString::from_str("")))); // 画面に残さない
    if key.is_empty() {
        return show(text::KEY_REMOVED);
    }
    show(text::KEY_CHECKING);
    std::thread::spawn(move || {
        let result = check_key(service, &key);
        dispatch2::DispatchQueue::main().exec_async(move || {
            show(&result.err().unwrap_or_else(|| text::KEY_WORKS.into()));
        });
    });
}

/// 表示を今の設定と状態に合わせる。
fn refresh() {
    let config = files::read_config();
    with(|w| {
        let problem = config.as_ref().err().map(|e| text::config_kept(e)).unwrap_or_default();
        w.problem.setStringValue(&NSString::from_str(&problem));
        let config = config.unwrap_or_default();
        let shortcut = if RECORDING.get() {
            text::SHORTCUT_RECORDING.to_string()
        } else {
            config.hotkey().map(|k| k.to_string()).unwrap_or_default()
        };
        w.shortcut.setTitle(&NSString::from_str(&shortcut));
        let select = |popup: &NSPopUpButton, title: &str| {
            let title = NSString::from_str(title);
            if popup.indexOfItemWithTitle(&title) < 0 {
                popup.addItemWithTitle(&title); // 外れているマイクや、手で書いた値も見せる
            }
            popup.selectItemWithTitle(&title);
        };
        match config.recording.microphone.as_str() {
            "" => w.microphone.selectItemAtIndex(0),
            name => select(&w.microphone, name),
        }
        w.insert.selectItemAtIndex(ui::insert_index(&config).map_or(-1, |i| i as isize));
        let polish = ui::POLISHES.iter().position(|p| p.0 == config.polish);
        w.polish.selectItemAtIndex(polish.map_or(-1, |i| i as isize));
        let engine = ui::ENGINES.iter().position(|e| e.0 == config.engine);
        w.engine.selectItemAtIndex(engine.map_or(-1, |i| i as isize));
        select(&w.language, &config.language);
        let minutes = config.kanaria.unload_after_minutes;
        select(&w.unload, &text::minutes(minutes));
        if let Some(item) = w.unload.selectedItem() {
            item.setTag(minutes as isize);
        }
    });
    refresh_state();
}

/// 他の所で変わりうる状態だけを更新する（1 秒ごとに呼ぶ）。
fn refresh_state() {
    with(|w| {
        w.login.setState(if login::is_enabled() { NSControlStateValueOn } else { NSControlStateValueOff });
        let installed = w.kanaria.has_model();
        let downloading = w.downloading.get();
        let state = match (downloading, installed) {
            (true, _) => text::DOWNLOADING,
            (_, true) => text::INSTALLED,
            _ => text::NOT_INSTALLED,
        };
        w.model.setStringValue(&NSString::from_str(state));
        w.model_button.setTitle(&NSString::from_str(if installed { text::REMOVE } else { text::DOWNLOAD }));
        w.model_button.setEnabled(!downloading);
        let allowed = |field: &NSTextField, ok: bool| {
            field.setStringValue(&NSString::from_str(if ok { text::ALLOWED } else { text::NOT_ALLOWED }));
            let color = if ok { NSColor::labelColor() } else { NSColor::systemRedColor() };
            field.setTextColor(Some(&color));
        };
        allowed(&w.mic_state, permissions::microphone() == Access::Granted);
        allowed(&w.accessibility_state, permissions::accessibility());
    });
}

/// 部品を作る道具。
struct Maker<'a> {
    mtm: MainThreadMarker,
    target: &'a Target,
}

impl Maker<'_> {
    fn label(&self, title: &str) -> Retained<NSTextField> {
        NSTextField::labelWithString(&NSString::from_str(title), self.mtm)
    }
    fn hint(&self, title: &str) -> Retained<NSTextField> {
        let field = NSTextField::wrappingLabelWithString(&NSString::from_str(title), self.mtm);
        field.setFont(Some(&NSFont::systemFontOfSize(NSFont::smallSystemFontSize())));
        field.setTextColor(Some(&NSColor::secondaryLabelColor()));
        field.setSelectable(false);
        field.setPreferredMaxLayoutWidth(330.0);
        field
    }
    fn button(&self, title: &str, action: Sel) -> Retained<NSButton> {
        // SAFETY: action は Target に定義したセレクタ。Target は窓と同じだけ生きる。
        unsafe {
            NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(self.target), Some(action), self.mtm)
        }
    }
    fn checkbox(&self, title: &str, action: Sel) -> Retained<NSButton> {
        // SAFETY: button と同じ。
        unsafe {
            NSButton::checkboxWithTitle_target_action(
                &NSString::from_str(title),
                Some(self.target),
                Some(action),
                self.mtm,
            )
        }
    }
    fn popup(&self, titles: &[&str], action: Sel) -> Retained<NSPopUpButton> {
        let popup = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(self.mtm), NSRect::ZERO, false);
        titles.iter().for_each(|t| popup.addItemWithTitle(&NSString::from_str(t)));
        // SAFETY: button と同じ。
        unsafe {
            popup.setTarget(Some(self.target));
            popup.setAction(Some(action));
        }
        popup
    }
    /// 左に見出し（右寄せ）、右に部品を並べたタブ。
    fn tab(&self, title: &str, rows: &[(&NSView, &NSView)]) -> Retained<NSTabViewItem> {
        let rows: Vec<_> = rows.iter().map(|(a, b)| NSArray::from_slice(&[*a, *b])).collect();
        let grid = NSGridView::gridViewWithViews(&NSArray::from_retained_slice(&rows), self.mtm);
        grid.setRowAlignment(NSGridRowAlignment::FirstBaseline);
        grid.setRowSpacing(10.0);
        grid.setColumnSpacing(8.0);
        grid.columnAtIndex(0).setXPlacement(NSGridCellPlacement::Trailing);
        grid.columnAtIndex(0).setWidth(150.0);
        grid.setTranslatesAutoresizingMaskIntoConstraints(false);
        let page = NSView::new(self.mtm);
        page.addSubview(&grid);
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
            grid.topAnchor().constraintEqualToAnchor_constant(&page.topAnchor(), 20.0),
            grid.leadingAnchor().constraintEqualToAnchor_constant(&page.leadingAnchor(), 12.0),
        ]));
        // SAFETY: 識別子は使わない。
        let item = unsafe { NSTabViewItem::initWithIdentifier(NSTabViewItem::alloc(), None) };
        item.setLabel(&NSString::from_str(title));
        item.setView(Some(&page));
        item
    }
    fn blank(&self) -> Retained<NSView> {
        NSView::new(self.mtm)
    }
}

/// 編集・閉じるのキーが効くように、見えないメニューを置く。
fn menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let (bar, holder, menu) = (NSMenu::new(mtm), NSMenuItem::new(mtm), NSMenu::new(mtm));
    for (title, action, key) in [
        ("Undo", sel!(undo:), "z"),
        ("Cut", sel!(cut:), "x"),
        ("Copy", sel!(copy:), "c"),
        ("Paste", sel!(paste:), "v"),
        ("Select All", sel!(selectAll:), "a"),
        ("Close", sel!(performClose:), "w"),
        ("Quit", sel!(performClose:), "q"),
    ] {
        // SAFETY: AppKit の標準のアクション。
        unsafe {
            menu.addItemWithTitle_action_keyEquivalent(&NSString::from_str(title), Some(action), &NSString::from_str(key))
        };
    }
    holder.setSubmenu(Some(&menu));
    bar.addItem(&holder);
    bar
}

fn build(mtm: MainThreadMarker) -> Window {
    let target: Retained<Target> = {
        let this = Target::alloc(mtm).set_ivars(());
        // SAFETY: NSObject の init。
        unsafe { msg_send![super(this), init] }
    };
    let m = Maker { mtm, target: &target };

    let shortcut = m.button("", sel!(recordShortcut:));
    let mut names = mic::names();
    names.insert(0, text::MICROPHONE_DEFAULT.into());
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let microphone = m.popup(&names, sel!(chooseMicrophone:));
    let insert = m.popup(&ui::INSERTS.map(|i| i.2), sel!(chooseInsert:));
    let polish = m.popup(&ui::POLISHES.map(|p| p.1), sel!(choosePolish:));
    let login = m.checkbox(text::LOGIN, sel!(toggleLogin:));
    let general = m.tab(
        text::TAB_GENERAL,
        &[
            (&m.label(text::SHORTCUT), &shortcut),
            (&m.blank(), &m.hint(text::SHORTCUT_HINT)),
            (&m.label(text::MICROPHONE), &microphone),
            (&m.label(text::INSERT_LABEL), &insert),
            (&m.label(text::POLISH_LABEL), &polish),
            (&m.blank(), &m.hint(text::POLISH_HINT)),
            (&m.blank(), &login),
        ],
    );

    let engine = m.popup(&ui::ENGINES.map(|e| e.1), sel!(chooseEngine:));
    let language = m.popup(&LANGUAGES, sel!(chooseLanguage:));
    let unload = m.popup(&[], sel!(chooseUnload:));
    for minutes in UNLOAD_MINUTES {
        unload.addItemWithTitle(&NSString::from_str(&text::minutes(minutes)));
        if let Some(item) = unload.lastItem() {
            item.setTag(minutes as isize);
        }
    }
    let model = m.label("");
    let model_button = m.button(text::DOWNLOAD, sel!(modelAction:));
    let engines = m.tab(
        text::TAB_ENGINES,
        &[
            (&m.label(text::ENGINE_LABEL), &engine),
            (&m.label(text::LANGUAGE), &language),
            (&m.blank(), &m.hint(text::LANGUAGE_HINT)),
            (&m.label(text::KANARIA_MODEL), &model),
            (&m.blank(), &model_button),
            (&m.label(text::UNLOAD), &unload),
        ],
    );

    let mut keys = Vec::new();
    let mut rows: Vec<(Retained<NSView>, Retained<NSView>)> = Vec::new();
    for (i, service) in Service::ALL.into_iter().enumerate() {
        let field = NSSecureTextField::new(mtm);
        field.widthAnchor().constraintEqualToConstant(230.0).setActive(true);
        let button = m.button(text::KEY_SAVE, sel!(saveKey:));
        button.setTag(i as isize);
        let line = NSStackView::stackViewWithViews(&NSArray::from_slice(&[&*field as &NSView, &button]), mtm);
        let state = m.hint("");
        rows.push((Retained::into_super(Retained::into_super(m.label(&text::api_key(service.name())))), Retained::into_super(line)));
        rows.push((m.blank(), Retained::into_super(Retained::into_super(state.clone()))));
        keys.push(KeyRow { field, state });
    }
    rows.push((m.blank(), Retained::into_super(Retained::into_super(m.hint(text::KEY_HINT)))));
    rows.push((m.blank(), Retained::into_super(Retained::into_super(m.hint(text::CLOUD_HINT)))));
    let rows: Vec<(&NSView, &NSView)> = rows.iter().map(|(a, b)| (&**a, &**b)).collect();
    let cloud = m.tab(text::TAB_CLOUD, &rows);

    let (mic_state, accessibility_state) = (m.label(""), m.label(""));
    let access = m.tab(
        text::TAB_PERMISSIONS,
        &[
            (&m.label(text::ACCESS_MICROPHONE), &mic_state),
            (&m.blank(), &m.hint(text::ACCESS_MICROPHONE_HINT)),
            (&m.blank(), &m.button(text::OPEN_SYSTEM_SETTINGS, sel!(openMicrophonePane:))),
            (&m.label(text::ACCESS_ACCESSIBILITY), &accessibility_state),
            (&m.blank(), &m.hint(text::ACCESS_ACCESSIBILITY_HINT)),
            (&m.blank(), &m.button(text::OPEN_SYSTEM_SETTINGS, sel!(openAccessibilityPane:))),
        ],
    );

    let tabs = NSTabView::new(mtm);
    for item in [&general, &engines, &cloud, &access] {
        tabs.addTabViewItem(item);
    }
    let version = m.hint(&format!("{} {}", text::APP, version_label()));
    let problem = m.hint("");
    problem.setTextColor(Some(&NSColor::systemRedColor()));

    let frame = NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, HEIGHT));
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable;
    // SAFETY: 標準の初期化子。閉じるとプロセスごと終わるので、窓の解放は AppKit に任せない。
    let window = unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            style,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window
    };
    window.setTitle(&NSString::from_str(text::SETTINGS_TITLE));
    window.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    let content = NSView::new(mtm);
    for view in [&*tabs as &NSView, &version, &problem] {
        view.setTranslatesAutoresizingMaskIntoConstraints(false);
        content.addSubview(view);
    }
    window.setContentView(Some(&content));
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&[
        tabs.topAnchor().constraintEqualToAnchor_constant(&content.topAnchor(), 12.0),
        tabs.leadingAnchor().constraintEqualToAnchor_constant(&content.leadingAnchor(), 14.0),
        tabs.trailingAnchor().constraintEqualToAnchor_constant(&content.trailingAnchor(), -14.0),
        tabs.bottomAnchor().constraintEqualToAnchor_constant(&version.topAnchor(), -8.0),
        version.leadingAnchor().constraintEqualToAnchor_constant(&content.leadingAnchor(), 18.0),
        version.bottomAnchor().constraintEqualToAnchor_constant(&content.bottomAnchor(), -12.0),
        problem.trailingAnchor().constraintEqualToAnchor_constant(&content.trailingAnchor(), -18.0),
        problem.bottomAnchor().constraintEqualToAnchor_constant(&content.bottomAnchor(), -12.0),
    ]));

    Window {
        window,
        tabs,
        shortcut,
        microphone,
        insert,
        polish,
        login,
        engine,
        language,
        unload,
        model,
        model_button,
        mic_state,
        accessibility_state,
        problem,
        keys,
        kanaria: Kanaria::new(Options { program: files::speech_path(), min_level_db: 0.0 }),
        downloading: Cell::new(false),
        _target: target.clone(),
    }
}

/// 常駐側からの知らせ。
fn on_line(line: &str) {
    match line.split_once(' ').unwrap_or((line, "")) {
        ("front", _) => bring_to_front(),
        ("changed", _) => refresh(),
        ("prepared", reason) => {
            with(|w| w.downloading.set(false));
            refresh();
            show_problem(reason);
        }
        _ => {}
    }
}

fn bring_to_front() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    with(|w| w.window.makeKeyAndOrderFront(None));
    #[allow(deprecated)] // 常駐側のメニューから開くので、協調的な activate では前面に出ないことがある
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
}

pub fn run(check: Option<PathBuf>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.setMainMenu(Some(&menu(mtm)));
    let window = build(mtm);
    window.window.center();
    WINDOW.with(|w| *w.borrow_mut() = Some(window));
    refresh();
    if let Some(directory) = check {
        return self_check(&directory);
    }

    // 確認用の起動では読まない（署名が違うと、キーチェーンの許可のダイアログが出る）
    with(|w| {
        for (row, service) in w.keys.iter().zip(Service::ALL) {
            let saved = secrets::get(service.account()).is_some();
            row.state.setStringValue(&NSString::from_str(if saved { text::KEY_SAVED } else { text::KEY_NOT_SET }));
        }
    });

    let keys = block2::RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit が渡す有効なイベント。
        let event_ref = unsafe { event.as_ref() };
        if !RECORDING.get() {
            return event.as_ptr();
        }
        on_key(event_ref.keyCode(), event_ref.modifierFlags());
        null_mut() // 録っている間のキーは、ほかに渡さない
    });
    // SAFETY: 公開 API。ブロックは AppKit が複製して保持する。監視は終了まで外さない。
    let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &keys) };
    let tick = block2::RcBlock::new(|_: std::ptr::NonNull<NSTimer>| refresh_state());
    // SAFETY: 公開 API。メインスレッドの実行ループで動く。
    let timer = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, true, &tick) };
    std::thread::spawn(|| {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            dispatch2::DispatchQueue::main().exec_async(move || on_line(&line));
        }
        std::process::exit(0); // 常駐側が終わった
    });
    bring_to_front();
    app.run();
    drop((monitor, timer));
}

/// 確認用。画面には出さない。
fn self_check(directory: &std::path::Path) {
    let press = |popup: fn(&Window) -> &Retained<NSPopUpButton>, index: isize| {
        let (popup, action, target) = with(|w| {
            let popup = popup(w);
            popup.selectItemAtIndex(index);
            (popup.clone(), popup.action(), popup.target())
        })
        .expect("画面がある");
        // SAFETY: 部品に設定したセレクタと相手。
        assert!(unsafe { popup.sendAction_to(action, target.as_deref()) });
    };
    press(|w| &w.engine, 1);
    press(|w| &w.insert, 2);
    press(|w| &w.polish, 1);
    press(|w| &w.language, 1);
    press(|w| &w.unload, 2);
    set_recording(true);
    on_key(0, NSEventModifierFlags::empty()); // 使えないキーでは続ける
    assert!(RECORDING.get());
    on_key(49, NSEventModifierFlags::Control | NSEventModifierFlags::Option);
    let config = files::read_config().expect("読める");
    assert_eq!(config.engine, ui::ENGINES[1].0);
    assert_eq!(config.insert.timing, ui::INSERTS[2].1);
    assert_eq!(config.polish, ui::POLISHES[1].0);
    assert_eq!((config.language.as_str(), config.kanaria.unload_after_minutes), ("en-US", 15));
    assert_eq!(config.hotkey, "control+option+space");
    with(|w| {
        let _ = std::fs::create_dir_all(directory);
        for i in 0..w.tabs.numberOfTabViewItems() {
            w.tabs.selectTabViewItemAtIndex(i);
            let Some(view) = w.window.contentView() else { continue };
            view.layoutSubtreeIfNeeded();
            let Some(image) = view.bitmapImageRepForCachingDisplayInRect(view.bounds()) else { continue };
            view.cacheDisplayInRect_toBitmapImageRep(view.bounds(), &image);
            // SAFETY: 属性は空。
            let png = unsafe { image.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
            let written = png.map(|png| std::fs::write(directory.join(format!("tab{i}.png")), png.to_vec()));
            assert!(matches!(written, Some(Ok(()))));
        }
    });
    println!("settings check: ok");
    with(|w| w.window.clone()).expect("画面がある").close();
    panic!("窓を閉じたら終わる");
}
