//! 要望入力画面の「保存した条件書」（⌘O）。会話の上に重ねて一覧と中身を出し、Esc で会話に戻る。
//! 一覧の集め方・題の取り出し・日時の表記・選択の動きは `request::saved` にあり、ここは描くこととキーの受け取りだけにする。

use std::io;
use std::path::Path;
use std::rc::Rc;
use std::time::SystemTime;

use gpui::{
    AnyElement, App, ClickEvent, Context, IntoElement, KeyBinding, ScrollHandle, SharedString,
    Window, actions, div, point, prelude::*, px, rgb,
};
use request::Role;
use request::place::FileOpener;
use request::saved::{self, Browser, Library, SavedDoc};

use super::{BACKGROUND, Composer};

actions!(
    saved_list,
    [
        ToggleSavedList,
        CloseSavedList,
        SelectPrevious,
        SelectNext,
        OpenSelected,
        RevealSelected,
    ]
);

pub(super) const CONTEXT: &str = "SavedList";

/// 一覧の幅。残りを中身に使う。長い題は折り返し、ファイル名（半角 30 文字ほど）は 1 行に収まる幅にしている
const LIST_WIDTH: f32 = 300.;

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-o", ToggleSavedList, Some(super::CONTEXT)),
        KeyBinding::new("escape", CloseSavedList, Some(CONTEXT)),
        KeyBinding::new("up", SelectPrevious, Some(CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(CONTEXT)),
        KeyBinding::new("ctrl-p", SelectPrevious, Some(CONTEXT)),
        KeyBinding::new("ctrl-n", SelectNext, Some(CONTEXT)),
        KeyBinding::new("enter", OpenSelected, Some(CONTEXT)),
        KeyBinding::new("cmd-enter", RevealSelected, Some(CONTEXT)),
    ]);
}

/// 一覧を開いているあいだの状態。閉じたら捨て、次に開くときは置き場を読み直す
pub(super) struct SavedList {
    /// 一覧を読めなかったときは `Err`
    browser: Result<Browser, String>,
    /// 選んでいる条件書の中身。読めなかったときは `Err`
    preview: Option<Result<String, String>>,
    /// 開く操作に失敗したときの知らせ
    open_error: Option<String>,
    list_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
}

/// 置き場が分からないときの一覧。テストで本物の置き場を読まないよう、`Composer::new` はこれで始める
pub struct NoLibrary;

impl Library for NoLibrary {
    fn list(&self) -> io::Result<Vec<SavedDoc>> {
        Ok(Vec::new())
    }

    fn read(&self, path: &Path) -> io::Result<String> {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} は無い", path.display()),
        ))
    }
}

/// 一覧の 1 行に出すもの。テストで画面の中身を確かめるために出す
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedRow {
    /// 題（「今回の条件:」の前置きは省く）。題の無いファイルと、省くと空になる題は、見分けが付くようファイル名を出す
    pub title: String,
    pub has_title: bool,
    /// 「今日 14:05」「3 日前」のような保存した日時。題の無いファイルは「題なし」と添える
    pub detail: String,
}

impl Composer {
    /// 一覧を読む置き場を差し替える。本物の起動では条件書の保存先、テストとデモでは偽物を使う
    pub fn set_library(&mut self, library: Rc<dyn Library>) {
        self.library = library;
    }

    /// 日時の表記で「今日」を決める時計と、利用者の地域の時刻と UTC との差（秒）を差し替える。
    /// テストで日時と地域を固定し、テストを動かす Mac の時間帯の設定に左右されないようにするために出す
    pub fn set_clock(
        &mut self,
        now: Rc<dyn Fn() -> SystemTime>,
        offset: Rc<dyn Fn(SystemTime) -> i64>,
    ) {
        self.now = now;
        self.local_offset = offset;
    }

    pub fn is_saved_list_open(&self) -> bool {
        self.saved.is_some()
    }

    /// 「保存した条件書」。開いていれば閉じる。片付ける前に確かめる表示を出しているあいだは何もしない
    pub fn toggle_saved_list(&mut self, cx: &mut Context<Self>) {
        if self.saved.is_some() {
            self.close_saved_list(cx);
        } else {
            self.open_saved_list(cx);
        }
    }

