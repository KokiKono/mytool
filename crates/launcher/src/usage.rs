//! ランチャーから開いたアプリの、開いた回数と最後に開いた時刻の記録と、そこから出す「よく使う度合い」。
//!
//! - 度合いは、開くたびに 1 を足し、[`HALF_LIFE`] ごとに半分に減らした値にする。
//!   よく開くアプリほど大きく、しばらく開いていないアプリほど小さくなる（例: 14 日前に 4 回開いたアプリは 2、昨日 1 回開いたアプリは約 0.95）
//! - 記録はアプリの置き場所（`.app` のパス）ごとに持つ。表示名は言語の設定で変わるが、パスは変わらないため
//! - 保存は [`UsageStore`] の向こうに置く。本物は [`FileUsageStore`]（JSON のファイル）、テストでは偽物か一時フォルダを使う

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// 度合いが半分になるまでの時間。
pub const HALF_LIFE: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// これより小さい度合いは「使っていない」とみなす。1 回だけ開いて、約 60 日（半減を 4.3 回）たつとこれを下回る
pub const MIN_SCORE: f64 = 0.05;

/// アプリ 1 つの記録。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// ランチャーから開いた回数
    pub count: u32,
    /// 最後に開いた時刻（1970-01-01 UTC からの秒）
    pub last_opened: u64,
    /// 最後に開いた時点での度合い。今の度合いは、ここから [`HALF_LIFE`] で減らして出す
    pub weight: f64,
}

impl Record {
    /// `now` での度合い。`now` が最後に開いた時刻より前（時計を戻した）なら、減らさない
    pub fn score(&self, now: SystemTime) -> f64 {
        let age = secs(now).saturating_sub(self.last_opened) as f64;
        let weight = if self.weight.is_finite() && self.weight > 0. {
            self.weight
        } else {
            // 手で書き換えたなどで度合いがおかしいときは、回数をそのまま使う
            f64::from(self.count)
        };
        weight * 0.5_f64.powf(age / HALF_LIFE.as_secs_f64())
    }
}

/// 全部のアプリの記録。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    records: HashMap<PathBuf, Record>,
}

impl Usage {
    /// `path` のアプリを `now` に開いたことを記録する
    pub fn record_open(&mut self, path: &Path, now: SystemTime) {
        let score = self.score(path, now);
        let record = self.records.entry(path.to_path_buf()).or_insert(Record {
            count: 0,
            last_opened: 0,
            weight: 0.,
        });
        record.count = record.count.saturating_add(1);
        record.last_opened = secs(now);
        record.weight = score + 1.;
    }

    pub fn get(&self, path: &Path) -> Option<&Record> {
        self.records.get(path)
    }

    /// `path` のアプリの `now` での度合い。記録が無ければ 0
    pub fn score(&self, path: &Path, now: SystemTime) -> f64 {
        self.records.get(path).map_or(0., |r| r.score(now))
    }

