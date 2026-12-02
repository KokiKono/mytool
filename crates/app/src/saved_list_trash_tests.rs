//! 「保存した条件書」の一覧で、⌘⌫ でゴミ箱へ移し、⌘Z で戻す操作。
//! 選択の移り方と戻す位置は `request::saved` の `Browser` 側で細かく確かめているので、
//! ここではキーが届くこと、画面下の案内が 5 秒で消えること、ゴミ箱の偽物へ届く呼び出しを見る。

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

use crate::composer::Composer;
use crate::demo::ScriptedAssistant;
use crate::saved_list_demo::MemoryLibrary;
use crate::tests::open;

/// 2026-12-02 12:00:00 UTC。地域の時刻との差は 0 に固定する
const NOW: u64 = 1_796_212_800;
const DAY: u64 = 86_400;

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn dir() -> PathBuf {
    PathBuf::from("/tmp/mytool-test/requests")
}

/// 作り物の条件書 3 件。一覧では上から「新しい条件書」「題の無いファイル」「古い条件書」の順に並ぶ
fn three_docs() -> MemoryLibrary {
    let mut library = MemoryLibrary::default();
    library.add(&dir(), at(NOW - 12 * DAY), "# 古い条件書\n\n古いほう\n");
    library.add(&dir(), at(NOW - 10 * DAY), "メモだけで題が無い\n");
    library.add(
        &dir(),
        at(NOW - 8 * DAY),
        "# 今回の条件: 新しい条件書\n\n新しいほう\n",
    );
    library
}

/// 題の無いファイルの名前（保存した日時から付く）
const UNTITLED: &str = "conditions-20261122-120000Z.md";

struct Setup<'a> {
    composer: Entity<Composer>,
    library: Rc<MemoryLibrary>,
    cx: &'a mut VisualTestContext,
    _tmp: tempfile::TempDir,
}

/// 一覧を開いたところまで進める。置き場とゴミ箱は同じ偽物にし、ゴミ箱へ移したものは次に開いた一覧から消える
fn setup(cx: &mut TestAppContext, library: MemoryLibrary) -> Setup<'_> {
    let tmp = tempfile::tempdir().unwrap();
    let (composer, cx) = open(cx, Rc::new(ScriptedAssistant::new(vec![])), tmp.path());
    let library = Rc::new(library);
    composer.update(cx, |c, _| {
        c.set_library(library.clone());
        c.set_trash(library.clone());
        c.set_clock(Rc::new(|| at(NOW)), Rc::new(|_| 0));
    });
    let mut s = Setup {
        composer,
        library,
        cx,
        _tmp: tmp,
    };
    s.keys("cmd-o");
    s
}

impl Setup<'_> {
    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.redraw();
    }

    /// 描き直して、`debug_bounds` が今の画面の場所を返すようにする
    fn redraw(&mut self) {
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn wait(&mut self, millis: u64) {
        self.cx
            .executor()
            .advance_clock(Duration::from_millis(millis));
        self.redraw();
    }

    fn titles(&mut self) -> Vec<String> {
        self.composer
            .read_with(self.cx, |c, _| c.saved_rows())
            .into_iter()
            .map(|row| row.title)
            .collect()
    }

    fn selected(&mut self) -> Option<usize> {
        self.composer
            .read_with(self.cx, |c, _| c.selected_saved_index())
    }

    fn preview(&mut self) -> Option<String> {
        self.composer.read_with(self.cx, |c, _| {
            c.saved_preview().and_then(Result::ok).map(str::to_string)
        })
    }

    /// 画面下の「ゴミ箱に入れました」に添える題。案内が出ていなければ `None`
    fn notice(&mut self) -> Option<String> {
        let title = self
            .composer
            .read_with(self.cx, |c, _| c.trashed_saved_title());
        // 出ているなら描いている。`debug_bounds` は前に描いた場所を残すので、消えたことは Composer の側で見る
        if title.is_some() {
            assert!(self.cx.debug_bounds("saved-trash-notice").is_some());
        }
        title
    }

    fn calls(&self) -> Vec<String> {
        self.library.trash_calls.borrow().clone()
    }
}

