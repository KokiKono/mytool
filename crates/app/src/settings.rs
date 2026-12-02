//! ショートカットを変える設定画面。何を受け付けるかは `resident::settings::Editor` が決め、ここは描くこととキーの受け取りだけにする。
//!
//! 変えた結果の保存と登録し直しは、この画面からの知らせ（[`SettingsEvent`]）を受けた常駐の側（`crate::resident`）が行う。
//! 画面は OS に触らないので、テストとデモでは知らせを受けずにそのまま動かせる。

use std::time::Duration;

use gpui::{
    AnyElement, App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyBinding, KeyDownEvent, Keystroke, Modifiers, ModifiersChangedEvent, Render,
    Rgba, SharedString, Task, Window, actions, div, prelude::*, px, rgb,
};
use resident::settings::{Editor, Outcome, Pressed};
use resident::{Screen, Shortcuts};

use crate::screens::ScreenEvent;

actions!(settings, [OpenSettings]);

const CONTEXT: &str = "Settings";

/// ⌘, で設定画面を開く。mytool のどの画面が前面にあっても効くよう、文脈を付けずに割り当てる
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("cmd-,", OpenSettings, None)]);
}

/// 常駐の側へ送る知らせ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsEvent {
    /// キーを待ち始めた。押した組み合わせを横取りしないよう、グローバルショートカットを全部外す
    Suspend,
    /// 割り当てを登録し直す。`save` なら変わったので保存もする
    Apply { shortcuts: Shortcuts, save: bool },
}

