//! 打った文字でアプリの名前を絞り込み、並べる順を決める。
//!
//! - 大文字と小文字、ひらがなとカタカナ、全角と半角の英数字は区別しない（[`fold`]）
//! - 打った文字が名前に順に含まれていれば候補にする（「vsc」で「Visual Studio Code」）
//! - 一致の始まりで 3 段に分け、名前の先頭 → 単語の先頭 → 途中 の順に並べる（[`Tier`]）。
//!   同じ段の中は、続けて一致した文字や単語の先頭に当たった文字が多いほど上にする（[`Match::score`]）

use std::cmp::Reverse;
use std::ops::Range;

/// 一致の始まりがどこか。上の段ほど先に並べる。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    /// 1 文字目が名前の先頭に当たる（「cal」で「Calendar」）
    NameStart,
    /// 1 文字目が 2 語目以降の単語の先頭に当たる（「cal」で「Pocket Calc」）
    WordStart,
    /// 1 文字目が単語の途中に当たる（「cal」で「Vocal Booth」）
    Middle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub tier: Tier,
    /// 同じ段の中での並べ順。大きいほど上
    pub score: i32,
    /// 一致した文字の位置（名前の何文字目か。0 始まり）
    pub positions: Vec<usize>,
}

impl Match {
    /// 並べるときの鍵。小さいほど上。
    pub fn rank(&self) -> (Tier, Reverse<i32>) {
        (self.tier, Reverse(self.score))
    }
}

/// 直前に一致した文字のすぐ次で一致した
const CONSECUTIVE: i32 = 8;
/// 単語の先頭で一致した（続けて一致したときは [`CONSECUTIVE`] だけを数える）
const WORD_START: i32 = 6;
/// 間を飛ばして単語の途中で一致した
const GAP: i32 = -1;

/// `query` が `name` に順に含まれていれば、一番よい当て方を返す。含まれなければ `None`。
/// `query` の前後の空白は無視する。空なら全部に一致し、強調する文字は無い。
pub fn find(query: &str, name: &str) -> Option<Match> {
    let query: Vec<char> = query.trim().chars().map(fold).collect();
    let chars: Vec<char> = name.chars().collect();
    if query.is_empty() {
        return Some(Match {
            tier: Tier::NameStart,
            score: 0,
            positions: vec![],
        });
    }
    let folded: Vec<char> = chars.iter().copied().map(fold).collect();
    let starts = word_starts(&chars);
    let tier_of = |p: usize| match (p, starts[p]) {
        (0, _) => Tier::NameStart,
        (_, true) => Tier::WordStart,
        _ => Tier::Middle,
    };

    let mut search = Search {
        query: &query,
        name: &folded,
        starts: &starts,
        memo: vec![None; (query.len() + 1) * folded.len()],
    };
    // 1 文字目をどこに当てるかで段が決まる。上の段で当てられるなら、下の段の当て方は見ない
    let mut best: Option<(Tier, i32, usize)> = None;
    for first in (0..folded.len()).filter(|&p| folded[p] == query[0]) {
        let tier = tier_of(first);
        if best.is_some_and(|(t, _, _)| t < tier) {
            continue;
        }
        let Some(score) = search.rest(1, first) else {
            continue;
        };
        let better = match best {
            None => true,
            Some((t, s, _)) => tier < t || score > s,
        };
        if better {
            best = Some((tier, score, first));
        }
    }
    let (tier, score, first) = best?;
    Some(Match {
        tier,
        score,
        positions: search.positions(first),
    })
}

/// 一致した文字の位置を、`name` の中のバイトの範囲に直す。隣り合う文字は 1 つの範囲にまとめる。
pub fn byte_ranges(name: &str, positions: &[usize]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut wanted = positions.iter().peekable();
    for (i, (byte, ch)) in name.char_indices().enumerate() {
        if wanted.peek() != Some(&&i) {
            continue;
        }
        wanted.next();
        let end = byte + ch.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == byte => last.end = end,
            _ => ranges.push(byte..end),
        }
    }
    ranges
}

/// 区別しない文字を同じ文字にそろえる。1 文字を 1 文字に移すので、一致した位置はそのまま元の名前の位置になる。
///
/// - カタカナをひらがなにする（「カレンダー」と「かれんだー」を同じに扱う）。ひらがなに無い「ヷ」などはそのまま
/// - 全角の英数字・記号を半角にする（日本語入力のまま打った「ｃｏ」で「co」を探せる）
/// - 大文字を小文字にする。小文字が 2 文字以上になる文字は 1 文字目だけを使う
fn fold(c: char) -> char {
    let c = match c {
        'ァ'..='ヶ' | 'ヽ' | 'ヾ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
        '！'..='～' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        _ => c,
    };
    c.to_lowercase().next().unwrap_or(c)
}

/// 各文字が単語の先頭か。空白や記号の直後と、「TextEdit」の「E」のような小文字から大文字への変わり目を先頭とみなす。
fn word_starts(chars: &[char]) -> Vec<bool> {
    (0..chars.len())
        .map(|i| {
            i == 0 || !chars[i - 1].is_alphanumeric() && chars[i].is_alphanumeric() || {
                chars[i - 1].is_lowercase() && chars[i].is_uppercase()
            }
        })
        .collect()
}

