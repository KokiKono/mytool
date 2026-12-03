//! クリップボード履歴の画面。履歴とピン留めの規則・保存と、画像の縮小は `clipboard_history` にあり、
//! ここは見た目と操作と、縮小画像を裏で作って覚えておくことだけを持つ。行を消す・戻す規則（戻せる時間など）も
//! `clipboard_history::Shelf` にあり、ここは消した直後の案内を出して、時間が来たら消すだけ。
//! 右側のプレビューに出す時刻・文字数の書き方と、検索に一致した部分の位置も `clipboard_history::detail` にある。
//! プレビューの本文をどこで折り返すか（ぶら下げ字下げ・行頭禁則）は `clipboard_history::wrap`、右端のスクロールバーの
//! つまみの位置は `clipboard_history::scrollbar` にあり、ここは字の幅を実際のフォントで測って渡し、決まった行を並べるだけ。
//! ⇧Enter の「整えて戻す」の整え方（`clipboard_history::tidy`）と、書式を覚えるかどうか（`clipboard_history::formatting`）も
//! `clipboard_history` にあり、ここはキーを受けて戻し方を選び、知らせと「書式あり」の印を出すだけ。
//! 種類（すべて・文字・画像・URL）の判定と絞り込みも `clipboard_history::kind` にあり、ここは切り替えを出して
//! Tab・⇧Tab・クリックで選んだ種類を覚えるだけ。

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use clipboard_history::{
    Clip, ClipImage, Content, History, Item, Kind, Listing, Measure, MemoryPinStore, NEWLINE_MARK,
    Observed, PREVIEW_CHARS, Pasteboard, PinStore, RestoreAs, Shelf, Thumb, TimeZone, UNDO_WINDOW,
    VisualLine, char_count_label, copied_at_label, cut_notice, detail_text, match_ranges,
    relative_time, scrollbar, visible_lines, wrap_text,
};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    HighlightStyle, Hsla, Image, ImageFormat, IntoElement, KeyBinding, ObjectFit, Pixels, Render,
    ScrollHandle, SharedString, StyledText, Subscription, Task, TextRun, Window, actions, canvas,
    div, fill, font, img, point, prelude::*, px, rgb, size,
};

use crate::screens::ScreenEvent;
use crate::text_area::{self, TextArea};

actions!(
    clipboard_history,
    [
        Dismiss,
        TogglePin,
        DeleteRow,
        UndoDelete,
        RestoreTidied,
        NextKind,
        PreviousKind
    ]
);

const CONTEXT: &str = "ClipboardHistory";

/// Esc で画面を隠し、⌘P で選んでいる行をピン留めする（もう一度で外す）。⌘⌫ で選んでいる行を消し、
/// 消した直後なら ⌘Z で戻す。⇧Enter で選んでいる行を整えて（書式なしで）戻す。Tab・⇧Tab で絞り込む種類を
/// 次・前へ切り替える。入力欄（TextArea）のキーは
/// `text_area::bind_keys` で別に割り当てる。ここで割り当て直すと、後から足したほうが勝つ gpui の決まりで、
/// ランチャーが上書きした ↑↓ を戻してしまうため
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
        KeyBinding::new("cmd-p", TogglePin, Some(CONTEXT)),
        KeyBinding::new("cmd-backspace", DeleteRow, Some(CONTEXT)),
        KeyBinding::new("cmd-z", UndoDelete, Some(CONTEXT)),
        KeyBinding::new("shift-enter", RestoreTidied, Some(CONTEXT)),
        KeyBinding::new("tab", NextKind, Some(CONTEXT)),
        KeyBinding::new("shift-tab", PreviousKind, Some(CONTEXT)),
    ]);
}

/// 今の時刻を返す。テストとデモでは決まった時刻にする。
pub type Clock = Rc<dyn Fn() -> SystemTime>;

/// クリップボードを見に行く間隔。
pub const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// 左の一覧の幅。窓（幅 640）の残りを右のプレビューにする。一覧の行に 30 字ほど（全角なら 15 字ほど）残しつつ、
/// プレビューにも 1 行 30 字ほど出せる分け方
pub const LIST_WIDTH: Pixels = px(360.);

/// 右のプレビューの、余白（左右 12 ずつ）と区切り線（1）を除いた中身の幅。画像の大きさをここから決める
const DETAIL_INNER_WIDTH: f32 = 640. - 360. - 2. * 12. - 1.;

/// 画面の文字。プレビューの折り返しも、この字の幅で測る
const FONT_FAMILY: &str = "Menlo";
const FONT_SIZE: Pixels = px(13.);
/// 1 行の高さ。プレビューの見た目の行はどれもこの高さにする
const LINE_HEIGHT: Pixels = px(19.);

/// プレビューの本文の周りの余白
const DETAIL_PADDING: f32 = 12.;

/// プレビューの、見えている行の前後に余分に描く行の数。速くスクロールしても端が空いて見えないように
const DETAIL_LINES_MARGIN: usize = 20;

/// プレビューの右端のスクロールバーの太さと、右端からの間。本文の右の余白（12）の中に収める
const SCROLLBAR_WIDTH: f32 = 4.;
const SCROLLBAR_INSET: f32 = 3.;

/// プレビューに出す画像の高さの上限。縦長の画像でも、下の大きさがスクロールせずに見えるように
const DETAIL_IMAGE_MAX_HEIGHT: f32 = 300.;

/// プレビューの画像を作るときの大きさ（枠の 2 倍。Retina の画面でもぼやけないように）
const DETAIL_PIXELS: u32 = 2 * DETAIL_IMAGE_MAX_HEIGHT as u32;

/// 一覧の行の本文に使える幅（時刻とピン留めの印の分を引く前）。一覧の左右の余白（8 ずつ）と、行の左右の余白（12 ずつ）を引いた幅
const ROW_TEXT_WIDTH: Pixels = px(360. - 2. * 8. - 2. * 12.);

/// 行の右端に置く時刻（「23 時間前」まで）の幅と、本文との間。
const AGE_WIDTH: Pixels = px(68.);

/// 書式も覚えた行に出す「書式あり」の印の幅（時刻やピン留めの印との間を含む）
const FORMATTED_WIDTH: Pixels = px(64.);

/// 「書式あり」の印の文字
pub const FORMATTED_MARK: &str = "書式あり";

/// 時刻の左に置く、ピン留めの付け外しの印（「ピン留め」「外す」）の幅。選んでいる行とマウスを載せた行にだけ
/// 場所を空ける（ほかの行は本文をその分長く出す）
const PIN_WIDTH: Pixels = px(70.);

/// 画像の行に出す縮小画像の枠の大きさ。
const THUMB_WIDTH: Pixels = px(64.);
const THUMB_HEIGHT: Pixels = px(40.);

/// 縮小画像を作るときの大きさ（枠の 2 倍。Retina の画面でもぼやけないように）
const THUMB_PIXELS: u32 = 128;

/// 画像の行で ⌘P を押したときの知らせ。
pub const IMAGE_PIN_HINT: &str =
    "画像はピン留めできません。画像は保存せず、アプリを終了すると履歴から消えるためです。";

