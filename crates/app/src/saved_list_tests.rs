//! 要望入力画面の「保存した条件書」（⌘O）。一覧の集め方・題・日時の表記は `request::saved` 側で確かめているので、
//! ここでは画面の操作（開く・選ぶ・開く操作・閉じる）が届くことと、会話と書きかけの文が残ることを見る。

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use request::saved::{Library, SavedDoc};

use crate::composer::{Composer, SavedRow};
use crate::demo::{Behavior, ScriptedAssistant};
use crate::saved_list_demo::MemoryLibrary;
use crate::tests::{FakeOpener, input_text, open};

/// 2026-12-02 12:00:00 UTC。地域の時刻との差は UTC と同じ（0）に固定し、テストを動かす Mac の時間帯に左右されないようにする
const NOW: u64 = 1_796_212_800;
const DAY: u64 = 86_400;

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn dir() -> PathBuf {
    PathBuf::from("/tmp/mytool-test/requests")
}

/// 作り物の条件書 3 件。保存した順は 古い → 題なし → 新しい
fn three_docs() -> MemoryLibrary {
    let mut library = MemoryLibrary::default();
    library.add(
        &dir(),
        at(NOW - 12 * DAY),
        "# 古い条件書\n\n## ゴール\n\n古いほう\n",
    );
    library.add(&dir(), at(NOW - 10 * DAY), "メモだけで題が無い\n");
    library.add(
        &dir(),
        at(NOW - 8 * DAY),
        "# 今回の条件: 新しい条件書\n\n## 受け入れ基準\n\n1. 一つ目\n   - 入れ子\n",
    );
    library
}

struct Setup<'a> {
    composer: Entity<Composer>,
    opener: Rc<FakeOpener>,
    cx: &'a mut VisualTestContext,
    _tmp: tempfile::TempDir,
}

fn setup(cx: &mut TestAppContext, library: impl Library + 'static) -> Setup<'_> {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Rc::new(ScriptedAssistant::new(vec![Behavior::Reply("質問です")]));
    let (composer, cx) = open(cx, fake, tmp.path());
    let opener = Rc::new(FakeOpener::default());
    composer.update(cx, |c, _| {
        c.set_library(Rc::new(library));
        c.set_opener(opener.clone());
        c.set_clock(Rc::new(|| at(NOW)), Rc::new(|_| 0));
    });
    Setup {
        composer,
        opener,
        cx,
        _tmp: tmp,
    }
}

impl Setup<'_> {
    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn click(&mut self, selector: &'static str) {
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} が描かれていない"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn is_open(&mut self) -> bool {
        self.composer
            .read_with(self.cx, |c, _| c.is_saved_list_open())
    }

    fn rows(&mut self) -> Vec<SavedRow> {
        self.composer.read_with(self.cx, |c, _| c.saved_rows())
    }

    fn selected(&mut self) -> Option<usize> {
        self.composer
            .read_with(self.cx, |c, _| c.selected_saved_index())
    }

    fn preview(&mut self) -> Option<Result<String, String>> {
        self.composer.read_with(self.cx, |c, _| {
            c.saved_preview()
                .map(|p| p.map(str::to_string).map_err(str::to_string))
        })
    }

    fn input(&mut self) -> String {
        input_text(&self.composer, self.cx)
    }
}

#[gpui::test]
fn the_header_has_the_saved_list_button_on_the_right(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());

    let header = s.cx.debug_bounds("header").unwrap();
    let button = s.cx.debug_bounds("saved-list-button").unwrap();
    let new_request = s.cx.debug_bounds("new-request").unwrap();
    assert!(header.contains(&button.center()), "{header:?} {button:?}");
    assert!(button.left() > header.center().x, "{header:?} {button:?}");
    // 「新しい要望」と重ならない
    assert!(
        button.right() <= new_request.left(),
        "{button:?} {new_request:?}"
    );

    s.click("saved-list-button");
    assert!(s.is_open());
    assert!(s.cx.debug_bounds("saved-list").is_some());
    // もう一度押すと閉じる
    s.click("saved-list-button");
    assert!(!s.is_open());
}

