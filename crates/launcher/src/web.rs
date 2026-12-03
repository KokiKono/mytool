//! ランチャーに打った URL を開き、打った言葉をブラウザで検索するための部分。
//!
//! - [`row_for_query`] — 打った文字から、「開く: <URL>」の行か「ブラウザで検索: <言葉>」の行かを決める
//! - [`url_from`] — 打った文字が URL か。スキームが無ければ `https://`（手元のサーバーは `http://`）を補う
//! - [`search_url`] — 検索の URL を雛形（`{query}` を置き換える）から作る。言葉はパーセントエンコードする
//! - [`WebSettings`] — 雛形を変えるための設定ファイル（`launcher/web.json`）
//! - [`BrowserOpener`] — 既定のブラウザで URL を開く部分。OS に触るので trait の向こうに置く
//!
//! ネットワークには触らない。検索の候補（サジェスト）も取りに行かない

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// 雛形の中で、打った言葉に置き換える印
pub const QUERY_MARK: &str = "{query}";

/// 検索の URL の既定の雛形。特定の会社のアカウントや追跡に結び付かず、雛形 1 つで言葉を渡せる検索エンジンにする
pub const DEFAULT_SEARCH_TEMPLATE: &str = "https://duckduckgo.com/?q={query}";

/// ブラウザで開く行。ランチャーの一覧では、[`WebRow::Open`] は一番上、[`WebRow::Search`] は一番下に出す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebRow {
    /// 打った文字が URL だった。中身はスキームを補った URL
    Open(String),
    /// 打った文字を検索する。中身は前後の空白を除いた言葉
    Search(String),
}

impl WebRow {
    /// 行に出す文字（「開く: https://example.com」「ブラウザで検索: 言葉」）
    pub fn label(&self) -> String {
        match self {
            Self::Open(url) => format!("開く: {url}"),
            Self::Search(words) => format!("ブラウザで検索: {words}"),
        }
    }

    /// ブラウザで開く URL。検索の行は `template` から作る
    pub fn url(&self, template: &str) -> String {
        match self {
            Self::Open(url) => url.clone(),
            Self::Search(words) => search_url(template, words),
        }
    }
}

/// 打った文字から、ブラウザで開く行を作る。
/// - 何も打っていない（空白だけも）ときは出さない
/// - URL なら [`WebRow::Open`]
/// - それ以外は [`WebRow::Search`]。ただし計算式として扱う文字（`calc_like`）では出さない。
///   打ちかけの式（`(1200+34`）でアプリが 1 件も無いと検索の行が選ばれ、Enter で式を検索してしまうため
pub fn row_for_query(query: &str, calc_like: bool) -> Option<WebRow> {
    let words = query.trim();
    if words.is_empty() {
        return None;
    }
    if let Some(url) = url_from(words) {
        return Some(WebRow::Open(url));
    }
    (!calc_like).then(|| WebRow::Search(words.to_string()))
}

/// 打った文字が URL なら、開く URL を返す。前後の空白は除いて見る。
/// - `https://`・`http://`（大文字小文字は問わない）で始まり、その後に何かあれば、そのまま
/// - 「名前.トップレベルドメイン」で始まり（`example.com`、`docs.example.co.jp/path`）、空白を含まなければ、先頭に `https://` を補う。
///   トップレベルドメインは [`KNOWN_TLDS`] にあるものだけを見る。`notes.txt`・`main.rs`・`Safari.app` のような
///   ファイル名を打ってファイルやアプリを探しているときに、URL の行が一番上に出て選ばれてしまわないようにするため
/// - `localhost` か IPv4 アドレス（`192.168.0.10`）で始まり、空白を含まなければ、先頭に `http://` を補う。
///   開発中に手元や同じネットワークで動かすサーバーは https でないことが多く、`https://` を補うと開けないため。
///   IPv4 アドレスは、0〜255 の数を「.」で 4 つつないだものだけにする。`1.5`・`3.14`（小数）や `1.2.3`（バージョン番号）は URL にしない
pub fn url_from(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    for scheme in ["https://", "http://"] {
        if lower.starts_with(scheme) {
            return (text.len() > scheme.len()).then(|| text.to_string());
        }
    }
    let host_end = text.find(['/', '?', '#']).unwrap_or(text.len());
    let host = &text[..host_end];
    // ポート（`example.com:8080`）は外して見る
    let host = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => name,
        Some(_) => return None,
        None => host,
    };
    if host.eq_ignore_ascii_case("localhost") || is_ipv4(host) {
        return Some(format!("http://{text}"));
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || !labels.iter().all(|l| is_label(l)) {
        return None;
    }
    let tld = labels.last()?.to_ascii_lowercase();
    KNOWN_TLDS
        .contains(&tld.as_str())
        .then(|| format!("https://{text}"))
}

