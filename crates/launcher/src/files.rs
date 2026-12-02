//! ランチャーで、利用者の書類などのファイルを名前で探す部分。
//!
//! - [`FileIndex`] — ファイルの索引に問い合わせる。OS（Spotlight）に触るので trait の向こうに置き、テストとデモでは偽物に差し替える
//! - [`FileLookup`] — 打つのが止まるまで待ってから引き、古い問い合わせの結果を捨て、届いた結果を並べる。時刻は呼ぶ側から渡す
//! - [`rank`] — 索引が返したパスを、打った文字との一致で並べ、上から [`FILE_LIMIT`] 件にする

use std::cmp::Reverse;
use std::future::Future;
use std::io::{self, BufRead, BufReader};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::matcher;

/// ファイルを引き始める、検索語の最小の文字数。1 文字では一致するファイルが多すぎて、引くのが遅いうえに役に立たない
pub const MIN_QUERY_CHARS: usize = 2;
/// 置き場所の表記で、間を省かずに出すフォルダの段の数（[`FileHit::location_label`]）
pub const LOCATION_DEPTH: usize = 3;
/// ファイルの候補として出す数の上限
pub const FILE_LIMIT: usize = 8;
/// 最後に打ってから、ファイルを引き始めるまでの待ち時間。打っている途中の検索語で索引を引かないため
pub const DEBOUNCE: Duration = Duration::from_millis(150);

/// 索引への問い合わせ 1 回分。届くまで UI のスレッドを止めないよう、結果は後から届く
pub type FileFind = Pin<Box<dyn Future<Output = io::Result<Vec<PathBuf>>>>>;

/// ファイルの索引。名前に `query` を含むファイルのパスを返す。並べ方と件数の絞り込みは [`rank`] で行うので、ここではしない
pub trait FileIndex {
    fn find(&self, query: &str) -> FileFind;
}

/// ファイルの候補 1 件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHit {
    /// ファイル名（拡張子を含む）
    pub name: String,
    pub path: PathBuf,
    /// [`Self::name`] のうち、強調するバイトの範囲
    pub highlights: Vec<Range<usize>>,
}

impl FileHit {
    /// 行に添える置き場所。ファイルのあるフォルダを、`home` の下なら `~` から書く（`~/Documents/2026`）。
    /// 起点（`~` か `/`）から [`LOCATION_DEPTH`] 段より深いフォルダは、間を「…」にして、起点と最後の 2 段だけを出す
    /// （`~/…/clients/reports`）。名前を読む邪魔をしないよう行の右に小さく添えるので、ファイルがどこにあるかの見当が付けばよい
    pub fn location_label(&self, home: Option<&Path>) -> String {
        let Some(folder) = self.path.parent() else {
            return String::new();
        };
        let under_home = home
            .filter(|h| !h.as_os_str().is_empty())
            .and_then(|h| folder.strip_prefix(h).ok());
        let (root, rest) = match under_home {
            Some(rest) => ("~", rest.to_path_buf()),
            None => ("", folder.strip_prefix("/").unwrap_or(folder).to_path_buf()),
        };
        let parts: Vec<String> = rest
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let shown = if parts.len() > LOCATION_DEPTH {
            format!("…/{}", parts[parts.len() - 2..].join("/"))
        } else {
            parts.join("/")
        };
        match (root, shown.is_empty()) {
            ("", true) => "/".to_string(),
            (root, true) => root.to_string(),
            (root, false) => format!("{root}/{shown}"),
        }
    }
}

/// 候補にしないパスか。
/// - 名前が「.」で始まる隠しファイルと、その中にあるもの
/// - `.app`（アプリはアプリの候補に出る）と、`.app` などのバンドルの中身
/// - `home` の下の `Library`（設定やキャッシュで、利用者が名前で探す書類ではない）
fn is_noise(path: &Path, home: Option<&Path>) -> bool {
    let names = || {
        path.components().filter_map(|c| match c {
            Component::Normal(n) => n.to_str(),
            _ => None,
        })
    };
    if names().any(|n| n.starts_with('.') || n.ends_with(".app")) {
        return true;
    }
    home.and_then(|h| path.strip_prefix(h).ok())
        .is_some_and(|rest| rest.starts_with("Library"))
}

