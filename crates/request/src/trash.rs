//! 保存した条件書をゴミ箱へ移す操作と、移したものを元の場所へ戻す操作。
//!
//! 一覧で消した条件書は、すぐには消さず macOS のゴミ箱へ移す（Finder の「ゴミ箱に入れる」と同じ）。
//! 間違えて消しても、⌘Z か Finder のゴミ箱から取り戻せるようにするため。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// ゴミ箱。本物は [`SystemTrash`]、テストとデモでは偽物に差し替える。
pub trait Trash {
    /// `path` をゴミ箱へ移し、ゴミ箱の中での場所を返す。ゴミ箱に同じ名前があると、OS が名前を変えて置く
    fn trash(&self, path: &Path) -> io::Result<PathBuf>;
    /// ゴミ箱の中の `trashed` を `original` へ戻す。`original` に別のファイルがあれば上書きせずに失敗する
    fn restore(&self, trashed: &Path, original: &Path) -> io::Result<()>;
}

/// macOS のゴミ箱（`NSFileManager` の `trashItemAtURL:resultingItemURL:error:`）。
#[derive(Debug, Default)]
pub struct SystemTrash;

impl Trash for SystemTrash {
    #[cfg(target_os = "macos")]
    fn trash(&self, path: &Path) -> io::Result<PathBuf> {
        use objc2_foundation::{NSFileManager, NSString, NSURL};

        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let mut resulting = None;
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, Some(&mut resulting))
            .map_err(|e| io::Error::other(e.localizedDescription().to_string()))?;
        resulting
            .and_then(|url| url.path())
            .map(|p| PathBuf::from(p.to_string()))
            .ok_or_else(|| io::Error::other("ゴミ箱の中の場所が分からない"))
    }

    #[cfg(not(target_os = "macos"))]
    fn trash(&self, _path: &Path) -> io::Result<PathBuf> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "ゴミ箱は macOS でしか使えない",
        ))
    }

    fn restore(&self, trashed: &Path, original: &Path) -> io::Result<()> {
        restore_by_rename(trashed, original)
    }
}

/// `trashed` を `original` へ名前を変えて戻す。`original` が既にあれば上書きしない。
/// macOS はファイルのある volume のゴミ箱へ移すので、戻す先も同じ volume になり、名前の変更で移せる。
/// 置き場の volume を外した後などで volume をまたぐときは、`fs::rename` が失敗し、戻せなかったと知らせる
fn restore_by_rename(trashed: &Path, original: &Path) -> io::Result<()> {
    if original.symlink_metadata().is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} に同じ名前のファイルがある", original.display()),
        ));
    }
    fs::rename(trashed, original)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_moves_the_file_back() {
        let tmp = tempfile::tempdir().unwrap();
        let trashed = tmp.path().join("ゴミ箱の中.md");
        let original = tmp.path().join("conditions-20261201-000000Z.md");
        fs::write(&trashed, "# 題\n").unwrap();

        restore_by_rename(&trashed, &original).unwrap();

        assert_eq!(fs::read_to_string(&original).unwrap(), "# 題\n");
        assert!(!trashed.exists());
    }

    #[test]
    fn restoring_does_not_overwrite_a_new_file_with_the_same_name() {
        let tmp = tempfile::tempdir().unwrap();
        let trashed = tmp.path().join("ゴミ箱の中.md");
        let original = tmp.path().join("conditions-20261201-000000Z.md");
        fs::write(&trashed, "消したほう").unwrap();
        fs::write(&original, "後から置いたほう").unwrap();

        let err = restore_by_rename(&trashed, &original).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&original).unwrap(), "後から置いたほう");
        assert_eq!(fs::read_to_string(&trashed).unwrap(), "消したほう");
    }

    #[test]
    fn restoring_a_file_no_longer_in_the_trash_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let original = tmp.path().join("conditions-20261201-000000Z.md");

        assert!(restore_by_rename(&tmp.path().join("空にした.md"), &original).is_err());
        assert!(!original.exists());
    }
}
