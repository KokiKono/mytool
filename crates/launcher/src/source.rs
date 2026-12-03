//! アプリの一覧を集める部分と、アプリやファイルを開く部分。どちらも OS に触るので trait の向こうに置き、テストでは偽物に差し替える。

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::bundle;

/// 開けるアプリ 1 つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppEntry {
    /// 候補に出す名前。Finder に出る表示名（例: 「計算機」）。表示名が無ければ [`Self::file_name`] と同じ
    pub name: String,
    /// `.app` を除いたファイル名（例: 「Calculator」）
    pub file_name: String,
    pub path: PathBuf,
}

impl AppEntry {
    /// 表示名がファイル名と同じアプリ
    pub fn new(name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        let name = name.into();
        Self {
            file_name: name.clone(),
            name,
            path: path.into(),
        }
    }

    /// 表示名がファイル名と違うアプリ
    pub fn localized(
        name: impl Into<String>,
        file_name: impl Into<String>,
        path: impl Into<PathBuf>,
    ) -> Self {
        Self {
            name: name.into(),
            file_name: file_name.into(),
            path: path.into(),
        }
    }

    /// 表示名とファイル名が違うか
    pub fn has_other_file_name(&self) -> bool {
        self.name != self.file_name
    }

    /// 候補の行に添える、アプリのあるフォルダ。
    /// ほとんどのアプリがある `/Applications` と `/System/Applications` の直下なら、どの行も同じ値になって目で追う邪魔になるので `None`。
    /// それ以外（`~/Applications` や `/Applications/Utilities` のような 1 段下）は出す。`home` の下は `~` で書く
    pub fn folder_label(&self, home: Option<&Path>) -> Option<String> {
        let folder = self.path.parent()?;
        if COMMON_FOLDERS.iter().any(|f| folder == Path::new(f)) {
            return None;
        }
        let under_home = home
            .filter(|h| !h.as_os_str().is_empty())
            .and_then(|h| folder.strip_prefix(h).ok());
        Some(match under_home {
            Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
            Some(rest) => format!("~/{}", rest.display()),
            None => folder.display().to_string(),
        })
    }
}

/// 候補の行にフォルダを添えないフォルダ
const COMMON_FOLDERS: [&str; 2] = ["/Applications", "/System/Applications"];

/// アプリの一覧を集める。
pub trait AppSource {
    fn apps(&self) -> Vec<AppEntry>;
}

/// アプリを開く。
pub trait Opener {
    fn open(&self, app: &AppEntry) -> io::Result<()>;
}

/// ファイルを開く部分と、Finder で表示する部分。
pub trait FileOpener {
    /// 既定のアプリで開く
    fn open_file(&self, path: &Path) -> io::Result<()>;
    /// Finder で、ファイルを選んだ状態のフォルダを出す
    fn reveal(&self, path: &Path) -> io::Result<()>;
}

/// 決まったフォルダの下にある `.app` を集める。
/// フォルダの直下と、その 1 段下（`/Applications/Utilities` や、開発元ごとのフォルダ）までを見る。
/// 表示名は `.app` の中から、`languages` の順に探す（[`bundle::display_name`]）
pub struct DirSource {
    roots: Vec<PathBuf>,
    languages: Vec<String>,
}

impl DirSource {
    pub fn new(roots: Vec<PathBuf>, languages: Vec<String>) -> Self {
        Self { roots, languages }
    }

    /// macOS でアプリが置かれる場所。`home` は利用者ごとの `~/Applications` と、優先する言語の設定を読むため
    pub fn standard(home: Option<&Path>) -> Self {
        let mut roots = vec![
            PathBuf::from("/Applications"),
            PathBuf::from("/System/Applications"),
        ];
        roots.extend(home.map(|h| h.join("Applications")));
        let lang = std::env::var("LANG").ok();
        Self::new(roots, bundle::preferred_languages(home, lang.as_deref()))
    }
}

impl AppSource for DirSource {
    /// 読めないフォルダは飛ばす。同じ名前のアプリは先に見つけたほうだけを残す
    fn apps(&self) -> Vec<AppEntry> {
        let mut apps = Vec::new();
        let mut seen = HashSet::new();
        for root in &self.roots {
            collect(root, 1, &self.languages, &mut apps, &mut seen);
        }
        apps
    }
}

fn collect(
    dir: &Path,
    depth: u32,
    languages: &[String],
    apps: &mut Vec<AppEntry>,
    seen: &mut HashSet<String>,
) {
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
            let Some(file_name) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            // ファイル名は濁点が別の文字に分かれて入っていることがある（HFS+ で作られた名前）。打った「ド」と比べられるよう 1 文字にまとめる
            let file_name = compose_kana(file_name);
            if !seen.insert(file_name.clone()) {
                continue;
            }
            let name = bundle::display_name(&path, languages)
                .map(|n| compose_kana(&n))
                .unwrap_or_else(|| file_name.clone());
            apps.push(AppEntry::localized(name, file_name, path.clone()));
        } else if depth > 0 {
            collect(&path, depth - 1, languages, apps, seen);
        }
    }
}

