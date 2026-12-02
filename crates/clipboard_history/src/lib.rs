//! クリップボード履歴の規則。GPUI にもクリップボードの実物にも依存しない。
//!
//! - 新しくコピーした文字列は先頭に入る
//! - 同じ文字列をもう一度コピーしたら、重ねずに先頭へ移す
//! - 上限（既定 [`DEFAULT_LIMIT`] 件）を超えたら古いものから消す
//! - 空の文字列と空白だけの文字列は入れない

use std::time::{Duration, SystemTime};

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

#[derive(Debug)]
pub struct History {
    /// 先頭が一番新しい
    entries: Vec<Entry>,
    limit: usize,
    /// 前回クリップボードを見たときの中身。変わっていなければ履歴に足さない
    last_seen: Option<String>,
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
            last_seen: None,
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

    /// クリップボードを見た結果を渡す。前回見たときから中身が変わっていれば、新しくコピーされたとみなして入れる。
    /// 履歴が変わったら true。文字列でないもの（画像など）は `None` で渡す。
    pub fn observe(&mut self, current: Option<String>, at: SystemTime) -> bool {
        if current == self.last_seen {
            return false;
        }
        let changed = match &current {
            Some(text) => self.push(text, at),
            None => false,
        };
        self.last_seen = current;
        changed
    }

    /// 履歴の `index` 番目をクリップボードへ戻したときに呼ぶ。もう一度コピーしたのと同じく先頭へ移し、
    /// 次に [`History::observe`] が同じ中身を見ても重ねて数えない。戻した文字列を返す。
    pub fn restore(&mut self, index: usize, at: SystemTime) -> Option<String> {
        let text = self.entries.get(index)?.text.clone();
        self.push(&text, at);
        self.last_seen = Some(text.clone());
        Some(text)
    }

    /// `query` を含む履歴の位置を、新しい順に返す。大文字と小文字は区別しない。
    /// 前後の空白は無視し、空なら全件を返す。
    pub fn search(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| query.is_empty() || e.text.to_lowercase().contains(&query))
            .map(|(i, _)| i)
            .collect()
    }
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
    fn observe_records_only_when_the_clipboard_changes() {
        let mut h = History::default();

        assert!(h.observe(Some("a".into()), t(0)));
        // 中身が変わらないうちは何度見ても 1 件
        assert!(!h.observe(Some("a".into()), t(1)));
        assert!(h.observe(Some("b".into()), t(2)));
        // 画像など文字列でないものに変わっても履歴は消えない
        assert!(!h.observe(None, t(3)));
        // 前と同じ文字列をもう一度コピーしたら先頭へ移る
        assert!(h.observe(Some("a".into()), t(4)));

        assert_eq!(texts(&h), ["a", "b"]);
        assert_eq!(h.entries()[0].copied_at, t(4));
    }

    #[test]
    fn observe_ignores_blank_clipboards() {
        let mut h = History::default();
        assert!(!h.observe(Some("   ".into()), t(0)));
        assert!(h.is_empty());
    }

    #[test]
    fn restore_moves_the_entry_to_the_top_and_is_not_counted_again() {
        let mut h = History::default();
        h.observe(Some("a".into()), t(0));
        h.observe(Some("b".into()), t(1));

        assert_eq!(h.restore(1, t(2)).as_deref(), Some("a"));
        assert_eq!(texts(&h), ["a", "b"]);
        assert_eq!(h.entries()[0].copied_at, t(2));

        // 戻した中身をクリップボードから読んでも、新しいコピーとしては数えない
        assert!(!h.observe(Some("a".into()), t(3)));
        assert_eq!(h.entries()[0].copied_at, t(2));
    }

    #[test]
    fn restore_out_of_range_does_nothing() {
        let mut h = History::default();
        h.push("a", t(0));
        assert_eq!(h.restore(5, t(1)), None);
        assert_eq!(texts(&h), ["a"]);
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
