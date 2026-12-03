//! クリップボード履歴の規則。GPUI にもクリップボードの実物にも依存しない。
//!
//! - 新しくコピーした文字列・画像（PNG か TIFF）は先頭に入る。文字列と画像が同時に載っていれば文字列として扱う
//! - 同じ文字列・同じ画像（中身の hash で見分ける）をもう一度コピーしたら、重ねずに先頭へ移す
//! - 上限（既定 [`DEFAULT_LIMIT`] 件）を超えたら古いものから消す。画像は件数とは別に、合計のバイト数が
//!   [`DEFAULT_IMAGE_BYTES_LIMIT`] を超えたら古い画像から消す
//! - 空の文字列と空白だけの文字列は入れない
//! - 新しいコピーかどうかは、中身ではなくクリップボードの変更回数で見分ける（同じ文字列を続けてコピーしても時刻が今になる）
//! - 「履歴に残さないで」の印（[`CONCEALED_TYPES`]）が付いたコピーは、文字列でも画像でも入れない。中身も読まない
//! - 履歴は保存しない（アプリを終了すると消える）。保存するのはピン留め（[`pins`]）だけで、画像はピン留めできない
//! - 文字列と一緒に書式（RTF・HTML）が載っていれば、上限の中で書式も覚える（[`formatting`]）。そのまま戻す
//!   （[`RestoreAs::AsCopied`]）と書式も付けて戻し、整えて戻す（[`RestoreAs::Tidied`]）と [`tidy`] で整えた文字列だけを戻す
//!
//! ピン留めと履歴を合わせた一覧の規則は [`shelf`] にある。画像 1 枚の扱いは [`image`] にある。
//! 一覧を種類（すべて・文字・画像・URL）で絞り込む規則は [`kind`] にある。
//! 選んでいる行の中身を全部見せるプレビューの規則（時刻・文字数の書き方、一致した部分の位置）は [`detail`] にある。
//! プレビューの本文の折り返し（ぶら下げ字下げ・行頭禁則）は [`wrap`]、右端のスクロールバーのつまみは [`scrollbar`] にある。

use std::time::{Duration, SystemTime};

pub mod detail;
pub mod formatting;
pub mod image;
pub mod kind;
#[cfg(target_os = "macos")]
mod macos;
mod pasteboard;
pub mod pins;
pub mod scrollbar;
pub mod shelf;
pub mod tidy;
pub mod wrap;

#[cfg(test)]
mod restore_tests;

pub use detail::{
    DETAIL_CHARS_LIMIT, Detail, FixedOffset, TimeZone, char_count, char_count_label,
    copied_at_label, cut_notice, detail_text, match_ranges,
};
pub use formatting::{FORMATTING_BYTES_LIMIT, FormatKind, Formatting, HTML_TYPE, RTF_TYPE};
pub use image::{ClipImage, IMAGE_WORD, ImageFormat, PNG_TYPE, TIFF_TYPE};
pub use kind::{Kind, is_url};
#[cfg(target_os = "macos")]
pub use macos::{SystemPasteboard, SystemTimeZone};
pub use pasteboard::{
    CONCEALED_TYPES, ChangeCount, FakePasteboard, Pasteboard, TEXT_TYPE, is_concealed,
};
pub use pins::{FilePinStore, MemoryPinStore, Pin, PinStore};
pub use scrollbar::Thumb;
pub use shelf::{Changed, Clip, Item, Listing, Shelf, Toggled, UNDO_WINDOW};
pub use tidy::tidy;
pub use wrap::{Measure, VisualLine, visible_lines, wrap_text};

/// 何も指定しないときに覚えておく件数。
pub const DEFAULT_LIMIT: usize = 100;

/// 何も指定しないときに、履歴の画像に使ってよいメモリの合計（200 MB）。数えるのはクリップボードから受け取った
/// バイト列の長さ（[`ClipImage::byte_len`]）。
pub const DEFAULT_IMAGE_BYTES_LIMIT: usize = 200 * 1024 * 1024;

/// 一覧の 1 行に出す文字数の目安。これより長いものは「…」で切る。
pub const PREVIEW_CHARS: usize = 120;

/// 改行の代わりに一覧へ出す記号。
pub const NEWLINE_MARK: char = '⏎';

/// コピーした中身。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Image(ClipImage),
}

impl Content {
    /// 文字列ならそれを返す
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Image(_) => None,
        }
    }

    /// 画像ならそれを返す
    pub fn image(&self) -> Option<&ClipImage> {
        match self {
            Self::Text(_) => None,
            Self::Image(image) => Some(image),
        }
    }

    /// 一覧の 1 行に出す形。文字列は [`preview`]、画像は「画像 1280×720」
    pub fn preview(&self, max_chars: usize) -> String {
        match self {
            Self::Text(text) => preview(text, max_chars),
            Self::Image(image) => format!("{IMAGE_WORD} {}", image.size_label()),
        }
    }

    /// 同じ中身か（文字列は完全一致、画像は [`ClipImage::same_content`]）
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::Image(a), Self::Image(b)) => a.same_content(b),
            _ => false,
        }
    }

    fn image_bytes(&self) -> usize {
        self.image().map_or(0, ClipImage::byte_len)
    }

    /// 検索語 `query`（前後の空白を落として小文字にしたもの）に合うか
    fn matches(&self, query: &str) -> bool {
        match self {
            Self::Text(text) => contains(text, query),
            Self::Image(_) => image::image_matches(query),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub content: Content,
    pub copied_at: SystemTime,
    /// コピーしたときに文字列と一緒に載っていた書式。無い・大きすぎて覚えなかったときは `None`
    pub formatting: Option<Formatting>,
}

impl Entry {
    /// 文字列の行ならその文字列
    pub fn text(&self) -> Option<&str> {
        self.content.text()
    }

    /// 書式も覚えている行か
    pub fn has_formatting(&self) -> bool {
        self.formatting.is_some()
    }
}

/// 履歴の行をクリップボードへ戻すときの戻し方。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreAs {
    /// コピーしたときのまま戻す（Enter）。書式を覚えていれば書式も付ける
    AsCopied,
    /// 文字列を [`tidy`] で整え、書式を付けずに戻す（⇧Enter）。画像は [`RestoreAs::AsCopied`] と同じに戻す
    Tidied,
}

