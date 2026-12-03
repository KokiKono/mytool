//! 条件書ごとの「起動済み」の印。最後に起動した時刻だけを覚え、mytool のデータの置き場の下の
//! `hootl/launches.json` に置く（ランチャーの使った記録 `launcher/usage.json` と同じ置き方）。

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// 条件書のパス → 最後に起動した時刻
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    launched: BTreeMap<PathBuf, SystemTime>,
}

impl Marks {
    /// `conditions` を `at` に起動したと覚える。前の時刻は上書きする
    pub fn record(&mut self, conditions: &Path, at: SystemTime) {
        self.launched.insert(conditions.to_path_buf(), at);
    }

    pub fn get(&self, conditions: &Path) -> Option<SystemTime> {
        self.launched.get(conditions).copied()
    }

    pub fn len(&self) -> usize {
        self.launched.len()
    }

    pub fn is_empty(&self) -> bool {
        self.launched.is_empty()
    }
}

/// 印の置き場。本物は [`FileLaunchStore`]、テストとデモでは [`MemoryLaunchStore`] に差し替える。
pub trait LaunchStore {
    /// 置き場がまだ無ければ空の印
    fn load(&self) -> io::Result<Marks>;
    fn save(&self, marks: &Marks) -> io::Result<()>;
}

/// ファイルの形を変えたら上げる
const FILE_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct MarksFile {
    version: u32,
    launches: Vec<Record>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    conditions: PathBuf,
    /// UNIX 時刻（秒）
    launched_at: u64,
}

impl Marks {
    fn to_file(&self) -> MarksFile {
        MarksFile {
            version: FILE_VERSION,
            launches: self
                .launched
                .iter()
                .map(|(conditions, at)| Record {
                    conditions: conditions.clone(),
                    launched_at: at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
                })
                .collect(),
        }
    }

    fn from_file(file: MarksFile) -> Self {
        Self {
            launched: file
                .launches
                .into_iter()
                .map(|r| {
                    (
                        r.conditions,
                        UNIX_EPOCH + Duration::from_secs(r.launched_at),
                    )
                })
                .collect(),
        }
    }
}

/// 印を JSON のファイルに置く。
pub struct FileLaunchStore {
    path: PathBuf,
}

impl FileLaunchStore {
    /// mytool のデータの置き場（`data_dir`）の下の `hootl/launches.json` に置く
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("hootl").join("launches.json"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl LaunchStore for FileLaunchStore {
    fn load(&self) -> io::Result<Marks> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Marks::default()),
            Err(e) => return Err(e),
        };
        let file: MarksFile = serde_json::from_slice(&bytes).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} を読めない: {e}", self.path.display()),
            )
        })?;
        if file.version != FILE_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{} の形（version {}）を知らない",
                    self.path.display(),
                    file.version
                ),
            ));
        }
        Ok(Marks::from_file(file))
    }

    /// 一時ファイルに書いてから置き換える。書いている途中で落ちても、前の印か新しい印のどちらかが残る
    fn save(&self, marks: &Marks) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(&marks.to_file()).map_err(io::Error::other)?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, &self.path)
    }
}

/// メモリの上の偽物。保存した印を覚え、次の `load` で返す
#[derive(Default)]
pub struct MemoryLaunchStore {
    marks: RefCell<Marks>,
    saves: Cell<usize>,
    fail_save: Cell<bool>,
}

impl MemoryLaunchStore {
    /// 前に保存した印がある状態で始める
    pub fn with(marks: Marks) -> Self {
        Self {
            marks: RefCell::new(marks),
            ..Self::default()
        }
    }

    pub fn saved(&self) -> Marks {
        self.marks.borrow().clone()
    }

    pub fn saves(&self) -> usize {
        self.saves.get()
    }

    /// 立てると、保存を失敗させる
    pub fn fail_save(&self, fail: bool) {
        self.fail_save.set(fail);
    }
}

impl LaunchStore for MemoryLaunchStore {
    fn load(&self) -> io::Result<Marks> {
        Ok(self.marks.borrow().clone())
    }

    fn save(&self, marks: &Marks) -> io::Result<()> {
        if self.fail_save.get() {
            return Err(io::Error::other("保存できない"));
        }
        *self.marks.borrow_mut() = marks.clone();
        self.saves.set(self.saves.get() + 1);
        Ok(())
    }
}

/// `Rc` に包んだ置き場も置き場として使えるようにする。テストで中身を見ながら [`crate::Runs`] に渡すために使う
impl<T: LaunchStore + ?Sized> LaunchStore for std::rc::Rc<T> {
    fn load(&self) -> io::Result<Marks> {
        (**self).load()
    }

    fn save(&self, marks: &Marks) -> io::Result<()> {
        (**self).save(marks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn keeps_the_last_launch_per_conditions() {
        let mut marks = Marks::default();
        let a = Path::new("/r/a.md");
        marks.record(a, at(10));
        marks.record(a, at(20));
        marks.record(Path::new("/r/b.md"), at(15));
        assert_eq!(marks.get(a), Some(at(20)));
        assert_eq!(marks.get(Path::new("/r/c.md")), None);
        assert_eq!(marks.len(), 2);
    }

    #[test]
    fn the_file_store_survives_a_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let store = FileLaunchStore::new(tmp.path());
        assert_eq!(store.path(), tmp.path().join("hootl").join("launches.json"));
        // まだ置き場が無ければ空
        assert_eq!(store.load().unwrap(), Marks::default());

        let mut marks = Marks::default();
        marks.record(Path::new("/r/条件書 a.md"), at(1_796_212_800));
        store.save(&marks).unwrap();

        // 別に作った置き場（アプリを起動し直したのと同じ）から読める
        let again = FileLaunchStore::new(tmp.path());
        assert_eq!(again.load().unwrap(), marks);
        assert!(!tmp.path().join("hootl/launches.json.tmp").exists());
    }

    #[test]
    fn a_broken_or_unknown_file_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let store = FileLaunchStore::new(tmp.path());
        fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        fs::write(store.path(), "{").unwrap();
        assert_eq!(store.load().unwrap_err().kind(), io::ErrorKind::InvalidData);
        fs::write(store.path(), r#"{ "version": 99, "launches": [] }"#).unwrap();
        let e = store.load().unwrap_err();
        assert!(e.to_string().contains("version 99"), "{e}");
    }
}