/// 仮名と、その後に分かれて付いた濁点・半濁点（U+3099・U+309A）を、1 文字の仮名にまとめる。
/// 漢字や英字の合成は扱わない（アプリの名前で問題になるのは、ほぼ仮名の濁点だけのため）
fn compose_kana(s: &str) -> String {
    const VOICED: &str =
        "かきくけこさしすせそたちつてとはひふへほゝカキクケコサシスセソタチツテトハヒフヘホヽ";
    const SEMI_VOICED: &str = "はひふへほハヒフヘホ";
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let last = out.chars().next_back();
        let composed = match (last, c) {
            (Some(b), '\u{3099}') if VOICED.contains(b) => char::from_u32(b as u32 + 1),
            (Some('う'), '\u{3099}') => Some('ゔ'),
            (Some('ウ'), '\u{3099}') => Some('ヴ'),
            (Some(b), '\u{309A}') if SEMI_VOICED.contains(b) => char::from_u32(b as u32 + 2),
            _ => None,
        };
        match composed {
            Some(k) => {
                out.pop();
                out.push(k);
            }
            None => out.push(c),
        }
    }
    out
}

/// macOS の `open` コマンドで開く。
pub struct OpenCommand;

impl Opener for OpenCommand {
    fn open(&self, app: &AppEntry) -> io::Result<()> {
        run_open(&[], &app.path)
    }
}

impl FileOpener for OpenCommand {
    fn open_file(&self, path: &Path) -> io::Result<()> {
        run_open(&[], path)
    }

    /// `open -R` は、Finder でファイルを選んだ状態のフォルダを出す
    fn reveal(&self, path: &Path) -> io::Result<()> {
        run_open(&["-R"], path)
    }
}

impl crate::web::BrowserOpener for OpenCommand {
    /// `open` に URL を渡すと、既定のブラウザで開く。URL は `http://`・`https://` で始まるので、`open` の引数（`-` で始まるもの）と取り違えない
    fn open_url(&self, url: &str) -> io::Result<()> {
        run_open(&[], Path::new(url))
    }
}

fn run_open(flags: &[&str], path: &Path) -> io::Result<()> {
    let status = Command::new("open").args(flags).arg(path).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("open が失敗した（{status}）")))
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

        let apps = DirSource::new(vec![root.clone()], vec![]).apps();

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

        let apps = DirSource::new(
            vec![tmp.path().join("missing"), first.clone(), second],
            vec![],
        )
        .apps();

        assert_eq!(names(&apps), ["Mail", "Maps"]);
        assert_eq!(apps[0].path, first.join("Mail.app"));
    }

    #[test]
    fn reads_the_display_name_and_keeps_the_file_name() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Applications");
        make(&root, "Calculator.app/Contents/Resources/ja.lproj");
        std::fs::write(
            root.join("Calculator.app/Contents/Resources/ja.lproj/InfoPlist.strings"),
            "\"CFBundleDisplayName\" = \"計算機\";",
        )
        .unwrap();
        make(&root, "Mail.app");

        let apps = DirSource::new(vec![root.clone()], vec!["ja-JP".into()]).apps();

        assert_eq!(
            apps,
            [
                AppEntry::localized("計算機", "Calculator", root.join("Calculator.app")),
                AppEntry::new("Mail", root.join("Mail.app")),
            ]
        );
        assert!(apps[0].has_other_file_name());
        assert!(!apps[1].has_other_file_name());
    }

    #[test]
    fn composes_separated_voiced_marks_in_file_names() {
        // 「ド」が「ト」と濁点（U+3099）に分かれた名前
        let tmp = tempfile::tempdir().unwrap();
        make(tmp.path(), "メモト\u{3099}リル.app");
        let apps = DirSource::new(vec![tmp.path().into()], vec![]).apps();
        assert_eq!(apps[0].file_name, "メモドリル");
        assert_eq!(apps[0].name, "メモドリル");
    }

    #[test]
    fn compose_kana_handles_voiced_and_semi_voiced_marks() {
        assert_eq!(compose_kana("は\u{3099}は\u{309A}う\u{3099}"), "ばぱゔ");
        assert_eq!(compose_kana("ヘ\u{309A}ン"), "ペン");
        // 合成できない組み合わせはそのまま残す
        assert_eq!(compose_kana("あ\u{3099}"), "あ\u{3099}");
        assert_eq!(compose_kana("Mail"), "Mail");
    }

    #[test]
    fn folder_label_is_hidden_only_for_the_common_folders() {
        let home = Path::new("/home-for-test");
        let label = |path: &str| AppEntry::new("X", path).folder_label(Some(home));
        // どの行も同じになるフォルダは出さない
        assert_eq!(label("/Applications/Mail.app"), None);
        assert_eq!(label("/System/Applications/Notes.app"), None);
        // 1 段下のフォルダは出す
        assert_eq!(
            label("/Applications/Utilities/Terminal.app").as_deref(),
            Some("/Applications/Utilities")
        );
        assert_eq!(
            label("/System/Applications/Utilities/Terminal.app").as_deref(),
            Some("/System/Applications/Utilities")
        );
        // ホームの下は ~ で書く
        assert_eq!(
            label("/home-for-test/Applications/Notes.app").as_deref(),
            Some("~/Applications")
        );
        assert_eq!(label("/home-for-test/Notes.app").as_deref(), Some("~"));
        // ホームが分からなければそのまま
        assert_eq!(
            AppEntry::new("X", "/home-for-test/Applications/Notes.app")
                .folder_label(None)
                .as_deref(),
            Some("/home-for-test/Applications")
        );
    }

    #[test]
    fn standard_roots_include_the_users_applications_folder() {
        let home = Path::new("/home-for-test");
        let source = DirSource::standard(Some(home));
        assert!(source.roots.contains(&home.join("Applications")));
        assert!(source.roots.contains(&PathBuf::from("/Applications")));
    }
}
