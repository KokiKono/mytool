//! クリップボード履歴の画面で、行を ⌘⌫ で消して ⌘Z で戻すテスト。本物のクリップボードには触らず、
//! [`FakePasteboard`] と作り物の履歴で動かす。戻せる時間などの規則そのものは `clipboard_history::shelf` のテストにある。

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use clipboard_history::image::sample::solid_image;
use clipboard_history::{FakePasteboard, History, ImageFormat, MemoryPinStore, Pin, UNDO_WINDOW};
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::clipboard::{self, ClipboardScreen, Clock, DELETED_NOTICE, KEY_HELP};
use crate::clipboard_demo;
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

    fn advance(&self, by: Duration) {
        self.0.set(self.0.get() + by);
    }

    fn clock(&self) -> Clock {
        let now = self.0.clone();
        Rc::new(move || now.get())
    }
}

/// 古い順にコピーした履歴。`(コピーした時刻の秒, 文字列)`
fn history(copies: &[(u64, &str)]) -> History {
    let mut h = History::default();
    for (at, text) in copies {
        h.push(text, t(*at));
    }
    h
}

fn pin(text: &str) -> Pin {
    Pin {
        text: text.into(),
        pinned_at: t(0),
        copied_at: t(0),
    }
}

/// 窓を 640×560（本物のクリップボード履歴の窓と同じ）で開き、検索欄にフォーカスを入れる
fn open<'a>(
    cx: &'a mut TestAppContext,
    history: History,
    store: Rc<MemoryPinStore>,
    clock: &TestClock,
) -> (Entity<ClipboardScreen>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        text_area::bind_keys(cx);
        clipboard::bind_keys(cx);
    });
    let now = clock.clock();
    let (screen, cx) = cx.add_window_view(|window, cx| {
        let screen =
            ClipboardScreen::with_pins(history, store, Rc::new(FakePasteboard::default()), now, cx);
        screen.focus_search(window, cx);
        screen
    });
    cx.simulate_resize(gpui::size(gpui::px(640.), gpui::px(560.)));
    cx.run_until_parked();
    (screen, cx)
}

