use std::sync::{Arc, Mutex};

use super::*;

use Screen::{Clipboard, Compose, Launcher};

const ACTIVE: Visibility = Visibility::Shown { active: true };
const BEHIND: Visibility = Visibility::Shown { active: false };
const HIDDEN: Visibility = Visibility::Hidden;

/// 全部隠れた状態から出来事を順に流し、返した Action と、最後の各画面の見え方を返す。
fn run(events: &[Event]) -> (Vec<Action>, Resident) {
    let mut resident = Resident::new();
    let actions = events.iter().map(|e| resident.handle(*e)).collect();
    (actions, resident)
}

/// ショートカットのある 3 画面の見え方。設定画面の出し入れは `settings_*` のテストで見る
fn views(r: &Resident) -> [Visibility; 3] {
    Screen::WITH_SHORTCUT.map(|s| r.visibility(s))
}

fn show(screen: Screen, fresh: bool) -> Action {
    Action::Show { screen, fresh }
}

fn hide(screen: Screen, focus: Focus) -> Action {
    Action::Hide { screen, focus }
}

#[test]
fn starts_with_every_screen_hidden() {
    assert_eq!(views(&Resident::new()), [HIDDEN; 3]);
}

#[test]
fn each_shortcut_shows_and_hides_only_its_own_screen() {
    for screen in Screen::ALL {
        let (actions, r) = run(&[Event::Toggle(screen), Event::Toggle(screen)]);
        assert_eq!(
            actions,
            [show(screen, true), hide(screen, Focus::HideApp)],
            "{screen:?}"
        );
        assert_eq!(views(&r), [HIDDEN; 3], "{screen:?}");
    }
}

#[test]
fn showing_another_screen_leaves_the_first_one_visible_behind() {
    let (actions, r) = run(&[Event::Toggle(Compose), Event::Toggle(Clipboard)]);
    assert_eq!(actions, [show(Compose, true), show(Clipboard, true)]);
    assert_eq!(views(&r), [BEHIND, ACTIVE, HIDDEN]);
}

#[test]
fn hiding_a_screen_opened_from_another_returns_focus_to_that_screen() {
    // 要望入力画面で書いている途中に履歴を出し、戻したら、要望入力画面に貼り付けられるようにする
    let (actions, r) = run(&[
        Event::Toggle(Compose),
        Event::Toggle(Clipboard),
        Event::Done(Clipboard),
    ]);
    assert_eq!(actions[2], hide(Clipboard, Focus::Screen(Compose)));
    assert_eq!(views(&r), [ACTIVE, HIDDEN, HIDDEN]);
}

#[test]
fn hiding_a_screen_opened_from_another_app_returns_to_that_app_and_keeps_others_visible() {
    // 要望入力画面は見えたまま他のアプリの後ろにある。そのアプリからランチャーを出して開いた
    let (actions, r) = run(&[
        Event::Toggle(Compose),
        Event::Activated(Compose, false),
        Event::Toggle(Launcher),
        Event::Done(Launcher),
    ]);
    assert_eq!(actions[3], hide(Launcher, Focus::OtherApp));
    assert_eq!(views(&r), [BEHIND, HIDDEN, HIDDEN]);
}

#[test]
fn done_with_nothing_else_visible_hides_the_app_to_return_to_the_previous_app() {
    let (actions, r) = run(&[Event::Toggle(Clipboard), Event::Done(Clipboard)]);
    assert_eq!(actions[1], hide(Clipboard, Focus::HideApp));
    assert_eq!(views(&r), [HIDDEN; 3]);
}

#[test]
fn returning_to_a_screen_that_was_hidden_meanwhile_falls_back_to_the_previous_app() {
    let (actions, r) = run(&[
        Event::Toggle(Compose),
        Event::Toggle(Launcher),
        Event::Close(Compose),
        Event::Toggle(Launcher),
    ]);
    assert_eq!(
        actions[2],
        hide(Compose, Focus::Keep),
        "後ろの画面を閉じても前面は変えない"
    );
    assert_eq!(actions[3], hide(Launcher, Focus::HideApp));
    assert_eq!(views(&r), [HIDDEN; 3]);
}

