//! クリップボード履歴の画面のテスト。本物のクリップボードには触らず、[`FakePasteboard`] で動かす。

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use clipboard_history::{FakePasteboard, FilePinStore, History, MemoryPinStore, Pin, PinStore};
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::clipboard::{self, ClipboardScreen, Clock, POLL_INTERVAL, Row};
use crate::clipboard_demo::{self, Step};
use crate::screens::ScreenEvent;
use crate::text_area;

fn t(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + secs)
}

/// テストが進める時計。
#[derive(Clone)]
struct TestClock(Rc<Cell<SystemTime>>);

impl TestClock {
    fn at(secs: u64) -> Self {
        Self(Rc::new(Cell::new(t(secs))))
    }

    fn set(&self, secs: u64) {
        self.0.set(t(secs));
    }

    fn clock(&self) -> Clock {
        let now = self.0.clone();
        Rc::new(move || now.get())
    }
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    history: History,
    clipboard: Rc<FakePasteboard>,
    clock: &TestClock,
) -> (Entity<ClipboardScreen>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        text_area::bind_keys(cx);
        clipboard::bind_keys(cx);
    });
    let now = clock.clock();
    let (screen, cx) = cx.add_window_view(|window, cx| {
        let screen = ClipboardScreen::new(history, clipboard, now, cx);
        screen.focus_search(window, cx);
        screen
    });
    cx.run_until_parked();
    (screen, cx)
}

/// 画面が常駐の側へ送った知らせ（用が済んだ・閉じたい）を覚える。
fn events(
    screen: &Entity<ClipboardScreen>,
    cx: &mut VisualTestContext,
) -> Rc<RefCell<Vec<ScreenEvent>>> {
    let got = Rc::new(RefCell::new(Vec::new()));
    let sink = got.clone();
    cx.update(|_, cx| {
        cx.subscribe(screen, move |_, e: &ScreenEvent, _| {
            sink.borrow_mut().push(*e)
        })
        .detach()
    });
    got
}

/// 古い順にコピーした履歴。`(コピーした時刻の秒, 文字列)`
fn history(copies: &[(u64, &str)]) -> History {
    let mut h = History::default();
    for (at, text) in copies {
        h.push(text, t(*at));
    }
    h
}

