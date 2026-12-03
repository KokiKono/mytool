//! 履歴の文字列を「整えて戻す」ときの整え方。
//!
//! Web や文書からコピーした文字列には、前後の空白・改行や、行末の空白、何行も続く空行が付いてくることが多い。
//! 貼った先で整え直さなくて済むよう、次のように整える。
//!
//! - 全体の前後の空白と改行を除く（1 行目の頭の空白も除く）
//! - 各行の行末の空白（全角の空白も含む）を除く
//! - 3 行以上続く空行（空白だけの行も空行とみなす）は 1 行の空行にまとめる
//! - 行の中の字下げ（2 行目以降の頭の空白）と、1 行・2 行の空行はそのまま残す
//! - 改行は `\n` にそろえる（`\r\n` と `\r` も 1 つの改行として数える）
//!
//! 全角と半角、大文字と小文字は変えない。

/// まとめる空行の数。これ以上続く空行は 1 行にまとめる
pub const BLANK_RUN_TO_COLLAPSE: usize = 3;

/// `text` を整える（整え方はこのモジュールの説明のとおり）。
pub fn tidy(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.lines().map(str::trim_end).collect();
    let mut out: Vec<&str> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        if !lines[i].is_empty() {
            out.push(lines[i]);
            i += 1;
            continue;
        }
        let run = lines[i..].iter().take_while(|l| l.is_empty()).count();
        let keep = if run >= BLANK_RUN_TO_COLLAPSE { 1 } else { run };
        out.extend(std::iter::repeat_n("", keep));
        i += run;
    }
    out.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leading_and_trailing_spaces_and_newlines_are_removed() {
        assert_eq!(tidy("\n\n   見出しの文字列   \n\n"), "見出しの文字列");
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
        // 前後の空白を除くので 1 行目の頭の空白は除くが、2 行目以降の字下げは残す
        assert_eq!(
            tidy("  - 項目 1\n    - 項目 2  \n"),
            "- 項目 1\n    - 項目 2"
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
            "  中の  空白は  残す",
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
