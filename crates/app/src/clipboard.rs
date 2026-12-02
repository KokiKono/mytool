//! クリップボード履歴の画面。履歴の規則は `clipboard_history` にあり、ここは見た目と操作だけを持つ。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use clipboard_history::{History, NEWLINE_MARK, PREVIEW_CHARS, preview, relative_time};
use gpui::{
    AnyElement, App, Application, Bounds, ClickEvent, ClipboardItem, Context, Entity, FocusHandle,
    Focusable, HighlightStyle, IntoElement, Pixels, Render, ScrollHandle, SharedString, StyledText,
    Subscription, Task, Window, WindowBounds, WindowKind, WindowOptions, div, point, prelude::*,
    px, rgb, size,
};

use crate::clipboard_demo;
use crate::text_area::{self, TextArea};

/// クリップボードを読む・書く口。本物は OS のクリップボード、テストとデモでは [`FakeClipboard`]。
pub trait Clipboard {
    /// 今の中身が文字列ならそれを返す。画像などは `None`
    fn read(&self, cx: &App) -> Option<String>;
    fn write(&self, text: &str, cx: &mut App);
}

/// OS のクリップボード。
pub struct SystemClipboard;

impl Clipboard for SystemClipboard {
    fn read(&self, cx: &App) -> Option<String> {
        cx.read_from_clipboard().and_then(|item| item.text())
    }

    fn write(&self, text: &str, cx: &mut App) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    }
}

/// 中身を覚えておくだけのクリップボード。本物の中身を読まず、書き換えもしない。
#[derive(Default)]
pub struct FakeClipboard {
    content: RefCell<Option<String>>,
}

impl FakeClipboard {
    pub fn new(content: Option<&str>) -> Self {
        Self {
            content: RefCell::new(content.map(str::to_string)),
        }
    }

    pub fn content(&self) -> Option<String> {
        self.content.borrow().clone()
    }

    /// 利用者がほかのアプリでコピーしたことにする
    pub fn copy(&self, text: &str) {
        *self.content.borrow_mut() = Some(text.to_string());
    }
}

impl Clipboard for FakeClipboard {
    fn read(&self, _: &App) -> Option<String> {
        self.content()
    }

    fn write(&self, text: &str, _: &mut App) {
        self.copy(text);
    }
}

/// 今の時刻を返す。テストとデモでは決まった時刻にする。
pub type Clock = Rc<dyn Fn() -> SystemTime>;

/// クリップボードを見に行く間隔。
pub const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// 行の右端に置く時刻（「23 時間前」まで）の幅と、本文との間。
const AGE_WIDTH: Pixels = px(88.);

/// 一覧の 1 行分の表示。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub preview: String,
    pub age: String,
    pub selected: bool,
}

pub struct ClipboardScreen {
    history: History,
    clipboard: Rc<dyn Clipboard>,
    now: Clock,
    search: Entity<TextArea>,
    query: String,
    /// 検索に合う履歴の位置（新しい順）
    matches: Vec<usize>,
    /// `matches` の中で選んでいる位置
    selected: usize,
    /// 直前にクリップボードへ戻した文字列。画面の下に知らせを出す
    restored: Option<String>,
    list: ScrollHandle,
    focus_handle: FocusHandle,
    _poll: Option<Task<()>>,
    _search_changed: Subscription,
}

impl ClipboardScreen {
    pub fn new(
        history: History,
        clipboard: Rc<dyn Clipboard>,
        now: Clock,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextArea::new("履歴を検索", cx).single_line());
        let search_changed = cx.observe(&search, |this, search, cx| {
            let query = search.read(cx).text().to_string();
            this.set_query(query, cx);
        });
        let matches = history.search("");
        Self {
            history,
            clipboard,
            now,
            search,
            query: String::new(),
            matches,
            selected: 0,
            restored: None,
            list: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _poll: None,
            _search_changed: search_changed,
        }
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn search(&self) -> &Entity<TextArea> {
        &self.search
    }

