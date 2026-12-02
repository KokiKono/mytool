//! アプリの一覧を集める部分と、アプリを開く部分。どちらも OS に触るので trait の向こうに置き、テストでは偽物に差し替える。

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 開けるアプリ 1 つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppEntry {
    /// 候補に出す名前。`.app` を除いたファイル名
    pub name: String,
    pub path: PathBuf,
}

impl AppEntry {
    pub fn new(name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            path: path.into(),
        }
    }
}

/// アプリの一覧を集める。
pub trait AppSource {
    fn apps(&self) -> Vec<AppEntry>;
}

/// アプリを開く。
pub trait Opener {
    fn open(&self, app: &AppEntry) -> io::Result<()>;
}

/// 決まったフォルダの下にある `.app` を集める。
/// フォルダの直下と、その 1 段下（`/Applications/Utilities` や、開発元ごとのフォルダ）までを見る。
pub struct DirSource {
    roots: Vec<PathBuf>,
}

impl DirSource {
    pub fn new(roots: Vec<PathBuf>) -> Self {
        Self { roots }
    }

    /// macOS でアプリが置かれる場所。`home` は利用者ごとの `~/Applications` のため
    pub fn standard(home: Option<&Path>) -> Self {
        let mut roots = vec![
            PathBuf::from("/Applications"),
            PathBuf::from("/System/Applications"),
        ];
        roots.extend(home.map(|h| h.join("Applications")));
        Self::new(roots)
    }
}

impl AppSource for DirSource {
    /// 読めないフォルダは飛ばす。同じ名前のアプリは先に見つけたほうだけを残す
    fn apps(&self) -> Vec<AppEntry> {
        let mut apps = Vec::new();
        let mut seen = HashSet::new();
        for root in &self.roots {
            collect(root, 1, &mut apps, &mut seen);
        }
        apps
    }
}

fn collect(dir: &Path, depth: u32, apps: &mut Vec<AppEntry>, seen: &mut HashSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if !path.is_dir() {
            continue;
        }
        if path.extension().is_some_and(|e| e == "app") {
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if seen.insert(name.to_string()) {
                apps.push(AppEntry::new(name, path.clone()));
            }
        } else if depth > 0 {
            collect(&path, depth - 1, apps, seen);
        }
    }
}

/// macOS の `open` コマンドで開く。
pub struct OpenCommand;

impl Opener for OpenCommand {
    fn open(&self, app: &AppEntry) -> io::Result<()> {
        let status = Command::new("open").arg(&app.path).status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("open が失敗した（{status}）")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(dir: &Path, rel: &str) {
        std::fs::create_dir_all(dir.join(rel)).unwrap();
    }

    fn names(apps: &[AppEntry]) -> Vec<&str> {
        apps.iter().map(|a| a.name.as_str()).collect()
    }

    #[test]
    fn collects_apps_directly_under_and_one_level_below_the_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Applications");
        make(&root, "Notes.app/Contents");
        make(&root, "Utilities/Terminal.app");
        // 2 段下は見ない。.app の中も見ない
        make(&root, "Vendor/Deep/Hidden.app");
        make(&root, "Notes.app/Contents/Helper.app");
        // フォルダでないものや、.app でないフォルダは候補にしない
        std::fs::write(root.join("readme.txt"), "").unwrap();
        std::fs::write(root.join("File.app"), "").unwrap();

        let apps = DirSource::new(vec![root.clone()]).apps();

        assert_eq!(names(&apps), ["Notes", "Terminal"]);
        assert_eq!(apps[1].path, root.join("Utilities/Terminal.app"));
    }

    #[test]
    fn skips_missing_roots_and_keeps_the_first_of_the_same_name() {
        let tmp = tempfile::tempdir().unwrap();
        let first = tmp.path().join("a");
        let second = tmp.path().join("b");
        make(&first, "Mail.app");
        make(&second, "Mail.app");
        make(&second, "Maps.app");

        let apps = DirSource::new(vec![tmp.path().join("missing"), first.clone(), second]).apps();

        assert_eq!(names(&apps), ["Mail", "Maps"]);
        assert_eq!(apps[0].path, first.join("Mail.app"));
    }

    #[test]
    fn standard_roots_include_the_users_applications_folder() {
        let home = Path::new("/home-for-test");
        let source = DirSource::standard(Some(home));
        assert!(source.roots.contains(&home.join("Applications")));
        assert!(source.roots.contains(&PathBuf::from("/Applications")));
    }
}
