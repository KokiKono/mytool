//! 「保存した条件書」の一覧から、選んでいる条件書で HOOTL の回を起動する（⌘R）。
//! 起動できるかの判定・起動・「起動済み」の印の保存は `hootl` にあり、ここは確かめる表示と知らせを描くことだけにする。
//!
//! 起動する前に画面の中で確かめ、Enter で起動、Esc でやめる。設定ファイルにリポジトリの置き場が無いなど
//! 起動できないときは、同じ場所に、何をどこに書けばよいかを出す（Enter か Esc で閉じる）。

use std::time::SystemTime;

use gpui::{
    AnyElement, App, Context, IntoElement, KeyBinding, SharedString, actions, div, prelude::*, px,
    rgb, rgba,
};
use hootl::{Explanation, Launch, Runs, tilde};
use request::saved::{self, Browser};

use super::super::Composer;
use super::row_title;

actions!(saved_list_launch, [ConfirmLaunch, CancelLaunch]);

const CONTEXT: &str = "LaunchDialog";

/// 起動した直後に画面下へ出す知らせ。テストで探すために出す
pub const LAUNCH_NOTICE: &str = "回を起動しました";

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", ConfirmLaunch, Some(CONTEXT)),
        KeyBinding::new("escape", CancelLaunch, Some(CONTEXT)),
    ]);
}

/// 一覧の上に重ねる表示。
pub(super) enum LaunchDialog {
    /// 起動する前に確かめる
    Confirm {
        launch: Launch,
        /// 一覧に出している題
        title: String,
        /// 前に起動した時刻。起動済みの条件書を、もう一度起動しようとしているときに出す
        previous: Option<SystemTime>,
    },
    /// 起動できない理由と、どこに何を書けばよいか
    Blocked(Explanation),
}

/// 起動を確かめる表示に出す文言。テストで画面の中身を確かめるために出す
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchView {
    Confirm {
        /// 「<題> で回を起動しますか」
        question: String,
        /// どこで走らせるか
        place: String,
        /// 走らせるコマンド
        command: String,
        /// 走らせた後のこと
        detail: String,
        /// 前に起動した時刻の知らせ。初めて起動するなら `None`
        previous: Option<String>,
    },
    Blocked(Explanation),
}

impl Composer {
    /// 回の起動と「起動済み」の印を差し替える。本物の起動では設定ファイルとデータの置き場、テストとデモでは偽物を使う
    pub fn set_runs(&mut self, runs: Runs) {
        self.runs = runs;
    }

    /// 選んでいる条件書で回を起動する前に、画面の中で確かめる。起動できないときは、その理由と直し方を出す
    pub fn launch_selected_saved(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = self.saved.as_ref() else {
            return;
        };
        if saved.launch.is_some() {
            return;
        }
        let Some(doc) = saved.browser.as_ref().ok().and_then(Browser::selected) else {
            return;
        };
        let dialog = match self.runs.check(&doc.path) {
            Ok(launch) => LaunchDialog::Confirm {
                previous: self.runs.launched_at(&doc.path),
                title: row_title(doc).0,
                launch,
            },
            Err(blocked) => LaunchDialog::Blocked(blocked.explain(self.runs.home())),
        };
        if let Some(saved) = self.saved.as_mut() {
            saved.launch = Some(dialog);
            saved.open_error = None;
        }
        self.refocus = true;
        cx.notify();
    }

    /// 確かめる表示で Enter。回を起動し、「回を起動しました」と知らせ、行に「起動済み」の印を付ける。
    /// 起動できない理由を出しているときは、閉じるだけにする
    pub fn confirm_launch_saved(&mut self, cx: &mut Context<Self>) {
        let now = (self.now)();
        let Some(saved) = self.saved.as_mut() else {
            return;
        };
        match saved.launch.take() {
            Some(LaunchDialog::Confirm { launch, title, .. }) => {
                match self.runs.launch(&launch, now) {
                    Ok(launched) => {
                        saved.launched = Some(title);
                        saved.open_error = launched.save_error.map(|e| {
                            format!("回は起動したが、「起動済み」の印を保存できなかった: {e}")
                        });
                    }
                    Err(e) => {
                        saved.launched = None;
                        saved.open_error = Some(format!("回を起動できなかった: {e}"));
                    }
                }
            }
            Some(LaunchDialog::Blocked(_)) | None => {}
        }
        self.refocus = true;
        cx.notify();
    }

    /// 確かめる表示で Esc。起動せずに一覧へ戻る
    pub fn cancel_launch_saved(&mut self, cx: &mut Context<Self>) {
        if let Some(saved) = self.saved.as_mut()
            && saved.launch.take().is_some()
        {
            self.refocus = true;
            cx.notify();
        }
    }

    /// 起動を確かめる表示を出しているか
    pub(in crate::composer) fn is_launch_dialog_open(&self) -> bool {
        self.saved.as_ref().is_some_and(|s| s.launch.is_some())
    }

    /// 起動を確かめる表示に出している文言
    pub fn launch_view(&self) -> Option<LaunchView> {
        Some(match self.saved.as_ref()?.launch.as_ref()? {
            LaunchDialog::Confirm {
                launch,
                title,
                previous,
            } => {
                let now = (self.now)();
                let offset = (self.local_offset)(now);
                LaunchView::Confirm {
                    question: format!("「{title}」で回を起動しますか？"),
                    place: format!(
                        "{} で、次を走らせます:",
                        tilde(&launch.repo, self.runs.home())
                    ),
                    command: launch.command_label(),
                    detail: "このアプリと切り離して走らせるので、アプリを閉じても回は止まりません。進み具合と結果は、リポジトリの runs/ に残ります。".into(),
                    previous: previous.map(|at| {
                        format!(
                            "この条件書は {} にも起動しています。起動すると、別の回として並べて走ります。",
                            saved::moment_label(at, now, offset)
                        )
                    }),
                }
            }
            LaunchDialog::Blocked(explanation) => LaunchView::Blocked(explanation.clone()),
        })
    }

