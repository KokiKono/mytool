//! 常駐の「出す・隠す」を、本物のメニューバーとショートカットを使わずに見せるデモ画面（`MYTOOL_SCREEN=resident`）。
//!
//! 本物の起動はアプリを前面に出し、人の作業中のキー入力を奪う。そこで、本物と同じ `resident::Resident` に
//! 台本の出来事を流し、メニューバーと 3 つの画面、ほかのアプリの見え方を、このウィンドウの中の「デスクトップ」に描く。
//! 画面の中身は本物の画面（作り物のデータで動かす）をそのまま載せる。
//!
//! 窓の位置と大きさも本物と同じ規則（`resident::place`）で決める。「デスクトップ」を 1 枚のディスプレイに見立て、
//! 窓を動かして隠し、出し直すと同じ位置に出る流れ（[`PLACE_TOUR`]、`MYTOOL_DEMO=window-position`）を再現する。

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use clipboard_history::FakePasteboard;
use gpui::{
    AnyElement, Context, Entity, IntoElement, Pixels, Render, SharedString, Size, Window, div,
    prelude::*, px, rgb, rgba, size,
};
use launcher::AppSource;
use resident::place::{self, Display, MemoryPlaceStore, PlaceStore, Places, Rect, Saved};
use resident::{Action, Event, Focus, Resident, Screen, Visibility};

use crate::clipboard::{ClipboardScreen, Clock};
use crate::clipboard_demo;
use crate::composer::Composer;
use crate::launcher::{LauncherView, Notice};
use crate::launcher_demo::{self, FakeApps, FakeOpener};
use crate::screens::ScreenEvent;

/// デモのウィンドウの大きさ。3 つの画面を少しずつ重ねて並べられる広さにする
pub const WINDOW_SIZE: Size<Pixels> = size(px(1200.), px(800.));

const MENU_BAR_HEIGHT: f32 = 26.;
const STATUS_HEIGHT: f32 = 84.;

/// 窓を並べる「デスクトップ」。本物の主の画面に見立てる。メニューバーと状態の表示の下の残り全部
fn desktop() -> Display {
    let w: f32 = WINDOW_SIZE.width.into();
    let h: f32 = WINDOW_SIZE.height.into();
    Display::new("デスクトップ", w, h - MENU_BAR_HEIGHT - STATUS_HEIGHT)
}

/// デスクトップに出す窓の、初めての大きさ。本物の比率のまま、デスクトップに 2 枚並ぶ程度に小さくする
fn demo_size(screen: Screen) -> (f32, f32) {
    match screen {
        Screen::Compose => (600., 540.),
        Screen::Clipboard => (580., 480.),
        Screen::Launcher => (540., 380.),
        Screen::Settings => (520., 360.),
    }
}

/// 窓を動かす手を、この回数に分けて少しずつ動かす（録画で動きが分かるように）
const DRAG_FRAMES: u32 = 12;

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
    /// その画面の窓の題名の帯をつかんで (dx, dy) だけ動かす
    Drag(Screen, f32, f32),
    /// その画面の窓の右下の角をつかんで、幅と高さを (w, h) にする
    Resize(Screen, f32, f32),
    /// アプリを終了して起動し直す。覚えた位置は保存先から読み直す
    Restart,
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

/// 位置と大きさを覚える流れの台本（`MYTOOL_DEMO=window-position`）。
pub const PLACE_TOUR: &[(u64, TourStep)] = &[
    (
        2500,
        TourStep::Event(Event::Toggle(Screen::Launcher), "⌥⌘O を押した"),
    ),
    (2400, TourStep::Drag(Screen::Launcher, 300., 230.)),
    (2000, TourStep::Resize(Screen::Launcher, 440., 300.)),
    (
        2400,
        TourStep::Event(Event::Close(Screen::Launcher), "Esc を押した"),
    ),
    (
        2400,
        TourStep::Event(Event::Toggle(Screen::Launcher), "⌥⌘O を押した"),
    ),
    (2600, TourStep::Drag(Screen::Launcher, 260., 0.)),
    (
        2400,
        TourStep::Event(Event::Close(Screen::Launcher), "Esc を押した"),
    ),
    (
        2400,
        TourStep::Event(Event::Toggle(Screen::Launcher), "⌥⌘O を押した"),
    ),
    (3000, TourStep::Restart),
    (
        2600,
        TourStep::Event(Event::Toggle(Screen::Launcher), "⌥⌘O を押した"),
    ),
    (
        2800,
        TourStep::Event(Event::Toggle(Screen::Clipboard), "⌃⌘V を押した"),
    ),
];

