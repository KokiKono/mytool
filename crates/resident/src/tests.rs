use std::sync::{Arc, Mutex};

use super::*;

const ACTIVE: Visibility = Visibility::Shown { active: true };
const BEHIND: Visibility = Visibility::Shown { active: false };

fn run(start: Visibility, events: &[Event]) -> (Vec<Action>, Visibility) {
    let mut resident = Resident::new(start);
    let actions = events.iter().map(|e| resident.handle(*e)).collect();
    (actions, resident.visibility())
}

#[test]
fn shortcut_hides_the_front_window_and_shows_it_again() {
    let (actions, end) = run(ACTIVE, &[Event::Toggle, Event::Toggle]);
    assert_eq!(actions, [Action::Hide, Action::Show]);
    assert_eq!(end, ACTIVE);
}

#[test]
fn shortcut_brings_a_window_behind_other_apps_to_the_front_instead_of_hiding_it() {
    // 他のアプリをクリックして、画面は見えたまま後ろに回った
    let (actions, end) = run(ACTIVE, &[Event::Activated(false), Event::Toggle]);
    assert_eq!(actions, [Action::Nothing, Action::Show]);
    assert_eq!(end, ACTIVE);
}

#[test]
fn compose_menu_always_shows_and_never_hides() {
    for start in [Visibility::Hidden, BEHIND, ACTIVE] {
        let (actions, end) = run(start, &[Event::Compose]);
        assert_eq!(actions, [Action::Show], "{start:?} から");
        assert_eq!(end, ACTIVE);
    }
}

#[test]
fn close_button_hides_instead_of_quitting() {
    let (actions, end) = run(ACTIVE, &[Event::CloseRequested]);
    assert_eq!(actions, [Action::Hide]);
    assert_eq!(end, Visibility::Hidden);
}

#[test]
fn deactivation_arriving_after_hide_keeps_it_hidden() {
    // 隠すとウィンドウが前面から外れるので、その知らせが Hide の後に届く
    let (actions, end) = run(ACTIVE, &[Event::Toggle, Event::Activated(false)]);
    assert_eq!(actions, [Action::Hide, Action::Nothing]);
    assert_eq!(end, Visibility::Hidden);
}

#[test]
fn activation_after_show_marks_the_window_active() {
    let (_, end) = run(BEHIND, &[Event::Activated(true)]);
    assert_eq!(end, ACTIVE);
}

#[test]
fn quit_menu_quits_from_any_state() {
    for start in [Visibility::Hidden, BEHIND, ACTIVE] {
        assert_eq!(run(start, &[Event::Quit]).0, [Action::Quit]);
    }
}

#[test]
fn default_shortcut_is_option_command_space() {
    assert_eq!(Shortcut::DEFAULT.label(), "⌥⌘Space");
    let all = Shortcut {
        control: true,
        option: true,
        shift: true,
        command: true,
        key: Key::Space,
    };
    assert_eq!(all.label(), "⌃⌥⇧⌘Space");
}

/// 出したメニューを覚え、行を選ぶ操作をテストから起こせる偽物。
#[derive(Default)]
struct FakeMenu {
    installed: Option<(Vec<MenuEntry>, Emit)>,
    fail: bool,
}

impl FakeMenu {
    fn labels(&self) -> Vec<String> {
        self.installed
            .as_ref()
            .unwrap()
            .0
            .iter()
            .map(|e| match e {
                MenuEntry::Item {
                    label, shortcut, ..
                } => match shortcut {
                    Some(s) => format!("{label} {}", s.label()),
                    None => label.clone(),
                },
                MenuEntry::Note(text) => format!("（{text}）"),
                MenuEntry::Separator => "---".into(),
            })
            .collect()
    }

