use std::rc::Rc;

use ::launcher::AppSource;
use gpui::{Entity, EntityInputHandler, TestAppContext, VisualTestContext};

use crate::launcher::{self, LauncherView, Notice};
use crate::launcher_demo::{self, FakeApps, FakeOpener};

fn open(
    cx: &mut TestAppContext,
    opener: Rc<FakeOpener>,
) -> (Entity<LauncherView>, &mut VisualTestContext) {
    cx.update(launcher::bind_keys);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let view = LauncherView::new(FakeApps.apps(), opener, cx);
        view.focus_input(window, cx);
        view
    });
    cx.run_until_parked();
    (view, cx)
}

/// その要素を描いたことがあるか。gpui は描くたびに記録を消さないので、一度出たものが消えたことはこれでは確かめられない
fn shows(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn shown(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |v, _| {
        let s = v.state();
        s.hits().iter().map(|h| s.app(h).name.clone()).collect()
    })
}

fn selected(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |v, _| v.state().selected().map(|a| a.name.clone()))
}

fn input_text(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, cx| v.input().read(cx).text().to_string())
}

#[gpui::test]
fn lists_every_app_before_typing(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());

    assert_eq!(shown(&view, cx).len(), FakeApps.apps().len());
    assert_eq!(selected(&view, cx).as_deref(), Some("Calculator"));
    assert!(shows(cx, "hit-0"));
    assert!(!shows(cx, "no-hits"));
}

#[gpui::test]
fn typing_narrows_the_list_and_marks_the_matched_letters(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());

    cx.simulate_input("vsc");

    assert_eq!(shown(&view, cx), ["Vivid Slide Creator"]);
    view.read_with(cx, |v, _| {
        // 「V」「S」「C」の 3 文字を強調する
        assert_eq!(v.state().hits()[0].highlights, [0..1, 6..7, 12..13]);
    });
}

#[gpui::test]
fn arrows_move_the_selection_and_enter_opens_it(cx: &mut TestAppContext) {
    let opener = Rc::new(FakeOpener::default());
    let (view, cx) = open(cx, opener.clone());

    cx.simulate_input("so");
    assert_eq!(
        shown(&view, cx)[..2],
        ["Sound Mixer".to_string(), "Stopwatch".to_string()]
    );
    cx.simulate_keystrokes("down down up");
    assert_eq!(selected(&view, cx).as_deref(), Some("Stopwatch"));

    cx.simulate_keystrokes("enter");

    assert_eq!(opener.opened(), ["Stopwatch"]);
    // Enter は入力欄に改行を入れない
    assert_eq!(input_text(&view, cx), "so");
    // 開いたら閉じる
    assert!(cx.windows().is_empty());
}

#[gpui::test]
fn up_and_down_stop_at_the_ends(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());

    cx.simulate_input("sound");
    cx.simulate_keystrokes("up down down");

    assert_eq!(selected(&view, cx).as_deref(), Some("Sound Mixer"));
}

#[gpui::test]
fn escape_closes_the_window_without_opening_anything(cx: &mut TestAppContext) {
    let opener = Rc::new(FakeOpener::default());
    let (_, cx) = open(cx, opener.clone());

    cx.simulate_keystrokes("escape");

    assert!(cx.windows().is_empty());
    assert!(opener.opened().is_empty());
}

#[gpui::test]
fn shows_that_nothing_matches(cx: &mut TestAppContext) {
    let opener = Rc::new(FakeOpener::default());
    let (view, cx) = open(cx, opener.clone());

    cx.simulate_input("xyz");

    assert!(shown(&view, cx).is_empty());
    assert!(shows(cx, "no-hits"));
    // 候補が無いときの Enter は何もしない
    cx.simulate_keystrokes("enter");
    assert!(opener.opened().is_empty());
    assert_eq!(cx.windows().len(), 1);

    // 消して打ち直せば、また候補が出る
    cx.simulate_keystrokes("backspace backspace backspace");
    assert!(!shown(&view, cx).is_empty());
}

