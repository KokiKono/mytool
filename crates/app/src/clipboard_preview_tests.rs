//! クリップボード履歴の画面の、右側のプレビュー（選んでいる行の中身を全部見せる）のテスト。
//! 中身はどれも作り物で、本物のクリップボードには触らず [`FakePasteboard`] で動かす。

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use clipboard_history::image::sample;
use clipboard_history::{ClipImage, FakePasteboard, FixedOffset, History, ImageFormat};
use gpui::{
    Entity, Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext, point, px,
};

use crate::clipboard::{self, ClipboardScreen, LIST_WIDTH, PreviewBody, detail_image_size};
use crate::clipboard_demo::{self, FAKE_MEMO};
use crate::text_area;

/// 日本時間の 2026-12-03 5:17:00（UTC では 2026-12-02 20:17:00）
const BASE: u64 = 1_796_242_620;

/// 日本時間の 2026-12-03 5:17 から `secs` 秒あと
pub(crate) fn t(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(BASE + secs)
}

/// 日本時間の 2026-12-03 5:17 の `secs` 秒前
fn before(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(BASE - secs)
}

const JST: FixedOffset = FixedOffset(9 * 3_600);

/// 窓を 640×560（本物のクリップボード履歴の窓と同じ）で開き、時差を日本時間にする。今は `now`
fn open_at(
    cx: &mut TestAppContext,
    history: History,
    now: SystemTime,
) -> (Entity<ClipboardScreen>, &mut VisualTestContext) {
    cx.update(|cx| {
        text_area::bind_keys(cx);
        clipboard::bind_keys(cx);
    });
    let (screen, cx) = cx.add_window_view(|window, cx| {
        let mut screen = ClipboardScreen::new(
            history,
            Rc::new(FakePasteboard::default()),
            Rc::new(move || now),
            cx,
        );
        screen.set_time_zone(Rc::new(JST));
        screen.focus_search(window, cx);
        screen
    });
    cx.simulate_resize(gpui::size(px(640.), px(560.)));
    cx.run_until_parked();
    (screen, cx)
}

pub(crate) fn open(
    cx: &mut TestAppContext,
    history: History,
) -> (Entity<ClipboardScreen>, &mut VisualTestContext) {
    open_at(cx, history, t(60))
}

/// プレビューの本文（文字列の行のとき）
fn preview_text(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> String {
    screen.read_with(cx, |s, _| match s.preview().map(|p| p.body) {
        Some(PreviewBody::Text { text, .. }) => text,
        other => panic!("文字列のプレビューではない: {other:?}"),
    })
}

/// 複数行の文字列 3 つの履歴（新しい順に: 3 行の SQL, 1 行, 30 行のメモ）
fn texts() -> History {
    let mut h = History::default();
    let memo: Vec<String> = (1..=30).map(|i| format!("{i} 行目のメモ")).collect();
    h.push(&memo.join("\n"), t(0));
    h.push("1 行だけの文字列", t(1));
    h.push("SELECT id\nFROM members\nWHERE id = 1;", t(2));
    h
}

#[gpui::test]
fn the_preview_shows_the_whole_selected_text_with_its_newlines(cx: &mut TestAppContext) {
    let (screen, cx) = open(cx, texts());

    // 一覧の行は 1 行に切って改行を記号にするが、プレビューは改行も含めて全部出す
    assert_eq!(
        preview_text(&screen, cx),
        "SELECT id\nFROM members\nWHERE id = 1;"
    );
    let text = cx.debug_bounds("detail-text").expect("プレビューの本文");
    // 3 行に分かれて描かれている（1 行の高さは 19）
    assert!(text.size.height >= px(19. * 3.), "{text:?}");
    // プレビューは一覧の右側にある
    let list = cx.debug_bounds("list").unwrap();
    let detail = cx.debug_bounds("detail").unwrap();
    assert!(list.right() <= detail.left(), "{list:?} {detail:?}");
}

#[gpui::test]
fn arrows_switch_the_preview_right_away(cx: &mut TestAppContext) {
    let (screen, cx) = open(cx, texts());

    cx.simulate_keystrokes("down");
    assert_eq!(preview_text(&screen, cx), "1 行だけの文字列");
    cx.simulate_keystrokes("down");
    assert!(preview_text(&screen, cx).starts_with("1 行目のメモ\n2 行目のメモ\n"));
    assert!(preview_text(&screen, cx).ends_with("\n30 行目のメモ"));
    cx.simulate_keystrokes("up up");
    assert!(preview_text(&screen, cx).starts_with("SELECT id\n"));
}

#[gpui::test]
fn long_text_scrolls_inside_the_preview_and_starts_from_the_top_when_reselected(
    cx: &mut TestAppContext,
) {
    let (_screen, cx) = open(cx, texts());
    cx.simulate_keystrokes("down down");

    // 30 行のメモはプレビューの高さに収まらない。窓（高さ 560）からははみ出さず、下の時刻と文字数も見えている
    let body = cx.debug_bounds("detail-body").unwrap();
    let text = cx.debug_bounds("detail-text").unwrap();
    let meta = cx.debug_bounds("detail-meta").unwrap();
    assert!(text.size.height > body.size.height, "{text:?} {body:?}");
    assert!(body.bottom() <= meta.top() && meta.bottom() <= px(560.));
    let top = text.top();

    // プレビューの上でスクロールすると本文だけが動き、一覧は動かない
    let list_row = cx.debug_bounds("row-0").unwrap();
    cx.simulate_event(ScrollWheelEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-200.))),
        modifiers: Modifiers::default(),
        ..Default::default()
    });
    cx.run_until_parked();
    let scrolled = cx.debug_bounds("detail-text").unwrap();
    assert!(scrolled.top() < top, "{scrolled:?}");
    assert_eq!(cx.debug_bounds("row-0").unwrap(), list_row);

    // 別の行を選んで戻ると、先頭から出す
    cx.simulate_keystrokes("up down");
    assert_eq!(cx.debug_bounds("detail-text").unwrap().top(), top);
}