/// 行を消した直後に、画面の下に出す案内。中身は出さない（消したいパスワードをもう一度見せないため）
pub const DELETED_NOTICE: &str = "消しました  ⌘Z で戻す";

/// 画面の下に出すキーの説明。幅が足りなければ、1 つずつ折り返して次の行へ送る
pub const KEY_HELP: &[&str] = &[
    "↑↓ で選ぶ",
    "Enter で戻して閉じる",
    "⇧Enter で整えて戻す",
    "⌘P でピン留め・外す",
    "⌘⌫ で消す",
    "Tab・⇧Tab で種類を切り替える",
    "Esc で閉じる",
];

/// 画像の縮小画像の、作り終えたかどうか。
#[derive(Clone)]
enum Thumbnail {
    /// 裏で作っている
    Pending,
    Ready(Arc<Image>),
    /// 作れなかった（画像の後ろが欠けているなど）。枠だけを出す
    Failed,
}

/// 右のプレビューの表示。選んでいる行の中身を全部出す
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub body: PreviewBody,
    /// コピーした時刻（「今日 5:17」）
    pub copied_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewBody {
    Text {
        /// 改行もそのまま残した本文（長すぎれば先頭だけ）
        text: String,
        /// 本文の中で検索語に一致した部分（バイトの範囲）
        matches: Vec<std::ops::Range<usize>>,
        /// 「1,234 文字」。切ったときも元の文字数
        count: String,
        /// [`clipboard_history::DETAIL_CHARS_LIMIT`] で切ったなら true
        cut: bool,
    },
    Image {
        hash: u64,
        width: u32,
        height: u32,
        /// 「1280×720」
        size: String,
    },
}

/// 一覧の 1 行分の表示。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub preview: String,
    pub age: String,
    pub selected: bool,
    /// ピン留めの行なら true（「ピン留め」の見出しの下に出る）
    pub pinned: bool,
    /// 画像の行なら、その画像の hash（縮小画像を引く鍵）
    pub image: Option<u64>,
    /// 書式も覚えた行なら true（行に「書式あり」の印を出す）
    pub formatted: bool,
}

