//! 回の起動で OS に触る部分。本物は [`SystemHost`]、テストとデモでは [`MemoryHost`] に差し替える。

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::Launch;

pub trait Host {
    /// 設定ファイルを読む
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
    /// `path` にファイルがあるか
    fn is_file(&self, path: &Path) -> bool;
    /// `launch` を、アプリと切り離したバックグラウンドのプロセスとして走らせる。終わるのは待たない
    fn spawn(&self, launch: &Launch) -> io::Result<()>;
}

/// 本物の OS。
///
/// 起動は `/bin/zsh -l` を通す。Finder やログイン項目から起動したアプリの PATH には
/// `claude`・`jq`・`gitleaks` の置き場（Homebrew など）が入っておらず、`hootl.sh` が起動前の検査で止まるため、
/// ターミナルで打ったときと同じく、ログインシェルの設定（`/etc/zprofile` の path_helper、`~/.zprofile`）を通して PATH を作る。
///
/// 出力は回の記録（リポジトリの `runs/<回>/`）に任せ、アプリは読まない。ただし回の記録ができる前に
/// `hootl.sh` が止まった（ログインしていない・道具が見つからない）ときの理由が消えないよう、`log` に書き足しておく。
pub struct SystemHost {
    log: PathBuf,
    /// 起動するシェルに足す環境変数。テストでホームとシェルの設定の置き場を一時フォルダへ移すために使う
    env: Vec<(String, PathBuf)>,
}

/// 起動に使うシェル。macOS の既定のシェルで、利用者がほかのシェルを使っていても必ずある
const SHELL: &str = "/bin/zsh";

impl SystemHost {
    /// `log` は回の記録ができる前の出力を書き足すファイル
    pub fn new(log: PathBuf) -> Self {
        Self {
            log,
            env: Vec::new(),
        }
    }

    /// テスト用。ログインシェルが読む利用者の設定（`~/.zshenv`・`~/.zprofile`・`~/.zlogin`）の代わりに、
    /// `home` の下（空の一時フォルダ）を読ませる。起動のしかたそのものは本物と同じ
    #[cfg(test)]
    fn isolated(log: PathBuf, home: &Path) -> Self {
        Self {
            log,
            env: vec![
                ("HOME".into(), home.to_path_buf()),
                ("ZDOTDIR".into(), home.to_path_buf()),
            ],
        }
    }

    /// mytool のデータの置き場（`data_dir`）の下の、起動の出力を書き足すファイルの場所
    pub fn log_in(data_dir: &Path) -> PathBuf {
        data_dir.join("hootl").join("launch.log")
    }

    fn open_log(&self, launch: &Launch) -> io::Result<fs::File> {
        if let Some(dir) = self.log.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)?;
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        writeln!(
            log,
            "== {secs}（UNIX 時刻）: {} で {} {} {}",
            launch.repo.display(),
            launch.script.display(),
            launch.conditions.display(),
            launch.base
        )?;
        Ok(log)
    }
}

impl Host for SystemHost {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn spawn(&self, launch: &Launch) -> io::Result<()> {
        let log = self.open_log(launch)?;
        let mut child = Command::new(SHELL)
            // スクリプトと引数は $0・$@ で渡し、パスに空白や記号があってもシェルに解釈させない
            .args(["-l", "-c", r#"exec "$0" "$@""#])
            .arg(&launch.script)
            .arg(&launch.conditions)
            .arg(&launch.base)
            .current_dir(&launch.repo)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            // 自分のプロセスグループで走らせ、アプリを閉じたとき・アプリへ届いたシグナルで一緒に止まらないようにする
            .process_group(0)
            .spawn()?;
        // 終わったプロセスがアプリの中にゾンビとして残らないよう、別のスレッドで終わりを受け取る。
        // アプリが先に終わったら、このスレッドごと消え、回は launchd の子として走り続ける
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

/// メモリの上の偽物。ファイルは置いたことにしたものだけがあり、起動は呼ばれた内容を覚えるだけで何も走らせない。
#[derive(Default)]
pub struct MemoryHost {
    files: RefCell<HashMap<PathBuf, Vec<u8>>>,
    /// 中身は持たず、あることにだけしたファイル（`scripts/hootl.sh`・条件書）
    present: RefCell<HashSet<PathBuf>>,
    spawned: RefCell<Vec<Launch>>,
    fail_spawn: Cell<bool>,
}

impl MemoryHost {
    /// `path` に `text` を置く
    pub fn put(&self, path: impl Into<PathBuf>, text: &str) {
        self.files
            .borrow_mut()
            .insert(path.into(), text.as_bytes().to_vec());
    }

    /// `path` にファイルがあることにする
    pub fn touch(&self, path: impl Into<PathBuf>) {
        self.present.borrow_mut().insert(path.into());
    }

    /// `path` のファイルを無くす
    pub fn remove(&self, path: &Path) {
        self.files.borrow_mut().remove(path);
        self.present.borrow_mut().remove(path);
    }

    /// 起動しようとした内容。古い順
    pub fn spawned(&self) -> Vec<Launch> {
        self.spawned.borrow().clone()
    }

    /// 立てると、起動を失敗させる
    pub fn fail_spawn(&self, fail: bool) {
        self.fail_spawn.set(fail);
    }
}

impl Host for MemoryHost {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.files
            .borrow()
            .get(path)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "無い"))
    }