#[gpui::test]
fn the_preview_shows_when_it_was_copied_and_how_many_characters(cx: &mut TestAppContext) {
    let mut h = History::default();
    // 前の日の 23:40（日本時間）に 1,234 文字の文字列、今日の 5:17 に改行を含む 5 文字の文字列
    h.push(&"あ".repeat(1_234), before(5 * 3_600 + 37 * 60));
    h.push("ab\r\ncd", t(0));
    let (screen, cx) = open_at(cx, h, t(30));

    let preview = screen.read_with(cx, |s, _| s.preview()).unwrap();
    assert_eq!(preview.copied_at, "今日 5:17");
    let PreviewBody::Text { count, .. } = preview.body else {
        panic!("文字列のプレビューではない");
    };
    // CRLF は 1 文字と数える
    assert_eq!(count, "5 文字");
    assert!(cx.debug_bounds("detail-copied-at").is_some());
    assert!(cx.debug_bounds("detail-count").is_some());

    cx.simulate_keystrokes("down");
    let preview = screen.read_with(cx, |s, _| s.preview()).unwrap();
    assert_eq!(preview.copied_at, "昨日 23:40");
    assert!(matches!(preview.body, PreviewBody::Text { count, .. } if count == "1,234 文字"));

    // 時刻と文字数はプレビューの下（本文より下）に出る
    let body = cx.debug_bounds("detail-body").unwrap();
    let meta = cx.debug_bounds("detail-meta").unwrap();
    assert!(body.bottom() <= meta.top());
}

#[gpui::test]
fn an_image_row_shows_the_image_large_keeping_its_shape_and_its_size(cx: &mut TestAppContext) {
    let image = ClipImage::new(
        ImageFormat::Png,
        sample::solid(1280, 720, [220, 40, 40], ImageFormat::Png),
    )
    .unwrap();
    let mut h = History::default();
    h.push("文字列", t(0));
    h.push_image(image.clone(), t(1));
    let (screen, cx) = open(cx, h);

    let preview = screen.read_with(cx, |s, _| s.preview()).unwrap();
    assert_eq!(preview.copied_at, "今日 5:17");
    assert_eq!(
        preview.body,
        PreviewBody::Image {
            hash: image.hash(),
            width: 1280,
            height: 720,
            size: "1280×720".into(),
        }
    );
    // プレビュー用の大きめの画像は裏で作る
    cx.run_until_parked();
    assert_eq!(
        screen.read_with(cx, |s, _| s.ready_detail_images()),
        [image.hash()]
    );

    // 枠はプレビューの幅いっぱいで、縦横の比（16:9）を保つ。大きさは画像の下に出る
    let frame = cx.debug_bounds("detail-image").unwrap();
    let detail = cx.debug_bounds("detail").unwrap();
    let size = cx.debug_bounds("detail-size").unwrap();
    assert!(frame.size.width > px(200.), "{frame:?}");
    assert!(detail.left() < frame.left() && frame.right() < detail.right());
    let ratio = frame.size.width / frame.size.height;
    assert!((ratio - 1280. / 720.).abs() < 0.02, "{ratio}");
    assert!(frame.bottom() <= size.top());

    // 選び直すと文字列のプレビューに切り替わる
    cx.simulate_keystrokes("down");
    assert_eq!(preview_text(&screen, cx), "文字列");
}