fn path(name: &str) -> String {
    dir().join(name).display().to_string()
}

#[gpui::test]
fn cmd_backspace_trashes_the_selected_doc_and_selects_the_next(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.keys("down");
    assert_eq!(s.notice(), None);

    s.keys("cmd-backspace");

    // 2 行目の題の無いファイルが消え、同じ 2 行目に来た「古い条件書」を選んで中身を出す
    assert_eq!(s.titles(), ["新しい条件書", "古い条件書"]);
    assert_eq!(s.selected(), Some(1));
    assert_eq!(s.preview().as_deref(), Some("# 古い条件書\n\n古いほう\n"));
    assert_eq!(s.calls(), [format!("trash {}", path(UNTITLED))]);
    // 案内には、一覧に出していた名前（題の無いファイルはファイル名）を添える
    assert_eq!(s.notice().as_deref(), Some(UNTITLED));
}

#[gpui::test]
fn trashing_the_last_row_selects_the_one_above(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.keys("down down cmd-backspace");

    assert_eq!(s.titles(), ["新しい条件書", UNTITLED]);
    assert_eq!(s.selected(), Some(1));
    assert_eq!(s.notice().as_deref(), Some("古い条件書"));
}

#[gpui::test]
fn cmd_z_puts_the_doc_back_at_its_row(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.keys("down cmd-backspace");
    // 消した後に選びを動かしても、元の 2 行目へ戻って選ばれる
    s.keys("up");
    s.wait(4_900);

    s.keys("cmd-z");

    assert_eq!(s.titles(), ["新しい条件書", UNTITLED, "古い条件書"]);
    assert_eq!(s.selected(), Some(1));
    assert_eq!(s.preview().as_deref(), Some("メモだけで題が無い\n"));
    assert_eq!(s.notice(), None);
    assert_eq!(
        s.calls(),
        [
            format!("trash {}", path(UNTITLED)),
            format!("restore /demo/.Trash/{UNTITLED} -> {}", path(UNTITLED)),
        ]
    );
    // 戻せるのは 1 回だけ。消した時刻から 5 秒を過ぎても、戻したものは消えない
    s.keys("cmd-z");
    s.wait(1_000);
    assert_eq!(s.titles().len(), 3);
    assert_eq!(s.calls().len(), 2);
}

#[gpui::test]
fn the_notice_goes_away_after_five_seconds_and_cmd_z_stops_working(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.keys("cmd-backspace");

    s.wait(4_999);
    assert_eq!(s.notice().as_deref(), Some("新しい条件書"));
    s.wait(1);
    assert_eq!(s.notice(), None);

    s.keys("cmd-z");

    assert_eq!(s.titles(), [UNTITLED, "古い条件書"]);
    assert_eq!(s.calls().len(), 1);
}

#[gpui::test]
fn trashing_again_restarts_the_five_seconds_for_the_newer_doc(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.keys("cmd-backspace");
    s.wait(3_000);
    s.keys("cmd-backspace");

    // 1 件目から 5 秒を過ぎても、2 件目の案内は残る
    s.wait(3_000);
    assert_eq!(s.notice().as_deref(), Some(UNTITLED));
    s.keys("cmd-z");

    // 戻るのは直前の 1 件だけ
    assert_eq!(s.titles(), [UNTITLED, "古い条件書"]);
    assert_eq!(s.selected(), Some(0));
}

#[gpui::test]
fn the_undo_button_in_the_notice_puts_the_doc_back(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.keys("cmd-backspace");

    let button = s.cx.debug_bounds("saved-undo-trash").unwrap();
    s.cx.simulate_click(button.center(), Modifiers::none());
    s.redraw();

    assert_eq!(s.titles(), ["新しい条件書", UNTITLED, "古い条件書"]);
    assert_eq!(s.selected(), Some(0));
    assert_eq!(s.notice(), None);
}

