//! アプリやファイルを名前で探して開くランチャーの画面。絞り込みと並べ方、計算式の答え、ファイルを引くまでの待ち方と古い結果の捨て方、
//! URL を開く行とブラウザで検索する行の出し方、システムの操作の一覧と確かめる状態は `launcher` crate に任せ、ここは描くこととキーの受け取り、時間が来たら索引を引くことだけにする。

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use clipboard_history::Pasteboard;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    HighlightStyle, Hsla, Image, ImageFormat, IntoElement, KeyBinding, ObjectFit, Pixels, Render,
    ScrollHandle, SharedString, StyledText, Subscription, Task, TextRun, Window, actions, div,
    font, img, prelude::*, px, rgb,
};
use launcher::calc::CalcRow;
use launcher::files::{FileHit, FileIndex};
use launcher::fit::{self, ELLIPSIS};
use launcher::icons::{ICON_PIXELS, Icon, IconCache, IconSource};
use launcher::system::{self, SystemAction, SystemRunner};
use launcher::usage::{self, MemoryUsageStore, UsageStore};
use launcher::web::{BrowserOpener, WebRow, WebSettings};
use launcher::{
    AppEntry, FileOpener, Hit, Launcher, MatchedName, Opener, Selected, SystemStep, Target,
};

use crate::screens::ScreenEvent;
use crate::text_area::{self, TextArea};

actions!(
    launcher,
    [
        SelectPrevious,
        SelectNext,
        Confirm,
        Reveal,
        ExpandApps,
        Dismiss
    ]
);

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
        KeyBinding::new("cmd-enter", Reveal, in_input),
        // 「ほかのアプリ」の行を選んでいないときは、入力欄のカーソル移動に譲る（[`LauncherView::expand_apps`]）
        KeyBinding::new("right", ExpandApps, in_input),
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
    ]);
}

/// 画面の下に出す知らせ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// 開いた。常駐の起動では開いたらすぐ画面を隠すので、画面を隠さないデモでだけ目に入る
    Opened(String),
    Failed(String),
    /// 計算式の答えをクリップボードに入れた。中身は入れた文字列。常駐の起動ではすぐ画面を隠すので、デモでだけ目に入る
    Copied(String),
    /// ファイルを Finder で表示した。中身はファイル名。常駐の起動ではすぐ画面を隠すので、デモでだけ目に入る
    Revealed(String),
    /// 打った言葉をブラウザで検索した。中身は言葉。常駐の起動ではすぐ画面を隠すので、デモでだけ目に入る
    Searched(String),
    /// システムの操作を始め、終わるのを待っている。中身は操作の名前
    Running(String),
    /// システムの操作を行った。中身は操作の名前。常駐の起動ではすぐ画面を隠すので、デモでだけ目に入る
    Ran(String),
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
    /// ⌘Enter
    CmdEnter,
    /// →
    Right,
    /// Esc
    Escape,
}

/// 候補の行に出す文字と、強調するバイトの範囲。
/// - 表示名は常に出す。ファイル名で一致したときだけ「Calculator.app」のようにファイル名を添え、強調はファイル名の側に付ける
/// - フォルダは `/Applications`・`/System/Applications` の直下でないアプリにだけ出す（[`AppEntry::folder_label`]）
/// - システムの操作の行は、別名で一致したときだけ別名を添え（「Lock Screen」）、右端に「システム」の札を出す
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowText {
    pub name: (String, Vec<Range<usize>>),
    pub file_name: Option<(String, Vec<Range<usize>>)>,
    pub folder: Option<String>,
    /// 右端に枠で囲んで出す札。システムの操作の行の「システム」
    pub badge: Option<&'static str>,
}

/// 行の左に出すもの。アプリとファイルはアイコン、システムの操作は印
enum RowIcon {
    Image(Icon<Arc<Image>>),
    Mark(&'static str),
}

/// システムの操作の行の右端に出す札
pub const SYSTEM_BADGE: &str = "システム";

/// システムの操作の行で、アイコンの代わりに出す印
pub const SYSTEM_MARK: &str = "⚙";

impl RowText {
    /// ファイルの行。名前と、置き場所を短くした表記（[`FileHit::location_label`]）を出す
    pub fn file(hit: &FileHit, home: Option<&Path>) -> Self {
        Self {
            name: (hit.name.clone(), hit.highlights.clone()),
            file_name: None,
            folder: Some(hit.location_label(home)),
            badge: None,
        }
    }

    /// システムの操作の行
    pub fn system(action: SystemAction, hit: &Hit) -> Self {
        let (name, alias) = match hit.matched {
            MatchedName::Alias(_) => (
                (action.name().to_string(), vec![]),
                Some((
                    system::label(action, hit.matched).to_string(),
                    hit.highlights.clone(),
                )),
            ),
            MatchedName::Name | MatchedName::FileName => {
                ((action.name().to_string(), hit.highlights.clone()), None)
            }
        };
        Self {
            name,
            file_name: alias,
            folder: None,
            badge: Some(SYSTEM_BADGE),
        }
    }

