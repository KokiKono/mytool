//! 設定画面でショートカットを変える操作の状態遷移（[`Editor`]）。描くことと、キーを受け取ることは GPUI の側に任せる。
//!
//! - 欄を押すとキーを待つ状態になる。待っているあいだに押した組み合わせを [`crate::shortcuts::check`] にかけ、
//!   通ればその欄を変えて待つのを終える。通らなければ理由を出し、待ったままにする（すぐに別の組み合わせを試せる）
//! - Esc で取りやめ、⌫ でショートカットを外す
//! - 登録できなかった（他のアプリが使っている）ことは、登録し直すまで欄の下に出したままにする

use crate::Screen;
use crate::shortcuts::{Key, Rejection, Shortcut, Shortcuts, check};

/// キーを待っているあいだに押されたもの。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pressed {
    /// 取りやめ
    Escape,
    /// ショートカットを外す
    Backspace,
    Combo(Shortcut),
    /// ショートカットに使えないキー。中身は押したキーの表記
    Unsupported(String),
}

impl Pressed {
    /// gpui のキーの名前と修飾キーから作る。Esc と ⌫（delete も）は、修飾キーを押していても取りやめ・外すにする
    pub fn from_keystroke(
        key: &str,
        control: bool,
        option: bool,
        shift: bool,
        command: bool,
    ) -> Self {
        match key {
            "escape" => Pressed::Escape,
            "backspace" | "delete" => Pressed::Backspace,
            name => match Key::from_name(name) {
                Some(key) => Pressed::Combo(Shortcut {
                    control,
                    option,
                    shift,
                    command,
                    key,
                }),
                None => Pressed::Unsupported(name.to_string()),
            },
        }
    }
}

/// 操作の結果、画面の側で行うこと。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// キーを待ち始めた。待っているあいだはグローバルショートカットを外す（押した組み合わせを横取りさせない）
    StartedRecording,
    /// 割り当てが変わった。保存して登録し直す
    Changed,
    /// キーを待つのを終えたが、割り当ては変わっていない。外していたショートカットを登録し直す
    Stopped,
    /// まだキーを待っている、または何もしなかった
    Nothing,
}

#[derive(Debug)]
pub struct Editor {
    shortcuts: Shortcuts,
    recording: Option<Screen>,
    rejected: Option<Rejection>,
    /// 登録できなかった画面（[`Screen::WITH_SHORTCUT`] の順）
    failed: [bool; 3],
}

impl Editor {
    pub fn new(shortcuts: Shortcuts) -> Self {
        Self {
            shortcuts,
            recording: None,
            rejected: None,
            failed: [false; 3],
        }
    }

    pub fn shortcuts(&self) -> &Shortcuts {
        &self.shortcuts
    }

    /// キーを待っている欄。
    pub fn recording(&self) -> Option<Screen> {
        self.recording
    }

    /// 待っている欄で、直前に押した組み合わせを受け付けなかった理由。
    pub fn rejected(&self) -> Option<&Rejection> {
        self.rejected.as_ref()
    }

    /// その画面のショートカットを登録できなかったときの知らせ。
    pub fn failure(&self, screen: Screen) -> Option<String> {
        let i = index(screen)?;
        let shortcut = self.shortcuts.get(screen)?;
        self.failed[i].then(|| {
            format!(
                "{} は他のアプリが使っていて登録できませんでした。別の組み合わせにしてください",
                shortcut.label()
            )
        })
    }

    /// 欄を押した。待っている欄を押し直したら取りやめる
    pub fn click(&mut self, screen: Screen) -> Outcome {
        if index(screen).is_none() {
            return Outcome::Nothing;
        }
        if self.recording == Some(screen) {
            return self.cancel();
        }
        let started = self.recording.is_none();
        self.recording = Some(screen);
        self.rejected = None;
        if started {
            Outcome::StartedRecording
        } else {
            Outcome::Nothing
        }
    }

    /// キーを待つのをやめる（Esc・画面を隠した・他のアプリへ移った）
    pub fn cancel(&mut self) -> Outcome {
        self.rejected = None;
        match self.recording.take() {
            Some(_) => Outcome::Stopped,
            None => Outcome::Nothing,
        }
    }

    pub fn press(&mut self, pressed: Pressed) -> Outcome {
        let Some(screen) = self.recording else {
            return Outcome::Nothing;
        };
        let next = match pressed {
            Pressed::Escape => return self.cancel(),
            Pressed::Backspace => None,
            Pressed::Unsupported(key) => {
                self.rejected = Some(Rejection::Unsupported(key_label(&key)));
                return Outcome::Nothing;
            }
            Pressed::Combo(shortcut) => {
                if let Err(rejection) = check(screen, shortcut, &self.shortcuts) {
                    self.rejected = Some(rejection);
                    return Outcome::Nothing;
                }
                Some(shortcut)
            }
        };
        self.recording = None;
        self.rejected = None;
        if self.shortcuts.get(screen) == next {
            return Outcome::Stopped;
        }
        self.shortcuts.set(screen, next);
        Outcome::Changed
    }

    /// 「既定に戻す」。キーを待っていたらそれもやめる
    pub fn reset(&mut self) -> Outcome {
        let was_recording = self.cancel() == Outcome::Stopped;
        let defaults = Shortcuts::default();
        if self.shortcuts != defaults {
            self.shortcuts = defaults;
            Outcome::Changed
        } else if was_recording {
            Outcome::Stopped
        } else {
            Outcome::Nothing
        }
    }

    /// 登録し直した結果を受け取る。`results` に無い画面（ショートカットなし）は、登録できなかった知らせを消す
    pub fn registered(&mut self, results: &[(Screen, Result<(), String>)]) {
        self.failed = [false; 3];
        for (screen, result) in results {
            if let Some(i) = index(*screen) {
                self.failed[i] = result.is_err();
            }
        }
    }
}

fn index(screen: Screen) -> Option<usize> {
    Screen::WITH_SHORTCUT.iter().position(|s| *s == screen)
}

/// 使えないキーの名前を、説明に出す表記にする。gpui の名前（`escape` など）は読みにくいので、知っているものは記号にする
fn key_label(name: &str) -> String {
    match name {
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" => "Page Up".into(),
        "pagedown" => "Page Down".into(),
        other if other.chars().count() == 1 => other.to_uppercase(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests;
