//! 履歴の文字列を「整えて戻す」ときの整え方。
//!
//! Web や文書からコピーした文字列には、前後の空白・改行や、行末の空白、何行も続く空行が付いてくることが多い。
//! 貼った先で整え直さなくて済むよう、次のように整える。
//!
//! - 前後の空行（空白だけの行も含む）を除く
//! - 空でない行に共通する頭の字下げ（半角空白・タブ・全角空白）を、全行から同じだけ外す。行どうしの相対的な字下げは残す。
//!   種類が混ざるときは、同じ並びの共通部分だけを外す（例: 「タブ＋空白」と「タブ＋全角空白」なら、タブ 1 つだけ）。
//!   1 行だけなら、その行の頭の空白が全部消える
//! - 各行の行末の空白（全角の空白も含む）を除く
//! - 3 行以上続く空行（空白だけの行も空行とみなす）は 1 行の空行にまとめる。1 行・2 行の空行はそのまま残す
//! - 改行は `\n` にそろえる（`\r\n` と `\r` も 1 つの改行として数える）
//!
//! 字下げしたコードの塊をコピーしたときに、1 行目の頭の空白だけが消えて字下げがずれないよう、
//! 全体を trim するのではなく、共通の字下げだけを外す。全角と半角、大文字と小文字は変えない。

/// まとめる空行の数。これ以上続く空行は 1 行にまとめる
pub const BLANK_RUN_TO_COLLAPSE: usize = 3;

/// 字下げとして数える文字（半角空白・タブ・全角空白）
const INDENT_CHARS: [char; 3] = [' ', '\t', '\u{3000}'];

/// `text` を整える（整え方はこのモジュールの説明のとおり）。
pub fn tidy(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.lines().map(str::trim_end).collect();
    // 前後の空行を除く（行末の空白を除いた後なので、空白だけの行も空になっている）
    let first = lines.iter().position(|l| !l.is_empty());
    let last = lines.iter().rposition(|l| !l.is_empty());
    let (Some(first), Some(last)) = (first, last) else {
        return String::new();
    };
    let lines = &lines[first..=last];
    let indent = common_indent(lines);
    let mut out: Vec<&str> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        if !lines[i].is_empty() {
            out.push(&lines[i][indent..]);
            i += 1;
            continue;
        }
        let run = lines[i..].iter().take_while(|l| l.is_empty()).count();
        let keep = if run >= BLANK_RUN_TO_COLLAPSE { 1 } else { run };
        out.extend(std::iter::repeat_n("", keep));
        i += run;
    }
    out.join("\n")
}

