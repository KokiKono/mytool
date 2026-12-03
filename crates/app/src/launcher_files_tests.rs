//! ランチャーでファイルを探す部分の、画面のテスト。索引は、テストが好きな時に返事をする偽物（[`ManualFiles`]）にする。

use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use ::launcher::AppSource;
use ::launcher::files::{DEBOUNCE, FileFind, FileIndex};
use ::launcher::usage::MemoryUsageStore;
use clipboard_history::FakePasteboard;
use futures::channel::oneshot;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::launcher::{self, LauncherView, Notice};
use crate::launcher_demo::{self, FakeApps, FakeFiles, FakeOpener};
use crate::screens::ScreenEvent;

type Reply = oneshot::Sender<io::Result<Vec<PathBuf>>>;

/// 引かれた検索語を覚え、テストが [`Self::respond`] を呼ぶまで返事をしない索引
#[derive(Default)]
struct ManualFiles {
    pending: RefCell<Vec<(String, Reply)>>,
    asked: RefCell<Vec<String>>,
}

impl ManualFiles {
    fn asked(&self) -> Vec<String> {
        self.asked.borrow().clone()
    }

    /// `query` の問い合わせに、作り物のファイル一覧で一致するものを返す
    fn respond(&self, query: &str) {
        self.respond_with(query, Ok(FakeFiles::matching(query)));
    }

    fn respond_with(&self, query: &str, result: io::Result<Vec<PathBuf>>) {
        let mut pending = self.pending.borrow_mut();
        let at = pending
            .iter()
            .position(|(q, _)| q == query)
            .unwrap_or_else(|| panic!("「{query}」は引かれていない"));
        let (_, reply) = pending.remove(at);
        let _ = reply.send(result);
    }
}

impl FileIndex for ManualFiles {
    fn find(&self, query: &str) -> FileFind {
        let (tx, rx) = oneshot::channel();
        self.asked.borrow_mut().push(query.to_string());
        self.pending.borrow_mut().push((query.to_string(), tx));
        Box::pin(async move { rx.await.unwrap_or_else(|_| Ok(vec![])) })
    }
}

fn open(
    cx: &mut TestAppContext,
    index: Rc<dyn FileIndex>,
    opener: Rc<FakeOpener>,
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
        view.enable_files(index, opener);
        view.set_home(Some(PathBuf::from(launcher_demo::HOME)));
        view.focus_input(window, cx);
        view
    });
    cx.run_until_parked();
    (view, cx)
}

fn file_names(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |v, _| {
        v.state()
            .file_hits()
            .iter()
            .map(|f| f.name.clone())
            .collect()
    })
}

fn app_names(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |v, _| {
        let s = v.state();
        s.hits().iter().map(|h| s.hit_name(h).to_string()).collect()
    })
}

fn searching(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |v, _| v.state().files_searching())
}