    pub fn restored(&self) -> Option<&str> {
        self.restored.as_deref()
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.search.focus_handle(cx));
    }

    /// 一定の間隔でクリップボードを見に行き、新しくコピーされた文字列を履歴に入れる。
    pub fn start_polling(&mut self, cx: &mut Context<Self>) {
        self.poll(cx);
        self._poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                if this.update(cx, |this, cx| this.poll(cx)).is_err() {
                    break;
                }
            }
        }));
    }

    /// クリップボードを 1 回見る。相対時刻（「3 分前」）を進めるため、変化が無くても描き直す。
    pub fn poll(&mut self, cx: &mut Context<Self>) {
        let current = self.clipboard.read(cx);
        if self.history.observe(current, (self.now)()) {
            self.refresh_matches();
            self.selected = 0;
        }
        cx.notify();
    }

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        if query == self.query {
            return;
        }
        self.query = query;
        self.refresh_matches();
        self.selected = 0;
        self.list.scroll_to_item(0);
        cx.notify();
    }

    fn refresh_matches(&mut self) {
        self.matches = self.history.search(&self.query);
    }

    /// 表示中の行。
    pub fn rows(&self) -> Vec<Row> {
        let now = (self.now)();
        self.matches
            .iter()
            .enumerate()
            .map(|(i, &ix)| {
                let entry = &self.history.entries()[ix];
                Row {
                    preview: preview(&entry.text, PREVIEW_CHARS),
                    age: relative_time(entry.copied_at, now),
                    selected: i == self.selected,
                }
            })
            .collect()
    }

    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        if self.selected + 1 < self.matches.len() {
            self.selected += 1;
            self.list.scroll_to_item(self.selected);
            cx.notify();
        }
    }

    pub fn select_previous(&mut self, cx: &mut Context<Self>) {
        if self.selected > 0 {
            self.selected -= 1;
            self.list.scroll_to_item(self.selected);
            cx.notify();
        }
    }

    /// 選んでいる行の文字列をクリップボードへ戻す。戻した行は一番上へ移り、選択もそれに付いていく。
    pub fn restore_selected(&mut self, cx: &mut Context<Self>) {
        let Some(&ix) = self.matches.get(self.selected) else {
            return;
        };
        let Some(text) = self.history.restore(ix, (self.now)()) else {
            return;
        };
        self.clipboard.write(&text, cx);
        self.restored = Some(text);
        self.refresh_matches();
        // 戻した文字列は検索に合ったまま一番新しくなるので、絞った一覧でも先頭に来る
        self.selected = 0;
        self.list.scroll_to_item(0);
        cx.notify();
    }

    fn click_row(&mut self, i: usize, cx: &mut Context<Self>) {
        self.selected = i;
        self.restore_selected(cx);
    }

    fn on_up(&mut self, _: &text_area::Up, _: &mut Window, cx: &mut Context<Self>) {
        self.select_previous(cx);
    }

    fn on_down(&mut self, _: &text_area::Down, _: &mut Window, cx: &mut Context<Self>) {
        self.select_next(cx);
    }

    fn on_enter(&mut self, _: &text_area::Newline, _: &mut Window, cx: &mut Context<Self>) {
        self.restore_selected(cx);
    }

    /// 改行の記号を本文より薄くして、文字と見分けやすくする。
    fn styled_preview(preview: String, selected: bool) -> StyledText {
        let mark = HighlightStyle {
            color: Some(
                if selected {
                    rgb(0x9fb6dd)
                } else {
                    rgb(0x6f6f6f)
                }
                .into(),
            ),
            ..Default::default()
        };
        let ranges: Vec<_> = preview
            .match_indices(NEWLINE_MARK)
            .map(|(i, m)| (i..i + m.len(), mark))
            .collect();
        StyledText::new(preview).with_highlights(ranges)
    }

    fn render_row(i: usize, row: Row, cx: &mut Context<Self>) -> AnyElement {
        // 本文は flex の子にすると幅の決まらないまま測られ、gpui が「…」で切らずにはみ出す。
        // 行は普通の積み方にして本文の幅を行の幅から決め、時刻は右端に重ねて置く
        div()
            .id(("row", i))
            .debug_selector(move || format!("row-{i}"))
            .relative()
            .px_3()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .when(row.selected, |d| d.bg(rgb(0x2f4a7a)))
            .when(!row.selected, |d| d.hover(|d| d.bg(rgb(0x2a2a2a))))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.click_row(i, cx)))
            .child(
                div()
                    .mr(AGE_WIDTH)
                    .truncate()
                    .child(Self::styled_preview(row.preview, row.selected)),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_3()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(if row.selected {
                        rgb(0xc8d6f0)
                    } else {
                        rgb(0x8a8a8a)
                    })
                    .child(row.age),
            )
            .into_any_element()
    }

    fn render_empty(&self) -> AnyElement {
        let (selector, title, body): (&'static str, SharedString, &str) = if self.history.is_empty()
        {
            (
                "empty-history",
                "まだ履歴がありません".into(),
                "ほかのアプリで文字列をコピーすると、ここに新しい順に並びます。\n↑↓ で選んで Enter を押すと、その文字列をもう一度クリップボードに入れます。",
            )
        } else {
            (
                "no-match",
                format!("「{}」を含む履歴はありません", self.query.trim()).into(),
                "検索欄の文字を消すと、すべての履歴に戻ります。",
            )
        };
        div()
            .id("empty")
            .debug_selector(|| selector.into())
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .child(div().text_color(rgb(0xd0d0d0)).child(title))
            .child(div().text_color(rgb(0x8a8a8a)).child(body))
            .into_any_element()
    }
}

