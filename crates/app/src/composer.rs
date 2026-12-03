//! 要望を書いて AI とやり取りし、条件書にする画面。

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use chat_view::Line;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight,
    HighlightStyle, IntoElement, KeyBinding, Render, ScrollHandle, SharedString, StyledText, Task,
    Window, actions, div, linear_color_stop, linear_gradient, point, prelude::*, px, rgb, rgba,
};
use request::place::{FileOpener, OpenCommand, Place};
use request::saved::Library;
use request::trash::Trash;
use request::{
    Ask, AskError, Conversation, Notice, Received, Reply, Role, Ticket, restore_input, store::Store,
};

use hootl::Runs;
use hootl::host::MemoryHost;
use hootl::marks::MemoryLaunchStore;

use crate::asker::Asker;
use crate::text_area::{self, TextArea};

mod saved_list;

use saved_list::SavedList;
pub use saved_list::{LAUNCH_NOTICE, LaunchView, NoLibrary, NoTrash, SavedRow, TRASH_NOTICE};

actions!(composer, [NewRequest, CancelNewRequest]);

const CONTEXT: &str = "Composer";

/// 要望入力画面のキー。入力欄のキーもここでまとめて割り当てる
pub fn bind_keys(cx: &mut App) {
    text_area::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("cmd-n", NewRequest, Some(CONTEXT)),
        KeyBinding::new("escape", CancelNewRequest, Some(CONTEXT)),
    ]);
    saved_list::bind_keys(cx);
}

/// 起動時に自動で流す操作。スクリーンショット用の画面の状態を作るために使う。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Send(String),
    /// 送らずに入力欄へ書く。書きかけの文がある状態を作る
    Type(String),
    Draft,
    /// 次の操作まで間を置く。動画で動きを追えるようにするために使う
    Wait(Duration),
    /// 利用者が一覧を上へ戻して読んでいる状態を作る
    ScrollToTop,
    /// 「新しい発言」の札を押したときと同じく、一覧を最後まで送る
    JumpToLatest,
    /// 見出しの「新しい要望」を押す（⌘N と同じ）
    NewRequest,
    /// 確かめる表示で「片付ける」を押す
    ConfirmNewRequest,
    /// 見出しの「保存した条件書」を押す（⌘O と同じ）
    OpenSavedList,
    /// 一覧の行を選ぶ（上から 0 番目）
    SelectSaved(usize),
    /// 一覧を閉じて会話に戻る（Esc と同じ）
    CloseSavedList,
    /// 一覧で選んでいる条件書をゴミ箱へ移す（⌘⌫ と同じ）
    TrashSaved,
    /// 直前にゴミ箱へ移した条件書を戻す（⌘Z と同じ）
    UndoTrash,
    /// 一覧で選んでいる条件書で回を起動する前に確かめる（⌘R と同じ）
    LaunchSaved,
    /// 起動を確かめる表示で起動する（Enter と同じ）
    ConfirmLaunch,
    /// 起動を確かめる表示を閉じる（Esc と同じ）
    CancelLaunch,
}

/// 回を起動する先が分からないときの起動。テストで本物の設定を読まず、本物のプロセスも走らせないよう、
/// `Composer::new` はこれで始める。設定ファイルが無いので、⌘R では設定の書き方を出す
fn no_runs() -> Runs {
    Runs::new(
        PathBuf::from("hootl/settings.json"),
        None,
        Rc::new(MemoryHost::default()),
        Box::new(MemoryLaunchStore::default()),
    )
    .0
}

/// 会話の背景色。一覧の上端のぼかしもこの色から透明へ変える
const BACKGROUND: u32 = 0x1e1e1e;
/// 本文の行の高さ。空行の高さにも使う
const LINE_HEIGHT: f32 = 19.;
/// 保存の知らせに出す置き場所の表示幅（半角 1・全角 2）。撮影と同じ 760px の窓で、
/// 右の 2 つの操作と並べても 1 行に収まる幅にしている
const PLACE_WIDTH: usize = 56;

