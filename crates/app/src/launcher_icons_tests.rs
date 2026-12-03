//! ランチャーの候補の行の左に出すアイコンの、画面のテスト。アイコンは作り物（[`FakeIcons`]、一色の四角）を使う。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ::launcher::AppSource;
use ::launcher::files::DEBOUNCE;
use ::launcher::icons::Icon;
use ::launcher::usage::MemoryUsageStore;
use clipboard_history::FakePasteboard;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::launcher::{self, LauncherView};
use crate::launcher_demo::{self, BROKEN_ICON_APP, FakeApps, FakeFiles, FakeIcons, FakeOpener};

/// 作り物のアプリ・ファイル（すぐ返事をする索引）・アイコンで、ランチャーを開く。`icons` が `None` ならアイコンを出さない
fn open(
    cx: &mut TestAppContext,
    icons: Option<Arc<FakeIcons>>,
) -> (Entity<LauncherView>, &mut VisualTestContext) {
    cx.update(launcher::bind_keys);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let opener = Rc::new(FakeOpener::default());
        let mut view = LauncherView::with_usage(
            FakeApps.apps(),
            opener.clone(),
            Rc::new(FakePasteboard::default()),
            Rc::new(MemoryUsageStore::default()),
            cx,
        );
        view.enable_files(Rc::new(FakeFiles::new(Duration::ZERO)), opener);
        view.set_home(Some(PathBuf::from(launcher_demo::HOME)));
        if let Some(icons) = icons {
            view.enable_icons(icons);
        }
        view.focus_input(window, cx);
        view
    });
    (view, cx)
}

/// 打つのが止まるのを待って、ファイルを引き、届いたアイコンを描くところまで進める
fn settle(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(DEBOUNCE);
    cx.run_until_parked();
}

fn app_path(view: &Entity<LauncherView>, cx: &mut VisualTestContext, name: &str) -> PathBuf {
    view.read_with(cx, |v, _| {
        v.state()
            .apps()
            .iter()
            .find(|a| a.name == name)
            .unwrap_or_else(|| panic!("{name} は作り物の一覧にある"))
            .path
            .clone()
    })
}

fn icon_ready(view: &Entity<LauncherView>, cx: &mut VisualTestContext, path: &Path) -> bool {
    view.read_with(cx, |v, _| matches!(v.icon(path), Icon::Ready(_)))
}

/// `name` のアプリが、何も打っていないときの何行目か
fn app_row(view: &Entity<LauncherView>, cx: &mut VisualTestContext, name: &str) -> usize {
    view.read_with(cx, |v, _| {
        let s = v.state();
        s.hits()
            .iter()
            .position(|h| s.hit_name(h) == name)
            .unwrap_or_else(|| panic!("{name} が候補に無い"))
    })
}

// gpui 0.2.2 の debug_bounds は前のフレームで描いた要素も残すので、「絵が無い」ことは、その窓で一度も絵を描いていない行で確かめる

#[gpui::test]
fn 読めるまでは同じ大きさの空きを出し_読めたら絵を出す(
    cx: &mut TestAppContext,
) {
    // アイコンを出さない状態で開いてから、アイコンを出すようにする。読むのは別のスレッドなので、描き直した時点ではまだ読み終えていない
    let (view, cx) = open(cx, None);
    view.update(cx, |v, cx| {
        v.enable_icons(Arc::new(FakeIcons::default()));
        cx.notify();
    });
    let first = view.read_with(cx, |v, _| {
        let s = v.state();
        s.app(&s.hits()[0]).unwrap().path.clone()
    });
    assert!(!icon_ready(&view, cx, &first), "まだ読んでいない");
    let slot = cx
        .debug_bounds("hit-0-icon")
        .expect("アイコンの場所を空ける");
    assert_eq!(
        (f32::from(slot.size.width), f32::from(slot.size.height)),
        (22., 22.)
    );
    assert!(cx.debug_bounds("hit-0-icon-image").is_none());

    cx.run_until_parked();
    assert!(icon_ready(&view, cx, &first));
    let image = cx
        .debug_bounds("hit-0-icon-image")
        .expect("読めたら絵を出す");
    assert_eq!(image.size, slot.size, "空きと絵は同じ大きさ");
}

