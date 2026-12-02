//! [`StatusMenu`]・[`GlobalHotkey`]・[`Presence`] の macOS の本物。
//!
//! gpui 0.2.2 はメニューバーのアイコン（NSStatusItem）とグローバルショートカットを公開していないので、
//! tray-icon（メニューは muda）と global-hotkey を使う。どちらも gpui と同じ NSApplication の実行ループで動き、
//! 知らせを OS のコールバック（メインスレッド）から [`Emit`] へ渡す。
//! どれもメインスレッドで作る必要がある。

use std::collections::HashMap;
use std::sync::Arc;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use tray_icon::menu::{self, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::{
    Emit, Event, GlobalHotkey, ICON_SIZE, Key, MenuEntry, Presence, Shortcut, StatusMenu, icon_rgba,
};

/// メニューバーのアイコン。捨てるとメニューバーから消える。
#[derive(Default)]
pub struct Tray {
    icon: Option<TrayIcon>,
}

impl StatusMenu for Tray {
    fn install(&mut self, entries: &[MenuEntry], emit: Emit) -> Result<(), String> {
        let menu = Menu::new();
        let mut events = HashMap::new();
        for (n, entry) in entries.iter().enumerate() {
            let appended = match entry {
                MenuEntry::Item {
                    label,
                    shortcut,
                    event,
                } => {
                    let id = format!("mytool-{n}");
                    events.insert(id.clone(), *event);
                    // ここで付けるキーはメニューの右に表記を出すためのもの。押して効くのは global-hotkey の登録
                    let accelerator = shortcut.map(|s| {
                        menu::accelerator::Accelerator::new(menu_modifiers(s), menu_code(s.key))
                    });
                    menu.append(&MenuItem::with_id(id, label, true, accelerator))
                }
                MenuEntry::Note(text) => menu.append(&MenuItem::new(text, false, None)),
                MenuEntry::Separator => menu.append(&PredefinedMenuItem::separator()),
            };
            appended.map_err(|e| format!("メニューを作れなかった: {e}"))?;
        }
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            if let Some(event) = events.get(e.id.as_ref()) {
                emit(*event);
            }
        })));
        let icon = Icon::from_rgba_with_scale(icon_rgba(), ICON_SIZE, ICON_SIZE, 2.0)
            .map_err(|e| format!("アイコンを作れなかった: {e}"))?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon_templated(icon)
            .with_tooltip("mytool")
            .build()
            .map_err(|e| format!("メニューバーに出せなかった: {e}"))?;
        self.icon = Some(tray);
        Ok(())
    }
}

/// グローバルショートカット。捨てると登録が外れる。
#[derive(Default)]
pub struct Hotkey {
    manager: Option<GlobalHotKeyManager>,
}

impl GlobalHotkey for Hotkey {
    fn register(&mut self, bindings: &[(Shortcut, Event)], emit: Emit) -> Vec<Result<(), String>> {
        let manager = match GlobalHotKeyManager::new() {
            Ok(m) => m,
            Err(e) => {
                let e = format!("ショートカットを扱えなかった: {e}");
                return bindings.iter().map(|_| Err(e.clone())).collect();
            }
        };
        let mut events = HashMap::new();
        let results = bindings
            .iter()
            .map(|(shortcut, event)| {
                let hotkey =
                    HotKey::new(Some(hotkey_modifiers(*shortcut)), hotkey_code(shortcut.key));
                manager
                    .register(hotkey)
                    .map_err(|e| format!("{} を登録できなかった: {e}", shortcut.label()))?;
                events.insert(hotkey.id(), *event);
                Ok(())
            })
            .collect();
        // 知らせの受け口はアプリに 1 つだけなので、全部のショートカットを 1 つの受け口で振り分ける。
        // 押したときと離したときの両方が届く。押したときだけ切り替える
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed
                && let Some(event) = events.get(&e.id)
            {
                emit(*event);
            }
        }));
        self.manager = Some(manager);
        results
    }
}

fn hotkey_modifiers(s: Shortcut) -> Modifiers {
    let mut m = Modifiers::empty();
    m.set(Modifiers::CONTROL, s.control);
    m.set(Modifiers::ALT, s.option);
    m.set(Modifiers::SHIFT, s.shift);
    m.set(Modifiers::META, s.command);
    m
}

fn hotkey_code(key: Key) -> Code {
    match key {
        Key::Space => Code::Space,
        Key::V => Code::KeyV,
        Key::O => Code::KeyO,
    }
}

fn menu_modifiers(s: Shortcut) -> menu::accelerator::Modifiers {
    use menu::accelerator::Modifiers as M;
    let mut m = M::empty();
    m.set(M::CONTROL, s.control);
    m.set(M::ALT, s.option);
    m.set(M::SHIFT, s.shift);
    m.set(M::META, s.command);
    m
}

fn menu_code(key: Key) -> menu::accelerator::Code {
    match key {
        Key::Space => menu::accelerator::Code::Space,
        Key::V => menu::accelerator::Code::KeyV,
        Key::O => menu::accelerator::Code::KeyO,
    }
}

/// NSApplication を通してアプリの見え方を変える。
pub struct App {
    mtm: MainThreadMarker,
}

impl App {
    /// メインスレッドの外では作れない。
    pub fn new() -> Option<Self> {
        MainThreadMarker::new().map(|mtm| Self { mtm })
    }

    fn app(&self) -> objc2::rc::Retained<NSApplication> {
        NSApplication::sharedApplication(self.mtm)
    }
}

impl Presence for App {
    fn hide_from_dock(&self) {
        // gpui は起動の終わりに Regular（Dock に出す）を設定するので、その後に呼ぶ
        self.app()
            .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    }

    fn bring_to_front(&self) {
        let app = self.app();
        app.unhide(None);
        // macOS 14 からの activate() は譲り合いで、前面のアプリから奪わないことがある。
        // ショートカットは他のアプリが前面のときに押すので、奪って前に出す旧来のほうを使う
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    }

    fn hide(&self) {
        self.app().hide(None);
    }

    fn yield_focus(&self) {
        // 前面から降りると、macOS はその前に前面だったアプリを前面に戻す。ウィンドウは見えたまま残る
        self.app().deactivate();
    }
}