#[gpui::test]
fn cmd_o_lists_titles_and_dates_newest_first(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());

    s.keys("cmd-o");

    assert!(s.is_open());
    assert_eq!(
        s.rows(),
        vec![
            SavedRow {
                // 一覧では前置きを省く
                title: "新しい条件書".into(),
                has_title: true,
                detail: "11 月 24 日".into(),
                // 起動したことの無い条件書には印が無い
                launched: None,
            },
            SavedRow {
                title: "conditions-20261122-120000Z.md".into(),
                has_title: false,
                detail: "題なし · 11 月 22 日".into(),
                launched: None,
            },
            SavedRow {
                title: "古い条件書".into(),
                has_title: true,
                detail: "11 月 20 日".into(),
                launched: None,
            },
        ]
    );
    // 一番新しいものを選び、その中身を出す
    assert_eq!(s.selected(), Some(0));
    assert_eq!(
        s.preview(),
        Some(Ok(
            "# 今回の条件: 新しい条件書\n\n## 受け入れ基準\n\n1. 一つ目\n   - 入れ子\n".into()
        ))
    );
    for selector in ["saved-row-0", "saved-row-2", "saved-preview"] {
        assert!(s.cx.debug_bounds(selector).is_some(), "{selector}");
    }
    // 中身は一覧の右に出す
    let row = s.cx.debug_bounds("saved-row-0").unwrap();
    let preview = s.cx.debug_bounds("saved-preview").unwrap();
    assert!(preview.left() >= row.right(), "{row:?} {preview:?}");
}

#[gpui::test]
fn arrows_move_the_selection_and_the_preview_follows(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.keys("cmd-o");

    s.keys("down");
    assert_eq!(s.selected(), Some(1));
    assert_eq!(s.preview(), Some(Ok("メモだけで題が無い\n".into())));

    s.keys("down down");
    assert_eq!(s.selected(), Some(2), "一番下で止まる");
    s.keys("up");
    assert_eq!(s.selected(), Some(1));
    s.keys("ctrl-p");
    assert_eq!(s.selected(), Some(0));
    s.keys("ctrl-n");
    assert_eq!(s.selected(), Some(1));

    // 行を押しても選べる
    s.click("saved-row-2");
    assert_eq!(s.selected(), Some(2));
    assert!(s.preview().unwrap().unwrap().starts_with("# 古い条件書"));
}

#[gpui::test]
fn enter_opens_and_cmd_enter_reveals_the_selected_file(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.keys("cmd-o");
    s.keys("down");
    let second = dir().join("conditions-20261122-120000Z.md");

    s.keys("enter");
    s.keys("cmd-enter");

    assert_eq!(
        s.opener.calls.borrow().clone(),
        vec![("open", second.clone()), ("reveal", second)]
    );
    // 開いても一覧は閉じず、続けて別のものを見られる
    assert!(s.is_open());
    // 下の操作の札からも同じことができる
    s.click("saved-open");
    s.click("saved-reveal");
    assert_eq!(s.opener.calls.borrow().len(), 4);
}

#[gpui::test]
fn a_failure_to_open_is_shown_in_the_list(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Rc::new(ScriptedAssistant::new(vec![]));
    let (composer, cx) = open(cx, fake, tmp.path());
    composer.update(cx, |c, _| {
        c.set_library(Rc::new(three_docs()));
        c.set_opener(Rc::new(FakeOpener {
            fail: true,
            ..Default::default()
        }));
    });
    cx.simulate_keystrokes("cmd-o enter");
    cx.run_until_parked();

    let error = composer.read_with(cx, |c, _| c.saved_open_error().map(str::to_string));
    assert_eq!(error.as_deref(), Some("「開く」に失敗した: 見つからない"));
    assert!(cx.debug_bounds("saved-open-error").is_some());

    // 別の行を選ぶと、前の行の失敗は消える
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert!(composer.read_with(cx, |c, _| c.saved_open_error().is_none()));
}

#[gpui::test]
fn escape_goes_back_to_the_conversation_and_keeps_the_draft_text(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.cx.simulate_input("要望");
    s.keys("cmd-enter");
    s.cx.simulate_input("書きかけ");

    s.keys("cmd-o");
    // 一覧を開いているあいだに打った文字は、裏の入力欄に入らない
    s.cx.simulate_input("x");
    s.keys("escape");

    assert!(!s.is_open());
    assert!(s.cx.debug_bounds("saved-list").is_none());
    assert_eq!(
        s.composer
            .read_with(s.cx, |c, _| c.conversation().messages().len()),
        2
    );
    assert_eq!(s.input(), "書きかけ");
    // 入力欄にフォーカスが戻っている
    s.cx.simulate_input("。");
    assert_eq!(s.input(), "書きかけ。");
}

#[gpui::test]
fn reopening_reads_the_folder_again(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let store = request::store::RequestStore::new(tmp.path());
    let fake = Rc::new(ScriptedAssistant::new(vec![]));
    let (composer, cx) = open(cx, fake, tmp.path());
    composer.update(cx, |c, _| {
        c.set_library(Rc::new(request::store::RequestStore::new(tmp.path())))
    });
    cx.simulate_keystrokes("cmd-o");
    cx.run_until_parked();
    assert!(cx.debug_bounds("saved-empty").is_some());
    cx.simulate_keystrokes("cmd-o");

    store.save_at("# 保存したばかり\n", at(NOW)).unwrap();
    cx.simulate_keystrokes("cmd-o");
    cx.run_until_parked();

    let titles: Vec<_> = composer
        .read_with(cx, |c, _| c.saved_rows())
        .into_iter()
        .map(|r| r.title)
        .collect();
    assert_eq!(titles, vec!["保存したばかり".to_string()]);
}

