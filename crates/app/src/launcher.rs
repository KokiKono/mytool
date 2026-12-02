//! アプリを名前で探して開くランチャーの画面。絞り込みと並べ方は `launcher` crate に任せ、ここは描くこととキーの受け取りだけにする。

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Application, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable,
    FontWeight, HighlightStyle, Hsla, IntoElement, KeyBinding, Pixels, Render, ScrollHandle,
    SharedString, StyledText, Subscription, Task, TextRun, Window, WindowBounds, WindowKind,
    WindowOptions, actions, div, font, point, prelude::*, px, rgb, size,
};
use launcher::fit::{self, ELLIPSIS};
use launcher::{AppEntry, AppSource, DirSource, Hit, Launcher, MatchedName, OpenCommand, Opener};

use crate::launcher_demo::{self, FakeApps, FakeOpener};
use crate::text_area::{self, TextArea};

actions!(launcher, [SelectPrevious, SelectNext, Confirm, Dismiss]);

const CONTEXT: &str = "Launcher";

/// ランチャーのキーを割り当てる。入力欄（TextArea）の ↑↓・Enter より優先させるため、
/// 入力欄の割り当ての後に、入力欄の中にいるときの割り当てとして足す（gpui は同じ深さなら後から足したほうを使う）
pub fn bind_keys(cx: &mut App) {
    text_area::bind_keys(cx);
    let in_input = Some("Launcher > TextArea");
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, in_input),
        KeyBinding::new("down", SelectNext, in_input),
        KeyBinding::new("ctrl-p", SelectPrevious, in_input),
        KeyBinding::new("ctrl-n", SelectNext, in_input),
        KeyBinding::new("enter", Confirm, in_input),
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
    ]);
}

/// 画面の下に出す知らせ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// 開いた。ウィンドウを閉じない起動（デモ）でだけ目に入る
    Opened(String),
    Failed(String),
}

/// デモで流す操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Wait(Duration),
    /// 1 文字ずつ間を置いて打つ
    Type(&'static str),
    Char(char),
    Backspace,
    Down,
    Up,
    Enter,
}

/// 候補の行に出す文字と、強調するバイトの範囲。
/// - 表示名は常に出す。ファイル名で一致したときだけ「Calculator.app」のようにファイル名を添え、強調はファイル名の側に付ける
/// - フォルダは `/Applications`・`/System/Applications` の直下でないアプリにだけ出す（[`AppEntry::folder_label`]）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowText {
    pub name: (String, Vec<Range<usize>>),
    pub file_name: Option<(String, Vec<Range<usize>>)>,
    pub folder: Option<String>,
}

impl RowText {
    pub fn new(app: &AppEntry, hit: &Hit, home: Option<&Path>) -> Self {
        let (name, file_name) = match hit.matched {
            MatchedName::Name => ((app.name.clone(), hit.highlights.clone()), None),
            MatchedName::FileName => (
                (app.name.clone(), vec![]),
                // 強調の範囲はファイル名の先頭からなので、後ろに「.app」を足してもずれない
                Some((format!("{}.app", app.file_name), hit.highlights.clone())),
            ),
        };
        Self {
            name,
            file_name,
            folder: app.folder_label(home),
        }
    }

    /// 表示名を先頭 `cut` バイトで切り、末尾に「…」を付ける。切った後ろの強調は捨てる
    pub fn cut_name(&mut self, cut: usize) {
        let (text, ranges) = &mut self.name;
        *ranges = fit::clip_ranges(ranges, cut);
        text.truncate(cut);
        text.push_str(ELLIPSIS);
    }
}

/// 候補の行の並べ方の寸法（px）。表示名に使える幅を計算するのに使うので、`render_hit` の指定と合わせる
mod row_metrics {
    /// 一覧の左右の余白（`p_2`）
    pub const LIST_PADDING: f32 = 8.;
    /// 行の左右の余白（`px_3`）
    pub const ROW_PADDING: f32 = 12.;
    /// 名前とフォルダの間（`gap_3`）
    pub const FOLDER_GAP: f32 = 12.;
    /// 表示名と添えたファイル名の間（`gap_2`）
    pub const FILE_NAME_GAP: f32 = 8.;
    /// 測った幅と描いた幅の丸めの差で、切った後もはみ出さないための余裕
    pub const SLACK: f32 = 2.;
}

/// 行の文字の大きさ。画面全体の `text_size(px(14.))` と、添える文字の `text_xs()`（0.75rem）
const NAME_SIZE: f32 = 14.;
const SMALL_REM: f32 = 0.75;
const FONT_FAMILY: &str = "Menlo";

