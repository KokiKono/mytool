//! 書式を覚えることと、そのまま戻す（Enter）・整えて戻す（⇧Enter）ことのテスト。
//! クリップボードは偽物（[`FakePasteboard`]）だけを使う。

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use crate::image::sample::solid_image;
use crate::pins::MemoryPinStore;
use crate::{
    Content, FORMATTING_BYTES_LIMIT, FakePasteboard, FormatKind, History, ImageFormat, Item,
    Observed, Pasteboard, RestoreAs, Shelf, TEXT_TYPE,
};

fn t(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + secs)
}

/// Web からコピーしたことにする作り物の書式（RTF と HTML）
fn web_formats() -> Vec<(FormatKind, Vec<u8>)> {
    vec![
        (FormatKind::Rtf, b"{\\rtf1 {\\b sample}}".to_vec()),
        (
            FormatKind::Html,
            b"<span style=\"font-size:20px;color:red\">sample</span>".to_vec(),
        ),
    ]
}

/// 前後に空行、全行に共通の字下げ（2 文字）、行末の空白、4 行続く空行が付いた、作り物のコピー
const MESSY: &str =
    "\n  見出しの例  \n  本文の 1 行目   \n\n\n\n\n      字下げした行\n\n  最後の行\t\n\n";
/// [`MESSY`] を整えた文字列。前後の空行・共通の字下げ・行末の空白が消え、4 行の空行が 1 行になり、
/// 相対的な字下げ（4 文字）と 1 行の空行は残る
const TIDIED: &str = "見出しの例\n本文の 1 行目\n\n    字下げした行\n\n最後の行";

#[test]
fn formatting_copied_with_the_text_is_remembered() {
    let mut h = History::default();
    let board = FakePasteboard::new(None);
    board.copy_formatted("sample", &web_formats());

    assert_eq!(h.observe(&board, t(0)), Observed::Added);

    let entry = &h.entries()[0];
    assert_eq!(entry.text(), Some("sample"));
    assert_eq!(
        entry.formatting.as_ref().unwrap().representations(),
        web_formats().as_slice()
    );
}

#[test]
fn plain_copies_have_no_formatting() {
    let mut h = History::default();
    let board = FakePasteboard::new(Some("書式なしのコピー"));
    h.observe(&board, t(0));
    assert!(!h.entries()[0].has_formatting());
}

#[test]
fn formatting_over_the_limit_is_dropped_but_the_text_is_kept() {
    let mut h = History::default();
    let board = FakePasteboard::new(None);
    board.copy_formatted(
        "大きな表の文字列",
        &[(FormatKind::Html, vec![b'x'; FORMATTING_BYTES_LIMIT + 1])],
    );

    assert_eq!(h.observe(&board, t(0)), Observed::Added);

    assert_eq!(h.entries()[0].text(), Some("大きな表の文字列"));
    assert!(!h.entries()[0].has_formatting());
}

#[test]
fn copying_the_same_text_again_replaces_the_formatting() {
    let mut h = History::default();
    let board = FakePasteboard::new(None);
    board.copy_formatted("同じ文字列", &web_formats());
    h.observe(&board, t(0));
    // 同じ文字列を書式なしでコピーし直したら、書式は覚えていない状態になる
    board.copy("同じ文字列");
    h.observe(&board, t(1));

    assert_eq!(h.len(), 1);
    assert!(!h.entries()[0].has_formatting());
}

#[test]
fn enter_restores_the_text_with_its_formatting() {
    let mut h = History::default();
    let board = FakePasteboard::new(None);
    board.copy_formatted("sample", &web_formats());
    h.observe(&board, t(0));
    board.copy("あとのコピー");
    h.observe(&board, t(1));

    let restored = h.restore(1, &board, t(2));

    assert_eq!(restored, Some(Content::Text("sample".into())));
    assert_eq!(board.text().as_deref(), Some("sample"));
    assert_eq!(board.formats(), web_formats());
    assert_eq!(board.types(), [TEXT_TYPE, "public.rtf", "public.html"]);
    // 自分で書き戻した分は新しいコピーとして数えない
    assert_eq!(h.observe(&board, t(3)), Observed::Unchanged);
    assert!(h.entries()[0].has_formatting());
}

#[test]
fn enter_on_a_plain_entry_writes_only_the_text_as_before() {
    let mut h = History::default();
    let board = FakePasteboard::new(Some(MESSY));
    h.observe(&board, t(0));
    board.copy("あとのコピー");
    h.observe(&board, t(1));

    assert_eq!(
        h.restore(1, &board, t(2)),
        Some(Content::Text(MESSY.into()))
    );
    // そのまま戻すときは整えない
    assert_eq!(board.text().as_deref(), Some(MESSY));
    assert_eq!(board.types(), [TEXT_TYPE]);
}