    pub fn new(app: &AppEntry, hit: &Hit, home: Option<&Path>) -> Self {
        let (name, file_name) = match hit.matched {
            MatchedName::Name | MatchedName::Alias(_) => {
                ((app.name.clone(), hit.highlights.clone()), None)
            }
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
            badge: None,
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
    /// 行の左に出すアイコンの一辺。アイコンの無い行（計算の答え・「ほかのアプリ」）も同じ幅を空け、文字の左端をそろえる
    pub const ICON_SIZE: f32 = 22.;
    /// アイコンと文字の間（`gap_3`）
    pub const ICON_GAP: f32 = 12.;
    /// 測った幅と描いた幅の丸めの差で、切った後もはみ出さないための余裕
    pub const SLACK: f32 = 2.;
    /// 札の文字の左右の余白（`px_1`）と枠（`border_1`）
    pub const BADGE_PADDING: f32 = 2. * 4. + 2. * 1.;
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
    /// 開いたアプリの記録の置き場。開くたびに書き込む
    usage_store: Rc<dyn UsageStore>,
    /// 計算式の答えを入れる先
    clipboard: Rc<dyn Pasteboard>,
    input: Entity<TextArea>,
    list: ScrollHandle,
    focus_handle: FocusHandle,
    notice: Option<Notice>,
    /// フォルダを `~` で書くためのホーム。デモでは作り物のホーム
    home: Option<PathBuf>,
    /// ファイルも探すときの、索引と、開く・Finder で表示する部分（[`Self::enable_files`]）
    files: Option<(Rc<dyn FileIndex>, Rc<dyn FileOpener>)>,
    /// URL の行と検索の行を出すときの、検索の URL の雛形と、ブラウザで開く部分（[`Self::enable_web`]）
    web: Option<(String, Rc<dyn BrowserOpener>)>,
    /// システムの操作を行う部分（[`Self::enable_system`]）。無ければ操作の行を出さない
    system: Option<Rc<dyn SystemRunner>>,
    /// 始めて、結果を待っている操作。画面を出し直しても（[`Self::reset`]）下ろさない
    system_running: Option<SystemAction>,
    /// 画面を出し直した回数（[`Self::reset`] で 1 つ増やす）。操作を始めた後に出し直したかを、結果が届いたときに見分ける
    shown: u64,
    /// 後から届いた操作の失敗のうち、利用者がまだ見ていないかもしれないもの。待っている間に画面を閉じていても、
    /// 次に出したときに見せる。見せた・打ち直した・この知らせを出したまま Esc で閉じたら捨てる
    unseen_failure: Option<Notice>,
    /// 行の左に出すアイコンを取り出す部分（[`Self::enable_icons`]）。無ければアイコンの場所を空けるだけにする
    icons: Option<Arc<dyn IconSource>>,
    /// 一度読んだアイコン。画面を隠して出し直しても捨てない
    icon_cache: IconCache<Arc<Image>>,
    /// 打つのが止まるのを待ってからファイルを引くタスク。打つたびに作り直し、前のものは捨てる（捨てると止まる）
    _debounce: Option<Task<()>>,
    _observe: Subscription,
    _script: Option<Task<()>>,
}

impl LauncherView {
    /// 開いた記録をメモリにだけ置いて作る
    pub fn new(
        apps: Vec<AppEntry>,
        opener: Rc<dyn Opener>,
        clipboard: Rc<dyn Pasteboard>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_usage(
            apps,
            opener,
            clipboard,
            Rc::new(MemoryUsageStore::default()),
            cx,
        )
    }

    /// 開いた記録を `usage_store` から読み、よく使うアプリを上に出す。
    /// 読めない・壊れているときは空の記録から始め、次に開いたときに書き直す
    pub fn with_usage(
        apps: Vec<AppEntry>,
        opener: Rc<dyn Opener>,
        clipboard: Rc<dyn Pasteboard>,
        usage_store: Rc<dyn UsageStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        let usage = usage::load_or_fresh(&*usage_store, |e| {
            eprintln!("ランチャーの記録を読めなかったので、空の記録から始める: {e}");
        });
        let input =
            cx.new(|cx| TextArea::new("アプリ・ファイル・操作の名前、計算式、URL を入力", cx));
        let observe = cx.observe(&input, |this, input, cx| {
            // 貼り付けで改行が入っても、1 行の検索語として扱う
            let query = input.read(cx).text().replace('\n', " ");
            if query != this.state.query() {
                let now = cx.background_executor().now();
                let due = this.state.set_query_at(&query, now);
                this.schedule_file_search(due, now, cx);
                this.notice = None;
                // 打ち直したなら、出ていた操作の失敗の知らせは見ている
                this.unseen_failure = None;
                this.list.scroll_to_item(0);
                cx.notify();
            }
        });
        Self {
            state: Launcher::with_usage(apps, usage, SystemTime::now()),
            opener,
            usage_store,
            clipboard,
            input,
            list: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            notice: None,
            home: None,
            files: None,
            web: None,
            system: None,
            system_running: None,
            shown: 0,
            unseen_failure: None,
            icons: None,
            icon_cache: IconCache::default(),
            _debounce: None,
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
        self.home = home.clone();
        if self.files.is_some() {
            self.state.enable_files(home);
        }
    }

    /// ファイルも名前で探すようにする。`index` は打つのが止まってから引き、届いた結果を並べてアプリの候補の下に出す。
    /// ファイルの行で Enter を押すと `opener` で開き、⌘Enter で Finder で表示する
    pub fn enable_files(&mut self, index: Rc<dyn FileIndex>, opener: Rc<dyn FileOpener>) {
        self.files = Some((index, opener));
        self.state.enable_files(self.home.clone());
    }

    /// 打った文字が URL なら一番上に「開く: <URL>」の行を、ほかの言葉なら一番下に「ブラウザで検索: <言葉>」の行を出す。
    /// どちらも Enter で `browser` に URL を渡して開く。検索の URL は `settings` の雛形から作る
    pub fn enable_web(&mut self, settings: WebSettings, browser: Rc<dyn BrowserOpener>) {
        self.state.enable_web(settings.search_url.clone());
        self.web = Some((settings.search_url, browser));
    }

    /// 画面のロック・スリープ・ゴミ箱を空にするなどの操作を、アプリの候補に混ぜて出す。Enter で `runner` に行わせる。
    /// 取り消せない操作は、1 度目の Enter で画面の下に問いを出し、もう一度 Enter で行い、Esc でやめる
    pub fn enable_system(&mut self, runner: Rc<dyn SystemRunner>) {
        self.state.enable_system();
        self.system = Some(runner);
    }

    /// 行の左にアイコンを出すようにする。アイコンは描く行が出たときに別のスレッドで `source` から読み、読めるまでは空きを出す
    pub fn enable_icons(&mut self, source: Arc<dyn IconSource>) {
        self.icons = Some(source);
    }

    /// `path` の行のアイコンの今の状態
    pub fn icon(&self, path: &Path) -> Icon<Arc<Image>> {
        self.icon_cache.get(path)
    }

    /// 描く行（アプリとファイルの候補）のうち、まだ読んでいないアイコンを別のスレッドで読み始める。
    /// 読んでいる途中・読めた・読めなかったパスは [`IconCache`] が返さないので、打ち直すたびに読み直さない
    fn load_icons(&mut self, cx: &mut Context<Self>) {
        let Some(source) = &self.icons else {
            return;
        };
        // システムの操作の行は印を出すので、アイコンを読まない
        let apps = (0..self.state.shown_hit_count())
            .filter_map(|i| self.state.app(&self.state.hits()[i]))
            .map(|app| app.path.as_path());
        let files = self.state.file_hits().iter().map(|f| f.path.as_path());
        let start = self.icon_cache.request(apps.chain(files));
        for path in start {
            let source = source.clone();
            let read_path = path.clone();
            let read = cx
                .background_executor()
                .spawn(async move { source.icon_png(&read_path, ICON_PIXELS) });
            cx.spawn(async move |this, cx| {
                // 読めなかったときは空きのまま出す。知らせは出さない（アイコンが無くても候補は選べる）
                let icon = read
                    .await
                    .ok()
                    .map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)));
                let _ = this.update(cx, |this, cx| {
                    this.icon_cache.deliver(&path, icon);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// `due` に、ファイルを引き始める。前に待っていたものは捨てる。`due` が `None`（引かない検索語）なら待たない
    fn schedule_file_search(
        &mut self,
        due: Option<std::time::Instant>,
        now: std::time::Instant,
        cx: &mut Context<Self>,
    ) {
        let Some(due) = due else {
            self._debounce = None;
            return;
        };
        let wait = due.saturating_duration_since(now);
        self._debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| this.start_file_search(cx));
        }));
    }

    /// 引き始めてよければ索引を引く。結果は後から届くので、UI のスレッドでは待たない。
    /// 届いた結果が今の検索語のものでなければ、[`Launcher::deliver_files`] が捨てる
    fn start_file_search(&mut self, cx: &mut Context<Self>) {
        let Some((index, _)) = &self.files else {
            return;
        };
        let Some(query) = self.state.poll_files(cx.background_executor().now()) else {
            return;
        };
        let found = index.find(&query);
        cx.spawn(async move |this, cx| {
            let result = found.await;
            let _ = this.update(cx, |this, cx| {
                let failed = result.as_ref().err().map(|e| e.to_string());
                if this.state.deliver_files(&query, result) {
                    if let Some(e) = failed {
                        this.notice = Some(Notice::Failed(format!("ファイルを探せなかった: {e}")));
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// 隠していた画面を出し直すときに、前の検索語と知らせを消し、アプリの一覧と開いた記録を読み直す。
    /// 常駐では画面を作り直さないので、ここで読み直さないと、前回開いたアプリが並びに反映されない
    pub fn reset(&mut self, apps: Vec<AppEntry>, cx: &mut Context<Self>) {
        let usage = usage::load_or_fresh(&*self.usage_store, |e| {
            eprintln!("ランチャーの記録を読めなかったので、空の記録から始める: {e}");
        });
        self.state = Launcher::with_usage(apps, usage, SystemTime::now());
        if self.files.is_some() {
            self.state.enable_files(self.home.clone());
        }
        if let Some((template, _)) = &self.web {
            self.state.enable_web(template.clone());
        }
        if self.system.is_some() {
            self.state.enable_system();
        }
        self._debounce = None;
        self.shown += 1;
        // 閉じている間に届いた操作の失敗を見せる。まだ待っているなら、待っていることを出し続ける（結果が届いたら知らせに変わる）
        self.notice = self.unseen_failure.take().or_else(|| {
            self.system_running
                .map(|action| Notice::Running(action.name().to_string()))
        });
        self.input
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        self.list.scroll_to_item(0);
        cx.notify();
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
            Step::CmdEnter => self.reveal(&Reveal, window, cx),
            Step::Right => self.expand_apps(&ExpandApps, window, cx),
            Step::Escape => self.dismiss(&Dismiss, window, cx),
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

    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        if self.composing(cx) {
            return;
        }
        self.confirm_selected(cx);
    }

    fn reveal(&mut self, _: &Reveal, _: &mut Window, cx: &mut Context<Self>) {
        if self.composing(cx) {
            return;
        }
        self.reveal_in_finder(cx);
    }

    /// → を押したとき。「ほかのアプリ」の行を選んでいれば開く。ほかの行では、入力欄のカーソルを右へ動かすのに譲る
    fn expand_apps(&mut self, _: &ExpandApps, _: &mut Window, cx: &mut Context<Self>) {
        if self.composing(cx) || !self.expand_selected_more(cx) {
            cx.propagate();
        }
    }

    /// 「ほかのアプリ」の行を選んでいれば、まとめていたアプリを全部出して `true` を返す。選んでいる位置は動かさないので、
    /// まとめていたアプリの 1 件目を選んだ状態になる
    pub fn expand_selected_more(&mut self, cx: &mut Context<Self>) -> bool {
        if !matches!(self.state.selected_row(), Some(Selected::MoreApps(_))) {
            return false;
        }
        self.state.expand_apps();
        self.reveal_selected(cx);
        true
    }

    /// 選んでいる行で ⌘Enter を押したときの動き。ファイルの行なら Finder で表示する。ほかの行では何もしない
    pub fn reveal_in_finder(&mut self, cx: &mut Context<Self>) {
        let (Some(file), Some((_, opener))) = (self.state.selected_file(), &self.files) else {
            return;
        };
        let name = file.name.clone();
        self.notice = Some(match opener.reveal(&file.path) {
            Ok(()) => {
                cx.emit(ScreenEvent::Done);
                Notice::Revealed(name)
            }
            Err(e) => Notice::Failed(format!("「{name}」を Finder で表示できなかった: {e}")),
        });
        cx.notify();
    }

    fn open_selected_file(&mut self, cx: &mut Context<Self>) {
        let (Some(file), Some((_, opener))) = (self.state.selected_file(), &self.files) else {
            return;
        };
        let name = file.name.clone();
        self.notice = Some(match opener.open_file(&file.path) {
            Ok(()) => {
                cx.emit(ScreenEvent::Done);
                Notice::Opened(name)
            }
            Err(e) => Notice::Failed(format!("「{name}」を開けなかった: {e}")),
        });
        cx.notify();
    }

    /// URL の行か検索の行を選んでいれば、ブラウザで開く
    fn open_selected_web(&mut self, cx: &mut Context<Self>) {
        let Some((_, browser)) = &self.web else {
            return;
        };
        let Some((row, url, result)) = self.state.open_selected_web(&**browser) else {
            return;
        };
        self.notice = Some(match (result, row) {
            (Ok(()), WebRow::Open(url)) => {
                cx.emit(ScreenEvent::Done);
                Notice::Opened(url)
            }
            (Ok(()), WebRow::Search(words)) => {
                cx.emit(ScreenEvent::Done);
                Notice::Searched(words)
            }
            (Err(e), _) => Notice::Failed(format!("「{url}」をブラウザで開けなかった: {e}")),
        });
        cx.notify();
    }

    /// 選んでいる行で Enter を押したときの動き。答えの行ならクリップボードに入れ、アプリやファイルの行なら開き、
    /// URL の行と検索の行ならブラウザで開く
    pub fn confirm_selected(&mut self, cx: &mut Context<Self>) {
        // 操作の失敗の知らせを出したまま次のことを始めたなら、利用者は見ているので、次に出したときにはもう出さない
        if self.unseen_failure.is_some() && self.unseen_failure == self.notice {
            self.unseen_failure = None;
        }
        match self.state.selected_row() {
            Some(Selected::Calc(CalcRow::Answer(answer))) => {
                let text = answer.copied.clone();
                self.clipboard.write_text(&text);
                self.notice = Some(Notice::Copied(text));
                cx.emit(ScreenEvent::Done);
                cx.notify();
            }
            // 答えの出ない式は、入れるものが無い。理由は行に出ている
            Some(Selected::Calc(CalcRow::Problem(_))) | None => {}
            Some(Selected::App(_)) => self.open_selected(cx),
            Some(Selected::File(_)) => self.open_selected_file(cx),
            Some(Selected::Web(_)) => self.open_selected_web(cx),
            Some(Selected::System(_)) => self.run_selected_system(cx),
            Some(Selected::MoreApps(_)) => {
                self.expand_selected_more(cx);
            }
        }
    }

    /// 操作の行で Enter を押したとき。確かめが要る操作は、1 度目は問いを出すだけにし、確かめている間の Enter で始める。
    /// 始めた操作の終わりは UI のスレッドで待たず、結果が届いたら [`Self::finish_system`] で知らせる。
    /// 終わるまでは画面を閉じず、「行っています…」を出す。失敗したときに、閉じた画面の裏で知らせが消えないようにするため
    fn run_selected_system(&mut self, cx: &mut Context<Self>) {
        // 前の操作の結果を待っている間は、Enter の連打で同じ操作を二重に始めない
        if self.system_running.is_some() {
            return;
        }
        let Some(runner) = &self.system else {
            return;
        };
        let Some(step) = self.state.run_selected_system(&**runner) else {
            return;
        };
        match step {
            // 問いは画面の下に出す（[`Self::render_confirmation`]）。前の知らせは問いと紛れるので消す
            SystemStep::Asking(_) => self.notice = None,
            SystemStep::Started(action, run) => {
                self.system_running = Some(action);
                self.notice = Some(Notice::Running(action.name().to_string()));
                let shown = self.shown;
                cx.spawn(async move |this, cx| {
                    let result = run.await;
                    let _ =
                        this.update(cx, |this, cx| this.finish_system(action, shown, result, cx));
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// 始めた操作 `action` の結果が届いた。行えたら記録して画面を閉じ、失敗したら画面の中の知らせに出す。
    /// - 待っている間に打ち直していても、結果はその操作のものとして知らせる（知らせに操作の名前を書く）
    /// - `shown` は始めたときの [`Self::shown`]。その後に画面を出し直していたら、利用者は別のことをしているので、行えても画面を閉じない
    /// - 失敗は、待っている間に画面を閉じていても見えるよう、[`Self::unseen_failure`] にも残す
    fn finish_system(
        &mut self,
        action: SystemAction,
        shown: u64,
        result: std::io::Result<()>,
        cx: &mut Context<Self>,
    ) {
        self.system_running = None;
        match result {
            Ok(()) => {
                // 行えたものだけを数える。保存に失敗しても、行ったことは知らせる
                self.state.record_system(action, SystemTime::now());
                if let Err(e) = self.usage_store.save(self.state.usage()) {
                    eprintln!("ランチャーの記録を保存できなかった: {e}");
                }
                self.notice = Some(Notice::Ran(action.name().to_string()));
                if shown == self.shown {
                    cx.emit(ScreenEvent::Done);
                }
            }
            Err(e) => {
                let failed = Notice::Failed(format!("「{}」を行えなかった: {e}", action.name()));
                self.unseen_failure = Some(failed.clone());
                self.notice = Some(failed);
            }
        }
        cx.notify();
    }

    pub fn open_selected(&mut self, cx: &mut Context<Self>) {
        let Some((app, result)) = self.state.open_selected(&*self.opener) else {
            return;
        };
        match result {
            Ok(()) => {
                // 開けたものだけを数える。保存に失敗しても、開いたことは知らせる
                self.state.record_open(&app, SystemTime::now());
                if let Err(e) = self.usage_store.save(self.state.usage()) {
                    eprintln!("ランチャーの記録を保存できなかった: {e}");
                }
                self.notice = Some(Notice::Opened(app.name));
                cx.emit(ScreenEvent::Done);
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

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        // IME の変換中の Esc は変換の取り消しなので、閉じない
        if self.composing(cx) {
            return;
        }
        // 操作を確かめている間の Esc は、問いを取り下げるだけにして、画面は閉じない
        if self.state.cancel_confirmation() {
            cx.notify();
            return;
        }
        // 操作の失敗の知らせを出したまま閉じたなら、利用者は見ているので、次に出したときにはもう出さない
        if self.unseen_failure.is_some() && self.unseen_failure == self.notice {
            self.unseen_failure = None;
        }
        cx.emit(ScreenEvent::Dismissed);
    }

    /// 候補の行に出す文字。表示名が行の幅に収まらないときは、末尾を「…」にして切る。
    /// gpui 0.2.2 の `text_ellipsis` は、縮められた幅で測り直さないので「…」が出ない。そのため幅を自分で測って切る
    pub fn row_text(&self, index: usize, window: &Window) -> RowText {
        let hit = &self.state.hits()[index];
        let row = match hit.target {
            Target::System(action) => RowText::system(action, hit),
            Target::App(_) => RowText::new(
                self.state.app(hit).expect("アプリの候補"),
                hit,
                self.home.as_deref(),
            ),
        };
        Self::fit_row(row, window)
    }

    /// ファイルの候補の行に出す文字。切り方は [`Self::row_text`] と同じ
    pub fn file_row_text(&self, index: usize, window: &Window) -> RowText {
        Self::fit_row(
            RowText::file(&self.state.file_hits()[index], self.home.as_deref()),
            window,
        )
    }

    fn fit_row(mut row: RowText, window: &Window) -> RowText {
        use row_metrics::*;
        let name_size = px(NAME_SIZE);
        let small = window.rem_size() * SMALL_REM;
        let mut available = f32::from(window.viewport_size().width)
            - 2. * (LIST_PADDING + ROW_PADDING)
            - ICON_SIZE
            - ICON_GAP
            - SLACK;
        if let Some(folder) = &row.folder {
            available -= text_width(window, folder, &[], small) + FOLDER_GAP;
        }
        if let Some(badge) = row.badge {
            available -= text_width(window, badge, &[], small) + BADGE_PADDING + FOLDER_GAP;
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
        let mut width = 2. * (LIST_PADDING + ROW_PADDING)
            + ICON_SIZE
            + ICON_GAP
            + text_width(window, name, bold, px(NAME_SIZE));
        if let Some(folder) = &row.folder {
            width += FOLDER_GAP + text_width(window, folder, &[], small);
        }
        if let Some(badge) = row.badge {
            width += FOLDER_GAP + BADGE_PADDING + text_width(window, badge, &[], small);
        }
        if let Some((file, bold)) = &row.file_name {
            width += FILE_NAME_GAP + text_width(window, file, bold, small);
        }
        width
    }

    /// 答えの行に出す文字と、右端に添える説明。長い知らせが行に収まらないときは、末尾を「…」にして切る（理由は `row_text` と同じ）
    pub fn calc_line(&self, window: &Window) -> Option<(String, &'static str)> {
        let (text, hint) = match self.state.calc()? {
            CalcRow::Answer(answer) => (format!("= {}", answer.shown), "Enter でコピー"),
            CalcRow::Problem(problem) => (problem.to_string(), "計算できない式"),
        };
        // 答えの行の文字は全部太字なので、太字で測る
        Some((Self::fit_line(text, hint, true, window), hint))
    }

    /// URL の行か検索の行に出す文字と、右端に添える説明。長い URL や言葉が行に収まらないときは、末尾を「…」にして切る
    pub fn web_line(&self, window: &Window) -> Option<(String, &'static str)> {
        let row = self.state.web()?;
        let hint = match row {
            WebRow::Open(_) => "Enter でブラウザで開く",
            WebRow::Search(_) => "Enter で検索",
        };
        Some((Self::fit_line(row.label(), hint, false, window), hint))
    }

    /// アイコンの空きと右端の `hint` を除いた幅に `text` が収まらなければ、末尾を「…」にして切る。`bold` なら全部太字で測る
    fn fit_line(mut text: String, hint: &str, bold: bool, window: &Window) -> String {
        use row_metrics::*;
        let name_size = px(NAME_SIZE);
        let small = window.rem_size() * SMALL_REM;
        let available = f32::from(window.viewport_size().width)
            - 2. * (LIST_PADDING + ROW_PADDING)
            - ICON_SIZE
            - ICON_GAP
            - FOLDER_GAP
            - text_width(window, hint, &[], small)
            - SLACK;
        let bold_up_to = |end: usize| -> Vec<Range<usize>> {
            if bold {
                std::iter::once(0..end).collect()
            } else {
                Vec::new()
            }
        };
        let ellipsis = text_width(window, ELLIPSIS, &bold_up_to(ELLIPSIS.len()), name_size);
        let cut = fit::cut_point(&text, available, ellipsis, |end| {
            text_width(window, &text[..end], &bold_up_to(end), name_size)
        });
        if let Some(cut) = cut {
            text.truncate(cut);
            text.push_str(ELLIPSIS);
        }
        text
    }

    /// 計算式の答えか、答えを出せない理由の行。アプリの候補より上に置く
    fn render_calc(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (text, hint) = self.calc_line(window)?;
        let row_index = self.state.row_of_calc()?;
        let selected = self.state.selected_index() == Some(row_index);
        let color = match self.state.calc()? {
            CalcRow::Answer(_) => rgb(0xffffff),
            CalcRow::Problem(_) => rgb(0xf2b8a0),
        };
        Some(
            div()
                .id("calc")
                .debug_selector(|| "calc".into())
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
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.state.select(row_index);
                    this.confirm_selected(cx);
                }))
                // 答えの行の文字は「=」で始まり、それと分かるので、記号は出さずに同じ幅を空ける
                .child(Self::icon_slot("calc-icon".into()))
                .child(
                    div()
                        .debug_selector(|| "calc-text".into())
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(color)
                        .font_weight(FontWeight::BOLD)
                        .child(text),
                )
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(if selected {
                            rgb(0xc5d4ee)
                        } else {
                            rgb(0x8a8a8a)
                        })
                        .child(hint),
                )
                .into_any_element(),
        )
    }

    /// URL を開く行（一番上）か、ブラウザで検索する行（一番下）。左の空きに、何をする行かを表す記号を出す
    fn render_web(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (text, hint) = self.web_line(window)?;
        let (id, row_index, mark) = match self.state.web()? {
            WebRow::Open(_) => ("web-open", self.state.row_of_url()?, "↗"),
            WebRow::Search(_) => ("web-search", self.state.row_of_search()?, "⌕"),
        };
        let selected = self.state.selected_index() == Some(row_index);
        // 一番下の検索の行は、上のアプリやファイルの候補と少し離し、別の種類の行だと分かるようにする
        let gap_above = matches!(self.state.web()?, WebRow::Search(_)) && row_index > 0;
        Some(
            div()
                .id(id)
                .debug_selector(move || id.into())
                .when(gap_above, |row| row.mt_2())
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
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.state.select(row_index);
                    this.confirm_selected(cx);
                }))
                .child(
                    Self::icon_slot(format!("{id}-icon").into())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(if selected {
                            rgb(0xc5d4ee)
                        } else {
                            rgb(0x8a8a8a)
                        })
                        .child(mark),
                )
                .child(
                    div()
                        .debug_selector(move || format!("{id}-text"))
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(rgb(0xffffff))
                        .child(text),
                )
                .child(
                    div()
                        .debug_selector(move || format!("{id}-hint"))
                        .flex_none()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(if selected {
                            rgb(0xc5d4ee)
                        } else {
                            rgb(0x8a8a8a)
                        })
                        .child(hint),
                )
                .into_any_element(),
        )
    }

    fn render_hit(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let row = self.row_text(index, window);
        let hit = &self.state.hits()[index];
        let icon = match self.state.app(hit) {
            Some(app) => RowIcon::Image(self.icon(&app.path)),
            None => RowIcon::Mark(SYSTEM_MARK),
        };
        self.render_row("hit", index, self.state.row_of_hit(index), row, icon, cx)
    }

    fn render_file(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let row = self.file_row_text(index, window);
        let icon = RowIcon::Image(self.icon(&self.state.file_hits()[index].path));
        self.render_row("file", index, self.state.row_of_file(index), row, icon, cx)
    }

    /// アプリかファイルの候補の行。`kind` は要素の名前（`hit-0`・`file-0`）に使う
    fn render_row(
        &self,
        kind: &'static str,
        index: usize,
        row_index: usize,
        row: RowText,
        icon: RowIcon,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.state.selected_index() == Some(row_index);
        let emphasis = HighlightStyle {
            color: Some(rgb(0xffd166).into()),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let styled = |(text, ranges): (String, Vec<Range<usize>>)| {
            StyledText::new(SharedString::new(text))
                .with_highlights(ranges.into_iter().map(move |r| (r, emphasis)))
        };
        let name = styled(row.name);
        let file_name = row.file_name.map(|file| {
            div()
                .debug_selector(move || format!("{kind}-{index}-file-name"))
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
                .debug_selector(move || format!("{kind}-{index}-folder"))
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
        let badge = row.badge.map(|badge| {
            div()
                .debug_selector(move || format!("{kind}-{index}-badge"))
                .flex_none()
                .whitespace_nowrap()
                .px_1()
                .rounded_sm()
                .border_1()
                .border_color(if selected {
                    rgb(0x8fa8d6)
                } else {
                    rgb(0x5a5a5a)
                })
                .text_xs()
                .text_color(if selected {
                    rgb(0xdbe5f7)
                } else {
                    rgb(0xa0a0a0)
                })
                .child(badge)
        });
        div()
            .id((kind, index))
            .debug_selector(move || format!("{kind}-{index}"))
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
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.state.select(row_index);
                this.confirm_selected(cx);
            }))
            .child(match icon {
                RowIcon::Image(icon) => Self::render_icon(format!("{kind}-{index}-icon"), icon),
                RowIcon::Mark(mark) => Self::render_mark(format!("{kind}-{index}-mark"), mark),
            })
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
                            .debug_selector(move || format!("{kind}-{index}-name"))
                            .flex_shrink()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(name),
                    )
                    .children(file_name),
            )
            .children(folder)
            .children(badge)
            .into_any_element()
    }

    /// アプリの候補の残りをまとめた「ほかのアプリ N 件」の行。選んでいなくても開き方が分かるよう、右に「Enter か → で全部出す」をいつも出す
    fn render_more_apps(&self, folded: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row_index = self.state.row_of_more_apps()?;
        let selected = self.state.selected_index() == Some(row_index);
        Some(
            div()
                .id("more-apps")
                .debug_selector(|| "more-apps".into())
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
                // 押すと窓の側にフォーカスが移り、続けて打つことも ↑↓ もできなくなる。開いた後も続けて操作できるよう入力欄へ戻す
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.state.select(row_index);
                    this.confirm_selected(cx);
                    this.focus_input(window, cx);
                }))
                .child(
                    Self::icon_slot("more-apps-icon".into())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(0x8a8a8a))
                        .child("⋯"),
                )
                .child(
                    div()
                        .debug_selector(|| "more-apps-text".into())
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .text_color(if selected {
                            rgb(0xffffff)
                        } else {
                            rgb(0xb0b0b0)
                        })
                        .child(format!("ほかのアプリ {folded} 件")),
                )
                .child(
                    div()
                        .debug_selector(|| "more-apps-hint".into())
                        .flex_none()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(if selected {
                            rgb(0xc5d4ee)
                        } else {
                            rgb(0x8a8a8a)
                        })
                        .child("Enter か → で全部出す"),
                )
                .into_any_element(),
        )
    }

    /// 行の左の、アイコンの大きさの空き。`selector` はテストで探すための名前
    fn icon_slot(selector: SharedString) -> gpui::Div {
        use row_metrics::ICON_SIZE;
        div()
            .debug_selector(move || selector.to_string())
            .flex_none()
            .size(px(ICON_SIZE))
    }

    /// アプリかファイルの行の左のアイコン。読めるまでと読めなかったときは、同じ大きさの空きを出す。
    /// 読めたときは、空きの中に `{selector}-image` という名前の要素で絵を出す
    fn render_icon(selector: String, icon: Icon<Arc<Image>>) -> AnyElement {
        let image = format!("{selector}-image");
        let slot = Self::icon_slot(selector.into());
        match icon {
            Icon::Ready(image_data) => slot
                .child(
                    div()
                        .debug_selector(move || image.clone())
                        .size_full()
                        .child(img(image_data).size_full().object_fit(ObjectFit::Contain)),
                )
                .into_any_element(),
            Icon::Loading | Icon::Missing => slot.into_any_element(),
        }
    }

    /// システムの操作の行の左に、アイコンの代わりに出す印。アプリのアイコンと見分けられるよう、枠の中に記号を置く
    fn render_mark(selector: String, mark: &'static str) -> AnyElement {
        Self::icon_slot(selector.into())
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .border_1()
            .border_color(rgb(0x5a6b8a))
            .bg(rgb(0x26303f))
            .text_color(rgb(0xc5d4ee))
            .child(mark)
            .into_any_element()
    }

    /// 何も打っていないときの、よく使うアプリと残りの見出し
    fn render_section(selector: &'static str, label: &'static str, gap_above: bool) -> AnyElement {
        Self::section(selector, label, gap_above).into_any_element()
    }

    fn section(selector: &'static str, label: &'static str, gap_above: bool) -> gpui::Div {
        div()
            .debug_selector(move || selector.into())
            .when(gap_above, |d| d.mt_2())
            .px_3()
            .pb_1()
            .text_xs()
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(0x9fb4d8))
            .child(label)
    }

    /// アプリの候補の下に出す「ファイル」の見出し。引くのを待っている間と引いている間は、横に小さく「探しています…」と出す
    fn render_files_section(&self, gap_above: bool) -> AnyElement {
        Self::section("section-files", "ファイル", gap_above)
            .flex()
            .flex_row()
            .items_baseline()
            .gap_2()
            .when(self.state.files_searching(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "files-searching".into())
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(0x8a8a8a))
                        .child("探しています…"),
                )
            })
            .into_any_element()
    }

