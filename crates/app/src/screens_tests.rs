//! 画面の選び方とデモのウィンドウの置き方（`screens`）のテスト。

use std::time::Duration;

use gpui::{TestAppContext, WindowBounds, WindowKind, px};

use crate::screens::{DemoScreen, demo_window, open_demo, resident_window};

#[test]
fn screen_names_pick_the_demo_screen() {
    assert_eq!(DemoScreen::from_env(None), Some(DemoScreen::Compose));
    assert_eq!(
        DemoScreen::from_env(Some("resident")),
        Some(DemoScreen::Resident)
    );
    assert_eq!(
        DemoScreen::from_env(Some("clipboard")),
        Some(DemoScreen::Clipboard)
    );
    assert_eq!(
        DemoScreen::from_env(Some("launcher")),
        Some(DemoScreen::Launcher)
    );
    assert_eq!(DemoScreen::from_env(Some("unknown")), None);
}

#[gpui::test]
fn demo_windows_stay_off_screen_and_never_take_focus(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let options = demo_window(gpui::size(px(640.), px(480.)), cx);
        assert!(!options.focus, "人の作業中にキー入力を奪わない");
        assert_eq!(options.kind, WindowKind::PopUp);
        let Some(WindowBounds::Windowed(bounds)) = options.window_bounds else {
            panic!("大きさを決めて開く");
        };
        assert!(bounds.origin.x < px(-10_000.), "画面の外に置く");

        let options = resident_window(resident::Screen::Clipboard, None, cx);
        assert!(options.focus);
        assert_eq!(options.kind, WindowKind::Normal);
    });
}

/// デモのどの画面も、台本を流し終えるまで、どの要素にもフォーカスを入れない。
/// フォーカスがあると、パネルがキー入力を受ける窓になったときに人の打った文字が入力欄に入る
#[gpui::test]
fn demo_screens_never_focus_an_input(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    for (screen, name) in [
        (DemoScreen::Compose, "two-turns"),
        (DemoScreen::Resident, "two-turns"),
        (DemoScreen::Clipboard, "restore"),
        (DemoScreen::Launcher, "pick"),
    ] {
        let window = cx.update(|cx| open_demo(screen, name, tmp.path(), cx));
        for _ in 0..80 {
            cx.executor().advance_clock(Duration::from_millis(500));
            cx.run_until_parked();
            let focused = window
                .update(cx, |_, window, cx| window.focused(cx).is_some())
                .unwrap();
            assert!(!focused, "{screen:?} で入力欄にフォーカスが入った");
        }
    }
}
