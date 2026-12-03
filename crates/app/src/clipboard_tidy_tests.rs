//! クリップボード履歴の画面で、⇧Enter で整えて戻すことと、書式も覚えた行に「書式あり」の印を出すことのテスト。
//! 整え方と書式を覚えるかどうかの規則は `clipboard_history`（tidy・formatting）でテストしている。
//! ここは、キーが届くこと・戻し方の選び分け・知らせ・印の置き場所を確かめる。クリップボードは偽物だけを使う。

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use clipboard_history::image::sample::solid_image;
use clipboard_history::{
    Content, FakePasteboard, FormatKind, Formatting, History, ImageFormat, MemoryPinStore,
    Pasteboard, TEXT_TYPE,
};
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::clipboard::{self, ClipboardScreen, Clock, FORMATTED_MARK, RestoredHow};
use crate::clipboard_demo;
use crate::screens::ScreenEvent;
use crate::text_area;

fn t(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + secs)
}

/// Web からコピーしたことにする作り物の書式
fn web_formats() -> Vec<(FormatKind, Vec<u8>)> {
    vec![
        (FormatKind::Rtf, b"{\\rtf1 {\\b sample}}".to_vec()),
        (
            FormatKind::Html,
            b"<b style=\"color:red\">sample</b>".to_vec(),
        ),
    ]
}

/// 前後に空行、全行に共通の字下げ（2 文字）、行末の空白、3 行続く空行が付いた、作り物のコピー
const MESSY: &str = "\n  見出しの例  \n\n\n\n    字下げした行   \n";
/// [`MESSY`] を整えた文字列。共通の 2 文字を外し、相対的な字下げ（2 文字）は残る
const TIDIED: &str = "見出しの例\n\n  字下げした行";

/// 古い順に: 書式付きの [`MESSY`]（10 秒）、書式なしの文字列（20 秒）。一覧では書式なしが上、書式付きが 2 行目
fn mixed_history() -> History {
    let mut h = History::default();
    h.push_formatted(MESSY, Formatting::keep(web_formats()), t(10));
    h.push("書式なしの文字列", t(20));
    h
}

fn open(
    cx: &mut TestAppContext,
    history: History,
    clipboard: Rc<FakePasteboard>,
) -> (Entity<ClipboardScreen>, &mut VisualTestContext) {
    cx.update(|cx| {
        text_area::bind_keys(cx);
        clipboard::bind_keys(cx);
    });
    let now: Clock = Rc::new(|| t(100));
    let (screen, cx) = cx.add_window_view(|window, cx| {
        let screen = ClipboardScreen::new(history, clipboard, now, cx);
        screen.focus_search(window, cx);
        screen
    });
    cx.run_until_parked();
    (screen, cx)
}

fn events(
    screen: &Entity<ClipboardScreen>,
    cx: &mut VisualTestContext,
) -> Rc<std::cell::RefCell<Vec<ScreenEvent>>> {
    let got = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = got.clone();
    cx.update(|_, cx| {
        cx.subscribe(screen, move |_, e: &ScreenEvent, _| {
            sink.borrow_mut().push(*e)
        })
        .detach()
    });
    got
}