/// `192.168.0.10` のような IPv4 アドレスか。0〜255 の数を「.」で 4 つつなぐ。
/// 0 で始まる 2 桁以上の数（`010`）は、8 進数と読むソフトがあって行き先が紛れるので外す
fn is_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 3
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p.len() == 1 || !p.starts_with('0'))
                && p.parse::<u16>().is_ok_and(|n| n <= 255)
        })
}

/// ドメインの 1 区切り。英数字（日本語ドメインのため英字以外の文字も）と「-」でできていて、「-」で始まらず終わらない
fn is_label(label: &str) -> bool {
    !label.is_empty()
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label.chars().all(|c| c.is_alphanumeric() || c == '-')
}

/// URL として扱うトップレベルドメイン。よく使われるものに絞る。
/// ファイルの拡張子と同じ綴りのもの（`app`・`md`・`rs`・`py`・`sh`・`pl`・`ai`・`zip`・`mov`・`in`・`so`・`me` など）は入れない。
/// それらのドメインは `https://` から打てば開ける
pub const KNOWN_TLDS: &[&str] = &[
    // 分野別
    "com", "net", "org", "edu", "gov", "mil", "int", "info", "biz", "dev", "io", "co", "tv", "xyz",
    "site", "online", "tech", "blog", "cloud", "page", "news", "wiki", "shop", "store", "jobs",
    "tokyo", "fm", "gg", "ly", "to", //
    // 国・地域別
    "jp", "us", "uk", "de", "fr", "it", "es", "nl", "se", "no", "fi", "dk", "ch", "at", "be", "ie",
    "eu", "ca", "au", "nz", "br", "mx", "ar", "kr", "cn", "tw", "hk", "sg", "th", "vn", "id", "ph",
    "my", "ru", "ua", "tr", "za",
];

/// 検索の URL を作る。`template` の [`QUERY_MARK`] をすべて、パーセントエンコードした `words` に置き換える
pub fn search_url(template: &str, words: &str) -> String {
    template.replace(QUERY_MARK, &percent_encode(words))
}

/// URL の中に置けるよう、英数字と `-` `_` `.` `~` 以外のバイトを `%XX` にする（空白は `%20`）。日本語は UTF-8 のバイトごとに変える
pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 既定のブラウザで URL を開く。
pub trait BrowserOpener {
    fn open_url(&self, url: &str) -> io::Result<()>;
}

/// ブラウザで開くことの設定。`launcher/web.json` に、たとえば次のように書く。
///
/// ```json
/// { "search_url": "https://duckduckgo.com/?q={query}" }
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WebSettings {
    /// 検索の URL の雛形。[`QUERY_MARK`] を打った言葉に置き換える
    #[serde(default = "default_template")]
    pub search_url: String,
}

fn default_template() -> String {
    DEFAULT_SEARCH_TEMPLATE.to_string()
}

impl Default for WebSettings {
    fn default() -> Self {
        Self {
            search_url: default_template(),
        }
    }
}

impl WebSettings {
    /// mytool のデータの置き場（`data_dir`）の下の、設定ファイルの場所
    pub fn path_in(data_dir: &Path) -> PathBuf {
        data_dir.join("launcher").join("web.json")
    }