/// 空でない行に共通する頭の字下げのバイト数。字下げの文字が同じ並びで続く部分だけを数える
fn common_indent(lines: &[&str]) -> usize {
    let mut nonblank = lines.iter().filter(|l| !l.is_empty());
    let Some(first) = nonblank.next() else {
        return 0;
    };
    let head = |line: &str| {
        let end = line
            .find(|c| !INDENT_CHARS.contains(&c))
            .unwrap_or(line.len());
        line[..end].to_string()
    };
    let mut common = head(first);
    for line in nonblank {
        let len = common
            .char_indices()
            .zip(line.chars())
            .find(|((_, a), b)| a != b)
            .map_or_else(|| common.len().min(head(line).len()), |((i, _), _)| i);
        common.truncate(len);
        if common.is_empty() {
            break;
        }
    }
    common.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leading_and_trailing_spaces_and_newlines_are_removed() {
        assert_eq!(tidy("\n\n   見出しの文字列   \n\n"), "見出しの文字列");
        assert_eq!(tidy(" \n\t\n本文\n  \n"), "本文");
        assert_eq!(
            tidy("\t\u{3000}全角の空白も除く\u{3000}\t"),
            "全角の空白も除く"
        );
    }

    #[test]
    fn trailing_spaces_of_each_line_are_removed() {
        assert_eq!(
            tidy("一行目   \n二行目\t\n三行目\u{3000}"),
            "一行目\n二行目\n三行目"
        );
    }

    #[test]
    fn three_or_more_blank_lines_become_one() {
        // 空行 3 行 → 1 行
        assert_eq!(tidy("段落 1\n\n\n\n段落 2"), "段落 1\n\n段落 2");
        // 空行 5 行（空白だけの行を含む）→ 1 行
        assert_eq!(tidy("段落 1\n\n  \n\t\n\n\n段落 2"), "段落 1\n\n段落 2");
    }

    #[test]
    fn one_or_two_blank_lines_are_kept() {
        // 空行 1 行はそのまま
        assert_eq!(tidy("段落 1\n\n段落 2"), "段落 1\n\n段落 2");
        // 空行 2 行は「3 行以上」に当たらないのでそのまま
        assert_eq!(tidy("段落 1\n\n\n段落 2"), "段落 1\n\n\n段落 2");
    }

    #[test]
    fn indentation_inside_is_kept() {
        let code = "fn main() {\n    println!(\"作り物\");\n\n    // 字下げは残す\n}";
        assert_eq!(tidy(code), code);
    }

    #[test]
    fn an_indented_code_block_keeps_its_relative_indentation() {
        // 4 文字字下げした塊: 共通の 4 文字だけを外し、中の字下げの差（4 文字）は残す
        let copied = "\n\n    fn main() {\n        println!(\"作り物\");   \n\n    }\n\n";
        assert_eq!(tidy(copied), "fn main() {\n    println!(\"作り物\");\n\n}");
        // 1 行目のほうが深い字下げでも、共通の分（2 文字）だけを外す
        assert_eq!(
            tidy("      - 子の項目\n  - 親の項目"),
            "    - 子の項目\n- 親の項目"
        );
        // 空白だけの行は字下げの計算に入れない
        assert_eq!(tidy("    a\n \n    b"), "a\n\nb");
    }

    #[test]
    fn a_single_line_loses_its_leading_spaces() {
        assert_eq!(tidy("   一行だけ   "), "一行だけ");
        assert_eq!(tidy("\t\u{3000} 一行だけ"), "一行だけ");
    }

    #[test]
    fn nothing_is_removed_when_there_is_no_common_indentation() {
        let text = "見出し\n  字下げした行\n\t\tタブの行";
        assert_eq!(tidy(text), text);
        // 1 行目だけが字下げしていても、共通の字下げが無ければ外さない
        let text = "  1 行目\n2 行目";
        assert_eq!(tidy(text), text);
    }

    #[test]
    fn mixed_indent_characters_remove_only_the_shared_sequence() {
        // 「タブ＋空白」と「タブ＋全角空白」: 共通はタブ 1 つ
        assert_eq!(tidy("\t a\n\t\u{3000}b"), " a\n\u{3000}b");
        // 「空白 2 つ」と「タブ」: 同じ並びが無いので何も外さない
        assert_eq!(tidy("  a\n\tb"), "  a\n\tb");
        // 全角空白でそろえた字下げは外す
        assert_eq!(
            tidy("\u{3000}\u{3000}a\n\u{3000}\u{3000}\u{3000}b"),
            "a\n\u{3000}b"
        );
    }

    #[test]
    fn crlf_and_cr_are_treated_as_newlines() {
        assert_eq!(
            tidy("行 1 \r\n\r\n\r\n\r\n行 2\r行 3\r\n"),
            "行 1\n\n行 2\n行 3"
        );
    }

    #[test]
    fn already_tidy_text_is_unchanged() {
        for text in [
            "一行だけ",
            "a\nb",
            "a\n\nb",
            "中の  空白は  残す",
            "ABC abc ＡＢＣ",
        ] {
            let text = text.trim();
            assert_eq!(tidy(text), text);
        }
    }

    #[test]
    fn blank_text_becomes_empty() {
        assert_eq!(tidy(" \n\t\n "), "");
        assert_eq!(tidy(""), "");
    }
}
