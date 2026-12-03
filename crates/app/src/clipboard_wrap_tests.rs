//! クリップボード履歴の右側のプレビューで、長い行の折り返し（ぶら下げ字下げ・行頭禁則）と、右端のスクロールバーのテスト。
//! どこで折り返すかの細かい決まりは `clipboard_history::wrap` のテストで確かめ、ここは画面に反映されることを見る。
//! 中身はどれも作り物で、本物のクリップボードには触らない。

use clipboard_history::image::sample;
use clipboard_history::wrap::{is_closing, is_no_start, is_opening};
use clipboard_history::{ClipImage, History, ImageFormat};
use gpui::{Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext, point, px};

use crate::clipboard_demo::{FAKE_KINSOKU_MEMO, FAKE_WRAP_MEMO};
use crate::clipboard_preview_tests::{open, t};

/// 文字列 1 つだけの履歴
fn one(text: &str) -> History {
    let mut h = History::default();
    h.push(text, t(0));
    h
}

/// 見た目の行ごとに、論理行（改行で分けた行）の 1 行目なら true。
/// 論理行を頭から順に、見た目の行の文字列で削っていき、削り切ったら次の論理行に移る
fn starts_of(lines: &[(f32, String)], text: &str) -> Vec<bool> {
    let mut logical = text.split('\n');
    let mut rest: Option<&str> = None;
    lines
        .iter()
        .map(|(_, line)| {
            let start = rest.is_none();
            let current = rest.unwrap_or_else(|| logical.next().expect("論理行が足りない"));
            let left = current
                .strip_prefix(line.as_str())
                .expect("見た目の行が論理行の続きになっていない");
            rest = (!left.is_empty()).then_some(left);
            start
        })
        .collect()
}

/// `detail-line-<i>`（見た目の i 行目の本文）の左端
fn line_left(cx: &mut gpui::VisualTestContext, i: usize) -> gpui::Pixels {
    let name: &'static str = Box::leak(format!("detail-line-{i}").into_boxed_str());
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} が描かれていない"))
        .left()
}

#[gpui::test]
fn wrapped_list_items_line_up_under_the_text_after_the_marker(cx: &mut TestAppContext) {
    let (screen, cx) = open(cx, one(FAKE_WRAP_MEMO));
    let lines = screen.read_with(cx, |s, _| s.preview_lines());
    let starts = starts_of(&lines, FAKE_WRAP_MEMO);
    // 見た目の行をつなげると元の本文に戻る（字が欠けたり増えたりしていない）
    let joined: Vec<_> = lines.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(joined.concat(), FAKE_WRAP_MEMO.replace('\n', ""));

    // 「- 一覧の行を…」は折り返し、2 行目は「- 」の幅だけ右から始まる
    let item = lines
        .iter()
        .position(|(_, l)| l.starts_with("- 一覧の行"))
        .unwrap();
    assert!(!starts[item + 1], "折り返していない: {lines:?}");
    let hang = lines[item + 1].0;
    assert!(hang > 0., "{lines:?}");
    // 画面でも、2 行目の本文の頭が 1 行目の頭よりぶら下げの幅だけ右にある
    // 画素の丸めの分（1 未満）のずれは許す
    let shift = f32::from(line_left(cx, item + 1) - line_left(cx, item));
    assert!((shift - hang).abs() < 1., "{shift} {hang}");

    // 入れ子の「  - 」は字下げ 2 字と印 2 字なので、「- 」（2 字）の 2 倍だけ字下げする（Menlo は半角が同じ幅）
    let nested = lines
        .iter()
        .position(|(_, l)| l.starts_with("  - 入れ子"))
        .unwrap();
    assert!(!starts[nested + 1], "{lines:?}");
    assert_eq!(lines[nested + 1].0, hang * 2.);

    // 「1. 」は 3 字分
    let numbered = lines
        .iter()
        .position(|(_, l)| l.starts_with("1. 番号付き"))
        .unwrap();
    assert!(!starts[numbered + 1], "{lines:?}");
    assert_eq!(lines[numbered + 1].0, hang * 1.5);

    // 印の無い行は、折り返しても左端から続ける
    let plain = lines
        .iter()
        .position(|(_, l)| l.starts_with("印の無い行"))
        .unwrap();
    assert!(!starts[plain + 1], "{lines:?}");
    assert_eq!(lines[plain + 1].0, 0.);
    assert_eq!(line_left(cx, plain + 1), line_left(cx, plain));

    // 論理行の 1 行目は、どれも字下げしない
    for (i, (indent, _)) in lines.iter().enumerate() {
        if starts[i] {
            assert_eq!(*indent, 0., "{i}: {lines:?}");
        }
    }
}

