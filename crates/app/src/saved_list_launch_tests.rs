//! 「保存した条件書」の一覧で、⌘R で HOOTL の回を起動する操作。
//! 起動できるかの判定と印の保存は `hootl` 側で細かく確かめているので、ここではキーが届くこと、
//! 確かめる表示と知らせが出ること、偽物の起動に「何を起動しようとしたか」が届くことを見る。

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use hootl::host::MemoryHost;
use hootl::marks::{Marks, MemoryLaunchStore};
use hootl::{Launch, Runs};
use request::place::FileOpener;

use crate::composer::{Composer, LAUNCH_NOTICE, LaunchView};
use crate::demo::ScriptedAssistant;
use crate::saved_list_demo::MemoryLibrary;
use crate::tests::open;

/// 2026-12-02 12:00:00 UTC。地域の時刻との差は 0 に固定する
const NOW: u64 = 1_796_212_800;
const DAY: u64 = 86_400;
const HOME: &str = "/tmp/mytool-test/home";
const SETTINGS: &str = "/tmp/mytool-test/home/data/hootl/settings.json";
const REPO: &str = "/tmp/mytool-test/home/src/mytool";

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn dir() -> PathBuf {
    PathBuf::from("/tmp/mytool-test/requests")
}

/// 一覧では上から「新しい条件書」「古い条件書」の順に並ぶ
fn two_docs() -> MemoryLibrary {
    let mut library = MemoryLibrary::default();
    library.add(&dir(), at(NOW - 12 * DAY), "# 古い条件書\n\n古いほう\n");
    library.add(
        &dir(),
        at(NOW - 8 * DAY),
        "# 今回の条件: 新しい条件書\n\n新しいほう\n",
    );
    library
}

const NEWER: &str = "conditions-20261124-120000Z.md";
const OLDER: &str = "conditions-20261120-120000Z.md";

/// 開く操作を覚えるだけの偽物。確かめる表示で押した Enter が、一覧の「開く」に流れていないかを見る
#[derive(Default)]
struct FakeOpener {
    calls: RefCell<Vec<PathBuf>>,
}

impl FileOpener for FakeOpener {
    fn reveal(&self, path: &Path) -> io::Result<()> {
        self.calls.borrow_mut().push(path.to_path_buf());
        Ok(())
    }

    fn open(&self, path: &Path) -> io::Result<()> {
        self.calls.borrow_mut().push(path.to_path_buf());
        Ok(())
    }
}

/// 設定・スクリプト・条件書がそろった偽物の OS。`settings` が `None` なら設定ファイルが無い
fn host(settings: Option<&str>) -> Rc<MemoryHost> {
    let host = Rc::new(MemoryHost::default());
    if let Some(text) = settings {
        host.put(SETTINGS, text);
    }
    host.touch(Path::new(REPO).join("scripts/hootl.sh"));
    host.touch(dir().join(NEWER));
    host.touch(dir().join(OLDER));
    host
}

struct Setup<'a> {
    composer: Entity<Composer>,
    host: Rc<MemoryHost>,
    store: Rc<MemoryLaunchStore>,
    opener: Rc<FakeOpener>,
    cx: &'a mut VisualTestContext,
    _tmp: tempfile::TempDir,
}

/// 一覧を開いたところまで進める
fn setup(cx: &mut TestAppContext, host: Rc<MemoryHost>, marks: Marks) -> Setup<'_> {
    let tmp = tempfile::tempdir().unwrap();
    let (composer, cx) = open(cx, Rc::new(ScriptedAssistant::new(vec![])), tmp.path());
    let store = Rc::new(MemoryLaunchStore::with(marks));
    let opener = Rc::new(FakeOpener::default());
    composer.update(cx, |c, _| {
        c.set_library(Rc::new(two_docs()));
        c.set_opener(opener.clone());
        c.set_clock(Rc::new(|| at(NOW)), Rc::new(|_| 0));
        let (runs, error) = Runs::new(
            SETTINGS.into(),
            Some(HOME.into()),
            host.clone(),
            Box::new(store.clone()),
        );
        assert!(error.is_none());
        c.set_runs(runs);
    });
    let mut s = Setup {
        composer,
        host,
        store,
        opener,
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

    fn redraw(&mut self) {
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn view(&mut self) -> Option<LaunchView> {
        let view = self.composer.read_with(self.cx, |c, _| c.launch_view());
        if view.is_some() {
            assert!(self.cx.debug_bounds("launch-dialog").is_some());
        }
        view
    }

    fn question(&mut self) -> String {
        match self.view() {
            Some(LaunchView::Confirm { question, .. }) => question,
            other => panic!("確かめる表示が出ていない: {other:?}"),
        }
    }

    fn launched_labels(&mut self) -> Vec<Option<String>> {
        self.composer
            .read_with(self.cx, |c, _| c.saved_rows())
            .into_iter()
            .map(|row| row.launched)
            .collect()
    }

    fn notice(&mut self) -> Option<String> {
        let title = self
            .composer
            .read_with(self.cx, |c, _| c.launched_saved_title().map(str::to_string));
        if title.is_some() {
            assert!(self.cx.debug_bounds("saved-launch-notice").is_some());
        }
        title
    }

    fn error(&mut self) -> Option<String> {
        self.composer
            .read_with(self.cx, |c, _| c.saved_open_error().map(str::to_string))
    }

    fn is_list_open(&mut self) -> bool {
        self.composer
            .read_with(self.cx, |c, _| c.is_saved_list_open())
    }

    fn click(&mut self, selector: &'static str) {
        let bounds = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} が描かれていない"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.redraw();
    }
}

