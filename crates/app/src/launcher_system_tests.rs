//! ランチャーの、画面のロック・スリープ・ゴミ箱を空にするなどのシステムの操作の行の画面のテスト。
//! 操作は行おうとしたことを覚えるだけの偽物（[`RecordingSystem`]）にし、本物の操作は行わない。

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use ::launcher::files::DEBOUNCE;
use ::launcher::system::{RecordingSystem, SystemAction};
use ::launcher::usage::MemoryUsageStore;
use ::launcher::{AppSource, Launcher, Selected};
use clipboard_history::FakePasteboard;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::launcher::{self, LauncherView, Notice, RowText, SYSTEM_BADGE};
use crate::launcher_demo::{self, FakeApps, FakeFiles, FakeIcons, FakeOpener};
use crate::screens::ScreenEvent;

struct Opened<'a> {
    view: Entity<LauncherView>,
    cx: &'a mut VisualTestContext,
    events: Rc<RefCell<Vec<ScreenEvent>>>,
}

/// 作り物のアプリとファイルと、`runner` で操作を行うランチャー
fn open(
    cx: &mut TestAppContext,
    runner: Rc<RecordingSystem>,
    store: Rc<MemoryUsageStore>,
    icons: Option<Arc<FakeIcons>>,
) -> Opened<'_> {
    cx.update(launcher::bind_keys);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let opener = Rc::new(FakeOpener::default());
        let mut view = LauncherView::with_usage(
            FakeApps.apps(),
            opener.clone(),
            Rc::new(FakePasteboard::default()),
            store,
            cx,
        );
        view.enable_files(Rc::new(FakeFiles::new(Duration::ZERO)), opener);
        view.set_home(Some(PathBuf::from(launcher_demo::HOME)));
        if let Some(icons) = icons {
            view.enable_icons(icons);
        }
        view.enable_system(runner);
        view.focus_input(window, cx);
        view
    });
    cx.run_until_parked();
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &ScreenEvent, _| {
            sink.borrow_mut().push(*e)
        })
        .detach()
    });
    Opened { view, cx, events }
}

fn type_and_settle(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    cx.executor()
        .advance_clock(DEBOUNCE + Duration::from_millis(10));
    cx.run_until_parked();
}

fn names(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |v, _| {
        let s = v.state();
        s.hits().iter().map(|h| s.hit_name(h).to_string()).collect()
    })
}

