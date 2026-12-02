//! 候補の行の左に出す、アプリとファイルのアイコン。
//!
//! - [`IconSource`] — パスから、Finder で見えるアイコンを取り出す部分。OS に触るので trait の向こうに置く（macOS では [`WorkspaceIcons`]）
//! - [`IconCache`] — 一度読んだアイコンを覚えておく。同じパスを 2 回読まないことと、覚えておく数の上限はここで決める
//!
//! アイコンを読むのは時間がかかることがあるので、画面は別のスレッドで [`IconSource`] を呼び、届いたものを [`IconCache::deliver`] で渡す。
//! 届くまでと読めなかったときは、画面は同じ大きさの空きを出す。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::WorkspaceIcons;

/// 取り出すアイコンの一辺のピクセル数。行には 22pt で出すので、Retina（2 倍）でもぼやけない大きさにする
pub const ICON_PIXELS: u32 = 64;

/// 覚えておくアイコンの数の上限。アプリの一覧（数百件）を何も打たずに全部出しても読み直さず、
/// ファイルの候補を打ち直すたびに増えても、際限なくは増えない数にする
pub const ICON_LIMIT: usize = 1000;

/// パスから、Finder で見えるアイコンを取り出す。別のスレッドから呼ぶので `Send + Sync` にする
pub trait IconSource: Send + Sync {
    /// `path` のアイコンを、一辺 `pixels` ピクセル程度の PNG で返す。アプリならそのアプリのアイコン、ファイルなら種類のアイコン
    fn icon_png(&self, path: &Path, pixels: u32) -> io::Result<Vec<u8>>;
}

/// あるパスのアイコンの、今の状態。`T` は画面が描くのに使う形（GPUI の画像など）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Icon<T> {
    /// 読んでいる途中か、まだ頼まれていない。空きを出す
    Loading,
    Ready(T),
    /// 読めなかった。空きのまま出し、読み直さない
    Missing,
}

struct Entry<T> {
    icon: Icon<T>,
    /// 最後に [`IconCache::request`] で頼まれた回。上限を超えたときに、古いものから捨てる
    used: u64,
}

/// 一度読んだアイコンを、パスごとに覚えておく。
/// - 頼まれたパスのうち、まだ覚えていないものだけを「読む」と返す。読んでいる途中・読めた・読めなかったパスは返さない
/// - 覚えている数が上限を超えたら、最後に頼まれたのが古いものから捨てる。読んでいる途中のものと、今頼まれたもの（画面に出ている行）は捨てない
pub struct IconCache<T> {
    entries: HashMap<PathBuf, Entry<T>>,
    limit: usize,
    clock: u64,
}

impl<T: Clone> Default for IconCache<T> {
    fn default() -> Self {
        Self::new(ICON_LIMIT)
    }
}

impl<T: Clone> IconCache<T> {
    pub fn new(limit: usize) -> Self {
        Self {
            entries: HashMap::new(),
            limit,
            clock: 0,
        }
    }