    /// 「ファイル」の見出しを出すか。引かない検索語のときと、引き終えて 1 件も無かったときは出さない
    pub fn shows_files_section(&self) -> bool {
        self.state.files_active()
            && (self.state.files_searching() || !self.state.file_hits().is_empty())
    }

    /// 画面の右下に出す件数。アプリは「ほかのアプリ」の行にまとめた分も数える。システムの操作は「操作 N 件」と分けて数える
    pub fn count_label(&self) -> String {
        let hits = self.state.hits();
        let actions = hits
            .iter()
            .filter(|h| matches!(h.target, Target::System(_)))
            .count();
        let count = hits.len() - actions;
        // システムの操作はアプリと分けて数える。1 件も無ければ今までどおりの書き方にする
        let apps = if actions > 0 {
            format!("アプリ {count} 件・操作 {actions} 件")
        } else {
            format!("アプリ {count} 件")
        };
        // 「=」で始めたときはアプリを探していないので、件数の代わりにそのことを出す
        if self.state.is_calc_only() {
            "「=」で計算だけ".to_string()
        } else if self.state.calc().is_some() {
            // 答えの行は件数に入れない。何の件数かが分かるよう「アプリ」を付ける
            apps
        } else if self.state.files_active() {
            format!("{apps}・ファイル {} 件", self.state.file_hits().len())
        } else if actions > 0 {
            apps
        } else {
            format!("{count} 件")
        }
    }

