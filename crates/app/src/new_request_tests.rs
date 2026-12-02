//! 要望入力画面の「新しい要望」（⌘N）。確かめるかどうかと返答の捨て方の規則は
//! `request` の `Conversation` 側で確かめているので、ここでは画面の操作から規則に届くことを見る。

use std::rc::Rc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use request::{AskError, Notice, Pending, Reply};

use crate::composer::Composer;
use crate::demo::{Behavior, ScriptedAssistant};
use crate::tests::{GatedAsker, input_text, open};

const DOC: &str = "# 今回の条件: x\n\n## ゴール\n\n## 受け入れ基準\n\n## やらないこと\n\n## 上限\n";

fn reply(text: &str, session: &str) -> Result<Reply, AskError> {
    Ok(Reply {
        text: text.into(),
        session_id: session.into(),
    })
}

fn send(text: &str, cx: &mut VisualTestContext) {
    cx.simulate_input(text);
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} が描かれていない"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn confirming(composer: &Entity<Composer>, cx: &mut VisualTestContext) -> bool {
    composer.read_with(cx, |c, _| c.is_confirming_new_request())
}

fn message_count(composer: &Entity<Composer>, cx: &mut VisualTestContext) -> usize {
    composer.read_with(cx, |c, _| c.conversation().messages().len())
}

/// 入力欄にフォーカスがあることを、打った文字が入力欄に入るかで確かめる
fn assert_input_focused(composer: &Entity<Composer>, cx: &mut VisualTestContext) {
    let before = input_text(composer, cx);
    cx.simulate_input("z");
    assert_eq!(input_text(composer, cx), format!("{before}z"));
}

#[gpui::test]
fn the_header_has_a_new_request_button_to_the_right_of_the_title(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (_, cx) = open(cx, Rc::new(ScriptedAssistant::new(vec![])), tmp.path());

    let header = cx.debug_bounds("header").unwrap();
    let button = cx.debug_bounds("new-request").unwrap();
    assert!(header.contains(&button.center()), "{header:?} {button:?}");
    // 見出しの右端に寄せている
    assert!(button.left() > header.center().x, "{header:?} {button:?}");
}

#[gpui::test]
fn an_empty_conversation_is_cleared_at_once_and_the_draft_text_goes(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (composer, cx) = open(cx, Rc::new(ScriptedAssistant::new(vec![])), tmp.path());

    cx.simulate_input("書きかけ");
    cx.simulate_keystrokes("cmd-n");
    cx.run_until_parked();

    assert!(!confirming(&composer, cx));
    assert_eq!(input_text(&composer, cx), "");
    assert_input_focused(&composer, cx);
}

#[gpui::test]
fn an_unsaved_conversation_asks_first_and_back_keeps_everything(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Rc::new(ScriptedAssistant::new(vec![Behavior::Reply("質問")]));
    let (composer, cx) = open(cx, fake, tmp.path());
    send("要望", cx);
    cx.simulate_input("書きかけ");

    click("new-request", cx);

    assert!(confirming(&composer, cx));
    assert!(cx.debug_bounds("confirm").is_some());
    // 確かめているあいだに打った文字は、裏の入力欄に入らない
    cx.simulate_input("x");
    assert_eq!(input_text(&composer, cx), "書きかけ");

    click("confirm-cancel", cx);

    assert!(!confirming(&composer, cx));
    assert_eq!(message_count(&composer, cx), 2);
    assert_eq!(input_text(&composer, cx), "書きかけ");
    assert_input_focused(&composer, cx);
}

#[gpui::test]
fn escape_goes_back_from_the_confirmation(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Rc::new(ScriptedAssistant::new(vec![Behavior::Reply("質問")]));
    let (composer, cx) = open(cx, fake, tmp.path());
    send("要望", cx);

    cx.simulate_keystrokes("cmd-n");
    assert!(confirming(&composer, cx));
    // もう一度 ⌘N を押しても、確かめずに片付けはしない
    cx.simulate_keystrokes("cmd-n");
    assert!(confirming(&composer, cx));
    assert_eq!(message_count(&composer, cx), 2);

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    assert!(!confirming(&composer, cx));
    assert_eq!(message_count(&composer, cx), 2);
    assert_input_focused(&composer, cx);
}

