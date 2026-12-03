//! プレビューの本文を、決まった幅で見た目の行に分ける規則。GPUI に依存しない（文字の幅は [`Measure`] から受け取る）。
//!
//! - 改行で分けた 1 行（論理行）ごとに、幅に収まるところで折り返す。英数字が続くところ（英単語や URL）は
//!   空白か、日本語の字との境で折り返す。1 語が幅より長いときだけ、語の途中で折り返す
//! - ぶら下げ字下げ: 行の頭が空白や「- 」「・」「1. 」のような印で始まる行は、折り返した 2 行目以降を、
//!   1 行目の本文の頭（印の後ろ）にそろえる。どこまでを印とみなすかは [`hang_prefix_len`]。
//!   印が長くて本文の幅が半分を切るときは、字下げせずに左端から続ける（1 行に数文字しか入らなくなるため）
//! - 行頭禁則: 「。」「、」「）」「」」などの閉じる記号（[`is_closing`]）、小書きの仮名「ッ」「ゃ」、長音「ー」、
//!   繰り返し記号「々」（[`is_no_start`]）が行の頭に来るときは、折り返す位置を 1 文字前にずらし、
//!   前の行の最後の字と一緒に次の行へ送る。禁則の字が続くときは、続く分だけ前にずらす
//! - 行末禁則: 「（」「「」などの開く記号（[`is_opening`]）が行の終わりに来るときは、開く記号から次の行へ送る
//! - どちらの禁則も、ずらすと前の行が空になるときは、ずらさずに禁則を破る（1 行に 1 字は置く）
//! - 行の終わりの空白は幅に数えない（見えないため）。次の行の頭に空白を残さない
//! - 見た目の行はどれも同じ高さなので、描くのは見えている行と前後の少しだけにする（[`visible_lines`]）。
//!   上限の 5 万字を 1 行ずつ組むと、スクロールのたびに何千行も組み直して画面が止まるため

use std::ops::Range;

/// 文字の幅の測り方。画面では実際のフォントで、テストでは作り物の幅で測る
pub trait Measure {
    /// 改行を含まない `line` の、字の境目ごとの左端からの位置。長さは字の数 + 1 で、最初は 0、最後は行全体の幅
    fn positions(&mut self, line: &str) -> Vec<f32>;
}

/// 見た目の 1 行
#[derive(Clone, Debug, PartialEq)]
pub struct VisualLine {
    /// 本文の中のバイトの範囲。改行は含まない
    pub range: Range<usize>,
    /// 左に空ける幅。論理行の 1 行目は 0、折り返した行はぶら下げの幅
    pub indent: f32,
}

/// 本文 `text`（改行は `\n`）を、幅 `width` の見た目の行に分ける。空の行も 1 行として返す
pub fn wrap_text(text: &str, width: f32, measure: &mut dyn Measure) -> Vec<VisualLine> {
    let mut lines = Vec::new();
    let mut base = 0;
    for line in text.split('\n') {
        wrap_line(line, base, width, measure, &mut lines);
        base += line.len() + 1;
    }
    lines
}

/// 見た目の行が `total` 行あり、どれも高さ `line_height` のとき、本文の上端から `scrolled` だけ下を頭に、
/// 高さ `viewport` が見えているなら、何行目から何行目の手前までを描けばよいか。見えている行の前後に `margin` 行ずつ足す
pub fn visible_lines(
    total: usize,
    line_height: f32,
    scrolled: f32,
    viewport: f32,
    margin: usize,
) -> Range<usize> {
    if line_height <= 0. {
        return 0..total;
    }
    let scrolled = scrolled.max(0.);
    let first = (scrolled / line_height).floor() as usize;
    let last = ((scrolled + viewport.max(0.)) / line_height).ceil() as usize;
    let start = first.saturating_sub(margin).min(total);
    let end = last.saturating_add(margin).min(total);
    start..end.max(start)
}