pub struct Composer {
    conversation: Conversation,
    asker: Rc<dyn Asker>,
    store: Box<dyn Store>,
    opener: Rc<dyn FileOpener>,
    /// 置き場所の表記で `~` に置き換えるホーム
    home: Option<PathBuf>,
    /// 保存したファイルを開けなかったときの知らせ。どのファイルについてかも覚え、別の保存では出さない
    open_error: Option<(PathBuf, String)>,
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
    /// 片付ける前に確かめる表示を出している
    confirming: bool,
    /// 次に描くときにフォーカスを入れ直す。台本やクリックの処理にはウィンドウが無いので、描くときに移す
    refocus: bool,
    /// 保存した条件書の置き場
    library: Rc<dyn Library>,
    /// 一覧で消した条件書を移すゴミ箱
    trash: Rc<dyn Trash>,
    /// 保存した条件書の一覧を開いているあいだの状態
    saved: Option<SavedList>,
    /// 一覧を開いているあいだのフォーカスの置き場。↑↓・Enter を入力欄でなく一覧で受ける
    saved_focus: FocusHandle,
    /// 一覧の日時の表記で「今日」を決める時計
    now: Rc<dyn Fn() -> SystemTime>,
    /// 一覧の日時の表記で日の区切りを決める、地域の時刻と UTC との差（秒）。本物は OS から取る
    local_offset: Rc<dyn Fn(SystemTime) -> i64>,
    /// 一覧から HOOTL の回を起動する操作と「起動済み」の印
    runs: Runs,
    /// 回の起動を確かめる表示を出しているあいだのフォーカスの置き場。Enter・Esc をその表示で受ける
    launch_focus: FocusHandle,
}

impl Composer {
    pub fn new(asker: Rc<dyn Asker>, store: Box<dyn Store>, cx: &mut Context<Self>) -> Self {
        Self {
            conversation: Conversation::new(),
            asker,
            store,
            opener: Rc::new(OpenCommand),
            home: std::env::var_os("HOME").map(PathBuf::from),
            open_error: None,
            input: cx.new(|cx| TextArea::new("mytool に足したい機能を書く", cx)),
            log: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            script: VecDeque::new(),
            waiting_since: None,
            unread: false,
            _task: None,
            _ticker: None,
            _pause: None,
            confirming: false,
            refocus: false,
            library: Rc::new(NoLibrary),
            trash: Rc::new(NoTrash),
            saved: None,
            saved_focus: cx.focus_handle(),
            now: Rc::new(SystemTime::now),
            local_offset: Rc::new(request::saved::local_offset),
            runs: no_runs(),
            launch_focus: cx.focus_handle(),
        }
    }

    /// 片付ける前に確かめる表示を出しているか
    pub fn is_confirming_new_request(&self) -> bool {
        self.confirming
    }

    /// 「新しい要望」。まだ条件書にしていない会話があれば、片付ける前に画面の中で確かめる
    pub fn new_request(&mut self, cx: &mut Context<Self>) {
        // 回の起動を確かめているあいだは、一覧も会話も片付けない
        if self.confirming || self.is_launch_dialog_open() {
            return;
        }
        // 一覧を開いたまま押されたら、一覧を閉じてから会話を片付ける
        self.close_saved_list(cx);
        if self.conversation.needs_confirm_to_clear() {
            self.confirming = true;
            self.refocus = true;
            cx.notify();
        } else {
            self.clear(cx);
        }
    }

    /// 確かめる表示で「片付ける」
    pub fn confirm_new_request(&mut self, cx: &mut Context<Self>) {
        if self.confirming {
            self.clear(cx);
        }
    }

    /// 確かめる表示で「戻る」。会話はそのまま、入力欄に戻る
    pub fn cancel_new_request(&mut self, cx: &mut Context<Self>) {
        if self.confirming {
            self.confirming = false;
            self.refocus = true;
            cx.notify();
        }
    }

    /// 会話・書きかけの文・知らせを消し、入力欄にフォーカスを戻す。
    /// 待っている返答は札が合わなくなるので、後で届いても捨てられる
    fn clear(&mut self, cx: &mut Context<Self>) {
        self.conversation.clear();
        self.input
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        self.open_error = None;
        self.unread = false;
        self.waiting_since = None;
        self._ticker = None;
        self.confirming = false;
        self.log.set_offset(point(px(0.), px(0.)));
        self.refocus = true;
        cx.notify();
    }