/// 直前にクリップボードへ戻した中身と、その戻し方。画面の下に知らせを出す
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restored {
    /// 戻した中身。整えて戻したなら整えた後の文字列
    pub content: Content,
    pub how: RestoredHow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoredHow {
    /// コピーしたときのまま（書式は無かった）
    AsCopied,
    /// コピーしたときのまま、書式も付けた
    WithFormatting,
    /// 整えて、書式を付けずに戻した
    Tidied,
}

impl Restored {
    /// 画面の下に出す知らせ
    pub fn notice(&self) -> String {
        let preview = self.content.preview(60);
        match self.how {
            RestoredHow::AsCopied => format!("クリップボードに戻した: {preview}"),
            RestoredHow::WithFormatting => format!("書式も付けて戻した: {preview}"),
            RestoredHow::Tidied => format!("整えて書式なしで戻した: {preview}"),
        }
    }
}

pub struct ClipboardScreen {
    shelf: Shelf,
    clipboard: Rc<dyn Pasteboard>,
    now: Clock,
    search: Entity<TextArea>,
    query: String,
    /// 絞り込む種類。開き直すと「すべて」に戻す
    kind: Kind,
    /// 検索と種類の両方に合うピン留めと履歴
    matches: Listing,
    /// 上から何行目を選んでいるか（見出しは数えない）
    selected: usize,
    /// 直前にクリップボードへ戻した中身と戻し方。画面の下に知らせを出す
    restored: Option<Restored>,
    /// 操作できなかった理由など、次の操作で消える知らせ（画像の行で ⌘P を押したときなど）
    hint: Option<&'static str>,
    /// 履歴の画像の縮小画像。鍵は画像の hash
    thumbnails: HashMap<u64, Thumbnail>,
    /// プレビューに出す大きめの画像。選んだ画像の分だけ作る。鍵は画像の hash
    detail_images: HashMap<u64, Thumbnail>,
    /// マウスを載せている行。その行の本文はピン留めの印の分だけ短くする
    hovered: Option<usize>,
    /// コピーした時刻を「今日 5:17」の形にするときの地域の時差
    zone: Rc<dyn TimeZone>,
    /// ピン留めを読めなかった・保存できなかったときの知らせ。次に保存できたら消す
    pin_error: Option<String>,
    /// 消した行を戻せる時間が過ぎたら案内を消す。次の行を消すと置き換わる（前の分は捨てる）
    _undo_timer: Option<Task<()>>,
    list: ScrollHandle,
    /// プレビューの本文のスクロール。選び直すと先頭に戻す
    detail: ScrollHandle,
    /// 前に折り返したプレビューの本文。本文も幅も同じなら測り直さない
    wrapped: Option<Wrapped>,
    /// 直前にプレビューで描いた見た目の行の範囲（テスト用）
    drawn_lines: std::ops::Range<usize>,
    /// 直前に描いたスクロールバーのつまみ（テスト用）
    thumb: Rc<Cell<Option<Thumb>>>,
    focus_handle: FocusHandle,
    _poll: Option<Task<()>>,
    _search_changed: Subscription,
}

impl ClipboardScreen {
    /// ピン留めをメモリにだけ置いて開く（テスト用）。
    pub fn new(
        history: History,
        clipboard: Rc<dyn Pasteboard>,
        now: Clock,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_pins(
            history,
            Rc::new(MemoryPinStore::default()),
            clipboard,
            now,
            cx,
        )
    }

    /// ピン留めを `pins` から読んで開く。読めなくても開き、画面の下に知らせを出す
    pub fn with_pins(
        history: History,
        pins: Rc<dyn PinStore>,
        clipboard: Rc<dyn Pasteboard>,
        now: Clock,
        cx: &mut Context<Self>,
    ) -> Self {
        let (shelf, load_error) = Shelf::open(history, pins);
        let search = cx.new(|cx| TextArea::new("ピン留めと履歴を検索", cx).single_line());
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
        let matches = shelf.search("");
        let mut this = Self {
            shelf,
            clipboard,
            now,
            search,
            query: String::new(),
            kind: Kind::All,
            matches,
            selected: 0,
            restored: None,
            hint: None,
            thumbnails: HashMap::new(),
            detail_images: HashMap::new(),
            hovered: None,
            zone: system_time_zone(),
            pin_error: load_error.map(|e| {
                // 退避して作り直すのは、中身を読めないとき（壊れている・知らない形）だけ
                if e.kind() == std::io::ErrorKind::InvalidData {
                    format!("ピン留めを読めませんでした。次にピン留めするとき、壊れたファイルを退避して作り直します（{e}）")
                } else {
                    format!("ピン留めを読めませんでした（{e}）")
                }
            }),
            _undo_timer: None,
            list: ScrollHandle::new(),
            detail: ScrollHandle::new(),
            wrapped: None,
            drawn_lines: 0..0,
            thumb: Rc::new(Cell::new(None)),
            focus_handle: cx.focus_handle(),
            _poll: None,
            _search_changed: search_changed,
        };
        this.refresh_thumbnails(cx);
        this
    }

    /// ピン留めしていない履歴。
    pub fn history(&self) -> &History {
        self.shelf.history()
    }

    pub fn shelf(&self) -> &Shelf {
        &self.shelf
    }

    /// コピーした時刻の日付を区切る地域の時差を変える（テストで決まった時差にする）
    pub fn set_time_zone(&mut self, zone: Rc<dyn TimeZone>) {
        self.zone = zone;
    }

    pub fn pin_error(&self) -> Option<&str> {
        self.pin_error.as_deref()
    }

    pub fn search(&self) -> &Entity<TextArea> {
        &self.search
    }

    /// 直前にクリップボードへ戻した中身（整えて戻したなら整えた後の文字列）
    pub fn restored(&self) -> Option<&Content> {
        self.restored.as_ref().map(|r| &r.content)
    }

    /// 直前にクリップボードへ戻した中身と戻し方
    pub fn restored_how(&self) -> Option<&Restored> {
        self.restored.as_ref()
    }

    pub fn hint(&self) -> Option<&str> {
        self.hint
    }

    /// 消した直後の案内（「消しました ⌘Z で戻す」）を出しているか。消した行を戻せる間だけ出す
    pub fn showing_deleted_notice(&self) -> bool {
        self.shelf.can_undo_delete((self.now)())
    }

    /// 縮小画像を作り終えた画像の hash（テスト用）
    pub fn ready_thumbnails(&self) -> Vec<u64> {
        let mut ready: Vec<_> = self
            .thumbnails
            .iter()
            .filter(|(_, t)| matches!(t, Thumbnail::Ready(_)))
            .map(|(h, _)| *h)
            .collect();
        ready.sort();
        ready
    }

    /// 履歴にある画像の縮小画像を、まだ無いものだけ裏で作る。履歴から消えた画像の縮小画像は捨てる
    fn refresh_thumbnails(&mut self, cx: &mut Context<Self>) {
        let images: Vec<_> = self
            .shelf
            .history()
            .entries()
            .iter()
            .filter_map(|e| e.content.image().cloned())
            .collect();
        self.thumbnails
            .retain(|hash, _| images.iter().any(|i| i.hash() == *hash));
        self.detail_images
            .retain(|hash, _| images.iter().any(|i| i.hash() == *hash));
        for image in images {
            let hash = image.hash();
            if self.thumbnails.contains_key(&hash) {
                continue;
            }
            self.thumbnails.insert(hash, Thumbnail::Pending);
            // 大きな画像を読み解くのは時間がかかるので、画面の動きを止めないよう裏で作る
            let made = cx
                .background_executor()
                .spawn(async move { image.thumbnail(THUMB_PIXELS) });
            cx.spawn(async move |this, cx| {
                let thumbnail = match made.await {
                    Ok(png) => Thumbnail::Ready(Arc::new(Image::from_bytes(ImageFormat::Png, png))),
                    Err(_) => Thumbnail::Failed,
                };
                this.update(cx, |this, cx| {
                    // 作っている間に履歴から消えていれば捨てる
                    if let Some(slot) = this.thumbnails.get_mut(&hash) {
                        *slot = thumbnail;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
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

    /// 隠していた画面を出し直すときに、前の検索語と知らせを消し、種類を「すべて」に戻して、一番新しい履歴を選ぶ。
    /// 履歴そのものは隠している間もコピーを覚え続けているので、そのまま残す
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.restored = None;
        self.hint = None;
        // 隠している間に戻せる時間が過ぎることが多い。出し直したら前の画面で消した行は戻さない
        self.shelf.forget_deleted();
        self._undo_timer = None;
        self.search
            .update(cx, |search, cx| search.set_text(String::new(), cx));
        self.query.clear();
        self.kind = Kind::All;
        self.refresh_matches();
        self.select(0);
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
        // 消してから戻せる時間が過ぎていたら、消した中身を手放す（案内のタイマーが少し早く来たときの取りこぼしも拾う）
        self.shelf.expire_deleted((self.now)());
        if self.shelf.observe(&*self.clipboard, (self.now)()) == Observed::Added {
            self.refresh_matches();
            self.refresh_thumbnails(cx);
            self.selected = 0;
            self.scroll_detail_to_top();
        }
        cx.notify();
    }

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        if query == self.query {
            return;
        }
        self.query = query;
        self.refresh_matches();
        self.select(0);
        cx.notify();
    }

    fn refresh_matches(&mut self) {
        self.matches = self.shelf.search_in(self.kind, &self.query);
    }

    /// 今絞り込んでいる種類
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// 絞り込む種類を `kind` にし、絞り込んだ後の一番上の行を選ぶ
    pub fn set_kind(&mut self, kind: Kind, cx: &mut Context<Self>) {
        self.hint = None;
        self.kind = kind;
        self.refresh_matches();
        self.select(0);
        cx.notify();
    }

    /// 次の種類へ（Tab）
    pub fn next_kind(&mut self, cx: &mut Context<Self>) {
        self.set_kind(self.kind.next(), cx);
    }

    /// 前の種類へ（⇧Tab）
    pub fn previous_kind(&mut self, cx: &mut Context<Self>) {
        self.set_kind(self.kind.previous(), cx);
    }

    /// 上から `row` 行目を選び、見えるところまで送る。
    fn select(&mut self, row: usize) {
        self.selected = row;
        self.list.scroll_to_item(self.child_index(row));
        self.scroll_detail_to_top();
    }

    /// 右のプレビューを `dy`（ピクセル）だけ下へスクロールする（デモとテスト用）。行きすぎた分は描くときに一番下で止まる
    pub fn scroll_preview_by(&mut self, dy: f32, cx: &mut Context<Self>) {
        let offset = self.detail.offset();
        self.detail.set_offset(point(offset.x, offset.y - px(dy)));
        cx.notify();
    }

    /// プレビューを先頭から見せる。前に選んでいた行の途中の位置のまま、別の行の中身を出さないように
    fn scroll_detail_to_top(&self) {
        self.detail.set_offset(point(px(0.), px(0.)));
    }

    /// 上から `row` 行目が、一覧の子要素の何番目か。見出し（「ピン留め」「履歴」）の分だけずれる
    fn child_index(&self, row: usize) -> usize {
        let pinned = self.matches.pinned.len();
        let pin_heading = usize::from(pinned > 0);
        let history_heading = usize::from(row >= pinned);
        row + pin_heading + history_heading
    }

    /// 表示中の行。ピン留めの行が先、履歴の行が後。
    pub fn rows(&self) -> Vec<Row> {
        let now = (self.now)();
        (0..self.matches.len())
            .filter_map(|row| {
                let item = self.matches.get(row)?;
                let (clip, copied_at) = self.shelf.get(item)?;
                Some(Row {
                    preview: clip.preview(PREVIEW_CHARS),
                    age: relative_time(copied_at, now),
                    selected: row == self.selected,
                    pinned: matches!(item, Item::Pinned(_)),
                    image: match clip {
                        Clip::Image(image) => Some(image.hash()),
                        Clip::Text(_) => None,
                    },
                    formatted: self.shelf.has_formatting(item),
                })
            })
            .collect()
    }

    /// 選んでいる行のプレビュー。行が無ければ `None`
    pub fn preview(&self) -> Option<Preview> {
        let item = self.matches.get(self.selected)?;
        let (clip, copied_at) = self.shelf.get(item)?;
        let body = match clip {
            Clip::Text(text) => {
                let detail = detail_text(text);
                PreviewBody::Text {
                    matches: match_ranges(&detail.text, &self.query),
                    text: detail.text,
                    count: char_count_label(text),
                    cut: detail.cut,
                }
            }
            Clip::Image(image) => PreviewBody::Image {
                hash: image.hash(),
                width: image.width(),
                height: image.height(),
                size: image.size_label(),
            },
        };
        Some(Preview {
            body,
            copied_at: copied_at_label(copied_at, (self.now)(), &*self.zone),
        })
    }

    /// 直前に描いたプレビューのスクロールバーのつまみ。中身が収まっていて出していなければ None（テスト用）
    pub fn scrollbar_thumb(&self) -> Option<Thumb> {
        self.thumb.get()
    }

    /// 直前に描いたプレビューの本文の、見た目の行ごとの字下げの幅と文字列（テスト用）
    pub fn preview_lines(&self) -> Vec<(f32, String)> {
        self.wrapped.as_ref().map_or_else(Vec::new, |w| {
            w.lines
                .iter()
                .map(|l| (l.indent, w.text[l.range.clone()].to_string()))
                .collect()
        })
    }

    /// 直前にプレビューで描いた見た目の行の範囲。見えている行の前後だけを描く（テスト用）
    pub fn drawn_preview_lines(&self) -> std::ops::Range<usize> {
        self.drawn_lines.clone()
    }

    /// 前と同じ本文・幅なら前の結果を使い、違えば測り直して折り返す
    fn wrapped_lines(&mut self, text: &str, width: f32, window: &Window) -> Rc<Vec<VisualLine>> {
        if let Some(w) = &self.wrapped
            && w.width == width
            && w.text == text
        {
            return w.lines.clone();
        }
        let lines = Rc::new(wrap_text(text, width, &mut FontMeasure { window }));
        self.wrapped = Some(Wrapped {
            text: text.to_string(),
            width,
            lines: lines.clone(),
        });
        lines
    }

    /// プレビューの画像を作り終えた画像の hash（テスト用）
    pub fn ready_detail_images(&self) -> Vec<u64> {
        let mut ready: Vec<_> = self
            .detail_images
            .iter()
            .filter(|(_, t)| matches!(t, Thumbnail::Ready(_)))
            .map(|(h, _)| *h)
            .collect();
        ready.sort();
        ready
    }

    /// 選んでいる行が画像なら、プレビューに出す大きめの画像を、まだ無ければ裏で作る
    fn request_detail_image(&mut self, cx: &mut Context<Self>) {
        let Some(image) = self
            .matches
            .get(self.selected)
            .and_then(|item| self.shelf.get(item))
            .and_then(|(clip, _)| match clip {
                Clip::Image(image) => Some(image.clone()),
                Clip::Text(_) => None,
            })
        else {
            return;
        };
        let hash = image.hash();
        if self.detail_images.contains_key(&hash) {
            return;
        }
        self.detail_images.insert(hash, Thumbnail::Pending);
        let made = cx
            .background_executor()
            .spawn(async move { ClipImage::thumbnail(&image, DETAIL_PIXELS) });
        cx.spawn(async move |this, cx| {
            let made = match made.await {
                Ok(png) => Thumbnail::Ready(Arc::new(Image::from_bytes(ImageFormat::Png, png))),
                Err(_) => Thumbnail::Failed,
            };
            this.update(cx, |this, cx| {
                // 作っている間に履歴から消えていれば捨てる
                if let Some(slot) = this.detail_images.get_mut(&hash) {
                    *slot = made;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        self.hint = None;
        if self.selected + 1 < self.matches.len() {
            self.select(self.selected + 1);
            cx.notify();
        }
    }

    pub fn select_previous(&mut self, cx: &mut Context<Self>) {
        self.hint = None;
        if self.selected > 0 {
            self.select(self.selected - 1);
            cx.notify();
        }
    }

    /// 選んでいる行の中身（文字列か画像）をクリップボードへ戻す。履歴の行は履歴の一番上へ移り、選択もそれに付いていく。
    /// ピン留めの行は動かない。書式も覚えた行は書式も付けて戻す
    pub fn restore_selected(&mut self, cx: &mut Context<Self>) {
        self.restore_selected_as(RestoreAs::AsCopied, cx);
    }

    /// 選んでいる行を整えて、書式を付けずに戻す（⇧Enter）。画像の行は [`ClipboardScreen::restore_selected`] と同じに戻す
    pub fn restore_selected_tidied(&mut self, cx: &mut Context<Self>) {
        self.restore_selected_as(RestoreAs::Tidied, cx);
    }

    fn restore_selected_as(&mut self, how: RestoreAs, cx: &mut Context<Self>) {
        let Some(item) = self.matches.get(self.selected) else {
            return;
        };
        let formatted = self.shelf.has_formatting(item);
        let Some(content) = self
            .shelf
            .restore_as(item, &*self.clipboard, (self.now)(), how)
        else {
            return;
        };
        let how = match (how, &content) {
            (_, Content::Image(_)) => RestoredHow::AsCopied,
            (RestoreAs::Tidied, Content::Text(_)) => RestoredHow::Tidied,
            (RestoreAs::AsCopied, _) if formatted => RestoredHow::WithFormatting,
            (RestoreAs::AsCopied, _) => RestoredHow::AsCopied,
        };
        self.restored = Some(Restored { content, how });
        self.hint = None;
        self.refresh_matches();
        // 戻した履歴の文字列は検索に合ったまま一番新しくなるので、絞った一覧でも履歴の先頭に来る
        let now_at = match item {
            Item::Pinned(_) => item,
            Item::History(_) => Item::History(0),
        };
        self.select(self.matches.row_of(now_at).unwrap_or(0));
        cx.emit(ScreenEvent::Done);
        cx.notify();
    }

    /// 選んでいる行をピン留めする。ピン留めの行なら外して履歴へ戻す。選択は付け外しした行に付いていく
    pub fn toggle_pin_selected(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.matches.get(self.selected) else {
            return;
        };
        if !self.shelf.can_toggle_pin(item) {
            self.hint = Some(IMAGE_PIN_HINT);
            cx.notify();
            return;
        }
        self.hint = None;
        let Some(toggled) = self.shelf.toggle_pin(item, (self.now)()) else {
            return;
        };
        self.pin_error = toggled.saved.err().map(|e| {
            format!("ピン留めを保存できませんでした。アプリを終了すると元に戻ります（{e}）")
        });
        self.refresh_matches();
        // 外した文字列が上限からあふれて戻らなければ、同じ高さの行を選ぶ
        let row = toggled
            .now
            .and_then(|item| self.matches.row_of(item))
            .unwrap_or(self.selected)
            .min(self.matches.len().saturating_sub(1));
        self.select(row);
        cx.notify();
    }

    /// 選んでいる行を消す。消したあとは同じ高さの行（消した行の次の行。最後の行なら 1 つ上）を選ぶ。
    /// 検索で絞っていれば、絞り込みはそのまま。消した直後は画面の下に案内を出し、⌘Z で戻せる
    pub fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.matches.get(self.selected) else {
            return;
        };
        let now = (self.now)();
        let Some(changed) = self.shelf.delete(item, now) else {
            return;
        };
        if let Some(saved) = changed.saved {
            self.pin_error = saved.err().map(|e| {
                format!("ピン留めを保存できませんでした。アプリを終了すると元に戻ります（{e}）")
            });
        }
        self.restored = None;
        self.hint = None;
        self.refresh_matches();
        self.refresh_thumbnails(cx);
        self.select(self.selected.min(self.matches.len().saturating_sub(1)));
        self._undo_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO_WINDOW).await;
            this.update(cx, |this, cx| {
                if this.shelf.expire_deleted((this.now)()) {
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// 直前に消した行を元の位置に戻し、その行を選ぶ。戻せる時間が過ぎていたら何もしない。
    /// 戻した行が今の検索に合わなければ、選んでいる行はそのまま
    pub fn undo_delete(&mut self, cx: &mut Context<Self>) {
        let Some(changed) = self.shelf.undo_delete((self.now)()) else {
            return;
        };
        if let Some(saved) = changed.saved {
            self.pin_error = saved.err().map(|e| {
                format!("ピン留めを保存できませんでした。アプリを終了すると元に戻ります（{e}）")
            });
        }
        self._undo_timer = None;
        self.hint = None;
        self.refresh_matches();
        self.refresh_thumbnails(cx);
        let row = changed
            .now
            .and_then(|item| self.matches.row_of(item))
            .unwrap_or(self.selected)
            .min(self.matches.len().saturating_sub(1));
        self.select(row);
        cx.notify();
    }

    fn click_row(&mut self, i: usize, cx: &mut Context<Self>) {
        self.selected = i;
        self.restore_selected(cx);
    }

    fn click_pin(&mut self, i: usize, cx: &mut Context<Self>) {
        self.selected = i;
        self.toggle_pin_selected(cx);
    }

    fn on_toggle_pin(&mut self, _: &TogglePin, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_pin_selected(cx);
    }

    fn on_delete_row(&mut self, _: &DeleteRow, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_selected(cx);
    }

    fn on_undo_delete(&mut self, _: &UndoDelete, _: &mut Window, cx: &mut Context<Self>) {
        self.undo_delete(cx);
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

    fn on_restore_tidied(&mut self, _: &RestoreTidied, _: &mut Window, cx: &mut Context<Self>) {
        self.restore_selected_tidied(cx);
    }

    fn on_next_kind(&mut self, _: &NextKind, _: &mut Window, cx: &mut Context<Self>) {
        // IME の変換中の Tab は変換候補を選ぶのに使うので、種類は変えない
        if !self.search.read(cx).is_composing() {
            self.next_kind(cx);
        }
    }

    fn on_previous_kind(&mut self, _: &PreviousKind, _: &mut Window, cx: &mut Context<Self>) {
        if !self.search.read(cx).is_composing() {
            self.previous_kind(cx);
        }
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

    fn render_row(
        i: usize,
        row: Row,
        thumbnail: Option<Thumbnail>,
        hovered: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // 本文は flex の子にすると幅の決まらないまま測られ、gpui が「…」で切らずにはみ出す。
        // 行は普通の積み方にして本文の幅を行の幅から決め、ピン留めの印と時刻は右端に重ねて置く
        let group: SharedString = format!("row-{i}").into();
        let is_image = row.image.is_some();
        // ピン留めの印を見せる行（選んでいる行とマウスを載せた行）だけ、本文を印の手前で切る
        let shows_pin = !is_image && (row.selected || hovered);
        let marks = if shows_pin {
            AGE_WIDTH + PIN_WIDTH
        } else {
            AGE_WIDTH
        };
        let reserve = if row.formatted {
            marks + FORMATTED_WIDTH
        } else {
            marks
        };
        let formatted = row.formatted;
        let selected = row.selected;
        let body = if is_image {
            // 縮小画像を左に、大きさを右に並べる。文字は短いので flex にしてもはみ出さない
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(Self::render_thumbnail(i, thumbnail, row.selected))
                .child(div().child(row.preview))
                .into_any_element()
        } else {
            Self::styled_preview(row.preview, row.selected).into_any_element()
        };
        div()
            .id(("row", i))
            .debug_selector(move || format!("row-{i}"))
            .group(group.clone())
            .relative()
            .px_3()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .when(row.selected, |d| d.bg(rgb(0x2f4a7a)))
            .when(!row.selected, |d| d.hover(|d| d.bg(rgb(0x2a2a2a))))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.click_row(i, cx)))
            // マウスを載せた行は、ピン留めの印が本文に重ならないよう本文を短くする。gpui のマウスを載せたときの
            // 見た目（hover）は配置を決めた後に効くので、幅を変えるには載せている行を覚えて描き直す
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let now = if *hovered {
                    Some(i)
                } else {
                    this.hovered.filter(|h| *h != i)
                };
                if now != this.hovered {
                    this.hovered = now;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .id(("row-text", i))
                    .debug_selector(move || format!("row-text-{i}"))
                    // 幅は決め打ちにする。gpui は折り返さない文字列の大きさを最初に測った値で使い回すので、
                    // 一覧を横に並べた配置では幅の決まらないまま測られ、「…」が付かずに文字の途中で切れる
                    .w(ROW_TEXT_WIDTH - reserve)
                    .truncate()
                    .child(body),
            )
            // 書式も覚えた行は、時刻（とピン留めの印）の左に「書式あり」の印を出す
            .when(formatted, |d| {
                d.child(Self::render_formatted_mark(i, marks, selected))
            })
            // 画像はピン留めできないので、付け外しの印を出さない
            .when(!is_image, |d| {
                d.child(Self::render_pin_mark(
                    i,
                    row.pinned,
                    row.selected,
                    group,
                    cx,
                ))
            })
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
                    .child(
                        div()
                            .id(("age", i))
                            .debug_selector(move || format!("age-{i}"))
                            .child(row.age),
                    ),
            )
            .into_any_element()
    }

    /// 書式も覚えた行に出す「書式あり」の印。右端から `right` だけ離して置く（時刻とピン留めの印の左）
    fn render_formatted_mark(i: usize, right: Pixels, selected: bool) -> AnyElement {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(right)
            .w(FORMATTED_WIDTH)
            .flex()
            .items_center()
            .justify_end()
            .child(
                div()
                    .id(("formatted", i))
                    .debug_selector(move || format!("formatted-{i}"))
                    .px_1()
                    .rounded_sm()
                    .text_xs()
                    .line_height(px(16.))
                    .when(selected, |d| d.bg(rgb(0x4a6596)).text_color(rgb(0xe6eefc)))
                    .when(!selected, |d| d.bg(rgb(0x3a3530)).text_color(rgb(0xd8c8a8)))
                    .child(FORMATTED_MARK),
            )
            .into_any_element()
    }

    /// 画像の行の左に出す縮小画像。縦横の比を保って枠に収め、余りは枠の地の色にする。
    /// 作っている間と作れなかったときは枠だけを出す
    fn render_thumbnail(i: usize, thumbnail: Option<Thumbnail>, selected: bool) -> AnyElement {
        let frame = div()
            .id(("thumb", i))
            .debug_selector(move || format!("thumb-{i}"))
            .flex_none()
            .w(THUMB_WIDTH)
            .h(THUMB_HEIGHT)
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .border_1()
            .border_color(if selected {
                rgb(0x8fa9d6)
            } else {
                rgb(0x4a4a4a)
            })
            .bg(rgb(0x121212))
            .overflow_hidden();
        match thumbnail {
            Some(Thumbnail::Ready(image)) => frame
                .child(img(image).size_full().object_fit(ObjectFit::Contain))
                .into_any_element(),
            _ => frame.into_any_element(),
        }
    }

    /// 行の右に出す、ピン留めの付け外しの印。選んでいる行と、マウスを載せた行にだけ見せる。
    /// 押すと行をクリックしたこと（クリップボードへ戻す）にはせず、付け外しだけをする
    fn render_pin_mark(
        i: usize,
        pinned: bool,
        selected: bool,
        group: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = if pinned { "外す" } else { "ピン留め" };
        let (text, border) = if selected {
            (rgb(0xe6eefc), rgb(0x8fa9d6))
        } else {
            (rgb(0xb0b0b0), rgb(0x5a5a5a))
        };
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(AGE_WIDTH)
            .w(PIN_WIDTH)
            .flex()
            .items_center()
            .justify_end()
            .child(
                div()
                    .id(("pin", i))
                    .debug_selector(move || format!("pin-{i}"))
                    .px_1p5()
                    .rounded_sm()
                    .border_1()
                    .text_xs()
                    .line_height(px(16.))
                    .when(selected, |d| d.text_color(text).border_color(border))
                    .when(!selected, |d| {
                        d.text_color(gpui::transparent_black())
                            .border_color(gpui::transparent_black())
                            .group_hover(group, move |d| d.text_color(text).border_color(border))
                    })
                    .hover(|d| d.bg(rgb(0x3a3a3a)).text_color(rgb(0xffffff)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.click_pin(i, cx);
                    }))
                    .child(label),
            )
            .into_any_element()
    }

    /// 検索欄の右の「すべて / 文字 / 画像 / URL」の切り替え。選んでいるものは選んでいる行と同じ青で塗る
    fn render_kinds(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("kinds")
            .debug_selector(|| "kinds".into())
            .flex_none()
            .flex()
            .flex_row()
            .p_0p5()
            .gap_0p5()
            .rounded_md()
            .border_1()
            .border_color(rgb(0x4a4a4a))
            .bg(rgb(0x161616))
            .children(Kind::ORDER.iter().enumerate().map(|(i, &kind)| {
                let selected = kind == self.kind;
                div()
                    .id(("kind", i))
                    .debug_selector(move || format!("kind-{i}"))
                    .px_2p5()
                    .py_0p5()
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(rgb(0x2f4a7a)).text_color(rgb(0xffffff)))
                    .when(!selected, |d| {
                        d.text_color(rgb(0xa0a0a0))
                            .hover(|d| d.bg(rgb(0x2a2a2a)).text_color(rgb(0xe6e6e6)))
                    })
                    // 押すと検索欄からフォーカスが外れるので戻す。続けて打った文字と Tab が検索欄に効くように
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_kind(kind, cx);
                        this.focus_search(window, cx);
                    }))
                    .child(kind.label())
                    .into_any_element()
            }))
            .into_any_element()
    }

    /// 「ピン留め」「履歴」の見出し。
    fn render_heading(id: &'static str, title: &'static str) -> AnyElement {
        div()
            .id(id)
            .debug_selector(move || id.into())
            .px_3()
            .pt_2()
            .pb_0p5()
            .text_xs()
            .text_color(rgb(0x9a9a9a))
            .child(title)
            .into_any_element()
    }

    /// ピン留めはあるが履歴がまだ無いとき（起動した直後など）に、履歴の見出しの下に出す一言。
    fn render_no_history() -> AnyElement {
        div()
            .id("no-history")
            .debug_selector(|| "no-history".into())
            .px_3()
            .py_1()
            .text_color(rgb(0x8a8a8a))
            .child("まだ履歴がありません。ほかのアプリで文字列や画像をコピーすると、ここに新しい順に並びます。")
            .into_any_element()
    }

    /// 一覧に出す行が 1 つも無いときの、目印（debug_selector）・見出し・説明
    pub fn empty_message(&self) -> (&'static str, SharedString, &'static str) {
        let empty = self.shelf.history().is_empty() && self.shelf.pins().is_empty();
        if empty {
            (
                "empty-history",
                "まだ履歴がありません".into(),
                "ほかのアプリで文字列や画像をコピーすると、ここに新しい順に並びます。\n↑↓ で選んで Enter を押すと、それをもう一度クリップボードに入れます。⇧Enter なら前後の空白と書式を除いて入れます。⌘P で文字列を上に固定（ピン留め）できます。",
            )
        } else if self.kind != Kind::All {
            let label = self.kind.label();
            let query = self.query.trim();
            let title = if query.is_empty() {
                format!("この種類（{label}）の行はありません")
            } else {
                format!("この種類（{label}）で「{query}」を含む行はありません")
            };
            let body = match self.kind {
                Kind::Image if !query.is_empty() => {
                    "画像の行は、検索欄に「画像」と打ったときだけ当たります。検索欄の文字を消すと、すべての画像の行に戻ります。"
                }
                _ => "Tab・⇧Tab で種類を切り替えるか、上の「すべて」を押すと、ほかの行も出ます。",
            };
            ("no-kind-match", title.into(), body)
        } else {
            (
                "no-match",
                format!("「{}」を含むピン留めと履歴はありません", self.query.trim()).into(),
                "画像は「画像」で探せます。検索欄の文字を消すと、すべてのピン留めと履歴に戻ります。",
            )
        }
    }

    fn render_empty(&self) -> AnyElement {
        let (selector, title, body) = self.empty_message();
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

    fn render_notice(id: &'static str, border: u32, bg: u32, text: String) -> AnyElement {
        div()
            .id(id)
            .debug_selector(move || id.into())
            .mx_4()
            .mt_2()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(border))
            .bg(rgb(bg))
            .truncate()
            .child(text)
            .into_any_element()
    }

    /// 右のプレビュー。選んでいる行の中身を全部出し、下にコピーした時刻と文字数（画像なら出さない）を出す。
    /// 中身が長ければプレビューの中だけでスクロールする。行が無ければ枠だけを出す
    fn render_detail(&mut self, window: &Window) -> AnyElement {
        let pane = div()
            .id("detail")
            .debug_selector(|| "detail".into())
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(rgb(0x333333))
            .bg(rgb(0x1a1a1a));
        let Some(preview) = self.preview() else {
            return pane.into_any_element();
        };
        let (content, count, cut) = match preview.body {
            PreviewBody::Text {
                text,
                matches,
                count,
                cut,
            } => (
                self.render_detail_text(text, matches, window),
                Some(count),
                cut,
            ),
            PreviewBody::Image {
                hash,
                width,
                height,
                size,
            } => {
                // 大きめの画像を作り終えるまでは、一覧の縮小画像を引き伸ばして出しておく
                let image = match self.detail_images.get(&hash) {
                    Some(Thumbnail::Ready(image)) => Some(Thumbnail::Ready(image.clone())),
                    _ => self.thumbnails.get(&hash).cloned(),
                };
                (
                    Self::render_detail_image(image, width, height, size),
                    None,
                    false,
                )
            }
        };
        pane.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id("detail-body")
                        .debug_selector(|| "detail-body".into())
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.detail)
                        .p(px(DETAIL_PADDING))
                        .child(content),
                )
                .child(self.render_scrollbar()),
        )
        .child(
            div()
                .id("detail-meta")
                .debug_selector(|| "detail-meta".into())
                .flex_none()
                .px_3()
                .py_1p5()
                .border_t_1()
                .border_color(rgb(0x333333))
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_x_3()
                .text_xs()
                .text_color(rgb(0x9a9a9a))
                .child(
                    div()
                        .id("detail-copied-at")
                        .debug_selector(|| "detail-copied-at".into())
                        .flex_none()
                        .child(preview.copied_at),
                )
                .children(count.map(|count| {
                    div()
                        .id("detail-count")
                        .debug_selector(|| "detail-count".into())
                        .flex_none()
                        .child(count)
                }))
                .children(cut.then(|| {
                    div()
                        .id("detail-cut")
                        .debug_selector(|| "detail-cut".into())
                        .flex_none()
                        .text_color(rgb(0xc8a860))
                        .child(cut_notice())
                })),
        )
        .into_any_element()
    }

    /// プレビューの本文。改行はそのまま、長い行は `clipboard_history::wrap` の決まりで折り返し、見た目の 1 行ずつ並べる。
    /// 折り返した行は、ぶら下げの幅だけ左を空ける。検索語に一致した部分は地の色を付けて強調する。
    /// 行はどれも同じ高さなので、見えている行の前後だけを描き、残りは同じ高さの空きで埋める
    fn render_detail_text(
        &mut self,
        text: String,
        matches: Vec<std::ops::Range<usize>>,
        window: &Window,
    ) -> AnyElement {
        let found = HighlightStyle {
            color: Some(rgb(0x1e1e1e).into()),
            background_color: Some(rgb(0xe0b84a).into()),
            ..Default::default()
        };
        let viewport = window.viewport_size();
        let lines = self.wrapped_lines(&text, detail_text_width(viewport.width), window);
        let line_height = f32::from(LINE_HEIGHT);
        // 見えている高さは窓の高さを超えないので、窓の高さ分を描けば足りる。スクロールの量は、一番下より先を
        // 指していても（行きすぎたホイールや台本のスクロール。GPUI が一番下に戻すのは描いた後）、最後の行が入るところで止める
        let height = f32::from(viewport.height);
        let bottom = (lines.len() as f32 * line_height - height).max(0.);
        let scrolled = (-f32::from(self.detail.offset().y) - DETAIL_PADDING).min(bottom);
        let shown = visible_lines(
            lines.len(),
            line_height,
            scrolled,
            height,
            DETAIL_LINES_MARGIN,
        );
        self.drawn_lines = shown.clone();
        let above = shown.start as f32 * line_height;
        let below = (lines.len() - shown.end) as f32 * line_height;
        let rows = lines[shown.clone()].iter().zip(shown).map(|(line, i)| {
            let highlights: Vec<_> = matches
                .iter()
                .filter_map(|m| {
                    let start = m.start.max(line.range.start);
                    let end = m.end.min(line.range.end);
                    (start < end).then(|| (start - line.range.start..end - line.range.start, found))
                })
                .collect();
            // 字下げは外側の余白で空け、内側（`detail-line-<行>`）が本文の字の頭になる
            div()
                .flex_none()
                .h(LINE_HEIGHT)
                .pl(px(line.indent))
                .flex()
                .flex_row()
                .whitespace_nowrap()
                .child(
                    div()
                        .debug_selector(move || format!("detail-line-{i}"))
                        .flex_none()
                        .child(
                            StyledText::new(text[line.range.clone()].to_string())
                                .with_highlights(highlights),
                        ),
                )
        });
        div()
            .id("detail-text")
            .debug_selector(|| "detail-text".into())
            .w_full()
            .flex()
            .flex_col()
            .child(div().flex_none().h(px(above)))
            .children(rows)
            .child(div().flex_none().h(px(below)))
            .into_any_element()
    }

    /// プレビューの右端のスクロールバー。本文が見えている高さに収まらないときだけ、つまみを描く。
    /// 位置は描く直前（本文の大きさとスクロールの量が決まった後）に [`ScrollHandle`] から読むので、選び直した直後や
    /// 窓の大きさを変えた直後も、そのときの本文に合う
    fn render_scrollbar(&self) -> AnyElement {
        let handle = self.detail.clone();
        let painted = self.thumb.clone();
        div()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(SCROLLBAR_WIDTH + SCROLLBAR_INSET))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let viewport = handle.bounds().size.height;
                        let content = viewport + handle.max_offset().height;
                        let thumb = scrollbar::thumb(
                            f32::from(viewport),
                            f32::from(content),
                            -f32::from(handle.offset().y),
                        );
                        painted.set(thumb);
                        if let Some(thumb) = thumb {
                            let origin = point(
                                bounds.right() - px(SCROLLBAR_INSET + SCROLLBAR_WIDTH),
                                bounds.top() + px(thumb.top),
                            );
                            window.paint_quad(
                                fill(
                                    Bounds::new(
                                        origin,
                                        size(px(SCROLLBAR_WIDTH), px(thumb.height)),
                                    ),
                                    rgb(0x5a5a5a),
                                )
                                .corner_radii(px(SCROLLBAR_WIDTH / 2.)),
                            );
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }

    /// プレビューの画像。縦横の比を保って、プレビューの幅（縦長なら高さの上限）いっぱいに出し、下に大きさを出す
    fn render_detail_image(
        image: Option<Thumbnail>,
        width: u32,
        height: u32,
        size: String,
    ) -> AnyElement {
        let (w, h) = detail_image_size(width, height);
        let frame = div()
            .id("detail-image")
            .debug_selector(|| "detail-image".into())
            .flex_none()
            .w(px(w))
            .h(px(h))
            .rounded_sm()
            .border_1()
            .border_color(rgb(0x4a4a4a))
            .bg(rgb(0x121212))
            .overflow_hidden();
        let frame = match image {
            Some(Thumbnail::Ready(image)) => {
                frame.child(img(image).size_full().object_fit(ObjectFit::Contain))
            }
            _ => frame,
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(frame)
            .child(
                div()
                    .id("detail-size")
                    .debug_selector(|| "detail-size".into())
                    .text_color(rgb(0xc0c0c0))
                    .child(size),
            )
            .into_any_element()
    }

    /// 一覧の中身。見出しと行を上から並べる。
    fn render_list(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = self.rows().into_iter().enumerate().peekable();
        let mut children = Vec::new();
        if self.matches.is_empty() {
            children.push(self.render_empty());
            return children;
        }
        if !self.matches.pinned.is_empty() {
            children.push(Self::render_heading("heading-pinned", "ピン留め"));
            while let Some((i, row)) = rows.next_if(|(_, r)| r.pinned) {
                let hovered = self.hovered == Some(i);
                children.push(Self::render_row(i, row, None, hovered, cx));
            }
        }
        // 検索で履歴が 1 件も合わないときは、履歴の見出しも出さない
        let no_history = self.shelf.history().is_empty();
        if !self.matches.history.is_empty() || (no_history && self.query.trim().is_empty()) {
            children.push(Self::render_heading("heading-history", "履歴"));
        }
        if no_history && self.query.trim().is_empty() {
            children.push(Self::render_no_history());
        }
        for (i, row) in rows {
            let thumbnail = row.image.and_then(|h| self.thumbnails.get(&h).cloned());
            let hovered = self.hovered == Some(i);
            children.push(Self::render_row(i, row, thumbnail, hovered, cx));
        }
        children
    }
}

impl Render for ClipboardScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.request_detail_image(cx);
        let children = self.render_list(cx);
        let detail = self.render_detail(window);
        let pinned = self.shelf.pins().len();
        let total = pinned + self.shelf.history().len();
        let count = if self.query.trim().is_empty() && self.kind == Kind::All {
            format!(
                "ピン留め {pinned} 件・履歴 {} 件",
                self.shelf.history().len()
            )
        } else {
            format!("{} / {total} 件", self.matches.len())
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xe6e6e6))
            .font_family(FONT_FAMILY)
            .text_size(FONT_SIZE)
            .line_height(LINE_HEIGHT)
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_dismiss))
            .on_action(cx.listener(Self::on_up))
            .on_action(cx.listener(Self::on_down))
            .on_action(cx.listener(Self::on_enter))
            .on_action(cx.listener(Self::on_restore_tidied))
            .on_action(cx.listener(Self::on_toggle_pin))
            .on_action(cx.listener(Self::on_delete_row))
            .on_action(cx.listener(Self::on_undo_delete))
            .on_action(cx.listener(Self::on_next_kind))
            .on_action(cx.listener(Self::on_previous_kind))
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
                div()
                    .px_4()
                    .pt_3()
                    .pb_2()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(19. + 16.))
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(0x4a4a4a))
                            .bg(rgb(0x161616))
                            .child(self.search.clone()),
                    )
                    .child(self.render_kinds(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .border_b_1()
                    .border_color(rgb(0x333333))
                    .child(
                        div()
                            .id("list")
                            .debug_selector(|| "list".into())
                            .flex_none()
                            .w(LIST_WIDTH)
                            .overflow_y_scroll()
                            .track_scroll(&self.list)
                            .px_2()
                            .pb_1()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .children(children),
                    )
                    .child(detail),
            )
            .children(
                self.pin_error
                    .clone()
                    .map(|text| Self::render_notice("pin-error", 0xa05a4c, 0x3a2420, text)),
            )
            .children(
                self.hint
                    .map(|text| Self::render_notice("hint", 0x6a6a6a, 0x2a2a2a, text.into())),
            )
            .children(self.restored.as_ref().map(|restored| {
                Self::render_notice("restored", 0x4c9a5c, 0x1f3324, restored.notice())
            }))
            .children(
                self.showing_deleted_notice().then(|| {
                    Self::render_notice("deleted", 0x8a7a4c, 0x332d1f, DELETED_NOTICE.into())
                }),
            )
            .child(
                div()
                    .id("key-help")
                    .debug_selector(|| "key-help".into())
                    .px_4()
                    .py_2()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_x_3()
                    .text_xs()
                    .text_color(rgb(0x8a8a8a))
                    .children(KEY_HELP.iter().enumerate().map(|(i, text)| {
                        div()
                            .id(("key-help", i))
                            .debug_selector(move || format!("key-help-{i}"))
                            .flex_none()
                            .child(*text)
                    })),
            )
    }
}