#[test]
fn shortcut_brings_a_screen_behind_other_apps_to_the_front_instead_of_hiding_it() {
    let (actions, r) = run(&[
        Event::Toggle(Compose),
        Event::Activated(Compose, false),
        Event::Toggle(Compose),
    ]);
    assert_eq!(
        actions[2],
        show(Compose, false),
        "出し直しなので書きかけは残す"
    );
    assert_eq!(views(&r), [ACTIVE, HIDDEN, HIDDEN]);
}

#[test]
fn bringing_a_screen_forward_from_another_app_returns_there_when_hidden() {
    // 要望入力画面から履歴を出した後、他のアプリへ移り、そこから履歴のショートカットで前へ出した
    let (actions, _) = run(&[
        Event::Toggle(Compose),
        Event::Toggle(Clipboard),
        Event::Activated(Clipboard, false),
        Event::Toggle(Clipboard),
        Event::Done(Clipboard),
    ]);
    assert_eq!(actions[4], hide(Clipboard, Focus::OtherApp));
}

#[test]
fn clicking_a_screen_back_from_another_app_returns_there_when_done() {
    // 要望入力画面から履歴を出し、テキストエディタへ移り、履歴のウィンドウをクリックして前へ戻して Enter で戻した
    let (actions, r) = run(&[
        Event::Toggle(Compose),
        Event::Toggle(Clipboard),
        Event::Activated(Clipboard, false),
        Event::Activated(Clipboard, true),
        Event::Done(Clipboard),
    ]);
    assert_eq!(
        actions[4],
        hide(Clipboard, Focus::OtherApp),
        "テキストエディタへ戻して、すぐ ⌘V で貼れるようにする"
    );
    assert_eq!(views(&r), [BEHIND, HIDDEN, HIDDEN]);
}

#[test]
fn clicking_a_screen_from_another_mytool_screen_returns_to_that_screen() {
    // 履歴を出した後に要望入力画面をクリックし、要望入力画面を隠した
    let (actions, r) = run(&[
        Event::Toggle(Compose),
        Event::Toggle(Clipboard),
        Event::Activated(Compose, true),
        Event::Activated(Clipboard, false),
        Event::Toggle(Compose),
    ]);
    assert_eq!(actions[4], hide(Compose, Focus::Screen(Clipboard)));
    assert_eq!(views(&r), [HIDDEN, ACTIVE, HIDDEN]);
}

#[test]
fn activation_that_follows_show_keeps_where_it_came_from() {
    // 出したウィンドウが前面になった知らせは、出した後に届く。戻る先を消さない
    let (actions, _) = run(&[
        Event::Toggle(Compose),
        Event::Toggle(Clipboard),
        Event::Activated(Compose, false),
        Event::Activated(Clipboard, true),
        Event::Done(Clipboard),
    ]);
    assert_eq!(actions[4], hide(Clipboard, Focus::Screen(Compose)));
}

#[test]
fn shortcut_of_a_screen_behind_another_mytool_screen_brings_it_forward() {
    let (actions, r) = run(&[
        Event::Toggle(Compose),
        Event::Toggle(Clipboard),
        Event::Toggle(Compose),
    ]);
    assert_eq!(actions[2], show(Compose, false));
    assert_eq!(views(&r), [ACTIVE, BEHIND, HIDDEN]);
}

#[test]
fn menu_always_shows_and_never_hides() {
    for screen in Screen::ALL {
        let (actions, r) = run(&[Event::Open(screen), Event::Open(screen)]);
        assert_eq!(actions, [show(screen, true), show(screen, false)]);
        assert_eq!(r.visibility(screen), ACTIVE);
    }
}

#[test]
fn close_and_done_on_a_hidden_screen_do_nothing() {
    let (actions, _) = run(&[Event::Close(Launcher), Event::Done(Clipboard)]);
    assert_eq!(actions, [Action::Nothing, Action::Nothing]);
}