    /// 保存したファイルを開く操作を差し替える。テストで偽物を使うために出す
    pub fn set_opener(&mut self, opener: Rc<dyn FileOpener>) {
        self.opener = opener;
    }

    /// 置き場所の表記で `~` にするホームを差し替える。デモとテストで作り物の場所を使うために出す
    pub fn set_home(&mut self, home: PathBuf) {
        self.home = Some(home);
    }

    /// 保存した条件書のパス。保存の知らせが出ていなければ `None`
    pub fn saved_path(&self) -> Option<&Path> {
        match self.conversation.notice()? {
            Notice::Saved { path, .. } => Some(path),
            Notice::Error(_) => None,
        }
    }

    /// 保存の知らせに出す場所の表記
    pub fn saved_place(&self) -> Option<Place> {
        let path = self.saved_path()?;
        Some(Place::new(path, self.home.as_deref(), PLACE_WIDTH))
    }

    /// 保存したファイルを開けなかったときの知らせ
    pub fn open_error(&self) -> Option<&str> {
        let (path, message) = self.open_error.as_ref()?;
        (self.saved_path() == Some(path)).then_some(message.as_str())
    }

    /// 保存した条件書を Finder で選んだ状態で開く
    pub fn reveal_saved(&mut self, cx: &mut Context<Self>) {
        self.open_saved_with(|opener, path| opener.reveal(path), "Finder で表示", cx);
    }

    /// 保存した条件書を既定のアプリで開く
    pub fn open_saved(&mut self, cx: &mut Context<Self>) {
        self.open_saved_with(|opener, path| opener.open(path), "開く", cx);
    }

    fn open_saved_with(
        &mut self,
        run: impl FnOnce(&dyn FileOpener, &Path) -> std::io::Result<()>,
        action: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.saved_path().map(Path::to_path_buf) else {
            return;
        };
        self.open_error = run(&*self.opener, &path)
            .err()
            .map(|e| (path, format!("「{action}」に失敗した: {e}")));
        cx.notify();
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
        Some(chat_view::waiting_label(pending, elapsed))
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
        chat_view::is_following(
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

    /// 入力欄にフォーカスを入れる。片付ける前に確かめる表示を出しているあいだは、
    /// 打った文字が覆いの裏の入力欄に入って会話が進まないよう、画面そのものに置く。
    /// 保存した条件書の一覧を開いているあいだは、↑↓・Enter を一覧で受けるよう一覧に置く
    pub fn focus_input(&self, window: &mut Window, cx: &mut App) {
        if self.confirming {
            window.focus(&self.focus_handle);
        } else if self.is_launch_dialog_open() {
            window.focus(&self.launch_focus);
        } else if self.saved.is_some() {
            window.focus(&self.saved_focus);
        } else {
            window.focus(&self.input.focus_handle(cx));
        }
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
            Some(Step::Type(text)) => {
                self.input.update(cx, |input, cx| input.set_text(text, cx));
            }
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
            Some(Step::NewRequest) => self.new_request(cx),
            Some(Step::ConfirmNewRequest) => self.confirm_new_request(cx),
            Some(Step::OpenSavedList) => self.open_saved_list(cx),
            Some(Step::SelectSaved(ix)) => self.select_saved(ix, cx),
            Some(Step::CloseSavedList) => self.close_saved_list(cx),
            Some(Step::TrashSaved) => self.trash_selected_saved(cx),
            Some(Step::UndoTrash) => self.undo_trash_saved(cx),
            Some(Step::LaunchSaved) => self.launch_selected_saved(cx),
            Some(Step::ConfirmLaunch) => self.confirm_launch_saved(cx),
            Some(Step::CancelLaunch) => self.cancel_launch_saved(cx),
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
        let ticket = self
            .conversation
            .ticket()
            .expect("問い合わせを作った直後は返答を待っている");
        let reply = self.asker.ask(ask);
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = reply.await;
            let _ = this.update(cx, |this, cx| this.receive(ticket, result, cx));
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

    fn receive(&mut self, ticket: Ticket, result: Result<Reply, AskError>, cx: &mut Context<Self>) {
        let received = self.conversation.receive(ticket, result, &*self.store);
        if received == Received::Discarded {
            // 片付ける前の会話への返答。新しい会話の表示には何も足さない
            return;
        }
        if let Received::Failed { restore } = received {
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

    fn on_new_request(&mut self, _: &NewRequest, _: &mut Window, cx: &mut Context<Self>) {
        self.new_request(cx);
    }

    fn on_cancel_new_request(
        &mut self,
        _: &CancelNewRequest,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_new_request(cx);
    }

    /// 片付ける前に確かめる表示。画面全体を暗くして上に重ね、裏の操作を押せないようにする
    fn render_confirm(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("confirm-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .bg(rgba(0x000000b3))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("confirm")
                    .debug_selector(|| "confirm".into())
                    .w(px(440.))
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(0x4a4a4a))
                    .bg(rgb(0x262626))
                    .shadow_lg()
                    .child(
                        div()
                            .text_color(rgb(0xffffff))
                            .child("この会話を片付けて、新しい要望を始めますか？"),
                    )
                    .child(div().text_color(rgb(0xc8c8c8)).child(
                        "まだ条件書にしていません。片付けると、ここまでの会話と書きかけの文は消え、元に戻せません。",
                    ))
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
                                    .text_color(rgb(0x8a8a8a))
                                    .child("esc で戻る"),
                            )
                            .child(Self::button(
                                "confirm-cancel",
                                "戻る",
                                true,
                                false,
                                cx,
                                Self::cancel_new_request,
                            ))
                            .child(Self::danger_button(
                                "confirm-clear",
                                "片付ける",
                                cx,
                                Self::confirm_new_request,
                            )),
                    ),
            )
    }

    /// 取り消せない操作のボタン。赤くして、ほかのボタンと見分けられるようにする
    fn danger_button(
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        on_click: fn(&mut Self, &mut Context<Self>),
    ) -> AnyElement {
        div()
            .id(id)
            .debug_selector(move || id.into())
            .flex_none()
            .whitespace_nowrap()
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(0xb3403f))
            .text_color(rgb(0xffffff))
            .cursor_pointer()
            .child(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on_click(this, cx)))
            .into_any_element()
    }

