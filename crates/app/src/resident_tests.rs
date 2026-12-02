//! 常駐の配線（`resident::start`）とデモ画面のテスト。メニュー・ショートカット・アプリの見え方・
//! クリップボード・アプリの一覧は偽物にする。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::SystemTime;

use clipboard_history::{FakePasteboard, History};
use gpui::{AnyWindowHandle, AppContext, Entity, Focusable, TestAppContext};
use launcher::AppSource;
use request::store::RequestStore;
use resident::place::{MemoryPlaceStore, Rect};
use resident::shortcuts::{MemoryShortcutStore, ShortcutStore};
use resident::{
    Emit, Event, GlobalHotkey, Key, MenuEntry, Modifier, Presence, Screen, Shortcut, Shortcuts,
    StatusMenu,
};

use crate::clipboard::{self, ClipboardScreen, POLL_INTERVAL};
use crate::composer::Composer;
use crate::demo::ScriptedAssistant;
use crate::launcher::{self as launcher_view, LauncherView};
use crate::launcher_demo::{FakeApps, FakeOpener};
use crate::resident::{Running, Screens, Shell, start};
use crate::resident_demo::{Layer, PLACE_TOUR, ResidentDemo, TOUR, TourStep};
use crate::settings::{self as settings_view, SettingsView};

use Screen::{Clipboard, Compose, Launcher};

struct FakeMenu(Rc<RefCell<Vec<MenuEntry>>>);

impl StatusMenu for FakeMenu {
    fn install(&mut self, entries: &[MenuEntry], _: Emit) -> Result<(), String> {
        *self.0.borrow_mut() = entries.to_vec();
        Ok(())
    }
}

/// 今登録しているショートカットを覚える偽物。本物と同じく、登録し直すたびに前のものを外す。
/// `taken` の組み合わせは他のアプリが使っていて登録できない
#[derive(Clone, Default)]
struct FakeHotkey {
    registered: Rc<RefCell<Vec<Shortcut>>>,
    taken: Rc<RefCell<Vec<Shortcut>>>,
}

impl GlobalHotkey for FakeHotkey {
    fn register(&mut self, bindings: &[(Shortcut, Event)], _: Emit) -> Vec<Result<(), String>> {
        let mut registered = self.registered.borrow_mut();
        registered.clear();
        bindings
            .iter()
            .map(|(shortcut, _)| {
                if self.taken.borrow().contains(shortcut) {
                    return Err("他のアプリが使っている".into());
                }
                registered.push(*shortcut);
                Ok(())
            })
            .collect()
    }
}

/// 呼ばれた順に覚えておく偽物。
#[derive(Default)]
struct FakePresence(RefCell<Vec<&'static str>>);

impl FakePresence {
    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

impl Presence for FakePresence {
    fn hide_from_dock(&self) {
        self.0.borrow_mut().push("hide_from_dock");
    }
    fn bring_to_front(&self) {
        self.0.borrow_mut().push("bring_to_front");
    }
    fn hide(&self) {
        self.0.borrow_mut().push("hide");
    }
    fn yield_focus(&self) {
        self.0.borrow_mut().push("yield_focus");
    }
}

struct Started<'a> {
    cx: &'a mut TestAppContext,
    running: Running,
    compose: Entity<Composer>,
    clipboard: Entity<ClipboardScreen>,
    launcher: Entity<LauncherView>,
    settings: Entity<SettingsView>,
    shortcut_store: Rc<MemoryShortcutStore>,
    hotkey: FakeHotkey,
    fake_clipboard: Rc<FakePasteboard>,
    opener: Rc<FakeOpener>,
    presence: Rc<FakePresence>,
    entries: Rc<RefCell<Vec<MenuEntry>>>,
    _tmp: tempfile::TempDir,
}

impl Started<'_> {
    fn send(&mut self, event: Event) {
        (self.running.emit)(event);
        self.cx.run_until_parked();
    }

    fn window(&self, screen: Screen) -> Option<AnyWindowHandle> {
        self.running.windows.borrow().get(screen)
    }

    /// 開いているウィンドウを持つ画面。
    fn open_screens(&self) -> Vec<Screen> {
        Screen::ALL
            .into_iter()
            .filter(|s| self.window(*s).is_some())
            .collect()
    }

    fn compose_text(&mut self) -> String {
        self.compose
            .read_with(self.cx, |c, cx| c.input().read(cx).text().to_string())
    }

    /// その画面の入力欄に、その画面のウィンドウの中でフォーカスがあるか。
    fn focused(&mut self, screen: Screen) -> bool {
        let window = self.window(screen).expect("その画面は開いていない");
        let handle = self.cx.update(|cx| match screen {
            Compose => self.compose.read(cx).input().focus_handle(cx),
            Clipboard => self.clipboard.read(cx).search().focus_handle(cx),
            Launcher => self.launcher.read(cx).input().focus_handle(cx),
            Screen::Settings => self.settings.read(cx).focus_handle(cx),
        });
        window
            .update(self.cx, |_, window, _| handle.is_focused(window))
            .unwrap()
    }

    /// 今登録しているグローバルショートカットの表記。
    fn registered(&self) -> Vec<String> {
        self.hotkey
            .registered
            .borrow()
            .iter()
            .map(|s| s.label())
            .collect()
    }

    /// メニューの行。ショートカットの表記は行の右に、登録できなかった知らせは（）で囲む
    fn menu_rows(&self) -> Vec<String> {
        self.entries
            .borrow()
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

    /// 開いている設定画面のウィンドウへキーを送る（gpui のキーの書き方。例: "ctrl-alt-l"）
    fn press_in_settings(&mut self, keys: &str) {
        let window = self
            .window(Screen::Settings)
            .expect("設定画面は開いていない");
        for k in keys.split(' ') {
            self.cx
                .dispatch_keystroke(window, gpui::Keystroke::parse(k).unwrap());
        }
        self.cx.run_until_parked();
    }

    fn click_field(&mut self, screen: Screen) {
        self.settings.update(self.cx, |v, cx| v.click(screen, cx));
        self.cx.run_until_parked();
    }

    /// その画面のウィンドウを前面にしてから、他のアプリをクリックしたことにする。
    /// テストの環境ではウィンドウは自分からは前面にならないので、前面になった知らせを先に送る
    fn click_other_app(&mut self, screen: Screen) {
        self.send(Event::Activated(screen, false));
    }
}

fn start_with_fakes(cx: &mut TestAppContext) -> Started<'_> {
    start_with_places(cx, Rc::new(MemoryPlaceStore::default()))
}