    /// 直前に起動した条件書の題。「回を起動しました」の知らせを出しているあいだだけ返す
    pub fn launched_saved_title(&self) -> Option<&str> {
        self.saved.as_ref()?.launched.as_deref()
    }

    /// 一覧の行に出す「起動済み」の印。起動したことの無い条件書は `None`
    pub(super) fn launched_label(&self, doc: &request::saved::SavedDoc) -> Option<String> {
        let at = self.runs.launched_at(&doc.path)?;
        let now = (self.now)();
        Some(format!(
            "起動済み {}",
            saved::moment_label(at, now, (self.local_offset)(now))
        ))
    }

    /// 一覧の上に重ねる、起動を確かめる表示。画面全体を暗くし、裏の一覧と入力欄を押せないようにする
    pub(in crate::composer) fn render_launch_dialog(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = self.launch_view()?;
        let card = div()
            .id("launch-dialog")
            .debug_selector(|| "launch-dialog".into())
            .w(px(560.))
            .max_w_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(0x4a4a4a))
            .bg(rgb(0x262626))
            .shadow_lg();
        let card = match view {
            LaunchView::Confirm {
                question,
                place,
                command,
                detail,
                previous,
            } => card
                .child(
                    div()
                        .debug_selector(|| "launch-question".into())
                        .text_color(rgb(0xffffff))
                        .child(question),
                )
                .child(div().text_color(rgb(0xc8c8c8)).child(place))
                .child(Self::code_block("launch-command", command))
                .child(div().text_color(rgb(0xc8c8c8)).child(detail))
                .children(previous.map(|text| {
                    div()
                        .debug_selector(|| "launch-previous".into())
                        .text_color(rgb(0xe8c56a))
                        .child(text)
                }))
                .child(Self::dialog_footer(
                    "Enter で起動 / esc でやめる",
                    &[
                        ("launch-cancel", "やめる", false),
                        ("launch-ok", "起動する", true),
                    ],
                    cx,
                )),
            LaunchView::Blocked(explanation) => card
                .child(
                    div()
                        .debug_selector(|| "launch-blocked".into())
                        .text_color(rgb(0xffffff))
                        .child(explanation.headline),
                )
                .children(explanation.steps.into_iter().enumerate().map(|(ix, step)| {
                    div()
                        .flex()
                        .flex_row()
                        .child(
                            div()
                                .flex_none()
                                .w(px(28.))
                                .text_color(rgb(0x9fd39a))
                                .child(format!("{}.", ix + 1)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().text_color(rgb(0xc8c8c8)).child(step.text))
                                .children(
                                    step.code
                                        .map(|code| Self::code_block(("launch-code", ix), code)),
                                ),
                        )
                }))
                .child(Self::dialog_footer(
                    "Enter か esc で閉じる",
                    &[("launch-close", "閉じる", true)],
                    cx,
                )),
        };
        Some(
            div()
                .id("launch-backdrop")
                .key_context(CONTEXT)
                .track_focus(&self.launch_focus)
                .on_action(
                    cx.listener(|this, _: &ConfirmLaunch, _, cx| this.confirm_launch_saved(cx)),
                )
                .on_action(
                    cx.listener(|this, _: &CancelLaunch, _, cx| this.cancel_launch_saved(cx)),
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .bg(rgba(0x000000b3))
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .child(card)
                .into_any_element(),
        )
    }

    /// 確かめる表示の下の、キーの説明とボタン。`primary` のボタンは Enter と同じ、ほかは Esc と同じ
    fn dialog_footer(
        hint: &'static str,
        buttons: &[(&'static str, &'static str, bool)],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(rgb(0x8a8a8a))
                    .child(hint),
            )
            .children(buttons.iter().map(|&(id, label, primary)| {
                let on_click: fn(&mut Self, &mut Context<Self>) = if primary {
                    Self::confirm_launch_saved
                } else {
                    Self::cancel_launch_saved
                };
                Self::button(id, label, true, primary, cx, on_click)
            }))
    }

    /// そのまま写せる形で出すもの（パス・コマンド・設定ファイルの中身）。文と分け、等幅の枠に入れる
    fn code_block(id: impl Into<gpui::ElementId>, code: String) -> impl IntoElement {
        let id = id.into();
        let selector = format!("{id}");
        div()
            .id(id)
            .debug_selector(move || selector)
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(0x161616))
            .border_1()
            .border_color(rgb(0x3a3a3a))
            .text_color(rgb(0xe6e6e6))
            .child(SharedString::from(code))
    }

    /// 起動した直後の知らせ。起動した条件書の題と、結果の置き場を並べる
    pub(super) fn render_launch_notice(&self) -> Option<AnyElement> {
        let title = self.launched_saved_title()?.to_string();
        Some(
            div()
                .debug_selector(|| "saved-launch-notice".into())
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(rgb(0x23392a))
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(0xb8e6b3))
                        .child(LAUNCH_NOTICE),
                )
                // 長い題は切り、結果の置き場の案内を押し出さない
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(0xd0d0d0))
                        .child(title),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(rgb(0x9fb8a0))
                        .child("結果はリポジトリの runs/ に残る"),
                )
                .into_any_element(),
        )
    }
}