/// 待ち時間を進めて、時間が来たタスクを動かす
fn wait(cx: &mut VisualTestContext, d: Duration) {
    cx.executor().advance_clock(d);
    cx.run_until_parked();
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
fn waits_for_typing_to_stop_then_lists_files_under_the_apps(cx: &mut TestAppContext) {
    let index = Rc::new(ManualFiles::default());
    let (view, cx) = open(cx, index.clone(), Rc::default());

    cx.simulate_input("ノート");
    // 打った直後は引かない。待っている間も、見出しの横に「探しています…」を出す
    wait(cx, DEBOUNCE - Duration::from_millis(1));
    assert!(index.asked().is_empty());
    assert!(searching(&view, cx));
    assert!(cx.debug_bounds("section-files").is_some());
    assert!(cx.debug_bounds("files-searching").is_some());

    wait(cx, Duration::from_millis(1));
    assert_eq!(index.asked(), ["ノート"]);
    // 返事を待っている間も、アプリの候補は出ていて、打ち続けられる
    assert_eq!(app_names(&view, cx), ["家計簿ノート"]);
    assert!(searching(&view, cx));

    index.respond("ノート");
    cx.run_until_parked();
    assert!(!searching(&view, cx));
    // 名前の先頭で一致したものが先。同じ段は名前が短い順。Library の下と隠しファイルは出さない
    assert_eq!(
        file_names(&view, cx),
        [
            "ノート第3回.pdf",
            "ノート整理のコツ.pdf",
            "ノート_全体ミーティング_第12回_議事録の清書と確認済みの最終版.md",
            "会議ノート.md",
            "読書ノート.txt",
            "家計簿ノート_2026.csv",
        ]
    );
    assert!(cx.debug_bounds("file-0").is_some());
    // 置き場所はホームの下を ~ から書き、深いフォルダは間を省く
    view.update_in(cx, |v, window, _| {
        assert_eq!(
            v.file_row_text(0, window).folder.as_deref(),
            Some("~/…/前期/統計学")
        );
        assert_eq!(
            v.file_row_text(3, window).folder.as_deref(),
            Some("~/Documents")
        );
    });
}

#[gpui::test]
fn each_keystroke_restarts_the_wait(cx: &mut TestAppContext) {
    let index = Rc::new(ManualFiles::default());
    let (_view, cx) = open(cx, index.clone(), Rc::default());

    cx.simulate_input("見");
    wait(cx, DEBOUNCE);
    // 1 文字では引かない
    assert!(index.asked().is_empty());

    cx.simulate_input("積");
    wait(cx, Duration::from_millis(100));
    cx.simulate_input("書");
    wait(cx, Duration::from_millis(100));
    // 「見積」を打ってから 200 ミリ秒たったが、「見積書」を打ってからは 100 ミリ秒なので、まだ引かない
    assert!(index.asked().is_empty());
    wait(cx, Duration::from_millis(50));
    assert_eq!(index.asked(), ["見積書"]);
}

#[gpui::test]
fn drops_results_that_arrive_after_the_query_changed(cx: &mut TestAppContext) {
    let index = Rc::new(ManualFiles::default());
    let (view, cx) = open(cx, index.clone(), Rc::default());

    cx.simulate_input("見積");
    wait(cx, DEBOUNCE);
    cx.simulate_input("書");
    wait(cx, DEBOUNCE);
    assert_eq!(index.asked(), ["見積", "見積書"]);

    index.respond("見積書");
    cx.run_until_parked();
    let latest = file_names(&view, cx);
    assert_eq!(latest, ["見積書_改訂版.pdf", "見積書_2026-11.pdf"]);

    // 前の「見積」の返事が後から届いても捨てる（「見積もりメモ.txt」は出ない）
    index.respond("見積");
    cx.run_until_parked();
    assert_eq!(file_names(&view, cx), latest);
}

#[gpui::test]
fn enter_opens_the_file_and_cmd_enter_reveals_it_in_finder(cx: &mut TestAppContext) {
    let index = Rc::new(ManualFiles::default());
    let opener = Rc::new(FakeOpener::default());
    let (view, cx) = open(cx, index.clone(), opener.clone());
    let events = events(&view, cx);

    cx.simulate_input("見積");
    wait(cx, DEBOUNCE);
    index.respond("見積");
    cx.run_until_parked();
    // 「見積」に一致するアプリは無いので、ファイルの先頭（名前の先頭で一致し、名前が一番短い）を選んでいる
    assert!(app_names(&view, cx).is_empty());
    assert!(cx.debug_bounds("no-hits").is_none());
    let first = PathBuf::from(format!("{}/Desktop/見積の書き方.pdf", launcher_demo::HOME));

    cx.simulate_keystrokes("cmd-enter");
    assert_eq!(opener.revealed(), std::slice::from_ref(&first));
    assert!(opener.opened_files().is_empty());
    assert_eq!(
        view.read_with(cx, |v, _| v.notice().cloned()),
        Some(Notice::Revealed("見積の書き方.pdf".into()))
    );

    cx.simulate_keystrokes("enter");
    assert_eq!(opener.opened_files(), [first]);
    assert!(opener.opened().is_empty(), "アプリは開かない");
    assert_eq!(*events.borrow(), [ScreenEvent::Done, ScreenEvent::Done]);
}

#[gpui::test]
fn cmd_enter_does_nothing_on_an_app_row(cx: &mut TestAppContext) {
    let index = Rc::new(ManualFiles::default());
    let opener = Rc::new(FakeOpener::default());
    let (view, cx) = open(cx, index.clone(), opener.clone());
    let events = events(&view, cx);

    cx.simulate_input("ノート");
    cx.simulate_keystrokes("cmd-enter");
    assert!(opener.revealed().is_empty());
    assert!(opener.opened().is_empty());
    assert!(events.borrow().is_empty());
    assert_eq!(
        view.read_with(cx, |v, cx| v.input().read(cx).text().to_string()),
        "ノート"
    );
}

#[gpui::test]
fn expressions_do_not_search_files(cx: &mut TestAppContext) {
    let index = Rc::new(ManualFiles::default());
    let (view, cx) = open(cx, index.clone(), Rc::default());

    for query in ["1+1", "=ノート"] {
        cx.simulate_input(query);
        wait(cx, DEBOUNCE * 2);
        assert!(index.asked().is_empty(), "{query}");
        assert!(cx.debug_bounds("section-files").is_none(), "{query}");
        assert!(!searching(&view, cx));
        view.update(cx, |v, cx| {
            v.input()
                .update(cx, |input, cx| input.set_text(String::new(), cx))
        });
    }
}

#[gpui::test]
fn a_failed_search_is_told_and_typing_again_retries(cx: &mut TestAppContext) {
    let index = Rc::new(ManualFiles::default());
    let (view, cx) = open(cx, index.clone(), Rc::default());

    cx.simulate_input("見積");
    wait(cx, DEBOUNCE);
    index.respond_with("見積", Err(io::Error::other("索引を読めない")));
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |v, _| v.notice().cloned()),
        Some(Notice::Failed(
            "ファイルを探せなかった: 索引を読めない".into()
        ))
    );
    assert!(file_names(&view, cx).is_empty());

    cx.simulate_input("書");
    wait(cx, DEBOUNCE);
    assert_eq!(index.asked(), ["見積", "見積書"]);
    assert_eq!(view.read_with(cx, |v, _| v.notice().cloned()), None);
}