/// 2 文字目以降の当て方を、点数が最大になるように選ぶ。
struct Search<'a> {
    query: &'a [char],
    name: &'a [char],
    starts: &'a [bool],
    /// (query の何文字目, 直前に当てた位置) ごとの、残りの最大の点数と次に当てる位置
    memo: Vec<Option<Option<(i32, usize)>>>,
}

impl Search<'_> {
    /// `query[i..]` を `prev` より後ろに当てたときの最大の点数。当てられなければ `None`。
    fn rest(&mut self, i: usize, prev: usize) -> Option<i32> {
        if i == self.query.len() {
            return Some(0);
        }
        self.step(i, prev).map(|(score, _)| score)
    }

    fn step(&mut self, i: usize, prev: usize) -> Option<(i32, usize)> {
        let key = i * self.name.len() + prev;
        if let Some(done) = self.memo[key] {
            return done;
        }
        let mut best: Option<(i32, usize)> = None;
        for p in prev + 1..self.name.len() {
            if self.name[p] != self.query[i] {
                continue;
            }
            let here = if p == prev + 1 {
                CONSECUTIVE
            } else if self.starts[p] {
                WORD_START
            } else {
                GAP
            };
            if let Some(rest) = self.rest(i + 1, p) {
                let score = here + rest;
                if best.is_none_or(|(s, _)| score > s) {
                    best = Some((score, p));
                }
            }
        }
        self.memo[key] = Some(best);
        best
    }

    fn positions(&mut self, first: usize) -> Vec<usize> {
        let mut positions = vec![first];
        for i in 1..self.query.len() {
            let prev = *positions.last().unwrap();
            let (_, next) = self.step(i, prev).expect("点数を出せた当て方はたどれる");
            positions.push(next);
        }
        positions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn positions(query: &str, name: &str) -> Option<Vec<usize>> {
        find(query, name).map(|m| m.positions)
    }

    #[test]
    fn ignores_case() {
        assert_eq!(positions("CAL", "calendar"), Some(vec![0, 1, 2]));
        assert_eq!(positions("cal", "CALENDAR"), Some(vec![0, 1, 2]));
    }

    #[test]
    fn matches_letters_in_order_even_when_apart() {
        // 例: 「vsc」で「Visual Studio Code」。各単語の頭に当てる
        assert_eq!(positions("vsc", "Visual Studio Code"), Some(vec![0, 7, 14]));
        // 順番が逆なら当たらない
        assert_eq!(positions("csv", "Visual Studio Code"), None);
        // 足りない文字があれば当たらない
        assert_eq!(positions("vsx", "Visual Studio Code"), None);
    }

    #[test]
    fn classifies_where_the_match_starts() {
        assert_eq!(find("cal", "Calendar").unwrap().tier, Tier::NameStart);
        assert_eq!(find("cal", "Pocket Calc").unwrap().tier, Tier::WordStart);
        assert_eq!(find("edit", "TextEdit").unwrap().tier, Tier::WordStart);
        assert_eq!(find("cal", "Vocal Booth").unwrap().tier, Tier::Middle);
    }

    #[test]
    fn prefers_a_word_start_even_if_the_letter_appears_earlier() {
        // 「s」は「Visual」の 3 文字目にもあるが、「Studio」の頭に当てる
        let m = find("st", "Visual Studio").unwrap();
        assert_eq!((m.tier, m.positions), (Tier::WordStart, vec![7, 8]));
    }

    #[test]
    fn prefers_consecutive_letters_within_a_tier() {
        // どちらも名前の先頭から。「Notes」は続けて、「Nxx Oxx Txx」は飛び飛びに当たる
        let together = find("not", "Notes").unwrap();
        let apart = find("not", "Nxx Oxx Txx").unwrap();
        assert!(together.rank() < apart.rank());
    }

    #[test]
    fn empty_query_matches_everything_without_highlights() {
        assert_eq!(positions("", "Mail"), Some(vec![]));
        assert_eq!(positions("  ", "Mail"), Some(vec![]));
    }

    #[test]
    fn handles_non_ascii_names() {
        assert_eq!(positions("ノート", "家計簿ノート"), Some(vec![3, 4, 5]));
        assert_eq!(find("ノート", "家計簿ノート").unwrap().tier, Tier::Middle);
    }

    #[test]
    fn treats_hiragana_and_katakana_as_the_same() {
        assert_eq!(
            positions("かれんだー", "カレンダー"),
            Some(vec![0, 1, 2, 3, 4])
        );
        assert_eq!(positions("カレ", "かれんだー"), Some(vec![0, 1]));
        assert_eq!(positions("ゔぁ", "ヴァイオリン"), Some(vec![0, 1]));
        // 読み（ふりがな）では探さない
        assert_eq!(positions("けいさんき", "計算機"), None);
        // 濁点の有無は区別する
        assert_eq!(positions("か", "ガイド"), None);
    }

    #[test]
    fn treats_full_width_letters_as_half_width() {
        assert_eq!(positions("ＣＯ", "Code"), Some(vec![0, 1]));
        assert_eq!(positions("ｍａｉｌ", "Mail"), Some(vec![0, 1, 2, 3]));
    }

    #[test]
    fn byte_ranges_merge_neighbours_and_respect_multibyte_chars() {
        assert_eq!(byte_ranges("Visual Studio Code", &[0, 7, 8]), [0..1, 7..9]);
        // 「家計簿」は 1 文字 3 バイト
        assert_eq!(byte_ranges("家計簿ノート", &[3, 4]), vec![9..15]);
        assert!(byte_ranges("Mail", &[]).is_empty());
    }
}