#[test]
fn shift_enter_writes_the_tidied_text_without_formatting() {
    let mut h = History::default();
    let board = FakePasteboard::new(None);
    board.copy_formatted(MESSY, &web_formats());
    h.observe(&board, t(0));
    board.copy("あとのコピー");
    h.observe(&board, t(1));

    let restored = h.restore_as(1, &board, t(2), RestoreAs::Tidied);

    assert_eq!(restored, Some(Content::Text(TIDIED.into())));
    assert_eq!(board.text().as_deref(), Some(TIDIED));
    // 書式（RTF・HTML）は載せない
    assert!(board.formats().is_empty());
    assert_eq!(board.types(), [TEXT_TYPE]);
    // 履歴には、コピーしたときのままの文字列と書式を残し、先頭へ移す。整えた文字列を別の行として足さない
    assert_eq!(h.observe(&board, t(3)), Observed::Unchanged);
    assert_eq!(h.len(), 2);
    assert_eq!(h.entries()[0].text(), Some(MESSY));
    assert!(h.entries()[0].has_formatting());
    assert_eq!(h.entries()[0].copied_at, t(2));
    // 後から Enter で戻せば、書式も付けて戻る
    h.restore(0, &board, t(4));
    assert_eq!(board.formats(), web_formats());
}

#[test]
fn shift_enter_on_an_image_restores_it_as_enter_does() {
    let mut h = History::default();
    let board = FakePasteboard::new(None);
    let image = solid_image(30, 20, [200, 40, 40], ImageFormat::Png);
    h.push_image(image.clone(), t(0));
    h.push("あとの文字列", t(1));

    let restored = h.restore_as(1, &board, t(2), RestoreAs::Tidied);

    assert_eq!(restored, Some(Content::Image(image.clone())));
    assert_eq!(board.images(), image.representations());
    assert_eq!(h.entries()[0].content.image(), Some(&image));
}

#[test]
fn restore_as_out_of_range_does_nothing() {
    let mut h = History::default();
    h.push("a", t(0));
    let board = FakePasteboard::new(None);
    assert_eq!(h.restore_as(1, &board, t(1), RestoreAs::Tidied), None);
    assert_eq!(board.change_count(), 0);
}

fn shelf(h: History) -> Shelf {
    let (shelf, error) = Shelf::open(h, Rc::new(MemoryPinStore::default()));
    assert!(error.is_none());
    shelf
}

#[test]
fn the_shelf_tells_which_rows_have_formatting() {
    let mut h = History::default();
    h.push_formatted("書式付き", crate::Formatting::keep(web_formats()), t(0));
    h.push("書式なし", t(1));
    let s = shelf(h);

    assert!(!s.has_formatting(Item::History(0)));
    assert!(s.has_formatting(Item::History(1)));
    assert!(!s.has_formatting(Item::History(2)));
}

#[test]
fn pinning_a_formatted_row_drops_the_formatting() {
    let mut h = History::default();
    h.push_formatted("書式付き", crate::Formatting::keep(web_formats()), t(0));
    let mut s = shelf(h);

    s.toggle_pin(Item::History(0), t(1));
    assert!(!s.has_formatting(Item::Pinned(0)));
    let board = FakePasteboard::new(None);
    s.restore(Item::Pinned(0), &board, t(2));
    assert!(board.formats().is_empty());
    // 外して履歴に戻しても、書式は戻らない
    s.toggle_pin(Item::Pinned(0), t(3));
    assert!(!s.has_formatting(Item::History(0)));
}

#[test]
fn shift_enter_on_a_pin_writes_the_tidied_text_and_keeps_the_pin_as_is() {
    let mut s = shelf(History::default());
    let board = FakePasteboard::new(Some(MESSY));
    s.observe(&board, t(0));
    s.toggle_pin(Item::History(0), t(1));

    let restored = s.restore_as(Item::Pinned(0), &board, t(2), RestoreAs::Tidied);

    assert_eq!(restored, Some(Content::Text(TIDIED.into())));
    assert_eq!(board.text().as_deref(), Some(TIDIED));
    assert_eq!(s.pins()[0].text, MESSY);
    // 自分で書いた分は履歴に入らない
    assert_eq!(s.observe(&board, t(3)), Observed::Unchanged);
    assert!(s.history().is_empty());
}
