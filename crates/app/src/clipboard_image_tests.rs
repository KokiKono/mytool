//! クリップボード履歴の画面で、画像を扱うところのテスト。画像はどれも作り物（単色と図形）で、
//! 本物のクリップボードには触らず [`FakePasteboard`] で動かす。

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use clipboard_history::image::sample;
use clipboard_history::{ClipImage, Content, FakePasteboard, History, ImageFormat, MemoryPinStore};
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::clipboard::{self, ClipboardScreen, IMAGE_PIN_HINT, POLL_INTERVAL};
use crate::clipboard_demo::{self, Step};
use crate::text_area;

fn t(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + secs)
}

const RED: [u8; 3] = [220, 40, 40];
const BLUE: [u8; 3] = [40, 80, 220];

fn png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    sample::solid(width, height, rgb, ImageFormat::Png)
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
    let now = Rc::new(Cell::new(t(100)));
    let (screen, cx) = cx.add_window_view(|window, cx| {
        let screen = ClipboardScreen::new(history, clipboard, Rc::new(move || now.get()), cx);
        screen.focus_search(window, cx);
        screen
    });
    cx.run_until_parked();
    (screen, cx)
}

fn previews(screen: &Entity<ClipboardScreen>, cx: &mut VisualTestContext) -> Vec<String> {
    screen.read_with(cx, |s, _| s.rows().into_iter().map(|r| r.preview).collect())
}

/// 文字列 2 つの間に、1280×720 の画像を 1 枚コピーした履歴（新しい順に: あと, 画像, まえ）
fn mixed() -> (History, ClipImage) {
    let image = ClipImage::new(ImageFormat::Png, png(1280, 720, RED)).unwrap();
    let mut h = History::default();
    h.push("まえの文字列", t(0));
    h.push_image(image.clone(), t(1));
    h.push("あとの文字列", t(2));
    (h, image)
}

#[gpui::test]
fn a_copied_image_shows_up_with_a_thumbnail_and_its_size(cx: &mut TestAppContext) {
    let clipboard = Rc::new(FakePasteboard::new(Some("文字列")));
    let (screen, cx) = open(cx, History::default(), clipboard.clone());
    screen.update(cx, |s, cx| s.poll(cx));

    clipboard.copy_image(
        ImageFormat::Tiff,
        sample::solid(640, 480, BLUE, ImageFormat::Tiff),
        &[],
    );
    screen.update(cx, |s, cx| s.poll(cx));
    cx.run_until_parked();

    assert_eq!(previews(&screen, cx), ["画像 640×480", "文字列"]);
    let rows = screen.read_with(cx, |s, _| s.rows());
    let hash = rows[0].image.expect("画像の行");
    assert_eq!(rows[1].image, None);
    // 縮小画像は裏で作られ、行の左の枠に出る。文字列の行には枠が無い
    assert_eq!(screen.read_with(cx, |s, _| s.ready_thumbnails()), [hash]);
    let thumb = cx.debug_bounds("thumb-0").expect("縮小画像の枠");
    let row = cx.debug_bounds("row-0").unwrap();
    assert!(row.top() <= thumb.top() && thumb.bottom() <= row.bottom());
    assert!(cx.debug_bounds("thumb-1").is_none());
}

#[gpui::test]
fn text_and_image_copied_together_is_listed_as_text(cx: &mut TestAppContext) {
    let clipboard = Rc::new(FakePasteboard::default());
    let (screen, cx) = open(cx, History::default(), clipboard.clone());

    clipboard.copy_text_and_image("画像に添えた説明", ImageFormat::Png, png(8, 8, RED));
    screen.update(cx, |s, cx| s.poll(cx));

    assert_eq!(previews(&screen, cx), ["画像に添えた説明"]);
}

#[gpui::test]
fn enter_on_an_image_row_puts_the_image_back_as_png_and_tiff(cx: &mut TestAppContext) {
    let clipboard = Rc::new(FakePasteboard::new(Some("あとの文字列")));
    let (h, image) = mixed();
    let (screen, cx) = open(cx, h, clipboard.clone());

    cx.simulate_keystrokes("down");
    cx.simulate_keystrokes("enter");

    let written = clipboard.images();
    assert_eq!(
        written.iter().map(|(f, _)| *f).collect::<Vec<_>>(),
        [ImageFormat::Png, ImageFormat::Tiff]
    );
    assert_eq!(written[0].1, image.bytes());
    assert_eq!(
        ClipImage::new(ImageFormat::Tiff, written[1].1.clone())
            .unwrap()
            .size_label(),
        "1280×720"
    );
    assert_eq!(clipboard.content(), None);
    assert_eq!(
        screen.read_with(cx, |s, _| s.restored().cloned()),
        Some(Content::Image(image))
    );
    assert!(cx.debug_bounds("restored").is_some());
    // 戻した画像は一番上へ移る。自分で書いた分は、次に見ても重ねて数えない
    cx.executor().advance_clock(POLL_INTERVAL * 2);
    screen.update(cx, |s, cx| s.poll(cx));
    assert_eq!(
        previews(&screen, cx),
        ["画像 1280×720", "あとの文字列", "まえの文字列"]
    );
}