/// 論理行 1 行を折り返して `out` に足す。`base` は本文の中での行の頭のバイト位置
fn wrap_line(
    line: &str,
    base: usize,
    width: f32,
    measure: &mut dyn Measure,
    out: &mut Vec<VisualLine>,
) {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let n = chars.len();
    let byte = |i: usize| base + chars.get(i).map_or(line.len(), |&(b, _)| b);
    let x = measure.positions(line);
    debug_assert_eq!(x.len(), n + 1, "字の境目の数が合わない");
    if n == 0 || x[n] <= width {
        out.push(VisualLine {
            range: base..base + line.len(),
            indent: 0.,
        });
        return;
    }
    let prefix = line[..hang_prefix_len(line)].chars().count();
    let hang = if width - x[prefix] >= width / 2. {
        x[prefix]
    } else {
        0.
    };

    let mut start = 0;
    while start < n {
        let indent = if start == 0 { 0. } else { hang };
        let end = line_end(&chars, &x, start, width - indent);
        out.push(VisualLine {
            range: byte(start)..byte(end),
            indent,
        });
        start = end;
    }
}

/// `start` 番目の字から始まる見た目の行が、何番目の字の手前で終わるか。`avail` はその行に使える幅
fn line_end(chars: &[(usize, char)], x: &[f32], start: usize, avail: f32) -> usize {
    let n = chars.len();
    let c = |i: usize| chars[i].1;
    // 幅に収まるところまで進める。1 字も入らなくても 1 字は置く
    let mut end = start + 1;
    while end < n && x[end + 1] - x[start] <= avail {
        end += 1;
    }
    if end == n {
        return n;
    }
    // 行の終わりの空白は、幅を超えてもこの行に置く
    if c(end).is_whitespace() {
        while end < n && c(end).is_whitespace() {
            end += 1;
        }
        return end;
    }
    // 英数字の途中なら、手前の折り返せるところまで戻る。無ければ語の途中で折り返す
    if is_word_char(c(end - 1)) && is_word_char(c(end)) {
        let mut j = end - 1;
        while j > start && is_word_char(c(j - 1)) && is_word_char(c(j)) {
            j -= 1;
        }
        if j > start {
            end = j;
        }
    }
    // 禁則。折り返す位置の前後が禁則に触れるなら、触れないところまで前へずらし、前の字ごと次の行へ送る。
    // ずらすと行が空になるときは、ずらさずに禁則を破る（1 行に 1 字は置き、無限に送らない）
    let mut moved = end;
    while moved > start && !can_break_between(c(moved - 1), c(moved)) {
        moved -= 1;
    }
    if moved > start {
        end = moved;
    }
    end
}

/// `before` で行を終え、`after` で次の行を始めてよいか。
/// 閉じる記号・小書きの仮名・長音などを行の頭に置かず（行頭禁則）、開く括弧を行の終わりに置かない（行末禁則）
fn can_break_between(before: char, after: char) -> bool {
    !is_opening(before) && !is_closing(after) && !is_no_start(after)
}

/// 英単語や URL のように、続けて書かれていれば途中で折り返さない字。空白でなく、CJK の字（U+2E80 から）より前の字
fn is_word_char(c: char) -> bool {
    !c.is_whitespace() && (c as u32) < 0x2E80
}

/// 行の頭に来てはいけない閉じる記号（句読点・閉じ括弧・疑問符など）
pub fn is_closing(c: char) -> bool {
    matches!(
        c,
        '、' | '。'
            | '，'
            | '．'
            | ','
            | '.'
            | '）'
            | ')'
            | '」'
            | '』'
            | '】'
            | '〕'
            | '〉'
            | '》'
            | '］'
            | ']'
            | '｝'
            | '}'
            | '〗'
            | '〙'
            | '〛'
            | '’'
            | '”'
            | '〟'
            | '！'
            | '!'
            | '？'
            | '?'
            | '：'
            | ':'
            | '；'
            | ';'
            | '・'
            | '…'
            | '‥'
    )
}

/// 行の終わりに来てはいけない開く記号（開き括弧・開きかぎ括弧・開き引用符）
pub fn is_opening(c: char) -> bool {
    matches!(
        c,
        '（' | '('
            | '「'
            | '『'
            | '【'
            | '〔'
            | '〈'
            | '《'
            | '［'
            | '['
            | '｛'
            | '{'
            | '〖'
            | '〘'
            | '〚'
            | '‘'
            | '“'
            | '〝'
            | '｢'
    )
}

/// 閉じる記号のほかに、行の頭に来てはいけない字。小書きの仮名、長音、繰り返し記号
pub fn is_no_start(c: char) -> bool {
    matches!(
        c,
        'ぁ' | 'ぃ'
            | 'ぅ'
            | 'ぇ'
            | 'ぉ'
            | 'っ'
            | 'ゃ'
            | 'ゅ'
            | 'ょ'
            | 'ゎ'
            | 'ゕ'
            | 'ゖ'
            | 'ァ'
            | 'ィ'
            | 'ゥ'
            | 'ェ'
            | 'ォ'
            | 'ッ'
            | 'ャ'
            | 'ュ'
            | 'ョ'
            | 'ヮ'
            | 'ヵ'
            | 'ヶ'
            | 'ｧ'..='ｯ' | 'ー' | 'ｰ' | '々' | 'ゝ' | 'ゞ' | 'ヽ' | 'ヾ'
    )
}

