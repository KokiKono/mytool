//! 常駐の「出す・隠す」を、本物のメニューバーとショートカットを使わずに見せるデモ画面（`MYTOOL_SCREEN=resident`）。
//!
//! 本物の起動はアプリを前面に出し、人の作業中のキー入力を奪う。そこで、本物と同じ `resident::Resident` に
//! 台本の出来事を流し、メニューバーと要望入力画面の見え方をこのウィンドウの中に描く。

use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, IntoElement, Render, SharedString, Window, div, prelude::*, px,
    rgb, rgba,
};
use resident::{Action, Event, Resident, Shortcut, Visibility};

use crate::composer::Composer;

/// 台本の 1 手。
#[derive(Clone, Copy, Debug)]
pub enum TourStep {
    /// 入力欄に書きかけの文を置く
    Type(&'static str),
    /// メニューバーのアイコンを押してメニューを開く
    OpenMenu,
    /// 状態遷移に出来事を流す。文字列は画面に出す「何をしたか」
    Event(Event, &'static str),
}

/// 前の手からの待ち時間（ミリ秒）と手。録画は起動の 2 秒ほど後から始まるので、最初の操作まで間を置く。
pub const TOUR: &[(u64, TourStep)] = &[
    (0, TourStep::Type("メニューバーのアイコンを押したときに")),
    (3500, TourStep::Event(Event::Toggle, "⌥⌘Space を押した")),
    (2500, TourStep::OpenMenu),
    (
        1500,
        TourStep::Event(Event::Compose, "メニューの「要望を書く」を選んだ"),
    ),
    (
        2500,
        TourStep::Event(Event::CloseRequested, "ウィンドウの閉じるボタンを押した"),
    ),
    (2500, TourStep::Event(Event::Toggle, "⌥⌘Space を押した")),
    (
        2500,
        TourStep::Event(Event::Activated(false), "他のアプリをクリックした"),
    ),
    (2500, TourStep::Event(Event::Toggle, "⌥⌘Space を押した")),
];

pub struct ResidentDemo {
    composer: Entity<Composer>,
    state: Resident,
    menu_open: bool,
    caption: SharedString,
}

impl ResidentDemo {
    pub fn new(composer: Entity<Composer>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.spawn_in(window, async move |this, cx| {
            for (wait, step) in TOUR {
                cx.background_executor()
                    .timer(Duration::from_millis(*wait))
                    .await;
                let applied = this.update_in(cx, |this, window, cx| this.apply(*step, window, cx));
                if applied.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            composer,
            state: Resident::new(Visibility::Shown { active: true }),
            menu_open: false,
            caption: "起動した → 要望入力画面を前面に出した".into(),
        }
    }

    pub fn composer(&self) -> &Entity<Composer> {
        &self.composer
    }

    pub fn visibility(&self) -> Visibility {
        self.state.visibility()
    }

    pub fn apply(&mut self, step: TourStep, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            TourStep::Type(text) => self.composer.update(cx, |composer, cx| {
                composer
                    .input()
                    .update(cx, |input, cx| input.set_text(text.into(), cx));
            }),
            TourStep::OpenMenu => {
                self.menu_open = true;
                self.caption = "メニューバーの mytool のアイコンを押した → メニューが開いた".into();
            }
            TourStep::Event(event, what) => {
                self.menu_open = false;
                let result = match self.state.handle(event) {
                    Action::Show => {
                        self.composer
                            .update(cx, |composer, cx| composer.focus_input(window, cx));
                        "前面に出して、入力欄にフォーカスを入れた"
                    }
                    Action::Hide => "隠した（アプリは終わらず、メニューバーに残る）",
                    Action::Quit => "終了した",
                    Action::Nothing => "見えたまま、他のアプリの後ろに回った",
                };
                self.caption = format!("{what} → {result}").into();
            }
        }
        cx.notify();
    }

    fn render_menu_bar(&self) -> AnyElement {
        let icon = div()
            .id("tray-icon")
            .px_2()
            .h_full()
            .flex()
            .items_center()
            .when(self.menu_open, |d| d.bg(rgb(0x4a4a4a)).rounded_sm())
            .child(
                div()
                    .px_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(0xe6e6e6))
                    .text_xs()
                    .line_height(px(12.))
                    .child("•••"),
            );
        div()
            .h(px(26.))
            .px_3()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .bg(rgb(0x2c2c2c))
            .border_b_1()
            .border_color(rgb(0x3a3a3a))
            .text_xs()
            .child(
                div()
                    .text_color(rgb(0x8a8a8a))
                    .child("（再現したメニューバー）"),
            )
            .child(div().flex_1())
            .child(icon)
            .child(div().text_color(rgb(0xb0b0b0)).child("12:00"))
            .into_any_element()
    }

    fn render_menu(&self) -> AnyElement {
        // 選びかけの行は青地に白。右のショートカット表記も青地で読めるよう、薄い青にする
        let item = |label: &'static str, shortcut: Option<String>, selected: bool| {
            div()
                .mx_1()
                .px_3()
                .py_1()
                .flex()
                .flex_row()
                .gap_4()
                .rounded_sm()
                .when(selected, |d| d.bg(rgb(0x3d6bff)).text_color(rgb(0xffffff)))
                .child(div().flex_1().child(label))
                .children(shortcut.map(|s| {
                    div()
                        .text_color(if selected {
                            rgb(0xdce4ff)
                        } else {
                            rgb(0x9a9a9a)
                        })
                        .child(s)
                }))
        };
        div()
            .absolute()
            .top(px(26.))
            .right(px(48.))
            .w(px(240.))
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(0x555555))
            .bg(rgb(0x303030))
            .text_size(px(13.))
            .child(item("要望を書く", Some(Shortcut::DEFAULT.label()), true))
            .child(div().mx_3().my_1().h(px(1.)).bg(rgb(0x5a5a5a)))
            .child(item("終了", None, false))
            .into_any_element()
    }

    fn render_status(&self) -> AnyElement {
        let (label, color) = match self.state.visibility() {
            Visibility::Shown { active: true } => ("見えている（前面）", rgb(0x9fd39a)),
            Visibility::Shown { active: false } => {
                ("見えている（他のアプリの後ろ）", rgb(0xe0c36a))
            }
            Visibility::Hidden => ("隠れている", rgb(0xb0b0b0)),
        };
        div()
            .px_4()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .bg(rgb(0x252525))
            .border_b_1()
            .border_color(rgb(0x333333))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(div().text_color(rgb(0x8a8a8a)).child("要望入力画面:"))
                    .child(div().text_color(color).child(label)),
            )
            .child(div().text_color(rgb(0xe6e6e6)).child(self.caption.clone()))
            .into_any_element()
    }
}

impl Render for ResidentDemo {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let body = match self.state.visibility() {
            Visibility::Hidden => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(0x141414))
                .text_color(rgb(0x8a8a8a))
                .child("要望入力画面は隠れている。書きかけの文と会話は残ったまま")
                .into_any_element(),
            Visibility::Shown { active } => div()
                .size_full()
                .relative()
                .child(self.composer.clone())
                .when(!active, |d| {
                    // 他のアプリの後ろに回ったことを、画面を暗くして表す
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .bg(rgba(0x000000a0)),
                    )
                })
                .into_any_element(),
        };
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xe6e6e6))
            .font_family("Menlo")
            .text_size(px(13.))
            .line_height(px(19.))
            .child(self.render_menu_bar())
            .child(self.render_status())
            .child(div().flex_1().min_h_0().child(body))
            .when(self.menu_open, |d| d.child(self.render_menu()))
    }
}