#[gpui::test]
fn closing_marks_never_start_a_wrapped_line(cx: &mut TestAppContext) {
    // 1 行に入る全角の字の数を、「あ」だけの長い行で測る
    let per_line = {
        let (screen, cx) = open(cx, one(&"あ".repeat(200)));
        let lines = screen.read_with(cx, |s, _| s.preview_lines());
        lines[0].1.chars().count()
    };
    assert!(per_line > 5, "{per_line}");

    // ちょうど 1 行分の「あ」の後ろに「。」。そのまま折り返すと「。」が 2 行目の頭に来るので、最後の「あ」ごと送る
    let text = format!("{}。いい", "あ".repeat(per_line));
    let lines = {
        let (screen, cx) = open(cx, one(&text));
        screen.read_with(cx, |s, _| s.preview_lines())
    };
    assert_eq!(
        lines,
        [
            (0., "あ".repeat(per_line - 1)),
            (0., "あ。いい".to_string())
        ]
    );

    // 作り物のメモ全体でも、折り返した行の頭に閉じる記号は無い
    let (screen, cx) = open(cx, one(FAKE_WRAP_MEMO));
    let lines = screen.read_with(cx, |s, _| s.preview_lines());
    let starts = starts_of(&lines, FAKE_WRAP_MEMO);
    for (i, (_, line)) in lines.iter().enumerate() {
        if !starts[i] {
            let head = line.chars().next().unwrap();
            assert!(!is_closing(head), "{i} 行目が「{head}」で始まる: {lines:?}");
        }
    }
}

#[gpui::test]
fn opening_marks_never_end_and_small_kana_never_start_a_wrapped_line(cx: &mut TestAppContext) {
    // 1 行に入る全角の字の数を、「あ」だけの長い行で測る
    let per_line = {
        let (screen, cx) = open(cx, one(&"あ".repeat(200)));
        let lines = screen.read_with(cx, |s, _| s.preview_lines());
        lines[0].1.chars().count()
    };
    assert!(per_line > 5, "{per_line}");
    let wrapped = |cx: &mut TestAppContext, text: &str| {
        let (screen, cx) = open(cx, one(text));
        screen.read_with(cx, |s, _| s.preview_lines())
    };

    // 1 行分から 1 字引いた「あ」の後ろに「「」。そのまま折り返すと「「」が 1 行目の終わりに残るので、「「」から送る
    let text = format!("{}「いい」", "あ".repeat(per_line - 1));
    assert_eq!(
        wrapped(cx, &text),
        [
            (0., "あ".repeat(per_line - 1)),
            (0., "「いい」".to_string())
        ]
    );

    // ちょうど 1 行分の後ろに「ッ」。そのまま折り返すと「ッ」が 2 行目の頭に来るので、最後の「キ」ごと送る
    let text = format!("{}キッチン", "あ".repeat(per_line - 1));
    assert_eq!(
        wrapped(cx, &text),
        [
            (0., "あ".repeat(per_line - 1)),
            (0., "キッチン".to_string())
        ]
    );

    // 長音も同じ
    let text = format!("{}コーヒー", "あ".repeat(per_line - 1));
    assert_eq!(
        wrapped(cx, &text),
        [
            (0., "あ".repeat(per_line - 1)),
            (0., "コーヒー".to_string())
        ]
    );

    // 禁則のデモのメモ全体でも、行の終わりに開く括弧、行の頭に小書きの仮名・長音・繰り返し記号・閉じる記号は無い
    let lines = wrapped(cx, FAKE_KINSOKU_MEMO);
    let starts = starts_of(&lines, FAKE_KINSOKU_MEMO);
    for (i, (_, line)) in lines.iter().enumerate() {
        if !starts[i] {
            let head = line.chars().next().unwrap();
            assert!(
                !is_closing(head) && !is_no_start(head),
                "{i} 行目が「{head}」で始まる: {lines:?}"
            );
        }
        if starts.get(i + 1) == Some(&false) {
            let tail = line.chars().last().unwrap();
            assert!(!is_opening(tail), "{i} 行目が「{tail}」で終わる: {lines:?}");
        }
    }
}

#[gpui::test]
fn the_scrollbar_shows_only_when_the_text_does_not_fit(cx: &mut TestAppContext) {
    let mut h = History::default();
    h.push("1 行だけの文字列", t(0));
    h.push(FAKE_WRAP_MEMO, t(1));
    let (screen, cx) = open(cx, h);
    let thumb = |cx: &mut gpui::VisualTestContext| screen.read_with(cx, |s, _| s.scrollbar_thumb());

    // 長いメモは収まらないので、つまみを溝の上端に出す。長さは溝より短い
    let body = cx.debug_bounds("detail-body").unwrap();
    let first = thumb(cx).expect("長いメモでつまみが出ていない");
    assert_eq!(first.top, 0.);
    assert!(
        first.height < f32::from(body.size.height),
        "{first:?} {body:?}"
    );

    // スクロールすると、つまみが下へ動く
    cx.simulate_event(ScrollWheelEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-60.))),
        modifiers: Modifiers::default(),
        ..Default::default()
    });
    cx.run_until_parked();
    let moved = thumb(cx).unwrap();
    assert!(moved.top > 0., "{moved:?}");

    // 一番下まで送ると、つまみの下端が溝の下端に着く
    cx.simulate_event(ScrollWheelEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-5_000.))),
        modifiers: Modifiers::default(),
        ..Default::default()
    });
    cx.run_until_parked();
    let bottom = thumb(cx).unwrap();
    assert!(
        (bottom.top + bottom.height - f32::from(body.size.height)).abs() < 1.,
        "{bottom:?} {body:?}"
    );

    // 収まる文字列を選ぶと、つまみを消す
    cx.simulate_keystrokes("down");
    assert_eq!(thumb(cx), None);
    // 戻すと先頭から出し直し、つまみも上端に戻る
    cx.simulate_keystrokes("up");
    assert_eq!(thumb(cx).map(|t| t.top), Some(0.));
}