#[gpui::test]
fn 打ち直しても_一度読んだアイコンは読み直さない(cx: &mut TestAppContext) {
    let icons = Arc::new(FakeIcons::default());
    let (_view, cx) = open(cx, Some(icons.clone()));
    cx.run_until_parked();
    let after_open = icons.read().len();
    assert!(after_open > 0);

    for _ in 0..2 {
        cx.simulate_input("ノート");
        settle(cx);
        cx.simulate_keystrokes("backspace backspace backspace");
        settle(cx);
    }
    let read = icons.read();
    let unique: HashSet<&PathBuf> = read.iter().collect();
    assert_eq!(unique.len(), read.len(), "同じパスを 2 回読んだ: {read:?}");
    // 「ノート」で出たファイル 6 件のアイコンだけを、新しく読んだ
    assert_eq!(read.len(), after_open + 6);
}

#[gpui::test]
fn ファイルの行にも種類のアイコンを出す(cx: &mut TestAppContext) {
    let icons = Arc::new(FakeIcons::default());
    let (view, cx) = open(cx, Some(icons.clone()));
    cx.simulate_input("見積");
    settle(cx);
    let files: Vec<PathBuf> = view.read_with(cx, |v, _| {
        v.state()
            .file_hits()
            .iter()
            .map(|f| f.path.clone())
            .collect()
    });
    assert!(!files.is_empty());
    for (i, path) in files.iter().enumerate() {
        assert!(icon_ready(&view, cx, path), "{path:?}");
        assert!(
            cx.debug_bounds(format!("file-{i}-icon-image").leak())
                .is_some()
        );
    }
}

#[gpui::test]
fn 読めなかったアイコンは_空きのまま出し_知らせも出さない(
    cx: &mut TestAppContext,
) {
    let icons = Arc::new(FakeIcons::default());
    let (view, cx) = open(cx, Some(icons.clone()));
    cx.run_until_parked();
    let broken = app_path(&view, cx, BROKEN_ICON_APP);
    assert!(matches!(
        view.read_with(cx, |v, _| v.icon(&broken)),
        Icon::Missing
    ));
    let row = app_row(&view, cx, BROKEN_ICON_APP);
    assert!(cx.debug_bounds(format!("hit-{row}-icon").leak()).is_some());
    assert!(
        cx.debug_bounds(format!("hit-{row}-icon-image").leak())
            .is_none()
    );
    // 隣の行は読めている
    assert!(
        cx.debug_bounds(format!("hit-{}-icon-image", row + 1).leak())
            .is_some()
    );
    assert!(view.read_with(cx, |v, _| v.notice().is_none()));

    // 打ち直しても読み直さない
    cx.simulate_input("pocket");
    settle(cx);
    cx.simulate_keystrokes("backspace");
    settle(cx);
    let tries = icons.read().iter().filter(|p| **p == broken).count();
    assert_eq!(tries, 1);
}

#[gpui::test]
fn アイコンの無い行も同じ幅を空け_文字の左端がそろう(
    cx: &mut TestAppContext,
) {
    let (_view, cx) = open(cx, Some(Arc::new(FakeIcons::default())));
    // 「co」はアプリ 9 件とファイル 2 件に一致し、アプリの残りを「ほかのアプリ」の行にまとめる
    cx.simulate_input("co");
    settle(cx);
    let left = |cx: &mut VisualTestContext, selector: &'static str| {
        f32::from(
            cx.debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector} が無い"))
                .origin
                .x,
        )
    };
    let name = left(cx, "hit-0-name");
    assert_eq!(left(cx, "more-apps-text"), name);
    assert_eq!(left(cx, "file-0-name"), name);
    let more = cx.debug_bounds("more-apps-icon").unwrap();
    assert_eq!(f32::from(more.size.width), 22.);
    assert_eq!(left(cx, "more-apps-icon"), left(cx, "hit-0-icon"));

    // 計算式の答えの行も、アプリの行と左端をそろえる（「10-2」はアプリ「Interval Timer 10-2」にも一致する）
    cx.simulate_keystrokes("backspace backspace");
    cx.simulate_input("10-2");
    settle(cx);
    assert_eq!(left(cx, "calc-text"), left(cx, "hit-0-name"));
    assert_eq!(left(cx, "calc-icon"), left(cx, "hit-0-icon"));
}