fn notice(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> Option<String> {
    screen.read_with(cx, |s, _| s.restored_how().map(|r| r.notice()))
}

fn how(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> Option<RestoredHow> {
    screen.read_with(cx, |s, _| s.restored_how().map(|r| r.how))
}

#[gpui::test]
fn shift_enter_restores_the_selected_row_tidied_and_without_formatting(cx: &mut TestAppContext) {
    let board = Rc::new(FakePasteboard::default());
    let (screen, cx) = open(cx, mixed_history(), board.clone());
    let got = events(&screen, cx);

    cx.simulate_keystrokes("down shift-enter");

    assert_eq!(board.text().as_deref(), Some(TIDIED));
    assert!(board.formats().is_empty());
    assert_eq!(board.types(), [TEXT_TYPE]);
    assert_eq!(how(&screen, cx), Some(RestoredHow::Tidied));
    assert_eq!(
        notice(&screen, cx).as_deref(),
        Some("整えて書式なしで戻した: 見出しの例⏎⏎  字下げした行")
    );
    // Enter と同じく、戻したら用が済んだと知らせる（常駐の側が画面を隠す）
    assert_eq!(*got.borrow(), [ScreenEvent::Done]);
    // 検索欄には何も入らない（⇧Enter が改行として入力欄に入らない）
    assert_eq!(
        screen.read_with(cx, |s, cx| s.search().read(cx).text().to_string()),
        ""
    );
    // 一覧では、戻した行がコピーしたときのまま（書式あり）一番上に来る
    let rows = screen.read_with(cx, |s, _| s.rows());
    assert!(rows[0].formatted);
    assert!(rows[0].selected);
}

#[gpui::test]
fn enter_restores_a_formatted_row_with_its_formatting(cx: &mut TestAppContext) {
    let board = Rc::new(FakePasteboard::default());
    let (screen, cx) = open(cx, mixed_history(), board.clone());

    cx.simulate_keystrokes("down enter");

    assert_eq!(board.text().as_deref(), Some(MESSY));
    assert_eq!(board.formats(), web_formats());
    assert_eq!(how(&screen, cx), Some(RestoredHow::WithFormatting));
    assert!(
        notice(&screen, cx)
            .unwrap()
            .starts_with("書式も付けて戻した: ")
    );
}

#[gpui::test]
fn enter_on_a_plain_row_is_unchanged(cx: &mut TestAppContext) {
    let board = Rc::new(FakePasteboard::default());
    let (screen, cx) = open(cx, mixed_history(), board.clone());

    cx.simulate_keystrokes("enter");

    assert_eq!(board.text().as_deref(), Some("書式なしの文字列"));
    assert_eq!(board.types(), [TEXT_TYPE]);
    assert_eq!(
        notice(&screen, cx).as_deref(),
        Some("クリップボードに戻した: 書式なしの文字列")
    );
    assert_eq!(
        screen.read_with(cx, |s, _| s.restored().cloned()),
        Some(Content::Text("書式なしの文字列".into()))
    );
}

#[gpui::test]
fn shift_enter_on_an_image_row_works_like_enter(cx: &mut TestAppContext) {
    let mut h = History::default();
    let image = solid_image(30, 20, [40, 120, 200], ImageFormat::Png);
    h.push_image(image.clone(), t(10));
    h.push("あとの文字列", t(20));
    let board = Rc::new(FakePasteboard::default());
    let (screen, cx) = open(cx, h, board.clone());

    cx.simulate_keystrokes("down shift-enter");

    assert_eq!(board.images(), image.representations());
    assert_eq!(how(&screen, cx), Some(RestoredHow::AsCopied));
    assert_eq!(
        notice(&screen, cx).as_deref(),
        Some("クリップボードに戻した: 画像 30×20")
    );
}

#[gpui::test]
fn shift_enter_on_a_pinned_row_restores_it_tidied(cx: &mut TestAppContext) {
    cx.update(|cx| {
        text_area::bind_keys(cx);
        clipboard::bind_keys(cx);
    });
    let board = Rc::new(FakePasteboard::default());
    let pins = Rc::new(MemoryPinStore::new(vec![clipboard_history::Pin {
        text: MESSY.into(),
        pinned_at: t(0),
        copied_at: t(0),
    }]));
    let now: Clock = Rc::new(|| t(100));
    let fake = board.clone();
    let (screen, cx) = cx.add_window_view(|window, cx| {
        let screen = ClipboardScreen::with_pins(History::default(), pins, fake, now, cx);
        screen.focus_search(window, cx);
        screen
    });
    cx.run_until_parked();

    cx.simulate_keystrokes("shift-enter");

    assert_eq!(board.text().as_deref(), Some(TIDIED));
    assert_eq!(how(&screen, cx), Some(RestoredHow::Tidied));
}

#[gpui::test]
fn only_rows_with_formatting_show_the_mark_and_it_does_not_overlap(cx: &mut TestAppContext) {
    let (screen, cx) = open(cx, mixed_history(), Rc::new(FakePasteboard::default()));
    let flags: Vec<bool> =
        screen.read_with(cx, |s, _| s.rows().iter().map(|r| r.formatted).collect());
    assert_eq!(flags, [false, true]);
    assert_eq!(FORMATTED_MARK, "書式あり");

    // 選んでいない行: 印は本文と時刻に重ならない
    assert!(cx.debug_bounds("formatted-0").is_none());
    let mark = cx
        .debug_bounds("formatted-1")
        .expect("書式ありの印が描かれていない");
    let text = cx.debug_bounds("row-text-1").unwrap();
    let age = cx.debug_bounds("age-1").unwrap();
    let row = cx.debug_bounds("row-1").unwrap();
    assert!(
        !mark.intersects(&text),
        "印が本文に重なる: {mark:?} {text:?}"
    );
    assert!(!mark.intersects(&age), "印が時刻に重なる: {mark:?} {age:?}");
    assert!(mark.left() >= row.left() && mark.right() <= row.right());

    // 選んだ行: ピン留めの印も出るので、その左へずれて、どれにも重ならない
    cx.simulate_keystrokes("down");
    let mark = cx.debug_bounds("formatted-1").unwrap();
    let text = cx.debug_bounds("row-text-1").unwrap();
    let age = cx.debug_bounds("age-1").unwrap();
    let pin = cx.debug_bounds("pin-1").unwrap();
    assert!(
        !mark.intersects(&text),
        "印が本文に重なる: {mark:?} {text:?}"
    );
    assert!(!mark.intersects(&age));
    assert!(
        !mark.intersects(&pin),
        "印がピン留めの印に重なる: {mark:?} {pin:?}"
    );
}

/// デモの台本を流す。時計は gpui の（テストでは進めた分だけ進む）時刻に合わせる
fn open_demo<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
) -> (Entity<ClipboardScreen>, &'a mut VisualTestContext) {
    let demo = clipboard_demo::scenario(name, t(0)).unwrap();
    let executor = cx.executor();
    let start = executor.now();
    let now: Clock = Rc::new(move || t(0) + (executor.now() - start));
    let fake = demo.clipboard.clone();
    let pins = Rc::new(MemoryPinStore::new(demo.pins));
    let (screen, cx) = cx.add_window_view(|_, cx| {
        let mut screen = ClipboardScreen::with_pins(demo.history, pins, fake.clone(), now, cx);
        screen.start_polling(cx);
        screen.run_script(demo.steps, fake, cx);
        screen
    });
    (screen, cx)
}

fn wait(cx: &mut VisualTestContext, millis: u64) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.run_until_parked();
}