#[gpui::test]
fn images_do_not_get_a_scrollbar(cx: &mut TestAppContext) {
    let mut h = History::default();
    let png = sample::shapes(1280, 720, [30, 50, 90], [230, 170, 70], ImageFormat::Png);
    h.push_image(ClipImage::new(ImageFormat::Png, png).unwrap(), t(0));
    let (screen, cx) = open(cx, h);
    assert!(cx.debug_bounds("detail-image").is_some());
    assert_eq!(screen.read_with(cx, |s, _| s.scrollbar_thumb()), None);
}

#[gpui::test]
fn very_long_text_draws_only_the_lines_near_the_visible_part(cx: &mut TestAppContext) {
    // 上限（5 万字）まである文字列。全部の行を組むと何千行になる
    let text = "あいうえおかきくけこ".repeat(5_000);
    let (screen, cx) = open(cx, one(&text));
    let total = screen.read_with(cx, |s, _| s.preview_lines().len());
    assert!(total > 1_000, "{total}");

    // 本文の高さは全部の行の分あり、描いているのは頭の方の数十行だけ
    let height = cx.debug_bounds("detail-text").unwrap().size.height;
    assert_eq!(height, px(19. * total as f32));
    let drawn =
        |cx: &mut gpui::VisualTestContext| screen.read_with(cx, |s, _| s.drawn_preview_lines());
    let top = drawn(cx);
    assert_eq!(top.start, 0);
    assert!(top.end < 100, "{top:?}");

    // 一番下より先まで送っても、最後の行が描かれ、つまみが下端に着く
    screen.update(cx, |s, cx| s.scroll_preview_by(10_000_000., cx));
    cx.run_until_parked();
    let bottom = drawn(cx);
    assert_eq!(bottom.end, total);
    assert!(bottom.len() < 100, "{bottom:?}");
    let last: &'static str = Box::leak(format!("detail-line-{}", total - 1).into_boxed_str());
    let body = cx.debug_bounds("detail-body").unwrap();
    let last = cx.debug_bounds(last).unwrap();
    assert!(
        last.bottom() <= body.bottom() && last.top() >= body.top(),
        "{last:?} {body:?}"
    );
    let thumb = screen.read_with(cx, |s, _| s.scrollbar_thumb()).unwrap();
    assert!(
        (thumb.top + thumb.height - f32::from(body.size.height)).abs() < 1.,
        "{thumb:?} {body:?}"
    );
}

#[gpui::test]
fn widening_the_window_rewraps_the_text(cx: &mut TestAppContext) {
    let (screen, cx) = open(cx, one(FAKE_WRAP_MEMO));
    let narrow = screen.read_with(cx, |s, _| s.preview_lines().len());
    cx.simulate_resize(gpui::size(px(1_000.), px(560.)));
    cx.run_until_parked();
    let wide = screen.read_with(cx, |s, _| s.preview_lines().len());
    assert!(wide < narrow, "{wide} {narrow}");
}

#[gpui::test]
fn scrolling_with_the_wheel_draws_the_lines_that_come_into_view(cx: &mut TestAppContext) {
    // 上限（5 万字）まである文字列を、ホイールで 3,000 だけ下へ送る（約 158 行分）
    let text = "あいうえおかきくけこ".repeat(5_000);
    let (screen, cx) = open(cx, one(&text));
    let body = cx.debug_bounds("detail-body").unwrap();
    cx.simulate_event(ScrollWheelEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-3_000.))),
        modifiers: Modifiers::default(),
        ..Default::default()
    });
    cx.run_until_parked();

    // 描く範囲が送った先へ付いてきて、頭の行はもう描かない
    let drawn = screen.read_with(cx, |s, _| s.drawn_preview_lines());
    let top_line = (3_000. - 12.) / 19.;
    assert!(drawn.start > 0, "{drawn:?}");
    assert!((drawn.start as f32) <= top_line, "{drawn:?}");
    // 見えている一番下の行まで描いている
    let bottom_line = (3_000. - 12. + f32::from(body.size.height)) / 19.;
    assert!(drawn.end as f32 >= bottom_line, "{drawn:?} {body:?}");
    // 見えている位置の行は、プレビューの中に描かれている
    let i = top_line.ceil() as usize + 1;
    let name: &'static str = Box::leak(format!("detail-line-{i}").into_boxed_str());
    let line = cx
        .debug_bounds(name)
        .expect("見えている位置の行が描かれていない");
    assert!(
        line.top() >= body.top() && line.bottom() <= body.bottom(),
        "{line:?} {body:?}"
    );
}