#[test]
fn deactivation_arriving_after_hide_keeps_it_hidden() {
    // 隠すとウィンドウが前面から外れるので、その知らせが Hide の後に届く
    let (actions, r) = run(&[
        Event::Toggle(Launcher),
        Event::Toggle(Launcher),
        Event::Activated(Launcher, false),
        Event::Activated(Launcher, true),
    ]);
    assert_eq!(actions[2..], [Action::Nothing, Action::Nothing]);
    assert_eq!(r.visibility(Launcher), HIDDEN);
}

#[test]
fn quit_menu_quits_from_any_state() {
    for events in [
        &[][..],
        &[Event::Toggle(Compose)],
        &[Event::Toggle(Launcher)],
    ] {
        let mut r = run(events).1;
        assert_eq!(r.handle(Event::Quit), Action::Quit);
    }
}

#[test]
fn default_shortcuts_do_not_overlap_and_read_like_the_menu() {
    let labels: Vec<_> = Screen::WITH_SHORTCUT
        .iter()
        .map(|s| s.default_shortcut().unwrap().label())
        .collect();
    assert_eq!(labels, ["⌥⌘Space", "⌃⌘V", "⌥⌘O"]);
    let all = Shortcut::new(
        &[
            Modifier::Command,
            Modifier::Shift,
            Modifier::Option,
            Modifier::Control,
        ],
        Key::Space,
    );
    assert_eq!(
        all.label(),
        "⌃⌥⇧⌘Space",
        "押す順に関わらず macOS の順に並べる"
    );
}