    /// 候補が 1 つも無いときに出す文と、その下に添えるヒント
    pub fn empty_text(&self) -> (SharedString, &'static str) {
        // 打ちかけの計算式（`(1200+34`）には、アプリが無いことではなく、続きを打てば答えが出ることを伝える
        let expression = launcher::calc::looks_like_expression(self.state.query());
        if expression {
            (
                "計算式の続きを打つと、ここに答えが出ます".into(),
                "「=」で始めると、式の読めない所を出します",
            )
        } else if self.state.apps().is_empty() {
            (
                "アプリが見つかりませんでした".into(),
                "表示名・ファイル名の一部や、単語の頭文字（例: vsc）でも探せます",
            )
        } else if self.state.files_active() {
            (
                format!(
                    "「{}」に一致するアプリとファイルはありません",
                    self.state.query().trim()
                )
                .into(),
                // ファイルは索引が名前の一部に一致するものだけを返すので、頭文字の例は出さない
                "名前の一部でも探せます。アプリは単語の頭文字（例: vsc）でも探せます",
            )
        } else {
            (
                format!(
                    "「{}」に一致するアプリはありません",
                    self.state.query().trim()
                )
                .into(),
                "表示名・ファイル名の一部や、単語の頭文字（例: vsc）でも探せます",
            )
        }
    }

