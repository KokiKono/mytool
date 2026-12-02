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

/// メニューバーのアイコン。捨てるとメニューバーから消える。2 回目からの `install` はメニューだけを差し替える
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
                    let accelerator = shortcut.and_then(|s| {
                        let code = hotkey_code(s.key)?;
                        Some(menu::accelerator::Accelerator::new(menu_modifiers(s), code))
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
        // 設定でショートカットを変えたときは、アイコンを残したままメニューだけ差し替える。
        // アイコンを作り直すと、メニューバーの中で位置が動いてしまう
        if let Some(tray) = &self.icon {
            tray.set_menu(Some(Box::new(menu)));
            return Ok(());
        }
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
    /// 今登録しているもの。登録し直すときに外す
    registered: Vec<HotKey>,
}

impl GlobalHotkey for Hotkey {
    fn register(&mut self, bindings: &[(Shortcut, Event)], emit: Emit) -> Vec<Result<(), String>> {
        // 登録の受け口（manager）は 1 つを使い回す。作り直すと、捨てた側の後始末と新しい登録が入り混じる
        let manager = match &self.manager {
            Some(m) => m,
            None => match GlobalHotKeyManager::new() {
                Ok(m) => self.manager.insert(m),
                Err(e) => {
                    let e = format!("ショートカットを扱えなかった: {e}");
                    return bindings.iter().map(|_| Err(e.clone())).collect();
                }
            },
        };
        // 前の組み合わせを外してから登録する。外さないと、同じ組み合わせを別の画面へ付け替えたときに重なって失敗する
        for old in self.registered.drain(..) {
            if let Err(e) = manager.unregister(old) {
                eprintln!("mytool: ショートカットを外せなかった: {e}");
            }
        }
        let mut events = HashMap::new();
        let results = bindings
            .iter()
            .map(|(shortcut, event)| {
                let code = hotkey_code(shortcut.key)
                    .ok_or_else(|| format!("{} は登録できないキー", shortcut.label()))?;
                let hotkey = HotKey::new(Some(hotkey_modifiers(*shortcut)), code);
                manager
                    .register(hotkey)
                    .map_err(|e| format!("{} を登録できなかった: {e}", shortcut.label()))?;
                self.registered.push(hotkey);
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

/// キーを、global-hotkey と muda が使うキーの位置（W3C の KeyboardEvent.code）にする。どちらも同じ型を使う。
/// 全部のキーを変えられることはテストで確かめている
fn hotkey_code(key: Key) -> Option<Code> {
    let name = match key {
        Key::Letter(c) => format!("Key{c}"),
        Key::Digit(d) => format!("Digit{d}"),
        Key::F(n) => format!("F{n}"),
        Key::Space => "Space".into(),
        Key::Return => "Enter".into(),
        Key::Tab => "Tab".into(),
        Key::Left => "ArrowLeft".into(),
        Key::Right => "ArrowRight".into(),
        Key::Up => "ArrowUp".into(),
        Key::Down => "ArrowDown".into(),
        Key::Comma => "Comma".into(),
        Key::Period => "Period".into(),
        Key::Slash => "Slash".into(),
        Key::Minus => "Minus".into(),
        Key::Semicolon => "Semicolon".into(),
    };
    name.parse().ok()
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 使えるキーは全部、OS に登録するキーの位置へ変えられる。変えられないと、本物の起動で初めて
    /// 「他のアプリが使っていて登録できませんでした」と、原因と違う知らせが出てしまう
    #[test]
    fn every_supported_key_has_a_key_code() {
        let mut keys: Vec<Key> = ('A'..='Z').map(Key::Letter).collect();
        keys.extend((0..=9).map(Key::Digit));
        keys.extend((1..=12).map(Key::F));
        keys.extend([
            Key::Space,
            Key::Return,
            Key::Tab,
            Key::Left,
            Key::Right,
            Key::Up,
            Key::Down,
            Key::Comma,
            Key::Period,
            Key::Slash,
            Key::Minus,
            Key::Semicolon,
        ]);
        for key in keys {
            // 種類ごとに 1 つ数える。`Key` に種類を足すと、ここが網羅されずに組み立てで止まるので、上の一覧への足し忘れに気づける
            match key {
                Key::Letter(_)
                | Key::Digit(_)
                | Key::F(_)
                | Key::Space
                | Key::Return
                | Key::Tab
                | Key::Left
                | Key::Right
                | Key::Up
                | Key::Down
                | Key::Comma
                | Key::Period
                | Key::Slash
                | Key::Minus
                | Key::Semicolon => {}
            }
            assert!(hotkey_code(key).is_some(), "{key:?}");
        }
        assert_eq!(hotkey_code(Key::Letter('L')), Some(Code::KeyL));
        assert_eq!(hotkey_code(Key::Digit(7)), Some(Code::Digit7));
        assert_eq!(hotkey_code(Key::F(12)), Some(Code::F12));
        assert_eq!(hotkey_code(Key::Return), Some(Code::Enter));
        assert_eq!(hotkey_code(Key::Left), Some(Code::ArrowLeft));
    }
}