fn confirming(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> Option<SystemAction> {
    view.read_with(cx, |v, _| v.state().confirming())
}

#[gpui::test]
fn an_action_row_has_a_mark_instead_of_an_icon_and_a_system_badge(cx: &mut TestAppContext) {
    let icons = Arc::new(FakeIcons::default());
    let Opened { view, cx, .. } = open(cx, Rc::default(), Rc::default(), Some(icons.clone()));
    type_and_settle(cx, "lock");
    // 別名「Lock Screen」の先頭で一致する操作が、途中で一致するアプリ（「Clock Face」、ファイル名 Color Picker の「カラーピッカー」）より上
    assert_eq!(
        names(&view, cx),
        ["画面をロック", "Clock Face", "カラーピッカー"]
    );

    let row = view.update_in(cx, |v, window, _| v.row_text(0, window));
    assert_eq!(
        row,
        RowText {
            name: ("画面をロック".into(), vec![]),
            file_name: Some(("Lock Screen".into(), std::iter::once(0..4).collect())),
            folder: None,
            badge: Some(SYSTEM_BADGE),
        }
    );
    // 右下の件数は、操作をアプリと分けて数える
    assert_eq!(
        view.read_with(cx, |v, _| v.count_label()),
        "アプリ 2 件・操作 1 件・ファイル 0 件"
    );
    // アプリの行には札を出さない
    let app_row = view.update_in(cx, |v, window, _| v.row_text(1, window));
    assert_eq!(app_row.badge, None);

    assert!(cx.debug_bounds("hit-0-mark").is_some());
    assert!(cx.debug_bounds("hit-0-badge").is_some());
    // gpui 0.2.2 の debug_bounds は前のフレームの要素も残す（何も打っていないときの 1 行目はアプリだった）ので、
    // 「操作の行にアイコンが無い」ことは、下でアイコンを読みに行かないことで確かめる
    assert!(cx.debug_bounds("hit-1-icon").is_some());
    // 操作の行のアイコンは読みに行かない
    assert!(
        icons
            .read()
            .iter()
            .all(|p| p != &SystemAction::LockScreen.usage_key())
    );
}

#[gpui::test]
fn enter_on_lock_runs_it_at_once_and_records_it(cx: &mut TestAppContext) {
    let runner = Rc::new(RecordingSystem::default());
    let store = Rc::new(MemoryUsageStore::default());
    let Opened { view, cx, events } = open(cx, runner.clone(), store.clone(), None);
    type_and_settle(cx, "ロック");
    assert_eq!(
        view.read_with(cx, |v, _| v
            .state()
            .selected_row()
            .map(|r| matches!(r, Selected::System(SystemAction::LockScreen)))),
        Some(true)
    );

    cx.simulate_keystrokes("enter");
    assert_eq!(runner.ran(), [SystemAction::LockScreen]);
    assert_eq!(*events.borrow(), [ScreenEvent::Done]);
    assert_eq!(
        view.read_with(cx, |v, _| v.notice().cloned()),
        Some(Notice::Ran("画面をロック".into()))
    );
    assert_eq!(
        store
            .saved()
            .get(&SystemAction::LockScreen.usage_key())
            .unwrap()
            .count,
        1
    );
}

#[gpui::test]
fn emptying_the_trash_asks_in_the_window_and_runs_on_the_second_enter(cx: &mut TestAppContext) {
    let runner = Rc::new(RecordingSystem::default());
    let Opened { view, cx, events } = open(cx, runner.clone(), Rc::default(), None);
    type_and_settle(cx, "ゴミ箱");
    assert_eq!(names(&view, cx), ["ゴミ箱を空にする"]);
    assert!(cx.debug_bounds("launcher-confirm").is_none());

    cx.simulate_keystrokes("enter");
    // まだ行わず、画面の下に問いを出す。画面は閉じない
    assert!(runner.ran().is_empty());
    assert!(events.borrow().is_empty());
    assert_eq!(confirming(&view, cx), Some(SystemAction::EmptyTrash));
    assert!(cx.debug_bounds("launcher-confirm-question").is_some());

    cx.simulate_keystrokes("enter");
    assert_eq!(runner.ran(), [SystemAction::EmptyTrash]);
    assert_eq!(*events.borrow(), [ScreenEvent::Done]);
    assert_eq!(confirming(&view, cx), None);
    assert_eq!(
        view.read_with(cx, |v, _| v.notice().cloned()),
        Some(Notice::Ran("ゴミ箱を空にする".into()))
    );
}

#[gpui::test]
fn escape_while_asking_drops_the_question_and_keeps_the_window(cx: &mut TestAppContext) {
    let runner = Rc::new(RecordingSystem::default());
    let Opened { view, cx, events } = open(cx, runner.clone(), Rc::default(), None);
    type_and_settle(cx, "shutdown");
    cx.simulate_keystrokes("enter");
    assert_eq!(confirming(&view, cx), Some(SystemAction::ShutDown));

    cx.simulate_keystrokes("escape");
    assert_eq!(confirming(&view, cx), None);
    assert!(events.borrow().is_empty());
    assert!(runner.ran().is_empty());

    // 問いが無いときの Esc は、今までどおり画面を閉じる
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [ScreenEvent::Dismissed]);
    assert!(runner.ran().is_empty());
}

#[gpui::test]
fn moving_to_another_row_drops_the_question(cx: &mut TestAppContext) {
    let runner = Rc::new(RecordingSystem::default());
    let Opened { view, cx, .. } = open(cx, runner.clone(), Rc::default(), None);
    // 「re」には「再起動」（別名 Restart・Reboot）のほか、アプリもいくつか一致する
    type_and_settle(cx, "re");
    let rows = names(&view, cx);
    assert!(rows.len() >= 2, "{rows:?}");
    let at = rows.iter().position(|n| n == "再起動").unwrap();
    for _ in 0..at {
        cx.simulate_keystrokes("down");
    }
    cx.simulate_keystrokes("enter");
    assert_eq!(confirming(&view, cx), Some(SystemAction::Restart));

    cx.simulate_keystrokes(if at == 0 { "down" } else { "up" });
    assert_eq!(confirming(&view, cx), None);
    assert!(runner.ran().is_empty());
}

#[gpui::test]
fn a_failed_action_is_reported_and_not_recorded(cx: &mut TestAppContext) {
    let runner = Rc::new(RecordingSystem::failing());
    let store = Rc::new(MemoryUsageStore::default());
    let Opened { view, cx, events } = open(cx, runner.clone(), store.clone(), None);
    type_and_settle(cx, "スリープ");
    cx.simulate_keystrokes("enter");
    assert_eq!(runner.ran(), [SystemAction::Sleep]);
    assert!(events.borrow().is_empty());
    assert_eq!(
        view.read_with(cx, |v, _| v.notice().cloned()),
        Some(Notice::Failed(
            "「スリープ」を行えなかった: デモのため行わない".into()
        ))
    );
    assert!(store.saved().is_empty());
}