    fn select(&self, label: &str) {
        let (entries, emit) = self.installed.as_ref().unwrap();
        let event = entries
            .iter()
            .find_map(|e| match e {
                MenuEntry::Item {
                    label: l, event, ..
                } if l == label => Some(*event),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} という行が無い"));
        emit(event);
    }
}

impl StatusMenu for FakeMenu {
    fn install(&mut self, entries: &[MenuEntry], emit: Emit) -> Result<(), String> {
        if self.fail {
            return Err("メニューバーに出せなかった".into());
        }
        self.installed = Some((entries.to_vec(), emit));
        Ok(())
    }
}

#[derive(Default)]
struct FakeHotkey {
    registered: Option<(Shortcut, Emit)>,
    taken: bool,
}

impl FakeHotkey {
    fn press(&self) {
        let (_, emit) = self.registered.as_ref().unwrap();
        emit(Event::Toggle);
    }
}

impl GlobalHotkey for FakeHotkey {
    fn register(&mut self, shortcut: Shortcut, emit: Emit) -> Result<(), String> {
        if self.taken {
            return Err("他のアプリが使っている".into());
        }
        self.registered = Some((shortcut, emit));
        Ok(())
    }
}

fn recorder() -> (Emit, Arc<Mutex<Vec<Event>>>) {
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = got.clone();
    (Arc::new(move |e| sink.lock().unwrap().push(e)), got)
}

#[test]
fn installs_compose_and_quit_menu_and_the_default_shortcut() {
    let (mut menu, mut hotkey) = (FakeMenu::default(), FakeHotkey::default());
    let (emit, got) = recorder();

    let installed = install(&mut menu, &mut hotkey, Shortcut::DEFAULT, emit);

    assert_eq!(installed.menu, Ok(()));
    assert_eq!(installed.hotkey, Ok(()));
    assert_eq!(menu.labels(), ["要望を書く ⌥⌘Space", "---", "終了"]);
    assert_eq!(hotkey.registered.as_ref().unwrap().0, Shortcut::DEFAULT);

    menu.select("要望を書く");
    hotkey.press();
    menu.select("終了");
    assert_eq!(
        *got.lock().unwrap(),
        [Event::Compose, Event::Toggle, Event::Quit]
    );
}

#[test]
fn shortcut_taken_by_another_app_is_explained_in_the_menu() {
    let mut menu = FakeMenu::default();
    let mut hotkey = FakeHotkey {
        taken: true,
        ..Default::default()
    };
    let (emit, _) = recorder();

    let installed = install(&mut menu, &mut hotkey, Shortcut::DEFAULT, emit);

    assert!(installed.hotkey.is_err());
    assert_eq!(installed.menu, Ok(()));
    assert_eq!(
        menu.labels(),
        [
            "要望を書く",
            "（⌥⌘Space は他のアプリが使っていて登録できなかった）",
            "---",
            "終了"
        ]
    );
}

#[test]
fn menu_failure_is_reported_but_the_shortcut_still_works() {
    let mut menu = FakeMenu {
        fail: true,
        ..Default::default()
    };
    let mut hotkey = FakeHotkey::default();
    let (emit, got) = recorder();

    let installed = install(&mut menu, &mut hotkey, Shortcut::DEFAULT, emit);

    assert!(installed.menu.is_err());
    hotkey.press();
    assert_eq!(*got.lock().unwrap(), [Event::Toggle]);
}

#[test]
fn icon_is_a_template_image_with_dots_cut_out() {
    let rgba = icon_rgba();
    assert_eq!(rgba.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
    let alpha = |x: u32, y: u32| rgba[((y * ICON_SIZE + x) * 4 + 3) as usize];
    // 色は黒だけ。macOS がメニューバーの明暗に合わせて塗り直す
    assert!(rgba.chunks(4).all(|p| p[..3] == [0, 0, 0]));
    assert_eq!(alpha(0, 0), 0, "角は透明");
    assert_eq!(alpha(6, 18), 255, "吹き出しの中は塗る");
    assert_eq!(alpha(16, 14), 0, "真ん中の点は抜く");
    assert_eq!(alpha(8, 26), 255, "尾がある");
}
