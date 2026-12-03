//! 一覧を種類（すべて・文字・画像・URL）で絞り込む規則。
//!
//! - 「URL」は、前後の空白を除いた中身が 1 行で、`http://` か `https://` で始まり、その後ろに何か続く文字列。
//!   頭の `http` は大文字でもよい（`HTTPS://` も URL）
//! - 「文字」は、画像でない行のうち URL でないもの
//! - 「画像」は画像の行。ピン留めは文字列だけなので、ピン留めの行は「画像」では 1 件も残らない
//! - 切り替えの順は「すべて → 文字 → 画像 → URL」で、端まで行ったら反対の端へ戻る

use crate::Content;

/// 一覧を絞り込む種類。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    All,
    Text,
    Image,
    Url,
}

impl Kind {
    /// 切り替えの順に並べたもの。画面の切り替えもこの順に並べる
    pub const ORDER: [Kind; 4] = [Kind::All, Kind::Text, Kind::Image, Kind::Url];

    /// 画面に出す名前
    pub fn label(self) -> &'static str {
        match self {
            Kind::All => "すべて",
            Kind::Text => "文字",
            Kind::Image => "画像",
            Kind::Url => "URL",
        }
    }

    fn position(self) -> usize {
        Self::ORDER
            .iter()
            .position(|&k| k == self)
            .expect("ORDER に全部の種類がある")
    }

    /// 次の種類（Tab）。「URL」の次は「すべて」
    pub fn next(self) -> Kind {
        Self::ORDER[(self.position() + 1) % Self::ORDER.len()]
    }

    /// 前の種類（⇧Tab）。「すべて」の前は「URL」
    pub fn previous(self) -> Kind {
        let n = Self::ORDER.len();
        Self::ORDER[(self.position() + n - 1) % n]
    }

    /// 文字列の行がこの種類に入るか
    pub fn includes_text(self, text: &str) -> bool {
        match self {
            Kind::All => true,
            Kind::Text => !is_url(text),
            Kind::Image => false,
            Kind::Url => is_url(text),
        }
    }

    /// 行の中身がこの種類に入るか
    pub fn includes(self, content: &Content) -> bool {
        match content {
            Content::Text(text) => self.includes_text(text),
            Content::Image(_) => matches!(self, Kind::All | Kind::Image),
        }
    }
}

/// 「URL」の行か。前後の空白を除いた中身が 1 行で、`http://` か `https://` で始まり、その後ろに何か続くもの
pub fn is_url(text: &str) -> bool {
    let text = text.trim();
    if text.contains(['\n', '\r']) {
        return false;
    }
    ["http://", "https://"].iter().any(|scheme| {
        text.get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
            && text.len() > scheme.len()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ImageFormat;
    use crate::image::sample::solid_image;

    #[test]
    fn urls_are_one_line_texts_starting_with_http_or_https() {
        assert!(is_url("https://example.com/docs"));
        assert!(is_url("http://example.com"));
        // 前後の空白・改行は除いてから見る
        assert!(is_url("  https://example.com/a?b=1 \n"));
        // 頭の http は大文字でもよい
        assert!(is_url("HTTPS://EXAMPLE.COM"));

        // 2 行以上あるもの（URL を含むメモ）は URL にしない
        assert!(!is_url("https://example.com\nhttps://example.org"));
        assert!(!is_url("資料はこちら\nhttps://example.com"));
        // 途中に URL があるだけの文、ほかの形式、スキームだけのものは URL にしない
        assert!(!is_url("資料は https://example.com にあります"));
        assert!(!is_url("ftp://example.com"));
        assert!(!is_url("example.com"));
        assert!(!is_url("https://"));
        assert!(!is_url("httpx://example.com"));
        // 頭が全角などで、バイト数で切ると文字の途中になる文字列でも落ちない
        assert!(!is_url("あいう"));
        assert!(!is_url(""));
    }

    #[test]
    fn each_kind_includes_its_own_rows() {
        let text = Content::Text("お疲れさまです".into());
        let url = Content::Text(" https://example.com ".into());
        let image = Content::Image(solid_image(4, 4, [1, 2, 3], ImageFormat::Png));

        let included = |kind: Kind| -> Vec<bool> {
            [&text, &url, &image]
                .iter()
                .map(|c| kind.includes(c))
                .collect()
        };
        // 並びは 文字・URL・画像
        assert_eq!(included(Kind::All), [true, true, true]);
        assert_eq!(included(Kind::Text), [true, false, false]);
        assert_eq!(included(Kind::Image), [false, false, true]);
        assert_eq!(included(Kind::Url), [false, true, false]);
    }

    #[test]
    fn tab_goes_round_in_order_and_shift_tab_goes_back() {
        assert_eq!(Kind::default(), Kind::All);
        let forward: Vec<Kind> = std::iter::successors(Some(Kind::All), |k| Some(k.next()))
            .take(5)
            .collect();
        assert_eq!(
            forward,
            [Kind::All, Kind::Text, Kind::Image, Kind::Url, Kind::All]
        );
        for kind in Kind::ORDER {
            assert_eq!(kind.next().previous(), kind);
        }
        assert_eq!(Kind::All.previous(), Kind::Url);
        let labels: Vec<&str> = Kind::ORDER.iter().map(|k| k.label()).collect();
        assert_eq!(labels, ["すべて", "文字", "画像", "URL"]);
    }
}
