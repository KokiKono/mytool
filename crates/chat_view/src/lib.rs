//! 要望入力画面の会話の一覧の見せ方のうち、GPUI に依存しない部分。
//! AI の返答と条件書の書き方の解釈（[`lines`]）、返答待ちの文言（[`waiting_label`]）、
//! 新しい発言で一覧を最後まで送るかの判定（[`is_following`]）を持つ。

use std::ops::Range;
use std::time::Duration;

use request::Pending;

/// 1 行の中の文。「`コード`」の部分は記号を外し、`code` にその範囲（`text` のバイト位置）を持つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inline {
    pub text: String,
    pub code: Vec<Range<usize>>,
}

/// 「`」で囲んだ部分をコードとして拾う。閉じる「`」が無いものと、中身が空の「``」は、そのまま文として残す
pub fn inline(line: &str) -> Inline {
    let mut text = String::with_capacity(line.len());
    let mut code = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find('`') {
        let after = &rest[open + 1..];
        match after.find('`') {
            Some(close) if close > 0 => {
                text.push_str(&rest[..open]);
                let start = text.len();
                text.push_str(&after[..close]);
                code.push(start..text.len());
                rest = &after[close + 1..];
            }
            // 「``」は中身が無いので、2 つとも文として残し、その後ろから探し直す
            Some(_) => {
                text.push_str(&rest[..open + 2]);
                rest = &after[1..];
            }
            None => break,
        }
    }
    text.push_str(rest);
    Inline { text, code }
}

/// 返答の 1 行をどう並べるか。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// 空行。行の高さだけ空ける
    Blank,
    /// 「# 」「## 」「### 」で始まる行。記号を外した文を太字で出し、前後に間を空ける。
    /// `level` は「#」の数（1〜3）
    Heading { level: u8, text: Inline },
    /// 字下げしない普通の文
    Text(Inline),
    /// 箇条書きの項目と、その続きの行。`prefix` の後ろに `body` を置き、
    /// `body` が折り返したときは `prefix` の幅だけ字下げした位置にそろえる。
    /// 画面は等幅の字体で描くので、`prefix` の文字数が同じなら本文の始まりがそろう
    Hanging { prefix: String, body: Inline },
}

/// 1 行が箇条書きの項目なら、字下げの深さ・記号・本文を返す。
struct Item<'a> {
    depth: usize,
    marker: String,
    body: &'a str,
}

/// 深すぎる字下げで本文の幅が無くならないよう、深さはここで止める
const MAX_DEPTH: usize = 3;

/// 行頭の字下げに使われる空白。全角の空白も含める
const INDENT: [char; 3] = [' ', '\t', '\u{3000}'];

/// 行頭の空白を数える。タブは空白 4 つ、全角の空白は 2 つとみなす
fn indent_of(line: &str) -> usize {
    line.chars()
        .take_while(|c| INDENT.contains(c))
        .map(|c| match c {
            '\t' => 4,
            '\u{3000}' => 2,
            _ => 1,
        })
        .sum()
}

/// 記号の後ろの本文。空なら項目とみなさない（「- 」だけの行や「1．」だけの行は文のまま出す）
fn non_empty(body: &str) -> Option<&str> {
    let body = body.trim_start_matches(INDENT);
    (!body.trim().is_empty()).then_some(body)
}

