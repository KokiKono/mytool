//! 設定画面だけを開いたテスト。常駐の配線（保存と登録し直し）は `resident_tests` で見る。

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use resident::Screen::{Clipboard, Compose, Launcher};
use resident::{Key, Modifier, Shortcut, Shortcuts};

use crate::screens::ScreenEvent;
use crate::settings::{self, SettingsEvent, SettingsView, Step};
use crate::settings_demo;

fn open(cx: &mut TestAppContext) -> (Entity<SettingsView>, &mut VisualTestContext) {
    cx.update(settings::bind_keys);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let view = SettingsView::new(Shortcuts::default(), cx);
        view.focus(window);
        view
    });
    cx.run_until_parked();
    (view, cx)
}

/// 画面が送った知らせを、送った順に覚える
type Seen<E> = Rc<RefCell<Vec<E>>>;

/// 画面が送った知らせを覚える。
fn events(
    view: &Entity<SettingsView>,
    cx: &mut VisualTestContext,
) -> (Seen<SettingsEvent>, Seen<ScreenEvent>) {
    let got = Rc::new(RefCell::new(Vec::new()));
    let screen = Rc::new(RefCell::new(Vec::new()));
    let (a, b) = (got.clone(), screen.clone());
    cx.update(|_, cx| {
        cx.subscribe(view, move |_, e: &SettingsEvent, _| a.borrow_mut().push(*e))
            .detach();
        cx.subscribe(view, move |_, e: &ScreenEvent, _| b.borrow_mut().push(*e))
            .detach();
    });
    (got, screen)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} が無い"));
    cx.simulate_click(b.center(), Modifiers::none());
}

#[gpui::test]
fn lists_the_three_shortcuts(cx: &mut TestAppContext) {
    let (_, cx) = open(cx);
    for s in [
        "field-compose",
        "field-clipboard",
        "field-launcher",
        "reset",
    ] {
        assert!(cx.debug_bounds(s).is_some(), "{s}");
    }
    // 欄は上から要望・クリップボード履歴・ランチャーの順
    let y = |cx: &mut VisualTestContext, s| cx.debug_bounds(s).unwrap().origin.y;
    assert!(y(cx, "field-compose") < y(cx, "field-clipboard"));
    assert!(y(cx, "field-clipboard") < y(cx, "field-launcher"));
}

#[gpui::test]
fn clicking_a_field_then_pressing_keys_changes_it(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let (got, _) = events(&view, cx);

    click(cx, "field-launcher");
    assert!(
        cx.debug_bounds("hint-launcher").is_some(),
        "Esc・⌫ の案内を出す"
    );
    cx.simulate_keystrokes("ctrl-alt-l");

    view.read_with(cx, |v, _| {
        assert_eq!(
            v.editor().shortcuts().get(Launcher),
            Some(Shortcut::new(
                &[Modifier::Control, Modifier::Option],
                Key::Letter('L')
            ))
        );
    });
    let mut expected = Shortcuts::default();
    expected.set(
        Launcher,
        Some(Shortcut::new(
            &[Modifier::Control, Modifier::Option],
            Key::Letter('L'),
        )),
    );
    assert_eq!(
        *got.borrow(),
        [
            SettingsEvent::Suspend,
            SettingsEvent::Apply {
                shortcuts: expected,
                save: true
            }
        ]
    );
}

#[gpui::test]
fn rejected_combination_shows_the_reason_under_the_field(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let (got, _) = events(&view, cx);
    click(cx, "field-compose");
    cx.simulate_keystrokes("ctrl-cmd-v");

    assert!(cx.debug_bounds("rejected-compose").is_some());
    view.read_with(cx, |v, _| {
        assert_eq!(
            v.editor().rejected().map(|r| r.message()).as_deref(),
            Some("⌃⌘V は「クリップボード履歴」で使っています")
        );
    });
    assert_eq!(*got.borrow(), [SettingsEvent::Suspend], "登録し直さない");
}

#[gpui::test]
fn escape_cancels_waiting_first_and_closes_only_when_idle(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let (got, screen) = events(&view, cx);
    click(cx, "field-clipboard");
    cx.simulate_keystrokes("escape");
    assert_eq!(
        screen.borrow().len(),
        0,
        "待っているときの Esc は取りやめだけ"
    );
    assert_eq!(
        got.borrow().last(),
        Some(&SettingsEvent::Apply {
            shortcuts: Shortcuts::default(),
            save: false
        })
    );
    cx.simulate_keystrokes("escape");
    assert_eq!(*screen.borrow(), [ScreenEvent::Dismissed]);
}

#[gpui::test]
fn backspace_removes_and_shows_none(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    click(cx, "field-clipboard");
    cx.simulate_keystrokes("backspace");
    view.read_with(cx, |v, _| {
        assert_eq!(v.editor().shortcuts().get(Clipboard), None)
    });
}

#[gpui::test]
fn reset_button_restores_the_defaults(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    click(cx, "field-compose");
    cx.simulate_keystrokes("backspace");
    click(cx, "reset");
    view.read_with(cx, |v, _| {
        assert_eq!(*v.editor().shortcuts(), Shortcuts::default())
    });
}

#[gpui::test]
fn registration_failure_is_shown_under_the_field(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |v, cx| {
        v.registered(
            &[
                (Compose, Ok(())),
                (Clipboard, Err("他のアプリが使っている".into())),
                (Launcher, Ok(())),
            ],
            cx,
        )
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("failure-clipboard").is_some());
    assert!(cx.debug_bounds("failure-compose").is_none());
}

#[gpui::test]
fn demo_scripts_reach_the_states_they_are_named_after(cx: &mut TestAppContext) {
    for name in [
        "list",
        "recording",
        "taken",
        "no-modifier",
        "unsupported",
        "taken-by-other-app",
        "tour",
    ] {
        let steps = settings_demo::scenario(name).unwrap();
        let (view, cx) = open(cx);
        view.update(cx, |v, cx| v.run_script(steps, cx));
        cx.background_executor
            .advance_clock(std::time::Duration::from_secs(60));
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            let e = v.editor();
            match name {
                "list" | "tour" => {
                    assert_eq!(e.recording(), None, "{name}");
                    assert_eq!(*e.shortcuts(), Shortcuts::default(), "{name}");
                }
                "recording" => assert_eq!(e.recording(), Some(Launcher)),
                "taken" | "no-modifier" | "unsupported" => {
                    assert_eq!(e.recording(), Some(Compose), "{name}");
                    assert!(e.rejected().is_some(), "{name}");
                }
                "taken-by-other-app" => assert!(e.failure(Clipboard).is_some()),
                _ => unreachable!(),
            }
        });
    }
    assert_eq!(settings_demo::scenario("unknown"), None);
    let _ = Step::Reset;
}