impl EventEmitter<ScreenEvent> for ClipboardScreen {}

impl Focusable for ClipboardScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// 前に折り返したプレビューの本文と、そのときの幅と結果
struct Wrapped {
    text: String,
    width: f32,
    lines: Rc<Vec<VisualLine>>,
}

/// 窓の幅が `window_width` のときの、プレビューの本文に使える幅。左の一覧・区切り線（1）・左右の余白を除いた分
fn detail_text_width(window_width: Pixels) -> f32 {
    f32::from(window_width) - f32::from(LIST_WIDTH) - 1. - 2. * DETAIL_PADDING
}

/// 字の幅を、画面と同じフォント（[`FONT_FAMILY`]、[`FONT_SIZE`]）で実際に組んで測る。
/// フォントに無い字（日本語など）は、GPUI が代わりのフォントで組んだ幅になる
struct FontMeasure<'a> {
    window: &'a Window,
}

impl Measure for FontMeasure<'_> {
    fn positions(&mut self, line: &str) -> Vec<f32> {
        let run = TextRun {
            len: line.len(),
            font: font(FONT_FAMILY),
            color: Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = self.window.text_system().shape_line(
            SharedString::new(line.to_string()),
            FONT_SIZE,
            &[run],
            None,
        );
        // 字の左端は、その字の最初のグリフの位置。グリフの無い字（前の字と合わせて 1 つに組まれた結合文字など）は
        // 前の字と同じ位置にして、幅 0 とみなす
        let mut glyphs = shaped
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter())
            .map(|g| (g.index, f32::from(g.position.x)))
            .peekable();
        let mut out = Vec::with_capacity(line.len() + 1);
        let mut x = 0f32;
        for (byte, _) in line.char_indices() {
            while let Some(&(index, gx)) = glyphs.peek() {
                if index > byte {
                    break;
                }
                if index == byte {
                    x = x.max(gx);
                }
                glyphs.next();
            }
            out.push(x);
        }
        out.push(f32::from(shaped.width).max(x));
        out
    }
}

