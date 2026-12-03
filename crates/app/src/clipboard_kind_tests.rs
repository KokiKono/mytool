//! クリップボード履歴の画面で、種類（すべて・文字・画像・URL）を切り替えて絞り込むテスト。本物のクリップボードには
//! 触らず、[`FakePasteboard`] と作り物の履歴で動かす。何が「URL」かなど、種類の規則そのものは
//! `clipboard_history::kind` と `clipboard_history::shelf` のテストにある。

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use clipboard_history::image::sample::solid_image;
use clipboard_history::{FakePasteboard, History, ImageFormat, Kind, MemoryPinStore, Pin};
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};

use crate::clipboard::{self, ClipboardScreen};
use crate::text_area;

fn t(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + secs)
}

/// 古い順にコピーした文字列と画像。画像は `None` で表す
fn history(copies: &[Option<&str>]) -> History {
    let mut h = History::default();
    for (at, copy) in copies.iter().enumerate() {
        match copy {
            Some(text) => {
                h.push(text, t(at as u64));
            }
            None => {
                h.push_image(
                    solid_image(8 + at as u32, 8, [1, 2, 3], ImageFormat::Png),
                    t(at as u64),
                );
            }
        }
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
    pins: &[&str],
) -> (Entity<ClipboardScreen>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        text_area::bind_keys(cx);
        clipboard::bind_keys(cx);
    });
    let store = Rc::new(MemoryPinStore::new(pins.iter().map(|p| pin(p)).collect()));
    let (screen, cx) = cx.add_window_view(|window, cx| {
        let now = Rc::new(|| t(1_000));
        let screen =
            ClipboardScreen::with_pins(history, store, Rc::new(FakePasteboard::default()), now, cx);
        screen.focus_search(window, cx);
        screen
    });
    cx.simulate_resize(gpui::size(gpui::px(640.), gpui::px(560.)));
    cx.run_until_parked();
    (screen, cx)
}