/// 記号と本文に分ける。画面の記号は「•」「1.」「1)」にそろえる。
/// 全角の「・」「．」は半角の 2 文字分の幅で描かれ、等幅の字下げがずれるため
fn split_marker(rest: &str) -> Option<(String, &str)> {
    for bullet in ["- ", "* ", "• "] {
        if let Some(body) = rest.strip_prefix(bullet) {
            return Some(("•".into(), non_empty(body)?));
        }
    }
    // 「・」は後ろに空白を置かないことが多い。「・・・」のような区切りは項目にしない
    if let Some(body) = rest.strip_prefix('・') {
        let body = non_empty(body)?;
        return (!body.starts_with('・')).then(|| ("•".into(), body));
    }
    // 「1. 」「1) 」「1．」。4 桁以上の数字で始まる行（「2026. 」など）は年号などの文とみなす
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if !(1..=3).contains(&digits) {
        return None;
    }
    let (number, after) = rest.split_at(digits);
    for (sep, shown) in [(". ", "."), (") ", ")")] {
        if let Some(body) = after.strip_prefix(sep) {
            return Some((format!("{number}{shown}"), non_empty(body)?));
        }
    }
    // 全角の「．」「）」は、日本語では後ろに空白を置かずに書くので空白を求めない。
    // ただし「1．5 倍」のように数字が続くものは小数などの文とみなす
    for (sep, shown) in [('．', "."), ('）', ")")] {
        if let Some(body) = after.strip_prefix(sep) {
            let body = non_empty(body)?;
            return (!body.starts_with(|c: char| c.is_ascii_digit()))
                .then(|| (format!("{number}{shown}"), body));
        }
    }
    None
}

fn parse_item(line: &str) -> Option<Item<'_>> {
    let depth = (indent_of(line) / 2).min(MAX_DEPTH);
    let (marker, body) = split_marker(line.trim_start_matches(INDENT))?;
    Some(Item {
        depth,
        marker,
        body,
    })
}

/// 行頭（字下げなし）の「# 」「## 」「### 」を見出しとして、深さと記号を外した文を返す
fn parse_heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if !(1..=3).contains(&hashes) {
        return None;
    }
    let body = line[hashes..].strip_prefix(' ')?.trim();
    (!body.is_empty()).then_some((hashes as u8, body))
}

/// 返答を行ごとに分け、見出しと箇条書きを見分ける。
///
/// - 「# 」「## 」「### 」で始まる行は見出しにする。見出しのすぐ前後の空行は、見出しの間と重なるので除く
/// - 「1. 」「1) 」「1．」「- 」「* 」「• 」「・」で始まる行は、字下げした箇条書きにする
/// - 続けて並ぶ項目は、番号の桁が違っても本文の始まりをそろえる（「9.」と「10.」なら「 9.」にする）
/// - 行頭の空白 2 つごとに 1 段深くする
/// - 項目のすぐ後の、行頭に空白のある行は、その項目の続きとして本文の位置にそろえる
/// - 「`コード`」はどの行でも拾う
/// - それ以外（表や太字などの書式）は手を加えずそのまま返す
pub fn lines(text: &str) -> Vec<Line> {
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
                    body: inline(line.trim_start_matches(INDENT)),
                });
            } else if let Some((level, body)) = parse_heading(line) {
                out.push(Line::Heading {
                    level,
                    text: inline(body),
                });
                hanging = None;
            } else {
                out.push(Line::Text(inline(line)));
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
                        body: inline(item.body),
                    });
                }
                None => out.push(Line::Hanging {
                    prefix: " ".repeat(hanging.unwrap_or(0)),
                    body: inline(raw[k].trim_start_matches(INDENT)),
                }),
            }
        }
        i = end;
    }
    drop_blanks_around_headings(out)
}