#[gpui::test]
fn no_saved_files_explains_how_to_make_one(cx: &mut TestAppContext) {
    let mut s = setup(cx, MemoryLibrary::default());

    s.keys("cmd-o");

    assert!(s.is_open());
    assert!(s.cx.debug_bounds("saved-empty").is_some());
    assert_eq!(s.rows(), vec![]);
    assert_eq!(s.preview(), None);
    // 開く操作は出さず、押しても何も起きない
    assert!(s.cx.debug_bounds("saved-open").is_none());
    s.keys("enter cmd-enter down");
    assert!(s.opener.calls.borrow().is_empty());
    s.keys("escape");
    assert!(!s.is_open());
}

struct BrokenLibrary;

impl Library for BrokenLibrary {
    fn list(&self) -> io::Result<Vec<SavedDoc>> {
        Ok(vec![SavedDoc {
            path: dir().join("読めない.md"),
            title: None,
            saved_at: at(NOW),
        }])
    }

    fn read(&self, _: &Path) -> io::Result<String> {
        Err(io::Error::other("読む権限が無い"))
    }
}

struct UnlistableLibrary;

impl Library for UnlistableLibrary {
    fn list(&self) -> io::Result<Vec<SavedDoc>> {
        Err(io::Error::other("フォルダを開けない"))
    }

    fn read(&self, _: &Path) -> io::Result<String> {
        unreachable!()
    }
}

#[gpui::test]
fn an_unreadable_file_shows_why_in_the_preview(cx: &mut TestAppContext) {
    let mut s = setup(cx, BrokenLibrary);
    s.keys("cmd-o");
    assert_eq!(
        s.preview(),
        Some(Err("中身を読めなかった: 読む権限が無い".into()))
    );
    assert_eq!(s.rows()[0].title, "読めない.md");
}

#[gpui::test]
fn an_unreadable_folder_is_shown_instead_of_the_list(cx: &mut TestAppContext) {
    let mut s = setup(cx, UnlistableLibrary);
    s.keys("cmd-o");
    assert!(s.is_open());
    assert!(s.cx.debug_bounds("saved-error").is_some());
    s.keys("escape");
    assert!(!s.is_open());
}

#[gpui::test]
fn cmd_o_does_nothing_while_confirming_a_new_request(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.cx.simulate_input("要望");
    s.keys("cmd-enter");
    s.keys("cmd-n");
    assert!(
        s.composer
            .read_with(s.cx, |c, _| c.is_confirming_new_request())
    );

    s.keys("cmd-o");

    assert!(!s.is_open());
}

#[gpui::test]
fn new_request_from_the_list_closes_it_first(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.cx.simulate_input("要望");
    s.keys("cmd-enter");
    s.keys("cmd-o");

    s.keys("cmd-n");

    assert!(!s.is_open());
    // 会話は条件書にしていないので、片付ける前に確かめる
    assert!(
        s.composer
            .read_with(s.cx, |c, _| c.is_confirming_new_request())
    );
    s.keys("escape");
    assert_eq!(
        s.composer
            .read_with(s.cx, |c, _| c.conversation().messages().len()),
        2
    );
}

#[gpui::test]
fn the_list_drops_the_conditions_prefix_but_the_preview_keeps_it(cx: &mut TestAppContext) {
    let mut library = MemoryLibrary::default();
    library.add(&dir(), at(NOW - 3 * DAY), "# 今回の条件:\n\n## ゴール\n");
    library.add(&dir(), at(NOW - 2 * DAY), "# 手で書いた題\n");
    library.add(&dir(), at(NOW - DAY), "# 今回の条件：全角のコロン\n");
    let mut s = setup(cx, library);

    s.keys("cmd-o");

    let titles: Vec<_> = s
        .rows()
        .into_iter()
        .map(|r| (r.title, r.has_title))
        .collect();
    assert_eq!(
        titles,
        vec![
            ("全角のコロン".to_string(), true),
            ("手で書いた題".to_string(), true),
            // 省くと空になる題はファイル名で出す
            ("conditions-20261129-120000Z.md".to_string(), false),
        ]
    );
    // 右側の中身は前置きを省かない
    assert_eq!(s.preview(), Some(Ok("# 今回の条件：全角のコロン\n".into())));
    s.keys("down down");
    assert_eq!(s.preview(), Some(Ok("# 今回の条件:\n\n## ゴール\n".into())));
}