    /// AI の返答と条件書は、見出しを太字にし、箇条書きを字下げして並べる。利用者の発言は書いたとおりに出す
    fn render_body(role: Role, text: &str) -> AnyElement {
        if role == Role::User {
            return div()
                .child(SharedString::from(text.to_string()))
                .into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .children(
                chat_view::lines(text)
                    .into_iter()
                    .enumerate()
                    .map(|(ix, line)| match line {
                        Line::Blank => div().h(px(LINE_HEIGHT)),
                        // 見出しの上は空行より少し狭く空けて、下の本文と組に見えるようにする。
                        // 返答の先頭の見出しは、名札のすぐ下なので空けない
                        Line::Heading { text, .. } => div()
                            .when(ix > 0, |heading| heading.pt(px(LINE_HEIGHT * 0.75)))
                            .pb(px(LINE_HEIGHT * 0.25))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(0xffffff))
                            .child(Self::styled_inline(text)),
                        Line::Text(text) => div().child(Self::styled_inline(text)),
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
                            .child(div().flex_1().min_w_0().child(Self::styled_inline(body))),
                    }),
            )
            .into_any_element()
    }

    /// 「`コード`」の部分に背景を敷いて、まわりの文と見分けられるようにする。
    /// 画面全体が等幅の字体なので、字体は変えずに背景と色だけを変える
    fn styled_inline(inline: chat_view::Inline) -> StyledText {
        let code = HighlightStyle {
            color: Some(rgb(0xe6c07b).into()),
            background_color: Some(rgb(0x3a3a3a).into()),
            ..Default::default()
        };
        StyledText::new(inline.text).with_highlights(inline.code.into_iter().map(|r| (r, code)))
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

    fn render_notice(&self, notice: &Notice, cx: &mut Context<Self>) -> AnyElement {
        let frame = |border, bg| {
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
        };
        let missing = match notice {
            Notice::Error(message) => {
                return frame(rgb(0xa34848), rgb(0x3a1f1f))
                    .child(SharedString::from(message.clone()))
                    .into_any_element();
            }
            Notice::Saved { missing, .. } => missing,
        };
        let Some(place) = self.saved_place() else {
            return div().into_any_element();
        };
        // ファイル名を大きく出し、置き場所は短くして下に添える。開く操作は右に並べる
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(0x9fd39a))
                    .child("条件書を保存した"),
            )
            .child(
                div()
                    .debug_selector(|| "saved-file".into())
                    .text_color(rgb(0xffffff))
                    .child(place.file_name),
            )
            .child(
                div()
                    .debug_selector(|| "saved-dir".into())
                    .text_xs()
                    .text_color(rgb(0xb0c8b4))
                    // 幅は全角 2・半角 1 の見積もりで詰めている。画面のフォントでは見積もりとずれうるので、
                    // 収まらなかった分は行の端で切り、右の操作に重ならないようにする
                    .truncate()
                    .child(format!("場所: {}", place.dir)),
            )
            .when(!missing.is_empty(), |text| {
                text.child(
                    div()
                        .text_xs()
                        .text_color(rgb(0xe6c07b))
                        .child(format!("足りない見出し: {}", missing.join(" / "))),
                )
            })
            .children(self.open_error().map(|message| {
                div()
                    .debug_selector(|| "open-error".into())
                    .text_xs()
                    .text_color(rgb(0xff8a8a))
                    .child(message.to_string())
            }));
        frame(rgb(0x4c9a5c), rgb(0x1f3324))
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .child(text)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(Self::button(
                        "reveal",
                        "Finder で表示",
                        true,
                        false,
                        cx,
                        Self::reveal_saved,
                    ))
                    .child(Self::button(
                        "open-file",
                        "開く",
                        true,
                        false,
                        cx,
                        Self::open_saved,
                    )),
            )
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
            .debug_selector(move || id.into())
            .flex_none()
            .whitespace_nowrap()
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 確かめる表示を出しているかどうかで、入力欄か画面そのものかを focus_input が選ぶ
        if std::mem::take(&mut self.refocus) {
            self.focus_input(window, cx);
        }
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
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(0xe6e6e6))
            .font_family("Menlo")
            .text_size(px(13.))
            .line_height(px(LINE_HEIGHT))
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_send))
            .on_action(cx.listener(Self::on_new_request))
            .on_action(cx.listener(Self::on_toggle_saved_list))
            .when(self.confirming, |root| {
                root.on_action(cx.listener(Self::on_cancel_new_request))
            })
            .child(
                div()
                    .debug_selector(|| "header".into())
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .py_1()
                    .border_b_1()
                    .border_color(rgb(0x333333))
                    .child(
                        div()
                            .flex_1()
                            .text_color(rgb(0xb0b0b0))
                            .child("要望を条件書にする"),
                    )
                    .child(self.render_saved_list_button(cx))
                    .child(
                        div()
                            .id("new-request")
                            .debug_selector(|| "new-request".into())
                            .flex_none()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .whitespace_nowrap()
                            .px_2()
                            .py(px(2.))
                            .rounded_md()
                            .bg(rgb(0x2e2e2e))
                            .hover(|s| s.bg(rgb(0x3a3a3a)))
                            .cursor_pointer()
                            .child(div().text_color(rgb(0xe6e6e6)).child("新しい要望"))
                            .child(div().text_xs().text_color(rgb(0x8a8a8a)).child("⌘N"))
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.new_request(cx)),
                            ),
                    ),
            )
            .child(
                // 会話・知らせ・入力欄。保存した条件書の一覧はこの上に重ね、見出しは残す
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.render_log(empty, messages, waiting, unread))
                    .children(
                        self.conversation
                            .notice()
                            .cloned()
                            .map(|notice| self.render_notice(&notice, cx)),
                    )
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
                    .children(self.render_saved_list(cx)),
            )
            .when(self.confirming, |root| root.child(self.render_confirm(cx)))
            .children(self.render_launch_dialog(cx))
    }
}

impl Focusable for Composer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