/// `MYTOOL_DEMO` の名前から、流す台本と、要望入力画面に使う台本の名前を引く。
/// 位置の台本では要望入力画面に会話を流さない（`idle`）。ほかの名前は要望入力画面の台本として使い、[`TOUR`] を流す
pub fn tour(name: &str) -> (&str, &'static [(u64, TourStep)]) {
    match name {
        "window-position" => ("idle", PLACE_TOUR),
        other => (other, TOUR),
    }
}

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
    /// 見えている窓の今の位置と大きさ。隠している画面は `None`
    rects: [Option<Rect>; 3],
    /// 覚えた位置と大きさ（本物ではファイル）。起動し直す手で、ここから読み直す
    store: Rc<MemoryPlaceStore>,
    places: Places,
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
            let mut view = LauncherView::new(
                FakeApps.apps(),
                Rc::new(FakeOpener::default()),
                fake_clipboard.clone(),
                cx,
            );
            view.set_home(Some(launcher_demo::HOME.into()));
            view
        });
        // 本物の配線（`resident::start`）と同じく、画面からの知らせをその画面の出来事にする
        cx.subscribe(&clipboard, |this, screen, event, cx| {
            let what = match (event, screen.read(cx).restored_how()) {
                (ScreenEvent::Done, Some(restored)) => {
                    let key = match restored.how {
                        crate::clipboard::RestoredHow::Tidied => "⇧Enter",
                        _ => "Enter",
                    };
                    format!(
                        "「{}」で {key} を押してクリップボードに戻した",
                        short(&restored.content.preview(usize::MAX))
                    )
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
                (ScreenEvent::Done, Some(Notice::Copied(text))) => {
                    format!("Enter で答え「{text}」をクリップボードに入れた")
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
        let store = Rc::new(MemoryPlaceStore::default());
        let places = store.load();
        let mut rects = [None; 3];
        rects[index(Screen::Compose)] = Some(placed(Screen::Compose, &places).rect);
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
            rects,
            store,
            places,
        }
    }

    /// 台本を、間を置きながら流す。テストは手を 1 つずつ `apply` するので呼ばない。
    /// 窓を動かす手は、録画で動きが分かるよう少しずつ動かしてから、最後の位置で説明を書く
    pub fn play_tour(&mut self, tour: &'static [(u64, TourStep)], cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            for (wait, step) in tour {
                cx.background_executor()
                    .timer(Duration::from_millis(*wait))
                    .await;
                if let TourStep::Drag(screen, dx, dy) = *step {
                    let n = DRAG_FRAMES as f32;
                    for _ in 1..DRAG_FRAMES {
                        cx.background_executor()
                            .timer(Duration::from_millis(40))
                            .await;
                        let moved = this.update(cx, |this, cx| {
                            this.nudge(screen, dx / n, dy / n);
                            cx.notify();
                        });
                        if moved.is_err() {
                            return;
                        }
                    }
                    let last = TourStep::Drag(screen, dx / n, dy / n);
                    if this.update(cx, |this, cx| this.apply(last, cx)).is_err() {
                        break;
                    }
                    continue;
                }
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

    /// その画面の窓の、今の位置と大きさ。隠していれば `None`
    pub fn rect(&self, screen: Screen) -> Option<Rect> {
        self.rects[index(screen)]
    }

    /// 覚えた位置と大きさの保存先に書かれた中身（本物ではファイルの中身）
    pub fn saved_text(&self) -> String {
        self.store.text()
    }

    /// 窓を少しだけ動かす。説明は書かない（[`TourStep::Drag`] の途中）
    fn nudge(&mut self, screen: Screen, dx: f32, dy: f32) {
        if let Some(r) = &mut self.rects[index(screen)] {
            r.x += dx;
            r.y += dy;
        }
    }

    /// 本物の配線と同じく、動かした・大きさを変えた・隠したときに今の位置と大きさを覚えて保存する
    fn remember(&mut self, screen: Screen) {
        if let Some(rect) = self.rects[index(screen)] {
            self.places.set(
                screen,
                Saved {
                    display: desktop().id,
                    rect,
                },
            );
            let _ = self.store.save(&self.places);
        }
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
            TourStep::Drag(screen, dx, dy) => {
                self.nudge(screen, dx, dy);
                self.remember(screen);
                let off = self.rect(screen).is_some_and(|r| {
                    let d = desktop();
                    r.x < 0. || r.y < 0. || r.x + r.w > d.w || r.y + r.h > d.h
                });
                self.caption = format!(
                    "{}の題名の帯をつかんで動かした → 今の位置を覚えた{}",
                    title(screen),
                    if off {
                        "（一部がデスクトップの外にはみ出している）"
                    } else {
                        ""
                    }
                )
                .into();
            }
            TourStep::Resize(screen, w, h) => {
                if let Some(r) = &mut self.rects[index(screen)] {
                    r.w = w;
                    r.h = h;
                }
                self.remember(screen);
                self.caption = format!(
                    "{}の右下の角をつかんで {w}×{h} に縮めた → 今の大きさを覚えた",
                    title(screen)
                )
                .into();
            }
            TourStep::Restart => {
                // 終了するときに見えている窓の位置を覚え、起動し直したら保存先から読み直す
                for screen in Screen::WITH_SHORTCUT {
                    self.remember(screen);
                }
                self.state = Resident::new();
                self.state.handle(Event::Open(Screen::Compose));
                self.places = self.store.load();
                self.rects = [None; 3];
                self.rects[index(Screen::Compose)] =
                    Some(placed(Screen::Compose, &self.places).rect);
                self.stack.retain(|l| *l != Layer::Screen(Screen::Compose));
                self.stack.push(Layer::Screen(Screen::Compose));
                self.caption =
                    "アプリを終了して起動し直した → 覚えた位置を保存先から読み直し、要望入力画面を出した"
                        .into();
            }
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
                // 隠していた画面は、本物と同じく新しい窓を、覚えた位置（無ければ初めての位置）に開く
                let mut where_ = String::new();
                if fresh {
                    let p = placed(screen, &self.places);
                    where_ = describe(screen, self.places.get(screen), &p.rect);
                    self.rects[index(screen)] = Some(p.rect);
                }
                if fresh {
                    match screen {
                        Screen::Compose => {}
                        Screen::Clipboard => self.clipboard.update(cx, |s, cx| s.reset(cx)),
                        Screen::Launcher => self
                            .launcher
                            .update(cx, |v, cx| v.reset(FakeApps.apps(), cx)),
                        // このデモの台本は設定画面を出さない
                        Screen::Settings => {}
                    }
                }
                if fresh {
                    format!("{}を前面に出した（{where_}）", title(screen))
                } else {
                    format!(
                        "後ろにあった{}を前面に出した（中身はそのまま）",
                        title(screen)
                    )
                }
            }
            Action::Hide { screen, focus } => {
                self.remember(screen);
                self.rects[index(screen)] = None;
                let back = match focus {
                    Focus::Keep => String::new(),
                    Focus::Screen(back) => format!("、{}へ戻した", title(back)),
                    Focus::OtherApp => "、直前の他のアプリへフォーカスを返した".into(),
                    Focus::HideApp => "。見えている画面が無いので、直前の他のアプリへ戻した".into(),
                };
                format!(
                    "{}だけを隠した{back}（位置と大きさを覚えた）",
                    title(screen)
                )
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
            .h(px(MENU_BAR_HEIGHT))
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
            .top(px(MENU_BAR_HEIGHT))
            .right(px(48.))
            .w(px(280.))
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(0x555555))
            .bg(rgb(0x303030))
            .text_size(px(13.))
            .children(
                Screen::WITH_SHORTCUT.map(|s| item(s.label(), Some(key_label(s)), s == selected)),
            )
            .child(div().mx_3().my_1().h(px(1.)).bg(rgb(0x5a5a5a)))
            .child(item(
                "設定…",
                Some(resident::SETTINGS_SHORTCUT.label()),
                false,
            ))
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
            .h(px(STATUS_HEIGHT))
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
                    .children(Screen::WITH_SHORTCUT.map(chip)),
            )
            .child(self.render_saved())
            .child(div().text_color(rgb(0xe6e6e6)).child(self.caption.clone()))
            .into_any_element()
    }

    /// 保存先に覚えている位置と大きさ。起動し直しても、ここに書いたものから出す
    fn render_saved(&self) -> AnyElement {
        let saved = self.store.load();
        let item = |screen: Screen| {
            let value = match saved.get(screen) {
                Some(s) => format!(
                    "x {} y {}・{}×{}",
                    s.rect.x.round(),
                    s.rect.y.round(),
                    s.rect.w.round(),
                    s.rect.h.round()
                ),
                None => "まだ無い".into(),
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
                .child(div().text_color(rgb(0x9cc4ff)).child(value))
        };
        div()
            .flex()
            .flex_row()
            .gap_6()
            .child(div().text_color(rgb(0x8a8a8a)).child("覚えた位置"))
            .children(Screen::WITH_SHORTCUT.map(item))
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
                let Rect { x, y, w, h } = self.rect(screen)?;
                let body = match screen {
                    Screen::Compose => self.composer.clone().into_any_element(),
                    Screen::Clipboard => self.clipboard.clone().into_any_element(),
                    Screen::Launcher => self.launcher.clone().into_any_element(),
                    Screen::Settings => return None,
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

/// 窓の位置の並びの番号。このデモはショートカットのある 3 画面だけを出す
fn index(screen: Screen) -> usize {
    Screen::WITH_SHORTCUT
        .iter()
        .position(|s| *s == screen)
        .expect("常駐のデモは設定画面を出さない")
}

/// 本物と同じ規則で、デスクトップの上に出す場所を決める。
fn placed(screen: Screen, places: &Places) -> place::Placement {
    let d = desktop();
    place::place(
        screen,
        places.get(screen),
        std::slice::from_ref(&d),
        &d,
        demo_size(screen),
    )
}

/// 出した場所を、覚えた位置と比べて説明する。
fn describe(screen: Screen, saved: Option<&Saved>, rect: &Rect) -> String {
    match saved {
        None => match screen {
            Screen::Compose | Screen::Settings => "初めてなので真ん中に出した".into(),
            Screen::Clipboard | Screen::Launcher => "初めてなので上寄りの真ん中に出した".into(),
        },
        Some(s) if s.rect == *rect => "覚えた位置と大きさで出した".into(),
        Some(s) => format!(
            "覚えた位置 x {} y {} でははみ出すので、デスクトップの内側へ寄せて x {} y {} に出した",
            s.rect.x.round(),
            s.rect.y.round(),
            rect.x.round(),
            rect.y.round()
        ),
    }
}

/// デモの窓の題名と説明で使う画面の呼び名。
fn title(screen: Screen) -> &'static str {
    match screen {
        Screen::Compose => "要望入力",
        Screen::Clipboard => "クリップボード履歴",
        Screen::Launcher => "ランチャー",
        Screen::Settings => "設定",
    }
}

/// 本物のメニューと同じ表記。
fn key_label(screen: Screen) -> String {
    screen
        .default_shortcut()
        .map(|s| s.label())
        .unwrap_or_default()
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
                    // はみ出した窓は、本物の画面の縁と同じく見えなくする
                    .overflow_hidden()
                    .bg(rgb(0x3b4252))
                    .children(windows),
            )
            .children(self.menu_open.map(|s| self.render_menu(s)))
    }
}