/// 索引が返したパスを、打った文字との一致で並べ、上から [`FILE_LIMIT`] 件にする。
/// - ファイル名に打った文字が順に含まれないもの（[`matcher::find`]）と、[`is_noise`] に当たるものは出さない
/// - 一致の段（名前の先頭 → 単語の先頭 → 途中）→ 一致の点数 → 名前が短い → フォルダが浅い → パスの順
pub fn rank(query: &str, paths: Vec<PathBuf>, home: Option<&Path>) -> Vec<FileHit> {
    let mut found: Vec<(FileHit, (matcher::Tier, Reverse<i32>), usize)> = paths
        .into_iter()
        .filter(|p| !is_noise(p, home))
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?.to_string();
            let m = matcher::find(query, &name)?;
            let depth = path.components().count();
            let hit = FileHit {
                highlights: matcher::byte_ranges(&name, &m.positions),
                name,
                path,
            };
            Some((hit, m.rank(), depth))
        })
        .collect();
    found.sort_by(|(a, ra, da), (b, rb, db)| {
        (ra, a.name.chars().count(), da, &a.path).cmp(&(rb, b.name.chars().count(), db, &b.path))
    });
    found.dedup_by(|a, b| a.0.path == b.0.path);
    found.truncate(FILE_LIMIT);
    found.into_iter().map(|(hit, _, _)| hit).collect()
}

/// ファイルを引くかどうかと、引いた結果の状態。
///
/// 使い方（呼ぶ側は画面）:
/// 1. 打つたびに [`Self::set_query`] を呼ぶ。引くなら、引き始めてよい時刻が返る
/// 2. その時刻になったら [`Self::poll`] を呼ぶ。まだ打ち続けていて時刻が延びていれば `None`、引くなら検索語が返る
/// 3. 索引の結果が届いたら [`Self::deliver`] に渡す。今の検索語と違う問い合わせの結果は捨てる
#[derive(Debug, Default)]
pub struct FileLookup {
    /// 引きたい検索語。ファイルを引かない検索語（短い・計算式）のときは `None`
    wanted: Option<String>,
    /// この時刻を過ぎたら [`Self::wanted`] を引き始める。引き始めたら `None`
    due: Option<Instant>,
    /// 最後に引き始めた検索語。結果が届くまで `Some`
    searching: Option<String>,
    hits: Vec<FileHit>,
    home: Option<PathBuf>,
}

impl FileLookup {
    /// 置き場所を `~` から書き、`~/Library` を候補から外すためのホーム
    pub fn new(home: Option<PathBuf>) -> Self {
        Self {
            home,
            ..Self::default()
        }
    }

    /// 検索語が変わった。`searchable` が偽（計算式など）か、[`MIN_QUERY_CHARS`] 文字に満たなければ、候補を消して引かない。
    /// 引くときは、`now` から [`DEBOUNCE`] 後の、引き始めてよい時刻を返す。
    /// 届くまでの間は、今までの候補のうち新しい検索語にも一致するものだけを、新しい検索語で並べ直して出しておく
    pub fn set_query(&mut self, query: &str, searchable: bool, now: Instant) -> Option<Instant> {
        let query = query.trim();
        if !searchable || query.chars().count() < MIN_QUERY_CHARS {
            *self = Self::new(self.home.take());
            return None;
        }
        if self.wanted.as_deref() == Some(query) {
            return self.due;
        }
        self.wanted = Some(query.to_string());
        let due = now + DEBOUNCE;
        self.due = Some(due);
        let kept = std::mem::take(&mut self.hits)
            .into_iter()
            .map(|h| h.path)
            .collect();
        self.hits = rank(query, kept, self.home.as_deref());
        Some(due)
    }

    /// `now` が引き始めてよい時刻を過ぎていれば、引く検索語を返す（同じ検索語は 1 回だけ返す）
    pub fn poll(&mut self, now: Instant) -> Option<String> {
        if self.due.is_none_or(|due| now < due) {
            return None;
        }
        self.due = None;
        self.searching = self.wanted.clone();
        self.wanted.clone()
    }

