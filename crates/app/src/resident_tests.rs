//! 常駐の配線（`resident::start`）とデモ画面のテスト。メニュー・ショートカット・アプリの見え方・
//! クリップボード・アプリの一覧は偽物にする。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::SystemTime;

use clipboard_history::{FakePasteboard, History};
use gpui::{AnyWindowHandle, AppContext, Entity, Focusable, TestAppContext};
use launcher::AppSource;
use request::store::RequestStore;
use resident::{Emit, Event, GlobalHotkey, MenuEntry, Presence, Screen, Shortcut, StatusMenu};

use crate::clipboard::{self, ClipboardScreen, POLL_INTERVAL};
use crate::composer::Composer;
use crate::demo::ScriptedAssistant;
use crate::launcher::{self as launcher_view, LauncherView};
use crate::launcher_demo::{FakeApps, FakeOpener};
use crate::resident::{Running, Screens, Shell, start};
use crate::resident_demo::{Layer, ResidentDemo, TOUR, TourStep};

use Screen::{Clipboard, Compose, Launcher};

struct FakeMenu(Rc<RefCell<Vec<MenuEntry>>>);

impl StatusMenu for FakeMenu {
    fn install(&mut self, entries: &[MenuEntry], _: Emit) -> Result<(), String> {
        *self.0.borrow_mut() = entries.to_vec();
        Ok(())
    }
}

struct FakeHotkey(Rc<RefCell<Vec<Shortcut>>>);

impl GlobalHotkey for FakeHotkey {
    fn register(&mut self, bindings: &[(Shortcut, Event)], _: Emit) -> Vec<Result<(), String>> {
        self.0
            .borrow_mut()
            .extend(bindings.iter().map(|(shortcut, _)| *shortcut));
        bindings.iter().map(|_| Ok(())).collect()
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
    fake_clipboard: Rc<FakePasteboard>,
    opener: Rc<FakeOpener>,
    presence: Rc<FakePresence>,
    entries: Rc<RefCell<Vec<MenuEntry>>>,
    registered: Rc<RefCell<Vec<Shortcut>>>,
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
        });
        window
            .update(self.cx, |_, window, _| handle.is_focused(window))
            .unwrap()
    }

    /// その画面のウィンドウを前面にしてから、他のアプリをクリックしたことにする。
    /// テストの環境ではウィンドウは自分からは前面にならないので、前面になった知らせを先に送る
    fn click_other_app(&mut self, screen: Screen) {
        self.send(Event::Activated(screen, false));
    }
}

fn start_with_fakes(cx: &mut TestAppContext) -> Started<'_> {
    let tmp = tempfile::tempdir().unwrap();
    let presence = Rc::new(FakePresence::default());
    let entries = Rc::new(RefCell::new(Vec::new()));
    let registered = Rc::new(RefCell::new(Vec::new()));
    let fake_clipboard = Rc::new(FakePasteboard::new(None));
    let opener = Rc::new(FakeOpener::default());
    let shell = Shell {
        menu: Box::new(FakeMenu(entries.clone())),
        hotkey: Box::new(FakeHotkey(registered.clone())),
        presence: presence.clone(),
    };
    let store = Box::new(RequestStore::new(tmp.path()));
    let (running, compose, clipboard, launcher) = cx.update(|cx| {
        crate::composer::bind_keys(cx);
        launcher_view::bind_keys(cx);
        clipboard::bind_keys(cx);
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
            launcher: cx.new(|cx| LauncherView::new(FakeApps.apps(), opener.clone(), cx)),
            apps: Rc::new(FakeApps),
        };
        let (compose, clipboard, launcher) = (
            screens.compose.clone(),
            screens.clipboard.clone(),
            screens.launcher.clone(),
        );
        (
            start(cx, shell, screens, Compose),
            compose,
            clipboard,
            launcher,
        )
    });
    cx.run_until_parked();
    Started {
        cx,
        running,
        compose,
        clipboard,
        launcher,
        fake_clipboard,
        opener,
        presence,
        entries,
        registered,
        _tmp: tmp,
    }
}

#[gpui::test]
fn starts_out_of_the_dock_with_three_menu_rows_and_shortcuts(cx: &mut TestAppContext) {
    let mut s = start_with_fakes(cx);

    assert_eq!(s.presence.take(), ["hide_from_dock", "bring_to_front"]);
    let labels: Vec<_> = s
        .registered
        .borrow()
        .iter()
        .map(|shortcut| shortcut.label())
        .collect();
    assert_eq!(labels, ["⌥⌘Space", "⌃⌘V", "⌥⌘O"]);
    let rows: Vec<_> = s
        .entries
        .borrow()
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item {
                label, shortcut, ..
            } => Some(format!(
                "{label}{}",
                shortcut
                    .map(|s| format!(" {}", s.label()))
                    .unwrap_or_default()
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [
            "要望を書く ⌥⌘Space",
            "クリップボード履歴 ⌃⌘V",
            "アプリを開く ⌥⌘O",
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
                .map(|e| e.text.clone())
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
    let tmp = tempfile::tempdir().unwrap();
    let store = Box::new(RequestStore::new(tmp.path()));
    let (demo, vcx) = cx.add_window_view(|_, cx| {
        let composer =
            cx.new(|cx| Composer::new(Rc::new(ScriptedAssistant::new(vec![])), store, cx));
        ResidentDemo::new(composer, cx)
    });
    let mut captions = Vec::new();
    for (_, step) in TOUR {
        demo.update(vcx, |demo, cx| demo.apply(*step, cx));
        // 画面からの知らせと、クリップボードを見に行く処理を進める
        vcx.executor().advance_clock(POLL_INTERVAL);
        vcx.run_until_parked();
        captions.push(demo.read_with(vcx, |d, _| d.caption().to_string()));
    }
    (demo, vcx, captions)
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
            .map(|e| e.text.clone())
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
    for (_, step) in TOUR {
        if let TourStep::Event(Event::Toggle(screen), what) = step {
            assert_eq!(
                *what,
                format!("{} を押した", screen.shortcut().label()),
                "{screen:?}"
            );
        }
    }
}
