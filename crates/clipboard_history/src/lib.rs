//! クリップボード履歴の規則。GPUI にもクリップボードの実物にも依存しない。
//!
//! - 新しくコピーした文字列は先頭に入る
//! - 同じ文字列をもう一度コピーしたら、重ねずに先頭へ移す
//! - 上限（既定 [`DEFAULT_LIMIT`] 件）を超えたら古いものから消す
//! - 空の文字列と空白だけの文字列は入れない
//! - 新しいコピーかどうかは、中身ではなくクリップボードの変更回数で見分ける（同じ文字列を続けてコピーしても時刻が今になる）
//! - 「履歴に残さないで」の印（[`CONCEALED_TYPES`]）が付いたコピーは入れない。中身も読まない
//! - 履歴は保存しない（アプリを終了すると消える）。保存するのはピン留め（[`pins`]）だけ
//!
//! ピン留めと履歴を合わせた一覧の規則は [`shelf`] にある。

use std::time::{Duration, SystemTime};

#[cfg(target_os = "macos")]
mod macos;
mod pasteboard;
pub mod pins;
pub mod shelf;

#[cfg(target_os = "macos")]
pub use macos::SystemPasteboard;
pub use pasteboard::{
    CONCEALED_TYPES, ChangeCount, FakePasteboard, Pasteboard, TEXT_TYPE, is_concealed,
};
pub use pins::{FilePinStore, MemoryPinStore, Pin, PinStore};
pub use shelf::{Item, Listing, Shelf, Toggled};

/// 何も指定しないときに覚えておく件数。
pub const DEFAULT_LIMIT: usize = 100;

/// 一覧の 1 行に出す文字数の目安。これより長いものは「…」で切る。
pub const PREVIEW_CHARS: usize = 120;

/// 改行の代わりに一覧へ出す記号。
pub const NEWLINE_MARK: char = '⏎';

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub text: String,
    pub copied_at: SystemTime,
}

/// クリップボードを 1 回見た結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    /// 前に見たときから変わっていない（または読んでいる間に次のコピーがあり、次に見直す）
    Unchanged,
    /// 新しいコピーを履歴に入れた（同じ文字列なら先頭へ移した）
    Added,
    /// 「履歴に残さないで」の印が付いていたので入れなかった
    Concealed,
    /// 文字列でない、または空白だけだったので入れなかった
    Skipped,
}

#[derive(Debug)]
pub struct History {
    /// 先頭が一番新しい
    entries: Vec<Entry>,
    limit: usize,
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
        Self {
            entries: Vec::new(),
            limit: limit.max(1),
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

    /// コピーされた文字列を先頭に入れる。入れた（または先頭へ移した）ら true。
    pub fn push(&mut self, text: &str, at: SystemTime) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        if let Some(i) = self.entries.iter().position(|e| e.text == text) {
            self.entries.remove(i);
        }
        self.entries.insert(
            0,
            Entry {
                text: text.to_string(),
                copied_at: at,
            },
        );
        self.entries.truncate(self.limit);
        true
    }

    /// クリップボードを見て、前に見たときから変更回数が進んでいれば新しいコピーとして扱う。
    ///
    /// 印（[`CONCEALED_TYPES`]）が付いていれば中身を読まずに見送る。型と中身を読んでいる間に次のコピーが
    /// あったときは、型と中身が別のコピーのものかもしれないので入れず、次に見たときに読み直す。
    pub fn observe(&mut self, board: &dyn Pasteboard, at: SystemTime) -> Observed {
        self.observe_with(board, at, |_| true)
    }

    /// [`History::observe`] と同じだが、新しいコピーの文字列を履歴に入れる前に `accept` に渡す。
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
        let concealed = is_concealed(&board.types());
        let text = if concealed { None } else { board.text() };
        if board.change_count() != change {
            return Observed::Unchanged;
        }
        self.last_change = Some(change);
        match text {
            _ if concealed => Observed::Concealed,
            Some(text) if text.trim().is_empty() => Observed::Skipped,
            Some(text) if !accept(&text) => Observed::Added,
            Some(text) if self.push(&text, at) => Observed::Added,
            _ => Observed::Skipped,
        }
    }

    /// 履歴の `index` 番目をクリップボードへ書き戻す。もう一度コピーしたのと同じく先頭へ移し、
    /// 書き戻しで進んだ変更回数は自分の書き込みとして覚えるので、次に [`History::observe`] しても重ねて数えない。
    /// 戻した文字列を返す。
    pub fn restore(
        &mut self,
        index: usize,
        board: &dyn Pasteboard,
        at: SystemTime,
    ) -> Option<String> {
        let text = self.entries.get(index)?.text.clone();
        self.push(&text, at);
        board.write_text(&text);
        self.last_change = Some(board.change_count());
        Some(text)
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
        let i = self.entries.iter().position(|e| e.text == text)?;
        self.remove(i)
    }

    /// `at` にコピーした文字列として、時刻の順に合う位置へ入れ、その位置を返す。
    /// すでに同じ文字列があれば動かさずにその位置を返す。上限からあふれて入らなければ `None`
    pub fn insert_by_time(&mut self, text: &str, at: SystemTime) -> Option<usize> {
        if text.trim().is_empty() {
            return None;
        }
        if let Some(i) = self.entries.iter().position(|e| e.text == text) {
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
                text: text.to_string(),
                copied_at: at,
            },
        );
        self.entries.truncate(self.limit);
        Some(i)
    }

    /// `query` を含む履歴の位置を、新しい順に返す。大文字と小文字は区別しない。
    /// 前後の空白は無視し、空なら全件を返す。
    pub fn search(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| contains(&e.text, &query))
            .map(|(i, _)| i)
            .collect()
    }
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
        h.entries().iter().map(|e| e.text.as_str()).collect()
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
        assert_eq!(h.entries()[0].text, "item 100");
        assert_eq!(h.entries()[99].text, "item 1");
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
        // 画像など文字列でないものに変わっても履歴は消えない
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

        assert_eq!(h.restore(1, &board, t(2)).as_deref(), Some("a"));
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
    }

    impl CountingReads {
        fn new(inner: FakePasteboard) -> Self {
            Self {
                inner,
                text_reads: Cell::new(0),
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
        assert_eq!(h.remove_text("a").map(|e| e.text), Some("a".into()));
        assert_eq!(h.remove_text("a"), None);
        assert_eq!(h.remove(5), None);
        assert_eq!(texts(&h), ["b"]);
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
}