    /// `path` から読む。ファイルが無ければ既定を返す。
    /// 読めない・JSON として壊れている・雛形が使えない（[`QUERY_MARK`] が無い、`http://`・`https://` で始まらない）ときは、理由を返す
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("{} を読めない: {e}", path.display())),
        };
        let settings: Self = serde_json::from_slice(&bytes)
            .map_err(|e| format!("{} を読めない: {e}", path.display()))?;
        let template = settings.search_url.to_ascii_lowercase();
        if !settings.search_url.contains(QUERY_MARK) {
            return Err(format!(
                "{} の search_url に {QUERY_MARK} が無い",
                path.display()
            ));
        }
        if !(template.starts_with("https://") || template.starts_with("http://")) {
            return Err(format!(
                "{} の search_url が http:// か https:// で始まっていない",
                path.display()
            ));
        }
        Ok(settings)
    }

    /// `path` から読み、使えなければ `warn` に理由を渡して既定を返す。設定を書き間違えても、ランチャーは既定の雛形で動き続ける
    pub fn load_or_default(path: &Path, warn: impl FnOnce(&str)) -> Self {
        Self::load(path).unwrap_or_else(|e| {
            warn(&e);
            Self::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_urls_that_start_with_a_scheme() {
        assert_eq!(
            url_from("https://example.com/a?b=1").as_deref(),
            Some("https://example.com/a?b=1")
        );
        assert_eq!(
            url_from("http://example.org").as_deref(),
            Some("http://example.org")
        );
        // 大文字のスキームも URL として扱い、打ったとおりに開く
        assert_eq!(
            url_from("HTTPS://Example.com").as_deref(),
            Some("HTTPS://Example.com")
        );
        // 前後の空白は除く
        assert_eq!(
            url_from("  https://example.com  ").as_deref(),
            Some("https://example.com")
        );
    }

    #[test]
    fn adds_https_to_a_name_with_a_top_level_domain() {
        assert_eq!(
            url_from("example.com").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            url_from("example.com/path").as_deref(),
            Some("https://example.com/path")
        );
        assert_eq!(
            url_from("docs.example.co.jp/guide#top").as_deref(),
            Some("https://docs.example.co.jp/guide#top")
        );
        assert_eq!(
            url_from("Example.COM?q=1").as_deref(),
            Some("https://Example.COM?q=1")
        );
        assert_eq!(
            url_from("example.dev:8080/x").as_deref(),
            Some("https://example.dev:8080/x")
        );
        assert_eq!(url_from("例え.jp").as_deref(), Some("https://例え.jp"));
    }

    #[test]
    fn adds_http_to_local_servers() {
        for (text, url) in [
            ("localhost", "http://localhost"),
            ("localhost:3000", "http://localhost:3000"),
            (
                "localhost:3000/path?q=1#top",
                "http://localhost:3000/path?q=1#top",
            ),
            ("LocalHost:8080", "http://LocalHost:8080"),
            ("localhost/admin", "http://localhost/admin"),
            ("192.168.0.10", "http://192.168.0.10"),
            ("127.0.0.1:8080/admin", "http://127.0.0.1:8080/admin"),
            ("10.0.0.1", "http://10.0.0.1"),
            ("0.0.0.0:5173", "http://0.0.0.0:5173"),
            ("255.255.255.255", "http://255.255.255.255"),
            ("  localhost:3000  ", "http://localhost:3000"),
        ] {
            assert_eq!(url_from(text).as_deref(), Some(url), "{text:?}");
        }
        // スキームから打てば、打ったとおりに開く（https の手元のサーバーも開ける）
        assert_eq!(
            url_from("https://localhost:8443").as_deref(),
            Some("https://localhost:8443")
        );
        // 計算式として扱う文字の判定とは別に、開く行を出す
        assert_eq!(
            row_for_query("localhost:3000", false),
            Some(WebRow::Open("http://localhost:3000".into()))
        );
        assert_eq!(
            WebRow::Open("http://localhost:3000".into()).label(),
            "開く: http://localhost:3000"
        );
    }

    #[test]
    fn rejects_text_that_is_not_a_url() {
        for text in [
            // 空白を含む
            "example.com is down",
            "https://example.com /x",
            // スキームだけ
            "https://",
            // ドメインが無い・1 区切りだけ
            "notes",
            ".com",
            "example.",
            "example..com",
            // 区切りが「-」で始まる・終わる
            "-example.com",
            "example-.com",
            // ファイル名（拡張子と同じ綴りのトップレベルドメインは見ない）
            "notes.txt",
            "main.rs",
            "Safari.app",
            "report.pdf",
            "logo.ai",
            "Makefile.in",
            "libfoo.so",
            "README.me",
            // 数（計算式や小数）
            "1.5",
            "3.14",
            "1.5+2",
            // バージョン番号や、IPv4 アドレスに足りない・余る・範囲を超える数
            "1.2.3",
            "1.2.3.4.5",
            "256.0.0.1",
            "192.168.0.",
            "192.168..1",
            "010.0.0.1",
            "1.2.3.4a",
            "1.2.3.-4",
            // localhost の後ろが続く名前・ポートが数でないもの
            "localhosts",
            "localhost:abc",
            "localhost.txt",
            // IPv6 アドレスと、.local の名前は扱わない
            "::1",
            "[::1]:8080",
            "printer.local",
            // メールアドレスや、ポートが数でないもの
            "someone@example.com",
            "example.com:abc",
            // 何も打っていない
            "",
            "   ",
        ] {
            assert_eq!(url_from(text), None, "{text:?} は URL ではない");
        }
    }

    #[test]
    fn makes_an_open_row_for_urls_and_a_search_row_for_other_words() {
        assert_eq!(
            row_for_query("example.com", false),
            Some(WebRow::Open("https://example.com".into()))
        );
        assert_eq!(
            row_for_query("  paper cranes  ", false),
            Some(WebRow::Search("paper cranes".into()))
        );
        assert_eq!(row_for_query("", false), None);
        assert_eq!(row_for_query("  ", false), None);
        // 計算式として扱う文字では検索の行を出さない
        assert_eq!(row_for_query("(1200+34", true), None);
    }

    #[test]
    fn labels_say_what_enter_does() {
        assert_eq!(
            WebRow::Open("https://example.com".into()).label(),
            "開く: https://example.com"
        );
        assert_eq!(
            WebRow::Search("折り紙".into()).label(),
            "ブラウザで検索: 折り紙"
        );
    }

    #[test]
    fn search_url_percent_encodes_the_words_into_the_template() {
        // 空白は %20、記号は %XX、日本語は UTF-8 のバイトごとに %XX
        assert_eq!(
            search_url(DEFAULT_SEARCH_TEMPLATE, "a b&c=d/é"),
            "https://duckduckgo.com/?q=a%20b%26c%3Dd%2F%C3%A9"
        );
        assert_eq!(
            search_url("https://search.example.com/s?k={query}&lang=ja", "折り紙"),
            "https://search.example.com/s?k=%E6%8A%98%E3%82%8A%E7%B4%99&lang=ja"
        );
        // 置き換えない文字（英数字と - _ . ~）はそのまま
        assert_eq!(percent_encode("Az09-_.~"), "Az09-_.~");
        // 印が 2 つあれば両方置き換える
        assert_eq!(
            search_url("https://x.example/{query}/{query}", "a"),
            "https://x.example/a/a"
        );
    }

    #[test]
    fn web_row_url_uses_the_template_only_for_search() {
        let template = "https://search.example.com/?q={query}";
        assert_eq!(
            WebRow::Open("https://example.com/a b".into()).url(template),
            "https://example.com/a b"
        );
        assert_eq!(
            WebRow::Search("a+b".into()).url(template),
            "https://search.example.com/?q=a%2Bb"
        );
    }

    #[test]
    fn settings_default_when_the_file_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = WebSettings::path_in(dir.path());
        assert_eq!(path, dir.path().join("launcher").join("web.json"));
        assert_eq!(WebSettings::load(&path), Ok(WebSettings::default()));
        assert_eq!(
            WebSettings::default().search_url,
            "https://duckduckgo.com/?q={query}"
        );
    }

    #[test]
    fn settings_read_the_template_from_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("web.json");
        fs::write(
            &path,
            r#"{ "search_url": "https://search.example.com/?q={query}" }"#,
        )
        .unwrap();
        assert_eq!(
            WebSettings::load(&path).unwrap().search_url,
            "https://search.example.com/?q={query}"
        );
        // 項目が無ければ既定の雛形
        fs::write(&path, "{}").unwrap();
        assert_eq!(WebSettings::load(&path), Ok(WebSettings::default()));
    }

    #[test]
    fn unusable_settings_fall_back_to_the_default_with_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("web.json");
        for (content, reason) in [
            ("{ broken", "読めない"),
            (
                r#"{ "search_url": "https://search.example.com/" }"#,
                "{query} が無い",
            ),
            (
                r#"{ "search_url": "javascript:{query}" }"#,
                "で始まっていない",
            ),
        ] {
            fs::write(&path, content).unwrap();
            let err = WebSettings::load(&path).unwrap_err();
            assert!(err.contains(reason), "{content}: {err}");
            let mut warned = None;
            let settings = WebSettings::load_or_default(&path, |e| warned = Some(e.to_string()));
            assert_eq!(settings, WebSettings::default());
            assert_eq!(warned, Some(err));
        }
    }
}