    fn render_empty(&self) -> AnyElement {
        let (text, hint) = self.empty_text();
        div()
            .id("no-hits")
            .debug_selector(|| "no-hits".into())
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .pt_8()
            .child(div().text_color(rgb(0xb0b0b0)).child(text))
            .child(div().text_xs().text_color(rgb(0x7a7a7a)).child(hint))
            .into_any_element()
    }

    /// 1 度目の Enter の後に、画面の下に出す問い。OS のダイアログは出さず、この画面の中で確かめる
    fn render_confirmation(action: SystemAction) -> AnyElement {
        div()
            .id("launcher-confirm")
            .debug_selector(|| "launcher-confirm".into())
            .mx_3()
            .mb_2()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(0xc9a227))
            .bg(rgb(0x3a3220))
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .child(
                div()
                    .debug_selector(|| "launcher-confirm-question".into())
                    .flex_1()
                    .font_weight(FontWeight::BOLD)
                    .child(action.question()),
            )
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(rgb(0xe8d9a8))
                    .child("Enter で行う / Esc でやめる"),
            )
            .into_any_element()
    }

    fn render_notice(notice: &Notice) -> AnyElement {
        let (bg, border, text) = match notice {
            Notice::Opened(name) => (rgb(0x1f3324), rgb(0x4c9a5c), format!("「{name}」を開いた")),
            Notice::Failed(message) => (rgb(0x3a1f1f), rgb(0xa34848), message.clone()),
            Notice::Copied(text) => (
                rgb(0x1f3324),
                rgb(0x4c9a5c),
                format!("答え「{text}」をクリップボードに入れた"),
            ),
            Notice::Revealed(name) => (
                rgb(0x1f3324),
                rgb(0x4c9a5c),
                format!("「{name}」を Finder で表示した"),
            ),
            Notice::Searched(words) => (
                rgb(0x1f3324),
                rgb(0x4c9a5c),
                format!("「{words}」をブラウザで検索した"),
            ),
            Notice::Ran(name) => (rgb(0x1f3324), rgb(0x4c9a5c), format!("「{name}」を行った")),
            Notice::Running(name) => (
                rgb(0x26303f),
                rgb(0x5a6b8a),
                format!("「{name}」を行っています…"),
            ),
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
        self.load_icons(cx);
        let calc = self.render_calc(window, cx);
        let web = self.render_web(window, cx);
        let (url_row, search_row) = match self.state.web() {
            Some(WebRow::Open(_)) => (web, None),
            _ => (None, web),
        };
        // 答えの出ない行では Enter が何もしないので、Enter の説明を出さない
        let keys = match self.state.selected_row() {
            // 操作の結果を待っている間は Enter で操作を始めないので、Enter の説明を出さない
            Some(Selected::System(_)) if self.system_running.is_some() => {
                "↑↓ で選ぶ / 操作が終わるのを待っています / Esc で閉じる"
            }
            Some(Selected::Calc(CalcRow::Answer(_))) => "↑↓ で選ぶ / Enter でコピー / Esc で閉じる",
            Some(Selected::Calc(CalcRow::Problem(_))) => "↑↓ で選ぶ / Esc で閉じる",
            Some(Selected::File(_)) => "Enter で開く / ⌘Enter で Finder に表示 / Esc で閉じる",
            Some(Selected::MoreApps(_)) => {
                "↑↓ で選ぶ / Enter か → で全部のアプリを出す / Esc で閉じる"
            }
            Some(Selected::Web(_)) => "↑↓ で選ぶ / Enter でブラウザで開く / Esc で閉じる",
            Some(Selected::System(_)) if self.state.confirming().is_some() => {
                "Enter で行う / Esc でやめる"
            }
            Some(Selected::System(action)) if action.needs_confirmation() => {
                "↑↓ で選ぶ / Enter で確かめる / Esc で閉じる"
            }
            Some(Selected::System(_)) => "↑↓ で選ぶ / Enter で行う / Esc で閉じる",
            _ => "↑↓ で選ぶ / Enter で開く / Esc で閉じる",
        };
        let count_label = self.count_label();
        let frequent = self.state.frequent_count();
        // 見出しは行と同じ要素の中に入れる。一覧の子の数を候補の数とそろえ、scroll_to_item の番号をずらさない。
        // ファイルの候補があってアプリをまとめているときは、上位だけを行にし、残りは「ほかのアプリ」の 1 行にする
        let mut rows: Vec<AnyElement> = (0..self.state.shown_hit_count())
            .map(|i| {
                let row = self.render_hit(i, window, cx);
                let header = match i {
                    0 if frequent > 0 => Some(("section-frequent", "よく使う")),
                    i if frequent > 0 && i == frequent => Some(("section-rest", "すべて")),
                    _ => None,
                };
                match header {
                    Some((selector, label)) => div()
                        .flex()
                        .flex_col()
                        .child(Self::render_section(selector, label, i > 0))
                        .child(row)
                        .into_any_element(),
                    None => row,
                }
            })
            .collect();
        rows.extend(self.render_more_apps(self.state.folded_count(), cx));
        // ファイルの見出しも、1 件目のファイルの行と同じ要素に入れる（理由は上と同じ）。まだ 1 件も無いときは見出しだけを置く
        let mut pending_header = None;
        if self.shows_files_section() {
            let gap_above = self.state.row_of_file(0) > 0;
            let mut header = Some(self.render_files_section(gap_above));
            for i in 0..self.state.file_hits().len() {
                let row = self.render_file(i, window, cx);
                rows.push(match header.take() {
                    Some(header) => div()
                        .flex()
                        .flex_col()
                        .child(header)
                        .child(row)
                        .into_any_element(),
                    None => row,
                });
            }
            // 1 件も無いときの見出しは、下に検索の行があればその行と同じ要素に入れる（理由は上と同じ）
            match (header, search_row.is_some()) {
                (Some(header), true) => pending_header = Some(header),
                (header, _) => rows.extend(header),
            }
        }
        let no_candidates = !self.state.has_candidates() && !self.shows_files_section();
        // 検索の行の上に「ファイル」の見出しを、下に「一致するものが無い」知らせを、同じ要素の中に置く（理由は上と同じ）
        rows.extend(search_row.map(|row| {
            if pending_header.is_none() && !no_candidates {
                return row;
            }
            div()
                .flex()
                .flex_col()
                .children(pending_header.take())
                .child(row)
                .when(no_candidates, |d| d.child(self.render_empty()))
                .into_any_element()
        }));

        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::reveal))
            .on_action(cx.listener(Self::expand_apps))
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
                    .debug_selector(|| "hits".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.list)
                    .p_2()
                    .flex()
                    .flex_col()
                    .when(
                        self.state.row_count() == 0 && !self.shows_files_section(),
                        |list| list.child(self.render_empty()),
                    )
                    .children(url_row)
                    .children(calc)
                    .children(rows),
            )
            .children(self.state.confirming().map(Self::render_confirmation))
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
                            .debug_selector(|| "launcher-keys".into())
                            .child(keys),
                    )
                    .child(count_label),
            )
    }
}

impl EventEmitter<ScreenEvent> for LauncherView {}

impl Focusable for LauncherView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