/// 位置と大きさの保存先を渡して起動する。`places` は前の起動で保存した中身のつもり
fn start_with_places(cx: &mut TestAppContext, places: Rc<MemoryPlaceStore>) -> Started<'_> {
    start_with(
        cx,
        places,
        Rc::new(MemoryShortcutStore::default()),
        FakeHotkey::default(),
    )
}

/// 保存先と、ショートカットの登録口を渡して起動する。`shortcuts` は前の起動で保存した中身のつもり
fn start_with(
    cx: &mut TestAppContext,
    places: Rc<MemoryPlaceStore>,
    shortcuts: Rc<MemoryShortcutStore>,
    hotkey: FakeHotkey,
) -> Started<'_> {
    let tmp = tempfile::tempdir().unwrap();
    let presence = Rc::new(FakePresence::default());
    let entries = Rc::new(RefCell::new(Vec::new()));
    let fake_clipboard = Rc::new(FakePasteboard::new(None));
    let opener = Rc::new(FakeOpener::default());
    let shell = Shell {
        menu: Box::new(FakeMenu(entries.clone())),
        hotkey: Box::new(hotkey.clone()),
        presence: presence.clone(),
        places,
        shortcuts: shortcuts.clone(),
    };
    let store = Box::new(RequestStore::new(tmp.path()));
    let (running, compose, clipboard, launcher, settings) = cx.update(|cx| {
        crate::composer::bind_keys(cx);
        launcher_view::bind_keys(cx);
        clipboard::bind_keys(cx);
        settings_view::bind_keys(cx);
        let asker = Rc::new(ScriptedAssistant::new(vec![]));
        let screens = Screens {
            compose: cx.new(|cx| Composer::new(asker, store, cx)),
            clipboard: cx.new(|cx| {
                let mut s = ClipboardScreen::new(
                    History::default(),
                    fake_clipboard.clone(),
                    Rc::new(SystemTime::now),
                    cx,
                );
                s.start_polling(cx);
                s
            }),
            launcher: cx.new(|cx| {
                LauncherView::new(FakeApps.apps(), opener.clone(), fake_clipboard.clone(), cx)
            }),
            settings: cx.new(|cx| SettingsView::new(shortcuts.load(), cx)),
            apps: Rc::new(FakeApps),
        };
        let (compose, clipboard, launcher, settings) = (
            screens.compose.clone(),
            screens.clipboard.clone(),
            screens.launcher.clone(),
            screens.settings.clone(),
        );
        (
            start(cx, shell, screens, Compose),
            compose,
            clipboard,
            launcher,
            settings,
        )
    });
    cx.run_until_parked();
    Started {
        cx,
        running,
        compose,
        clipboard,
        launcher,
        settings,
        shortcut_store: shortcuts,
        hotkey,
        fake_clipboard,
        opener,
        presence,
        entries,
        _tmp: tmp,
    }
}

/// その画面のウィンドウの位置と大きさ（x, y, 幅, 高さ）。
fn bounds_of(s: &mut Started<'_>, screen: Screen) -> (f32, f32, f32, f32) {
    let window = s.window(screen).expect("その画面は開いていない");
    let b = window.update(s.cx, |_, w, _| w.bounds()).unwrap();
    (
        b.origin.x.into(),
        b.origin.y.into(),
        b.size.width.into(),
        b.size.height.into(),
    )
}

/// テストの主の画面（幅 1920・高さ 1080）の見分けの名前。保存ファイルに書く値
fn test_display(cx: &mut TestAppContext) -> String {
    cx.update(|cx| cx.primary_display().unwrap().uuid().unwrap().to_string())
}

