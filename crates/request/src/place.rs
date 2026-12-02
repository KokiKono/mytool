//! 保存した条件書の場所を、画面に短く出すための表記と、その場所を開く操作。
//!
//! 絶対パスをそのまま出すと長く折り返し、どこに保存したかが一目で分からない。
//! ファイル名と置き場所を分け、置き場所はホームの下なら `~` から始め、長ければ途中を「…」で詰める。

use std::io;
use std::path::{Component, Path};
use std::process::Command;

/// 画面に出す、保存した場所の表記。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// ファイル名。詰めずにそのまま出す
    pub file_name: String,
    /// 置き場所（ファイルの親のフォルダ）を短くした表記
    pub dir: String,
}

impl Place {
    /// `path` の表記を作る。置き場所は表示幅 `max_width`（半角 1・全角 2 で数える）に収める。
    pub fn new(path: &Path, home: Option<&Path>, max_width: usize) -> Self {
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let dir = path
            .parent()
            .map(|dir| shorten_dir(dir, home, max_width))
            .unwrap_or_default();
        Self { file_name, dir }
    }
}

/// フォルダのパスを短くする。ホームの下は `~` から始め、`max_width` を超えるなら
/// 先頭（`~` や `/tmp`）と末尾のフォルダを残して途中を「…」にする。
/// 末尾のフォルダ 1 つでも収まらないときは、そのフォルダ名の途中も「…」で詰める。
pub fn shorten_dir(dir: &Path, home: Option<&Path>, max_width: usize) -> String {
    let (head, segments) = split(dir, home);
    let full = join(&head, &segments);
    if width(&full) <= max_width || segments.is_empty() {
        return full;
    }
    // 末尾から何個のフォルダを残せるか。全部は残せない（残せるなら上で返している）
    for keep in (1..segments.len()).rev() {
        let candidate = format!("{head}/…/{}", segments[segments.len() - keep..].join("/"));
        if width(&candidate) <= max_width {
            return candidate;
        }
    }
    let last = segments.last().map(String::as_str).unwrap_or_default();
    let prefix = match (head.is_empty(), segments.len() > 1) {
        (_, true) => format!("{head}/…/"),
        (true, false) => String::new(),
        (false, false) => format!("{head}/"),
    };
    let room = max_width.saturating_sub(width(&prefix));
    format!("{prefix}{}", truncate_middle(last, room))
}