#[gpui::test]
fn trashing_everything_shows_the_empty_guide_and_can_still_undo(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.keys("cmd-backspace cmd-backspace cmd-backspace");

    assert_eq!(s.titles(), Vec::<String>::new());
    assert_eq!(s.selected(), None);
    assert_eq!(s.preview(), None);
    // 空の一覧と同じ案内を出し、キーの説明は戻り方だけにする（開く操作も出さない）
    assert!(s.cx.debug_bounds("saved-empty").is_some());
    assert_eq!(
        s.composer.read_with(s.cx, |c, _| c.saved_hint()),
        "esc で会話に戻る"
    );
    assert_eq!(s.notice().as_deref(), Some("古い条件書"));
    // 空の一覧では ⌘⌫ は何もしない
    s.keys("cmd-backspace");
    assert_eq!(s.calls().len(), 3);

    s.keys("cmd-z");

    assert_eq!(s.titles(), ["古い条件書"]);
    assert_eq!(s.selected(), Some(0));
}

#[gpui::test]
fn a_failure_to_trash_is_shown_and_the_doc_stays(cx: &mut TestAppContext) {
    let mut library = three_docs();
    library.fail_trash = true;
    let mut s = setup(cx, library);

    s.keys("cmd-backspace");

    assert_eq!(s.titles(), ["新しい条件書", UNTITLED, "古い条件書"]);
    assert_eq!(s.selected(), Some(0));
    assert_eq!(s.notice(), None);
    let error = s
        .composer
        .read_with(s.cx, |c, _| c.saved_open_error().map(str::to_string));
    assert_eq!(
        error.as_deref(),
        Some("「ゴミ箱に入れる」に失敗した: ゴミ箱へ移せない")
    );
    assert!(s.cx.debug_bounds("saved-open-error").is_some());
}

#[gpui::test]
fn closing_the_list_forgets_the_trashed_doc(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    s.keys("cmd-backspace escape");
    // 一覧を閉じたあとの ⌘Z は、一覧には届かない
    s.keys("cmd-o");

    // 開き直すと置き場を読み直し、ゴミ箱へ移したものは出ない。案内も出さない
    assert_eq!(s.titles(), [UNTITLED, "古い条件書"]);
    assert_eq!(s.notice(), None);
    s.keys("cmd-z");
    assert_eq!(s.titles(), [UNTITLED, "古い条件書"]);
    assert_eq!(s.calls().len(), 1);
}

#[gpui::test]
fn the_key_hint_mentions_the_trash_and_does_not_overlap(cx: &mut TestAppContext) {
    let mut s = setup(cx, three_docs());
    assert!(
        s.composer
            .read_with(s.cx, |c, _| c.saved_hint())
            .contains("⌘⌫ でゴミ箱へ")
    );
    s.keys("cmd-backspace");

    let hint = s.cx.debug_bounds("saved-hint").unwrap();
    let reveal = s.cx.debug_bounds("saved-reveal").unwrap();
    let notice = s.cx.debug_bounds("saved-trash-notice").unwrap();
    let undo = s.cx.debug_bounds("saved-undo-trash").unwrap();
    let rows = s.cx.debug_bounds("saved-rows").unwrap();
    // キーの説明は右の操作の左で終わり、案内はキーの説明の上・一覧の下に収まる
    assert!(hint.right() <= reveal.left(), "{hint:?} {reveal:?}");
    assert!(notice.bottom() <= hint.top(), "{notice:?} {hint:?}");
    assert!(rows.bottom() <= notice.top(), "{rows:?} {notice:?}");
    assert!(notice.contains(&undo.center()), "{notice:?} {undo:?}");
}