#[gpui::test]
fn first_time_compose_is_centered_and_launcher_and_history_sit_high(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    // 760×640 を 1920×1080 の真ん中に: x = 580、y = 220
    assert_eq!(bounds_of(&mut s, Compose), (580., 220., 760., 640.));
    s.send(Event::Toggle(Launcher));
    // 上と下の余白を 1 : 3 に: 余白 1080 - 440 = 640 の 1/4 で y = 160
    assert_eq!(bounds_of(&mut s, Launcher), (640., 160., 640., 440.));
    s.send(Event::Toggle(Clipboard));
    // 余白 1080 - 560 = 520 の 1/4 で y = 130
    assert_eq!(bounds_of(&mut s, Clipboard), (640., 130., 640., 560.));
}

#[gpui::test]
fn resized_screen_comes_back_with_the_same_size_after_hiding(cx: &mut TestAppContext) {
    let places = Rc::new(MemoryPlaceStore::default());
    let mut s = start_with_places(cx, places.clone());
    s.send(Event::Toggle(Launcher));
    let window = s.window(Launcher).unwrap();
    s.cx.simulate_window_resize(window, gpui::size(gpui::px(800.), gpui::px(500.)));
    s.cx.run_until_parked();
    // 大きさを変えた時点で、隠す前に保存している（隠さずに終わっても次に使える）。動かしていない要望入力画面は書かない
    let display = test_display(s.cx);
    assert_eq!(
        places.text(),
        format!("launcher\t{display}\t640\t160\t800\t500\n")
    );

    s.send(Event::Toggle(Launcher));
    assert!(s.window(Launcher).is_none());
    s.send(Event::Toggle(Launcher));
    // 開き直した新しいウィンドウが、覚えた大きさで出る
    assert!(s.window(Launcher) != Some(window));
    assert_eq!(bounds_of(&mut s, Launcher), (640., 160., 800., 500.));
}

#[gpui::test]
fn after_restart_each_screen_opens_where_it_was_saved(cx: &mut TestAppContext) {
    let display = test_display(cx);
    // 前の起動で保存した中身。要望入力画面は左上寄り、ランチャーは右下寄り
    let places = Rc::new(MemoryPlaceStore::new(&format!(
        "compose\t{display}\t40\t60\t700\t600\nlauncher\t{display}\t1200\t600\t600\t400\n"
    )));
    let mut s = start_with_places(cx, places);
    assert_eq!(bounds_of(&mut s, Compose), (40., 60., 700., 600.));
    s.send(Event::Toggle(Launcher));
    assert_eq!(bounds_of(&mut s, Launcher), (1200., 600., 600., 400.));
    // 覚えていないクリップボード履歴は、初めての位置
    s.send(Event::Toggle(Clipboard));
    assert_eq!(bounds_of(&mut s, Clipboard), (640., 130., 640., 560.));
}

#[gpui::test]
fn saved_on_a_detached_display_opens_in_the_center_of_the_main_display(cx: &mut TestAppContext) {
    // 外付けの画面（今はつながっていない）の上で覚えた位置
    let places = Rc::new(MemoryPlaceStore::new(
        "launcher\tdetached-display\t2500\t300\t700\t500\n",
    ));
    let mut s = start_with_places(cx, places);
    s.send(Event::Toggle(Launcher));
    // 覚えた大きさ 700×500 のまま、1920×1080 の真ん中に: x = 610、y = 290
    assert_eq!(bounds_of(&mut s, Launcher), (610., 290., 700., 500.));
}

#[gpui::test]
fn saved_partly_off_the_display_is_pulled_inside(cx: &mut TestAppContext) {
    let display = test_display(cx);
    // 右へ 200 はみ出していた
    let places = Rc::new(MemoryPlaceStore::new(&format!(
        "clipboard\t{display}\t1480\t100\t640\t560\n"
    )));
    let mut s = start_with_places(cx, places);
    s.send(Event::Toggle(Clipboard));
    // 右端を画面の右端にそろえる: x = 1920 - 640 = 1280
    assert_eq!(bounds_of(&mut s, Clipboard), (1280., 100., 640., 560.));
}

#[gpui::test]
fn broken_saved_file_still_opens_screens_at_the_first_place(cx: &mut TestAppContext) {
    let places = Rc::new(MemoryPlaceStore::new(
        "\u{0}壊れた\tファイル\nlauncher\tx\n",
    ));
    let mut s = start_with_places(cx, places);
    assert_eq!(bounds_of(&mut s, Compose), (580., 220., 760., 640.));
    s.send(Event::Toggle(Launcher));
    assert_eq!(bounds_of(&mut s, Launcher), (640., 160., 640., 440.));
}

#[gpui::test]
fn quitting_saves_where_the_shown_screens_are(cx: &mut TestAppContext) {
    let places = Rc::new(MemoryPlaceStore::default());
    let mut s = start_with_places(cx, places.clone());
    let display = test_display(s.cx);
    s.send(Event::Quit);
    assert_eq!(
        places.text(),
        format!("compose\t{display}\t580\t220\t760\t640\n")
    );
}

#[gpui::test]
fn starts_out_of_the_dock_with_three_menu_rows_and_shortcuts(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);

    assert_eq!(s.presence.take(), ["hide_from_dock", "bring_to_front"]);
    assert_eq!(s.registered(), ["⌥⌘Space", "⌃⌘V", "⌥⌘O"]);
    assert_eq!(
        s.menu_rows(),
        [
            "要望を書く ⌥⌘Space",
            "クリップボード履歴 ⌃⌘V",
            "アプリを開く ⌥⌘O",
            "---",
            "設定… ⌘,",
            "終了"
        ]
    );
    // 起動した直後は要望入力画面だけを出す
    assert_eq!(s.open_screens(), [Compose]);
    assert!(s.focused(Compose));
}

