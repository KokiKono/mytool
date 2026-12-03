//! ランチャーの、URL を開く行とブラウザで検索する行の画面のテスト。ブラウザは開こうとした URL を覚える偽物（[`FakeBrowser`]）にする。

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use ::launcher::AppSource;
use ::launcher::Selected;
use ::launcher::files::DEBOUNCE;
use ::launcher::usage::MemoryUsageStore;
use ::launcher::web::{WebRow, WebSettings};
use clipboard_history::FakePasteboard;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::launcher::{self, LauncherView, Notice};
use crate::launcher_demo::{self, FakeApps, FakeBrowser, FakeFiles, FakeOpener};
use crate::screens::ScreenEvent;

const TEMPLATE: &str = "https://search.example.com/?q={query}";

/// 作り物のアプリとファイル（打つのが止まった後すぐ届く）と、`browser` を使うランチャー
fn open(
    cx: &mut TestAppContext,
    opener: Rc<FakeOpener>,
    browser: Rc<FakeBrowser>,
) -> (Entity<LauncherView>, &mut VisualTestContext) {
    cx.update(launcher::bind_keys);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut view = LauncherView::with_usage(
            FakeApps.apps(),
            opener.clone(),
            Rc::new(FakePasteboard::default()),
            Rc::new(MemoryUsageStore::default()),
            cx,
        );
        view.enable_files(Rc::new(FakeFiles::new(Duration::ZERO)), opener);
        view.set_home(Some(PathBuf::from(launcher_demo::HOME)));
        view.enable_web(
            WebSettings {
                search_url: TEMPLATE.into(),
            },
            browser,
        );
        view.focus_input(window, cx);
        view
    });
    cx.run_until_parked();
    (view, cx)
}

/// 打つのが止まるのを待ち、ファイルが届くまで進める
fn settle(cx: &mut VisualTestContext) {
    cx.executor()
        .advance_clock(DEBOUNCE + Duration::from_millis(10));
    cx.run_until_parked();
}

