//! 行の幅に収まらない名前を、末尾を「…」にして切る。
//!
//! 文字の幅は画面のフォントで決まるので、測り方は呼び出し側から渡す（画面では GPUI の文字の形を測り、テストでは偽の幅を使う）。

use std::ops::Range;

/// 切ったときに末尾に付ける文字
pub const ELLIPSIS: &str = "…";

/// `text` が幅 `max` に収まらないとき、「…」を付けても収まる一番長い先頭の長さ（バイト数）を返す。収まるなら `None`。
/// `width_of(end)` は `text[..end]` の幅を返す（`end` は文字の境目）。`ellipsis` は「…」の幅
pub fn cut_point(
    text: &str,
    max: f32,
    ellipsis: f32,
    mut width_of: impl FnMut(usize) -> f32,
) -> Option<usize> {
    if text.is_empty() || width_of(text.len()) <= max {
        return None;
    }
    let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    // ends[k] は先頭 k 文字の長さ。先頭が長いほど幅も広いので、収まる一番長いものを二分探索で探す
    let (mut lo, mut hi) = (0, ends.len() - 1);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if width_of(ends[mid]) + ellipsis <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    Some(ends[lo])
}

/// 先頭 `cut` バイトで切った名前に合わせて、強調の範囲を切り詰める。切った後ろに入る範囲は捨てる
pub fn clip_ranges(ranges: &[Range<usize>], cut: usize) -> Vec<Range<usize>> {
    ranges
        .iter()
        .filter(|r| r.start < cut)
        .map(|r| r.start..r.end.min(cut))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 英数字は 1、それ以外（日本語）は 2 の幅とみなす偽の測り方
    fn width(text: &str) -> impl FnMut(usize) -> f32 + '_ {
        |end| {
            text[..end]
                .chars()
                .map(|c| if c.is_ascii() { 1.0 } else { 2.0 })
                .sum()
        }
    }

    #[test]
    fn leaves_text_that_fits() {
        assert_eq!(cut_point("Mail", 4.0, 1.0, width("Mail")), None);
        // 空の名前は、使える幅が負でも切らない
        assert_eq!(cut_point("", -5.0, 1.0, width("")), None);
    }

    #[test]
    fn cuts_so_that_the_ellipsis_also_fits() {
        // 幅 6 に「Calculator」（幅 10）。「…」の幅 1 を足して収まるのは先頭 5 文字「Calcu」
        assert_eq!(
            cut_point("Calculator", 6.0, 1.0, width("Calculator")),
            Some(5)
        );
        // 日本語は 1 文字 2 の幅・3 バイト。幅 7 なら「画像を」（幅 6）＋「…」
        let name = "画像をまとめて縮小";
        assert_eq!(cut_point(name, 7.0, 1.0, width(name)), Some(9));
        assert_eq!(&name[..9], "画像を");
    }

    #[test]
    fn keeps_nothing_but_the_ellipsis_when_even_one_letter_does_not_fit() {
        assert_eq!(cut_point("計算機", 2.0, 1.0, width("計算機")), Some(0));
    }

    #[test]
    fn clips_highlights_to_the_kept_part() {
        let ranges = [0..2, 4..8, 9..10];
        assert_eq!(clip_ranges(&ranges, 6), [0..2, 4..6]);
        assert_eq!(clip_ranges(&ranges, 20), ranges);
        assert!(clip_ranges(&ranges, 0).is_empty());
    }
}