#[gpui::test]
fn reset_forgets_the_files_and_the_pending_search(cx: &mut TestAppContext) {
    let index = Rc::new(ManualFiles::default());
    let (view, cx) = open(cx, index.clone(), Rc::default());

    cx.simulate_input("見積");
    view.update(cx, |v, cx| v.reset(FakeApps.apps(), cx));
    wait(cx, DEBOUNCE * 2);
    assert!(index.asked().is_empty());
    assert!(!searching(&view, cx));

    // 出し直した後も、ファイルを探せる
    cx.simulate_input("見積");
    wait(cx, DEBOUNCE);
    assert_eq!(index.asked(), ["見積"]);
}

#[gpui::test]
fn the_demo_index_answers_with_the_made_up_files(cx: &mut TestAppContext) {
    // デモの索引（すぐ返事をする設定）でも、同じ流れで出る
    let index = Rc::new(FakeFiles::new(Duration::ZERO));
    let (view, cx) = open(cx, index.clone(), Rc::default());

    cx.simulate_input("見積");
    wait(cx, DEBOUNCE);
    assert_eq!(index.asked(), ["見積"]);
    assert_eq!(file_names(&view, cx).len(), 4);
    assert_eq!(
        view.read_with(cx, |v, _| v.state().row_count()),
        4,
        "アプリは 0 件"
    );
}

#[gpui::test]
fn without_files_enabled_there_is_no_file_section(cx: &mut TestAppContext) {
    // 常駐のデモなど、ファイルを探すようにしていない画面
    cx.update(launcher::bind_keys);
    let (view, cx) = cx.add_window_view(|_, cx| {
        LauncherView::new(
            FakeApps.apps(),
            Rc::new(FakeOpener::default()),
            Rc::new(FakePasteboard::default()),
            cx,
        )
    });
    cx.simulate_input("ノート");
    wait(cx, DEBOUNCE * 2);
    assert!(cx.debug_bounds("section-files").is_none());
    assert!(!searching(&view, cx));
}