fn selected_web(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> Option<WebRow> {
    view.read_with(cx, |v, _| match v.state().selected_row() {
        Some(Selected::Web(row)) => Some(row.clone()),
        _ => None,
    })
}

fn events(
    view: &Entity<LauncherView>,
    cx: &mut VisualTestContext,
) -> Rc<RefCell<Vec<ScreenEvent>>> {
    let got = Rc::new(RefCell::new(Vec::new()));
    let sink = got.clone();
    cx.update(|_, cx| {
        cx.subscribe(view, move |_, e: &ScreenEvent, _| {
            sink.borrow_mut().push(*e)
        })
        .detach()
    });
    got
}

#[gpui::test]
fn enter_on_a_url_opens_it_in_the_browser_with_https_added(cx: &mut TestAppContext) {
    let browser = Rc::new(FakeBrowser::default());
    let opener = Rc::new(FakeOpener::default());
    let (view, cx) = open(cx, opener.clone(), browser.clone());
    let got = events(&view, cx);

    cx.simulate_input("example.com/docs");
    settle(cx);
    assert_eq!(
        selected_web(&view, cx),
        Some(WebRow::Open("https://example.com/docs".into()))
    );
    // 一番上に「開く」の行を描く
    let (text, hint) = view
        .update_in(cx, |v, window, _| v.web_line(window))
        .unwrap();
    assert_eq!(text, "開く: https://example.com/docs");
    assert_eq!(hint, "Enter でブラウザで開く");
    assert!(cx.debug_bounds("web-open").is_some());

    cx.simulate_keystrokes("enter");
    assert_eq!(browser.opened(), ["https://example.com/docs"]);
    // アプリもファイルも開かない
    assert!(opener.opened().is_empty());
    assert!(opener.opened_files().is_empty());
    assert_eq!(*got.borrow(), [ScreenEvent::Done]);
    assert_eq!(
        view.read_with(cx, |v, _| v.notice().cloned()),
        Some(Notice::Opened("https://example.com/docs".into()))
    );
}

#[gpui::test]
fn with_no_candidates_enter_searches_the_words_right_away(cx: &mut TestAppContext) {
    let browser = Rc::new(FakeBrowser::default());
    let (view, cx) = open(cx, Rc::default(), browser.clone());

    cx.simulate_input("paper crane");
    settle(cx);
    assert_eq!(
        selected_web(&view, cx),
        Some(WebRow::Search("paper crane".into()))
    );
    // 一致しない旨の知らせも、検索の行と一緒に出す
    assert!(cx.debug_bounds("web-search").is_some());
    assert!(cx.debug_bounds("no-hits").is_some());

    cx.simulate_keystrokes("enter");
    assert_eq!(
        browser.opened(),
        ["https://search.example.com/?q=paper%20crane"]
    );
    assert_eq!(
        view.read_with(cx, |v, _| v.notice().cloned()),
        Some(Notice::Searched("paper crane".into()))
    );
}

#[gpui::test]
fn the_search_row_sits_last_below_apps_and_files_and_is_not_selected(cx: &mut TestAppContext) {
    let browser = Rc::new(FakeBrowser::default());
    let opener = Rc::new(FakeOpener::default());
    let (view, cx) = open(cx, opener.clone(), browser.clone());

    cx.simulate_input("ノート");
    settle(cx);
    let (rows, search, files) = view.read_with(cx, |v, _| {
        let s = v.state();
        (s.row_count(), s.row_of_search(), s.file_hits().len())
    });
    assert!(files > 0);
    assert_eq!(search, Some(rows - 1));
    // 選ばれるのは一番上のアプリのまま。Enter でアプリを開き、ブラウザは開かない
    cx.simulate_keystrokes("enter");
    assert_eq!(opener.opened(), ["家計簿ノート"]);
    assert!(browser.opened().is_empty());
}

#[gpui::test]
fn moving_down_to_the_search_row_and_pressing_enter_searches(cx: &mut TestAppContext) {
    let browser = Rc::new(FakeBrowser::default());
    let opener = Rc::new(FakeOpener::default());
    let (view, cx) = open(cx, opener.clone(), browser.clone());

    // 「メモ」（ファイル名 Notes）と「Voice Memo Studio」が一致し、ファイルは一致しない
    cx.simulate_input("memo");
    settle(cx);
    let rows = view.read_with(cx, |v, _| v.state().row_count());
    for _ in 0..rows {
        cx.simulate_keystrokes("down");
    }
    assert_eq!(selected_web(&view, cx), Some(WebRow::Search("memo".into())));
    cx.simulate_keystrokes("enter");
    assert_eq!(browser.opened(), ["https://search.example.com/?q=memo"]);
    assert!(opener.opened().is_empty());
}

#[gpui::test]
fn expressions_get_no_web_rows(cx: &mut TestAppContext) {
    let browser = Rc::new(FakeBrowser::default());
    let (view, cx) = open(cx, Rc::default(), browser.clone());

    // 打ちかけの式で、アプリも無い。検索の行を出さないので、Enter で式を検索しない
    cx.simulate_input("(1200+34");
    settle(cx);
    assert_eq!(view.read_with(cx, |v, _| v.state().web().cloned()), None);
    cx.simulate_keystrokes("enter");
    assert!(browser.opened().is_empty());
}

#[gpui::test]
fn a_failed_open_says_so_and_keeps_the_screen(cx: &mut TestAppContext) {
    let browser = Rc::new(FakeBrowser::failing());
    let (view, cx) = open(cx, Rc::default(), browser.clone());
    let got = events(&view, cx);

    cx.simulate_input("example.org");
    settle(cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(browser.opened(), ["https://example.org"]);
    // 開けなかったので、画面は閉じない
    assert!(got.borrow().is_empty());
    let notice = view.read_with(cx, |v, _| v.notice().cloned());
    assert!(
        matches!(&notice, Some(Notice::Failed(m)) if m.contains("https://example.org")),
        "{notice:?}"
    );
}

#[gpui::test]
fn reopening_the_screen_keeps_the_web_rows(cx: &mut TestAppContext) {
    let browser = Rc::new(FakeBrowser::default());
    let (view, cx) = open(cx, Rc::default(), browser.clone());

    view.update(cx, |v, cx| v.reset(FakeApps.apps(), cx));
    cx.simulate_input("paper crane");
    settle(cx);
    assert_eq!(
        selected_web(&view, cx),
        Some(WebRow::Search("paper crane".into()))
    );
}

#[gpui::test]
fn the_demo_scenarios_end_in_the_states_they_are_shot_for(cx: &mut TestAppContext) {
    // 台本の名前, 打った文字, 出ている行（URL の行か検索の行）, 選んでいるのがその行か
    for (name, query, row, web_selected) in [
        (
            "web-url",
            "example.com/docs/getting-started",
            WebRow::Open("https://example.com/docs/getting-started".into()),
            true,
        ),
        (
            "web-localhost",
            "localhost:3000",
            WebRow::Open("http://localhost:3000".into()),
            true,
        ),
        (
            "web-search-empty",
            "折り鶴の折り方",
            WebRow::Search("折り鶴の折り方".into()),
            true,
        ),
        (
            "web-search-bottom",
            "ノート",
            WebRow::Search("ノート".into()),
            false,
        ),
    ] {
        let (view, vcx) = open(cx, Rc::default(), Rc::default());
        let steps = launcher_demo::scenario(name).unwrap();
        view.update_in(vcx, |v, window, cx| v.run_script(steps, window, cx));
        vcx.executor().advance_clock(Duration::from_secs(20));
        vcx.run_until_parked();
        let (q, web, on_web) = view.read_with(vcx, |v, _| {
            let s = v.state();
            (
                s.query().to_string(),
                s.web().cloned(),
                matches!(s.selected_row(), Some(Selected::Web(_))),
            )
        });
        assert_eq!(q, query, "{name}");
        assert_eq!(web, Some(row), "{name}");
        assert_eq!(on_web, web_selected, "{name}");
    }
}
