use super::*;
use crate::Screen::{Clipboard, Compose, Launcher, Settings};
use crate::shortcuts::Modifier::{Command, Control, Option as Opt};

/// gpui の名前で押したことにする。`mods` は "ctrl"・"alt"・"shift"・"cmd" の組
fn press(editor: &mut Editor, mods: &[&str], key: &str) -> Outcome {
    editor.press(Pressed::from_keystroke(
        key,
        mods.contains(&"ctrl"),
        mods.contains(&"alt"),
        mods.contains(&"shift"),
        mods.contains(&"cmd"),
    ))
}

#[test]
fn clicking_a_field_waits_for_keys_and_the_combination_replaces_it() {
    let mut e = Editor::new(Shortcuts::default());
    assert_eq!(e.click(Launcher), Outcome::StartedRecording);
    assert_eq!(e.recording(), Some(Launcher));

    assert_eq!(press(&mut e, &["ctrl", "alt"], "l"), Outcome::Changed);
    assert_eq!(e.recording(), None);
    assert_eq!(
        e.shortcuts().get(Launcher),
        Some(Shortcut::new(&[Control, Opt], Key::Letter('L')))
    );
}

#[test]
fn escape_cancels_without_changing() {
    let mut e = Editor::new(Shortcuts::default());
    e.click(Compose);
    assert_eq!(press(&mut e, &[], "escape"), Outcome::Stopped);
    assert_eq!(e.recording(), None);
    assert_eq!(*e.shortcuts(), Shortcuts::default());
}

#[test]
fn backspace_removes_the_shortcut() {
    let mut e = Editor::new(Shortcuts::default());
    e.click(Clipboard);
    assert_eq!(press(&mut e, &[], "backspace"), Outcome::Changed);
    assert_eq!(e.shortcuts().get(Clipboard), None);
    // 外した欄で ⌫ を押し直しても変わらない
    e.click(Clipboard);
    assert_eq!(press(&mut e, &[], "backspace"), Outcome::Stopped);
}

#[test]
fn rejected_combination_explains_why_and_keeps_waiting() {
    let mut e = Editor::new(Shortcuts::default());
    e.click(Compose);

    assert_eq!(press(&mut e, &[], "k"), Outcome::Nothing);
    assert_eq!(
        e.rejected().map(Rejection::message).as_deref(),
        Some("K だけでは使えません。⌘ ⌥ ⌃ ⇧ のどれかと一緒に押してください")
    );
    assert_eq!(e.recording(), Some(Compose), "すぐに別の組み合わせを試せる");

    assert_eq!(press(&mut e, &["ctrl", "cmd"], "v"), Outcome::Nothing);
    assert_eq!(
        e.rejected().map(Rejection::message).as_deref(),
        Some("⌃⌘V は「クリップボード履歴」で使っています")
    );
    assert_eq!(
        *e.shortcuts(),
        Shortcuts::default(),
        "受け付けなかったので変えない"
    );

    // 通る組み合わせを押せば、理由は消える
    assert_eq!(press(&mut e, &["ctrl", "cmd"], "k"), Outcome::Changed);
    assert_eq!(e.rejected(), None);
}

#[test]
fn unsupported_keys_are_named_in_the_reason() {
    let mut e = Editor::new(Shortcuts::default());
    e.click(Compose);
    assert_eq!(press(&mut e, &["cmd"], "["), Outcome::Nothing);
    assert_eq!(
        e.rejected(),
        Some(&Rejection::Unsupported("[".into())),
        "記号は配列で位置が違うので使えない"
    );
    press(&mut e, &["cmd"], "home");
    assert_eq!(e.rejected(), Some(&Rejection::Unsupported("Home".into())));
}

#[test]
fn escape_after_a_rejection_clears_the_reason() {
    let mut e = Editor::new(Shortcuts::default());
    e.click(Compose);
    press(&mut e, &[], "k");
    assert_eq!(press(&mut e, &[], "escape"), Outcome::Stopped);
    assert_eq!(e.rejected(), None);
}

#[test]
fn clicking_another_field_moves_the_wait_and_clicking_the_same_one_cancels() {
    let mut e = Editor::new(Shortcuts::default());
    e.click(Compose);
    press(&mut e, &[], "k");
    assert_eq!(
        e.click(Launcher),
        Outcome::Nothing,
        "外したままなので登録し直さない"
    );
    assert_eq!(e.recording(), Some(Launcher));
    assert_eq!(e.rejected(), None);
    assert_eq!(e.click(Launcher), Outcome::Stopped);
    assert_eq!(e.recording(), None);
}

#[test]
fn pressing_the_current_combination_again_just_stops() {
    let mut e = Editor::new(Shortcuts::default());
    e.click(Launcher);
    assert_eq!(press(&mut e, &["alt", "cmd"], "o"), Outcome::Stopped);
}

#[test]
fn keys_outside_recording_are_ignored() {
    let mut e = Editor::new(Shortcuts::default());
    assert_eq!(press(&mut e, &["ctrl"], "l"), Outcome::Nothing);
    assert_eq!(e.cancel(), Outcome::Nothing);
    assert_eq!(e.click(Settings), Outcome::Nothing, "設定画面の欄は無い");
}

#[test]
fn reset_restores_defaults_and_stops_waiting() {
    let mut e = Editor::new(Shortcuts::default());
    assert_eq!(e.reset(), Outcome::Nothing, "既定のままなら何もしない");

    e.click(Clipboard);
    press(&mut e, &[], "backspace");
    e.click(Launcher);
    assert_eq!(e.reset(), Outcome::Changed);
    assert_eq!(*e.shortcuts(), Shortcuts::default());
    assert_eq!(e.recording(), None);

    e.click(Launcher);
    assert_eq!(
        e.reset(),
        Outcome::Stopped,
        "待っていただけなら登録し直すだけ"
    );
}

#[test]
fn registration_failures_show_under_the_field_until_registered_again() {
    let mut e = Editor::new(Shortcuts::default());
    e.registered(&[
        (Compose, Ok(())),
        (Clipboard, Err("他のアプリが使っている".into())),
        (Launcher, Ok(())),
    ]);
    assert_eq!(e.failure(Compose), None);
    assert_eq!(
        e.failure(Clipboard).as_deref(),
        Some("⌃⌘V は他のアプリが使っていて登録できませんでした。別の組み合わせにしてください")
    );

    // 別の組み合わせにして登録できたら消える
    e.click(Clipboard);
    press(&mut e, &["ctrl", "alt", "cmd"], "v");
    e.registered(&[(Compose, Ok(())), (Clipboard, Ok(())), (Launcher, Ok(()))]);
    assert_eq!(e.failure(Clipboard), None);
}

#[test]
fn modifiers_are_kept_with_escape_and_backspace_meaning_cancel_and_remove() {
    assert_eq!(
        Pressed::from_keystroke("escape", false, false, false, true),
        Pressed::Escape
    );
    assert_eq!(
        Pressed::from_keystroke("delete", false, false, false, false),
        Pressed::Backspace
    );
    assert_eq!(
        Pressed::from_keystroke("o", false, true, false, true),
        Pressed::Combo(Shortcut::new(&[Opt, Command], Key::O))
    );
}
