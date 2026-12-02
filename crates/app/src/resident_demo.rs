//! 常駐の「出す・隠す」を、本物のメニューバーとショートカットを使わずに見せるデモ画面（`MYTOOL_SCREEN=resident`）。
//!
//! 本物の起動はアプリを前面に出し、人の作業中のキー入力を奪う。そこで、本物と同じ `resident::Resident` に
//! 台本の出来事を流し、メニューバーと 3 つの画面、ほかのアプリの見え方を、このウィンドウの中の「デスクトップ」に描く。
//! 画面の中身は本物の画面（作り物のデータで動かす）をそのまま載せる。

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use clipboard_history::FakePasteboard;
use gpui::{
    AnyElement, Context, Entity, IntoElement, Pixels, Render, SharedString, Size, Window, div,
    prelude::*, px, rgb, rgba, size,
};
use launcher::AppSource;
use resident::{Action, Event, Focus, Resident, Screen, Visibility};

use crate::clipboard::{ClipboardScreen, Clock};
use crate::clipboard_demo;
use crate::composer::Composer;
use crate::launcher::{LauncherView, Notice};
use crate::launcher_demo::{self, FakeApps, FakeOpener};
use crate::screens::ScreenEvent;

/// デモのウィンドウの大きさ。3 つの画面を少しずつ重ねて並べられる広さにする
pub const WINDOW_SIZE: Size<Pixels> = size(px(1200.), px(800.));

