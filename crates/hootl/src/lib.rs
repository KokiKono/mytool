//! 保存した条件書で HOOTL の回を起動する操作のうち、GPUI に依存しない部分。
//!
//! - 設定ファイル（[`settings`]）からリポジトリの置き場を読み、そこに `scripts/hootl.sh` があるかを確かめる（[`Runs::check`]）
//! - 起動は `scripts/hootl.sh <条件書> main` を、アプリと切り離したプロセスとして走らせる（[`host::SystemHost`]）
//! - 起動した条件書と時刻を「起動済み」の印として保存し、再起動しても残す（[`marks`]）
//!
//! OS に触る部分（設定ファイルを読む・ファイルがあるかを見る・プロセスを起動する）は [`host::Host`] の向こうに置き、
//! テストとデモでは [`host::MemoryHost`] に差し替えて「何を起動しようとしたか」を確かめる。

pub mod host;
pub mod marks;
pub mod settings;

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use host::Host;
use marks::{LaunchStore, Marks};
use settings::{Settings, SettingsError};

/// 回を起動するスクリプトの、リポジトリの中での場所
pub const SCRIPT: &str = "scripts/hootl.sh";

/// 回の分岐元。分岐元を選ぶ画面は作らず、いつも `main` から始める
pub const BASE: &str = "main";

/// 起動する内容。`repo` で `script conditions base` を走らせる
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub repo: PathBuf,
    pub script: PathBuf,
    pub conditions: PathBuf,
    pub base: String,
}

impl Launch {
    /// 画面に出す、走らせるコマンドの表記。条件書はファイル名だけにする
    pub fn command_label(&self) -> String {
        let name = self
            .conditions
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("{SCRIPT} {name} {}", self.base)
    }
}

/// 起動できない理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// 設定ファイルが無い、または `repo` が書かれていない
    NoRepo { settings: PathBuf },
    /// 設定ファイルが読めない・JSON として壊れている・`repo` が使えない形
    BadSettings { settings: PathBuf, reason: String },
    /// `repo` の下に `scripts/hootl.sh` が無い
    NoScript { settings: PathBuf, repo: PathBuf },
    /// 条件書が無い（一覧を開いた後に消された・名前を変えられた）
    NoConditions { conditions: PathBuf },
}

/// 起動できない理由を、画面に出す形にしたもの。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Explanation {
    /// 何が足りないか
    pub headline: String,
    /// どこに何を書けばよいか。番号を付けて並べる
    pub steps: Vec<Instruction>,
}

/// 直し方の 1 手順。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instruction {
    pub text: String,
    /// 手順の下に、そのまま写せる形で出すもの（ファイルの場所・書く中身）。途中で折り返さないよう、文とは分けて出す
    pub code: Option<String>,
}

impl Instruction {
    fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            code: None,
        }
    }

    fn with_code(text: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            code: Some(code.into()),
        }
    }
}

/// 設定ファイルに書く中身の例
pub const SETTINGS_EXAMPLE: &str = r#"{ "repo": "~/src/mytool" }"#;

impl Blocked {
    /// 画面に出す説明。パスはホームの下なら `~` から書く
    pub fn explain(&self, home: Option<&Path>) -> Explanation {
        let retry = Instruction::new("書いたら、もう一度 ⌘R を押す（アプリの再起動は要らない）");
        let write_repo = Instruction::with_code(
            format!(
                "「repo」に、{SCRIPT} のある mytool のリポジトリの置き場を、絶対パスか ~/ から書く:"
            ),
            SETTINGS_EXAMPLE,
        );
        match self {
            Blocked::NoRepo { settings } => Explanation {
                headline: "回を起動する前に、リポジトリの置き場を設定してください。".into(),
                steps: vec![
                    Instruction::with_code(
                        "次の設定ファイルを作る（無ければ）:",
                        tilde(settings, home),
                    ),
                    write_repo,
                    retry,
                ],
            },
            Blocked::BadSettings { settings, reason } => Explanation {
                headline: format!("設定ファイルを読めません: {reason}"),
                steps: vec![
                    Instruction::with_code("次の設定ファイルを直す:", tilde(settings, home)),
                    write_repo,
                    retry,
                ],
            },
            Blocked::NoScript { settings, repo } => Explanation {
                headline: format!("リポジトリの置き場に {SCRIPT} がありません。"),
                steps: vec![
                    Instruction::with_code(
                        "設定ファイルの「repo」が指している場所:",
                        tilde(repo, home),
                    ),
                    Instruction::with_code("次の設定ファイルを開く:", tilde(settings, home)),
                    write_repo,
                    retry,
                ],
            },
            Blocked::NoConditions { conditions } => Explanation {
                headline: "選んでいる条件書のファイルが見つかりません。".into(),
                steps: vec![
                    Instruction::with_code(
                        "一覧を開いた後に、ほかの道具で消したか名前を変えた:",
                        tilde(conditions, home),
                    ),
                    Instruction::new("esc で一覧を閉じ、⌘O で開き直す"),
                ],
            },
        }
    }
}