/// 一覧の行。ピン留めの行には 📌 を付ける
fn listed(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> Vec<String> {
    screen.read_with(cx, |s, _| {
        s.rows()
            .into_iter()
            .map(|r| {
                if r.pinned {
                    format!("📌 {}", r.preview)
                } else {
                    r.preview
                }
            })
            .collect()
    })
}

fn selected(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> String {
    screen.read_with(cx, |s, _| {
        s.rows()
            .into_iter()
            .find(|r| r.selected)
            .map(|r| r.preview)
            .unwrap_or_default()
    })
}

/// 消した直後の案内を出しているか。描いたものでは確かめない。gpui 0.2.2 はフレームを使い回すときに
/// debug_bounds を消さないので、一度描いた案内は消えたあとも debug_bounds に残る。描いた位置は
/// [`the_notice_text_is_fixed_and_drawn_above_the_key_help`] で、消した直後に 1 回だけ確かめる
fn notice_shown(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> bool {
    screen.read_with(cx, |s, _| s.showing_deleted_notice())
}

fn search_text(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> String {
    screen.read_with(cx, |s, cx| s.search().read(cx).text().to_string())
}

#[gpui::test]
fn cmd_backspace_deletes_the_selected_row_and_selects_the_next(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let h = history(&[(0, "a"), (1, "b"), (2, "c"), (3, "d")]);
    let (screen, cx) = open(cx, h, Rc::new(MemoryPinStore::default()), &clock);
    // 新しい順に d, c, b, a。2 行目（c）を選ぶ
    cx.simulate_keystrokes("down");

    cx.simulate_keystrokes("cmd-backspace");

    assert_eq!(listed(&screen, cx), ["d", "b", "a"]);
    // 同じ位置（2 行目）に来た次の行を選ぶ
    assert_eq!(selected(&screen, cx), "b");
    // 検索欄の文字は消さない（⌘⌫ は行を消す操作）
    assert_eq!(search_text(&screen, cx), "");
}

#[gpui::test]
fn deleting_the_last_row_selects_the_one_above(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let h = history(&[(0, "a"), (1, "b"), (2, "c")]);
    let (screen, cx) = open(cx, h, Rc::new(MemoryPinStore::default()), &clock);
    cx.simulate_keystrokes("down down");
    assert_eq!(selected(&screen, cx), "a");

    cx.simulate_keystrokes("cmd-backspace");
    assert_eq!(listed(&screen, cx), ["c", "b"]);
    assert_eq!(selected(&screen, cx), "b");

    // 最後の 1 件まで消すと空の一覧になる
    cx.simulate_keystrokes("cmd-backspace cmd-backspace");
    assert!(listed(&screen, cx).is_empty());
    assert!(cx.debug_bounds("empty-history").is_some());
    // 何も無いところで押しても何も起きない
    cx.simulate_keystrokes("cmd-backspace");
    assert!(listed(&screen, cx).is_empty());
}

#[gpui::test]
fn the_notice_appears_and_cmd_z_puts_the_row_back_in_place(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let h = history(&[(0, "a"), (1, "b"), (2, "c")]);
    let (screen, cx) = open(cx, h, Rc::new(MemoryPinStore::default()), &clock);
    assert!(!notice_shown(&screen, cx));
    cx.simulate_keystrokes("down");

    cx.simulate_keystrokes("cmd-backspace");
    assert!(notice_shown(&screen, cx));
    assert_eq!(listed(&screen, cx), ["c", "a"]);

    clock.advance(Duration::from_secs(2));
    cx.simulate_keystrokes("cmd-z");

    assert_eq!(listed(&screen, cx), ["c", "b", "a"]);
    // 戻した行を選ぶ
    assert_eq!(selected(&screen, cx), "b");
    assert!(!notice_shown(&screen, cx));
    // 戻せるのは直前の 1 件だけ。もう一度押しても何も起きない
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(listed(&screen, cx), ["c", "b", "a"]);
}

#[gpui::test]
/// 案内の文言と、描いた位置を確かめる。描いた文字そのものは gpui のテストから読めないので、消した中身を
/// 出さないことは、案内が中身を受け取らない定数（[`DELETED_NOTICE`]）であることで担保している
fn the_notice_text_is_fixed_and_drawn_above_the_key_help(cx: &mut TestAppContext) {
    assert_eq!(DELETED_NOTICE, "消しました  ⌘Z で戻す");
    let clock = TestClock::at(100);
    let h = history(&[(0, "作り物のパスワード")]);
    let (_screen, cx) = open(cx, h, Rc::new(MemoryPinStore::default()), &clock);

    cx.simulate_keystrokes("cmd-backspace");

    let notice = cx.debug_bounds("deleted").expect("案内が出ていない");
    let window = cx.update(|window, _| window.viewport_size());
    // 画面の下（キーの説明のすぐ上）に、窓の幅に収まって出る
    let help = cx.debug_bounds("key-help").unwrap();
    assert!(notice.bottom() <= help.top());
    assert!(notice.top() > window.height / 2.);
    assert!(notice.right() <= window.width);
}

#[gpui::test]
fn the_notice_goes_away_after_the_undo_window_and_undo_no_longer_works(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let h = history(&[(0, "a"), (1, "b")]);
    let (screen, cx) = open(cx, h, Rc::new(MemoryPinStore::default()), &clock);
    cx.simulate_keystrokes("cmd-backspace");
    assert!(notice_shown(&screen, cx));

    // 戻せる時間の直前まではまだ出ている
    clock.advance(UNDO_WINDOW - Duration::from_millis(100));
    cx.executor()
        .advance_clock(UNDO_WINDOW - Duration::from_millis(100));
    cx.run_until_parked();
    assert!(notice_shown(&screen, cx));

    // 時間が来たら、何も押さなくても案内が消える
    clock.advance(Duration::from_millis(100));
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert!(!notice_shown(&screen, cx));

    cx.simulate_keystrokes("cmd-z");
    assert_eq!(listed(&screen, cx), ["a"]);
}

#[gpui::test]
fn deleting_a_pin_removes_it_from_the_pins_and_the_saved_file(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let store = Rc::new(MemoryPinStore::new(vec![
        pin("定型文 1"),
        pin("定型文 2"),
        pin("定型文 3"),
    ]));
    let h = history(&[(1, "ふつうのコピー")]);
    let (screen, cx) = open(cx, h, store.clone(), &clock);
    cx.simulate_keystrokes("down");
    assert_eq!(selected(&screen, cx), "定型文 2");

    cx.simulate_keystrokes("cmd-backspace");

    assert_eq!(
        listed(&screen, cx),
        ["📌 定型文 1", "📌 定型文 3", "ふつうのコピー"]
    );
    // 保存したピン留めからも消える。ピン留めを外したときと違い、履歴へも戻らない
    let saved: Vec<_> = store.saved().into_iter().map(|p| p.text).collect();
    assert_eq!(saved, ["定型文 1", "定型文 3"]);
    assert_eq!(selected(&screen, cx), "定型文 3");
    assert!(notice_shown(&screen, cx));

    // ⌘Z でピン留めの元の位置に戻り、保存し直す
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(
        listed(&screen, cx),
        [
            "📌 定型文 1",
            "📌 定型文 2",
            "📌 定型文 3",
            "ふつうのコピー"
        ]
    );
    let saved: Vec<_> = store.saved().into_iter().map(|p| p.text).collect();
    assert_eq!(saved, ["定型文 1", "定型文 2", "定型文 3"]);
    assert_eq!(selected(&screen, cx), "定型文 2");
}

#[gpui::test]
fn image_rows_are_deleted_and_put_back_the_same_way(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let mut h = history(&[(0, "古い文字列")]);
    let image = solid_image(32, 16, [200, 60, 60], ImageFormat::Png);
    h.push_image(image.clone(), t(1));
    h.push("新しい文字列", t(2));
    let (screen, cx) = open(cx, h, Rc::new(MemoryPinStore::default()), &clock);
    cx.simulate_keystrokes("down");
    assert_eq!(selected(&screen, cx), "画像 32×16");

    cx.simulate_keystrokes("cmd-backspace");
    cx.run_until_parked();

    assert_eq!(listed(&screen, cx), ["新しい文字列", "古い文字列"]);
    assert!(notice_shown(&screen, cx));
    // 消した画像の縮小画像は捨てる
    assert!(screen.read_with(cx, |s, _| s.ready_thumbnails()).is_empty());

    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();

    assert_eq!(
        listed(&screen, cx),
        ["新しい文字列", "画像 32×16", "古い文字列"]
    );
    assert_eq!(selected(&screen, cx), "画像 32×16");
    // 戻した画像の縮小画像を作り直す
    assert_eq!(
        screen.read_with(cx, |s, _| s.ready_thumbnails()),
        [image.hash()]
    );
}

#[gpui::test]
fn deleting_while_searching_keeps_the_search(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let store = Rc::new(MemoryPinStore::new(vec![pin("SELECT * FROM members")]));
    let h = history(&[
        (1, "select 1"),
        (2, "ほかのコピー"),
        (3, "select 2"),
        (4, "select 3"),
    ]);
    let (screen, cx) = open(cx, h, store, &clock);
    cx.simulate_input("select");
    assert_eq!(
        listed(&screen, cx),
        [
            "📌 SELECT * FROM members",
            "select 3",
            "select 2",
            "select 1"
        ]
    );
    cx.simulate_keystrokes("down down");
    assert_eq!(selected(&screen, cx), "select 2");

    cx.simulate_keystrokes("cmd-backspace");

    // 絞り込みはそのままで、選んでいた行だけが消え、同じ位置の次の行を選ぶ
    assert_eq!(search_text(&screen, cx), "select");
    assert_eq!(
        listed(&screen, cx),
        ["📌 SELECT * FROM members", "select 3", "select 1"]
    );
    assert_eq!(selected(&screen, cx), "select 1");

    cx.simulate_keystrokes("cmd-z");
    assert_eq!(search_text(&screen, cx), "select");
    assert_eq!(
        listed(&screen, cx),
        [
            "📌 SELECT * FROM members",
            "select 3",
            "select 2",
            "select 1"
        ]
    );
    assert_eq!(selected(&screen, cx), "select 2");

    // 検索を消すと、絞っていなかった行も消えずに残っている
    cx.simulate_keystrokes("cmd-a backspace");
    assert_eq!(listed(&screen, cx).len(), 5);
}

#[gpui::test]
fn opening_the_screen_again_forgets_the_deleted_row(cx: &mut TestAppContext) {
    let clock = TestClock::at(100);
    let h = history(&[(0, "a"), (1, "b")]);
    let (screen, cx) = open(cx, h, Rc::new(MemoryPinStore::default()), &clock);
    cx.simulate_keystrokes("cmd-backspace");

    // 隠して出し直す（常駐の側は出し直すときに reset を呼ぶ）
    screen.update(cx, |s, cx| s.reset(cx));
    cx.run_until_parked();

    assert!(!notice_shown(&screen, cx));
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(listed(&screen, cx), ["a"]);
}

#[gpui::test]
fn the_key_help_includes_delete_and_fits_a_640_wide_window_without_overlap(
    cx: &mut TestAppContext,
) {
    assert!(KEY_HELP.contains(&"⌘⌫ で消す"));
    assert!(KEY_HELP.contains(&"⇧Enter で整えて戻す"));
    let clock = TestClock::at(100);
    let h = history(&[(0, "a")]);
    let (_screen, cx) = open(cx, h, Rc::new(MemoryPinStore::default()), &clock);
    let window = cx.update(|window, _| window.viewport_size());
    assert_eq!(window.width, gpui::px(640.));

    // debug_bounds は 'static の名前しか受けないので、キーの説明の数だけ並べておく
    const SELECTORS: [&str; 7] = [
        "key-help-0",
        "key-help-1",
        "key-help-2",
        "key-help-3",
        "key-help-4",
        "key-help-5",
        "key-help-6",
    ];
    assert_eq!(SELECTORS.len(), KEY_HELP.len());
    let bounds: Vec<_> = SELECTORS
        .iter()
        .zip(KEY_HELP)
        .map(|(selector, text)| {
            cx.debug_bounds(selector)
                .unwrap_or_else(|| panic!("{text} が描かれていない"))
        })
        .collect();
    for (i, a) in bounds.iter().enumerate() {
        // 窓からはみ出さない
        assert!(
            a.left() >= gpui::px(0.) && a.right() <= window.width,
            "{}",
            KEY_HELP[i]
        );
        assert!(a.bottom() <= window.height, "{}", KEY_HELP[i]);
        for (j, b) in bounds.iter().enumerate().skip(i + 1) {
            assert!(
                !a.intersects(b),
                "「{}」と「{}」が重なっている",
                KEY_HELP[i],
                KEY_HELP[j]
            );
        }
    }
}

/// デモの台本を流す。時計は gpui の（テストでは進めた分だけ進む）時刻に合わせ、戻せる時間も台本どおりに過ぎるようにする
fn open_demo<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
) -> (
    Entity<ClipboardScreen>,
    Rc<MemoryPinStore>,
    &'a mut VisualTestContext,
) {
    let demo = clipboard_demo::scenario(name, t(0)).unwrap();
    let executor = cx.executor();
    let start = executor.now();
    let now: Clock = Rc::new(move || t(0) + (executor.now() - start));
    let store = Rc::new(MemoryPinStore::new(demo.pins));
    let fake = demo.clipboard.clone();
    let pins = store.clone();
    let (screen, cx) = cx.add_window_view(|_, cx| {
        let mut screen = ClipboardScreen::with_pins(demo.history, pins, fake.clone(), now, cx);
        screen.start_polling(cx);
        screen.run_script(demo.steps, fake, cx);
        screen
    });
    (screen, store, cx)
}

fn wait(cx: &mut VisualTestContext, millis: u64) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.run_until_parked();
}

#[gpui::test]
fn the_delete_demo_shows_the_notice_when_screenshot_sh_takes_the_picture(cx: &mut TestAppContext) {
    let (screen, _, cx) = open_demo(cx, "delete");
    // screenshot.sh は起動から 4 秒で撮る
    wait(cx, 4_000);

    assert!(notice_shown(&screen, cx));
    let listed = listed(&screen, cx);
    assert!(!listed.iter().any(|r| r.contains("作り物のパスワード")));
    assert!(listed[0].starts_with("📌 "));
    assert_eq!(listed.len(), 2 + 10);
}

#[gpui::test]
fn the_delete_undo_demo_puts_rows_back_and_leaves_one_deleted(cx: &mut TestAppContext) {
    let (screen, store, cx) = open_demo(cx, "delete-undo");
    let before = listed(&screen, cx);
    // 2.5 秒待ってからピン留めの 2 行目へ降り、0.7 秒後に消す
    wait(cx, 3_300);
    assert!(notice_shown(&screen, cx));
    assert_eq!(store.saved().len(), 1);

    wait(cx, 60_000);

    // 消して戻した行はすべて元の位置にあり、最後に消した 1 行（履歴の先頭）だけが無い
    let after = listed(&screen, cx);
    let expected: Vec<_> = before
        .iter()
        .filter(|r| r.as_str() != "cargo test --workspace")
        .cloned()
        .collect();
    assert_eq!(after, expected);
    assert_eq!(after.len() + 1, before.len());
    assert_eq!(store.saved().len(), 2);
    // 案内は時間で消えている
    assert!(!notice_shown(&screen, cx));
}