/// 先頭（`~`・`/tmp` など、詰めずに残す部分）と、その下のフォルダ名の並びに分ける。
fn split(dir: &Path, home: Option<&Path>) -> (String, Vec<String>) {
    let names = |p: &Path| -> Vec<String> {
        p.components()
            .filter_map(|c| match c {
                Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect()
    };
    if let Some(rest) = home.and_then(|home| dir.strip_prefix(home).ok()) {
        return ("~".into(), names(rest));
    }
    let mut segments = names(dir);
    if !dir.has_root() {
        return (String::new(), segments);
    }
    if segments.is_empty() {
        return (String::new(), segments);
    }
    let first = segments.remove(0);
    (format!("/{first}"), segments)
}

fn join(head: &str, segments: &[String]) -> String {
    match (head.is_empty(), segments.is_empty()) {
        (true, true) => "/".into(),
        (true, false) => segments.join("/"),
        (false, true) => head.into(),
        (false, false) => format!("{head}/{}", segments.join("/")),
    }
}

/// 文字列の途中を「…」にして、表示幅 `room` に収める。前を少し多めに残す。
fn truncate_middle(text: &str, room: usize) -> String {
    if width(text) <= room {
        return text.into();
    }
    let room = room.saturating_sub(1);
    let chars: Vec<char> = text.chars().collect();
    let front_room = room.div_ceil(2);
    let mut front = String::new();
    let mut used = 0;
    for &c in &chars {
        if used + char_width(c) > front_room {
            break;
        }
        used += char_width(c);
        front.push(c);
    }
    let mut back = Vec::new();
    let mut back_used = 0;
    for &c in chars.iter().rev() {
        if used + back_used + char_width(c) > room {
            break;
        }
        back_used += char_width(c);
        back.push(c);
    }
    back.reverse();
    format!("{front}…{}", back.into_iter().collect::<String>())
}

/// 等幅のフォントで並べたときの幅。全角の文字（漢字・かな・全角記号）を 2、それ以外を 1 と数える。
pub fn width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

fn char_width(c: char) -> usize {
    match c as u32 {
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

/// 保存したファイルを開く操作。本物は [`OpenCommand`]、テストでは偽物に差し替える。
pub trait FileOpener {
    /// Finder で、ファイルを選んだ状態で開く
    fn reveal(&self, path: &Path) -> io::Result<()>;
    /// 既定のアプリで開く
    fn open(&self, path: &Path) -> io::Result<()>;
}

/// macOS の `open` コマンドで開く。
pub struct OpenCommand;

impl OpenCommand {
    fn run(args: &[&std::ffi::OsStr]) -> io::Result<()> {
        let status = Command::new("open").args(args).status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("open が {status} で終わった")))
        }
    }
}

impl FileOpener for OpenCommand {
    fn reveal(&self, path: &Path) -> io::Result<()> {
        Self::run(&["-R".as_ref(), path.as_os_str()])
    }

    fn open(&self, path: &Path) -> io::Result<()> {
        Self::run(&[path.as_os_str()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const HOME: &str = "/home/demo";

    fn short(dir: &str, max: usize) -> String {
        shorten_dir(Path::new(dir), Some(Path::new(HOME)), max)
    }

    #[test]
    fn under_home_starts_with_tilde() {
        assert_eq!(
            short("/home/demo/Library/Application Support/mytool/requests", 80),
            "~/Library/Application Support/mytool/requests"
        );
        assert_eq!(short("/home/demo", 80), "~");
    }

    #[test]
    fn a_neighbour_of_home_is_not_under_home() {
        // 文字列としては HOME で始まるが、別のフォルダ
        assert_eq!(short("/home/demo2/notes", 80), "/home/demo2/notes");
    }

    #[test]
    fn outside_home_keeps_the_absolute_path() {
        assert_eq!(
            short("/tmp/mytool-demo/requests", 80),
            "/tmp/mytool-demo/requests"
        );
        assert_eq!(short("/", 80), "/");
        assert_eq!(
            shorten_dir(Path::new("/tmp/x"), None, 80),
            "/tmp/x",
            "ホームが分からなくても出せる"
        );
    }

    #[test]
    fn long_path_drops_the_middle_and_keeps_the_last_folders() {
        let dir = "/home/demo/Library/Application Support/mytool/projects/alpha/drafts/requests";
        // 全部だと 67 幅。30 に収めるには途中を落とす
        assert_eq!(short(dir, 30), "~/…/alpha/drafts/requests");
        assert_eq!(short(dir, 20), "~/…/drafts/requests");
        assert_eq!(short(dir, 13), "~/…/requests");
        // 外でも先頭のフォルダは残す
        assert_eq!(
            short("/tmp/mytool-demo/a/b/c/requests", 20),
            "/tmp/…/b/c/requests"
        );
    }

    #[test]
    fn a_very_long_last_folder_is_cut_in_its_middle() {
        let got = short("/home/demo/x/abcdefghijklmnopqrstuvwxyz", 16);
        assert_eq!(got, "~/…/abcdef…vwxyz");
        assert_eq!(width(&got), 16);
    }

    #[test]
    fn japanese_names_count_as_double_width() {
        assert_eq!(width("条件書"), 6);
        assert_eq!(width("~/a"), 3);
        let dir = "/home/demo/書類/プロジェクト/二〇二六年度/要望の置き場/requests";
        // 全部だと 2+4+1+12+1+12+1+12+1+8 = 54 幅
        assert_eq!(width(&short(dir, 80)), 54);
        let got = short(dir, 40);
        assert_eq!(got, "~/…/二〇二六年度/要望の置き場/requests");
        assert!(width(&got) <= 40);
        // 末尾が日本語の長い名前でも、文字の途中で切らずに幅に収める
        let got = short("/home/demo/とても長いフォルダの名前をここに書く", 15);
        assert_eq!(got, "~/とても…に書く");
        assert!(width(&got) <= 15);
    }

    #[test]
    fn place_keeps_the_whole_file_name() {
        let path = PathBuf::from(
            "/home/demo/Library/Application Support/mytool/requests/conditions-20261202-031500Z.md",
        );
        let place = Place::new(&path, Some(Path::new(HOME)), 20);
        assert_eq!(place.file_name, "conditions-20261202-031500Z.md");
        assert_eq!(place.dir, "~/…/mytool/requests");
    }
}