#[gpui::test]
fn each_shortcut_shows_and_hides_only_its_own_screen(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.cx.update(|cx| {
        s.compose.update(cx, |c, cx| {
            c.input()
                .update(cx, |input, cx| input.set_text("書きかけ".into(), cx))
        })
    });
    s.presence.take();

    s.send(Event::Toggle(Clipboard));
    assert_eq!(s.open_screens(), [Compose, Clipboard]);
    assert!(s.focused(Clipboard));
    s.send(Event::Toggle(Launcher));
    assert_eq!(s.open_screens(), [Compose, Clipboard, Launcher]);
    assert!(s.focused(Launcher));

    // ランチャーを隠すと、ランチャーを出す前に前面だったクリップボード履歴へ戻る。アプリは隠さない
    s.send(Event::Toggle(Launcher));
    assert_eq!(s.open_screens(), [Compose, Clipboard]);
    assert!(s.focused(Clipboard));
    s.send(Event::Toggle(Clipboard));
    assert_eq!(s.open_screens(), [Compose]);
    assert!(s.focused(Compose));
    assert_eq!(s.presence.take(), ["bring_to_front", "bring_to_front"]);
    assert_eq!(
        s.compose_text(),
        "書きかけ",
        "ほかの画面の出し入れで書きかけは変わらない"
    );

    // 最後の画面を隠したら、アプリごと隠して直前のアプリへ戻す
    s.send(Event::Toggle(Compose));
    assert!(s.open_screens().is_empty());
    assert_eq!(s.presence.take(), ["hide"]);

    // 出し直しても書きかけは残っている
    s.send(Event::Toggle(Compose));
    assert_eq!(s.open_screens(), [Compose]);
    assert!(s.focused(Compose));
    assert_eq!(s.compose_text(), "書きかけ");
}

#[gpui::test]
fn showing_again_while_asking_to_clear_keeps_typing_out_of_the_input(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    let window = s.window(Compose).unwrap();
    s.cx.simulate_input(window, "要望");
    s.cx.simulate_keystrokes(window, "cmd-enter");
    s.cx.run_until_parked();
    s.cx.simulate_keystrokes(window, "cmd-n");
    s.cx.run_until_parked();
    let messages = |s: &mut Started| {
        s.compose
            .read_with(s.cx, |c, _| c.conversation().messages().len())
    };
    let confirming = |s: &mut Started| {
        s.compose
            .read_with(s.cx, |c, _| c.is_confirming_new_request())
    };
    assert!(confirming(&mut s));
    assert_eq!(messages(&mut s), 2);

    s.send(Event::Toggle(Compose));
    assert!(s.open_screens().is_empty());
    s.send(Event::Toggle(Compose));

    // 出し直しても確かめる表示は残り、打った文字や ⌘Enter は覆いの裏の入力欄に届かない
    let window = s.window(Compose).unwrap();
    assert!(confirming(&mut s));
    assert!(!s.focused(Compose));
    s.cx.simulate_input(window, "x");
    s.cx.simulate_keystrokes(window, "cmd-enter");
    s.cx.run_until_parked();
    assert_eq!(s.compose_text(), "");
    assert_eq!(messages(&mut s), 2);
    // esc で戻れば入力欄に戻る
    s.cx.simulate_keystrokes(window, "escape");
    s.cx.run_until_parked();
    assert!(s.focused(Compose));
}

#[gpui::test]
fn opening_an_app_hides_only_the_launcher(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.click_other_app(Compose);
    s.presence.take();

    s.send(Event::Open(Launcher));
    s.cx.update(|cx| {
        s.launcher.update(cx, |v, cx| {
            v.input()
                .update(cx, |input, cx| input.set_text("stop".into(), cx))
        })
    });
    s.cx.run_until_parked();
    s.cx.update(|cx| s.launcher.update(cx, |v, cx| v.open_selected(cx)));
    s.cx.run_until_parked();

    assert_eq!(s.opener.opened(), ["ストップウォッチ"]);
    assert_eq!(s.open_screens(), [Compose], "要望入力画面は見えたまま残す");
    // 他のアプリから呼んだので、要望入力画面を前に出さず、他のアプリへフォーカスを返す
    assert_eq!(s.presence.take(), ["bring_to_front", "yield_focus"]);
}

#[gpui::test]
fn copying_an_answer_hides_only_the_launcher_and_the_history_records_it(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.click_other_app(Compose);
    s.presence.take();

    s.send(Event::Open(Launcher));
    s.cx.update(|cx| {
        s.launcher.update(cx, |v, cx| {
            v.input()
                .update(cx, |input, cx| input.set_text("1,000*1.5".into(), cx))
        })
    });
    s.cx.run_until_parked();
    s.cx.update(|cx| s.launcher.update(cx, |v, cx| v.confirm_selected(cx)));
    s.cx.executor().advance_clock(POLL_INTERVAL);
    s.cx.run_until_parked();

    assert_eq!(s.fake_clipboard.content().as_deref(), Some("1500"));
    assert!(s.opener.opened().is_empty());
    assert_eq!(s.open_screens(), [Compose], "要望入力画面は見えたまま残す");
    // 他のアプリから呼んだので、他のアプリへフォーカスを返す（すぐ ⌘V で貼れる）
    assert_eq!(s.presence.take(), ["bring_to_front", "yield_focus"]);
    // クリップボード履歴は、ランチャーが入れた答えも覚える
    let latest = s.clipboard.read_with(s.cx, |c, _| {
        c.history()
            .entries()
            .first()
            .and_then(|e| e.text().map(str::to_owned))
    });
    assert_eq!(latest.as_deref(), Some("1500"));
}

