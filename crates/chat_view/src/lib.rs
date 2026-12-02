//! 要望入力画面の会話の一覧の見せ方のうち、GPUI に依存しない部分。
//! AI の返答の箇条書きの解釈（[`lines`]）、返答待ちの文言（[`waiting_label`]）、
//! 新しい発言で一覧を最後まで送るかの判定（[`is_following`]）を持つ。

use std::time::Duration;

use request::Pending;

/// 返答の 1 行をどう並べるか。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line<'a> {
    /// 空行。行の高さだけ空ける
    Blank,
    /// 字下げしない普通の文
    Text(&'a str),
    /// 箇条書きの項目と、その続きの行。`prefix` の後ろに `body` を置き、
    /// `body` が折り返したときは `prefix` の幅だけ字下げした位置にそろえる。
    /// 画面は等幅の字体で描くので、`prefix` の文字数が同じなら本文の始まりがそろう
    Hanging { prefix: String, body: &'a str },
}

/// 1 行が箇条書きの項目なら、字下げの深さ・記号・本文を返す。
struct Item<'a> {
    depth: usize,
    marker: String,
    body: &'a str,
}

/// 深すぎる字下げで本文の幅が無くならないよう、深さはここで止める
const MAX_DEPTH: usize = 3;

/// 行頭の空白を数える。タブは空白 4 つとみなす
fn indent_of(line: &str) -> usize {
    line.chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

fn parse_item(line: &str) -> Option<Item<'_>> {
    let depth = (indent_of(line) / 2).min(MAX_DEPTH);
    let rest = line.trim_start_matches([' ', '\t']);
    if let Some(body) = rest.strip_prefix("- ").or_else(|| rest.strip_prefix("* ")) {
        return Some(Item {
            depth,
            marker: "•".into(),
            body: body.trim_start(),
        });
    }
    // 「1. 」「12. 」。4 桁以上の数字で始まる行（「2026. 」など）は年号などの文とみなす
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if (1..=3).contains(&digits)
        && let Some(body) = rest[digits..].strip_prefix(". ")
    {
        return Some(Item {
            depth,
            marker: format!("{}.", &rest[..digits]),
            body: body.trim_start(),
        });
    }
    None
}

/// 返答を行ごとに分け、「1. 」と「- 」（「* 」も）で始まる行を字下げした箇条書きにする。
///
/// - 続けて並ぶ項目は、番号の桁が違っても本文の始まりをそろえる（「9.」と「10.」なら「 9.」にする）
/// - 行頭の空白 2 つごとに 1 段深くする
/// - 項目のすぐ後の、行頭に空白のある行は、その項目の続きとして本文の位置にそろえる
/// - それ以外（見出しや太字などの書式）は手を加えずそのまま返す
pub fn lines(text: &str) -> Vec<Line<'_>> {
    let raw: Vec<&str> = text.lines().collect();
    let items: Vec<Option<Item>> = raw.iter().map(|l| parse_item(l)).collect();
    let mut out = Vec::with_capacity(raw.len());
    // 直前の項目の、本文が始まる位置（文字数）
    let mut hanging: Option<usize> = None;
    let mut i = 0;
    while i < raw.len() {
        let line = raw[i];
        if items[i].is_none() {
            if line.trim().is_empty() {
                out.push(Line::Blank);
                hanging = None;
            } else if let (Some(width), true) = (hanging, indent_of(line) > 0) {
                out.push(Line::Hanging {
                    prefix: " ".repeat(width),
                    body: line.trim_start(),
                });
            } else {
                out.push(Line::Text(line));
                hanging = None;
            }
            i += 1;
            continue;
        }
        // 項目が続くあいだ（続きの行をはさんでもよい）を 1 つの並びとし、深さごとに記号の幅をそろえる
        let mut end = i;
        let mut widths = [0usize; MAX_DEPTH + 1];
        let mut j = i;
        while j < raw.len() {
            match &items[j] {
                Some(item) => {
                    let w = &mut widths[item.depth];
                    *w = (*w).max(item.marker.chars().count());
                    end = j + 1;
                }
                None if indent_of(raw[j]) > 0 && !raw[j].trim().is_empty() => {}
                None => break,
            }
            j += 1;
        }
        for k in i..end {
            match &items[k] {
                Some(item) => {
                    let indent: usize = widths[..item.depth].iter().map(|w| w + 1).sum();
                    let width = widths[item.depth];
                    let prefix = format!(
                        "{}{:>width$} ",
                        " ".repeat(indent),
                        item.marker,
                        width = width
                    );
                    hanging = Some(prefix.chars().count());
                    out.push(Line::Hanging {
                        prefix,
                        body: item.body,
                    });
                }
                None => out.push(Line::Hanging {
                    prefix: " ".repeat(hanging.unwrap_or(0)),
                    body: raw[k].trim_start(),
                }),
            }
        }
        i = end;
    }
    out
}