/// `content`（と書式）を、`how` の戻し方でクリップボードへ書き、書いた中身を返す。整えた文字列なら整えた後の文字列を返す
pub(crate) fn write_as(
    board: &dyn Pasteboard,
    content: &Content,
    formatting: Option<&Formatting>,
    how: RestoreAs,
) -> Content {
    match (content, how) {
        (Content::Text(text), RestoreAs::Tidied) => {
            let tidied = tidy(text);
            board.write_text(&tidied);
            Content::Text(tidied)
        }
        (Content::Text(text), RestoreAs::AsCopied) => {
            match formatting {
                Some(f) => board.write_formatted_text(text, f.representations()),
                None => board.write_text(text),
            }
            content.clone()
        }
        (Content::Image(image), _) => {
            board.write_image(&image.representations());
            content.clone()
        }
    }
}

/// クリップボードを 1 回見た結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    /// 前に見たときから変わっていない（または読んでいる間に次のコピーがあり、次に見直す）
    Unchanged,
    /// 新しいコピーを履歴に入れた（同じ中身なら先頭へ移した）
    Added,
    /// 「履歴に残さないで」の印が付いていたので入れなかった
    Concealed,
    /// 文字列でも画像でもない、空白だけ、読めない画像、または 1 枚で画像の上限を超えるので入れなかった
    Skipped,
}

#[derive(Debug)]
pub struct History {
    /// 先頭が一番新しい
    entries: Vec<Entry>,
    limit: usize,
    /// 画像のバイト数の合計の上限
    image_bytes_limit: usize,
    /// 前回見たときのクリップボードの変更回数。同じなら新しいコピーは無い
    last_change: Option<ChangeCount>,
}

impl Default for History {
    fn default() -> Self {
        Self::with_limit(DEFAULT_LIMIT)
    }
}

impl History {
    /// `limit` が 0 なら 1 件として扱う（覚えない履歴は使い道が無いため）。
    pub fn with_limit(limit: usize) -> Self {
        Self::with_limits(limit, DEFAULT_IMAGE_BYTES_LIMIT)
    }