#[gpui::test]
fn restoring_from_the_history_hides_only_that_screen_and_returns_focus(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    // 要望入力画面を閉じ、他のアプリだけを使っている
    s.send(Event::Close(Compose));
    s.fake_clipboard.copy("貼り付けたい文");
    s.cx.executor().advance_clock(POLL_INTERVAL);
    s.cx.run_until_parked();
    s.fake_clipboard.copy("今のクリップボード");
    s.cx.executor().advance_clock(POLL_INTERVAL);
    s.cx.run_until_parked();
    s.presence.take();

    s.send(Event::Toggle(Clipboard));
    s.cx.update(|cx| {
        s.clipboard.update(cx, |c, cx| {
            c.select_next(cx);
            c.restore_selected(cx);
        })
    });
    s.cx.run_until_parked();

    assert_eq!(
        s.fake_clipboard.content().as_deref(),
        Some("貼り付けたい文")
    );
    assert!(s.open_screens().is_empty());
    // 見えている画面が無いので、アプリごと隠して直前のアプリへ戻す（すぐ ⌘V で貼れる）
    assert_eq!(s.presence.take(), ["bring_to_front", "hide"]);
}

#[gpui::test]
fn restoring_from_the_history_opened_in_compose_returns_to_compose(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.fake_clipboard.copy("貼り付けたい文");
    s.cx.executor().advance_clock(POLL_INTERVAL);
    s.cx.run_until_parked();
    s.presence.take();

    s.send(Event::Toggle(Clipboard));
    s.cx.update(|cx| s.clipboard.update(cx, |c, cx| c.restore_selected(cx)));
    s.cx.run_until_parked();

    assert_eq!(s.open_screens(), [Compose]);
    assert!(
        s.focused(Compose),
        "要望入力画面へ戻り、そのまま貼り付けられる"
    );
    assert_eq!(s.presence.take(), ["bring_to_front"]);
}