    /// `query` で引いた結果が届いた。今の検索語と違えば捨てて `false` を返す。
    /// 索引を引けなかったときは、候補を空にする（引けなかったことは呼ぶ側が知らせる）
    pub fn deliver(&mut self, query: &str, result: io::Result<Vec<PathBuf>>) -> bool {
        if self.wanted.as_deref() != Some(query) {
            return false;
        }
        if self.searching.as_deref() == Some(query) {
            self.searching = None;
        }
        self.hits = match result {
            Ok(paths) => rank(query, paths, self.home.as_deref()),
            Err(_) => vec![],
        };
        true
    }

    /// 引くのを待っているか、引いている途中か
    pub fn is_searching(&self) -> bool {
        self.due.is_some() || self.searching.is_some()
    }

    /// 今の検索語でファイルを引く（引いた）か。偽なら「ファイル」の見出しも出さない
    pub fn is_active(&self) -> bool {
        self.wanted.is_some()
    }

    pub fn hits(&self) -> &[FileHit] {
        &self.hits
    }
}

/// macOS の Spotlight の索引を、`mdfind -onlyin <ホーム> -name <検索語>` で引く。
/// 別のスレッドで動かし、結果は [`FileFind`] で後から届く。
/// `mdfind` は一致したものを全部書き出すので、[`Self::MAX_LINES`] 行を読んだら止める
pub struct Spotlight {
    home: PathBuf,
}

impl Spotlight {
    /// 読む行の上限。[`rank`] で並べ直す前の数なので、[`FILE_LIMIT`] より十分に多くする
    pub const MAX_LINES: usize = 400;

    pub fn new(home: PathBuf) -> Self {
        Self { home }
    }
}

impl FileIndex for Spotlight {
    fn find(&self, query: &str) -> FileFind {
        let (tx, rx) = futures::channel::oneshot::channel();
        let home = self.home.clone();
        let query = query.to_string();
        std::thread::spawn(move || {
            let _ = tx.send(run_mdfind(&home, &query));
        });
        Box::pin(async move {
            rx.await
                .unwrap_or_else(|_| Err(io::Error::other("mdfind のスレッドが止まった")))
        })
    }
}

/// `mdfind` に渡す引数。ホームの下だけを、名前で探す。検索語はシェルを通さず 1 つの引数として渡す
fn mdfind_args(home: &Path, query: &str) -> Vec<std::ffi::OsString> {
    vec![
        "-onlyin".into(),
        home.as_os_str().to_owned(),
        "-name".into(),
        query.into(),
    ]
}