#[test]
fn screen_names_for_the_env_variable() {
    assert_eq!(Screen::from_env_name("clipboard"), Some(Clipboard));
    assert_eq!(Screen::from_env_name("launcher"), Some(Launcher));
    assert_eq!(Screen::from_env_name("settings"), Some(Screen::Settings));
    assert_eq!(Screen::from_env_name("resident"), None);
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

/// 登録したショートカットを覚え、押す操作をテストから起こせる偽物。`taken` のキーは他のアプリが使っている
#[derive(Default)]
struct FakeHotkey {
    registered: Vec<(Shortcut, Event)>,
    emit: Option<Emit>,
    taken: Vec<Key>,
}

impl FakeHotkey {
    fn press(&self, key: Key) {
        let (_, event) = self
            .registered
            .iter()
            .find(|(s, _)| s.key == key)
            .unwrap_or_else(|| panic!("{key:?} は登録されていない"));
        (self.emit.as_ref().unwrap())(*event);
    }
}

impl GlobalHotkey for FakeHotkey {
    fn register(&mut self, bindings: &[(Shortcut, Event)], emit: Emit) -> Vec<Result<(), String>> {
        self.emit = Some(emit);
        // 本物と同じく、前に登録したものを外してから登録する
        self.registered.clear();
        bindings
            .iter()
            .map(|(shortcut, event)| {
                if self.taken.contains(&shortcut.key) {
                    return Err("他のアプリが使っている".into());
                }
                self.registered.push((*shortcut, *event));
                Ok(())
            })
            .collect()
    }
}

fn recorder() -> (Emit, Arc<Mutex<Vec<Event>>>) {
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = got.clone();
    (Arc::new(move |e| sink.lock().unwrap().push(e)), got)
}

#[test]
fn installs_a_menu_row_and_a_shortcut_for_each_screen() {
    let (mut menu, mut hotkey) = (FakeMenu::default(), FakeHotkey::default());
    let (emit, got) = recorder();

    let installed = install(&mut menu, &mut hotkey, &Shortcuts::default(), emit);

    assert_eq!(installed.menu, Ok(()));
    assert_eq!(
        installed.hotkeys,
        [(Compose, Ok(())), (Clipboard, Ok(())), (Launcher, Ok(()))]
    );
    assert_eq!(
        menu.labels(),
        [
            "要望を書く ⌥⌘Space",
            "クリップボード履歴 ⌃⌘V",
            "アプリを開く ⌥⌘O",
            "---",
            "設定… ⌘,",
            "終了"
        ]
    );

    menu.select("クリップボード履歴");
    hotkey.press(Key::O);
    hotkey.press(Key::Space);
    menu.select("設定…");
    menu.select("終了");
    assert_eq!(
        *got.lock().unwrap(),
        [
            Event::Open(Clipboard),
            Event::Toggle(Launcher),
            Event::Toggle(Compose),
            Event::Open(Screen::Settings),
            Event::Quit
        ]
    );
}

#[test]
fn shortcut_taken_by_another_app_is_explained_under_its_row() {
    let mut menu = FakeMenu::default();
    let mut hotkey = FakeHotkey {
        taken: vec![Key::V],
        ..Default::default()
    };
    let (emit, got) = recorder();

    let installed = install(&mut menu, &mut hotkey, &Shortcuts::default(), emit);

    assert!(installed.hotkeys[1].1.is_err());
    assert_eq!(installed.menu, Ok(()));
    assert_eq!(
        menu.labels(),
        [
            "要望を書く ⌥⌘Space",
            "クリップボード履歴",
            "（⌃⌘V は他のアプリが使っていて登録できなかった）",
            "アプリを開く ⌥⌘O",
            "---",
            "設定… ⌘,",
            "終了"
        ]
    );
    // 登録できなかった画面も、メニューからは開ける。ほかのショートカットは効く
    menu.select("クリップボード履歴");
    hotkey.press(Key::O);
    assert_eq!(
        *got.lock().unwrap(),
        [Event::Open(Clipboard), Event::Toggle(Launcher)]
    );
}

#[test]
fn menu_failure_is_reported_but_the_shortcuts_still_work() {
    let mut menu = FakeMenu {
        fail: true,
        ..Default::default()
    };
    let mut hotkey = FakeHotkey::default();
    let (emit, got) = recorder();

    let installed = install(&mut menu, &mut hotkey, &Shortcuts::default(), emit);

    assert!(installed.menu.is_err());
    hotkey.press(Key::V);
    assert_eq!(*got.lock().unwrap(), [Event::Toggle(Clipboard)]);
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

#[test]
fn settings_window_opens_from_the_menu_and_hides_like_the_others() {
    let (actions, r) = run(&[
        Event::Toggle(Compose),
        Event::Open(Screen::Settings),
        Event::Close(Screen::Settings),
    ]);
    assert_eq!(
        actions,
        [
            show(Compose, true),
            show(Screen::Settings, true),
            hide(Screen::Settings, Focus::Screen(Compose))
        ]
    );
    assert_eq!(r.visibility(Screen::Settings), HIDDEN);
    assert_eq!(r.visibility(Compose), ACTIVE);
}

#[test]
fn installing_again_replaces_the_shortcuts_and_the_menu() {
    let (mut menu, mut hotkey) = (FakeMenu::default(), FakeHotkey::default());
    let (emit, got) = recorder();
    install(&mut menu, &mut hotkey, &Shortcuts::default(), emit.clone());

    // ランチャーを ⌃⌥L に変え、クリップボード履歴のショートカットを外した
    let mut changed = Shortcuts::default();
    changed.set(
        Launcher,
        Some(Shortcut::new(
            &[Modifier::Control, Modifier::Option],
            Key::Letter('L'),
        )),
    );
    changed.set(Clipboard, None);
    let installed = install(&mut menu, &mut hotkey, &changed, emit);

    assert_eq!(installed.hotkeys, [(Compose, Ok(())), (Launcher, Ok(()))]);
    assert_eq!(
        menu.labels(),
        [
            "要望を書く ⌥⌘Space",
            "クリップボード履歴",
            "アプリを開く ⌃⌥L",
            "---",
            "設定… ⌘,",
            "終了"
        ],
        "外した画面は表記も知らせも出さない"
    );
    assert_eq!(hotkey.registered.len(), 2, "前の登録は残さない");
    hotkey.press(Key::Letter('L'));
    assert_eq!(*got.lock().unwrap(), [Event::Toggle(Launcher)]);
}
