//! 要望を書いて AI とやり取りし、条件書にする画面。

use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, IntoElement, Render,
    ScrollHandle, SharedString, Task, Window, div, linear_color_stop, linear_gradient, point,
    prelude::*, px, rgb, rgba,
};
use request::display::{self, Line};
use request::{
    Ask, AskError, Conversation, Notice, Received, Reply, Role, restore_input, store::Store,
};

use crate::asker::Asker;
use crate::text_area::{self, TextArea};

/// 起動時に自動で流す操作。スクリーンショット用の画面の状態を作るために使う。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Send(String),
    Draft,
    /// 次の操作まで間を置く。動画で動きを追えるようにするために使う
    Wait(Duration),
    /// 利用者が一覧を上へ戻して読んでいる状態を作る
    ScrollToTop,
    /// 「新しい発言」の札を押したときと同じく、一覧を最後まで送る
    JumpToLatest,
}

/// 会話の背景色。一覧の上端のぼかしもこの色から透明へ変える
const BACKGROUND: u32 = 0x1e1e1e;
/// 本文の行の高さ。空行の高さにも使う
const LINE_HEIGHT: f32 = 19.;

pub struct Composer {
    conversation: Conversation,
    asker: Rc<dyn Asker>,
    store: Box<dyn Store>,
    input: Entity<TextArea>,
    log: ScrollHandle,
    focus_handle: FocusHandle,
    script: VecDeque<Step>,
    /// 返答を待ち始めた時刻。経過秒数を出すのに使う
    waiting_since: Option<Instant>,
    /// 利用者が上へ戻って読んでいるあいだに届いた発言がある
    unread: bool,
    _task: Option<Task<()>>,
    /// 返答待ちのあいだ、経過秒数を描き直すために 1 秒ごとに起こす
    _ticker: Option<Task<()>>,
    _pause: Option<Task<()>>,
}

impl Composer {
    pub fn new(asker: Rc<dyn Asker>, store: Box<dyn Store>, cx: &mut Context<Self>) -> Self {
        Self {
            conversation: Conversation::new(),
            asker,
            store,
            input: cx.new(|cx| TextArea::new("mytool に足したい機能を書く", cx)),
            log: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            script: VecDeque::new(),
            waiting_since: None,
            unread: false,
            _task: None,
            _ticker: None,
            _pause: None,
        }
    }

    /// 会話の一覧のスクロール。テストで利用者のスクロールを再現するために出す
    pub fn log_scroll(&self) -> &ScrollHandle {
        &self.log
    }

    /// 利用者が上へ戻って読んでいるあいだに、新しい発言が届いたか
    pub fn has_unread(&self) -> bool {
        self.unread
    }

    /// 返答待ちの表示に出す文言。待っていなければ `None`
    pub fn waiting_label(&self, cx: &App) -> Option<String> {
        let pending = self.conversation.pending()?;
        let since = self.waiting_since?;
        let elapsed = cx
            .background_executor()
            .now()
            .saturating_duration_since(since);
        Some(display::waiting_label(pending, elapsed))
    }

    /// 一覧の上端をぼかすか。上へはみ出してスクロールした分があるときだけぼかす
    pub fn shows_top_fade(&self) -> bool {
        // gpui の Pixels の比較では -0px が 0px より小さいとされ、スクロールしていなくても真になるので f32 で比べる
        -f32::from(self.log.offset().y) > 0.5
    }

    /// 一覧を最後まで送る。利用者が自分で送った・札を押したときに使う
    pub fn jump_to_latest(&mut self, cx: &mut Context<Self>) {
        self.unread = false;
        self.log.scroll_to_bottom();
        cx.notify();
    }

    /// 今、一覧の最後のあたりを見ているか。最後に描いたときの位置で判断する
    fn is_following(&self) -> bool {
        display::is_following(
            -f32::from(self.log.offset().y),
            f32::from(self.log.max_offset().height),
        )
    }

    pub fn conversation(&self) -> &Conversation {
        &self.conversation
    }

    pub fn input(&self) -> &Entity<TextArea> {
        &self.input
    }