    /// 件数の上限と、画像のバイト数の合計の上限を決めて作る。
    pub fn with_limits(limit: usize, image_bytes_limit: usize) -> Self {
        Self {
            entries: Vec::new(),
            limit: limit.max(1),
            image_bytes_limit,
            last_change: None,
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    pub fn image_bytes_limit(&self) -> usize {
        self.image_bytes_limit
    }

    /// 履歴にある画像のバイト数の合計
    pub fn image_bytes(&self) -> usize {
        self.entries.iter().map(|e| e.content.image_bytes()).sum()
    }

    /// コピーされた文字列を先頭に入れる。入れた（または先頭へ移した）ら true。
    pub fn push(&mut self, text: &str, at: SystemTime) -> bool {
        self.push_content(Content::Text(text.to_string()), None, at)
    }

    /// 書式付きでコピーされた文字列を先頭に入れる。同じ文字列があれば、書式も今回のものに置き換える
    pub fn push_formatted(
        &mut self,
        text: &str,
        formatting: Option<Formatting>,
        at: SystemTime,
    ) -> bool {
        self.push_content(Content::Text(text.to_string()), formatting, at)
    }

    /// コピーされた画像を先頭に入れる。入れた（または先頭へ移した）ら true。
    /// 1 枚で画像の上限を超えるものは入れない（入れても、すぐに自分が押し出されるため）
    pub fn push_image(&mut self, image: ClipImage, at: SystemTime) -> bool {
        self.push_content(Content::Image(image), None, at)
    }

    fn push_content(
        &mut self,
        content: Content,
        formatting: Option<Formatting>,
        at: SystemTime,
    ) -> bool {
        match &content {
            Content::Text(text) if text.trim().is_empty() => return false,
            Content::Image(image) if image.byte_len() > self.image_bytes_limit => return false,
            _ => {}
        }
        if let Some(i) = self.entries.iter().position(|e| e.content.same(&content)) {
            self.entries.remove(i);
        }
        self.entries.insert(
            0,
            Entry {
                content,
                copied_at: at,
                formatting,
            },
        );
        self.entries.truncate(self.limit);
        self.drop_old_images();
        true
    }

    /// 画像の合計が上限を超えている間、一番古い画像から消す。文字列は消さない
    fn drop_old_images(&mut self) {
        let mut total = self.image_bytes();
        while total > self.image_bytes_limit {
            let Some(i) = self
                .entries
                .iter()
                .rposition(|e| matches!(e.content, Content::Image(_)))
            else {
                break;
            };
            total -= self.entries.remove(i).content.image_bytes();
        }
    }

    /// クリップボードを見て、前に見たときから変更回数が進んでいれば新しいコピーとして扱う。
    ///
    /// 印（[`CONCEALED_TYPES`]）が付いていれば中身を読まずに見送る。型と中身を読んでいる間に次のコピーが
    /// あったときは、型と中身が別のコピーのものかもしれないので入れず、次に見たときに読み直す。
    pub fn observe(&mut self, board: &dyn Pasteboard, at: SystemTime) -> Observed {
        self.observe_with(board, at, |_| true)
    }

    /// [`History::observe`] と同じだが、新しいコピーの文字列を履歴に入れる前に `accept` に渡す（画像は渡さない）。
    /// `accept` が false を返したら履歴には入れない（上限での押し出しも起きない）。そのときも新しいコピーとして
    /// 変更回数は覚え、[`Observed::Added`] を返す（ピン留めの側が受け取ったコピーに使う）
    pub fn observe_with(
        &mut self,
        board: &dyn Pasteboard,
        at: SystemTime,
        accept: impl FnOnce(&str) -> bool,
    ) -> Observed {
        let change = board.change_count();
        if Some(change) == self.last_change {
            return Observed::Unchanged;
        }
        let types = board.types();
        let concealed = is_concealed(&types);
        let content = if concealed {
            None
        } else {
            read_content(board, &types)
        };
        if board.change_count() != change {
            return Observed::Unchanged;
        }
        self.last_change = Some(change);
        if concealed {
            return Observed::Concealed;
        }
        match content {
            Some((Content::Text(text), _)) if !accept(&text) => Observed::Added,
            Some((content, formatting)) => {
                if self.push_content(content, formatting, at) {
                    Observed::Added
                } else {
                    Observed::Skipped
                }
            }
            None => Observed::Skipped,
        }
    }

    /// 履歴の `index` 番目をクリップボードへ書き戻す。もう一度コピーしたのと同じく先頭へ移し、
    /// 書き戻しで進んだ変更回数は自分の書き込みとして覚えるので、次に [`History::observe`] しても重ねて数えない。
    /// 画像は PNG と TIFF の両方で書く（[`ClipImage::representations`]）。書式を覚えていれば書式も付ける。戻した中身を返す。
    pub fn restore(
        &mut self,
        index: usize,
        board: &dyn Pasteboard,
        at: SystemTime,
    ) -> Option<Content> {
        self.restore_as(index, board, at, RestoreAs::AsCopied)
    }

    /// [`History::restore`] と同じだが、戻し方を `how` で選ぶ。[`RestoreAs::Tidied`] なら整えた文字列だけを書き、
    /// 整えた後の文字列を返す。履歴に残すのはコピーしたときのままの中身と書式（整えた文字列を別の行として足さない）
    pub fn restore_as(
        &mut self,
        index: usize,
        board: &dyn Pasteboard,
        at: SystemTime,
        how: RestoreAs,
    ) -> Option<Content> {
        if index >= self.entries.len() {
            return None;
        }
        let entry = self.entries.remove(index);
        let written = write_as(board, &entry.content, entry.formatting.as_ref(), how);
        self.entries.insert(
            0,
            Entry {
                copied_at: at,
                ..entry
            },
        );
        self.last_change = Some(board.change_count());
        Some(written)
    }

    /// 自分でクリップボードへ書いた分の変更回数を覚える。次に [`History::observe`] しても新しいコピーとして数えない。
    pub fn note_own_write(&mut self, board: &dyn Pasteboard) {
        self.last_change = Some(board.change_count());
    }

    /// `index` 番目を取り除いて返す。
    pub fn remove(&mut self, index: usize) -> Option<Entry> {
        (index < self.entries.len()).then(|| self.entries.remove(index))
    }

    /// `text` と同じ文字列があれば取り除く。
    pub fn remove_text(&mut self, text: &str) -> Option<Entry> {
        let i = self.entries.iter().position(|e| e.text() == Some(text))?;
        self.remove(i)
    }

    /// `at` にコピーした文字列として、時刻の順に合う位置へ入れ、その位置を返す。
    /// すでに同じ文字列があれば動かさずにその位置を返す。上限からあふれて入らなければ `None`
    pub fn insert_by_time(&mut self, text: &str, at: SystemTime) -> Option<usize> {
        if text.trim().is_empty() {
            return None;
        }
        if let Some(i) = self.entries.iter().position(|e| e.text() == Some(text)) {
            return Some(i);
        }
        let i = self
            .entries
            .iter()
            .position(|e| e.copied_at < at)
            .unwrap_or(self.entries.len());
        if i >= self.limit {
            return None;
        }
        self.entries.insert(
            i,
            Entry {
                content: Content::Text(text.to_string()),
                copied_at: at,
                formatting: None,
            },
        );
        self.entries.truncate(self.limit);
        Some(i)
    }

    /// [`History::remove`] で取り除いた `entry` を、`index` 番目（取り除く前の位置）へ戻し、戻した位置を返す。
    ///
    /// - 取り除いたあとに新しいコピーが入っていても、新しい順が崩れないよう、コピーした時刻の合う範囲の中で
    ///   `index` に一番近い位置へ入れる（新しいコピーが 1 件入っていれば、1 つ下へずれる）
    /// - 同じ中身をもうコピーし直していれば、重ねずにその位置を返す
    /// - 上限からあふれて入らなければ `None`（画像の合計の上限で押し出されたときも `None`）
    pub fn put_back(&mut self, entry: Entry, index: usize) -> Option<usize> {
        if let Some(i) = self
            .entries
            .iter()
            .position(|e| e.content.same(&entry.content))
        {
            return Some(i);
        }
        let len = self.entries.len();
        let newer = |e: &Entry| e.copied_at > entry.copied_at;
        let same_time_or_newer = |e: &Entry| e.copied_at >= entry.copied_at;
        let lo = self.entries.iter().take_while(|e| newer(e)).count();
        let hi = self
            .entries
            .iter()
            .position(|e| !same_time_or_newer(e))
            .unwrap_or(len)
            .max(lo);
        let i = index.clamp(lo, hi);
        if i >= self.limit {
            return None;
        }
        let content = entry.content.clone();
        self.entries.insert(i, entry);
        self.entries.truncate(self.limit);
        self.drop_old_images();
        self.entries.iter().position(|e| e.content.same(&content))
    }

    /// `query` に合う履歴の位置を、新しい順に返す。文字列は `query` を含むもの（大文字と小文字は区別しない）、
    /// 画像は `query` が「画像」（の頭の部分）のときだけ（[`image::image_matches`]）。
    /// 前後の空白は無視し、空なら全件を返す。
    pub fn search(&self, query: &str) -> Vec<usize> {
        self.search_in(Kind::All, query)
    }

    /// [`History::search`] の結果を、さらに種類 `kind` の行だけに絞る（[`Kind::includes`]）
    pub fn search_in(&self, kind: Kind, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| kind.includes(&e.content) && e.content.matches(&query))
            .map(|(i, _)| i)
            .collect()
    }
}

/// 載っている中身を読む。文字列（空白だけでないもの）があれば文字列と、一緒に載っている書式（覚えるものだけ。
/// [`Formatting::keep`]）、無ければ PNG か TIFF の画像。文字列と画像が両方載っていれば、画像のバイト列は読まない
fn read_content(board: &dyn Pasteboard, types: &[String]) -> Option<(Content, Option<Formatting>)> {
    if let Some(text) = board.text().filter(|t| !t.trim().is_empty()) {
        let formats = formatting::formats_on_board(types)
            .into_iter()
            .filter_map(|kind| Some((kind, board.formatting(kind)?)))
            .collect();
        return Some((Content::Text(text), Formatting::keep(formats)));
    }
    if !types
        .iter()
        .any(|t| ImageFormat::from_pasteboard_type(t).is_some())
    {
        return None;
    }
    let (format, bytes) = board.image()?;
    ClipImage::new(format, bytes)
        .ok()
        .map(|image| (Content::Image(image), None))
}

/// `text` が `query`（前後の空白を落として小文字にしたもの）を含むか。`query` が空なら常に true。
fn contains(text: &str, query: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(query)
}

/// 一覧の 1 行に出す形にする。前後の空白を落とし、改行は [`NEWLINE_MARK`]、タブは空白にし、
/// `max_chars` 文字を超えたら「…」で切る。
pub fn preview(text: &str, max_chars: usize) -> String {
    let text = text.trim();
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    let mut n = 0;
    while let Some(c) = chars.next() {
        if n == max_chars {
            out.push('…');
            break;
        }
        match c {
            '\r' => {
                // CRLF は 1 つの改行として数える
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(NEWLINE_MARK);
            }
            '\n' => out.push(NEWLINE_MARK),
            '\t' => out.push(' '),
            c => out.push(c),
        }
        n += 1;
    }
    out
}

/// コピーした時刻を「3 分前」のような相対表記にする。時計が戻っていて未来になるときは「たった今」。
pub fn relative_time(at: SystemTime, now: SystemTime) -> String {
    let elapsed = now.duration_since(at).unwrap_or(Duration::ZERO).as_secs();
    match elapsed {
        0..60 => "たった今".into(),
        60..3_600 => format!("{} 分前", elapsed / 60),
        3_600..86_400 => format!("{} 時間前", elapsed / 3_600),
        _ => format!("{} 日前", elapsed / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn t(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + secs)
    }

    fn texts(h: &History) -> Vec<&str> {
        h.entries()
            .iter()
            .map(|e| e.text().unwrap_or("<画像>"))
            .collect()
    }

    #[test]
    fn new_copies_go_to_the_top() {
        let mut h = History::default();
        assert!(h.push("一つ目", t(0)));
        assert!(h.push("二つ目", t(1)));
        assert!(h.push("三つ目", t(2)));

        assert_eq!(texts(&h), ["三つ目", "二つ目", "一つ目"]);
        assert_eq!(h.entries()[0].copied_at, t(2));
    }

    #[test]
    fn copying_the_same_text_again_moves_it_to_the_top_without_duplicating() {
        let mut h = History::default();
        h.push("a", t(0));
        h.push("b", t(1));
        h.push("c", t(2));

        assert!(h.push("a", t(3)));

        assert_eq!(texts(&h), ["a", "c", "b"]);
        // 時刻も新しくコピーした時刻になる
        assert_eq!(h.entries()[0].copied_at, t(3));
    }

    #[test]
    fn texts_differing_only_in_whitespace_or_case_are_different_entries() {
        let mut h = History::default();
        h.push("abc", t(0));
        h.push("abc ", t(1));
        h.push("ABC", t(2));

        assert_eq!(texts(&h), ["ABC", "abc ", "abc"]);
    }

    #[test]
    fn default_limit_is_100_and_the_oldest_are_dropped() {
        let mut h = History::default();
        assert_eq!(h.limit(), 100);
        for i in 0..101 {
            h.push(&format!("item {i}"), t(i));
        }

        assert_eq!(h.len(), 100);
        assert_eq!(h.entries()[0].text(), Some("item 100"));
        assert_eq!(h.entries()[99].text(), Some("item 1"));
        assert!(!texts(&h).contains(&"item 0"));
    }

    #[test]
    fn moving_an_existing_entry_to_the_top_does_not_drop_anything() {
        let mut h = History::with_limit(3);
        h.push("a", t(0));
        h.push("b", t(1));
        h.push("c", t(2));

        h.push("a", t(3));

        assert_eq!(texts(&h), ["a", "c", "b"]);
    }

    #[test]
    fn a_limit_of_zero_keeps_one() {
        let mut h = History::with_limit(0);
        h.push("a", t(0));
        h.push("b", t(1));

        assert_eq!(texts(&h), ["b"]);
    }

    #[test]
    fn empty_and_whitespace_only_texts_are_not_recorded() {
        let mut h = History::default();
        for blank in ["", " ", "\n", "\t \r\n", "\u{3000}"] {
            assert!(!h.push(blank, t(0)), "{blank:?} を入れてしまった");
        }

        assert!(h.is_empty());
    }

    #[test]
    fn observe_records_only_when_the_change_count_advances() {
        let mut h = History::default();
        let board = FakePasteboard::new(Some("a"));

        assert_eq!(h.observe(&board, t(0)), Observed::Added);
        // 変更回数が進まないうちは何度見ても 1 件
        assert_eq!(h.observe(&board, t(1)), Observed::Unchanged);
        board.copy("b");
        assert_eq!(h.observe(&board, t(2)), Observed::Added);
        // ファイルなど、文字列でも画像でもないものに変わっても履歴は消えない
        board.copy_non_text();
        assert_eq!(h.observe(&board, t(3)), Observed::Skipped);
        // 前と同じ文字列をもう一度コピーしたら先頭へ移る
        board.copy("a");
        assert_eq!(h.observe(&board, t(4)), Observed::Added);

        assert_eq!(texts(&h), ["a", "b"]);
        assert_eq!(h.entries()[0].copied_at, t(4));
    }

    #[test]
    fn copying_the_same_text_twice_in_a_row_updates_the_time() {
        // 中身を比べる見分け方では 2 回目を見逃していた
        let mut h = History::default();
        let board = FakePasteboard::new(Some("同じ文字列"));
        h.observe(&board, t(0));

        board.copy("同じ文字列");
        assert_eq!(h.observe(&board, t(60)), Observed::Added);

        assert_eq!(texts(&h), ["同じ文字列"]);
        assert_eq!(h.entries()[0].copied_at, t(60));
    }

    #[test]
    fn observe_ignores_blank_clipboards() {
        let mut h = History::default();
        let board = FakePasteboard::new(Some("   "));
        assert_eq!(h.observe(&board, t(0)), Observed::Skipped);
        assert!(h.is_empty());
    }

    #[test]
    fn copies_marked_not_to_be_kept_are_not_recorded() {
        for marker in CONCEALED_TYPES {
            let mut h = History::default();
            let board = FakePasteboard::new(Some("ふつうのコピー"));
            h.observe(&board, t(0));

            board.copy_with_types("作り物のパスワード", &[marker]);
            assert_eq!(h.observe(&board, t(1)), Observed::Concealed, "{marker}");
            // 見送ったコピーを何度見ても入らない
            assert_eq!(h.observe(&board, t(2)), Observed::Unchanged, "{marker}");

            assert_eq!(texts(&h), ["ふつうのコピー"], "{marker}");
        }
    }

    #[test]
    fn a_marked_copy_of_a_text_already_in_the_history_does_not_move_it() {
        let mut h = History::default();
        let board = FakePasteboard::new(Some("a"));
        h.observe(&board, t(0));
        board.copy("b");
        h.observe(&board, t(1));

        board.copy_with_types("a", &["org.nspasteboard.ConcealedType"]);
        assert_eq!(h.observe(&board, t(2)), Observed::Concealed);

        assert_eq!(texts(&h), ["b", "a"]);
        assert_eq!(h.entries()[1].copied_at, t(0));
    }

    #[test]
    fn the_text_of_a_marked_copy_is_not_even_read() {
        let mut h = History::default();
        let board = CountingReads::new(FakePasteboard::new(None));
        board
            .inner
            .copy_with_types("作り物のパスワード", &["com.agilebits.onepassword"]);

        h.observe(&board, t(0));

        assert_eq!(board.text_reads.get(), 0);
    }

    #[test]
    fn a_copy_made_while_reading_is_read_again_next_time() {
        // 型を読んだあと中身を読む前に、別のアプリが印付きでコピーした
        let mut h = History::default();
        let board = CopiesDuringRead {
            inner: FakePasteboard::new(Some("ふつうのコピー")),
            then: Cell::new(Some((
                "作り物のパスワード",
                "org.nspasteboard.ConcealedType",
            ))),
        };

        // 読んでいる間に変わったので、型と中身が別のコピーのものかもしれない。入れずに次に回す
        assert_eq!(h.observe(&board, t(0)), Observed::Unchanged);
        assert!(h.is_empty());
        // 次に見たときは、今の中身（印付き）として正しく見送る
        assert_eq!(h.observe(&board, t(1)), Observed::Concealed);
        assert!(h.is_empty());
    }

    #[test]
    fn restore_moves_the_entry_to_the_top_and_is_not_counted_again() {
        let mut h = History::default();
        let board = FakePasteboard::new(Some("a"));
        h.observe(&board, t(0));
        board.copy("b");
        h.observe(&board, t(1));

        assert_eq!(h.restore(1, &board, t(2)), Some(Content::Text("a".into())));
        assert_eq!(texts(&h), ["a", "b"]);
        assert_eq!(h.entries()[0].copied_at, t(2));
        assert_eq!(board.content().as_deref(), Some("a"));

        // 自分で書き戻した分の変更回数は、新しいコピーとしては数えない
        assert_eq!(h.observe(&board, t(3)), Observed::Unchanged);
        assert_eq!(h.entries()[0].copied_at, t(2));

        // そのあと利用者が同じ文字列をコピーし直したら、それは新しいコピー
        board.copy("a");
        assert_eq!(h.observe(&board, t(4)), Observed::Added);
        assert_eq!(h.entries()[0].copied_at, t(4));
    }

    #[test]
    fn restore_out_of_range_does_nothing() {
        let mut h = History::default();
        let board = FakePasteboard::new(Some("今の中身"));
        h.push("a", t(0));
        assert_eq!(h.restore(5, &board, t(1)), None);
        assert_eq!(texts(&h), ["a"]);
        assert_eq!(board.change_count(), 1);
    }

    /// 中身を読んだ回数を数える。
    struct CountingReads {
        inner: FakePasteboard,
        text_reads: Cell<usize>,
        image_reads: Cell<usize>,
    }

    impl CountingReads {
        fn new(inner: FakePasteboard) -> Self {
            Self {
                inner,
                text_reads: Cell::new(0),
                image_reads: Cell::new(0),
            }
        }
    }

    impl Pasteboard for CountingReads {
        fn change_count(&self) -> ChangeCount {
            self.inner.change_count()
        }
        fn types(&self) -> Vec<String> {
            self.inner.types()
        }
        fn text(&self) -> Option<String> {
            self.text_reads.set(self.text_reads.get() + 1);
            self.inner.text()
        }
        fn write_text(&self, text: &str) {
            self.inner.write_text(text);
        }
        fn formatting(&self, kind: FormatKind) -> Option<Vec<u8>> {
            self.inner.formatting(kind)
        }
        fn write_formatted_text(&self, text: &str, formatting: &[(FormatKind, Vec<u8>)]) {
            self.inner.write_formatted_text(text, formatting);
        }
        fn image(&self) -> Option<(ImageFormat, Vec<u8>)> {
            self.image_reads.set(self.image_reads.get() + 1);
            self.inner.image()
        }
        fn write_image(&self, representations: &[(ImageFormat, Vec<u8>)]) {
            self.inner.write_image(representations);
        }
    }

    /// 型を読んだ直後に 1 回だけ、別のアプリがコピーしたことにする。
    struct CopiesDuringRead {
        inner: FakePasteboard,
        then: Cell<Option<(&'static str, &'static str)>>,
    }

    impl Pasteboard for CopiesDuringRead {
        fn change_count(&self) -> ChangeCount {
            self.inner.change_count()
        }
        fn types(&self) -> Vec<String> {
            let types = self.inner.types();
            if let Some((text, marker)) = self.then.take() {
                self.inner.copy_with_types(text, &[marker]);
            }
            types
        }
        fn text(&self) -> Option<String> {
            self.inner.text()
        }
        fn write_text(&self, text: &str) {
            self.inner.write_text(text);
        }
        fn formatting(&self, kind: FormatKind) -> Option<Vec<u8>> {
            self.inner.formatting(kind)
        }
        fn write_formatted_text(&self, text: &str, formatting: &[(FormatKind, Vec<u8>)]) {
            self.inner.write_formatted_text(text, formatting);
        }
        fn image(&self) -> Option<(ImageFormat, Vec<u8>)> {
            self.inner.image()
        }
        fn write_image(&self, representations: &[(ImageFormat, Vec<u8>)]) {
            self.inner.write_image(representations);
        }
    }

    #[test]
    fn insert_by_time_keeps_the_newest_first_order() {
        let mut h = History::with_limit(3);
        h.push("a", t(0));
        h.push("c", t(20));

        assert_eq!(h.insert_by_time("b", t(10)), Some(1));
        assert_eq!(texts(&h), ["c", "b", "a"]);
        // すでにあれば動かさない
        assert_eq!(h.insert_by_time("a", t(30)), Some(2));
        // 一番古く、上限からあふれるものは入らない
        assert_eq!(h.insert_by_time("古い", t(0)), None);
        // 新しいものは入り、一番古いものが押し出される
        assert_eq!(h.insert_by_time("d", t(30)), Some(0));
        assert_eq!(texts(&h), ["d", "c", "b"]);
    }

    #[test]
    fn remove_text_takes_the_entry_out() {
        let mut h = History::default();
        h.push("a", t(0));
        h.push("b", t(1));
        assert_eq!(
            h.remove_text("a").and_then(|e| e.text().map(String::from)),
            Some("a".into())
        );
        assert_eq!(h.remove_text("a"), None);
        assert_eq!(h.remove(5), None);
        assert_eq!(texts(&h), ["b"]);
    }

    #[test]
    fn put_back_returns_a_removed_entry_to_where_it_was() {
        let mut h = history_of(&[(0, "a"), (1, "b"), (2, "c")]);
        // 新しい順に c, b, a。真ん中の b を消して戻す
        let entry = h.remove(1).unwrap();
        assert_eq!(texts(&h), ["c", "a"]);

        assert_eq!(h.put_back(entry, 1), Some(1));
        assert_eq!(texts(&h), ["c", "b", "a"]);
        // コピーした時刻も消す前のまま
        assert_eq!(h.entries()[1].copied_at, t(1));
    }

    #[test]
    fn put_back_after_a_new_copy_keeps_the_newest_first_order() {
        let mut h = history_of(&[(0, "a"), (1, "b"), (2, "c")]);
        let entry = h.remove(0).unwrap(); // c（2 秒）
        h.push("d", t(3));
        // 新しい順に d, b, a。消す前の位置（0 番目）は d の上だが、d より古いので d の下に戻る
        assert_eq!(h.put_back(entry, 0), Some(1));
        assert_eq!(texts(&h), ["d", "c", "b", "a"]);
    }

    #[test]
    fn put_back_among_entries_copied_at_the_same_time_uses_the_old_index() {
        let mut h = history_of(&[(5, "a"), (5, "b"), (5, "c")]);
        let entry = h.remove(1).unwrap();
        assert_eq!(h.put_back(entry, 1), Some(1));
        assert_eq!(texts(&h), ["c", "b", "a"]);
    }

    #[test]
    fn put_back_does_not_duplicate_a_text_copied_again() {
        let mut h = history_of(&[(0, "a"), (1, "b")]);
        let entry = h.remove(1).unwrap(); // a
        h.push("a", t(5));

        assert_eq!(h.put_back(entry, 1), Some(0));
        assert_eq!(texts(&h), ["a", "b"]);
        assert_eq!(h.entries()[0].copied_at, t(5));
    }

    #[test]
    fn put_back_into_a_full_history_drops_the_oldest_or_itself() {
        let mut h = History::with_limit(3);
        h.push("a", t(0));
        h.push("b", t(1));
        h.push("c", t(2));
        let b = h.remove(1).unwrap();
        h.push("d", t(3));
        // 上限 3 件が埋まっている。b は d と c の間に戻り、一番古い a が押し出される
        assert_eq!(h.put_back(b, 1), Some(2));
        assert_eq!(texts(&h), ["d", "c", "b"]);

        // 一番古い行を消してから新しいコピーで埋まると、戻す位置が上限の外になるので戻らない
        let b = h.remove(2).unwrap();
        h.push("e", t(4));
        assert_eq!(h.put_back(b, 2), None);
        assert_eq!(texts(&h), ["e", "d", "c"]);
    }

    #[test]
    fn put_back_works_for_images_too() {
        let mut h = History::default();
        h.push("a", t(0));
        h.push_image(solid_image(4, 4, RED, ImageFormat::Png), t(1));
        h.push("b", t(2));
        let image = h.remove(1).unwrap();
        assert_eq!(texts(&h), ["b", "a"]);

        assert_eq!(h.put_back(image, 1), Some(1));
        assert_eq!(
            h.entries()[1].content.image(),
            Some(&solid_image(4, 4, RED, ImageFormat::Png))
        );
    }

    /// 古い順にコピーした履歴。`(コピーした時刻の秒, 文字列)`
    fn history_of(copies: &[(u64, &str)]) -> History {
        let mut h = History::default();
        for (at, text) in copies {
            h.push(text, t(*at));
        }
        h
    }

    #[test]
    fn search_keeps_the_order_and_ignores_case_and_surrounding_spaces() {
        let mut h = History::default();
        h.push("Hello world", t(0));
        h.push("さようなら", t(1));
        h.push("hello again", t(2));

        assert_eq!(h.search("HELLO"), [0, 2]);
        assert_eq!(h.search("  hello "), [0, 2]);
        assert_eq!(h.search("さよう"), [1]);
        assert_eq!(h.search("見つからない"), Vec::<usize>::new());
    }

    #[test]
    fn an_empty_search_returns_everything() {
        let mut h = History::default();
        h.push("a", t(0));
        h.push("b", t(1));

        assert_eq!(h.search(""), [0, 1]);
        assert_eq!(h.search("  "), [0, 1]);
    }

    #[test]
    fn search_finds_a_word_on_a_later_line() {
        let mut h = History::default();
        h.push("一行目\n二行目", t(0));

        assert_eq!(h.search("二行目"), [0]);
    }

    #[test]
    fn preview_puts_multiline_text_on_one_line() {
        assert_eq!(preview("a\nb\r\nc\rd", 100), "a⏎b⏎c⏎d");
        assert_eq!(preview("a\tb", 100), "a b");
    }

    #[test]
    fn preview_trims_surrounding_blank_lines() {
        assert_eq!(preview("\n\n  本文  \n", 100), "本文");
    }

    #[test]
    fn preview_cuts_long_text_by_characters() {
        assert_eq!(preview("あいうえお", 3), "あいう…");
        assert_eq!(preview("あいう", 3), "あいう");
    }

    #[test]
    fn relative_time_reads_like_speech() {
        // 左: コピーしてから経った秒数、右: 一覧に出す表記
        let cases = [
            (0, "たった今"),
            (59, "たった今"),
            (60, "1 分前"),
            (3 * 60 + 30, "3 分前"),
            (3_599, "59 分前"),
            (3_600, "1 時間前"),
            (23 * 3_600 + 3_599, "23 時間前"),
            (86_400, "1 日前"),
            (3 * 86_400, "3 日前"),
        ];
        for (elapsed, expected) in cases {
            assert_eq!(relative_time(t(0), t(elapsed)), expected, "{elapsed} 秒");
        }
    }

    #[test]
    fn relative_time_in_the_future_is_now() {
        assert_eq!(relative_time(t(10), t(0)), "たった今");
    }

    // ---- 画像 ----

    use crate::image::sample::{solid, solid_image};

    const RED: [u8; 3] = [220, 40, 40];
    const BLUE: [u8; 3] = [40, 80, 220];

    /// 一覧に出す形で並べる。画像は「画像 幅×高さ」
    fn previews(h: &History) -> Vec<String> {
        h.entries().iter().map(|e| e.content.preview(100)).collect()
    }

    #[test]
    fn copied_png_and_tiff_images_are_recorded_with_their_size() {
        let mut h = History::default();
        let board = FakePasteboard::new(None);

        board.copy_image(
            ImageFormat::Png,
            solid(1280, 720, RED, ImageFormat::Png),
            &[],
        );
        assert_eq!(h.observe(&board, t(0)), Observed::Added);
        board.copy_image(
            ImageFormat::Tiff,
            solid(640, 480, BLUE, ImageFormat::Tiff),
            &[],
        );
        assert_eq!(h.observe(&board, t(1)), Observed::Added);

        assert_eq!(previews(&h), ["画像 640×480", "画像 1280×720"]);
        let newest = h.entries()[0].content.image().unwrap();
        assert_eq!(newest.format(), ImageFormat::Tiff);
        assert_eq!((newest.width(), newest.height()), (640, 480));
    }

    #[test]
    fn text_and_image_copied_together_is_recorded_as_text_without_reading_the_image() {
        let mut h = History::default();
        let board = CountingReads::new(FakePasteboard::new(None));
        board.inner.copy_text_and_image(
            "画像の説明文",
            ImageFormat::Png,
            solid(8, 8, RED, ImageFormat::Png),
        );

        assert_eq!(h.observe(&board, t(0)), Observed::Added);

        assert_eq!(texts(&h), ["画像の説明文"]);
        assert_eq!(board.image_reads.get(), 0);
    }

    #[test]
    fn an_image_with_only_blank_text_is_recorded_as_an_image() {
        // 空白だけの文字列は入れない決まりなので、一緒に載っている画像のほうを覚える
        let mut h = History::default();
        let board = FakePasteboard::new(None);
        board.copy_text_and_image("  \n", ImageFormat::Png, solid(8, 4, RED, ImageFormat::Png));

        assert_eq!(h.observe(&board, t(0)), Observed::Added);

        assert_eq!(previews(&h), ["画像 8×4"]);
    }

    #[test]
    fn bytes_that_are_not_an_image_are_skipped() {
        let mut h = History::default();
        let board = FakePasteboard::new(None);
        board.copy_image(ImageFormat::Png, b"not an image".to_vec(), &[]);

        assert_eq!(h.observe(&board, t(0)), Observed::Skipped);
        assert!(h.is_empty());
    }

    #[test]
    fn copying_the_same_image_again_moves_it_to_the_top_without_duplicating() {
        let mut h = History::default();
        let board = FakePasteboard::new(None);
        let red = solid(100, 50, RED, ImageFormat::Png);
        board.copy_image(ImageFormat::Png, red.clone(), &[]);
        h.observe(&board, t(0));
        board.copy("あいだの文字列");
        h.observe(&board, t(1));
        // 大きさが同じで色だけ違う画像は別のもの
        board.copy_image(
            ImageFormat::Png,
            solid(100, 50, BLUE, ImageFormat::Png),
            &[],
        );
        h.observe(&board, t(2));

        board.copy_image(ImageFormat::Png, red, &[]);
        assert_eq!(h.observe(&board, t(3)), Observed::Added);

        assert_eq!(h.len(), 3);
        assert_eq!(
            h.entries()[0].content.image(),
            Some(&solid_image(100, 50, RED, ImageFormat::Png))
        );
        assert_eq!(h.entries()[0].copied_at, t(3));
        assert_eq!(
            h.entries()[1].content.image(),
            Some(&solid_image(100, 50, BLUE, ImageFormat::Png))
        );
        assert_eq!(texts(&h)[2], "あいだの文字列");
    }

    #[test]
    fn images_count_toward_the_entry_limit_too() {
        let mut h = History::with_limit(3);
        h.push("a", t(0));
        h.push_image(solid_image(4, 4, RED, ImageFormat::Png), t(1));
        h.push("b", t(2));
        h.push("c", t(3));

        assert_eq!(texts(&h), ["c", "b", "<画像>"]);
        h.push("d", t(4));
        assert_eq!(texts(&h), ["d", "c", "b"]);
    }

    #[test]
    fn the_oldest_images_are_dropped_when_images_exceed_the_memory_limit() {
        let one = solid_image(64, 64, RED, ImageFormat::Tiff).byte_len();
        // 画像 2 枚分までしか覚えられない
        let mut h = History::with_limits(100, one * 2 + one / 2);
        let image = |rgb: [u8; 3]| solid_image(64, 64, rgb, ImageFormat::Tiff);
        h.push_image(image([1, 0, 0]), t(0));
        h.push("古い文字列", t(1));
        h.push_image(image([2, 0, 0]), t(2));
        assert_eq!(h.len(), 3);

        // 3 枚目で上限を超えるので、一番古い画像（1 枚目）だけが消える。文字列は消えない
        assert!(h.push_image(image([3, 0, 0]), t(3)));

        assert_eq!(texts(&h), ["<画像>", "<画像>", "古い文字列"]);
        assert_eq!(h.entries()[0].content.image(), Some(&image([3, 0, 0])));
        assert_eq!(h.entries()[1].content.image(), Some(&image([2, 0, 0])));
        assert_eq!(h.image_bytes(), one * 2);
    }

    #[test]
    fn the_default_image_memory_limit_is_200_mb() {
        assert_eq!(History::default().image_bytes_limit(), 200 * 1024 * 1024);
    }

    #[test]
    fn a_single_image_larger_than_the_memory_limit_is_not_recorded() {
        let big = solid_image(64, 64, RED, ImageFormat::Tiff);
        let mut h = History::with_limits(100, big.byte_len() - 1);
        h.push_image(solid_image(1, 1, BLUE, ImageFormat::Png), t(0));

        assert!(!h.push_image(big, t(1)));

        // 入らなかった画像のために、前の画像を消したりもしない
        assert_eq!(previews(&h), ["画像 1×1"]);
    }

    #[test]
    fn marked_image_copies_are_not_recorded_nor_read() {
        for marker in CONCEALED_TYPES {
            let mut h = History::default();
            let board = CountingReads::new(FakePasteboard::new(None));
            board.inner.copy_image(
                ImageFormat::Png,
                solid(8, 8, RED, ImageFormat::Png),
                &[marker],
            );

            assert_eq!(h.observe(&board, t(0)), Observed::Concealed, "{marker}");

            assert!(h.is_empty(), "{marker}");
            assert_eq!(board.image_reads.get(), 0, "{marker}");
        }
    }

    #[test]
    fn restoring_an_image_writes_both_png_and_tiff_and_is_not_counted_again() {
        let mut h = History::default();
        let board = FakePasteboard::new(None);
        let png = solid(30, 20, RED, ImageFormat::Png);
        board.copy_image(ImageFormat::Png, png.clone(), &[]);
        h.observe(&board, t(0));
        board.copy("あとの文字列");
        h.observe(&board, t(1));

        let restored = h.restore(1, &board, t(2)).unwrap();

        assert_eq!(restored.preview(100), "画像 30×20");
        assert_eq!(previews(&h), ["画像 30×20", "あとの文字列"]);
        assert_eq!(h.entries()[0].copied_at, t(2));
        let written = board.images();
        assert_eq!(
            written.iter().map(|(f, _)| *f).collect::<Vec<_>>(),
            [ImageFormat::Png, ImageFormat::Tiff]
        );
        assert_eq!(written[0].1, png);
        assert_eq!(
            ClipImage::new(ImageFormat::Tiff, written[1].1.clone())
                .unwrap()
                .size_label(),
            "30×20"
        );
        assert_eq!(board.text(), None);
        // 自分で書き戻した分は新しいコピーとして数えない
        assert_eq!(h.observe(&board, t(3)), Observed::Unchanged);
        assert_eq!(h.len(), 2);
    }

    #[test]
    fn images_are_found_only_by_the_image_word() {
        let mut h = History::default();
        h.push("画像の話をした文字列", t(0));
        h.push_image(solid_image(4, 4, RED, ImageFormat::Png), t(1));
        h.push("png と 1280 を含む文字列", t(2));
        // 新しい順に: 文字列(png), 画像, 文字列(画像の話)

        assert_eq!(h.search("画像"), [1, 2]);
        assert_eq!(h.search(" 画 "), [1, 2]);
        assert_eq!(h.search("png"), [0]);
        assert_eq!(h.search("1280"), [0]);
        assert_eq!(h.search("4×4"), Vec::<usize>::new());
        assert_eq!(h.search(""), [0, 1, 2]);
    }
}