/// 一覧の行。ピン留めの行には 📌 を付け、選んでいる行には先頭に ▶ を付ける
fn listed(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> Vec<String> {
    screen.read_with(cx, |s, _| {
        s.rows()
            .into_iter()
            .map(|r| {
                let mark = if r.selected { "▶ " } else { "" };
                let pin = if r.pinned { "📌 " } else { "" };
                format!("{mark}{pin}{}", r.preview)
            })
            .collect()
    })
}

/// 検索欄の中身を `text` にする
fn type_search(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext, text: &str) {
    screen.update(cx, |s, cx| {
        s.search()
            .update(cx, |search, cx| search.set_text(text.into(), cx))
    });
    cx.run_until_parked();
}

fn kind(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> Kind {
    screen.read_with(cx, |s, _| s.kind())
}

/// ピン留め 2 行（URL と文字）と、履歴 5 行（新しい順に 画像・URL・文字・画像・文字）
fn mixed(cx: &mut TestAppContext) -> (Entity<ClipboardScreen>, &mut VisualTestContext) {
    open(
        cx,
        history(&[
            Some("古いメモ"),
            None,
            Some("資料は https://example.com にあります"),
            Some(" https://example.com/docs "),
            None,
        ]),
        &["https://example.org/pinned", "ピン留めのメモ"],
    )
}

#[gpui::test]
fn tab_goes_to_the_next_kind_and_selects_the_top_row(cx: &mut TestAppContext) {
    let (screen, cx) = mixed(cx);
    assert_eq!(kind(&screen, cx), Kind::All);
    // 「すべて」で 2 行目に降りておく。種類を変えたら一番上に戻る
    cx.simulate_keystrokes("down");
    assert_eq!(listed(&screen, cx).len(), 7);

    cx.simulate_keystrokes("tab");
    assert_eq!(kind(&screen, cx), Kind::Text);
    assert_eq!(
        listed(&screen, cx),
        [
            "▶ 📌 ピン留めのメモ",
            "資料は https://example.com にあります",
            "古いメモ",
        ]
    );

    cx.simulate_keystrokes("tab");
    assert_eq!(kind(&screen, cx), Kind::Image);
    assert_eq!(listed(&screen, cx), ["▶ 画像 12×8", "画像 9×8"]);

    cx.simulate_keystrokes("tab");
    assert_eq!(kind(&screen, cx), Kind::Url);
    assert_eq!(
        listed(&screen, cx),
        [
            "▶ 📌 https://example.org/pinned",
            "https://example.com/docs"
        ]
    );

    // 「URL」の次は「すべて」に戻る
    cx.simulate_keystrokes("tab");
    assert_eq!(kind(&screen, cx), Kind::All);
    assert_eq!(listed(&screen, cx).len(), 7);
    assert!(listed(&screen, cx)[0].starts_with("▶ "));
}

#[gpui::test]
fn shift_tab_goes_back_and_tab_does_not_type_into_the_search(cx: &mut TestAppContext) {
    let (screen, cx) = mixed(cx);

    cx.simulate_keystrokes("shift-tab");
    assert_eq!(kind(&screen, cx), Kind::Url);
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(kind(&screen, cx), Kind::Image);
    cx.simulate_keystrokes("tab");
    assert_eq!(kind(&screen, cx), Kind::Url);

    let text = screen.read_with(cx, |s, cx| s.search().read(cx).text().to_string());
    assert_eq!(text, "", "Tab を検索欄に打ち込まない");
}

#[gpui::test]
fn clicking_a_kind_switches_to_it(cx: &mut TestAppContext) {
    let (screen, cx) = mixed(cx);

    let image = cx.debug_bounds("kind-2").expect("「画像」が描かれていない");
    cx.simulate_click(image.center(), gpui::Modifiers::none());
    assert_eq!(kind(&screen, cx), Kind::Image);
    assert_eq!(listed(&screen, cx).len(), 2);
    // 押した後も検索欄にフォーカスが残り、Tab と打った文字が効く
    cx.simulate_keystrokes("tab");
    assert_eq!(kind(&screen, cx), Kind::Url);
    let focused = cx.update(|window, cx| {
        let search = screen.read(cx).search().clone();
        search.focus_handle(cx).is_focused(window)
    });
    assert!(focused, "押した後も検索欄にフォーカスが残る");
    type_search(&screen, cx, "docs");
    assert_eq!(listed(&screen, cx), ["▶ https://example.com/docs"]);
    type_search(&screen, cx, "");

    let all = cx.debug_bounds("kind-0").unwrap();
    cx.simulate_click(all.center(), gpui::Modifiers::none());
    assert_eq!(kind(&screen, cx), Kind::All);
    assert_eq!(listed(&screen, cx).len(), 7);
}

#[gpui::test]
fn the_kind_and_the_search_both_apply(cx: &mut TestAppContext) {
    let (screen, cx) = mixed(cx);

    // 「URL」を選んで「docs」と打つと、URL の行のうち docs を含むものだけ
    cx.simulate_keystrokes("shift-tab");
    type_search(&screen, cx, "docs");
    assert_eq!(listed(&screen, cx), ["▶ https://example.com/docs"]);

    // 「文字」に変えても検索の文字はそのまま。文字の行で「example」を含むもの
    screen.update(cx, |s, cx| s.set_kind(Kind::Text, cx));
    type_search(&screen, cx, "example");
    assert_eq!(
        listed(&screen, cx),
        ["▶ 資料は https://example.com にあります"]
    );
}

#[gpui::test]
fn no_rows_of_the_kind_shows_why(cx: &mut TestAppContext) {
    // URL の行が 1 つも無い履歴
    let (screen, cx) = open(cx, history(&[Some("ふつうのメモ"), None]), &[]);
    let message = |screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext| {
        screen.read_with(cx, |s, _| {
            let (selector, title, _) = s.empty_message();
            (selector, title.to_string())
        })
    };

    screen.update(cx, |s, cx| s.set_kind(Kind::Url, cx));
    cx.run_until_parked();
    assert!(listed(&screen, cx).is_empty());
    assert_eq!(
        message(&screen, cx),
        ("no-kind-match", "この種類（URL）の行はありません".into())
    );
    assert!(
        cx.debug_bounds("no-kind-match").is_some(),
        "この種類の行が無いことを出していない"
    );

    // 「画像」で何か打つと、画像の行は検索の文字では当たらないので 0 件になり、打った文字も添えて出す
    screen.update(cx, |s, cx| s.set_kind(Kind::Image, cx));
    type_search(&screen, cx, "メモ");
    assert!(listed(&screen, cx).is_empty());
    assert_eq!(
        message(&screen, cx),
        (
            "no-kind-match",
            "この種類（画像）で「メモ」を含む行はありません".into()
        )
    );
    // 描いたものにも出ている（一覧の中に、0 件の知らせが 1 つ描かれている）
    let shown = cx.debug_bounds("no-kind-match").unwrap();
    let list = cx.debug_bounds("list").unwrap();
    assert!(list.contains(&shown.center()));
}

#[gpui::test]
fn reopening_goes_back_to_all(cx: &mut TestAppContext) {
    let (screen, cx) = mixed(cx);
    cx.simulate_keystrokes("tab tab");
    assert_eq!(kind(&screen, cx), Kind::Image);

    screen.update(cx, |s, cx| s.reset(cx));

    assert_eq!(kind(&screen, cx), Kind::All);
    assert_eq!(listed(&screen, cx).len(), 7);
}

#[gpui::test]
fn the_kinds_sit_beside_the_search_in_order_and_fit_the_window(cx: &mut TestAppContext) {
    let (_screen, cx) = mixed(cx);
    let window = cx.update(|window, _| window.viewport_size());

    const SELECTORS: [&str; 4] = ["kind-0", "kind-1", "kind-2", "kind-3"];
    let bounds: Vec<_> = SELECTORS
        .iter()
        .map(|s| {
            cx.debug_bounds(s)
                .unwrap_or_else(|| panic!("{s} が描かれていない"))
        })
        .collect();
    // 左から すべて・文字・画像・URL の順に、重ならずに並ぶ
    for pair in bounds.windows(2) {
        assert!(pair[0].right() <= pair[1].left());
        assert_eq!(pair[0].top(), pair[1].top());
    }
    let kinds = cx.debug_bounds("kinds").unwrap();
    assert!(kinds.right() <= window.width);
    // 一覧より上（検索欄の横）にある
    let list = cx.debug_bounds("list").unwrap();
    assert!(kinds.bottom() <= list.top());
}