/// 本物の起動と同じ大きさの窓で「co」と打ち、ファイルが届くまで待つ。
/// 「co」には作り物のアプリが 5 件より多く一致し、ファイルも 2 件（cooking-recipes.md・contract-draft.txt）一致する
fn type_co_and_get_files(
    cx: &mut TestAppContext,
    opener: Rc<FakeOpener>,
) -> (
    Entity<LauncherView>,
    &mut VisualTestContext,
    Rc<ManualFiles>,
) {
    let index = Rc::new(ManualFiles::default());
    let (view, cx) = open(cx, index.clone(), opener);
    cx.simulate_resize(gpui::size(gpui::px(640.), gpui::px(440.)));
    cx.simulate_input("co");
    wait(cx, DEBOUNCE);
    index.respond("co");
    cx.run_until_parked();
    (view, cx, index)
}

/// その要素が、候補の一覧のうちスクロールせずに見えている範囲に収まっているか
fn in_view(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    let list = cx.debug_bounds("hits").expect("候補の一覧");
    let Some(row) = cx.debug_bounds(selector) else {
        return false;
    };
    list.top() <= row.top() && row.bottom() <= list.bottom()
}

fn selected_index(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> Option<usize> {
    view.read_with(cx, |v, _| v.state().selected_index())
}

#[gpui::test]
fn many_apps_are_folded_so_the_files_stay_in_view(cx: &mut TestAppContext) {
    let (view, cx, _) = type_co_and_get_files(cx, Rc::default());
    let (total, shown, folded) = view.read_with(cx, |v, _| {
        let s = v.state();
        (s.hits().len(), s.shown_hit_count(), s.folded_count())
    });
    assert!(total > 5, "「co」に一致するアプリが 5 件より多い: {total}");
    assert_eq!(shown, 5);
    assert_eq!(folded, total - 5);
    assert_eq!(file_names(&view, cx).len(), 2);

    // アプリの上位 5 件・「ほかのアプリ」の行・ファイルの見出しと 2 件が、スクロールせずに見えている
    for selector in ["hit-4", "more-apps", "section-files", "file-0", "file-1"] {
        assert!(in_view(cx, selector), "{selector} が見えていない");
    }
    // 件数は、まとめる前の数を出す
    assert_eq!(
        view.read_with(cx, |v, _| v.count_label()),
        format!("アプリ {total} 件・ファイル 2 件")
    );
}

#[gpui::test]
fn enter_on_the_folded_row_shows_every_app(cx: &mut TestAppContext) {
    let opener = Rc::new(FakeOpener::default());
    let (view, cx, _) = type_co_and_get_files(cx, opener.clone());
    let events = events(&view, cx);
    // ↓ 5 回で「ほかのアプリ」の行（まとめた行も 1 行として数える）
    cx.simulate_keystrokes("down down down down down");
    assert_eq!(selected_index(&view, cx), Some(5));
    assert!(view.read_with(cx, |v, _| matches!(
        v.state().selected_row(),
        Some(::launcher::Selected::MoreApps(_))
    )));

    cx.simulate_keystrokes("enter");
    let total = app_names(&view, cx).len();
    view.read_with(cx, |v, _| {
        assert_eq!(v.state().shown_hit_count(), total);
        assert_eq!(v.state().row_of_more_apps(), None);
    });
    // 開いただけで、アプリは開かず画面も閉じない。選んでいる位置には、まとめていた 1 件目が来る
    assert!(opener.opened().is_empty());
    assert!(events.borrow().is_empty());
    assert_eq!(selected_index(&view, cx), Some(5));
    assert!(in_view(cx, "hit-5"));

    // 一番下のファイルまで ↓ で進んでも、選んでいる行は見えたまま（一覧がついてスクロールする）
    let last = view.read_with(cx, |v, _| v.state().row_count() - 1);
    for _ in 5..last {
        cx.simulate_keystrokes("down");
    }
    assert_eq!(selected_index(&view, cx), Some(last));
    assert!(in_view(cx, "file-1"));
}

#[gpui::test]
fn right_arrow_opens_the_folded_row_and_otherwise_moves_the_cursor(cx: &mut TestAppContext) {
    let (view, cx, index) = type_co_and_get_files(cx, Rc::default());
    let text = |view: &Entity<LauncherView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| v.input().read(cx).text().to_string())
    };

    // アプリの行を選んでいるときの → は、入力欄のカーソルを右へ動かす（「co」の o の前から後ろへ動き、x は末尾に入る）
    cx.simulate_keystrokes("left right");
    cx.simulate_input("x");
    assert_eq!(text(&view, cx), "cox");
    cx.simulate_keystrokes("backspace");
    wait(cx, DEBOUNCE);
    index.respond("co");
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.state().folded_count()) > 0);

    // 「ほかのアプリ」の行を選んでいるときの → は、その行を開く。入力欄のカーソルは動かさない
    cx.simulate_keystrokes("down down down down down left right");
    let (shown, total) = view.read_with(cx, |v, _| {
        (v.state().shown_hit_count(), v.state().hits().len())
    });
    assert_eq!(shown, total);
    // ← で c と o の間に置いたカーソルが → で動いていなければ、x はその位置に入る
    cx.simulate_input("x");
    assert_eq!(text(&view, cx), "cxo");
}