/// 行の頭の、字下げと印の長さ（バイト）。折り返した行は、ここまでの幅だけ字下げする。
///
/// 頭の空白（半角・全角）に続けて、次のどれかがあれば印とみなし、印の後ろの空白までを含める。
/// 印が無ければ頭の空白だけを返す（空白で字下げした行も、字下げをそろえるため）
///
/// - 「-」「*」「+」「•」の後ろに空白（Markdown の箇条書き）
/// - 「・」「●」「○」「■」「□」「◆」「◇」「▶」「※」「→」（後ろの空白は無くてもよい）
/// - 「①」〜「⑳」（後ろの空白は無くてもよい）
/// - 数字 1〜3 桁の後ろに「.」「)」「．」「）」と空白（「1. 」「2) 」）
/// - 「(1)」「（1）」（後ろの空白は無くてもよい）
pub fn hang_prefix_len(line: &str) -> usize {
    let indent = line.len() - line.trim_start_matches([' ', '\u{3000}']).len();
    let rest = &line[indent..];
    match marker_len(rest) {
        Some(marker) => {
            let after = &rest[marker..];
            indent + marker + (after.len() - after.trim_start_matches([' ', '\u{3000}']).len())
        }
        None => indent,
    }
}

/// `rest` の頭の印の長さ（バイト。後ろの空白は含めない）。印でなければ None
fn marker_len(rest: &str) -> Option<usize> {
    let spaced = |len: usize| rest[len..].starts_with([' ', '\u{3000}']).then_some(len);
    let mut chars = rest.chars();
    let first = chars.next()?;
    match first {
        '-' | '*' | '+' | '•' => spaced(first.len_utf8()),
        '・' | '●' | '○' | '■' | '□' | '◆' | '◇' | '▶' | '※' | '→' | '①'..='⑳' => {
            Some(first.len_utf8())
        }
        '(' | '（' => {
            let digits = digits_len(&rest[first.len_utf8()..])?;
            let close = if first == '(' { ')' } else { '）' };
            let len = first.len_utf8() + digits;
            rest[len..]
                .starts_with(close)
                .then(|| len + close.len_utf8())
        }
        _ => {
            let digits = digits_len(rest)?;
            let mark = rest[digits..].chars().next()?;
            matches!(mark, '.' | ')' | '．' | '）')
                .then(|| digits + mark.len_utf8())
                .and_then(spaced)
        }
    }
}

