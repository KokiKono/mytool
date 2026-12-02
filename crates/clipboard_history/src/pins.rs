//! ピン留めした文字列と、その置き場。
//!
//! - ピン留めは、ピン留めした順（古いものが上）に並べる。件数の上限は無い
//! - 置き場は [`PinStore`] の向こうに置く。本物は [`FilePinStore`]（JSON のファイル）、テストとデモでは [`MemoryPinStore`] か一時フォルダを使う
//! - ピン留めしていない履歴は保存しない。保存するのはピン留めだけ

use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// ピン留めした文字列 1 つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub text: String,
    /// ピン留めした時刻
    pub pinned_at: SystemTime,
    /// 最後にコピーした（またはクリップボードへ戻した）時刻。ピン留めを外したとき、履歴のどこへ戻すかに使う
    pub copied_at: SystemTime,
}

/// ピン留めの置き場。本物は [`FilePinStore`]、テストとデモでは [`MemoryPinStore`]。
pub trait PinStore {
    /// ピン留めを読む。まだ何も保存していなければ空を返す。読めない・壊れているときはエラー
    fn load(&self) -> io::Result<Vec<Pin>>;
    fn save(&self, pins: &[Pin]) -> io::Result<()>;
}

/// ピン留めをメモリにだけ置く。デモ（利用者のピン留めに作り物を混ぜない）とテストで使う。
#[derive(Debug, Default)]
pub struct MemoryPinStore {
    pins: RefCell<Vec<Pin>>,
    saves: Cell<usize>,
}

impl MemoryPinStore {
    pub fn new(pins: Vec<Pin>) -> Self {
        Self {
            pins: pins.into(),
            saves: 0.into(),
        }
    }

    /// 最後に保存されたピン留め
    pub fn saved(&self) -> Vec<Pin> {
        self.pins.borrow().clone()
    }

    /// 保存された回数
    pub fn saves(&self) -> usize {
        self.saves.get()
    }
}

impl PinStore for MemoryPinStore {
    fn load(&self) -> io::Result<Vec<Pin>> {
        Ok(self.saved())
    }

    fn save(&self, pins: &[Pin]) -> io::Result<()> {
        *self.pins.borrow_mut() = pins.to_vec();
        self.saves.set(self.saves.get() + 1);
        Ok(())
    }
}

/// ファイルの形が変わったときに見分けるための番号
const FILE_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct PinsFile {
    version: u32,
    pins: Vec<PinRecord>,
}

#[derive(Serialize, Deserialize)]
struct PinRecord {
    text: String,
    /// 1970-01-01 UTC からの秒
    pinned_at: u64,
    copied_at: u64,
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn time(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

/// ピン留めを JSON のファイルに置く。
pub struct FilePinStore {
    path: PathBuf,
}

impl FilePinStore {
    /// mytool のデータの置き場（`data_dir`）の下の `clipboard/pins.json` に置く
    pub fn new(data_dir: &Path) -> Self {
        Self::at(data_dir.join("clipboard").join("pins.json"))
    }

    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 壊れていて読めなかったファイルを、上書きする前に退避する先。前に退避したものを上書きしないよう、
    /// まだ無い名前（`pins.json.broken`、`pins.json.broken-2`、…）を選ぶ
    pub fn broken_path(&self) -> PathBuf {
        let first = self.path.with_extension("json.broken");
        if !first.exists() {
            return first;
        }
        (2..)
            .map(|n| self.path.with_extension(format!("json.broken-{n}")))
            .find(|p| !p.exists())
            .expect("空いている名前は必ず見つかる")
    }

    fn read(&self) -> io::Result<Option<Vec<Pin>>> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let file: PinsFile = serde_json::from_slice(&bytes).map_err(|e| {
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
        Ok(Some(
            file.pins
                .into_iter()
                .map(|p| Pin {
                    text: p.text,
                    pinned_at: time(p.pinned_at),
                    copied_at: time(p.copied_at),
                })
                .collect(),
        ))
    }
}

impl PinStore for FilePinStore {
    fn load(&self) -> io::Result<Vec<Pin>> {
        Ok(self.read()?.unwrap_or_default())
    }

    /// 一時ファイルに書いてから置き換える。書いている途中で落ちても、前のピン留めか新しいピン留めのどちらかが残る。
    /// 今のファイルが中身として読めない（壊れている・知らない形）ときは、上書きで失わないよう
    /// [`FilePinStore::broken_path`] へ退避してから書く
    fn save(&self, pins: &[Pin]) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        if let Err(e) = self.read()
            && e.kind() == io::ErrorKind::InvalidData
        {
            fs::rename(&self.path, self.broken_path())?;
        }
        let file = PinsFile {
            version: FILE_VERSION,
            pins: pins
                .iter()
                .map(|p| PinRecord {
                    text: p.text.clone(),
                    pinned_at: secs(p.pinned_at),
                    copied_at: secs(p.copied_at),
                })
                .collect(),
        };
        let json = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs)
    }

    fn pin(text: &str, at: u64) -> Pin {
        Pin {
            text: text.into(),
            pinned_at: t(at),
            copied_at: t(at),
        }
    }

    #[test]
    fn a_missing_file_is_no_pins() {
        let dir = tempfile::tempdir().unwrap();
        let store = FilePinStore::new(dir.path());
        assert_eq!(store.load().unwrap(), []);
    }

    #[test]
    fn saved_pins_come_back_in_the_same_order_from_a_new_store() {
        // アプリを終了して起動し直したのと同じく、別の FilePinStore で読む
        let dir = tempfile::tempdir().unwrap();
        let pins = vec![pin("定型文 1", 0), pin("複数行の\n定型文", 60)];
        FilePinStore::new(dir.path()).save(&pins).unwrap();

        let reopened = FilePinStore::new(dir.path());
        assert_eq!(reopened.load().unwrap(), pins);
        assert_eq!(
            reopened.path(),
            dir.path().join("clipboard").join("pins.json")
        );
    }

    #[test]
    fn a_broken_file_is_an_error_and_is_kept_aside_before_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let store = FilePinStore::new(dir.path());
        fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        fs::write(store.path(), "{ 途中で切れた").unwrap();

        let err = store.load().unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        store.save(&[pin("新しいピン留め", 0)]).unwrap();
        assert_eq!(store.load().unwrap(), [pin("新しいピン留め", 0)]);
        // 壊れていた中身は失わずに残っている
        let first = store.path().with_extension("json.broken");
        assert_eq!(fs::read_to_string(&first).unwrap(), "{ 途中で切れた");

        // もう一度壊れても、前に退避したものを上書きせず、別の名前で退避する
        fs::write(store.path(), "2 回目の壊れた中身").unwrap();
        store.save(&[pin("新しいピン留め", 0)]).unwrap();
        assert_eq!(fs::read_to_string(&first).unwrap(), "{ 途中で切れた");
        assert_eq!(
            fs::read_to_string(store.path().with_extension("json.broken-2")).unwrap(),
            "2 回目の壊れた中身"
        );
    }

    #[test]
    fn an_unknown_version_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = FilePinStore::new(dir.path());
        fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        fs::write(store.path(), r#"{"version": 99, "pins": []}"#).unwrap();

        assert_eq!(store.load().unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn memory_store_counts_saves() {
        let store = MemoryPinStore::default();
        store.save(&[pin("a", 0)]).unwrap();
        assert_eq!(store.saves(), 1);
        assert_eq!(store.load().unwrap(), [pin("a", 0)]);
    }
}