#[test]
fn preview_images_keep_their_shape_and_fit_the_pane() {
    // 横長は幅いっぱい、縦長は高さの上限（300）まで、小さい画像は大きくしない
    assert_eq!(detail_image_size(1280, 720), (255., 143.));
    assert_eq!(detail_image_size(300, 600), (150., 300.));
    assert_eq!(detail_image_size(40, 20), (40., 20.));
    // 壊れた大きさ（0）でも 0 で割らない
    assert_eq!(detail_image_size(0, 0), (1., 1.));
}

#[gpui::test]
fn search_matches_are_highlighted_in_the_preview(cx: &mut TestAppContext) {
    let mut h = History::default();
    h.push("ほかの文字列", t(0));
    h.push("select id\nFROM t\nSELECT name", t(1));
    let (screen, cx) = open(cx, h);

    cx.simulate_input("select");
    let preview = screen.read_with(cx, |s, _| s.preview()).unwrap();
    let PreviewBody::Text { text, matches, .. } = preview.body else {
        panic!("文字列のプレビューではない");
    };
    // 大文字と小文字を区別せずに、2 か所とも強調する
    assert_eq!(matches, [0..6, 17..23]);
    assert_eq!(&text[17..23], "SELECT");

    // 検索欄を空にすると強調も消える
    for _ in 0.."select".len() {
        cx.simulate_keystrokes("backspace");
    }
    let preview = screen.read_with(cx, |s, _| s.preview()).unwrap();
    assert!(matches!(preview.body, PreviewBody::Text { matches, .. } if matches.is_empty()));
}

#[gpui::test]
fn no_rows_means_an_empty_preview(cx: &mut TestAppContext) {
    let mut h = History::default();
    h.push("文字列", t(0));
    let (screen, cx) = open(cx, h);

    cx.simulate_input("合わない検索語");
    assert_eq!(screen.read_with(cx, |s, _| s.preview()), None);
    assert!(cx.debug_bounds("no-match").is_some());
}

#[gpui::test]
fn the_list_and_the_preview_fit_in_the_window_without_overlapping(cx: &mut TestAppContext) {
    let long = "長い文章の例: 一覧の 1 行に収まらない長さの文字列は、右端で切って末尾に省略の記号を付けます。";
    let mut h = History::default();
    h.push(long, t(0));
    h.push(&"x".repeat(200), t(1));
    let (_screen, cx) = open(cx, h);

    let list = cx.debug_bounds("list").unwrap();
    let detail = cx.debug_bounds("detail").unwrap();
    assert_eq!(list.size.width, LIST_WIDTH);
    assert!(list.right() <= detail.left() && detail.right() <= px(640.));
    // 選んでいる行（0 行目）の本文はピン留めの印の手前で、ほかの行（1 行目）の本文は時刻の手前で切れる
    let text = cx.debug_bounds("row-text-0").unwrap();
    let pin = cx.debug_bounds("pin-0").unwrap();
    assert!(text.right() <= pin.left(), "{text:?} {pin:?}");
    let text = cx.debug_bounds("row-text-1").unwrap();
    let age = cx.debug_bounds("age-1").unwrap();
    assert!(text.right() <= age.left(), "{text:?} {age:?}");
    assert!(age.right() <= list.right());
}

/// デモが選んでいるはずの行のプレビューか
type Expect = fn(&PreviewBody) -> bool;

#[gpui::test]
fn the_preview_demos_select_the_rows_they_show(cx: &mut TestAppContext) {
    let now = t(0);
    let cases: [(&str, Expect); 3] = [
        (
            "preview",
            |b| matches!(b, PreviewBody::Text { text, .. } if text == FAKE_MEMO),
        ),
        (
            "preview-image",
            |b| matches!(b, PreviewBody::Image { size, .. } if size == "1280×720"),
        ),
        (
            "preview-search",
            |b| matches!(b, PreviewBody::Text { text, matches, .. } if text == FAKE_MEMO && matches.len() >= 3),
        ),
    ];
    cx.update(|cx| {
        text_area::bind_keys(cx);
        clipboard::bind_keys(cx);
    });
    for (name, expected) in cases {
        let demo = clipboard_demo::scenario(name, now).unwrap();
        let fake = demo.clipboard.clone();
        let (screen, vcx) = cx.add_window_view(|_, cx| {
            ClipboardScreen::with_pins(
                demo.history,
                Rc::new(clipboard_history::MemoryPinStore::new(demo.pins)),
                fake.clone(),
                Rc::new(move || now),
                cx,
            )
        });
        screen.update(vcx, |s, cx| s.run_script(demo.steps, fake, cx));
        vcx.run_until_parked();
        let body = screen
            .read_with(vcx, |s, _| s.preview())
            .unwrap_or_else(|| panic!("{name}: プレビューが無い"))
            .body;
        assert!(expected(&body), "{name}: {body:?}");
    }
}
