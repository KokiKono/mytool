//! 回を起動するための設定ファイル。mytool のデータの置き場の下の `hootl/settings.json` に、利用者が手で書く。
//!
//! ```json
//! { "repo": "~/src/mytool" }
//! ```
//!
//! `repo` は `scripts/hootl.sh` のある mytool のリポジトリの置き場。絶対パスか `~/` から書く。
//! ほかの鍵は読み飛ばす（後で設定を足しても、古いアプリが読めなくならないように）。

use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::host::Host;

/// mytool のデータの置き場（`data_dir`）の下の、設定ファイルの場所
pub fn path_in(data_dir: &Path) -> PathBuf {
    data_dir.join("hootl").join("settings.json")
}

/// 読んだ設定。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// リポジトリの置き場。`~` は展開してある。書かれていなければ `None`
    pub repo: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsError {
    /// 設定ファイルが無い
    Missing,
    /// 読めない・JSON として壊れている・`repo` が使えない形。中身は理由
    Invalid(String),
}

#[derive(Deserialize)]
struct SettingsFile {
    #[serde(default)]
    repo: Option<String>,
}

impl Settings {
    /// `path` から読む。`~` は `home` に置き換える
    pub fn load(host: &dyn Host, path: &Path, home: Option<&Path>) -> Result<Self, SettingsError> {
        let bytes = match host.read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(SettingsError::Missing),
            Err(e) => return Err(SettingsError::Invalid(e.to_string())),
        };
        Self::parse(&bytes, home)
    }

    /// 設定ファイルの中身を読む
    pub fn parse(bytes: &[u8], home: Option<&Path>) -> Result<Self, SettingsError> {
        // 中身が空のファイルは、作っただけでまだ何も書いていないとみなす
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Ok(Self::default());
        }
        let file: SettingsFile = serde_json::from_slice(bytes)
            .map_err(|e| SettingsError::Invalid(format!("JSON として読めない（{e}）")))?;
        let repo = match file.repo.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(repo) => Some(expand(repo, home)?),
        };
        Ok(Self { repo })
    }
}

/// `~`・`~/…` をホームの下にする。相対パスは、どこから数えるかが利用者に分からないので受け付けない
fn expand(repo: &str, home: Option<&Path>) -> Result<PathBuf, SettingsError> {
    let rest = match repo.strip_prefix('~') {
        Some("") => Some(""),
        Some(rest) => rest.strip_prefix('/'),
        None => None,
    };
    if let Some(rest) = rest {
        let home = home.ok_or_else(|| {
            SettingsError::Invalid(format!(
                "「repo」の {repo} の ~ を、ホームが分からないので展開できない"
            ))
        })?;
        return Ok(if rest.is_empty() {
            home.to_path_buf()
        } else {
            home.join(rest)
        });
    }
    let path = PathBuf::from(repo);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(SettingsError::Invalid(format!(
            "「repo」の {repo} は、絶対パスか ~/ から書く"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{MemoryHost, SystemHost};

    const HOME: &str = "/home/demo";

    fn parse(text: &str) -> Result<Settings, SettingsError> {
        Settings::parse(text.as_bytes(), Some(Path::new(HOME)))
    }

    fn repo(path: &str) -> Result<Settings, SettingsError> {
        Ok(Settings {
            repo: Some(PathBuf::from(path)),
        })
    }

    #[test]
    fn reads_the_repo_and_expands_the_tilde() {
        assert_eq!(
            parse(r#"{ "repo": "~/src/mytool" }"#),
            repo("/home/demo/src/mytool")
        );
        assert_eq!(parse(r#"{ "repo": "~" }"#), repo("/home/demo"));
        assert_eq!(parse(r#"{ "repo": "/opt/mytool" }"#), repo("/opt/mytool"));
        // 前後の空白は除く
        assert_eq!(
            parse(r#"{ "repo": "  /opt/mytool " }"#),
            repo("/opt/mytool")
        );
        // 知らない鍵は読み飛ばす
        assert_eq!(
            parse(r#"{ "repo": "/opt/mytool", "later": 1 }"#),
            repo("/opt/mytool")
        );
    }

    #[test]
    fn an_empty_file_or_missing_repo_has_no_repo() {
        let none = Ok(Settings { repo: None });
        assert_eq!(parse(""), none);
        assert_eq!(parse("  \n"), none);
        assert_eq!(parse("{}"), none);
        assert_eq!(parse(r#"{ "repo": "" }"#), none);
        assert_eq!(parse(r#"{ "repo": null }"#), none);
    }

    #[test]
    fn a_broken_file_or_relative_repo_is_invalid() {
        let invalid = |text: &str| match parse(text) {
            Err(SettingsError::Invalid(reason)) => reason,
            other => panic!("{text} が {other:?} になった"),
        };
        assert!(invalid("{ repo: x }").starts_with("JSON として読めない"));
        assert!(invalid(r#"{ "repo": 1 }"#).starts_with("JSON として読めない"));
        assert_eq!(
            invalid(r#"{ "repo": "src/mytool" }"#),
            "「repo」の src/mytool は、絶対パスか ~/ から書く"
        );
        // 「~user」の形は他人のホームなので受け付けない
        assert_eq!(
            invalid(r#"{ "repo": "~other/mytool" }"#),
            "「repo」の ~other/mytool は、絶対パスか ~/ から書く"
        );
        assert_eq!(
            Settings::parse(br#"{ "repo": "~/x" }"#, None),
            Err(SettingsError::Invalid(
                "「repo」の ~/x の ~ を、ホームが分からないので展開できない".into()
            ))
        );
    }

    #[test]
    fn a_missing_file_is_missing() {
        let host = MemoryHost::default();
        assert_eq!(
            Settings::load(&host, Path::new("/x/settings.json"), None),
            Err(SettingsError::Missing)
        );
    }

    #[test]
    fn reads_the_real_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = path_in(tmp.path());
        assert_eq!(path, tmp.path().join("hootl").join("settings.json"));
        let host = SystemHost::new(tmp.path().join("launch.log"));
        assert_eq!(
            Settings::load(&host, &path, None),
            Err(SettingsError::Missing)
        );

        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{ "repo": "~/src/mytool" }"#).unwrap();
        assert_eq!(
            Settings::load(&host, &path, Some(Path::new(HOME))),
            repo("/home/demo/src/mytool")
        );
    }
}