/// 頭の数字（半角か全角、1〜3 桁）の長さ（バイト）。数字で始まらないか、4 桁以上なら None
fn digits_len(s: &str) -> Option<usize> {
    let mut len = 0;
    let mut count = 0;
    for c in s.chars() {
        if !(c.is_ascii_digit() || ('０'..='９').contains(&c)) {
            break;
        }
        len += c.len_utf8();
        count += 1;
    }
    (1..=3).contains(&count).then_some(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 半角は幅 1、それ以外（全角）は幅 2 として測る
    struct Cells;

    impl Measure for Cells {
        fn positions(&mut self, line: &str) -> Vec<f32> {
            let mut x = 0.;
            let mut out = vec![0.];
            for c in line.chars() {
                x += if c.is_ascii() { 1. } else { 2. };
                out.push(x);
            }
            out
        }
    }

    /// 幅 `width` で折り返した見た目の行を、字下げの幅と文字列の組にする
    fn wrap(text: &str, width: f32) -> Vec<(f32, &str)> {
        wrap_text(text, width, &mut Cells)
            .into_iter()
            .map(|l| (l.indent, &text[l.range]))
            .collect()
    }

    #[test]
    fn short_lines_and_empty_lines_stay_as_they_are() {
        assert_eq!(
            wrap("SELECT id\n\nFROM t", 20.),
            [(0., "SELECT id"), (0., ""), (0., "FROM t")]
        );
        assert_eq!(wrap("", 20.), [(0., "")]);
        // 幅ちょうどは折り返さない（全角 5 字で幅 10）
        assert_eq!(wrap("あいうえお", 10.), [(0., "あいうえお")]);
    }

    #[test]
    fn ranges_point_into_the_whole_text() {
        let text = "ab\nあいうえおか";
        let lines = wrap_text(text, 6., &mut Cells);
        assert_eq!(lines.len(), 3);
        assert_eq!(&text[lines[1].range.clone()], "あいう");
        assert_eq!(&text[lines[2].range.clone()], "えおか");
        assert_eq!(lines[2].range.end, text.len());
    }

    #[test]
    fn japanese_wraps_at_any_character() {
        // 幅 10 に全角 5 字ずつ
        assert_eq!(
            wrap("あいうえおかきくけこさし", 10.),
            [(0., "あいうえお"), (0., "かきくけこ"), (0., "さし")]
        );
    }

    #[test]
    fn english_wraps_at_spaces_and_keeps_trailing_spaces_on_the_line() {
        assert_eq!(
            wrap("hello world again", 12.),
            [(0., "hello world "), (0., "again")]
        );
        // 語の途中で幅を超えたら、その語の頭から次の行にする
        assert_eq!(
            wrap("one two three", 10.),
            [(0., "one two "), (0., "three")]
        );
    }

    #[test]
    fn a_word_longer_than_the_width_is_cut_in_the_middle() {
        assert_eq!(
            wrap("https://example.com/a/very/long", 10.),
            [
                (0., "https://ex"),
                (0., "ample.com/"),
                (0., "a/very/lon"),
                (0., "g")
            ]
        );
    }

    #[test]
    fn english_next_to_japanese_can_wrap_at_the_boundary() {
        // 幅 9 では「GPU」までしか入らないが、「GPUI」の途中では切らず、「は」と「G」の境で折り返す
        assert_eq!(
            wrap("画面はGPUIで作る", 9.),
            [(0., "画面は"), (0., "GPUIで作"), (0., "る")]
        );
    }

    #[test]
    fn list_items_hang_under_the_text_after_the_marker() {
        // 「- 」（幅 2）の後ろの本文の頭に、折り返した行をそろえる。幅 10 なので 2 行目以降は全角 4 字
        assert_eq!(
            wrap("- あいうえおかきくけこ", 10.),
            [(0., "- あいうえ"), (2., "おかきく"), (2., "けこ")]
        );
        // 「・」は全角で幅 2。後ろに空白が無くても印とみなす
        assert_eq!(
            wrap("・あいうえおかきくけこ", 10.),
            [(0., "・あいうえ"), (2., "おかきく"), (2., "けこ")]
        );
        // 「1. 」は幅 3
        assert_eq!(
            wrap("1. あいうえおかきくけこ", 11.),
            [(0., "1. あいうえ"), (3., "おかきく"), (3., "けこ")]
        );
    }

    #[test]
    fn indented_lines_hang_under_their_own_indent() {
        // 空白 2 つの字下げに「- 」が続く入れ子の箇条書きは、幅 4 だけ字下げする
        assert_eq!(
            wrap("  - あいうえおかき", 12.),
            [(0., "  - あいうえ"), (4., "おかき")]
        );
        // 印の無い、空白 4 つで字下げしただけの行も、字下げをそろえる
        assert_eq!(
            wrap("    あいうえおかき", 12.),
            [(0., "    あいうえ"), (4., "おかき")]
        );
    }

    #[test]
    fn plain_lines_continue_from_the_left_edge() {
        assert_eq!(
            wrap("あいうえおかきくけこ", 8.),
            [(0., "あいうえ"), (0., "おかきく"), (0., "けこ")]
        );
    }

    #[test]
    fn a_marker_wider_than_half_the_width_does_not_hang() {
        // 「      - 」は幅 8 で、幅 10 の半分を超える。字下げすると 1 行に 2 字しか入らないので、続きは左端から
        assert_eq!(
            wrap("      - abcdefgh", 10.),
            [(0., "      - "), (0., "abcdefgh")]
        );
    }

    #[test]
    fn closing_marks_do_not_start_a_line() {
        // 幅 10 では「あいうえお」で埋まり「。」が 2 行目の頭に来るので、「お」と一緒に 2 行目へ送る
        assert_eq!(
            wrap("あいうえお。かきくけ", 10.),
            [(0., "あいうえ"), (0., "お。かきく"), (0., "け")]
        );
        assert_eq!(
            wrap("あいうえお、かき", 10.),
            [(0., "あいうえ"), (0., "お、かき")]
        );
        // 閉じ括弧も同じ。幅 10 では「（あいうえ」で埋まり「）」が頭に来る
        assert_eq!(
            wrap("（あいうえ）かき", 10.),
            [(0., "（あいう"), (0., "え）かき")]
        );
    }

    #[test]
    fn consecutive_closing_marks_move_together() {
        // 幅 10 では「「あいう」」で埋まり、次の「。」が頭に来る。1 字前の「」」も閉じる記号なので、
        // 閉じる記号でない「う」まで戻して、「う」」。」を 2 行目の頭にする
        assert_eq!(
            wrap("「あいう」。かきく", 10.),
            [(0., "「あい"), (0., "う」。かき"), (0., "く")]
        );
    }

    #[test]
    fn a_width_too_small_for_any_character_puts_one_per_line() {
        // 窓を極端に狭めて幅が 0 以下になっても、1 行に 1 字ずつ置いて止まる
        assert_eq!(wrap("あいa", 0.), [(0., "あ"), (0., "い"), (0., "a")]);
        // 行の終わりの空白は、幅を超えても前の字と同じ行に置く
        assert_eq!(wrap("- ab", -10.), [(0., "- "), (0., "a"), (0., "b")]);
    }

    #[test]
    fn closing_marks_stay_when_moving_would_empty_the_line() {
        // 幅 2 には全角 1 字しか入らない。前の行を空にはできないので、「。」が頭に来るのを許す
        assert_eq!(wrap("あ。", 2.), [(0., "あ"), (0., "。")]);
    }

    #[test]
    fn hanging_and_closing_marks_work_together() {
        // 1 行目は「- あいうえ」で埋まり「。」が頭に来るので「え」から送る。送った先も字下げする
        assert_eq!(
            wrap("- あいうえ。かきくけ", 10.),
            [(0., "- あいう"), (2., "え。かき"), (2., "くけ")]
        );
    }

    #[test]
    fn opening_marks_do_not_end_a_line() {
        // 幅 10 では「あいうえ（」で埋まり「（」が 1 行目の終わりに来るので、「（」から 2 行目へ送る
        assert_eq!(
            wrap("あいうえ（かき）く", 10.),
            [(0., "あいうえ"), (0., "（かき）く")]
        );
        // かぎ括弧も同じ
        assert_eq!(
            wrap("あいうえ「かき」", 10.),
            [(0., "あいうえ"), (0., "「かき」")]
        );
        // 開く記号が続くときは、続く分だけまとめて送る。幅 10 では「あいう『「」で埋まる
        assert_eq!(
            wrap("あいう『「かき」』", 10.),
            [(0., "あいう"), (0., "『「か"), (0., "き」』")]
        );
        // 半角の括弧も送る。幅 6 では「あい(」（幅 5）までしか入らない
        assert_eq!(wrap("あい(かき)", 6.), [(0., "あい"), (0., "(かき)")]);
    }

    #[test]
    fn small_kana_long_vowels_and_repeat_marks_do_not_start_a_line() {
        // 幅 10 では「あいうえキ」で埋まり「ッ」が 2 行目の頭に来るので、「キ」と一緒に送る
        assert_eq!(
            wrap("あいうえキッチン", 10.),
            [(0., "あいうえ"), (0., "キッチン")]
        );
        // 長音も同じ。「コ」と一緒に「ー」を送る
        assert_eq!(
            wrap("あいうえコーヒー", 10.),
            [(0., "あいうえ"), (0., "コーヒー")]
        );
        // 繰り返し記号も同じ。「人」と一緒に「々」を送る
        assert_eq!(
            wrap("あいうえ人々かき", 10.),
            [(0., "あいうえ"), (0., "人々かき")]
        );
        // 平仮名の小書きも同じ。「し」と一緒に「ゃ」を送る
        assert_eq!(
            wrap("あいうえしゃしん", 10.),
            [(0., "あいうえ"), (0., "しゃしん")]
        );
    }

    #[test]
    fn opening_marks_and_small_kana_together() {
        // 幅 10 では「あいう（キ」で埋まり「ッ」が頭に来る。「キ」の前で折り返すと「（」が行の終わりに残るので、
        // さらに「（」の前まで戻して「（キッチ」を 2 行目にする
        assert_eq!(
            wrap("あいう（キッチン）", 10.),
            [(0., "あいう"), (0., "（キッチ"), (0., "ン）")]
        );
    }

    #[test]
    fn kinsoku_is_broken_when_moving_would_empty_the_line() {
        // 幅 2 には全角 1 字しか入らない。送ると前の行が空になるので、禁則を破って 1 行に 1 字ずつ置く
        assert_eq!(
            wrap("「ッー々", 2.),
            [(0., "「"), (0., "ッ"), (0., "ー"), (0., "々")]
        );
        // 幅 4 では「キッ」で埋まり「ー」が頭に来る。「ッ」も頭に置けないので「キ」の前まで戻すと
        // 1 行目が空になる。このときは送らずに「キッ」で切る
        assert_eq!(wrap("キッーー", 4.), [(0., "キッ"), (0., "ーー")]);
        // 幅 0 以下でも、1 行に 1 字は置いて止まる
        assert_eq!(wrap("（ッ", 0.), [(0., "（"), (0., "ッ")]);
    }

    #[test]
    fn every_kinsoku_character_is_moved() {
        // 一覧のどの字も、幅 10（全角 5 字）の行の終わり・行の頭に来る位置に置くと、次の行へ送られる
        for open in "（(「『【〔〈《［[｛{〖〘〚‘“〝｢".chars() {
            let text = format!("あいうえ{open}か");
            assert_eq!(
                wrap(&text, 10.)[0],
                (0., "あいうえ"),
                "「{open}」が行の終わりに残る"
            );
        }
        for head in "ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶｧｨｩｪｫｬｭｮｯーｰ々ゝゞヽヾ".chars()
        {
            let text = format!("あいうえお{head}");
            assert_eq!(
                wrap(&text, 10.)[0],
                (0., "あいうえ"),
                "「{head}」が行の頭に来る"
            );
        }
    }

    #[test]
    fn only_the_visible_lines_and_a_margin_are_drawn() {
        // 1 行 20、見えている高さ 100。一番上なら 0〜4 行目が見え、後ろに 2 行足す
        assert_eq!(visible_lines(1_000, 20., 0., 100., 2), 0..7);
        // 205 スクロールすると 10 行目の途中から 15 行目の途中までが見える
        assert_eq!(visible_lines(1_000, 20., 205., 100., 2), 8..18);
        // 終わりは行の数で止める
        assert_eq!(visible_lines(10, 20., 150., 100., 2), 5..10);
        // 行より下までスクロールしていても（大きさが変わった直後など）、範囲は空にする
        assert_eq!(visible_lines(10, 20., 1_000., 100., 2), 10..10);
        // 弾むスクロールで上にはみ出しても、頭から描く
        assert_eq!(visible_lines(10, 20., -30., 100., 0), 0..5);
    }

    #[test]
    fn markers_are_recognized() {
        let prefix = |s: &'static str| &s[..hang_prefix_len(s)];
        assert_eq!(prefix("- item"), "- ");
        assert_eq!(prefix("* item"), "* ");
        assert_eq!(prefix("+ item"), "+ ");
        assert_eq!(prefix("• item"), "• ");
        assert_eq!(prefix("・項目"), "・");
        assert_eq!(prefix("・ 項目"), "・ ");
        assert_eq!(prefix("※注意"), "※");
        assert_eq!(prefix("①最初"), "①");
        assert_eq!(prefix("1. 最初"), "1. ");
        assert_eq!(prefix("12) 次"), "12) ");
        assert_eq!(prefix("１．\u{3000}全角"), "１．\u{3000}");
        assert_eq!(prefix("(1) 括弧"), "(1) ");
        assert_eq!(prefix("（2）括弧"), "（2）");
        assert_eq!(prefix("  - 入れ子"), "  - ");
        assert_eq!(prefix("\u{3000}全角の字下げ"), "\u{3000}");
    }

    #[test]
    fn ordinary_text_is_not_a_marker() {
        assert_eq!(hang_prefix_len("-1 は負の数"), 0);
        assert_eq!(hang_prefix_len("3.14 は円周率"), 0);
        assert_eq!(hang_prefix_len("2026. 年"), 0);
        assert_eq!(hang_prefix_len("１．全角の後ろに空白が無い"), 0);
        assert_eq!(hang_prefix_len("*強調*"), 0);
        assert_eq!(hang_prefix_len("(a) 英字"), 0);
        assert_eq!(hang_prefix_len("本文"), 0);
        assert_eq!(hang_prefix_len(""), 0);
    }
}