const READY: Option<&str> = Some(r#"{ "repo": "~/src/mytool" }"#);

fn launch_of(name: &str) -> Launch {
    Launch {
        repo: REPO.into(),
        script: Path::new(REPO).join("scripts/hootl.sh"),
        conditions: dir().join(name),
        base: "main".into(),
    }
}

#[gpui::test]
fn the_hint_tells_about_cmd_r(cx: &mut TestAppContext) {
    let s = setup(cx, host(READY), Marks::default());
    let hint = s.composer.read_with(s.cx, |c, _| c.saved_hint());
    assert!(hint.contains("⌘R で回を起動"), "{hint}");
}

#[gpui::test]
fn cmd_r_asks_before_launching_and_enter_launches(cx: &mut TestAppContext) {
    let mut s = setup(cx, host(READY), Marks::default());
    s.keys("down");

    s.keys("cmd-r");

    assert_eq!(s.question(), "「古い条件書」で回を起動しますか？");
    match s.view() {
        Some(LaunchView::Confirm {
            place,
            command,
            previous,
            ..
        }) => {
            assert_eq!(place, "~/src/mytool で、次を走らせます:");
            assert_eq!(command, format!("scripts/hootl.sh {OLDER} main"));
            assert_eq!(previous, None);
        }
        other => panic!("{other:?}"),
    }
    // 確かめているあいだは起動しない
    assert!(s.host.spawned().is_empty());

    s.keys("enter");

    assert_eq!(s.view(), None);
    assert_eq!(s.host.spawned(), vec![launch_of(OLDER)]);
    assert_eq!(s.notice().as_deref(), Some("古い条件書"));
    assert_eq!(
        s.launched_labels(),
        [None, Some("起動済み 今日 12:00".to_string())]
    );
    assert_eq!(s.store.saved().get(&dir().join(OLDER)), Some(at(NOW)));
    // Enter は確かめる表示で受け、一覧の「開く」には流れない
    assert!(s.opener.calls.borrow().is_empty());
    assert!(s.is_list_open());
    assert!(LAUNCH_NOTICE.contains("回を起動しました"));
}

#[gpui::test]
fn esc_cancels_without_launching_and_keeps_the_list(cx: &mut TestAppContext) {
    let mut s = setup(cx, host(READY), Marks::default());
    s.keys("cmd-r");
    assert_eq!(s.question(), "「新しい条件書」で回を起動しますか？");

    s.keys("escape");

    assert_eq!(s.view(), None);
    assert!(s.host.spawned().is_empty());
    assert_eq!(s.notice(), None);
    assert_eq!(s.launched_labels(), [None, None]);
    // Esc は確かめる表示だけを閉じ、一覧は開いたまま。もう一度押すと一覧を閉じる
    assert!(s.is_list_open());
    s.keys("escape");
    assert!(!s.is_list_open());
}

#[gpui::test]
fn keys_for_the_list_do_nothing_while_asking(cx: &mut TestAppContext) {
    let mut s = setup(cx, host(READY), Marks::default());
    s.keys("cmd-r");

    // 確かめているあいだに、裏の一覧の選びを動かしたり、ゴミ箱へ移したり、閉じたりしない
    s.keys("down cmd-backspace cmd-o cmd-n");

    assert!(s.is_list_open());
    assert_eq!(s.question(), "「新しい条件書」で回を起動しますか？");
    let selected = s.composer.read_with(s.cx, |c, _| c.selected_saved_index());
    assert_eq!(selected, Some(0));
    assert_eq!(s.composer.read_with(s.cx, |c, _| c.saved_rows().len()), 2);
}

#[gpui::test]
fn the_buttons_launch_and_cancel(cx: &mut TestAppContext) {
    let mut s = setup(cx, host(READY), Marks::default());
    s.click("saved-launch");
    s.click("launch-cancel");
    assert_eq!(s.view(), None);
    assert!(s.host.spawned().is_empty());

    s.click("saved-launch");
    s.click("launch-ok");
    assert_eq!(s.host.spawned(), vec![launch_of(NEWER)]);
    assert_eq!(s.notice().as_deref(), Some("新しい条件書"));
}

#[gpui::test]
fn without_settings_it_says_what_to_write_where(cx: &mut TestAppContext) {
    let mut s = setup(cx, host(None), Marks::default());

    s.keys("cmd-r");

    let Some(LaunchView::Blocked(explanation)) = s.view() else {
        panic!("起動できない理由が出ていない");
    };
    assert_eq!(
        explanation.headline,
        "回を起動する前に、リポジトリの置き場を設定してください。"
    );
    // どこに（設定ファイルの場所をホームから）、何を（repo の書き方）
    assert_eq!(
        explanation.steps[0].code.as_deref(),
        Some("~/data/hootl/settings.json")
    );
    assert_eq!(
        explanation.steps[1].code.as_deref(),
        Some(r#"{ "repo": "~/src/mytool" }"#)
    );
    assert!(s.cx.debug_bounds("launch-code-1").is_some());

    // Enter で閉じるだけで、起動しない
    s.keys("enter");
    assert_eq!(s.view(), None);
    assert!(s.host.spawned().is_empty());
    assert!(s.opener.calls.borrow().is_empty());
    assert_eq!(s.notice(), None);

    // 設定を書いたら、アプリを起動し直さずに起動できる
    s.host.put(SETTINGS, r#"{ "repo": "~/src/mytool" }"#);
    s.keys("cmd-r enter");
    assert_eq!(s.host.spawned(), vec![launch_of(NEWER)]);
}

#[gpui::test]
fn a_repo_without_the_script_is_reported(cx: &mut TestAppContext) {
    let host = host(READY);
    host.remove(&Path::new(REPO).join("scripts/hootl.sh"));
    let mut s = setup(cx, host, Marks::default());
    s.keys("cmd-r");
    let Some(LaunchView::Blocked(explanation)) = s.view() else {
        panic!("起動できない理由が出ていない");
    };
    assert_eq!(
        explanation.headline,
        "リポジトリの置き場に scripts/hootl.sh がありません。"
    );
    assert_eq!(explanation.steps[0].code.as_deref(), Some("~/src/mytool"));
    s.keys("escape enter");
    assert!(s.host.spawned().is_empty());
}

#[gpui::test]
fn marks_saved_before_show_on_the_rows(cx: &mut TestAppContext) {
    let mut marks = Marks::default();
    marks.record(&dir().join(NEWER), at(NOW - 3 * DAY + 3600));
    let mut s = setup(cx, host(READY), marks);

    assert_eq!(
        s.launched_labels(),
        [Some("起動済み 11 月 29 日 13:00".to_string()), None]
    );
    assert!(s.cx.debug_bounds("saved-launched-0").is_some());

    // 起動済みの条件書をもう一度起動しようとすると、前に起動した時刻を添える
    s.keys("cmd-r");
    match s.view() {
        Some(LaunchView::Confirm { previous, .. }) => assert_eq!(
            previous.as_deref(),
            Some(
                "この条件書は 11 月 29 日 13:00 にも起動しています。起動すると、別の回として並べて走ります。"
            )
        ),
        other => panic!("{other:?}"),
    }
    s.keys("enter");
    assert_eq!(
        s.launched_labels(),
        [Some("起動済み 今日 12:00".to_string()), None]
    );
}

#[gpui::test]
fn a_failed_launch_is_reported_and_leaves_no_mark(cx: &mut TestAppContext) {
    let host = host(READY);
    host.fail_spawn(true);
    let mut s = setup(cx, host, Marks::default());

    s.keys("cmd-r enter");

    assert_eq!(
        s.error().as_deref(),
        Some("回を起動できなかった: 起動できない")
    );
    assert_eq!(s.notice(), None);
    assert_eq!(s.launched_labels(), [None, None]);
    assert_eq!(s.store.saves(), 0);
}

#[gpui::test]
fn the_notice_goes_away_when_another_row_is_selected(cx: &mut TestAppContext) {
    let mut s = setup(cx, host(READY), Marks::default());
    s.keys("cmd-r enter");
    assert_eq!(s.notice().as_deref(), Some("新しい条件書"));

    s.keys("down");

    assert_eq!(s.notice(), None);
    // 印は行に残る
    assert_eq!(
        s.launched_labels(),
        [Some("起動済み 今日 12:00".to_string()), None]
    );
}