#[gpui::test]
fn reopening_the_window_puts_frequent_actions_on_top(cx: &mut TestAppContext) {
    let runner = Rc::new(RecordingSystem::default());
    let store = Rc::new(MemoryUsageStore::default());
    let Opened { view, cx, .. } = open(cx, runner.clone(), store.clone(), None);
    type_and_settle(cx, "lock");
    cx.simulate_keystrokes("enter");

    // 常駐では画面を出し直すときに記録を読み直す
    view.update(cx, |v, cx| v.reset(FakeApps.apps(), cx));
    cx.run_until_parked();
    let (first, frequent) = view.read_with(cx, |v, _| {
        let s = v.state();
        (s.hit_name(&s.hits()[0]).to_string(), s.frequent_count())
    });
    assert_eq!(first, "画面をロック");
    assert_eq!(frequent, 1);
    // 出し直しても操作の行を出し続ける
    type_and_settle(cx, "再起動");
    assert_eq!(names(&view, cx), ["再起動"]);
    assert!(store.saves() >= 1);
}

#[test]
fn demo_scenarios_for_the_actions_exist_and_records_put_lock_on_top() {
    for name in [
        "system-lock",
        "system-lock-en",
        "system-sleep",
        "system-confirm",
        "system-run",
        "system-frequent",
        "system-confirm-flow",
        "system-running",
    ] {
        assert!(launcher_demo::scenario(name).is_some(), "{name}");
    }
    let usage = launcher_demo::usage("system-frequent", SystemTime::now());
    let mut l = Launcher::with_usage(FakeApps.apps(), usage, SystemTime::now());
    l.enable_system();
    assert_eq!(l.hit_name(&l.hits()[0]), "画面をロック");
    // ほかの台本の記録には、操作を入れない
    let plain = launcher_demo::usage("frequent", SystemTime::now());
    assert!(plain.get(&SystemAction::LockScreen.usage_key()).is_none());
}

#[gpui::test]
fn a_failure_that_arrives_later_shows_up_in_the_notice(cx: &mut TestAppContext) {
    let runner = Rc::new(RecordingSystem::holding());
    let store = Rc::new(MemoryUsageStore::default());
    let Opened { view, cx, events } = open(cx, runner.clone(), store.clone(), None);
    type_and_settle(cx, "ゴミ箱");
    cx.simulate_keystrokes("enter enter");
    // 始めたが、終わっていない。画面は止まらず、閉じもせず、待っていることを出す
    assert_eq!(runner.ran(), [SystemAction::EmptyTrash]);
    assert!(events.borrow().is_empty());
    assert_eq!(
        view.read_with(cx, |v, _| v.notice().cloned()),
        Some(Notice::Running("ゴミ箱を空にする".into()))
    );
    // 待っている間の Enter で、同じ操作を二重に始めない
    cx.simulate_keystrokes("enter enter");
    assert_eq!(runner.ran(), [SystemAction::EmptyTrash]);
    // 待っている間も打てる
    type_and_settle(cx, "x");
    assert_eq!(
        view.read_with(cx, |v, _| v.state().query().to_string()),
        "ゴミ箱x"
    );

    assert!(runner.finish(Err(std::io::Error::other("Finder が応えない"))));
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |v, _| v.notice().cloned()),
        Some(Notice::Failed(
            "「ゴミ箱を空にする」を行えなかった: Finder が応えない".into()
        ))
    );
    assert!(events.borrow().is_empty());
    assert!(store.saved().is_empty());

    // 失敗の後は、また始められる
    view.update(cx, |v, cx| v.reset(FakeApps.apps(), cx));
    type_and_settle(cx, "ゴミ箱");
    cx.simulate_keystrokes("enter enter");
    assert_eq!(runner.ran().len(), 2);
}