/// 見出しに接する空行を除く。見出しの前後の間は画面の側で空けるので、空行を残すと間が倍になる
fn drop_blanks_around_headings(lines: Vec<Line>) -> Vec<Line> {
    let is_heading = |line: Option<&Line>| matches!(line, Some(Line::Heading { .. }));
    let mut keep = vec![true; lines.len()];
    let mut i = 0;
    while i < lines.len() {
        if lines[i] != Line::Blank {
            i += 1;
            continue;
        }
        let start = i;
        while i < lines.len() && lines[i] == Line::Blank {
            i += 1;
        }
        let before = start.checked_sub(1).and_then(|b| lines.get(b));
        if is_heading(before) || is_heading(lines.get(i)) {
            keep[start..i].fill(false);
        }
    }
    lines
        .into_iter()
        .zip(keep)
        .filter_map(|(line, keep)| keep.then_some(line))
        .collect()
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

    fn hanging(prefix: &str, body: &str) -> Line {
        Line::Hanging {
            prefix: prefix.into(),
            body: inline(body),
        }
    }

    fn text(line: &str) -> Line {
        Line::Text(inline(line))
    }

    fn heading(level: u8, line: &str) -> Line {
        Line::Heading {
            level,
            text: inline(line),
        }
    }

    /// コードを 1 か所だけ含む文
    fn one_code(text: &str, code: Range<usize>) -> Inline {
        Inline {
            text: text.into(),
            code: vec![code],
        }
    }

    fn plain(text: &str) -> Inline {
        Inline {
            text: text.into(),
            code: vec![],
        }
    }

    #[test]
    fn numbered_and_dash_items_hang_after_their_marker() {
        let reply = "確かめます。\n1. 件数\n2. 画像\n\n- 一つ目\n- 二つ目";
        assert_eq!(
            lines(reply),
            [
                text("確かめます。"),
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
        let reply = (1..=10)
            .map(|n| format!("{n}. 項目"))
            .collect::<Vec<_>>()
            .join("\n");
        let got = lines(&reply);
        assert_eq!(got[0], hanging(" 1. ", "項目"));
        assert_eq!(got[8], hanging(" 9. ", "項目"));
        assert_eq!(got[9], hanging("10. ", "項目"));
    }

    #[test]
    fn nested_items_indent_under_their_parent_body() {
        // 「1. 」の本文の位置（3 文字目）に子の記号が来る
        let reply = "1. 親\n   - 子\n   - 子2\n2. 次";
        assert_eq!(
            lines(reply),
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
        let reply = "1. 履歴は何件まで残しますか\n   例: 100 件\n本文に戻る";
        assert_eq!(
            lines(reply),
            [
                hanging("1. ", "履歴は何件まで残しますか"),
                hanging("   ", "例: 100 件"),
                text("本文に戻る"),
            ]
        );
    }

    #[test]
    fn lines_that_only_look_like_items_stay_as_text() {
        let reply = "2026. 年の話\n1.5 倍にする\n-1 度\n**太字**\n1.";
        assert_eq!(
            lines(reply),
            [
                text("2026. 年の話"),
                text("1.5 倍にする"),
                text("-1 度"),
                text("**太字**"),
                text("1."),
            ]
        );
    }

    #[test]
    fn indented_text_without_a_preceding_item_is_plain_text() {
        assert_eq!(lines("  字下げ"), [text("  字下げ")]);
        assert_eq!(
            lines("- a\n\n  b"),
            [hanging("• ", "a"), Line::Blank, text("  b")]
        );
    }

    #[test]
    fn headings_drop_their_marks_and_the_blank_lines_around_them() {
        let reply = "# 今回の条件\n\n## ゴール\n\n本文\n\n### 細かい話\n- 項目\n\n終わり";
        assert_eq!(
            lines(reply),
            [
                heading(1, "今回の条件"),
                heading(2, "ゴール"),
                text("本文"),
                heading(3, "細かい話"),
                hanging("• ", "項目"),
                Line::Blank,
                text("終わり"),
            ]
        );
    }

    #[test]
    fn heading_ends_the_list_above_it() {
        // 見出しは字下げしないので、前の項目の続きにはならない
        assert_eq!(
            lines("1. 一つ目\n## 次の節\n  字下げ"),
            [
                hanging("1. ", "一つ目"),
                heading(2, "次の節"),
                text("  字下げ"),
            ]
        );
    }

    #[test]
    fn lines_that_only_look_like_headings_stay_as_text() {
        let reply =
            "#### 深すぎる見出し\n##見出しに空白が無い\n#\n## \n#タグ\n  ## 字下げした見出し";
        assert_eq!(
            lines(reply),
            [
                text("#### 深すぎる見出し"),
                text("##見出しに空白が無い"),
                text("#"),
                text("## "),
                text("#タグ"),
                text("  ## 字下げした見出し"),
            ]
        );
    }

    #[test]
    fn other_list_marks_hang_like_numbered_and_dash_items() {
        // 全角の「．」「）」は後ろに空白が無くても、半角の「1) 」は空白があるときだけ項目にする
        let reply = "1) 半角の括弧\n2．全角の点\n3）全角の括弧\n\n・中黒\n* 星\n• 点";
        assert_eq!(
            lines(reply),
            [
                hanging("1) ", "半角の括弧"),
                hanging("2. ", "全角の点"),
                hanging("3) ", "全角の括弧"),
                Line::Blank,
                hanging("• ", "中黒"),
                hanging("• ", "星"),
                hanging("• ", "点"),
            ]
        );
    }

    #[test]
    fn marks_without_a_body_or_that_are_part_of_a_sentence_stay_as_text() {
        let reply = "・・・\n1．\n- \n1)を見る\n2026) 年\n•点\n1．5 倍にする\n2）3 の順";
        assert_eq!(
            lines(reply),
            [
                text("・・・"),
                text("1．"),
                text("- "),
                text("1)を見る"),
                text("2026) 年"),
                text("•点"),
                text("1．5 倍にする"),
                text("2）3 の順"),
            ]
        );
    }

    #[test]
    fn items_indented_by_two_or_more_spaces_go_one_level_deeper() {
        // 「・」の本文は 2 文字目から始まるので、子の「・」はその位置に並ぶ
        let reply = "・親\n  ・子\n    ・孫\n・次\n\n1) 番号\n  * 子\n  　全角の空白で続く行";
        assert_eq!(
            lines(reply),
            [
                hanging("• ", "親"),
                hanging("  • ", "子"),
                hanging("    • ", "孫"),
                hanging("• ", "次"),
                Line::Blank,
                hanging("1) ", "番号"),
                hanging("   • ", "子"),
                hanging("     ", "全角の空白で続く行"),
            ]
        );
        // 全角の空白 1 つも空白 2 つと同じ深さにする
        assert_eq!(
            lines("- 親\n　- 子"),
            [hanging("• ", "親"), hanging("  • ", "子")]
        );
    }

    #[test]
    fn code_spans_drop_their_backticks_and_remember_where_they_are() {
        assert_eq!(
            inline("`scripts/verify.sh` を `2` 回"),
            Inline {
                text: "scripts/verify.sh を 2 回".into(),
                code: vec![0..17, 22..23],
            }
        );
        // 日本語の中のコードも、バイト位置で指す
        let got = inline("設定は`MYTOOL_DEMO`で選ぶ");
        assert_eq!(got.text, "設定はMYTOOL_DEMOで選ぶ");
        assert_eq!(&got.text[got.code[0].clone()], "MYTOOL_DEMO");
    }

    #[test]
    fn backticks_without_a_pair_or_with_nothing_inside_stay_as_text() {
        assert_eq!(inline("閉じない `コード"), plain("閉じない `コード"));
        assert_eq!(inline("空の `` は文"), plain("空の `` は文"));
        assert_eq!(inline("`` `a`"), one_code("`` a", 3..4));
    }

    #[test]
    fn code_spans_are_found_in_headings_items_and_continued_lines() {
        let got = lines("## `crates/chat_view`\n- `lines` を使う\n  続きの `行`");
        assert_eq!(
            got[0],
            Line::Heading {
                level: 2,
                text: one_code("crates/chat_view", 0..16),
            }
        );
        assert_eq!(
            got[1],
            Line::Hanging {
                prefix: "• ".into(),
                body: one_code("lines を使う", 0..5),
            }
        );
        let Line::Hanging { body, .. } = &got[2] else {
            panic!("続きの行は字下げする: {:?}", got[2]);
        };
        assert_eq!(&body.text[body.code[0].clone()], "行");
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