    /// 並べるときに使う度合い。[`MIN_SCORE`] より小さいものは 0 にそろえる。
    /// 浮動小数では並べられないので、1000 倍して整数にする
    pub fn rank_score(&self, path: &Path, now: SystemTime) -> u64 {
        let score = self.score(path, now);
        if score < MIN_SCORE {
            0
        } else {
            (score * 1000.).round() as u64
        }
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    fn to_file(&self) -> UsageFile {
        let mut apps: Vec<AppRecord> = self
            .records
            .iter()
            .map(|(path, record)| AppRecord {
                path: path.clone(),
                record: record.clone(),
            })
            .collect();
        // ファイルの中身が保存のたびに入れ替わらないよう、パスの順にする
        apps.sort_by(|a, b| a.path.cmp(&b.path));
        UsageFile {
            version: FILE_VERSION,
            apps,
        }
    }

    fn from_file(file: UsageFile) -> Self {
        Self {
            records: file.apps.into_iter().map(|a| (a.path, a.record)).collect(),
        }
    }
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// 記録の置き場。本物は [`FileUsageStore`]、テストでは偽物に差し替える。
pub trait UsageStore {
    /// 記録を読む。まだ何も記録していなければ空の記録を返す。読めない・壊れているときはエラー
    fn load(&self) -> io::Result<Usage>;
    fn save(&self, usage: &Usage) -> io::Result<()>;
}

/// 記録を読む。読めない・壊れているときは、知らせを `report` に渡して空の記録から始める。
/// 次にアプリを開いたときの保存で、壊れたファイルは新しい記録で置き換わる
pub fn load_or_fresh(store: &dyn UsageStore, report: impl FnOnce(io::Error)) -> Usage {
    store.load().unwrap_or_else(|e| {
        report(e);
        Usage::default()
    })
}

/// 記録をメモリにだけ置く。デモ（利用者の記録に作り物を混ぜない）とテストで使う
#[derive(Default)]
pub struct MemoryUsageStore {
    usage: std::cell::RefCell<Usage>,
    saves: std::cell::Cell<usize>,
}

impl MemoryUsageStore {
    pub fn new(usage: Usage) -> Self {
        Self {
            usage: usage.into(),
            saves: 0.into(),
        }
    }

    /// 最後に保存された記録
    pub fn saved(&self) -> Usage {
        self.usage.borrow().clone()
    }

    /// 保存された回数
    pub fn saves(&self) -> usize {
        self.saves.get()
    }
}

impl UsageStore for MemoryUsageStore {
    fn load(&self) -> io::Result<Usage> {
        Ok(self.saved())
    }

    fn save(&self, usage: &Usage) -> io::Result<()> {
        *self.usage.borrow_mut() = usage.clone();
        self.saves.set(self.saves.get() + 1);
        Ok(())
    }
}

/// ファイルの形が変わったときに見分けるための番号
const FILE_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct UsageFile {
    version: u32,
    apps: Vec<AppRecord>,
}

#[derive(Serialize, Deserialize)]
struct AppRecord {
    path: PathBuf,
    #[serde(flatten)]
    record: Record,
}

/// 記録を JSON のファイルに置く。
pub struct FileUsageStore {
    path: PathBuf,
}

impl FileUsageStore {
    /// mytool のデータの置き場（`data_dir`）の下の `launcher/usage.json` に置く
    pub fn new(data_dir: &Path) -> Self {
        Self::at(data_dir.join("launcher").join("usage.json"))
    }

    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl UsageStore for FileUsageStore {
    fn load(&self) -> io::Result<Usage> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Usage::default()),
            Err(e) => return Err(e),
        };
        let file: UsageFile = serde_json::from_slice(&bytes).map_err(|e| {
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
        Ok(Usage::from_file(file))
    }

    /// 一時ファイルに書いてから置き換える。書いている途中で落ちても、前の記録か新しい記録のどちらかが残る
    fn save(&self, usage: &Usage) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(&usage.to_file()).map_err(io::Error::other)?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60;

    /// 基準の時刻から `days` 日後
    fn day(days: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000 + days * DAY)
    }

    fn app(name: &str) -> PathBuf {
        PathBuf::from(format!("/Apps/{name}.app"))
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn counts_opens_and_remembers_the_last_time() {
        let mut usage = Usage::default();
        usage.record_open(&app("Notes"), day(0));
        usage.record_open(&app("Notes"), day(3));
        let r = usage.get(&app("Notes")).unwrap();
        assert_eq!(r.count, 2);
        assert_eq!(r.last_opened, secs(day(3)));
        assert!(usage.get(&app("Mail")).is_none());
        assert_eq!(usage.score(&app("Mail"), day(3)), 0.);
    }

    #[test]
    fn score_halves_every_half_life() {
        // 0 日目に 1 回開いた。開いた直後は 1、14 日後は 0.5、28 日後は 0.25
        let mut usage = Usage::default();
        usage.record_open(&app("Notes"), day(0));
        assert!(close(usage.score(&app("Notes"), day(0)), 1.));
        assert!(close(usage.score(&app("Notes"), day(14)), 0.5));
        assert!(close(usage.score(&app("Notes"), day(28)), 0.25));
    }

    #[test]
    fn each_open_adds_one_and_older_opens_count_less() {
        // 0 日目と 14 日目に開いた。14 日目の時点で、0 日目の 1 回は 0.5 に減っているので 1.5
        let mut usage = Usage::default();
        usage.record_open(&app("Notes"), day(0));
        usage.record_open(&app("Notes"), day(14));
        assert!(close(usage.score(&app("Notes"), day(14)), 1.5));
        assert!(close(usage.get(&app("Notes")).unwrap().weight, 1.5));
    }

    #[test]
    fn often_beats_once_and_recent_beats_old() {
        // 28 日目の時点で比べる
        // - Mail: 今日 1 回 → 1
        // - Notes: 今日 3 回 → 3（よく開くほうが上）
        // - Maps: 28 日前に 3 回 → 3 × 0.25 = 0.75（同じ回数でも古いほうが下）
        let mut usage = Usage::default();
        usage.record_open(&app("Mail"), day(28));
        for _ in 0..3 {
            usage.record_open(&app("Notes"), day(28));
            usage.record_open(&app("Maps"), day(0));
        }
        let now = day(28);
        let score = |name| usage.score(&app(name), now);
        assert!(close(score("Notes"), 3.));
        assert!(close(score("Mail"), 1.));
        assert!(close(score("Maps"), 0.75));
    }

    #[test]
    fn rank_score_ignores_records_that_have_faded() {
        // 1 回だけ開いて 61 日たつと 1 × 0.5^(61/14) ≈ 0.049 で、MIN_SCORE（0.05）を下回る
        let mut usage = Usage::default();
        usage.record_open(&app("Notes"), day(0));
        assert_eq!(usage.rank_score(&app("Notes"), day(0)), 1000);
        assert!(usage.rank_score(&app("Notes"), day(59)) > 0);
        assert_eq!(usage.rank_score(&app("Notes"), day(61)), 0);
    }

    #[test]
    fn clock_going_back_does_not_inflate_the_score() {
        let mut usage = Usage::default();
        usage.record_open(&app("Notes"), day(10));
        assert!(close(usage.score(&app("Notes"), day(3)), 1.));
    }

    #[test]
    fn falls_back_to_the_count_when_the_weight_is_broken() {
        let r = Record {
            count: 4,
            last_opened: secs(day(0)),
            weight: f64::NAN,
        };
        assert!(close(r.score(day(14)), 2.));
    }

    #[test]
    fn file_store_round_trips_and_starts_empty_without_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileUsageStore::new(dir.path());
        assert_eq!(store.path(), dir.path().join("launcher").join("usage.json"));
        assert!(store.load().unwrap().is_empty());

        let mut usage = Usage::default();
        usage.record_open(&app("Notes"), day(0));
        usage.record_open(&app("Notes"), day(1));
        usage.record_open(&app("計算機"), day(2));
        store.save(&usage).unwrap();

        // 別の FileUsageStore（アプリを終えて起動し直した）から読んでも同じ
        let again = FileUsageStore::new(dir.path()).load().unwrap();
        assert_eq!(again, usage);
        assert!(!store.path().with_extension("json.tmp").exists());
    }

    #[test]
    fn broken_file_is_an_error_and_load_or_fresh_starts_over() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileUsageStore::new(dir.path());
        fs::create_dir_all(store.path().parent().unwrap()).unwrap();

        for broken in [
            &b"{ not json"[..],
            &b"\xff\xfe\x00"[..],
            &br#"{"version":1,"apps":[{"path":"/Apps/Notes.app","count":"many"}]}"#[..],
            &br#"{"version":99,"apps":[]}"#[..],
        ] {
            fs::write(store.path(), broken).unwrap();
            let err = store.load().unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);

            let mut reported = None;
            let mut usage = load_or_fresh(&store, |e| reported = Some(e));
            assert!(usage.is_empty());
            assert!(reported.is_some());

            // 開いたアプリを保存すると、壊れたファイルが新しい記録で置き換わる
            usage.record_open(&app("Notes"), day(0));
            store.save(&usage).unwrap();
            assert_eq!(store.load().unwrap(), usage);
        }
    }
}