impl Render for ClipboardScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<AnyElement> = self
            .rows()
            .into_iter()
            .enumerate()
            .map(|(i, row)| Self::render_row(i, row, cx))
            .collect();
        let count = if self.query.trim().is_empty() {
            format!("{} 件", self.history.len())
        } else {
            format!("{} / {} 件", self.matches.len(), self.history.len())
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xe6e6e6))
            .font_family("Menlo")
            .text_size(px(13.))
            .line_height(px(19.))
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_up))
            .on_action(cx.listener(Self::on_down))
            .on_action(cx.listener(Self::on_enter))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(0x333333))
                    .text_color(rgb(0xb0b0b0))
                    .child(div().flex_1().child("クリップボード履歴"))
                    .child(div().id("count").text_color(rgb(0x8a8a8a)).child(count)),
            )
            .child(
                div().px_4().pt_3().pb_2().child(
                    div()
                        .h(px(19. + 16.))
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(0x4a4a4a))
                        .bg(rgb(0x161616))
                        .child(self.search.clone()),
                ),
            )
            .child(
                div()
                    .id("list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.list)
                    .px_2()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .when(rows.is_empty(), |list| list.child(self.render_empty()))
                    .children(rows),
            )
            .children(self.restored.as_ref().map(|text| {
                div()
                    .id("restored")
                    .debug_selector(|| "restored".into())
                    .mx_4()
                    .mt_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(0x4c9a5c))
                    .bg(rgb(0x1f3324))
                    .truncate()
                    .child(format!("クリップボードに戻した: {}", preview(text, 60)))
            }))
            .child(
                div()
                    .px_4()
                    .py_2()
                    .text_xs()
                    .text_color(rgb(0x8a8a8a))
                    .child("文字で絞り込む / ↑↓ で選ぶ / Enter でクリップボードに戻す"),
            )
    }
}

impl Focusable for ClipboardScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// `MYTOOL_SCREEN=clipboard` で起動したときの入口。`demo` があれば作り物の履歴で動かす。
pub fn run(demo: Option<String>) {
    let now: Clock = Rc::new(SystemTime::now);
    let (history, clipboard, steps): (_, Rc<dyn Clipboard>, _) = match &demo {
        Some(name) => {
            let (history, clipboard, steps) = clipboard_demo::scenario(name, SystemTime::now())
                .unwrap_or_else(|| panic!("MYTOOL_DEMO={name} は知らない値"));
            (history, clipboard, steps)
        }
        None => (History::default(), Rc::new(SystemClipboard), vec![]),
    };
    // 要望入力画面（main.rs）と同じく、デモは前面に出さず画面の外に置く
    let foreground = demo.is_none();

    Application::new().run(move |cx: &mut App| {
        text_area::bind_keys(cx);
        let mut bounds = Bounds::centered(None, size(px(640.), px(560.)), cx);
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
                    let mut screen = ClipboardScreen::new(history, clipboard, now, cx);
                    screen.focus_search(window, cx);
                    screen.start_polling(cx);
                    screen.run_script(steps, cx);
                    screen
                })
            },
        )
        .expect("ウィンドウを開けなかった");
        if foreground {
            cx.activate(true);
        }
    });
}