/// プレビューに出す画像の枠の大きさ（幅, 高さ）。縦横の比を保ち、プレビューの幅と高さの上限に収める。
/// 元が小さければ大きくしない
pub fn detail_image_size(width: u32, height: u32) -> (f32, f32) {
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let scale = (DETAIL_INNER_WIDTH / w)
        .min(DETAIL_IMAGE_MAX_HEIGHT / h)
        .min(1.);
    ((w * scale).round(), (h * scale).round())
}

/// 利用者の Mac の地域の時差。
#[cfg(all(target_os = "macos", not(test)))]
fn system_time_zone() -> Rc<dyn TimeZone> {
    Rc::new(clipboard_history::SystemTimeZone)
}

/// macOS 以外では UTC にする（このアプリは macOS 用）。テストでも OS の地域の設定を読まず UTC にする
#[cfg(any(not(target_os = "macos"), test))]
fn system_time_zone() -> Rc<dyn TimeZone> {
    Rc::new(clipboard_history::FixedOffset(0))
}

#[cfg(target_os = "macos")]
pub fn system_pasteboard() -> Rc<dyn Pasteboard> {
    Rc::new(clipboard_history::SystemPasteboard)
}

/// macOS 以外ではクリップボードを読まない（このアプリは macOS 用）。
#[cfg(not(target_os = "macos"))]
pub fn system_pasteboard() -> Rc<dyn Pasteboard> {
    Rc::new(clipboard_history::FakePasteboard::default())
}