#[gpui::test]
fn history_keeps_recording_copies_while_hidden(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    assert!(s.window(Clipboard).is_none());

    for text in ["1 つ目", "2 つ目"] {
        s.fake_clipboard.copy(text);
        s.cx.executor().advance_clock(POLL_INTERVAL);
        s.cx.run_until_parked();
    }

    let texts = |s: &mut Started| {
        s.clipboard.read_with(s.cx, |c, _| {
            c.history()
                .entries()
                .iter()
                .map(|e| e.text().unwrap_or("<画像>").to_string())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(texts(&mut s), ["2 つ目", "1 つ目"]);

    // 出すと、隠しているあいだに覚えたものが新しい順に並んでいる
    s.send(Event::Toggle(Clipboard));
    let previews: Vec<_> = s.clipboard.read_with(s.cx, |c, _| {
        c.rows().into_iter().map(|r| r.preview).collect()
    });
    assert_eq!(previews, ["2 つ目", "1 つ目"]);
}

#[gpui::test]
fn reopening_clears_the_search_of_history_and_launcher(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.send(Event::Toggle(Launcher));
    s.cx.update(|cx| {
        s.launcher.update(cx, |v, cx| {
            v.input()
                .update(cx, |input, cx| input.set_text("cal".into(), cx))
        })
    });
    s.send(Event::Toggle(Launcher));
    s.send(Event::Toggle(Launcher));

    let query = s
        .launcher
        .read_with(s.cx, |v, cx| v.input().read(cx).text().to_string());
    assert_eq!(query, "");
    let count = s.launcher.read_with(s.cx, |v, _| v.state().hits().len());
    assert_eq!(count, FakeApps.apps().len());
}

#[gpui::test]
fn close_button_and_escape_hide_only_that_screen(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.send(Event::Toggle(Clipboard));
    s.send(Event::Toggle(Launcher));

    // ランチャーで Esc を押した
    let launcher = s.window(Launcher).unwrap();
    s.cx.simulate_keystrokes(launcher, "escape");
    s.cx.run_until_parked();
    assert_eq!(s.open_screens(), [Compose, Clipboard]);

    // クリップボード履歴の閉じるボタンを押した。ウィンドウは gpui では閉じず、こちらで閉じる
    let window = s.window(Clipboard).unwrap();
    let mut vcx = gpui::VisualTestContext::from_window(window, s.cx);
    let closed = vcx.simulate_close();
    s.cx.run_until_parked();
    assert!(!closed);
    assert_eq!(s.open_screens(), [Compose]);
}

#[gpui::test]
fn menu_shows_a_screen_behind_other_apps_without_hiding_it(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.click_other_app(Compose);
    s.presence.take();

    s.send(Event::Toggle(Compose));
    assert_eq!(s.open_screens(), [Compose]);
    assert_eq!(s.presence.take(), ["bring_to_front"]);
    s.send(Event::Open(Compose));
    assert_eq!(s.open_screens(), [Compose]);
}

/// 台本を流して、各手のあとの様子を集める。
fn run_tour(
    cx: &mut TestAppContext,
) -> (
    Entity<ResidentDemo>,
    &mut gpui::VisualTestContext,
    Vec<String>,
) {
    let (demo, vcx, after) = run_steps(cx, TOUR);
    (demo, vcx, after.into_iter().map(|a| a.caption).collect())
}

/// 台本の 1 手のあとの様子。
struct After {
    caption: String,
    /// ランチャーの窓の位置と大きさ（隠していれば None）
    launcher: Option<Rect>,
    clipboard: Option<Rect>,
}

fn run_steps<'a>(
    cx: &'a mut TestAppContext,
    tour: &'static [(u64, TourStep)],
) -> (
    Entity<ResidentDemo>,
    &'a mut gpui::VisualTestContext,
    Vec<After>,
) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Box::new(RequestStore::new(tmp.path()));
    let (demo, vcx) = cx.add_window_view(|_, cx| {
        let composer =
            cx.new(|cx| Composer::new(Rc::new(ScriptedAssistant::new(vec![])), store, cx));
        ResidentDemo::new(composer, cx)
    });
    let mut after = Vec::new();
    for (_, step) in tour {
        demo.update(vcx, |demo, cx| demo.apply(*step, cx));
        // 画面からの知らせと、クリップボードを見に行く処理を進める
        vcx.executor().advance_clock(POLL_INTERVAL);
        vcx.run_until_parked();
        after.push(demo.read_with(vcx, |d, _| After {
            caption: d.caption().to_string(),
            launcher: d.rect(Launcher),
            clipboard: d.rect(Clipboard),
        }));
    }
    (demo, vcx, after)
}

/// 位置の台本: 動かして隠し、出し直すと同じ位置と大きさで出る。はみ出した位置は寄せる。起動し直しても同じ位置に出る
#[gpui::test]
fn place_tour_reopens_where_the_window_was_left(cx: &mut TestAppContext) {
    let (demo, vcx, after) = run_steps(cx, PLACE_TOUR);
    let step = |i: usize| PLACE_TOUR[i].1;
    let at = |i: usize| &after[i];

    // 0: 初めて出す → 上寄りの真ん中（デスクトップ 1200×690 に 540×380: x = 330、y = (690 - 380) / 4 = 77.5）
    assert!(matches!(
        step(0),
        TourStep::Event(Event::Toggle(Launcher), _)
    ));
    assert_eq!(at(0).launcher, Some(Rect::new(330., 77.5, 540., 380.)));
    assert!(at(0).caption.contains("初めてなので上寄りの真ん中に出した"));

    // 1, 2: 動かして縮めた
    assert!(matches!(step(1), TourStep::Drag(Launcher, ..)));
    assert!(matches!(step(2), TourStep::Resize(Launcher, ..)));
    let moved = at(2).launcher.unwrap();
    assert_eq!(moved, Rect::new(630., 307.5, 440., 300.));

    // 3: 隠した → 4: 出し直すと、隠す前と同じ位置と大きさ
    assert_eq!(at(3).launcher, None);
    assert_eq!(at(4).launcher, Some(moved));
    assert!(at(4).caption.contains("覚えた位置と大きさで出した"));

    // 5: 右へ動かして、一部をデスクトップの外へはみ出させた（x = 890、幅 440 で右端 1330 > 1200）
    assert_eq!(at(5).launcher.unwrap().x, 890.);
    assert!(at(5).caption.contains("はみ出している"));
    // 6, 7: 隠して出し直すと、右端をデスクトップの右端にそろえる（x = 1200 - 440 = 760）
    let pulled = Rect::new(760., 307.5, 440., 300.);
    assert_eq!(at(7).launcher, Some(pulled));
    assert!(
        at(7)
            .caption
            .contains("覚えた位置 x 890 y 308 でははみ出すので、デスクトップの内側へ寄せて x 760 y 308 に出した"),
        "{}",
        at(7).caption
    );

    // 8: 起動し直した → ランチャーは隠れている
    assert!(matches!(step(8), TourStep::Restart));
    assert_eq!(at(8).launcher, None);
    // 9: 出すと、終了する前の位置（保存先から読み直した値）
    assert_eq!(at(9).launcher, Some(pulled));
    assert!(at(9).caption.contains("覚えた位置と大きさで出した"));

    // 10: 覚えていないクリップボード履歴は、初めての位置（580×480: x = 310、y = (690 - 480) / 4 = 52.5）
    assert_eq!(at(10).clipboard, Some(Rect::new(310., 52.5, 580., 480.)));

    demo.read_with(vcx, |d, _| {
        assert!(
            d.saved_text()
                .contains("launcher\tデスクトップ\t760\t307.5\t440\t300")
        );
    });
}

/// 位置の台本は `MYTOOL_DEMO=window-position` で選ぶ。要望入力画面には会話を流さない
#[test]
fn place_tour_is_chosen_by_name() {
    let (composer, tour) = crate::resident_demo::tour("window-position");
    assert_eq!(composer, "idle");
    assert!(tour.iter().any(|(_, s)| matches!(s, TourStep::Restart)));
    let (composer, tour) = crate::resident_demo::tour("two-turns");
    assert_eq!(composer, "two-turns");
    assert_eq!(tour.len(), TOUR.len());
}

#[gpui::test]
fn demo_tour_shows_each_screen_from_the_menu_and_shortcuts(cx: &mut TestAppContext) {
    let (demo, vcx, captions) = run_tour(cx);

    for (i, ((_, step), caption)) in TOUR.iter().zip(&captions).enumerate() {
        assert!(!caption.is_empty(), "{i} 手目 {step:?}");
    }
    let joined = captions.join("\n");
    for expected in [
        "メニューの「クリップボード履歴」を選んだ → クリップボード履歴を前面に出した",
        "⌃⌘V を押した → クリップボード履歴だけを隠した、直前の他のアプリへフォーカスを返した",
        "クリップボード履歴は隠れたまま覚えた",
        "クリップボードに戻した → クリップボード履歴だけを隠した、直前の他のアプリへフォーカスを返した",
        "が貼り付いた",
        "⌥⌘O を押した → ランチャーを前面に出した",
        "を開いた → ランチャーだけを隠した",
        "⌥⌘Space を押した → 後ろにあった要望入力を前面に出した",
        "Esc を押した → クリップボード履歴だけを隠した、要望入力へ戻した",
        "見えている画面が無いので",
    ] {
        assert!(
            joined.contains(expected),
            "{expected} が説明に無い:\n{joined}"
        );
    }

    demo.read_with(vcx, |d, cx| {
        // 隠しているあいだにコピーした文を覚えている
        let history: Vec<_> = d
            .clipboard()
            .read(cx)
            .history()
            .entries()
            .iter()
            .map(|e| e.text().unwrap_or("<画像>").to_string())
            .collect();
        assert!(history.iter().any(|t| t.contains("会議メモ")));
        assert_eq!(d.pasted().len(), 1, "戻した文を他のアプリに貼った");
        for screen in Screen::ALL {
            assert_eq!(d.visibility(screen), resident::Visibility::Hidden);
        }
        assert_eq!(d.front(), Layer::OtherApp);
        let TourStep::Type(draft) = TOUR[0].1 else {
            panic!("台本の最初は書きかけの文を置く手にする");
        };
        assert_eq!(
            d.composer().read(cx).input().read(cx).text(),
            draft,
            "隠して出し直しても書きかけの文が残る"
        );
    });
}

/// 本物のメニューの表記と、デモの台本の説明に書いたキーがずれていないか。
#[test]
fn demo_tour_names_the_real_shortcuts() {
    for (_, step) in TOUR.iter().chain(PLACE_TOUR) {
        if let TourStep::Event(Event::Toggle(screen), what) = step {
            assert_eq!(
                *what,
                format!("{} を押した", screen.default_shortcut().unwrap().label()),
                "{screen:?}"
            );
        }
    }
}

// ---- 設定画面でショートカットを変える ----

fn combo(modifiers: &[Modifier], key: Key) -> Shortcut {
    Shortcut::new(modifiers, key)
}

#[gpui::test]
fn settings_opens_from_the_menu_and_with_cmd_comma(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.send(Event::Open(Screen::Settings));
    assert_eq!(s.open_screens(), [Compose, Screen::Settings]);
    assert!(s.focused(Screen::Settings));

    s.send(Event::Close(Screen::Settings));
    assert_eq!(s.open_screens(), [Compose]);

    // 要望入力画面が前面にあるときに ⌘, を押した
    let compose = s.window(Compose).unwrap();
    s.cx.dispatch_keystroke(compose, gpui::Keystroke::parse("cmd-,").unwrap());
    s.cx.run_until_parked();
    assert_eq!(s.open_screens(), [Compose, Screen::Settings]);
}

#[gpui::test]
fn changing_a_shortcut_registers_it_at_once_saves_it_and_updates_the_menu(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.send(Event::Open(Screen::Settings));

    s.click_field(Launcher);
    assert_eq!(
        s.registered(),
        Vec::<String>::new(),
        "キーを待つあいだは、押した組み合わせを横取りしないよう全部外す"
    );

    s.press_in_settings("ctrl-alt-l");
    assert_eq!(s.registered(), ["⌥⌘Space", "⌃⌘V", "⌃⌥L"]);
    assert_eq!(s.menu_rows()[2], "アプリを開く ⌃⌥L");
    assert!(
        s.shortcut_store
            .text()
            .contains("launcher\tcontrol+option+l")
    );
    assert_eq!(
        s.open_screens(),
        [Compose, Screen::Settings],
        "設定画面は出したまま"
    );
}

#[gpui::test]
fn removing_a_shortcut_keeps_the_menu_row_without_a_key(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.send(Event::Open(Screen::Settings));
    s.click_field(Clipboard);
    s.press_in_settings("backspace");

    assert_eq!(s.registered(), ["⌥⌘Space", "⌥⌘O"]);
    assert_eq!(s.menu_rows()[1], "クリップボード履歴");
    assert_eq!(s.menu_rows()[2], "アプリを開く ⌥⌘O", "知らせの行は出さない");
    assert!(s.shortcut_store.text().contains("clipboard\tnone"));
}

#[gpui::test]
fn rejected_combination_is_not_registered_or_saved(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.send(Event::Open(Screen::Settings));
    s.click_field(Compose);

    // ランチャーが使っている組み合わせ、修飾キーなし
    s.press_in_settings("alt-cmd-o k");
    s.settings.read_with(s.cx, |v, _| {
        let e = v.editor();
        assert_eq!(e.recording(), Some(Compose), "待ったまま");
        assert_eq!(
            e.rejected().map(|r| r.message()).as_deref(),
            Some("K だけでは使えません。⌘ ⌥ ⌃ ⇧ のどれかと一緒に押してください")
        );
        assert_eq!(*e.shortcuts(), Shortcuts::default());
    });
    assert_eq!(s.shortcut_store.text(), "", "保存していない");

    // Esc は取りやめで、画面は閉じない。外していたショートカットは元に戻す
    s.press_in_settings("escape");
    assert_eq!(s.registered(), ["⌥⌘Space", "⌃⌘V", "⌥⌘O"]);
    assert_eq!(s.open_screens(), [Compose, Screen::Settings]);
    // 待っていないときの Esc は、ほかの画面と同じく設定画面を隠す
    s.press_in_settings("escape");
    assert_eq!(s.open_screens(), [Compose]);
}

#[gpui::test]
fn shortcut_taken_by_another_app_is_shown_in_the_field_and_the_menu(cx: &mut TestAppContext) {
    let hotkey = FakeHotkey::default();
    hotkey.taken.borrow_mut().push(combo(
        &[Modifier::Control, Modifier::Option],
        Key::Letter('L'),
    ));
    let mut s = start_with(
        cx,
        Rc::new(MemoryPlaceStore::default()),
        Rc::new(MemoryShortcutStore::default()),
        hotkey,
    );
    s.send(Event::Open(Screen::Settings));
    s.click_field(Launcher);
    s.press_in_settings("ctrl-alt-l");

    s.settings.read_with(s.cx, |v, _| {
        assert_eq!(
            v.editor().failure(Launcher).as_deref(),
            Some("⌃⌥L は他のアプリが使っていて登録できませんでした。別の組み合わせにしてください")
        );
    });
    assert_eq!(
        &s.menu_rows()[2..4],
        [
            "アプリを開く",
            "（⌃⌥L は他のアプリが使っていて登録できなかった）"
        ]
    );
    assert_eq!(s.registered(), ["⌥⌘Space", "⌃⌘V"]);

    // 既定に戻せば登録でき、知らせも消える
    s.settings.update(s.cx, |v, cx| v.reset(cx));
    s.cx.run_until_parked();
    assert_eq!(s.registered(), ["⌥⌘Space", "⌃⌘V", "⌥⌘O"]);
    s.settings
        .read_with(s.cx, |v, _| assert_eq!(v.editor().failure(Launcher), None));
    assert_eq!(s.menu_rows()[2], "アプリを開く ⌥⌘O");
}

#[gpui::test]
fn starts_with_the_saved_shortcuts(cx: &mut TestAppContext) {
    let store = Rc::new(MemoryShortcutStore::new(
        "compose\tcontrol+option+space\nclipboard\tnone\n",
    ));
    let s = start_with(
        cx,
        Rc::new(MemoryPlaceStore::default()),
        store,
        FakeHotkey::default(),
    );
    assert_eq!(s.registered(), ["⌃⌥Space", "⌥⌘O"]);
    assert_eq!(s.menu_rows()[0], "要望を書く ⌃⌥Space");
}

#[gpui::test]
fn broken_saved_shortcuts_start_with_the_defaults(cx: &mut TestAppContext) {
    let store = Rc::new(MemoryShortcutStore::new("compose\t???\n"));
    let s = start_with(
        cx,
        Rc::new(MemoryPlaceStore::default()),
        store,
        FakeHotkey::default(),
    );
    assert_eq!(s.registered(), ["⌥⌘Space", "⌃⌘V", "⌥⌘O"]);
}

#[gpui::test]
fn leaving_settings_while_waiting_for_keys_registers_the_shortcuts_again(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.send(Event::Open(Screen::Settings));

    // 他のアプリへ移った
    s.click_field(Launcher);
    s.send(Event::Activated(Screen::Settings, false));
    assert_eq!(s.registered(), ["⌥⌘Space", "⌃⌘V", "⌥⌘O"]);
    s.settings
        .read_with(s.cx, |v, _| assert_eq!(v.editor().recording(), None));

    // 閉じるボタンで隠した
    s.send(Event::Activated(Screen::Settings, true));
    s.click_field(Launcher);
    s.send(Event::Close(Screen::Settings));
    assert_eq!(s.registered(), ["⌥⌘Space", "⌃⌘V", "⌥⌘O"]);
}

#[gpui::test]
fn cmd_comma_while_waiting_is_taken_as_the_pressed_combination(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);
    s.send(Event::Open(Screen::Settings));
    s.click_field(Launcher);
    s.press_in_settings("cmd-,");
    s.settings.read_with(s.cx, |v, _| {
        assert_eq!(
            v.editor().rejected().map(|r| r.message()).as_deref(),
            Some("⌘, はどのアプリでも使う操作なので使えません")
        );
    });
}