    /// これから描く行のパスを渡す。まだ覚えていないパスを、読んでいる途中として覚え、呼び出し側が読み始めるパスとして返す
    pub fn request<'a>(&mut self, paths: impl IntoIterator<Item = &'a Path>) -> Vec<PathBuf> {
        self.clock += 1;
        let now = self.clock;
        let mut start = Vec::new();
        for path in paths {
            match self.entries.get_mut(path) {
                Some(entry) => entry.used = now,
                None => {
                    self.entries.insert(
                        path.to_path_buf(),
                        Entry {
                            icon: Icon::Loading,
                            used: now,
                        },
                    );
                    start.push(path.to_path_buf());
                }
            }
        }
        self.evict(now);
        start
    }

    /// 上限を超えた分を、最後に頼まれたのが古いものから捨てる
    fn evict(&mut self, now: u64) {
        if self.entries.len() <= self.limit {
            return;
        }
        let mut old: Vec<(u64, PathBuf)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.used < now && !matches!(e.icon, Icon::Loading))
            .map(|(p, e)| (e.used, p.clone()))
            .collect();
        old.sort();
        let over = self.entries.len() - self.limit;
        for (_, path) in old.into_iter().take(over) {
            self.entries.remove(&path);
        }
    }

    /// 読み終えたアイコンを渡す。`None` は読めなかったこと。読んでいる途中として覚えていたパスのものだけを受け取る
    pub fn deliver(&mut self, path: &Path, icon: Option<T>) {
        if let Some(entry) = self.entries.get_mut(path)
            && matches!(entry.icon, Icon::Loading)
        {
            entry.icon = icon.map_or(Icon::Missing, Icon::Ready);
        }
    }

    /// `path` のアイコンの今の状態。まだ頼まれていないパスは [`Icon::Loading`]（空きを出す）
    pub fn get(&self, path: &Path) -> Icon<T> {
        self.entries
            .get(path)
            .map_or(Icon::Loading, |e| e.icon.clone())
    }

    /// 覚えているパスの数（読んでいる途中を含む）
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn request(cache: &mut IconCache<u32>, names: &[&str]) -> Vec<PathBuf> {
        let p = paths(names);
        cache.request(p.iter().map(PathBuf::as_path))
    }

    #[test]
    fn 初めてのパスだけを読むと返す() {
        let mut cache = IconCache::<u32>::new(10);
        assert_eq!(request(&mut cache, &["/a", "/b"]), paths(&["/a", "/b"]));
        // 読んでいる途中のパスは、打ち直して同じ行がまた出ても読み直さない
        assert_eq!(request(&mut cache, &["/a", "/b", "/c"]), paths(&["/c"]));
        assert_eq!(cache.get(Path::new("/a")), Icon::Loading);
    }

    #[test]
    fn 読めたアイコンを覚えておき_同じパスを2回読まない() {
        let mut cache = IconCache::<u32>::new(10);
        request(&mut cache, &["/a"]);
        cache.deliver(Path::new("/a"), Some(7));
        assert_eq!(cache.get(Path::new("/a")), Icon::Ready(7));
        assert!(request(&mut cache, &["/a"]).is_empty());
        assert_eq!(cache.get(Path::new("/a")), Icon::Ready(7));
    }

    #[test]
    fn 読めなかったパスは空きのまま覚え_読み直さない() {
        let mut cache = IconCache::<u32>::new(10);
        request(&mut cache, &["/broken"]);
        cache.deliver(Path::new("/broken"), None);
        assert_eq!(cache.get(Path::new("/broken")), Icon::Missing);
        assert!(request(&mut cache, &["/broken"]).is_empty());
    }

    #[test]
    fn 頼んでいないパスに届いたものは受け取らない() {
        let mut cache = IconCache::<u32>::new(10);
        cache.deliver(Path::new("/x"), Some(1));
        assert!(cache.is_empty());
        // 読めた後に、同じパスへ別のものが届いても置き換えない
        request(&mut cache, &["/a"]);
        cache.deliver(Path::new("/a"), Some(1));
        cache.deliver(Path::new("/a"), Some(2));
        assert_eq!(cache.get(Path::new("/a")), Icon::Ready(1));
    }

    #[test]
    fn 上限を超えたら_最後に頼まれたのが古いものから捨てる() {
        let mut cache = IconCache::<u32>::new(3);
        for (i, name) in ["/a", "/b", "/c"].iter().enumerate() {
            request(&mut cache, &[name]);
            cache.deliver(Path::new(name), Some(i as u32));
        }
        // /a をもう一度頼むと、一番古いのは /b になる
        request(&mut cache, &["/a"]);
        request(&mut cache, &["/d"]);
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.get(Path::new("/b")), Icon::Loading, "捨てた");
        assert_eq!(cache.get(Path::new("/a")), Icon::Ready(0));
        assert_eq!(cache.get(Path::new("/c")), Icon::Ready(2));
        // 捨てたパスは、また頼まれたら読み直す
        assert_eq!(request(&mut cache, &["/b"]), paths(&["/b"]));
    }

    #[test]
    fn 画面に出ている行と読んでいる途中のものは_上限を超えても捨てない() {
        let mut cache = IconCache::<u32>::new(2);
        request(&mut cache, &["/a"]);
        cache.deliver(Path::new("/a"), Some(0));
        // /b は読んでいる途中のまま
        request(&mut cache, &["/b"]);
        // 一度に 3 件の行を出すと、上限を超えても 3 件とも捨てない。読んでいる途中の /b も残す
        request(&mut cache, &["/c", "/d", "/e"]);
        assert_eq!(
            cache.get(Path::new("/a")),
            Icon::Loading,
            "古くて読めているので捨てた"
        );
        assert_eq!(cache.len(), 4);
        for name in ["/b", "/c", "/d", "/e"] {
            assert!(
                request(&mut cache, &[name]).is_empty(),
                "{name} は覚えている"
            );
        }
    }
}