    pub fn focus_input(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.input.focus_handle(cx));
    }

    pub fn run_script(&mut self, steps: Vec<Step>, cx: &mut Context<Self>) {
        self.script = steps.into();
        self.next_step(cx);
    }

    /// 台本を先へ進める。送る・条件書にするは前の返答が届くまで待ち、
    /// それ以外（間を置く・スクロール）は返答待ちのあいだも進める。間を置いているあいだは止まる
    fn next_step(&mut self, cx: &mut Context<Self>) {
        if self._pause.is_some() {
            return;
        }
        let busy = self.conversation.pending().is_some();
        match self.script.front() {
            None => return,
            Some(Step::Send(_) | Step::Draft) if busy => return,
            Some(_) => {}
        }
        match self.script.pop_front() {
            Some(Step::Send(text)) => {
                self.input.update(cx, |input, cx| input.set_text(text, cx));
                self.send(cx);
            }
            Some(Step::Draft) => self.draft(cx),
            Some(Step::Wait(duration)) => {
                self._pause = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(duration).await;
                    let _ = this.update(cx, |this, cx| {
                        this._pause = None;
                        this.next_step(cx);
                    });
                }));
                return;
            }
            Some(Step::ScrollToTop) => {
                self.log.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
            Some(Step::JumpToLatest) => self.jump_to_latest(cx),
            None => return,
        }
        self.next_step(cx);
    }

    pub fn send(&mut self, cx: &mut Context<Self>) {
        if self.input.read(cx).is_composing() {
            return;
        }
        let text = self.input.read(cx).text().to_string();
        if let Ok(ask) = self.conversation.send(&text) {
            self.input
                .update(cx, |input, cx| input.set_text(String::new(), cx));
            self.ask(ask, cx);
        }
    }

    pub fn draft(&mut self, cx: &mut Context<Self>) {
        if let Ok(ask) = self.conversation.request_draft() {
            self.ask(ask, cx);
        }
    }

    fn ask(&mut self, ask: Ask, cx: &mut Context<Self>) {
        let reply = self.asker.ask(ask);
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = reply.await;
            let _ = this.update(cx, |this, cx| this.receive(result, cx));
        }));
        self.waiting_since = Some(cx.background_executor().now());
        self._ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
        // 送ったのは利用者自身なので、読んでいた位置にかかわらず送った発言と待ちの表示を見せる
        self.jump_to_latest(cx);
    }

    fn receive(&mut self, result: Result<Reply, AskError>, cx: &mut Context<Self>) {
        if let Received::Failed { restore } = self.conversation.receive(result, &*self.store) {
            if let Some(sent) = restore {
                self.input.update(cx, |input, cx| {
                    let text = restore_input(sent, input.text());
                    input.set_text(text, cx);
                });
            }
            self.script.clear();
        }
        self.waiting_since = None;
        self._ticker = None;
        // 上へ戻って読んでいる最中なら位置を動かさず、新しい発言があることだけ札で知らせる
        if self.is_following() {
            self.log.scroll_to_bottom();
        } else {
            self.unread = true;
        }
        cx.notify();
        self.next_step(cx);
    }

    fn on_send(&mut self, _: &text_area::Send, _: &mut Window, cx: &mut Context<Self>) {
        self.send(cx);
    }

    /// AI の返答は箇条書きを字下げして並べる。利用者の発言は書いたとおりに出す
    fn render_body(role: Role, text: &str) -> AnyElement {
        if role == Role::User {
            return div()
                .child(SharedString::from(text.to_string()))
                .into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .children(display::lines(text).into_iter().map(|line| {
                match line {
                    Line::Blank => div().h(px(LINE_HEIGHT)),
                    Line::Text(text) => div().child(text.to_string()),
                    Line::Hanging { prefix, body } => div()
                        .flex()
                        .flex_row()
                        .child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .text_color(rgb(0x9fd39a))
                                .child(prefix),
                        )
                        .child(div().flex_1().min_w_0().child(body.to_string())),
                }
            }))
            .into_any_element()
    }

    fn render_message(ix: usize, role: Role, text: &str) -> AnyElement {
        let (label, bg, label_color) = match role {
            Role::User => ("あなた", rgb(0x2a3340), rgb(0x8fb4ff)),
            Role::Assistant => ("AI", rgb(0x262626), rgb(0x9fd39a)),
        };
        div()
            .id(("message", ix))
            .debug_selector(move || format!("message-{ix}"))
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .rounded_md()
            .bg(bg)
            .child(div().text_xs().text_color(label_color).child(label))
            .child(Self::render_body(role, text))
            .into_any_element()
    }

    fn render_notice(notice: &Notice) -> AnyElement {
        let (bg, border, text): (_, _, SharedString) = match notice {
            Notice::Error(message) => (rgb(0x3a1f1f), rgb(0xa34848), message.clone().into()),
            Notice::Saved { path, missing } => {
                let mut text = format!("条件書を保存した: {}", path.display());
                if !missing.is_empty() {
                    text.push_str(&format!("\n足りない見出し: {}", missing.join(" / ")));
                }
                (rgb(0x1f3324), rgb(0x4c9a5c), text.into())
            }
        };
        div()
            .id("notice")
            .debug_selector(|| "notice".into())
            .mx_4()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(text)
            .into_any_element()
    }

    /// 会話の一覧。見出しの下の枠に収め、はみ出した分はこの枠の上端で切る
    fn render_log(
        &self,
        empty: bool,
        messages: Vec<AnyElement>,
        waiting: Option<impl IntoElement>,
        unread: Option<impl IntoElement>,
    ) -> impl IntoElement {
        // 上へスクロールした分があるときだけ、一覧の上端をぼかして見出しの下に続きがあると分かるようにする。
        // 上の 3 割は背景色で塗りつぶし、半分切れた行が見出しの線の真下で読めないようにする
        let fade = self.shows_top_fade().then(|| {
            div()
                .debug_selector(|| "log-fade".into())
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(LINE_HEIGHT * 2.))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(rgb(BACKGROUND), 0.3),
                    linear_color_stop(rgba(BACKGROUND << 8), 1.),
                ))
        });
        let list = div()
            .id("log")
            .debug_selector(|| "log".into())
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.log)
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .when(empty, |log| {
                log.child(div().text_color(rgb(0x7a7a7a)).child(
                    "足したい機能を書いて送ると、AI が質問や指摘を返します。\nやり取りが済んだら「条件書にする」で Markdown に保存します。",
                ))
            })
            .children(messages)
            .children(waiting);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(list)
            .children(fade)
            .children(unread)
    }

    fn button(
        id: &'static str,
        label: &'static str,
        enabled: bool,
        primary: bool,
        cx: &mut Context<Self>,
        on_click: fn(&mut Self, &mut Context<Self>),
    ) -> AnyElement {
        let bg = match (enabled, primary) {
            (false, _) => rgb(0x2b2b2b),
            (true, true) => rgb(0x3d6bff),
            (true, false) => rgb(0x3a3a3a),
        };
        let mut button = div()
            .id(id)
            .px_3()
            .py_1()
            .rounded_md()
            .bg(bg)
            .text_color(if enabled {
                rgb(0xffffff)
            } else {
                rgb(0x6b6b6b)
            })
            .child(label);
        if enabled {
            button = button
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on_click(this, cx)));
        }
        button.into_any_element()
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pending = self.conversation.pending();
        // 札を出したあと、利用者が自分で最後まで送ったら札を下げる
        if self.unread && self.is_following() {
            self.unread = false;
        }
        let messages: Vec<AnyElement> = self
            .conversation
            .messages()
            .iter()
            .enumerate()
            .map(|(ix, m)| Self::render_message(ix, m.role, &m.text))
            .collect();
        let waiting = self.waiting_label(cx).map(|label| {
            div()
                .id("waiting")
                .debug_selector(|| "waiting".into())
                .flex_none()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(rgb(0x4a4a4a))
                .text_color(rgb(0xb0b0b0))
                .child(label)
        });
        let unread = self.unread.then(|| {
            div()
                .absolute()
                .bottom_2()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("unread")
                        .debug_selector(|| "unread".into())
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .shadow_md()
                        .bg(rgb(0x3d6bff))
                        .text_color(rgb(0xffffff))
                        .text_xs()
                        .cursor_pointer()
                        .child("↓ 新しい発言")
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.jump_to_latest(cx)),
                        ),
                )
        });
        let empty = self.conversation.messages().is_empty() && pending.is_none();

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(0xe6e6e6))
            .font_family("Menlo")
            .text_size(px(13.))
            .line_height(px(LINE_HEIGHT))
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_send))
            .child(
                div()
                    .debug_selector(|| "header".into())
                    .flex_none()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(0x333333))
                    .text_color(rgb(0xb0b0b0))
                    .child("要望を条件書にする"),
            )
            .child(self.render_log(empty, messages, waiting, unread))
            .children(self.conversation.notice().map(Self::render_notice))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .h(px(19. * 5. + 16.))
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(0x4a4a4a))
                            .bg(rgb(0x161616))
                            .child(self.input.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(rgb(0x7a7a7a))
                                    .child("Enter で改行 / ⌘Enter で送信"),
                            )
                            .child(Self::button(
                                "draft",
                                "条件書にする",
                                self.conversation.can_draft(),
                                false,
                                cx,
                                Self::draft,
                            ))
                            .child(Self::button(
                                "send",
                                "送信",
                                pending.is_none(),
                                true,
                                cx,
                                Self::send,
                            )),
                    ),
            )
    }
}

impl Focusable for Composer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