/// ホームの下のパスを `~/` から書く
pub fn tilde(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// 起動した結果。
#[derive(Debug)]
pub struct Launched {
    /// 「起動済み」の印を保存できなかったときの理由。回は起動している
    pub save_error: Option<io::Error>,
}

/// 回の起動と「起動済み」の印。
pub struct Runs {
    settings_path: PathBuf,
    home: Option<PathBuf>,
    host: Rc<dyn Host>,
    store: Box<dyn LaunchStore>,
    marks: Marks,
}

impl Runs {
    /// `settings_path` の設定ファイルを使い、印は `store` に置く。印を読めなかったときは、空の印で始めて理由を返す
    pub fn new(
        settings_path: PathBuf,
        home: Option<PathBuf>,
        host: Rc<dyn Host>,
        store: Box<dyn LaunchStore>,
    ) -> (Self, Option<io::Error>) {
        let (marks, error) = match store.load() {
            Ok(marks) => (marks, None),
            Err(e) => (Marks::default(), Some(e)),
        };
        (
            Self {
                settings_path,
                home,
                host,
                store,
                marks,
            },
            error,
        )
    }

    pub fn settings_path(&self) -> &Path {
        &self.settings_path
    }

    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// `conditions` で回を起動できるか。設定ファイルはここで毎回読み直すので、書き直した後はアプリを再起動しなくてよい
    pub fn check(&self, conditions: &Path) -> Result<Launch, Blocked> {
        let settings_err = |reason: String| Blocked::BadSettings {
            settings: self.settings_path.clone(),
            reason,
        };
        let repo = match Settings::load(&*self.host, &self.settings_path, self.home.as_deref()) {
            Ok(Settings { repo: Some(repo) }) => repo,
            Ok(Settings { repo: None }) | Err(SettingsError::Missing) => {
                return Err(Blocked::NoRepo {
                    settings: self.settings_path.clone(),
                });
            }
            Err(SettingsError::Invalid(reason)) => return Err(settings_err(reason)),
        };
        let script = repo.join(SCRIPT);
        if !self.host.is_file(&script) {
            return Err(Blocked::NoScript {
                settings: self.settings_path.clone(),
                repo,
            });
        }
        if !self.host.is_file(conditions) {
            return Err(Blocked::NoConditions {
                conditions: conditions.to_path_buf(),
            });
        }
        Ok(Launch {
            repo,
            script,
            conditions: conditions.to_path_buf(),
            base: BASE.into(),
        })
    }

    /// 回を起動し、起動できたら `now` を印として残す。起動できなければ印は変えない
    pub fn launch(&mut self, launch: &Launch, now: SystemTime) -> io::Result<Launched> {
        self.host.spawn(launch)?;
        self.marks.record(&launch.conditions, now);
        let save_error = self.store.save(&self.marks).err();
        Ok(Launched { save_error })
    }

    /// `conditions` を最後に起動した時刻
    pub fn launched_at(&self, conditions: &Path) -> Option<SystemTime> {
        self.marks.get(conditions)
    }
}

#[cfg(test)]
mod tests;