/// 返答待ちのあいだ会話の末尾に出す文言。経過した秒数を添えて、止まっていないことを示す。
pub fn waiting_label(pending: Pending, elapsed: Duration) -> String {
    let what = match pending {
        Pending::Reply => "AI が考えています",
        Pending::Draft => "条件書を書いています",
    };
    let secs = elapsed.as_secs();
    let time = if secs < 60 {
        format!("{secs} 秒")
    } else {
        format!("{} 分 {} 秒", secs / 60, secs % 60)
    };
    format!("{what}…（{time}）")
}

/// 一覧の最後からこの距離（論理ピクセル）以内なら、最後まで読んでいるとみなす。
/// 手で最後まで送ったときに少し足りなくても、追いかけるのをやめないため
pub const FOLLOW_SLACK: f32 = 24.0;

/// 新しい発言が届いたときに、一覧を最後まで送るか。
/// `offset` は上端からスクロールした量（0 以上）、`max_offset` はスクロールできる最大量。
/// 利用者が上へ戻って読んでいる最中（最後から [`FOLLOW_SLACK`] より離れている）は送らない。
pub fn is_following(offset: f32, max_offset: f32) -> bool {
    max_offset - offset <= FOLLOW_SLACK
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hanging(prefix: &str, body: &'static str) -> Line<'static> {
        Line::Hanging {
            prefix: prefix.into(),
            body,
        }
    }

    #[test]
    fn numbered_and_dash_items_hang_after_their_marker() {
        let text = "確かめます。\n1. 件数\n2. 画像\n\n- 一つ目\n- 二つ目";
        assert_eq!(
            lines(text),
            [
                Line::Text("確かめます。"),
                hanging("1. ", "件数"),
                hanging("2. ", "画像"),
                Line::Blank,
                hanging("• ", "一つ目"),
                hanging("• ", "二つ目"),
            ]
        );
    }

    #[test]
    fn markers_of_different_widths_line_up_their_bodies() {
        let text = (1..=10)
            .map(|n| format!("{n}. 項目"))
            .collect::<Vec<_>>()
            .join("\n");
        let got = lines(&text);
        assert_eq!(got[0], hanging(" 1. ", "項目"));
        assert_eq!(got[8], hanging(" 9. ", "項目"));
        assert_eq!(got[9], hanging("10. ", "項目"));
    }

    #[test]
    fn nested_items_indent_under_their_parent_body() {
        // 「1. 」の本文の位置（3 文字目）に子の記号が来る
        let text = "1. 親\n   - 子\n   - 子2\n2. 次";
        assert_eq!(
            lines(text),
            [
                hanging("1. ", "親"),
                hanging("   • ", "子"),
                hanging("   • ", "子2"),
                hanging("2. ", "次"),
            ]
        );
    }

    #[test]
    fn indented_line_after_an_item_continues_it() {
        let text = "1. 履歴は何件まで残しますか\n   例: 100 件\n本文に戻る";
        assert_eq!(
            lines(text),
            [
                hanging("1. ", "履歴は何件まで残しますか"),
                hanging("   ", "例: 100 件"),
                Line::Text("本文に戻る"),
            ]
        );
    }

    #[test]
    fn lines_that_only_look_like_items_stay_as_text() {
        let text = "2026. 年の話\n1.5 倍にする\n-1 度\n**太字**\n## 見出し\n1.";
        assert_eq!(
            lines(text),
            [
                Line::Text("2026. 年の話"),
                Line::Text("1.5 倍にする"),
                Line::Text("-1 度"),
                Line::Text("**太字**"),
                Line::Text("## 見出し"),
                Line::Text("1."),
            ]
        );
    }

    #[test]
    fn indented_text_without_a_preceding_item_is_plain_text() {
        assert_eq!(lines("  字下げ"), [Line::Text("  字下げ")]);
        assert_eq!(
            lines("- a\n\n  b"),
            [hanging("• ", "a"), Line::Blank, Line::Text("  b")]
        );
    }

    #[test]
    fn waiting_label_counts_seconds_then_minutes() {
        let label = |p, s| waiting_label(p, Duration::from_secs(s));
        assert_eq!(label(Pending::Reply, 0), "AI が考えています…（0 秒）");
        assert_eq!(label(Pending::Reply, 59), "AI が考えています…（59 秒）");
        assert_eq!(
            label(Pending::Draft, 65),
            "条件書を書いています…（1 分 5 秒）"
        );
    }

    #[test]
    fn follows_only_when_near_the_bottom() {
        // 一覧が枠に収まっていてスクロールできない
        assert!(is_following(0.0, 0.0));
        // 最後まで送っている・あと少しで最後
        assert!(is_following(300.0, 300.0));
        assert!(is_following(300.0 - FOLLOW_SLACK, 300.0));
        // 上へ戻って読んでいる
        assert!(!is_following(300.0 - FOLLOW_SLACK - 1.0, 300.0));
        assert!(!is_following(0.0, 300.0));
    }
}