    pub fn open_saved_list(&mut self, cx: &mut Context<Self>) {
        if self.confirming || self.saved.is_some() {
            return;
        }
        let browser = self
            .library
            .list()
            .map(Browser::new)
            .map_err(|e| format!("保存した条件書を読めなかった: {e}"));
        self.saved = Some(SavedList {
            browser,
            preview: None,
            open_error: None,
            list_scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
        });
        self.load_preview();
        self.refocus = true;
        cx.notify();
    }

    /// 一覧を閉じて会話に戻る。会話・書きかけの文・一覧の位置はそのまま
    pub fn close_saved_list(&mut self, cx: &mut Context<Self>) {
        if self.saved.take().is_some() {
            self.refocus = true;
            cx.notify();
        }
    }

    /// 一覧の行。開いていなければ空
    pub fn saved_rows(&self) -> Vec<SavedRow> {
        let Some(Ok(browser)) = self.saved.as_ref().map(|s| &s.browser) else {
            return Vec::new();
        };
        let now = (self.now)();
        let offset = (self.local_offset)(now);
        browser
            .docs()
            .iter()
            .map(|doc| {
                let when = saved::saved_label(doc.saved_at, now, offset);
                // 一覧では「今回の条件:」の前置きを省く。右側の中身はファイルのまま出す
                match doc.list_title() {
                    Some(title) => SavedRow {
                        title: title.to_string(),
                        has_title: true,
                        detail: when,
                    },
                    None => SavedRow {
                        title: doc.file_name(),
                        has_title: false,
                        detail: format!("題なし · {when}"),
                    },
                }
            })
            .collect()
    }

    pub fn selected_saved_index(&self) -> Option<usize> {
        self.browser()?.selected_index()
    }

    /// 選んでいる条件書の中身。読めなかったときはその理由
    pub fn saved_preview(&self) -> Option<Result<&str, &str>> {
        match self.saved.as_ref()?.preview.as_ref()? {
            Ok(text) => Some(Ok(text)),
            Err(e) => Some(Err(e)),
        }
    }

    /// 一覧で開く操作に失敗したときの知らせ
    pub fn saved_open_error(&self) -> Option<&str> {
        self.saved.as_ref()?.open_error.as_deref()
    }

    pub fn select_saved(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.change_selection(|b| b.select(ix), cx);
    }

    pub fn select_next_saved(&mut self, cx: &mut Context<Self>) {
        self.change_selection(Browser::select_next, cx);
    }

    pub fn select_previous_saved(&mut self, cx: &mut Context<Self>) {
        self.change_selection(Browser::select_previous, cx);
    }

    /// 選んでいる条件書を既定のアプリで開く
    pub fn open_selected_saved(&mut self, cx: &mut Context<Self>) {
        self.run_on_selected(|opener, path| opener.open(path), "開く", cx);
    }

    /// 選んでいる条件書を Finder で選んだ状態で開く
    pub fn reveal_selected_saved(&mut self, cx: &mut Context<Self>) {
        self.run_on_selected(|opener, path| opener.reveal(path), "Finder で表示", cx);
    }

    fn browser(&self) -> Option<&Browser> {
        self.saved.as_ref()?.browser.as_ref().ok()
    }

    fn change_selection(
        &mut self,
        change: impl FnOnce(&mut Browser) -> bool,
        cx: &mut Context<Self>,
    ) {
        let Some(saved) = self.saved.as_mut() else {
            return;
        };
        let Ok(browser) = saved.browser.as_mut() else {
            return;
        };
        if !change(browser) {
            return;
        }
        let ix = browser.selected_index().unwrap_or_default();
        saved.list_scroll.scroll_to_item(ix);
        saved.preview_scroll.set_offset(point(px(0.), px(0.)));
        saved.open_error = None;
        self.load_preview();
        cx.notify();
    }

    fn load_preview(&mut self) {
        let path = self
            .browser()
            .and_then(Browser::selected)
            .map(|doc| doc.path.clone());
        let preview = path.map(|path| {
            self.library
                .read(&path)
                .map_err(|e| format!("中身を読めなかった: {e}"))
        });
        if let Some(saved) = self.saved.as_mut() {
            saved.preview = preview;
        }
    }