    fn is_file(&self, path: &Path) -> bool {
        self.present.borrow().contains(path) || self.files.borrow().contains_key(path)
    }

    fn spawn(&self, launch: &Launch) -> io::Result<()> {
        if self.fail_spawn.get() {
            return Err(io::Error::other("起動できない"));
        }
        self.spawned.borrow_mut().push(launch.clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// 本物の起動の確かめ。本物の `hootl.sh` ではなく、受け取った引数と作業場所を書き出すだけの作り物のスクリプトを走らせる
    #[test]
    fn spawns_the_script_in_the_repo_with_the_conditions_and_base() {
        let tmp = tempfile::tempdir().unwrap();
        // パスに空白を入れ、シェルに分けられないことも確かめる
        let repo = tmp.path().join("my repo");
        let script = repo.join("scripts/hootl.sh");
        fs::create_dir_all(script.parent().unwrap()).unwrap();
        let out = tmp.path().join("out.txt");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"出力はログへ\"\nprintf '%s\\n' \"$PWD\" \"$@\" \"$(ps -o pgid= -p $$ | tr -d ' ')\" > '{}.tmp'\nmv '{0}.tmp' '{0}'\n",
                out.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let conditions = tmp.path().join("条件書 1.md");
        let log = tmp.path().join("logs/launch.log");
        let host = SystemHost::isolated(log.clone(), tmp.path());

        host.spawn(&Launch {
            repo: repo.clone(),
            script,
            conditions: conditions.clone(),
            base: "main".into(),
        })
        .unwrap();

        let deadline = Instant::now() + Duration::from_secs(20);
        while !out.exists() {
            assert!(
                Instant::now() < deadline,
                "作り物のスクリプトが走らなかった"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let got = fs::read_to_string(&out).unwrap();
        let lines: Vec<&str> = got.lines().collect();
        assert_eq!(
            fs::canonicalize(lines[0]).unwrap(),
            fs::canonicalize(&repo).unwrap()
        );
        assert_eq!(&lines[1..3], [conditions.to_str().unwrap(), "main"]);
        // 自分のプロセスグループで走る。アプリ（ここではテストのプロセス）と同じグループだと、
        // アプリを閉じたときやアプリへ届いたシグナルで一緒に止まりうる
        let ours = Command::new("ps")
            .args(["-o", "pgid=", "-p", &std::process::id().to_string()])
            .output()
            .unwrap();
        let ours = String::from_utf8(ours.stdout).unwrap().trim().to_string();
        assert!(!lines[3].is_empty());
        assert_ne!(
            lines[3], ours,
            "スクリプトがアプリと同じプロセスグループで走った"
        );
        let log = fs::read_to_string(&log).unwrap();
        assert!(log.starts_with("== "), "{log}");
        assert!(log.contains("出力はログへ"), "{log}");
    }

    #[test]
    fn a_missing_shell_target_is_reported_in_the_log_not_as_an_error() {
        // スクリプトが無くても、シェルは起動できるので spawn は成功する。理由はログに残る
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("launch.log");
        let host = SystemHost::isolated(log.clone(), tmp.path());
        host.spawn(&Launch {
            repo: tmp.path().to_path_buf(),
            script: tmp.path().join("scripts/hootl.sh"),
            conditions: tmp.path().join("c.md"),
            base: "main".into(),
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let text = fs::read_to_string(&log).unwrap();
            if text.lines().count() >= 2 {
                break;
            }
            assert!(Instant::now() < deadline, "ログに理由が出なかった: {text}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn spawn_fails_when_the_repo_is_gone() {
        let tmp = tempfile::tempdir().unwrap();
        let host = SystemHost::isolated(tmp.path().join("launch.log"), tmp.path());
        let repo = tmp.path().join("gone");
        assert!(
            host.spawn(&Launch {
                repo: repo.clone(),
                script: repo.join("scripts/hootl.sh"),
                conditions: tmp.path().join("c.md"),
                base: "main".into(),
            })
            .is_err()
        );
    }

    #[test]
    fn memory_host_remembers_what_it_was_asked_to_spawn() {
        let host = MemoryHost::default();
        host.put("/s.json", "{}");
        host.touch("/r/scripts/hootl.sh");
        assert_eq!(host.read(Path::new("/s.json")).unwrap(), b"{}");
        assert!(host.is_file(Path::new("/s.json")));
        assert!(host.is_file(Path::new("/r/scripts/hootl.sh")));
        assert!(!host.is_file(Path::new("/r")));
        let launch = Launch {
            repo: "/r".into(),
            script: "/r/scripts/hootl.sh".into(),
            conditions: "/c.md".into(),
            base: "main".into(),
        };
        host.spawn(&launch).unwrap();
        host.fail_spawn(true);
        assert!(host.spawn(&launch).is_err());
        assert_eq!(host.spawned(), vec![launch]);
    }
}