/// 台本の 1 手。
#[derive(Clone, Copy, Debug)]
pub enum TourStep {
    /// 要望入力画面の入力欄に書きかけの文を置く
    Type(&'static str),
    /// メニューバーのアイコンを押してメニューを開き、その画面の行にカーソルを合わせる
    OpenMenu(Screen),
    /// 状態遷移に出来事を流す。文字列は画面に出す「何をしたか」
    Event(Event, &'static str),
    /// ほかのアプリで文字列をコピーする（偽のクリップボードに入れる）
    Copy(&'static str),
    /// ほかのアプリで ⌘V を押す
    Paste,
    /// クリップボード履歴で ↓ を押す
    ClipboardDown,
    /// クリップボード履歴で Enter を押す（戻すと、画面から「用が済んだ」が届く）
    ClipboardEnter,
    /// ランチャーの検索欄に打つ
    LauncherType(&'static str),
    /// ランチャーで Enter を押す（開くと、画面から「用が済んだ」が届く）
    LauncherEnter,
}

/// 前の手からの待ち時間（ミリ秒）と手。録画は起動の 2 秒ほど後から始まるので、最初の操作まで間を置く。
pub const TOUR: &[(u64, TourStep)] = &[
    (0, TourStep::Type("メニューバーのアイコンを押したときに")),
    (
        3000,
        TourStep::Event(
            Event::Activated(Screen::Compose, false),
            "他のアプリをクリックした",
        ),
    ),
    (2200, TourStep::OpenMenu(Screen::Clipboard)),
    (
        1600,
        TourStep::Event(
            Event::Open(Screen::Clipboard),
            "メニューの「クリップボード履歴」を選んだ",
        ),
    ),
    (
        2400,
        TourStep::Event(Event::Toggle(Screen::Clipboard), "⌃⌘V を押した"),
    ),
    (2200, TourStep::Copy("会議メモの下書き（架空）")),
    (
        2400,
        TourStep::Event(Event::Toggle(Screen::Clipboard), "⌃⌘V を押した"),
    ),
    (1600, TourStep::ClipboardDown),
    (1000, TourStep::ClipboardEnter),
    (2400, TourStep::Paste),
    (
        2400,
        TourStep::Event(Event::Toggle(Screen::Launcher), "⌥⌘O を押した"),
    ),
    (2000, TourStep::LauncherType("note")),
    (2400, TourStep::LauncherEnter),
    (
        2600,
        TourStep::Event(Event::Toggle(Screen::Compose), "⌥⌘Space を押した"),
    ),
    (
        2400,
        TourStep::Event(Event::Toggle(Screen::Clipboard), "⌃⌘V を押した"),
    ),
    (
        2400,
        TourStep::Event(Event::Close(Screen::Clipboard), "Esc を押した"),
    ),
    (
        2400,
        TourStep::Event(Event::Toggle(Screen::Compose), "⌥⌘Space を押した"),
    ),
];

/// デスクトップの上に描く窓。3 つの画面と、mytool の外のアプリ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Screen(Screen),
    OtherApp,
}

pub struct ResidentDemo {
    composer: Entity<Composer>,
    clipboard: Entity<ClipboardScreen>,
    fake_clipboard: Rc<FakePasteboard>,
    launcher: Entity<LauncherView>,
    state: Resident,
    /// 奥から手前の順。最後が一番手前
    stack: Vec<Layer>,
    menu_open: Option<Screen>,
    /// ほかのアプリに貼り付けた文字列
    pasted: Vec<String>,
    caption: SharedString,
}

impl ResidentDemo {
    pub fn new(composer: Entity<Composer>, cx: &mut Context<Self>) -> Self {
        let now: Clock = Rc::new(SystemTime::now);
        let (history, fake_clipboard) = clipboard_demo::fake_history(SystemTime::now());
        let clipboard = cx.new(|cx| {
            let mut screen = ClipboardScreen::new(history, fake_clipboard.clone(), now, cx);
            // 本物と同じく、画面を隠しているあいだもコピーを覚え続ける
            screen.start_polling(cx);
            screen
        });
        let launcher = cx.new(|cx| {
            let mut view = LauncherView::new(FakeApps.apps(), Rc::new(FakeOpener::default()), cx);
            view.set_home(Some(launcher_demo::HOME.into()));
            view
        });
        // 本物の配線（`resident::start`）と同じく、画面からの知らせをその画面の出来事にする
        cx.subscribe(&clipboard, |this, screen, event, cx| {
            let what = match (event, screen.read(cx).restored()) {
                (ScreenEvent::Done, Some(text)) => {
                    format!("「{}」で Enter を押してクリップボードに戻した", short(text))
                }
                _ => "Esc を押した".into(),
            };
            this.screen_event(Screen::Clipboard, *event, &what, cx);
        })
        .detach();
        cx.subscribe(&launcher, |this, view, event, cx| {
            let what = match (event, view.read(cx).notice()) {
                (ScreenEvent::Done, Some(Notice::Opened(name))) => {
                    format!("Enter で「{name}」を開いた")
                }
                _ => "Esc を押した".into(),
            };
            this.screen_event(Screen::Launcher, *event, &what, cx);
        })
        .detach();

        let mut state = Resident::new();
        // 本物の起動と同じく、起動した直後は要望入力画面を出す。
        // 入力欄にはフォーカスを入れない（人のキー入力を受けないよう、デモはどこにもフォーカスを置かない。screens::run_demo）
        state.handle(Event::Open(Screen::Compose));
        Self {
            composer,
            clipboard,
            fake_clipboard,
            launcher,
            state,
            stack: vec![
                Layer::OtherApp,
                Layer::Screen(Screen::Launcher),
                Layer::Screen(Screen::Clipboard),
                Layer::Screen(Screen::Compose),
            ],
            menu_open: None,
            pasted: Vec::new(),
            caption: "起動した → 要望入力画面を前面に出した".into(),
        }
    }

    /// 台本（[`TOUR`]）を、間を置きながら流す。テストは手を 1 つずつ `apply` するので呼ばない
    pub fn play_tour(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            for (wait, step) in TOUR {
                cx.background_executor()
                    .timer(Duration::from_millis(*wait))
                    .await;
                if this.update(cx, |this, cx| this.apply(*step, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn composer(&self) -> &Entity<Composer> {
        &self.composer
    }

    pub fn clipboard(&self) -> &Entity<ClipboardScreen> {
        &self.clipboard
    }

    pub fn visibility(&self, screen: Screen) -> Visibility {
        self.state.visibility(screen)
    }

    /// 一番手前にある窓。
    pub fn front(&self) -> Layer {
        *self.stack.last().unwrap()
    }

    pub fn pasted(&self) -> &[String] {
        &self.pasted
    }

    pub fn caption(&self) -> &str {
        &self.caption
    }

    pub fn apply(&mut self, step: TourStep, cx: &mut Context<Self>) {
        self.menu_open = None;
        match step {
            TourStep::Type(text) => self.composer.update(cx, |composer, cx| {
                composer
                    .input()
                    .update(cx, |input, cx| input.set_text(text.into(), cx));
            }),
            TourStep::OpenMenu(screen) => {
                self.menu_open = Some(screen);
                self.caption = "メニューバーの mytool のアイコンを押した → メニューが開いた".into();
            }
            TourStep::Event(event, what) => self.handle(event, what, cx),
            TourStep::Copy(text) => {
                self.fake_clipboard.copy(text);
                let hidden = self.state.visibility(Screen::Clipboard) == Visibility::Hidden;
                self.caption = format!(
                    "他のアプリで「{text}」をコピーした → {}",
                    if hidden {
                        "クリップボード履歴は隠れたまま覚えた"
                    } else {
                        "クリップボード履歴が覚えた"
                    }
                )
                .into();
            }
            TourStep::Paste => {
                let text = self.fake_clipboard.content().unwrap_or_default();
                self.caption = format!(
                    "他のアプリで ⌘V を押した → 「{}」が貼り付いた",
                    short(&text)
                )
                .into();
                self.pasted.push(text);
            }
            TourStep::ClipboardDown => {
                self.clipboard.update(cx, |s, cx| s.select_next(cx));
                self.caption = "クリップボード履歴で ↓ を押した → 1 つ前のコピーを選んだ".into();
            }
            // 戻す・開くと画面から「用が済んだ」が届き、`screen_event` が説明を書く
            TourStep::ClipboardEnter => self.clipboard.update(cx, |s, cx| s.restore_selected(cx)),
            TourStep::LauncherType(text) => {
                self.launcher.update(cx, |v, cx| {
                    v.input()
                        .update(cx, |input, cx| input.set_text(text.into(), cx))
                });
                self.caption = format!("ランチャーに「{text}」と打った → 名前で絞り込んだ").into();
            }
            TourStep::LauncherEnter => self.launcher.update(cx, |v, cx| v.open_selected(cx)),
        }
        cx.notify();
    }

    fn screen_event(
        &mut self,
        screen: Screen,
        event: ScreenEvent,
        what: &str,
        cx: &mut Context<Self>,
    ) {
        let event = match event {
            ScreenEvent::Done => Event::Done(screen),
            ScreenEvent::Dismissed => Event::Close(screen),
        };
        self.handle(event, what, cx);
        cx.notify();
    }

    fn handle(&mut self, event: Event, what: &str, cx: &mut Context<Self>) {
        let result = match self.state.handle(event) {
            Action::Show { screen, fresh } => {
                if fresh {
                    match screen {
                        Screen::Compose => {}
                        Screen::Clipboard => self.clipboard.update(cx, |s, cx| s.reset(cx)),
                        Screen::Launcher => self
                            .launcher
                            .update(cx, |v, cx| v.reset(FakeApps.apps(), cx)),
                    }
                }
                if fresh {
                    format!("{}を前面に出した", title(screen))
                } else {
                    format!(
                        "後ろにあった{}を前面に出した（中身はそのまま）",
                        title(screen)
                    )
                }
            }
            Action::Hide { screen, focus } => {
                let back = match focus {
                    Focus::Keep => String::new(),
                    Focus::Screen(back) => format!("、{}へ戻した", title(back)),
                    Focus::OtherApp => "、直前の他のアプリへフォーカスを返した".into(),
                    Focus::HideApp => "。見えている画面が無いので、直前の他のアプリへ戻した".into(),
                };
                format!("{}だけを隠した{back}", title(screen))
            }
            Action::Quit => "終了した".into(),
            Action::Nothing => "見えたまま、他のアプリの後ろに回った".into(),
        };
        self.raise();
        self.caption = format!("{what} → {result}").into();
    }

    /// 前面にある画面（無ければ他のアプリ）を一番手前に重ね直す。
    fn raise(&mut self) {
        let top = self
            .state
            .active()
            .map(Layer::Screen)
            .unwrap_or(Layer::OtherApp);
        self.stack.retain(|l| *l != top);
        self.stack.push(top);
    }

    fn render_menu_bar(&self) -> AnyElement {
        let icon = div()
            .id("tray-icon")
            .px_2()
            .h_full()
            .flex()
            .items_center()
            .when(self.menu_open.is_some(), |d| {
                d.bg(rgb(0x4a4a4a)).rounded_sm()
            })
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

    fn render_menu(&self, selected: Screen) -> AnyElement {
        // 選びかけの行は青地に白。右のショートカット表記も青地で読めるよう、薄い青にする
        let item = |label: &'static str, shortcut: Option<String>, on: bool| {
            div()
                .mx_1()
                .px_3()
                .py_1()
                .flex()
                .flex_row()
                .gap_4()
                .rounded_sm()
                .when(on, |d| d.bg(rgb(0x3d6bff)).text_color(rgb(0xffffff)))
                .child(div().flex_1().child(label))
                .children(shortcut.map(|s| {
                    div()
                        .text_color(if on { rgb(0xdce4ff) } else { rgb(0x9a9a9a) })
                        .child(s)
                }))
        };
        div()
            .absolute()
            .top(px(26.))
            .right(px(48.))
            .w(px(280.))
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(0x555555))
            .bg(rgb(0x303030))
            .text_size(px(13.))
            .children(Screen::ALL.map(|s| item(s.label(), Some(key_label(s)), s == selected)))
            .child(div().mx_3().my_1().h(px(1.)).bg(rgb(0x5a5a5a)))
            .child(item("終了", None, false))
            .into_any_element()
    }

    fn render_status(&self) -> AnyElement {
        let chip = |screen: Screen| {
            let (label, color) = match self.state.visibility(screen) {
                Visibility::Shown { active: true } => ("前面", rgb(0x9fd39a)),
                Visibility::Shown { active: false } => ("後ろ", rgb(0xe0c36a)),
                Visibility::Hidden => ("隠れている", rgb(0x9a9a9a)),
            };
            div()
                .flex()
                .flex_row()
                .gap_1()
                .child(
                    div()
                        .text_color(rgb(0x8a8a8a))
                        .child(format!("{}:", title(screen))),
                )
                .child(div().text_color(color).child(label))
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
                    .gap_6()
                    .children(Screen::ALL.map(chip)),
            )
            .child(div().text_color(rgb(0xe6e6e6)).child(self.caption.clone()))
            .into_any_element()
    }

    /// デスクトップの上の窓 1 枚。`front` なら題名の帯を明るくし、そうでなければ暗くして後ろにあることを表す
    fn render_window(&self, layer: Layer) -> Option<AnyElement> {
        let front = self.front() == layer;
        let (x, y, w, h, name, body): (f32, f32, f32, f32, String, AnyElement) = match layer {
            Layer::Screen(screen) => {
                if self.state.visibility(screen) == Visibility::Hidden {
                    return None;
                }
                let (x, y, w, h) = match screen {
                    Screen::Compose => (24., 20., 600., 540.),
                    Screen::Clipboard => (580., 36., 580., 480.),
                    Screen::Launcher => (330., 120., 540., 380.),
                };
                let body = match screen {
                    Screen::Compose => self.composer.clone().into_any_element(),
                    Screen::Clipboard => self.clipboard.clone().into_any_element(),
                    Screen::Launcher => self.launcher.clone().into_any_element(),
                };
                let name = format!("mytool — {}（{}）", title(screen), key_label(screen));
                (x, y, w, h, name, body)
            }
            Layer::OtherApp => {
                let lines = if self.pasted.is_empty() {
                    vec![
                        div()
                            .text_color(rgb(0x8a8a8a))
                            .child("（mytool の外のアプリ。ここに貼り付ける）"),
                    ]
                } else {
                    self.pasted
                        .iter()
                        .map(|t| div().text_color(rgb(0x2a2a2a)).child(t.clone()))
                        .collect()
                };
                let body = div()
                    .size_full()
                    .p_3()
                    .bg(rgb(0xf4f1e8))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(lines)
                    .into_any_element();
                (660., 530., 500., 160., "他のアプリ（メモ帳）".into(), body)
            }
        };
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .flex()
                .flex_col()
                .rounded_md()
                .overflow_hidden()
                .border_1()
                .border_color(if front { rgb(0x7a9be0) } else { rgb(0x4a4a4a) })
                .child(
                    div()
                        .h(px(24.))
                        .px_3()
                        .flex()
                        .items_center()
                        .bg(if front { rgb(0x3a3f4a) } else { rgb(0x2a2a2a) })
                        .text_xs()
                        .text_color(if front { rgb(0xe6e6e6) } else { rgb(0x8a8a8a) })
                        .child(name),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .child(body)
                        .when(!front, |d| {
                            // 後ろにある窓は暗くする
                            d.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full()
                                    .bg(rgba(0x00000070)),
                            )
                        }),
                )
                .into_any_element(),
        )
    }
}

/// デモの窓の題名と説明で使う画面の呼び名。
fn title(screen: Screen) -> &'static str {
    match screen {
        Screen::Compose => "要望入力",
        Screen::Clipboard => "クリップボード履歴",
        Screen::Launcher => "ランチャー",
    }
}

/// 本物のメニューと同じ表記。
fn key_label(screen: Screen) -> String {
    screen.shortcut().label()
}

/// 説明の行に収まるよう、長い文字列を切る。
fn short(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    let mut s: String = line.chars().take(24).collect();
    if line.chars().count() > 24 || text.lines().count() > 1 {
        s.push('…');
    }
    s
}

impl Render for ResidentDemo {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let windows: Vec<AnyElement> = self
            .stack
            .clone()
            .into_iter()
            .filter_map(|layer| self.render_window(layer))
            .collect();
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xe6e6e6))
            // 再現したメニューバーと窓の題名は、本物の macOS と同じシステムのフォントにする。
            // 等幅の Menlo だと ⌥⌘O の O が 0 に、⌃ が ^ に見える。載せる画面は自分のフォントを指定している
            .font_family(".SystemUIFont")
            .text_size(px(13.))
            .line_height(px(19.))
            .child(self.render_menu_bar())
            .child(self.render_status())
            .child(
                div()
                    .id("desktop")
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .bg(rgb(0x3b4252))
                    .children(windows),
            )
            .children(self.menu_open.map(|s| self.render_menu(s)))
    }
}
