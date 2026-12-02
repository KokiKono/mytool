//! クリップボード履歴の画面。履歴の規則は `clipboard_history` にあり、ここは見た目と操作だけを持つ。

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use clipboard_history::{
    History, NEWLINE_MARK, Observed, PREVIEW_CHARS, Pasteboard, preview, relative_time,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, HighlightStyle, IntoElement, KeyBinding, Pixels, Render, ScrollHandle, SharedString,
    StyledText, Subscription, Task, Window, actions, div, prelude::*, px, rgb,
};

use crate::screens::ScreenEvent;
use crate::text_area::{self, TextArea};

actions!(clipboard_history, [Dismiss]);

const CONTEXT: &str = "ClipboardHistory";

/// Esc で画面を隠す。入力欄（TextArea）のキーは `text_area::bind_keys` で別に割り当てる。
/// ここで割り当て直すと、後から足したほうが勝つ gpui の決まりで、ランチャーが上書きした ↑↓ を戻してしまうため
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Dismiss, Some(CONTEXT))]);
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
    clipboard: Rc<dyn Pasteboard>,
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
        clipboard: Rc<dyn Pasteboard>,
        now: Clock,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextArea::new("履歴を検索", cx).single_line());
        let search_changed = cx.observe(&search, |this, search, cx| {
            let (query, composing) = {
                let search = search.read(cx);
                (search.text().to_string(), search.is_composing())
            };
            // 検索は前後の空白を無視するので、空白だけの検索欄は空に戻す。残すと何も絞り込まないまま
            // プレースホルダだけが消え、カーソルが右へずれて、何か入っているのか分からなくなる。
            // 変換中（IME）の空白は確定するまで触らない
            if !query.is_empty() && query.trim().is_empty() && !composing {
                search.update(cx, |search, cx| search.set_text(String::new(), cx));
                return;
            }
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

    /// デモ用。OS からの文字入力（キーボード・IME）を検索欄に入れない。台本は [`TextArea::set_text`] で打つ。
    /// デモは人の作業中に画面の外で動くので、もしデモのウィンドウにキー入力が届いても、人の打鍵を写さない
    pub fn ignore_os_input(&self, cx: &mut App) {
        self.search
            .update(cx, |search, _| search.set_accepts_os_input(false));
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.search.focus_handle(cx));
    }

    /// 隠していた画面を出し直すときに、前の検索語と知らせを消し、一番新しい履歴を選ぶ。
    /// 履歴そのものは隠している間もコピーを覚え続けているので、そのまま残す
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.restored = None;
        self.search
            .update(cx, |search, cx| search.set_text(String::new(), cx));
        self.query.clear();
        self.refresh_matches();
        self.selected = 0;
        self.list.scroll_to_item(0);
        cx.notify();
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
        if self.history.observe(&*self.clipboard, (self.now)()) == Observed::Added {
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
        let Some(text) = self.history.restore(ix, &*self.clipboard, (self.now)()) else {
            return;
        };
        self.restored = Some(text);
        self.refresh_matches();
        // 戻した文字列は検索に合ったまま一番新しくなるので、絞った一覧でも先頭に来る
        self.selected = 0;
        self.list.scroll_to_item(0);
        cx.emit(ScreenEvent::Done);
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

    fn on_dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        // IME の変換中の Esc は変換の取り消しなので、隠さない
        if self.search.read(cx).is_composing() {
            return;
        }
        cx.emit(ScreenEvent::Dismissed);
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
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_dismiss))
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
                    .child("文字で絞り込む / ↑↓ で選ぶ / Enter で戻して閉じる / Esc で閉じる"),
            )
    }
}

impl EventEmitter<ScreenEvent> for ClipboardScreen {}

impl Focusable for ClipboardScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// デモのウィンドウが、キー入力を受けるウィンドウ（key window）にならないようにする。
///
/// gpui のデモのウィンドウ（`WindowKind::PopUp`）は NSPanel で、`canBecomeKeyWindow` が常に YES を返す。
/// そのため、アプリが前面に出ていなくても、OS がこのパネルを key window にすることがある。
/// そうなると、人がほかのアプリで打った文字が画面の外の見えないウィンドウへ吸い込まれて失われる。
/// そこで、このウィンドウだけを、`canBecomeKeyWindow` と `canBecomeMainWindow` が NO を返す子クラスに差し替える
#[cfg(target_os = "macos")]
pub fn never_become_key(window: &Window) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: ns_view は gpui が持つ生きた NSView。差し替え先は今のクラスの子クラスに限り（下で確かめる）、
    // 子クラスは ivar を足さず、メソッドを 2 つ上書きするだけなので、gpui のパネルとしての中身（ivar・dealloc）はそのまま使える
    unsafe {
        let view: &AnyObject = handle.ns_view.cast::<AnyObject>().as_ref();
        let ns_window: *mut AnyObject = msg_send![view, window];
        let Some(ns_window) = ns_window.as_ref() else {
            return;
        };
        // 子クラスの親は最初に呼んだときのクラスで決まる。別のクラスのウィンドウ（GPUIWindow など）で呼ばれたら、
        // 親子関係の無いクラスへ差し替えることになるので、差し替えない
        let current = ns_window.class();
        let never_key = never_key_class(current);
        if never_key.superclass() == Some(current) {
            AnyObject::set_class(ns_window, never_key);
        }
    }
}

#[cfg(target_os = "macos")]
fn never_key_class(
    superclass: &'static objc2::runtime::AnyClass,
) -> &'static objc2::runtime::AnyClass {
    use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
    use objc2::sel;
    use std::sync::OnceLock;

    extern "C-unwind" fn no(_: *mut AnyObject, _: Sel) -> Bool {
        Bool::NO
    }

    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"MytoolNeverKeyPanel", superclass)
            .expect("同じ名前のクラスがすでにある");
        // SAFETY: どちらも引数なしで BOOL を返す NSWindow のメソッドで、型が合っている
        unsafe {
            builder.add_method(
                sel!(canBecomeKeyWindow),
                no as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool,
            );
            builder.add_method(
                sel!(canBecomeMainWindow),
                no as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool,
            );
        }
        builder.register()
    })
}

#[cfg(not(target_os = "macos"))]
pub fn never_become_key(_: &Window) {}

#[cfg(target_os = "macos")]
pub fn system_pasteboard() -> Rc<dyn Pasteboard> {
    Rc::new(clipboard_history::SystemPasteboard)
}

/// macOS 以外ではクリップボードを読まない（このアプリは macOS 用）。
#[cfg(not(target_os = "macos"))]
pub fn system_pasteboard() -> Rc<dyn Pasteboard> {
    Rc::new(clipboard_history::FakePasteboard::default())
}
