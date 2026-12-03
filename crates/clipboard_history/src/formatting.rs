//! コピーした文字列に付いていた書式（文字の大きさ・色など）を覚えるかどうかの判定。
//!
//! - 覚えるのは RTF（`public.rtf`）と HTML（`public.html`）。文字列（`public.utf8-plain-text`）と一緒に載っていたときだけ
//! - 書式の合計が [`FORMATTING_BYTES_LIMIT`] を超えたら、書式は覚えず文字列だけを覚える（履歴 100 件ぶんでもメモリを使いすぎないように）。
//!   片方だけ残すと、貼る先によって書式が付いたり付かなかったりするので、全部を捨てる
//! - 中身の空な書式は覚えない
//! - そのまま戻す（Enter）ときは、文字列と覚えた書式を 1 回のコピーとして全部載せる。整えて戻す（⇧Enter）ときは文字列だけを載せる

/// RTF の型。macOS の `NSPasteboardTypeRTF` と同じ値
pub const RTF_TYPE: &str = "public.rtf";

/// HTML の型。macOS の `NSPasteboardTypeHTML` と同じ値
pub const HTML_TYPE: &str = "public.html";

/// 1 件の書式に使ってよいバイト数の合計（256 KB）。これを超える書式は覚えない。
/// 履歴の上限 100 件がすべて上限いっぱいでも 25 MB ほどに収まる
pub const FORMATTING_BYTES_LIMIT: usize = 256 * 1024;

/// 覚える書式の形式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FormatKind {
    Rtf,
    Html,
}

impl FormatKind {
    /// 読む順（そのまま戻すときに載せる順でもある）
    pub const ALL: [Self; 2] = [Self::Rtf, Self::Html];

    /// クリップボードの型の名前
    pub fn pasteboard_type(self) -> &'static str {
        match self {
            Self::Rtf => RTF_TYPE,
            Self::Html => HTML_TYPE,
        }
    }

    /// 型の名前から形式を引く。大文字と小文字まで完全に一致したものだけ
    pub fn from_pasteboard_type(ty: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.pasteboard_type() == ty)
    }
}

/// 覚えた書式。1 つ以上の形式を持ち、合計は [`FORMATTING_BYTES_LIMIT`] 以下
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Formatting {
    representations: Vec<(FormatKind, Vec<u8>)>,
}

impl Formatting {
    /// クリップボードから読んだ書式を覚えるかどうか決める。覚えるなら `Some`。
    /// 空の形式は落とし、何も残らない・合計が上限を超えるなら `None`
    pub fn keep(representations: Vec<(FormatKind, Vec<u8>)>) -> Option<Self> {
        Self::keep_within(representations, FORMATTING_BYTES_LIMIT)
    }

    /// [`Formatting::keep`] の上限を `limit` バイトにしたもの
    pub fn keep_within(representations: Vec<(FormatKind, Vec<u8>)>, limit: usize) -> Option<Self> {
        let representations: Vec<_> = representations
            .into_iter()
            .filter(|(_, bytes)| !bytes.is_empty())
            .collect();
        let total: usize = representations.iter().map(|(_, b)| b.len()).sum();
        (!representations.is_empty() && total <= limit).then_some(Self { representations })
    }

    /// 覚えた形式と中身（読んだ順）
    pub fn representations(&self) -> &[(FormatKind, Vec<u8>)] {
        &self.representations
    }

    /// 合計のバイト数
    pub fn byte_len(&self) -> usize {
        self.representations.iter().map(|(_, b)| b.len()).sum()
    }
}

/// 載っている型の中に、覚える書式の型があればその形式（[`FormatKind::ALL`] の順、重なりなし）
pub fn formats_on_board<S: AsRef<str>>(types: &[S]) -> Vec<FormatKind> {
    FormatKind::ALL
        .into_iter()
        .filter(|k| types.iter().any(|t| t.as_ref() == k.pasteboard_type()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_formatting_is_kept() {
        let f = Formatting::keep(vec![
            (FormatKind::Rtf, b"{\\rtf1 sample}".to_vec()),
            (FormatKind::Html, b"<b>sample</b>".to_vec()),
        ])
        .expect("小さい書式は覚える");
        assert_eq!(f.representations().len(), 2);
        assert_eq!(f.byte_len(), 14 + 13);
    }

    #[test]
    fn formatting_over_the_limit_is_not_kept_at_all() {
        // ちょうど上限までは覚える
        let at_limit = vec![
            (FormatKind::Rtf, vec![b'r'; 60]),
            (FormatKind::Html, vec![b'h'; 40]),
        ];
        assert!(Formatting::keep_within(at_limit, 100).is_some());
        // 1 バイトでも超えたら、片方だけ残さず全部を捨てる
        let over = vec![
            (FormatKind::Rtf, vec![b'r'; 61]),
            (FormatKind::Html, vec![b'h'; 40]),
        ];
        assert_eq!(Formatting::keep_within(over, 100), None);
    }

    #[test]
    fn the_default_limit_is_256_kb() {
        assert_eq!(FORMATTING_BYTES_LIMIT, 256 * 1024);
        assert!(
            Formatting::keep(vec![(FormatKind::Html, vec![b'x'; FORMATTING_BYTES_LIMIT])])
                .is_some()
        );
        assert_eq!(
            Formatting::keep(vec![(
                FormatKind::Html,
                vec![b'x'; FORMATTING_BYTES_LIMIT + 1]
            )]),
            None
        );
    }

    #[test]
    fn empty_formatting_is_not_kept() {
        assert_eq!(Formatting::keep(vec![]), None);
        assert_eq!(Formatting::keep(vec![(FormatKind::Rtf, vec![])]), None);
        // 空の形式だけ落とし、残りは覚える
        let f = Formatting::keep(vec![
            (FormatKind::Rtf, vec![]),
            (FormatKind::Html, b"<i>a</i>".to_vec()),
        ])
        .unwrap();
        assert_eq!(
            f.representations(),
            [(FormatKind::Html, b"<i>a</i>".to_vec())]
        );
    }

    #[test]
    fn only_rtf_and_html_types_are_formatting() {
        assert_eq!(
            formats_on_board(&["public.utf8-plain-text", "public.html", "public.rtf"]),
            [FormatKind::Rtf, FormatKind::Html]
        );
        assert!(formats_on_board(&["public.utf8-plain-text", "public.png"]).is_empty());
        // 似ているが別の型は数えない
        assert!(formats_on_board(&["public.HTML", "com.apple.flat-rtfd"]).is_empty());
        assert_eq!(
            FormatKind::from_pasteboard_type("public.rtf"),
            Some(FormatKind::Rtf)
        );
        assert_eq!(FormatKind::from_pasteboard_type("public.rtfd"), None);
    }
}