fn run_mdfind(home: &Path, query: &str) -> io::Result<Vec<PathBuf>> {
    let mut child = Command::new("mdfind")
        .args(mdfind_args(home, query))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take().expect("stdout は piped にした");
    let paths = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .filter(|l| !l.is_empty())
        .take(Spotlight::MAX_LINES)
        .map(PathBuf::from)
        .collect();
    // 上限まで読んだら、残りを書き出させずに止める
    let _ = child.kill();
    let _ = child.wait();
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/home-for-test";

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter()
            .map(|p| PathBuf::from(format!("{HOME}/{p}")))
            .collect()
    }

    fn names(hits: &[FileHit]) -> Vec<&str> {
        hits.iter().map(|h| h.name.as_str()).collect()
    }

    fn lookup() -> FileLookup {
        FileLookup::new(Some(PathBuf::from(HOME)))
    }

    #[test]
    fn ranks_by_tier_then_name_length_then_depth() {
        // 「re」に対して
        // - report.pdf / Report-final.pdf: 名前の先頭。短い report.pdf が先
        // - 2026 report.txt: 2 語目の先頭
        // - store.md: 途中
        // - memo.txt: r が無いので出ない
        let hits = rank(
            "re",
            paths(&[
                "Documents/store.md",
                "Documents/2026 report.txt",
                "Documents/memo.txt",
                "Desktop/Report-final.pdf",
                "Documents/report.pdf",
            ]),
            Some(Path::new(HOME)),
        );
        assert_eq!(
            names(&hits),
            [
                "report.pdf",
                "Report-final.pdf",
                "2026 report.txt",
                "store.md"
            ]
        );
        assert_eq!(hits[2].highlights, vec![5..7]);
    }

    #[test]
    fn same_name_puts_the_shallower_folder_first() {
        let hits = rank(
            "plan",
            paths(&["a/b/c/plan.md", "a/plan.md"]),
            Some(Path::new(HOME)),
        );
        assert_eq!(hits[0].path, PathBuf::from(format!("{HOME}/a/plan.md")));
        assert_eq!(hits[1].path, PathBuf::from(format!("{HOME}/a/b/c/plan.md")));
    }

    #[test]
    fn keeps_at_most_the_limit() {
        let many: Vec<String> = (0..20)
            .map(|i| format!("Documents/note{i:02}.txt"))
            .collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let hits = rank("note", paths(&many), Some(Path::new(HOME)));
        assert_eq!(hits.len(), FILE_LIMIT);
        assert_eq!(hits[0].name, "note00.txt");
    }

    #[test]
    fn drops_hidden_files_apps_bundle_contents_and_the_library() {
        let hits = rank(
            "note",
            paths(&[
                ".notes",
                ".config/notes.txt",
                "Applications/Notes.app",
                "Downloads/Notes.app/Contents/notes.plist",
                "Library/Caches/notes.db",
                "Documents/notes.txt",
                // ホームの下の Library だけを外す。名前が Library で始まる別のフォルダは外さない
                "Documents/Library notes/notes.md",
            ]),
            Some(Path::new(HOME)),
        );
        assert_eq!(names(&hits), ["notes.md", "notes.txt"]);
    }

    #[test]
    fn location_is_written_from_the_home() {
        let hit = |p: &str| FileHit {
            name: String::new(),
            path: PathBuf::from(p),
            highlights: vec![],
        };
        let home = Some(Path::new(HOME));
        assert_eq!(
            hit(&format!("{HOME}/Documents/2026/a.pdf")).location_label(home),
            "~/Documents/2026"
        );
        assert_eq!(hit(&format!("{HOME}/a.pdf")).location_label(home), "~");
        assert_eq!(
            hit("/Volumes/Share/a.pdf").location_label(home),
            "/Volumes/Share"
        );
        assert_eq!(hit("/a.pdf").location_label(home), "/");
        assert_eq!(
            hit(&format!("{HOME}/a.pdf")).location_label(None),
            HOME.to_string()
        );
    }

    #[test]
    fn deep_locations_keep_the_root_and_the_last_two_folders() {
        let hit = |p: &str| FileHit {
            name: String::new(),
            path: PathBuf::from(p),
            highlights: vec![],
        };
        let home = Some(Path::new(HOME));
        // 3 段までは全部出す
        assert_eq!(
            hit(&format!("{HOME}/Documents/work/2026/a.pdf")).location_label(home),
            "~/Documents/work/2026"
        );
        // 4 段からは間を省く
        assert_eq!(
            hit(&format!("{HOME}/Documents/work/clients/reports/a.pdf")).location_label(home),
            "~/…/clients/reports"
        );
        assert_eq!(
            hit("/Volumes/Share/team/2026/q4/a.pdf").location_label(home),
            "/…/2026/q4"
        );
    }

    #[test]
    fn mdfind_searches_names_under_the_home_only() {
        let args = mdfind_args(Path::new(HOME), "見積 'a b'; rm");
        assert_eq!(
            args,
            ["-onlyin", HOME, "-name", "見積 'a b'; rm"].map(std::ffi::OsString::from)
        );
    }

    #[test]
    fn waits_until_typing_stops_for_the_debounce() {
        let t0 = Instant::now();
        let mut l = lookup();
        assert_eq!(l.set_query("re", true, t0), Some(t0 + DEBOUNCE));
        assert!(l.is_searching());
        // 待ち時間の前は引かない
        assert_eq!(l.poll(t0 + Duration::from_millis(149)), None);

        // 100 ミリ秒後にもう 1 文字打つと、そこから 150 ミリ秒待ち直す
        let t1 = t0 + Duration::from_millis(100);
        assert_eq!(l.set_query("rep", true, t1), Some(t1 + DEBOUNCE));
        assert_eq!(l.poll(t0 + DEBOUNCE), None);
        assert_eq!(l.poll(t1 + DEBOUNCE).as_deref(), Some("rep"));
        // 同じ検索語を 2 回は引かない
        assert_eq!(l.poll(t1 + DEBOUNCE * 2), None);
        assert!(l.is_searching());

        assert!(l.deliver("rep", Ok(paths(&["Documents/report.pdf"]))));
        assert!(!l.is_searching());
        assert_eq!(names(l.hits()), ["report.pdf"]);
    }

    #[test]
    fn drops_results_that_arrive_after_the_query_changed() {
        let t0 = Instant::now();
        let mut l = lookup();
        l.set_query("re", true, t0);
        assert_eq!(l.poll(t0 + DEBOUNCE).as_deref(), Some("re"));
        // 「re」を引いている間に「rep」と打ち、「rep」も引き始めた
        let t1 = t0 + DEBOUNCE;
        l.set_query("rep", true, t1);
        assert_eq!(l.poll(t1 + DEBOUNCE).as_deref(), Some("rep"));
        assert!(l.deliver("rep", Ok(paths(&["Documents/report.pdf"]))));

        // 後から届いた「re」の結果は捨てる
        assert!(!l.deliver("re", Ok(paths(&["Documents/store.md"]))));
        assert_eq!(names(l.hits()), ["report.pdf"]);
        assert!(!l.is_searching());
    }

    #[test]
    fn drops_results_after_the_query_became_unsearchable() {
        let t0 = Instant::now();
        let mut l = lookup();
        l.set_query("re", true, t0);
        assert_eq!(l.poll(t0 + DEBOUNCE).as_deref(), Some("re"));
        // 1 文字に消した。候補も消え、引いている印も消える
        assert_eq!(l.set_query("r", true, t0 + DEBOUNCE), None);
        assert!(!l.is_active());
        assert!(!l.is_searching());
        assert!(!l.deliver("re", Ok(paths(&["Documents/report.pdf"]))));
        assert!(l.hits().is_empty());
    }

    #[test]
    fn does_not_search_when_told_not_to() {
        // 計算式のときなど、呼ぶ側が引かないと決めたとき
        let t0 = Instant::now();
        let mut l = lookup();
        assert_eq!(l.set_query("1+1", false, t0), None);
        assert_eq!(l.poll(t0 + DEBOUNCE), None);
        assert!(!l.is_active());
        assert!(!l.is_searching());
    }

    #[test]
    fn keeps_still_matching_hits_while_waiting_for_new_results() {
        let t0 = Instant::now();
        let mut l = lookup();
        l.set_query("re", true, t0);
        l.poll(t0 + DEBOUNCE);
        l.deliver(
            "re",
            Ok(paths(&["Documents/report.pdf", "Documents/store.md"])),
        );
        // 「rep」と打った直後は、まだ引いていない。今までの候補のうち「rep」に一致するものだけを残す
        l.set_query("rep", true, t0 + DEBOUNCE * 2);
        assert_eq!(names(l.hits()), ["report.pdf"]);
        assert_eq!(l.hits()[0].highlights, vec![0..3]);
        assert!(l.is_searching());
    }

    #[test]
    fn failed_search_clears_the_hits() {
        let t0 = Instant::now();
        let mut l = lookup();
        l.set_query("re", true, t0);
        l.poll(t0 + DEBOUNCE);
        assert!(l.deliver("re", Err(io::Error::other("索引を読めない"))));
        assert!(l.hits().is_empty());
        assert!(!l.is_searching());
        assert!(l.is_active());
    }

    #[test]
    fn same_query_again_keeps_the_pending_time() {
        // 空白を足しただけなど、検索語が変わらないときは待ち直さない
        let t0 = Instant::now();
        let mut l = lookup();
        l.set_query("re", true, t0);
        assert_eq!(
            l.set_query("re ", true, t0 + Duration::from_millis(100)),
            Some(t0 + DEBOUNCE)
        );
    }
}