#[gpui::test]
fn cmd_p_on_an_image_row_says_images_cannot_be_pinned(cx: &mut TestAppContext) {
    let store = Rc::new(MemoryPinStore::default());
    let (h, _) = mixed();
    let clipboard: Rc<FakePasteboard> = Rc::new(FakePasteboard::default());
    cx.update(|cx| {
        text_area::bind_keys(cx);
        clipboard::bind_keys(cx);
    });
    let pins = store.clone();
    let (screen, cx) = cx.add_window_view(|window, cx| {
        let screen = ClipboardScreen::with_pins(h, pins, clipboard, Rc::new(|| t(100)), cx);
        screen.focus_search(window, cx);
        screen
    });
    cx.run_until_parked();

    cx.simulate_keystrokes("down cmd-p");

    assert_eq!(
        screen.read_with(cx, |s, _| s.hint().map(String::from)),
        Some(IMAGE_PIN_HINT.into())
    );
    assert!(cx.debug_bounds("hint").is_some());
    assert_eq!(store.saves(), 0);
    assert!(screen.read_with(cx, |s, _| s.shelf().pins().is_empty()));
    // 画像の行にはピン留めの印を出さない。文字列の行には出す
    assert!(cx.debug_bounds("pin-1").is_none());
    assert!(cx.debug_bounds("pin-0").is_some());

    // 次に動かしたら知らせは消え、文字列の行はふつうにピン留めできる
    cx.simulate_keystrokes("down");
    assert!(screen.read_with(cx, |s, _| s.hint().is_none()));
    cx.simulate_keystrokes("cmd-p");
    assert_eq!(store.saves(), 1);
}

#[gpui::test]
fn searching_for_the_image_word_lists_images_and_other_words_do_not(cx: &mut TestAppContext) {
    let (h, _) = mixed();
    let (screen, cx) = open(cx, h, Rc::new(FakePasteboard::default()));

    cx.simulate_input("画像");
    assert_eq!(previews(&screen, cx), ["画像 1280×720"]);

    screen.update(cx, |s, cx| {
        s.search()
            .update(cx, |search, cx| search.set_text("1280".into(), cx))
    });
    assert!(previews(&screen, cx).is_empty());
    screen.update(cx, |s, cx| {
        s.search()
            .update(cx, |search, cx| search.set_text("文字列".into(), cx))
    });
    assert_eq!(previews(&screen, cx), ["あとの文字列", "まえの文字列"]);
}

#[gpui::test]
fn thumbnails_of_images_that_left_the_history_are_dropped(cx: &mut TestAppContext) {
    // 画像 1 枚分しか覚えられない履歴。2 枚目をコピーすると 1 枚目は消え、その縮小画像も捨てる
    let first = png(64, 64, RED);
    let limit = first.len() + first.len() / 2;
    let clipboard = Rc::new(FakePasteboard::default());
    let (screen, cx) = open(cx, History::with_limits(100, limit), clipboard.clone());

    clipboard.copy_image(ImageFormat::Png, first, &[]);
    screen.update(cx, |s, cx| s.poll(cx));
    cx.run_until_parked();
    clipboard.copy_image(ImageFormat::Png, png(64, 64, BLUE), &[]);
    screen.update(cx, |s, cx| s.poll(cx));
    cx.run_until_parked();

    let rows = screen.read_with(cx, |s, _| s.rows());
    assert_eq!(rows.len(), 1);
    assert_eq!(
        screen.read_with(cx, |s, _| s.ready_thumbnails()),
        [rows[0].image.unwrap()]
    );
}

#[gpui::test]
fn the_images_restore_demo_copies_a_new_image_and_puts_an_older_one_back(cx: &mut TestAppContext) {
    let demo = clipboard_demo::scenario("images-restore", t(0)).unwrap();
    assert!(
        demo.steps
            .iter()
            .any(|s| matches!(s, Step::CopyImage { .. }))
    );
    cx.update(text_area::bind_keys);
    let fake = demo.clipboard.clone();
    let (screen, cx) = cx.add_window_view(|_, cx| {
        let mut screen = ClipboardScreen::with_pins(
            demo.history,
            Rc::new(MemoryPinStore::new(demo.pins)),
            fake.clone(),
            Rc::new(|| t(0)),
            cx,
        );
        screen.start_polling(cx);
        screen
    });
    screen.update(cx, |s, cx| s.run_script(demo.steps, fake.clone(), cx));
    cx.executor().advance_clock(Duration::from_secs(30));
    cx.run_until_parked();

    // 新しくコピーした 1440×900 が先頭に入り、そのあと戻した 1280×720 が一番上へ移る
    let previews = previews(&screen, cx);
    assert_eq!(previews[..2], ["画像 1280×720", "画像 1440×900"]);
    assert_eq!(
        fake.images().iter().map(|(f, _)| *f).collect::<Vec<_>>(),
        [ImageFormat::Png, ImageFormat::Tiff]
    );
    // 画像の行で ⌘P を押した知らせは、Enter で戻したら消える
    assert!(screen.read_with(cx, |s, _| s.hint().is_none()));
}