/// `text` を描いたときの幅。`bold` の範囲は強調（太字）で測る
fn text_width(window: &Window, text: &str, bold: &[Range<usize>], size: Pixels) -> f32 {
    if text.is_empty() {
        return 0.;
    }
    let run = |len: usize, bold: bool| TextRun {
        len,
        font: gpui::Font {
            weight: if bold {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            },
            ..font(FONT_FAMILY)
        },
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let mut runs = Vec::new();
    let mut pos = 0;
    for r in bold {
        if r.start > pos {
            runs.push(run(r.start - pos, false));
        }
        runs.push(run(r.end - r.start, true));
        pos = r.end;
    }
    if pos < text.len() {
        runs.push(run(text.len() - pos, false));
    }
    let shaped =
        window
            .text_system()
            .shape_line(SharedString::new(text.to_string()), size, &runs, None);
    f32::from(shaped.width)
}

pub struct LauncherView {
    state: Launcher,
    opener: Rc<dyn Opener>,
    input: Entity<TextArea>,
    list: ScrollHandle,
    focus_handle: FocusHandle,
    notice: Option<Notice>,
    /// フォルダを `~` で書くためのホーム。デモでは作り物のホーム
    home: Option<PathBuf>,
    /// 開いたあとにウィンドウを閉じるか。デモでは開いた知らせを撮るために閉じない
    close_after_open: bool,
    _observe: Subscription,
    _script: Option<Task<()>>,
}

impl LauncherView {
    pub fn new(apps: Vec<AppEntry>, opener: Rc<dyn Opener>, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextArea::new("アプリの名前を入力", cx));
        let observe = cx.observe(&input, |this, input, cx| {
            // 貼り付けで改行が入っても、1 行の検索語として扱う
            let query = input.read(cx).text().replace('\n', " ");
            if query != this.state.query() {
                this.state.set_query(&query);
                this.notice = None;
                this.list.scroll_to_item(0);
                cx.notify();
            }
        });
        Self {
            state: Launcher::new(apps),
            opener,
            input,
            list: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            notice: None,
            home: None,
            close_after_open: true,
            _observe: observe,
            _script: None,
        }
    }

    pub fn state(&self) -> &Launcher {
        &self.state
    }

    pub fn input(&self) -> &Entity<TextArea> {
        &self.input
    }

    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    pub fn set_home(&mut self, home: Option<PathBuf>) {
        self.home = home;
    }

    pub fn keep_open_after_opening(&mut self) {
        self.close_after_open = false;
    }

    pub fn focus_input(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.input.focus_handle(cx));
    }

    /// デモの操作を、間を置きながら流す。
    pub fn run_script(&mut self, steps: Vec<Step>, window: &mut Window, cx: &mut Context<Self>) {
        // 打つ操作は 1 文字ずつに分け、文字ごとに間を置く
        let steps: Vec<Step> = steps
            .into_iter()
            .flat_map(|step| match step {
                Step::Type(text) => text.chars().map(Step::Char).collect(),
                other => vec![other],
            })
            .collect();
        let handle = window.window_handle();
        self._script = Some(cx.spawn(async move |this, cx| {
            for step in steps {
                let pause = match step {
                    Step::Wait(d) => d,
                    Step::Char(_) | Step::Backspace => Duration::from_millis(220),
                    _ => Duration::from_millis(600),
                };
                let _ = handle.update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| this.apply(step, window, cx))
                });
                cx.background_executor().timer(pause).await;
            }
        }));
    }

    fn apply(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            Step::Char(c) => self.input.update(cx, |input, cx| {
                let text = format!("{}{c}", input.text());
                input.set_text(text, cx)
            }),
            Step::Backspace => self.input.update(cx, |input, cx| {
                let mut text = input.text().to_string();
                text.pop();
                input.set_text(text, cx)
            }),
            Step::Down => self.select_next(&SelectNext, window, cx),
            Step::Up => self.select_previous(&SelectPrevious, window, cx),
            Step::Enter => self.confirm(&Confirm, window, cx),
            Step::Wait(_) | Step::Type(_) => {}
        }
    }

    fn composing(&self, cx: &App) -> bool {
        self.input.read(cx).is_composing()
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if self.composing(cx) {
            return;
        }
        self.state.select_previous();
        self.reveal_selected(cx);
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.composing(cx) {
            return;
        }
        self.state.select_next();
        self.reveal_selected(cx);
    }

    fn reveal_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.state.selected_index() {
            self.list.scroll_to_item(i);
        }
        cx.notify();
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing(cx) {
            return;
        }
        self.open_selected(window, cx);
    }

    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((app, result)) = self.state.open_selected(&*self.opener) else {
            return;
        };
        match result {
            Ok(()) => {
                self.notice = Some(Notice::Opened(app.name));
                if self.close_after_open {
                    window.remove_window();
                }
            }
            Err(e) => {
                self.notice = Some(Notice::Failed(format!(
                    "「{}」を開けなかった: {e}",
                    app.name
                )))
            }
        }
        cx.notify();
    }

    fn dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        // IME の変換中の Esc は変換の取り消しなので、閉じない
        if self.composing(cx) {
            return;
        }
        window.remove_window();
    }

    /// 候補の行に出す文字。表示名が行の幅に収まらないときは、末尾を「…」にして切る。
    /// gpui 0.2.2 の `text_ellipsis` は、縮められた幅で測り直さないので「…」が出ない。そのため幅を自分で測って切る
    pub fn row_text(&self, index: usize, window: &Window) -> RowText {
        use row_metrics::*;
        let hit = &self.state.hits()[index];
        let mut row = RowText::new(self.state.app(hit), hit, self.home.as_deref());
        let name_size = px(NAME_SIZE);
        let small = window.rem_size() * SMALL_REM;
        let mut available =
            f32::from(window.viewport_size().width) - 2. * (LIST_PADDING + ROW_PADDING) - SLACK;
        if let Some(folder) = &row.folder {
            available -= text_width(window, folder, &[], small) + FOLDER_GAP;
        }
        if let Some((file, bold)) = &row.file_name {
            available -= text_width(window, file, bold, small) + FILE_NAME_GAP;
        }
        let (name, bold) = &row.name;
        let ellipsis = text_width(window, ELLIPSIS, &[], name_size);
        let cut = fit::cut_point(name, available, ellipsis, |end| {
            text_width(
                window,
                &name[..end],
                &fit::clip_ranges(bold, end),
                name_size,
            )
        });
        if let Some(cut) = cut {
            row.cut_name(cut);
        }
        row
    }

    /// 行を描いたときの、左右の余白と間を含めた幅。`row_text` で切った行が窓に収まるかを確かめるのに使う
    pub fn row_width(row: &RowText, window: &Window) -> f32 {
        use row_metrics::*;
        let small = window.rem_size() * SMALL_REM;
        let (name, bold) = &row.name;
        let mut width =
            2. * (LIST_PADDING + ROW_PADDING) + text_width(window, name, bold, px(NAME_SIZE));
        if let Some(folder) = &row.folder {
            width += FOLDER_GAP + text_width(window, folder, &[], small);
        }
        if let Some((file, bold)) = &row.file_name {
            width += FILE_NAME_GAP + text_width(window, file, bold, small);
        }
        width
    }

    fn render_hit(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.state.selected_index() == Some(index);
        let emphasis = HighlightStyle {
            color: Some(rgb(0xffd166).into()),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let row = self.row_text(index, window);
        let styled = |(text, ranges): (String, Vec<Range<usize>>)| {
            StyledText::new(SharedString::new(text))
                .with_highlights(ranges.into_iter().map(move |r| (r, emphasis)))
        };
        let name = styled(row.name);
        let file_name = row.file_name.map(|file| {
            div()
                .debug_selector(move || format!("hit-{index}-file-name"))
                .flex_none()
                .whitespace_nowrap()
                .text_xs()
                .text_color(if selected {
                    rgb(0xc5d4ee)
                } else {
                    rgb(0x9a9a9a)
                })
                .child(styled(file))
        });
        let folder = row.folder.map(|folder| {
            div()
                .debug_selector(move || format!("hit-{index}-folder"))
                .flex_none()
                .whitespace_nowrap()
                .text_xs()
                .text_color(if selected {
                    rgb(0xc5d4ee)
                } else {
                    rgb(0x8a8a8a)
                })
                .child(folder)
        });
        div()
            .id(("hit", index))
            .debug_selector(move || format!("hit-{index}"))
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .px_3()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .when(selected, |row| row.bg(rgb(0x2f4f86)))
            .when(!selected, |row| row.hover(|s| s.bg(rgb(0x2a2a2a))))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.state.select(index);
                this.open_selected(window, cx);
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .gap_2()
                    // 表示名は row_text で幅に合わせて切ってある。測った幅と描いた幅がずれても、添えたファイル名を押し出さないよう表示名のほうを縮める
                    .child(
                        div()
                            .flex_shrink()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(name),
                    )
                    .children(file_name),
            )
            .children(folder)
            .into_any_element()
    }

    fn render_empty(&self) -> AnyElement {
        let text: SharedString = if self.state.apps().is_empty() {
            "アプリが見つかりませんでした".into()
        } else {
            format!(
                "「{}」に一致するアプリはありません",
                self.state.query().trim()
            )
            .into()
        };
        div()
            .id("no-hits")
            .debug_selector(|| "no-hits".into())
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .pt_8()
            .child(div().text_color(rgb(0xb0b0b0)).child(text))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(0x7a7a7a))
                    .child("表示名・ファイル名の一部や、単語の頭文字（例: vsc）でも探せます"),
            )
            .into_any_element()
    }

    fn render_notice(notice: &Notice) -> AnyElement {
        let (bg, border, text) = match notice {
            Notice::Opened(name) => (rgb(0x1f3324), rgb(0x4c9a5c), format!("「{name}」を開いた")),
            Notice::Failed(message) => (rgb(0x3a1f1f), rgb(0xa34848), message.clone()),
        };
        div()
            .id("launcher-notice")
            .debug_selector(|| "launcher-notice".into())
            .mx_3()
            .mb_2()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(text)
            .into_any_element()
    }
}