/// デモで流す操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Wait(Duration),
    /// その画面の欄を押す
    Click(Screen),
    /// 修飾キーを押さえる（gpui のキーの書き方。例: "ctrl-alt"）。空なら離す
    Hold(&'static str),
    /// キーを押す（gpui のキーの書き方。例: "ctrl-alt-l"）
    Press(&'static str),
    Reset,
    /// 登録し直したら、その画面のショートカットを他のアプリが使っていて登録できなかったことにする
    TakenByOtherApp(Screen),
}

pub struct SettingsView {
    editor: Editor,
    focus_handle: FocusHandle,
    /// キーを待っているあいだに押さえている修飾キー。欄に「⌃⌥…」と出して、押せていることを見せる
    held: Modifiers,
    _script: Option<Task<()>>,
}

impl SettingsView {
    pub fn new(shortcuts: Shortcuts, cx: &mut Context<Self>) -> Self {
        Self {
            editor: Editor::new(shortcuts),
            focus_handle: cx.focus_handle(),
            held: Modifiers::default(),
            _script: None,
        }
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    pub fn focus(&self, window: &mut Window) {
        window.focus(&self.focus_handle);
    }

    pub fn click(&mut self, screen: Screen, cx: &mut Context<Self>) {
        let outcome = self.editor.click(screen);
        self.held = Modifiers::default();
        self.after(outcome, cx);
    }

    pub fn press(&mut self, pressed: Pressed, cx: &mut Context<Self>) {
        let outcome = self.editor.press(pressed);
        self.after(outcome, cx);
    }

    pub fn reset(&mut self, cx: &mut Context<Self>) {
        let outcome = self.editor.reset();
        self.after(outcome, cx);
    }

    /// キーを待つのをやめる。画面を隠した・他のアプリへ移ったときに常駐の側から呼ぶ
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        let outcome = self.editor.cancel();
        self.after(outcome, cx);
    }

    /// 登録し直した結果。登録できなかった欄に知らせを出す
    pub fn registered(&mut self, results: &[(Screen, Result<(), String>)], cx: &mut Context<Self>) {
        self.editor.registered(results);
        cx.notify();
    }

    fn after(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        let shortcuts = *self.editor.shortcuts();
        match outcome {
            Outcome::StartedRecording => cx.emit(SettingsEvent::Suspend),
            Outcome::Changed => cx.emit(SettingsEvent::Apply {
                shortcuts,
                save: true,
            }),
            Outcome::Stopped => cx.emit(SettingsEvent::Apply {
                shortcuts,
                save: false,
            }),
            Outcome::Nothing => {}
        }
        if self.editor.recording().is_none() {
            self.held = Modifiers::default();
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if self.editor.recording().is_none() {
            if k.key == "escape" && !k.modifiers.modified() {
                cx.emit(ScreenEvent::Dismissed);
                cx.stop_propagation();
            }
            return;
        }
        cx.stop_propagation();
        if event.is_held {
            return;
        }
        self.press(pressed(k), cx);
    }

    fn modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor.recording().is_some() {
            self.held = event.modifiers;
            cx.notify();
        }
    }

    /// ⌘, は「設定…」に割り当ててあり、キーの知らせより先に動きになる。待っているときは、押したキーとして扱う
    fn open_settings(&mut self, _: &OpenSettings, _: &mut Window, cx: &mut Context<Self>) {
        if self.editor.recording().is_some() {
            self.press(pressed(&Keystroke::parse("cmd-,").unwrap()), cx);
        } else {
            cx.propagate();
        }
    }

    /// デモの台本を流す。
    pub fn run_script(&mut self, steps: Vec<Step>, cx: &mut Context<Self>) {
        self._script = Some(cx.spawn(async move |this, cx| {
            for step in steps {
                let pause = match step {
                    Step::Wait(d) => d,
                    _ => Duration::from_millis(900),
                };
                if this.update(cx, |this, cx| this.apply(step, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(pause).await;
            }
        }));
    }

    fn apply(&mut self, step: Step, cx: &mut Context<Self>) {
        match step {
            Step::Wait(_) => {}
            Step::Click(screen) => self.click(screen, cx),
            Step::Hold(mods) => {
                self.held = if mods.is_empty() {
                    Modifiers::default()
                } else {
                    // 「ctrl-alt-」の形にすると、修飾キーだけの組として読める
                    Keystroke::parse(&format!("{mods}-a"))
                        .map(|k| k.modifiers)
                        .unwrap_or_default()
                };
                cx.notify();
            }
            Step::Press(keys) => {
                let k = Keystroke::parse(keys).expect("台本のキーの書き方が違う");
                self.press(pressed(&k), cx);
            }
            Step::Reset => self.reset(cx),
            Step::TakenByOtherApp(taken) => {
                let results: Vec<_> = self
                    .editor
                    .shortcuts()
                    .bindings()
                    .into_iter()
                    .map(|(screen, _)| {
                        let result = if screen == taken {
                            Err("他のアプリが使っている".to_string())
                        } else {
                            Ok(())
                        };
                        (screen, result)
                    })
                    .collect();
                self.registered(&results, cx);
            }
        }
    }

    fn render_row(&self, screen: Screen, cx: &mut Context<Self>) -> AnyElement {
        let name = screen.file_name();
        let recording = self.editor.recording() == Some(screen);
        let failure = self.editor.failure(screen);
        let shortcut = self.editor.shortcuts().get(screen);
        let (text, color): (SharedString, Rgba) = if recording {
            let held = held_label(self.held);
            if held.is_empty() {
                ("キーを押してください".into(), rgb(0x9cc4ff))
            } else {
                (format!("{held}…").into(), rgb(0xe6e6e6))
            }
        } else {
            match shortcut {
                Some(s) => (s.label().into(), rgb(0xe6e6e6)),
                None => ("なし".into(), rgb(0x8a8a8a)),
            }
        };
        let border = if recording {
            rgb(0x4a8fe7)
        } else if failure.is_some() {
            rgb(0xc98a3a)
        } else {
            rgb(0x444444)
        };
        let field = div()
            .id(SharedString::from(format!("field-{name}")))
            .debug_selector(move || format!("field-{name}"))
            .w(px(220.))
            .h(px(34.))
            .px_3()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(if recording {
                rgb(0x1d2a3d)
            } else {
                rgb(0x161616)
            })
            .when(!recording, |f| f.hover(|s| s.bg(rgb(0x262626))))
            .cursor_pointer()
            .text_color(color)
            .font_weight(if recording {
                FontWeight::NORMAL
            } else {
                FontWeight::BOLD
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.focus_handle.focus(window);
                this.click(screen, cx);
            }))
            .child(text);

        // 欄の下の 1 行。受け付けなかった理由 > 登録できなかった知らせ > キーを待っているときの案内
        let note: Option<(SharedString, Rgba, &'static str)> = if recording {
            match self.editor.rejected() {
                Some(r) => Some((r.message().into(), rgb(0xff8a80), "rejected")),
                None => Some((
                    "Esc で取りやめ・⌫ でショートカットを外す".into(),
                    rgb(0x8a8a8a),
                    "hint",
                )),
            }
        } else {
            failure.map(|f| (f.into(), rgb(0xf0b060), "failure"))
        };

        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_4()
                    .child(div().flex_1().child(screen.label()))
                    .child(field),
            )
            .child(
                div()
                    .min_h(px(18.))
                    .text_xs()
                    .line_height(px(16.))
                    .children(note.map(|(text, color, kind)| {
                        div()
                            .debug_selector(move || format!("{kind}-{name}"))
                            .text_color(color)
                            .child(text)
                    })),
            )
            .into_any_element()
    }
}

/// gpui のキーの知らせを、押したものにする。
fn pressed(k: &Keystroke) -> Pressed {
    let m = k.modifiers;
    Pressed::from_keystroke(&k.key, m.control, m.alt, m.shift, m.platform)
}

/// 押さえている修飾キーの表記（⌃⌥⇧⌘ の順）。
fn held_label(m: Modifiers) -> String {
    [
        (m.control, "⌃"),
        (m.alt, "⌥"),
        (m.shift, "⇧"),
        (m.platform, "⌘"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, mark)| mark)
    .collect()
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<AnyElement> = Screen::WITH_SHORTCUT
            .into_iter()
            .map(|s| self.render_row(s, cx))
            .collect();
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .on_action(cx.listener(Self::open_settings))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xe6e6e6))
            .text_size(px(14.))
            .line_height(px(20.))
            .child(
                div()
                    .px_5()
                    .pt_4()
                    .pb_3()
                    .border_b_1()
                    .border_color(rgb(0x333333))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child("ショートカット"),
                    )
                    .child(div().text_xs().text_color(rgb(0x9a9a9a)).child(
                        "他のアプリを使っているときも、このキーで各画面を出し入れできます。欄を押してから、新しい組み合わせを押してください",
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .px_5()
                    .pt_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(rows),
            )
            .child(
                div()
                    .px_5()
                    .py_3()
                    .border_t_1()
                    .border_color(rgb(0x333333))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .id("reset")
                            .debug_selector(|| "reset".into())
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(0x555555))
                            .bg(rgb(0x2a2a2a))
                            .hover(|s| s.bg(rgb(0x333333)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reset(cx)))
                            .child("既定に戻す"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(rgb(0x8a8a8a))
                            .child("Esc で閉じる"),
                    ),
            )
    }
}

impl EventEmitter<ScreenEvent> for SettingsView {}
impl EventEmitter<SettingsEvent> for SettingsView {}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