    fn run_on_selected(
        &mut self,
        run: impl FnOnce(&dyn FileOpener, &Path) -> io::Result<()>,
        action: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self
            .browser()
            .and_then(Browser::selected)
            .map(|doc| doc.path.clone())
        else {
            return;
        };
        let error = run(&*self.opener, &path)
            .err()
            .map(|e| format!("「{action}」に失敗した: {e}"));
        if let Some(saved) = self.saved.as_mut() {
            saved.open_error = error;
        }
        cx.notify();
    }

    pub(super) fn on_toggle_saved_list(
        &mut self,
        _: &ToggleSavedList,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_saved_list(cx);
    }

    /// 見出しの「保存した条件書」。開いているあいだは色を変え、押すと閉じる
    pub(super) fn render_saved_list_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.saved.is_some();
        div()
            .id("saved-list-button")
            .debug_selector(|| "saved-list-button".into())
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .whitespace_nowrap()
            .px_2()
            .py(px(2.))
            .rounded_md()
            .bg(if open { rgb(0x2f4f86) } else { rgb(0x2e2e2e) })
            .hover(move |s| s.bg(if open { rgb(0x3a5c96) } else { rgb(0x3a3a3a) }))
            .cursor_pointer()
            .child(div().text_color(rgb(0xe6e6e6)).child("保存した条件書"))
            .child(
                div()
                    .text_xs()
                    .text_color(if open { rgb(0xc8d6f0) } else { rgb(0x8a8a8a) })
                    .child("⌘O"),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_saved_list(cx)))
            .into_any_element()
    }

    /// 会話・知らせ・入力欄の上に重ねる一覧。裏の操作は押せないようにする
    pub(super) fn render_saved_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let saved = self.saved.as_ref()?;
        let body = match &saved.browser {
            Err(message) => Self::render_saved_message("saved-error", message.clone(), &[]),
            Ok(browser) if browser.docs().is_empty() => Self::render_saved_message(
                "saved-empty",
                "保存した条件書はまだありません。".into(),
                &[
                    "esc で会話に戻り、足したい機能を書いて送る",
                    "AI の質問や指摘に答えて、要望を練る",
                    "入力欄の右下の「条件書にする」を押す。保存した条件書は、ここに新しい順に並ぶ",
                ],
            ),
            Ok(browser) => self.render_saved_browser(saved, browser, cx),
        };
        Some(
            div()
                .id("saved-list")
                .debug_selector(|| "saved-list".into())
                .key_context(CONTEXT)
                .track_focus(&self.saved_focus)
                .on_action(cx.listener(|this, _: &CloseSavedList, _, cx| this.close_saved_list(cx)))
                .on_action(
                    cx.listener(|this, _: &SelectPrevious, _, cx| this.select_previous_saved(cx)),
                )
                .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.select_next_saved(cx)))
                .on_action(
                    cx.listener(|this, _: &OpenSelected, _, cx| this.open_selected_saved(cx)),
                )
                .on_action(
                    cx.listener(|this, _: &RevealSelected, _, cx| this.reveal_selected_saved(cx)),
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .bg(rgb(BACKGROUND))
                .flex()
                .flex_col()
                .child(div().flex_1().min_h_0().flex().flex_row().child(body))
                .child(self.render_saved_footer(saved, cx))
                .into_any_element(),
        )
    }

    /// 0 件のときと、一覧を読めなかったときの表示。`steps` があれば、条件書の作り方として番号を付けて並べる
    fn render_saved_message(
        id: &'static str,
        headline: String,
        steps: &[&'static str],
    ) -> AnyElement {
        div()
            .debug_selector(move || id.into())
            .flex_1()
            .min_w_0()
            .p_6()
            .flex()
            .flex_col()
            .justify_center()
            .gap_2()
            .child(div().text_color(rgb(0xe6e6e6)).child(headline))
            .when(!steps.is_empty(), |message| {
                message
                    .child(
                        div()
                            .pt_2()
                            .text_color(rgb(0x9a9a9a))
                            .child("条件書の作り方:"),
                    )
                    .children(steps.iter().enumerate().map(|(ix, step)| {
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
                                    .text_color(rgb(0xc8c8c8))
                                    .child(*step),
                            )
                    }))
            })
            .into_any_element()
    }

    fn render_saved_browser(
        &self,
        saved: &SavedList,
        browser: &Browser,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = browser.selected_index();
        let rows = self.saved_rows().into_iter().enumerate().map(|(ix, row)| {
            let is_selected = selected == Some(ix);
            div()
                .id(("saved-row", ix))
                .debug_selector(move || format!("saved-row-{ix}"))
                .flex_none()
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .when(is_selected, |row| row.bg(rgb(0x2f4f86)))
                .when(!is_selected, |row| row.hover(|s| s.bg(rgb(0x2a2a2a))))
                // 題は切らずに折り返す。似た題が並んでも、最後まで読んで見分けられるようにする
                .child(
                    div()
                        // 題の無い行はファイル名を薄くして、題とは違うと分かるようにする。選んだ行の青の上でも読める明るさにする
                        .text_color(match (row.has_title, is_selected) {
                            (true, _) => rgb(0xffffff),
                            (false, true) => rgb(0xc8d6f0),
                            (false, false) => rgb(0x9a9a9a),
                        })
                        .child(row.title),
                )
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(if is_selected {
                            rgb(0xc8d6f0)
                        } else {
                            rgb(0x8a8a8a)
                        })
                        .child(row.detail),
                )
                // 1 回押すと選び、2 回続けて押すと開く
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    this.select_saved(ix, cx);
                    if event.click_count() >= 2 {
                        this.open_selected_saved(cx);
                    }
                }))
        });
        let list = div()
            .id("saved-rows")
            .debug_selector(|| "saved-rows".into())
            .flex_none()
            .w(px(LIST_WIDTH))
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&saved.list_scroll)
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .border_r_1()
            .border_color(rgb(0x333333))
            .children(rows);
        div()
            .size_full()
            .flex()
            .flex_row()
            .child(list)
            .child(self.render_saved_preview(saved, browser))
            .into_any_element()
    }

    /// 選んでいる条件書の中身。会話の中の条件書と同じく、見出しを太字にし、箇条書きを字下げする
    fn render_saved_preview(&self, saved: &SavedList, browser: &Browser) -> AnyElement {
        let file_name = browser
            .selected()
            .map(SavedDoc::file_name)
            .unwrap_or_default();
        let body = match &saved.preview {
            Some(Ok(text)) if text.trim().is_empty() => div()
                .text_color(rgb(0x7a7a7a))
                .child("（中身が空のファイル）")
                .into_any_element(),
            Some(Ok(text)) => Self::render_body(Role::Assistant, text),
            Some(Err(message)) => div()
                .text_color(rgb(0xff8a8a))
                .child(SharedString::from(message.clone()))
                .into_any_element(),
            None => div().into_any_element(),
        };
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .debug_selector(|| "saved-file-name".into())
                    .flex_none()
                    .px_4()
                    .py_1()
                    .border_b_1()
                    .border_color(rgb(0x333333))
                    .truncate()
                    .text_xs()
                    .text_color(rgb(0x8a8a8a))
                    .child(file_name),
            )
            .child(
                div()
                    .id("saved-preview")
                    .debug_selector(|| "saved-preview".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&saved.preview_scroll)
                    .p_4()
                    .child(body),
            )
            .into_any_element()
    }

    /// 一覧の下の操作の案内と、開く操作
    fn render_saved_footer(&self, saved: &SavedList, cx: &mut Context<Self>) -> AnyElement {
        let can_open = self.browser().and_then(Browser::selected).is_some();
        let hint = if can_open {
            "↑↓ で選ぶ / Enter で開く / ⌘Enter で Finder / esc で戻る"
        } else {
            "esc で会話に戻る"
        };
        div()
            .flex_none()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(rgb(0x333333))
            .flex()
            .flex_col()
            .gap_1()
            .children(saved.open_error.clone().map(|message| {
                div()
                    .debug_selector(|| "saved-open-error".into())
                    .text_xs()
                    .text_color(rgb(0xff8a8a))
                    .child(message)
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(rgb(0x8a8a8a))
                            .child(hint),
                    )
                    .when(can_open, |row| {
                        row.child(Self::button(
                            "saved-reveal",
                            "Finder で表示",
                            true,
                            false,
                            cx,
                            Self::reveal_selected_saved,
                        ))
                        .child(Self::button(
                            "saved-open",
                            "開く",
                            true,
                            true,
                            cx,
                            Self::open_selected_saved,
                        ))
                    }),
            )
            .into_any_element()
    }
}