impl Render for LauncherView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.state.hits().len();
        let rows: Vec<AnyElement> = (0..count).map(|i| self.render_hit(i, window, cx)).collect();

        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::dismiss))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xe6e6e6))
            .font_family(FONT_FAMILY)
            .text_size(px(NAME_SIZE))
            .line_height(px(20.))
            .child(
                div().p_3().border_b_1().border_color(rgb(0x333333)).child(
                    div()
                        .h(px(20. + 16.))
                        .px_2()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(0x4a6fb3))
                        .bg(rgb(0x161616))
                        .child(self.input.clone()),
                ),
            )
            .child(
                div()
                    .id("hits")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.list)
                    .p_2()
                    .flex()
                    .flex_col()
                    .when(count == 0, |list| list.child(self.render_empty()))
                    .children(rows),
            )
            .children(self.notice.as_ref().map(Self::render_notice))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .px_3()
                    .py_1p5()
                    .border_t_1()
                    .border_color(rgb(0x333333))
                    .text_xs()
                    .text_color(rgb(0x8a8a8a))
                    .child(
                        div()
                            .flex_1()
                            .child("↑↓ で選ぶ / Enter で開く / Esc で閉じる"),
                    )
                    .child(format!("{count} 件")),
            )
    }
}

impl Focusable for LauncherView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn real_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// `MYTOOL_SCREEN=launcher` で起動したときの入口。
/// `demo` があれば作り物のアプリ一覧と開いたふりをする偽物で動かし、台本の操作を流す（スクリーンショット用）。
pub fn run(demo: Option<String>) {
    let (apps, opener, steps): (Vec<AppEntry>, Rc<dyn Opener>, Vec<Step>) = match &demo {
        Some(name) => {
            let steps = launcher_demo::scenario(name)
                .unwrap_or_else(|| panic!("MYTOOL_DEMO={name} はランチャーの台本に無い"));
            (FakeApps.apps(), Rc::new(FakeOpener::default()), steps)
        }
        None => {
            let apps = DirSource::standard(real_home().as_deref()).apps();
            (apps, Rc::new(OpenCommand), vec![])
        }
    };
    let home = match &demo {
        Some(_) => Some(PathBuf::from(launcher_demo::HOME)),
        None => real_home(),
    };
    // 窓の置き方は要望入力画面（main.rs）と同じ。デモは前面に出ないパネルにし、人の作業の上に出ないよう画面の外に置く
    let foreground = demo.is_none();

    Application::new().run(move |cx: &mut App| {
        bind_keys(cx);
        let mut bounds = Bounds::centered(None, size(px(640.), px(440.)), cx);
        if !foreground {
            bounds.origin = point(px(-100_000.), px(0.));
        }
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: foreground,
                kind: if foreground {
                    WindowKind::Normal
                } else {
                    WindowKind::PopUp
                },
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    let mut view = LauncherView::new(apps, opener, cx);
                    view.set_home(home);
                    if !foreground {
                        view.keep_open_after_opening();
                    }
                    view.focus_input(window, cx);
                    view.run_script(steps, window, cx);
                    view
                })
            },
        )
        .expect("ウィンドウを開けなかった");
        // 今はランチャーだけを開く起動なので、閉じたら（Esc・アプリを開いた後）アプリごと終える
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        if foreground {
            cx.activate(true);
        }
    });
}