#[gpui::test]
fn a_success_that_arrives_later_records_it_and_closes_the_window(cx: &mut TestAppContext) {
    let runner = Rc::new(RecordingSystem::holding());
    let store = Rc::new(MemoryUsageStore::default());
    let Opened { view, cx, events } = open(cx, runner.clone(), store.clone(), None);
    type_and_settle(cx, "lock");
    cx.simulate_keystrokes("enter");
    assert!(events.borrow().is_empty());
    assert!(store.saved().is_empty());

    assert!(runner.finish(Ok(())));
    cx.run_until_parked();
    assert_eq!(*events.borrow(), [ScreenEvent::Done]);
    assert_eq!(
        view.read_with(cx, |v, _| v.notice().cloned()),
        Some(Notice::Ran("画面をロック".into()))
    );
    assert_eq!(
        store
            .saved()
            .get(&SystemAction::LockScreen.usage_key())
            .unwrap()
            .count,
        1
    );
}

#[gpui::test]
fn a_failure_after_closing_the_window_is_shown_when_it_opens_again(cx: &mut TestAppContext) {
    let runner = Rc::new(RecordingSystem::holding());
    let Opened { view, cx, events } = open(cx, runner.clone(), Rc::default(), None);
    type_and_settle(cx, "ゴミ箱");
    cx.simulate_keystrokes("enter enter");
    // 待っている間に Esc で閉じる
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [ScreenEvent::Dismissed]);

    assert!(runner.finish(Err(std::io::Error::other("Finder が応えない"))));
    cx.run_until_parked();
    // 次に出したときに、閉じている間に届いた失敗を出す
    view.update(cx, |v, cx| v.reset(FakeApps.apps(), cx));
    let failed = Some(Notice::Failed(
        "「ゴミ箱を空にする」を行えなかった: Finder が応えない".into(),
    ));
    assert_eq!(view.read_with(cx, |v, _| v.notice().cloned()), failed);

    // 見せた後は、もう出さない
    view.update(cx, |v, cx| v.reset(FakeApps.apps(), cx));
    assert_eq!(view.read_with(cx, |v, _| v.notice().cloned()), None);
}

#[gpui::test]
fn a_failure_seen_before_closing_is_not_shown_again(cx: &mut TestAppContext) {
    let runner = Rc::new(RecordingSystem::holding());
    let Opened { view, cx, .. } = open(cx, runner.clone(), Rc::default(), None);
    type_and_settle(cx, "ゴミ箱");
    cx.simulate_keystrokes("enter enter");
    assert!(runner.finish(Err(std::io::Error::other("Finder が応えない"))));
    cx.run_until_parked();
    // 失敗の知らせを出したまま Esc で閉じた
    cx.simulate_keystrokes("escape");
    view.update(cx, |v, cx| v.reset(FakeApps.apps(), cx));
    assert_eq!(view.read_with(cx, |v, _| v.notice().cloned()), None);
}

#[gpui::test]
fn a_success_after_opening_the_window_again_does_not_close_it(cx: &mut TestAppContext) {
    let runner = Rc::new(RecordingSystem::holding());
    let store = Rc::new(MemoryUsageStore::default());
    let Opened { view, cx, events } = open(cx, runner.clone(), store.clone(), None);
    type_and_settle(cx, "ゴミ箱");
    cx.simulate_keystrokes("enter enter escape");
    // 閉じて出し直し、別のアプリを探している
    view.update(cx, |v, cx| v.reset(FakeApps.apps(), cx));
    type_and_settle(cx, "mail");

    assert!(runner.finish(Ok(())));
    cx.run_until_parked();
    // 出し直した画面は閉じない。行えたことは知らせ、記録も付ける
    assert_eq!(*events.borrow(), [ScreenEvent::Dismissed]);
    assert_eq!(
        view.read_with(cx, |v, _| v.notice().cloned()),
        Some(Notice::Ran("ゴミ箱を空にする".into()))
    );
    assert!(
        store
            .saved()
            .get(&SystemAction::EmptyTrash.usage_key())
            .is_some()
    );
}

#[gpui::test]
fn a_failure_seen_before_opening_something_else_is_not_shown_again(cx: &mut TestAppContext) {
    let runner = Rc::new(RecordingSystem::holding());
    let Opened { view, cx, .. } = open(cx, runner.clone(), Rc::default(), None);
    type_and_settle(cx, "ゴミ箱");
    cx.simulate_keystrokes("enter enter");
    assert!(runner.finish(Err(std::io::Error::other("Finder が応えない"))));
    cx.run_until_parked();
    // 失敗の知らせが出ている画面で、打ち直さずに Enter で次のこと（ここでは同じ行の問い）を始めた
    cx.simulate_keystrokes("enter");
    view.update(cx, |v, cx| v.reset(FakeApps.apps(), cx));
    assert_eq!(view.read_with(cx, |v, _| v.notice().cloned()), None);
}