#[gpui::test]
fn clicking_the_folded_row_opens_it_and_typing_again_folds_it_again(cx: &mut TestAppContext) {
    let (view, cx, index) = type_co_and_get_files(cx, Rc::default());
    let total = app_names(&view, cx).len();
    let more = cx.debug_bounds("more-apps").unwrap();
    cx.simulate_click(more.center(), gpui::Modifiers::none());
    assert_eq!(
        view.read_with(cx, |v, _| v.state().shown_hit_count()),
        total
    );

    // 押した後も入力欄で打ち続けられる。「co」→「c」→「co」と打ち直すと、まとめた行は閉じた状態に戻る
    cx.simulate_keystrokes("backspace");
    cx.simulate_input("o");
    wait(cx, DEBOUNCE);
    index.respond("co");
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |v, cx| v.input().read(cx).text().to_string()),
        "co"
    );
    view.read_with(cx, |v, _| {
        assert_eq!(v.state().shown_hit_count(), 5);
        assert_eq!(v.state().folded_count(), total - 5);
        assert_eq!(v.state().selected_index(), Some(0));
    });
}

#[gpui::test]
fn demo_scenarios_fold_and_expand_the_apps(cx: &mut TestAppContext) {
    // 撮影に使う台本が、まとめた状態と開いた状態に届く
    for (name, folded, selected) in [
        ("files-folded", 4, 0),
        ("files-expanded", 0, 5),
        ("files-expand", 0, 10),
    ] {
        let index = Rc::new(FakeFiles::new(Duration::ZERO));
        let (view, vcx) = open(cx, index, Rc::default());
        vcx.simulate_resize(gpui::size(gpui::px(640.), gpui::px(440.)));
        let steps = launcher_demo::scenario(name).unwrap();
        view.update_in(vcx, |v, window, cx| v.run_script(steps, window, cx));
        wait(vcx, Duration::from_secs(20));
        view.read_with(vcx, |v, _| {
            let s = v.state();
            assert_eq!(s.query(), "co", "{name}");
            assert_eq!(s.hits().len(), 9, "{name}");
            assert_eq!(s.file_hits().len(), 2, "{name}");
            assert_eq!(s.folded_count(), folded, "{name}");
            assert_eq!(s.selected_index(), Some(selected), "{name}");
        });
        if name == "files-folded" {
            assert!(in_view(vcx, "file-1"), "{name}");
        }
    }
}