fn rows(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> Vec<Row> {
    screen.read_with(cx, |s, _| s.rows())
}

fn previews(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> Vec<String> {
    rows(screen, cx).into_iter().map(|r| r.preview).collect()
}

fn selected(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> String {
    rows(screen, cx)
        .into_iter()
        .find(|r| r.selected)
        .map(|r| r.preview)
        .unwrap_or_default()
}

#[gpui::test]
fn rows_show_a_one_line_preview_and_a_relative_time(cx: &mut TestAppContext) {
    let clock = TestClock::at(10 * 60);
    let h = history(&[(0, "一行目\n二行目"), (7 * 60, "新しいほう")]);
    let (screen, cx) = open(cx, h, Rc::new(FakePasteboard::default()), &clock);

    assert_eq!(
        rows(&screen, cx),
        [
            Row {
                preview: "新しいほう".into(),
                age: "3 分前".into(),
                selected: true,
                pinned: false,
                image: None,
                formatted: false,
            },
            Row {
                preview: "一行目⏎二行目".into(),
                age: "10 分前".into(),
                selected: false,
                pinned: false,
                image: None,
                formatted: false,
            },
        ]
    );
}

#[gpui::test]
fn polling_records_new_copies_from_the_clipboard(cx: &mut TestAppContext) {
    let clock = TestClock::at(0);
    let clipboard = Rc::new(FakePasteboard::new(Some("最初から入っていた")));
    let (screen, cx) = open(cx, History::default(), clipboard.clone(), &clock);

    screen.update(cx, |s, cx| s.start_polling(cx));
    cx.run_until_parked();
    assert_eq!(previews(&screen, cx), ["最初から入っていた"]);

    clock.set(30);
    clipboard.copy("あとでコピーした");
    cx.executor().advance_clock(POLL_INTERVAL);
    cx.run_until_parked();
    assert_eq!(
        previews(&screen, cx),
        ["あとでコピーした", "最初から入っていた"]
    );

    // 空白だけのコピーは入らない
    clipboard.copy("  \n");
    cx.executor().advance_clock(POLL_INTERVAL);
    cx.run_until_parked();
    assert_eq!(screen.read_with(cx, |s, _| s.history().len()), 2);
}

#[gpui::test]
fn typing_in_the_search_box_narrows_the_list(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let h = history(&[(0, "apple pie"), (1, "banana"), (2, "Pineapple")]);
    let (screen, cx) = open(cx, h, Rc::new(FakePasteboard::default()), &clock);

    cx.simulate_input("apple");
    assert_eq!(previews(&screen, cx), ["Pineapple", "apple pie"]);

    cx.simulate_keystrokes("backspace backspace backspace backspace backspace");
    assert_eq!(previews(&screen, cx), ["Pineapple", "banana", "apple pie"]);
}

#[gpui::test]
fn no_match_shows_an_explanation(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let (screen, cx) = open(
        cx,
        history(&[(0, "banana")]),
        Rc::new(FakePasteboard::default()),
        &clock,
    );

    cx.simulate_input("zzz");

    assert!(previews(&screen, cx).is_empty());
    assert!(cx.debug_bounds("no-match").is_some());
    // 履歴そのものが 0 件のときの使い方の説明とは別の表示になる
    assert!(cx.debug_bounds("empty-history").is_none());
}

#[gpui::test]
fn empty_history_shows_how_to_use_it(cx: &mut TestAppContext) {
    let clock = TestClock::at(0);
    let (screen, cx) = open(
        cx,
        History::default(),
        Rc::new(FakePasteboard::default()),
        &clock,
    );

    assert!(previews(&screen, cx).is_empty());
    assert!(cx.debug_bounds("empty-history").is_some());
    assert!(cx.debug_bounds("no-match").is_none());

    // Enter を押しても何も起きない
    cx.simulate_keystrokes("enter");
    assert!(screen.read_with(cx, |s, _| s.restored().is_none()));
}

#[gpui::test]
fn arrows_move_the_selection_within_the_list(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let h = history(&[(0, "c"), (1, "b"), (2, "a")]);
    let (screen, cx) = open(cx, h, Rc::new(FakePasteboard::default()), &clock);

    assert_eq!(selected(&screen, cx), "a");
    cx.simulate_keystrokes("down down");
    assert_eq!(selected(&screen, cx), "c");
    // 一番下からさらに下へは動かない
    cx.simulate_keystrokes("down");
    assert_eq!(selected(&screen, cx), "c");
    cx.simulate_keystrokes("up up up");
    assert_eq!(selected(&screen, cx), "a");
    // 検索欄に改行は入らない
    assert_eq!(
        screen.read_with(cx, |s, cx| s.search().read(cx).text().to_string()),
        ""
    );
}

#[gpui::test]
fn enter_puts_the_selected_text_back_on_the_clipboard(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let clipboard = Rc::new(FakePasteboard::new(Some("今のクリップボード")));
    let h = history(&[
        (0, "SELECT 1\nFROM dual"),
        (1, "関係ない"),
        (2, "select 2"),
        (3, "今のクリップボード"),
    ]);
    let (screen, cx) = open(cx, h, clipboard.clone(), &clock);
    let events = events(&screen, cx);

    cx.simulate_input("select");
    cx.simulate_keystrokes("down");
    assert_eq!(selected(&screen, cx), "SELECT 1⏎FROM dual");
    clock.set(200);
    cx.simulate_keystrokes("enter");

    // 改行を含めて元の文字列のまま戻る
    assert_eq!(clipboard.content().as_deref(), Some("SELECT 1\nFROM dual"));
    assert_eq!(
        screen.read_with(cx, |s, _| s
            .restored()
            .and_then(|c| c.text().map(str::to_string))),
        Some("SELECT 1\nFROM dual".into())
    );
    assert!(cx.debug_bounds("restored").is_some());
    // 戻したものは一番上へ移り、選択も付いていく。検索の絞り込みはそのまま
    assert_eq!(previews(&screen, cx), ["SELECT 1⏎FROM dual", "select 2"]);
    assert_eq!(selected(&screen, cx), "SELECT 1⏎FROM dual");
    assert_eq!(rows(&screen, cx)[0].age, "たった今");
    // 戻したら、用が済んだことを知らせる（常駐の側がこの画面だけを隠し、直前のアプリへ戻す）
    assert_eq!(*events.borrow(), [ScreenEvent::Done]);
}

#[gpui::test]
fn escape_asks_to_close_unless_the_ime_is_composing(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let (screen, cx) = open(cx, history(&[(0, "a")]), Rc::default(), &clock);
    let events = events(&screen, cx);
    let search = screen.read_with(cx, |s, _| s.search().clone());

    // IME が変換中の文字を置いた状態の Esc は、変換の取り消しに任せる
    cx.update(|window, cx| {
        search.update(cx, |input, cx| {
            gpui::EntityInputHandler::replace_and_mark_text_in_range(
                input, None, "あ", None, window, cx,
            )
        })
    });
    cx.simulate_keystrokes("escape");
    assert!(events.borrow().is_empty());

    cx.update(|window, cx| {
        search.update(cx, |input, cx| {
            gpui::EntityInputHandler::replace_text_in_range(input, None, "あ", window, cx)
        })
    });
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [ScreenEvent::Dismissed]);
    assert!(
        screen.read_with(cx, |s, _| s.restored().is_none()),
        "Esc では何も戻さない"
    );
}

#[gpui::test]
fn reset_clears_the_search_and_notice_but_keeps_the_history(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let (screen, cx) = open(
        cx,
        history(&[(0, "alpha"), (1, "beta"), (2, "gamma")]),
        Rc::new(FakePasteboard::new(Some("gamma"))),
        &clock,
    );
    cx.simulate_input("a");
    cx.simulate_keystrokes("down enter");
    assert!(screen.read_with(cx, |s, _| s.restored().is_some()));

    screen.update(cx, |s, cx| s.reset(cx));

    assert!(screen.read_with(cx, |s, _| s.restored().is_none()));
    let query = screen.read_with(cx, |s, cx| s.search().read(cx).text().to_string());
    assert_eq!(query, "");
    assert_eq!(previews(&screen, cx).len(), 3, "履歴は残す");
    assert_eq!(selected(&screen, cx), previews(&screen, cx)[0]);
}

#[gpui::test]
fn restoring_does_not_add_the_text_again_when_polled(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let clipboard = Rc::new(FakePasteboard::new(Some("b")));
    let (screen, cx) = open(
        cx,
        history(&[(0, "a"), (1, "b")]),
        clipboard.clone(),
        &clock,
    );
    screen.update(cx, |s, cx| s.start_polling(cx));

    cx.simulate_keystrokes("down enter");
    cx.executor().advance_clock(POLL_INTERVAL * 3);
    cx.run_until_parked();

    assert_eq!(clipboard.content().as_deref(), Some("a"));
    assert_eq!(previews(&screen, cx), ["a", "b"]);
}

#[gpui::test]
fn the_restore_demo_ends_with_a_restored_search_result(cx: &mut TestAppContext) {
    let now = t(0);
    let demo = clipboard_demo::scenario("restore", now).unwrap();
    assert!(demo.steps.contains(&Step::Enter));
    let clock = TestClock::at(0);
    let clipboard = demo.clipboard.clone();
    let (screen, cx) = open(cx, demo.history, clipboard.clone(), &clock);

    screen.update(cx, |s, cx| s.run_script(demo.steps, clipboard.clone(), cx));
    cx.executor().advance_clock(Duration::from_secs(30));
    cx.run_until_parked();

    let restored = clipboard.content().unwrap();
    assert!(restored.to_lowercase().contains("select"));
    assert_eq!(
        screen.read_with(cx, |s, _| s
            .restored()
            .and_then(|c| c.text().map(str::to_string))),
        Some(restored)
    );
}

#[gpui::test]
fn demo_scenarios_never_touch_the_real_clipboard(cx: &mut TestAppContext) {
    assert!(clipboard_demo::scenario("unknown", t(0)).is_none());
    let clock = TestClock::at(0);
    cx.update(text_area::bind_keys);
    for name in [
        "list",
        "search",
        "empty",
        "restore",
        "concealed",
        "pins",
        "pins-search",
        "pins-only",
        "pin",
        "images",
        "images-search",
        "images-restore",
        "delete",
        "delete-undo",
        "preview",
        "preview-image",
        "preview-search",
        "preview-browse",
        "kind-image",
        "kind-url",
        "kind-none",
        "kind-switch",
    ] {
        let demo = clipboard_demo::scenario(name, t(0)).unwrap();
        let now = clock.clock();
        let fake = demo.clipboard.clone();
        let (screen, vcx) = cx.add_window_view(|window, cx| {
            let mut screen = ClipboardScreen::with_pins(
                demo.history,
                Rc::new(MemoryPinStore::new(demo.pins)),
                fake.clone(),
                now,
                cx,
            );
            screen.focus_search(window, cx);
            screen.start_polling(cx);
            screen
        });
        screen.update(vcx, |s, cx| s.run_script(demo.steps, fake, cx));
        vcx.executor().advance_clock(Duration::from_secs(30));
        vcx.run_until_parked();
    }
    // 台本を最後まで流しても、gpui 側のクリップボード（本物の代わりの TestPlatform のもの）は空のまま。
    // restore の台本が Enter で書いた先と、concealed の台本がコピーした先は FakePasteboard だけ
    assert!(cx.update(|cx| cx.read_from_clipboard()).is_none());
}

#[gpui::test]
fn clicking_a_row_puts_it_back_on_the_clipboard(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let clipboard = Rc::new(FakePasteboard::new(Some("b")));
    let (screen, cx) = open(
        cx,
        history(&[(0, "a"), (1, "b")]),
        clipboard.clone(),
        &clock,
    );

    let row = cx.debug_bounds("row-1").expect("2 行目が描かれていない");
    cx.simulate_click(row.center(), gpui::Modifiers::none());

    assert_eq!(clipboard.content().as_deref(), Some("a"));
    assert_eq!(previews(&screen, cx), ["a", "b"]);
    assert_eq!(selected(&screen, cx), "a");
}

#[gpui::test]
fn polling_skips_copies_marked_not_to_be_kept(cx: &mut TestAppContext) {
    let clock = TestClock::at(0);
    let clipboard = Rc::new(FakePasteboard::new(Some("ふつうのコピー")));
    let (screen, cx) = open(cx, History::default(), clipboard.clone(), &clock);
    screen.update(cx, |s, cx| s.start_polling(cx));
    cx.run_until_parked();

    clipboard.copy_with_types("作り物のパスワード", &["org.nspasteboard.ConcealedType"]);
    cx.executor().advance_clock(POLL_INTERVAL);
    cx.run_until_parked();

    assert_eq!(previews(&screen, cx), ["ふつうのコピー"]);
}

#[gpui::test]
fn copying_the_same_text_again_updates_its_time_in_the_list(cx: &mut TestAppContext) {
    let clock = TestClock::at(0);
    let clipboard = Rc::new(FakePasteboard::new(Some("同じ文字列")));
    let (screen, cx) = open(cx, History::default(), clipboard.clone(), &clock);
    screen.update(cx, |s, cx| s.start_polling(cx));
    cx.run_until_parked();

    clock.set(10 * 60);
    assert_eq!(rows(&screen, cx)[0].age, "10 分前");
    clipboard.copy("同じ文字列");
    cx.executor().advance_clock(POLL_INTERVAL);
    cx.run_until_parked();

    assert_eq!(previews(&screen, cx), ["同じ文字列"]);
    assert_eq!(rows(&screen, cx)[0].age, "たった今");
}

#[gpui::test]
fn the_concealed_demo_lists_only_the_unmarked_copies(cx: &mut TestAppContext) {
    let demo = clipboard_demo::scenario("concealed", t(0)).unwrap();
    let before = demo.history.len();
    let clock = TestClock::at(0);
    let fake = demo.clipboard.clone();
    let (screen, cx) = open(cx, demo.history, fake.clone(), &clock);
    screen.update(cx, |s, cx| {
        s.start_polling(cx);
        s.run_script(demo.steps, fake.clone(), cx);
    });
    cx.executor().advance_clock(Duration::from_secs(30));
    cx.run_until_parked();

    let list = previews(&screen, cx);
    // 印の無い 2 件だけが先頭に増える
    assert_eq!(list.len(), before + 2);
    assert!(list[0].starts_with("印の無いコピー 2"), "{list:?}");
    assert!(list[1].starts_with("印の無いコピー 1"), "{list:?}");
    for (_, text) in clipboard_demo::FAKE_CONCEALED {
        assert!(
            !list.iter().any(|row| row.contains(text)),
            "{text} が一覧に出た"
        );
    }
}

#[gpui::test]
fn spaces_alone_in_the_search_box_are_cleared_and_the_placeholder_stays(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let h = history(&[(0, "a b"), (1, "select 1")]);
    let (screen, cx) = open(cx, h, Rc::new(FakePasteboard::default()), &clock);
    let search_text = |screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext| -> String {
        screen.read_with(cx, |s, cx| s.search().read(cx).text().to_string())
    };

    // 半角・全角の空白だけを打っても、検索欄は空のまま（プレースホルダが出る）
    cx.simulate_input("  ");
    assert_eq!(search_text(&screen, cx), "");
    cx.simulate_input("\u{3000}");
    assert_eq!(search_text(&screen, cx), "");
    assert_eq!(previews(&screen, cx), ["select 1", "a b"]);

    // 先頭で打った空白は消え、続けて打った文字から検索が始まる
    cx.simulate_input(" sel");
    assert_eq!(search_text(&screen, cx), "sel");
    assert_eq!(previews(&screen, cx), ["select 1"]);

    // 文字の間の空白は残る
    screen.update(cx, |s, cx| {
        s.search()
            .update(cx, |search, cx| search.set_text(String::new(), cx))
    });
    cx.simulate_input("a b");
    assert_eq!(search_text(&screen, cx), "a b");
    assert_eq!(previews(&screen, cx), ["a b"]);
}

#[gpui::test]
fn demo_windows_ignore_keyboard_input_but_follow_the_script(cx: &mut TestAppContext) {
    let demo = clipboard_demo::scenario("search", t(0)).unwrap();
    let clock = TestClock::at(0);
    let fake = demo.clipboard.clone();
    let (screen, cx) = open(cx, demo.history, fake.clone(), &clock);
    screen.update(cx, |s, cx| s.ignore_os_input(cx));

    // 人がほかの作業で打った文字が、もしデモのウィンドウに届いても入らない
    cx.simulate_input("  人の打鍵");
    assert_eq!(
        screen.read_with(cx, |s, cx| s.search().read(cx).text().to_string()),
        ""
    );

    // 台本の入力は効く
    screen.update(cx, |s, cx| s.run_script(demo.steps, fake, cx));
    cx.run_until_parked();
    assert_eq!(
        screen.read_with(cx, |s, cx| s.search().read(cx).text().to_string()),
        "select"
    );
}

/// ピン留めを `store` から読んで開く。
fn open_with_pins<'a>(
    cx: &'a mut TestAppContext,
    history: History,
    store: Rc<dyn PinStore>,
    clipboard: Rc<FakePasteboard>,
    clock: &TestClock,
) -> (Entity<ClipboardScreen>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        text_area::bind_keys(cx);
        clipboard::bind_keys(cx);
    });
    let now = clock.clock();
    let (screen, cx) = cx.add_window_view(|window, cx| {
        let screen = ClipboardScreen::with_pins(history, store, clipboard, now, cx);
        screen.focus_search(window, cx);
        screen
    });
    cx.run_until_parked();
    (screen, cx)
}