#[gpui::test]
fn the_formatted_demo_marks_the_formatted_rows(cx: &mut TestAppContext) {
    let (screen, cx) = open_demo(cx, "formatted");
    wait(cx, 4_000);

    let rows = screen.read_with(cx, |s, _| s.rows());
    let marked: Vec<_> = rows
        .iter()
        .filter(|r| r.formatted)
        .map(|r| r.preview.clone())
        .collect();
    assert_eq!(marked.len(), 3, "{marked:?}");
    assert!(rows[1].formatted && rows[1].selected);
    assert!(!rows[0].formatted);
    assert!(cx.debug_bounds("formatted-1").is_some());
}

#[gpui::test]
fn the_tidy_demo_shows_the_tidied_notice_when_screenshot_sh_takes_the_picture(
    cx: &mut TestAppContext,
) {
    let (screen, cx) = open_demo(cx, "tidy");
    // 撮る前は知らせが無い（record.sh が録り始める 2 秒の時点）
    wait(cx, 2_000);
    assert_eq!(how(&screen, cx), None);
    // 撮影は起動から 6 秒で撮る（REPORT.md に書いたコマンド）
    wait(cx, 4_000);

    assert_eq!(how(&screen, cx), Some(RestoredHow::Tidied));
    assert_eq!(
        notice(&screen, cx).as_deref(),
        Some(
            "整えて書式なしで戻した: 見本の製品ページの見出し⏎⏎本文の 1 行目です。⏎    字下げした補足の行"
        )
    );
}