#[gpui::test]
fn keys_used_by_the_ime_are_left_to_it_while_composing(cx: &mut TestAppContext) {
    let opener = Rc::new(FakeOpener::default());
    let (view, cx) = open(cx, opener.clone());
    let input = view.read_with(cx, |v, _| v.input().clone());

    // IME が変換中の文字を置いた状態
    cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "かけい", None, window, cx)
        })
    });
    cx.simulate_keystrokes("down enter escape");

    assert!(opener.opened().is_empty());
    assert_eq!(cx.windows().len(), 1);

    // 確定した後の Enter で開く
    cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_text_in_range(None, "家計", window, cx)
        })
    });
    assert_eq!(selected(&view, cx).as_deref(), Some("家計簿ノート"));
    cx.simulate_keystrokes("enter");
    assert_eq!(opener.opened(), ["家計簿ノート"]);
}

#[gpui::test]
fn failing_to_open_keeps_the_window_and_says_why(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::new(FakeOpener::failing()));

    cx.simulate_input("mail");
    cx.simulate_keystrokes("enter");

    assert_eq!(cx.windows().len(), 1);
    view.read_with(cx, |v, _| {
        assert!(
            matches!(v.notice(), Some(Notice::Failed(m)) if m.contains("「Mail」を開けなかった"))
        );
    });
    assert!(shows(cx, "launcher-notice"));

    // 打ち直したら知らせを消す
    cx.simulate_input("x");
    view.read_with(cx, |v, _| assert_eq!(v.notice(), None));
}

#[gpui::test]
fn clicking_a_row_opens_that_app(cx: &mut TestAppContext) {
    let opener = Rc::new(FakeOpener::default());
    let (_, cx) = open(cx, opener.clone());

    let row = cx.debug_bounds("hit-2").unwrap();
    cx.simulate_click(row.center(), gpui::Modifiers::none());

    assert_eq!(opener.opened(), ["Clock Face"]);
}

#[gpui::test]
fn demo_scenarios_reach_their_screens(cx: &mut TestAppContext) {
    for (name, query, hits, opened) in [
        ("idle", "", FakeApps.apps().len(), None),
        ("filtered", "co", 0, None),
        ("initials", "vsc", 1, None),
        ("no-hits", "xyz", 0, None),
        ("pick", "so", 0, Some("Stopwatch")),
    ] {
        let opener = Rc::new(FakeOpener::default());
        let steps = launcher_demo::scenario(name).unwrap();
        let (view, vcx) = open(cx, opener.clone());
        view.update_in(vcx, |v, window, cx| {
            v.keep_open_after_opening();
            v.run_script(steps, window, cx)
        });
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(10));
        vcx.run_until_parked();

        assert_eq!(input_text(&view, vcx), query, "{name}");
        let names = shown(&view, vcx);
        match name {
            // PR に載せる画面の並び。名前の先頭 → 単語の先頭 → 途中
            "filtered" => assert_eq!(
                names,
                [
                    "Code Studio",
                    "Color Picker",
                    "Comic Reader",
                    "Calculator",
                    "Clock Face",
                    "Music Composer",
                    "Vivid Slide Creator",
                    "Dictionary",
                    "Voice Memo Studio",
                ]
            ),
            "pick" => assert_eq!(
                names,
                [
                    "Sound Mixer",
                    "Stopwatch",
                    "Code Studio",
                    "Voice Memo Studio",
                    "Vivid Slide Creator",
                    "Music Composer",
                ]
            ),
            _ => assert_eq!(names.len(), hits, "{name}"),
        }
        let expected: Vec<String> = opened.into_iter().map(String::from).collect();
        assert_eq!(opener.opened(), expected, "{name}");
        if opened.is_some() {
            view.read_with(vcx, |v, _| {
                assert!(matches!(v.notice(), Some(Notice::Opened(_))));
            });
        }
    }
    assert!(launcher_demo::scenario("unknown").is_none());
}