/// 一覧の行を、ピン留めの行には「📌 」を付けて並べる。
fn listed(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> Vec<String> {
    rows(screen, cx)
        .into_iter()
        .map(|r| {
            if r.pinned {
                format!("📌 {}", r.preview)
            } else {
                r.preview
            }
        })
        .collect()
}

#[gpui::test]
fn cmd_p_pins_the_selected_row_and_again_unpins_it(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let store = Rc::new(MemoryPinStore::default());
    let h = history(&[(0, "a"), (1, "b"), (2, "c")]);
    let (screen, cx) = open_with_pins(
        cx,
        h,
        store.clone(),
        Rc::new(FakePasteboard::default()),
        &clock,
    );
    assert!(cx.debug_bounds("heading-pinned").is_none());

    // b を選んで ⌘P
    cx.simulate_keystrokes("down cmd-p");

    assert_eq!(listed(&screen, cx), ["📌 b", "c", "a"]);
    // 選択はピン留めした行に付いていく
    assert_eq!(selected(&screen, cx), "b");
    assert_eq!(store.saves(), 1);
    assert!(cx.debug_bounds("heading-pinned").is_some());
    assert!(cx.debug_bounds("heading-history").is_some());
    // 見出しは行の上にある
    let heading = cx.debug_bounds("heading-pinned").unwrap();
    let first = cx.debug_bounds("row-0").unwrap();
    assert!(heading.bottom() <= first.top());

    // 続けて c もピン留めすると、ピン留めした順（b、c）に並ぶ
    cx.simulate_keystrokes("down cmd-p");
    assert_eq!(listed(&screen, cx), ["📌 b", "📌 c", "a"]);
    assert_eq!(selected(&screen, cx), "c");

    // b でもう一度 ⌘P を押すと外れ、コピーした時刻の位置で履歴に戻る
    cx.simulate_keystrokes("up cmd-p");
    assert_eq!(listed(&screen, cx), ["📌 c", "b", "a"]);
    assert_eq!(selected(&screen, cx), "b");
    assert_eq!(store.saved().len(), 1);
    assert_eq!(store.saves(), 3);
}

#[gpui::test]
fn clicking_the_pin_mark_pins_without_putting_it_on_the_clipboard(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let clipboard = Rc::new(FakePasteboard::new(Some("今の中身")));
    let (screen, cx) = open(
        cx,
        history(&[(0, "a"), (1, "b")]),
        clipboard.clone(),
        &clock,
    );
    let got = events(&screen, cx);

    // 2 行目（a）の右の印を押す
    let mark = cx.debug_bounds("pin-1").expect("印が描かれていない");
    cx.simulate_click(mark.center(), gpui::Modifiers::none());

    assert_eq!(listed(&screen, cx), ["📌 a", "b"]);
    // 行のクリック（クリップボードへ戻して閉じる）にはならない
    assert_eq!(clipboard.content().as_deref(), Some("今の中身"));
    assert!(got.borrow().is_empty());

    // ピン留めの行の印（「外す」）を押すと外れる
    let mark = cx.debug_bounds("pin-0").unwrap();
    cx.simulate_click(mark.center(), gpui::Modifiers::none());
    assert_eq!(listed(&screen, cx), ["b", "a"]);
}

#[gpui::test]
fn search_narrows_both_pins_and_history(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let store = Rc::new(MemoryPinStore::new(vec![
        Pin {
            text: "SELECT * FROM members".into(),
            pinned_at: t(0),
            copied_at: t(0),
        },
        Pin {
            text: "定型のあいさつ".into(),
            pinned_at: t(0),
            copied_at: t(0),
        },
    ]));
    let h = history(&[(1, "select 1"), (2, "ほかのコピー")]);
    let (screen, cx) = open_with_pins(cx, h, store, Rc::new(FakePasteboard::default()), &clock);
    assert_eq!(
        listed(&screen, cx),
        [
            "📌 SELECT * FROM members",
            "📌 定型のあいさつ",
            "ほかのコピー",
            "select 1"
        ]
    );

    cx.simulate_input("select");
    assert_eq!(
        listed(&screen, cx),
        ["📌 SELECT * FROM members", "select 1"]
    );

    cx.simulate_input(" 1");
    assert_eq!(listed(&screen, cx), ["select 1"]);

    // 選んで Enter で戻すと、ピン留めの行は動かない
    screen.update(cx, |s, cx| {
        s.search()
            .update(cx, |search, cx| search.set_text("あいさつ".into(), cx))
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(
        screen.read_with(cx, |s, _| s
            .restored()
            .and_then(|c| c.text().map(str::to_string))),
        Some("定型のあいさつ".into())
    );
    assert_eq!(listed(&screen, cx), ["📌 定型のあいさつ"]);
}

#[gpui::test]
fn copying_a_pinned_text_does_not_add_it_to_the_history(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let clipboard = Rc::new(FakePasteboard::new(Some("定型文")));
    let (screen, cx) = open(cx, History::default(), clipboard.clone(), &clock);
    screen.update(cx, |s, cx| s.start_polling(cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-p");

    clipboard.copy("定型文");
    cx.executor().advance_clock(POLL_INTERVAL);
    cx.run_until_parked();

    assert_eq!(listed(&screen, cx), ["📌 定型文"]);
}

#[gpui::test]
fn pins_survive_a_restart_through_the_file(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let clock = TestClock::at(100);
    let mut again = cx.clone();
    let (screen, cx) = open_with_pins(
        cx,
        history(&[(0, "定型文"), (1, "ただのコピー")]),
        Rc::new(FilePinStore::new(dir.path())),
        Rc::new(FakePasteboard::default()),
        &clock,
    );
    cx.simulate_keystrokes("down cmd-p");
    assert_eq!(listed(&screen, cx), ["📌 定型文", "ただのコピー"]);

    // 起動し直したのと同じく、空の履歴と同じファイルで開き直す
    let (screen, cx) = open_with_pins(
        &mut again,
        History::default(),
        Rc::new(FilePinStore::new(dir.path())),
        Rc::new(FakePasteboard::default()),
        &clock,
    );
    assert_eq!(listed(&screen, cx), ["📌 定型文"]);
    assert!(cx.debug_bounds("no-history").is_some());
}

#[gpui::test]
fn a_broken_pins_file_still_opens_the_screen_with_a_notice(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = FilePinStore::new(dir.path());
    std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
    std::fs::write(store.path(), "壊れた中身").unwrap();
    let clock = TestClock::at(100);

    let (screen, cx) = open_with_pins(
        cx,
        history(&[(0, "a")]),
        Rc::new(store),
        Rc::new(FakePasteboard::default()),
        &clock,
    );

    assert_eq!(listed(&screen, cx), ["a"]);
    assert!(cx.debug_bounds("pin-error").is_some());

    // ピン留めすると保存でき、知らせは消える
    cx.simulate_keystrokes("cmd-p");
    assert_eq!(listed(&screen, cx), ["📌 a"]);
    assert!(screen.read_with(cx, |s, _| s.pin_error().is_none()));
}

/// 保存に必ず失敗する置き場。
struct FailingStore;

impl PinStore for FailingStore {
    fn load(&self) -> std::io::Result<Vec<Pin>> {
        Ok(Vec::new())
    }
    fn save(&self, _: &[Pin]) -> std::io::Result<()> {
        Err(std::io::Error::other("書き込めない"))
    }
}

#[gpui::test]
fn a_failed_save_keeps_the_pin_on_screen_and_says_so(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let (screen, cx) = open_with_pins(
        cx,
        history(&[(0, "a")]),
        Rc::new(FailingStore),
        Rc::new(FakePasteboard::default()),
        &clock,
    );

    cx.simulate_keystrokes("cmd-p");

    assert_eq!(listed(&screen, cx), ["📌 a"]);
    let error = screen.read_with(cx, |s, _| s.pin_error().map(str::to_string));
    assert!(error.unwrap().contains("書き込めない"));
}

#[gpui::test]
fn the_pin_demo_pins_a_row_and_unpins_the_top_one(cx: &mut TestAppContext) {
    let demo = clipboard_demo::scenario("pin", t(0)).unwrap();
    let clock = TestClock::at(0);
    let fake = demo.clipboard.clone();
    let store = Rc::new(MemoryPinStore::new(demo.pins));
    let (screen, cx) = open_with_pins(cx, demo.history, store.clone(), fake.clone(), &clock);
    screen.update(cx, |s, cx| s.run_script(demo.steps, fake, cx));
    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();

    let pins: Vec<String> = store.saved().into_iter().map(|p| p.text).collect();
    assert_eq!(
        pins,
        [
            "https://example.com/meeting/weekly",
            "SELECT id, name\nFROM members\nWHERE joined_at >= '2026-01-01';"
        ]
    );
}