#[gpui::test]
fn clearing_forgets_the_conversation_and_starts_a_new_session(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let gated = Rc::new(GatedAsker::default());
    let (composer, cx) = open(cx, gated.clone(), tmp.path());
    send("要望", cx);
    gated.respond(reply("質問", "s-1"));
    cx.run_until_parked();
    cx.simulate_input("書きかけ");

    cx.simulate_keystrokes("cmd-n");
    click("confirm-clear", cx);

    assert!(!confirming(&composer, cx));
    assert_eq!(message_count(&composer, cx), 0);
    assert_eq!(input_text(&composer, cx), "");
    composer.read_with(cx, |c, _| {
        assert_eq!(c.conversation().session_id(), None);
        assert_eq!(c.conversation().notice(), None);
    });
    assert_input_focused(&composer, cx);

    // 次に送ると、前のセッションを続けずに新しく始める
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
    let asked = gated.asked();
    assert_eq!(asked.last().unwrap().prompt, "z");
    assert_eq!(asked.last().unwrap().resume, None);
}

#[gpui::test]
fn after_saving_it_clears_without_asking_and_the_notice_goes(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Rc::new(ScriptedAssistant::new(vec![
        Behavior::Reply("質問"),
        Behavior::Reply(DOC),
    ]));
    let (composer, cx) = open(cx, fake, tmp.path());
    send("要望", cx);
    composer.update(cx, |c, cx| c.draft(cx));
    cx.run_until_parked();
    composer.read_with(cx, |c, _| {
        assert!(matches!(
            c.conversation().notice(),
            Some(Notice::Saved { .. })
        ));
    });

    cx.simulate_keystrokes("cmd-n");
    cx.run_until_parked();

    assert!(!confirming(&composer, cx));
    assert_eq!(message_count(&composer, cx), 0);
    composer.read_with(cx, |c, _| {
        assert_eq!(c.conversation().notice(), None);
        assert_eq!(c.saved_path(), None);
    });
    assert_input_focused(&composer, cx);
}

#[gpui::test]
fn a_reply_that_comes_after_clearing_is_thrown_away(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let gated = Rc::new(GatedAsker::default());
    let (composer, cx) = open(cx, gated.clone(), tmp.path());
    send("要望", cx);
    composer.read_with(cx, |c, _| {
        assert_eq!(c.conversation().pending(), Some(Pending::Reply));
    });

    cx.simulate_keystrokes("cmd-n");
    click("confirm-clear", cx);
    composer.read_with(cx, |c, cx| {
        assert_eq!(c.conversation().pending(), None);
        assert_eq!(c.waiting_label(cx), None);
    });

    gated.respond(reply("前の会話への返答", "s-old"));
    cx.run_until_parked();

    assert_eq!(message_count(&composer, cx), 0);
    composer.read_with(cx, |c, _| {
        assert_eq!(c.conversation().session_id(), None);
        assert!(!c.has_unread());
    });
    // 送信もできる状態のまま
    send("新しい要望", cx);
    assert_eq!(gated.asked().last().unwrap().resume, None);
}

#[gpui::test]
fn a_failure_that_comes_after_clearing_does_not_put_the_old_text_back(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let gated = Rc::new(GatedAsker::default());
    let (composer, cx) = open(cx, gated.clone(), tmp.path());
    send("前の要望", cx);

    cx.simulate_keystrokes("cmd-n");
    click("confirm-clear", cx);
    gated.respond(Err(AskError::Failed("x".into())));
    cx.run_until_parked();

    assert_eq!(input_text(&composer, cx), "");
    composer.read_with(cx, |c, _| assert_eq!(c.conversation().notice(), None));
}
