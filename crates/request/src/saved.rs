//! 保存した条件書の一覧。要望入力画面の「保存した条件書」（⌘O）で、新しい順に題と保存した日時を並べる。
//!
//! 題はファイルの 1 行目の「# 」の後ろ、保存した日時はファイル名（`conditions-20261202-031500Z.md`、UTC）から取る。
//! ファイル名が読めない（手で名前を変えた・別の道具が置いた）ときは、ファイルの更新日時で代える。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::store::{RequestStore, civil_from_days};
use crate::trash::Trash;

/// 一覧の 1 行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedDoc {
    pub path: PathBuf,
    /// 1 行目の「# 」の後ろ。題が無いファイルは `None`
    pub title: Option<String>,
    pub saved_at: SystemTime,
}

impl SavedDoc {
    /// 一覧に出す題。「今回の条件:」の前置きを省いたもの。題が無い・省くと空になるときは `None`
    pub fn list_title(&self) -> Option<&str> {
        list_title(self.title.as_deref()?)
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// 保存した条件書の置き場。本物は [`RequestStore`]、テストとデモでは偽物に差し替える。
/// 読むのは利用者が一覧を開いたときと行を選んだときだけで、条件書は小さいので UI のスレッドから呼ぶ。
pub trait Library {
    /// 保存した条件書を新しい順に返す。置き場がまだ無ければ空
    fn list(&self) -> io::Result<Vec<SavedDoc>>;
    /// 条件書の中身
    fn read(&self, path: &Path) -> io::Result<String>;
}

impl Library for RequestStore {
    fn list(&self) -> io::Result<Vec<SavedDoc>> {
        let entries = match fs::read_dir(self.dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut docs = Vec::new();
        // 1 つの項目が読めなくても、ほかの条件書は一覧に出す
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "md") || !path.is_file() {
                continue;
            }
            // 読めないファイルも一覧には出し、選んだときに読めない理由を出す
            let title = self.read(&path).ok().and_then(|text| title_of(&text));
            let name = entry.file_name().to_string_lossy().into_owned();
            let saved_at = match time_from_file_name(&name) {
                Some((at, _)) => at,
                None => entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(UNIX_EPOCH),
            };
            docs.push(SavedDoc {
                path,
                title,
                saved_at,
            });
        }
        sort_newest_first(&mut docs);
        Ok(docs)
    }

    fn read(&self, path: &Path) -> io::Result<String> {
        // 別の道具で書いた文字コードのファイルでも、読める部分は見せる
        Ok(String::from_utf8_lossy(&fs::read(path)?).into_owned())
    }
}

/// 新しい順に並べる。同じ秒に保存したもの（`-2.md` が付く）は、後から保存したほうを上にする
pub fn sort_newest_first(docs: &mut [SavedDoc]) {
    let key = |doc: &SavedDoc| {
        let name = doc.file_name();
        let seq = time_from_file_name(&name).map_or(0, |(_, n)| n);
        (doc.saved_at, seq, name)
    };
    docs.sort_by_key(|doc| std::cmp::Reverse(key(doc)));
}

/// 条件書の題。1 行目（先頭の空行は飛ばす）が「# 」で始まるときの、その後ろ。
/// 「## 」のような下の見出しや本文から始まるファイルは、題が無いとみなす
pub fn title_of(markdown: &str) -> Option<String> {
    let first = markdown
        .trim_start_matches('\u{feff}')
        .lines()
        .find(|line| !line.trim().is_empty())?;
    let title = first.trim_end().strip_prefix("# ")?.trim();
    (!title.is_empty()).then(|| title.to_string())
}

/// 一覧で省く題の前置き。条件書はどれも「# 今回の条件: …」で始まり、一覧で同じ語が並ぶと見分けにくい。
/// 手で書くと全角のコロンになることがあるので、両方を省く
const TITLE_PREFIXES: [&str; 2] = ["今回の条件:", "今回の条件："];

/// 一覧に出す題。`title` が [`TITLE_PREFIXES`] で始まるときはそれを省き、ほかはそのまま返す。
/// 省くと空になる（「# 今回の条件:」だけの）題は `None` にし、一覧ではファイル名で見分けてもらう
pub fn list_title(title: &str) -> Option<&str> {
    let body = TITLE_PREFIXES
        .iter()
        .find_map(|prefix| title.strip_prefix(prefix))
        .map_or(title, str::trim);
    (!body.is_empty()).then_some(body)
}

/// `conditions-20261202-031500Z.md`・`conditions-20261202-031500Z-2.md` から、保存した時刻（UTC）と
/// 同じ秒の何番目か（付いていなければ 1）を読む。形が違う・ありえない日時なら `None`
pub fn time_from_file_name(name: &str) -> Option<(SystemTime, u32)> {
    let stem = name.strip_prefix("conditions-")?.strip_suffix(".md")?;
    let (stamp, seq) = match stem.split_once("Z-") {
        Some((stamp, seq)) => (stamp, seq.parse::<u32>().ok().filter(|&n| n >= 2)?),
        None => (stem.strip_suffix('Z')?, 1),
    };
    let (date, time) = stamp.split_once('-')?;
    if date.len() != 8
        || time.len() != 6
        || !(date.bytes().chain(time.bytes())).all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let num = |s: &str| s.parse::<u32>().ok();
    let (y, m, d) = (num(&date[..4])?, num(&date[4..6])?, num(&date[6..])?);
    let (h, min, s) = (num(&time[..2])?, num(&time[2..4])?, num(&time[4..])?);
    if h > 23 || min > 59 || s > 59 || !(1..=12).contains(&m) || d == 0 {
        return None;
    }
    let days = days_from_civil(i64::from(y), m, d);
    // 2 月 30 日のような日は、日数に直して戻すと別の日になる
    if civil_from_days(days) != (i64::from(y), m, d) || days < 0 {
        return None;
    }
    let secs = days as u64 * 86_400 + u64::from(h * 3600 + min * 60 + s);
    Some((UNIX_EPOCH + Duration::from_secs(secs), seq))
}

/// 年月日を 1970-01-01 からの日数にする（Howard Hinnant の days_from_civil）。
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 保存した日時を、一覧に出す短い表記にする。日の区切りは利用者の地域の時刻（UTC との差 `offset` 秒）で数える。
///
/// - 今日・昨日: 「今日 14:05」「昨日 9:30」（何をしたかを時刻で思い出せるよう、時刻まで出す）
/// - 2〜6 日前: 「3 日前」
/// - それより前: 同じ年なら「11 月 3 日」、違う年なら「2025 年 11 月 3 日」
/// - 時計がずれて未来になるとき: 今日のうちなら「今日 HH:MM」、それより先は日付
pub fn saved_label(at: SystemTime, now: SystemTime, offset: i64) -> String {
    let local = |t: SystemTime| -> i64 {
        let secs = match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        };
        secs + offset
    };
    let (at, now) = (local(at), local(now));
    let (day, today) = (at.div_euclid(86_400), now.div_euclid(86_400));
    let clock = || {
        let rem = at.rem_euclid(86_400);
        format!("{}:{:02}", rem / 3600, rem % 3600 / 60)
    };
    match today - day {
        0 => format!("今日 {}", clock()),
        1 => format!("昨日 {}", clock()),
        2..=6 => format!("{} 日前", today - day),
        _ => {
            let (y, m, d) = civil_from_days(day);
            let (this_year, _, _) = civil_from_days(today);
            if y == this_year {
                format!("{m} 月 {d} 日")
            } else {
                format!("{y} 年 {m} 月 {d} 日")
            }
        }
    }
}

/// 何かをした時刻を、いつだったかと時刻が両方分かる短い表記にする。「起動済み」の印のように、
/// 数日前でも時刻まで知りたいもの向け。日の区切りは [`saved_label`] と同じく地域の時刻で数える。
///
/// - 今日・昨日: 「今日 14:05」「昨日 9:30」
/// - それより前（未来も）: 同じ年なら「11 月 3 日 14:05」、違う年なら「2025 年 11 月 3 日 14:05」
pub fn moment_label(at: SystemTime, now: SystemTime, offset: i64) -> String {
    let local = |t: SystemTime| -> i64 {
        let secs = match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        };
        secs + offset
    };
    let (at, now) = (local(at), local(now));
    let (day, today) = (at.div_euclid(86_400), now.div_euclid(86_400));
    let rem = at.rem_euclid(86_400);
    let clock = format!("{}:{:02}", rem / 3600, rem % 3600 / 60);
    match today - day {
        0 => format!("今日 {clock}"),
        1 => format!("昨日 {clock}"),
        _ => {
            let (y, m, d) = civil_from_days(day);
            let (this_year, _, _) = civil_from_days(today);
            if y == this_year {
                format!("{m} 月 {d} 日 {clock}")
            } else {
                format!("{y} 年 {m} 月 {d} 日 {clock}")
            }
        }
    }
}

/// `at` の時点の、利用者の地域の時刻と UTC との差（秒）。夏時間のある地域でも、その日の差を返す
pub fn local_offset(at: SystemTime) -> i64 {
    let secs = at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as libc::time_t;
    // SAFETY: localtime_r は渡した tm にだけ書き、静的な領域を使わない。tm はすべて 0 で始めてよい C の構造体
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&secs, &mut tm).is_null() {
            0
        } else {
            tm.tm_gmtoff as i64
        }
    }
}

/// 一覧で選んでいる行。GPUI に依存しない部分として、選択の動きと、ゴミ箱へ移す・戻す動きを持つ。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Browser {
    docs: Vec<SavedDoc>,
    selected: usize,
    /// 直前にゴミ箱へ移した 1 件。⌘Z で戻せるのはこれだけ
    removed: Option<Removed>,
}

/// ゴミ箱へ移した条件書と、戻すのに要る場所。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Removed {
    doc: SavedDoc,
    /// 一覧の何行目にあったか。戻すときに同じ行へ入れる
    index: usize,
    /// ゴミ箱の中での場所。同じ名前が既にあると OS が名前を変えるので、元の名前とは限らない
    trashed: PathBuf,
}

impl Browser {
    /// 一番新しい条件書を選んだ状態で始める
    pub fn new(docs: Vec<SavedDoc>) -> Self {
        Self {
            docs,
            selected: 0,
            removed: None,
        }
    }

    pub fn docs(&self) -> &[SavedDoc] {
        &self.docs
    }

    pub fn selected_index(&self) -> Option<usize> {
        (!self.docs.is_empty()).then_some(self.selected)
    }

    pub fn selected(&self) -> Option<&SavedDoc> {
        self.docs.get(self.selected)
    }

    /// `ix` 番目を選ぶ。範囲の外なら何もしない。選びが変わったら真
    pub fn select(&mut self, ix: usize) -> bool {
        if ix >= self.docs.len() || ix == self.selected {
            return false;
        }
        self.selected = ix;
        true
    }

    /// 1 つ下（古いほう）。一番下では止まる
    pub fn select_next(&mut self) -> bool {
        self.select(self.selected + 1)
    }

    /// 1 つ上（新しいほう）。一番上では止まる
    pub fn select_previous(&mut self) -> bool {
        match self.selected.checked_sub(1) {
            Some(ix) => self.select(ix),
            None => false,
        }
    }

    /// 選んでいる条件書をゴミ箱へ移し、一覧から外す。選択は同じ位置の次の行へ移り、最後の行を消したときは 1 つ上へ移る。
    /// 移したものは [`Browser::undo_remove`] で戻せるよう覚え、その前に覚えていたものは忘れる（戻せるのは直前の 1 件だけ）。
    /// 何も選んでいなければ何もせず偽。ゴミ箱へ移せなかったときは、一覧も覚えていたものもそのままにして失敗を返す
    pub fn trash_selected(&mut self, trash: &dyn Trash) -> io::Result<bool> {
        let Some(doc) = self.docs.get(self.selected) else {
            return Ok(false);
        };
        let trashed = trash.trash(&doc.path)?;
        let index = self.selected;
        let doc = self.docs.remove(index);
        self.selected = index.min(self.docs.len().saturating_sub(1));
        self.removed = Some(Removed {
            doc,
            index,
            trashed,
        });
        Ok(true)
    }

    /// 直前にゴミ箱へ移した条件書。戻せるあいだだけ返す
    pub fn removed(&self) -> Option<&SavedDoc> {
        self.removed.as_ref().map(|r| &r.doc)
    }

    /// 直前にゴミ箱へ移したものを忘れ、もう戻せないようにする。ファイルはゴミ箱に残る
    pub fn forget_removed(&mut self) -> bool {
        self.removed.take().is_some()
    }

    /// 直前にゴミ箱へ移した条件書を元の場所へ戻し、一覧の元の行に入れて選ぶ。戻すものが無ければ偽。
    /// 戻せなかったとき（ゴミ箱を空にした・同じ名前のファイルが置かれた）も、もう一度試しても戻せないので忘れる
    pub fn undo_remove(&mut self, trash: &dyn Trash) -> io::Result<bool> {
        let Some(removed) = self.removed.take() else {
            return Ok(false);
        };
        trash.restore(&removed.trashed, &removed.doc.path)?;
        let index = removed.index.min(self.docs.len());
        self.docs.insert(index, removed.doc);
        self.selected = index;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-02 05:05:00 UTC（日本時間では 14:05）
    const NOW: u64 = 1_796_187_900;
    const JST: i64 = 9 * 3600;

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn write(dir: &Path, name: &str, text: &[u8]) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(name), text).unwrap();
    }

    #[test]
    fn the_moment_label_always_has_the_clock() {
        // NOW は日本時間で 2026-12-02 14:05
        assert_eq!(moment_label(at(NOW - 60), at(NOW), JST), "今日 14:04");
        // 日本時間の 0:00 を越えた直前は昨日
        assert_eq!(
            moment_label(at(NOW - 14 * 3600 - 6 * 60), at(NOW), JST),
            "昨日 23:59"
        );
        assert_eq!(
            moment_label(at(NOW - 3 * 86_400), at(NOW), JST),
            "11 月 29 日 14:05"
        );
        assert_eq!(
            moment_label(at(NOW - 365 * 86_400), at(NOW), JST),
            "2025 年 12 月 2 日 14:05"
        );
        // 時計がずれて未来になっても、日付と時刻を出す
        assert_eq!(
            moment_label(at(NOW + 2 * 86_400), at(NOW), JST),
            "12 月 4 日 14:05"
        );
    }

    #[test]
    fn the_title_is_after_the_hash_on_the_first_line() {
        assert_eq!(
            title_of("# 今回の条件: クリップボードの履歴\n\n## ゴール\n").as_deref(),
            Some("今回の条件: クリップボードの履歴")
        );
        assert_eq!(
            title_of("# Plain title  \r\nbody").as_deref(),
            Some("Plain title")
        );
        // 先頭の空行と BOM は飛ばす
        assert_eq!(title_of("\u{feff}\n\n# 題\n").as_deref(), Some("題"));
    }

    #[test]
    fn the_list_title_drops_the_conditions_prefix() {
        // 半角・全角のコロン。後ろの空白も省く
        assert_eq!(
            list_title("今回の条件: クリップボードの履歴"),
            Some("クリップボードの履歴")
        );
        assert_eq!(list_title("今回の条件：画像の履歴"), Some("画像の履歴"));
        assert_eq!(list_title("今回の条件:空白なし"), Some("空白なし"));
        // 前置きで始まらない題はそのまま。途中にある「今回の条件:」も残す
        assert_eq!(list_title("古い条件書"), Some("古い条件書"));
        assert_eq!(
            list_title("メモ 今回の条件: 途中"),
            Some("メモ 今回の条件: 途中")
        );
        // コロンの無い「今回の条件」は前置きとみなさない
        assert_eq!(list_title("今回の条件 まとめ"), Some("今回の条件 まとめ"));
    }

    #[test]
    fn a_title_that_is_only_the_prefix_has_no_list_title() {
        assert_eq!(list_title("今回の条件:"), None);
        assert_eq!(list_title("今回の条件：  "), None);
        // 1 行目から取った題で確かめる
        let doc = |text: &str| SavedDoc {
            path: PathBuf::from("conditions-20261201-000000Z.md"),
            title: title_of(text),
            saved_at: UNIX_EPOCH,
        };
        assert_eq!(doc("# 今回の条件:\n").list_title(), None);
        assert_eq!(doc("# 今回の条件: 題\n").list_title(), Some("題"));
        assert_eq!(doc("# 別の題\n").list_title(), Some("別の題"));
        assert_eq!(doc("本文だけ\n").list_title(), None);
    }

    #[test]
    fn a_file_without_a_title_has_none() {
        assert_eq!(title_of(""), None);
        assert_eq!(title_of("\n  \n"), None);
        // 1 行目が本文
        assert_eq!(title_of("メモだけ\n# 後ろの見出し\n"), None);
        // 下の見出しから始まる
        assert_eq!(title_of("## ゴール\n"), None);
        // 「#」の後ろに空白が無い・中身が無い
        assert_eq!(title_of("#題\n"), None);
        assert_eq!(title_of("#   \n"), None);
    }

    #[test]
    fn reads_the_time_from_the_file_name() {
        // 2026-11-06 07:45:30 UTC
        assert_eq!(
            time_from_file_name("conditions-20261106-074530Z.md"),
            Some((at(1_793_951_130), 1))
        );
        assert_eq!(
            time_from_file_name("conditions-20261106-074530Z-3.md"),
            Some((at(1_793_951_130), 3))
        );
        // うるう日
        assert_eq!(
            time_from_file_name("conditions-20240229-000000Z.md"),
            Some((at(1_709_164_800), 1))
        );
    }

    #[test]
    fn a_broken_file_name_has_no_time() {
        for name in [
            "メモ.md",
            "conditions-.md",
            "conditions-20261106-074530.md",
            "conditions-20261106-074530Z.txt",
            "conditions-2026110-0745300Z.md",
            "conditions-2026110a-074530Z.md",
            "conditions-20261306-074530Z.md",
            "conditions-20230229-000000Z.md",
            "conditions-20261106-246000Z.md",
            "conditions-20261106-074530Z-.md",
            "conditions-20261106-074530Z-1.md",
            "conditions-20261106-074530Z-x.md",
            "conditions-19691231-235959Z.md",
        ] {
            assert_eq!(time_from_file_name(name), None, "{name}");
        }
    }

    #[test]
    fn the_file_name_round_trips_with_the_saved_name() {
        let tmp = tempfile::tempdir().unwrap();
        let store = RequestStore::new(tmp.path());
        let path = store.save_at("x", at(NOW)).unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        assert_eq!(time_from_file_name(name), Some((at(NOW), 1)));
    }

    #[test]
    fn labels_count_days_in_local_time() {
        let now = at(NOW);
        let hours = |h: u64| at(NOW - h * 3600);
        assert_eq!(saved_label(now, now, JST), "今日 14:05");
        // 日本時間の 0:30 は今日
        assert_eq!(
            saved_label(at(NOW - 13 * 3600 - 35 * 60), now, JST),
            "今日 0:30"
        );
        // UTC では同じ日だが、日本時間では前の日の 23:05
        assert_eq!(saved_label(hours(15), now, JST), "昨日 23:05");
        assert_eq!(saved_label(hours(15), now, 0), "昨日 14:05");
        assert_eq!(saved_label(hours(3 * 24), now, JST), "3 日前");
        assert_eq!(saved_label(hours(6 * 24), now, JST), "6 日前");
        assert_eq!(saved_label(hours(7 * 24), now, JST), "11 月 25 日");
        assert_eq!(
            saved_label(hours(400 * 24), now, JST),
            "2025 年 10 月 28 日"
        );
        // 時計のずれで少し未来になったものも今日
        assert_eq!(saved_label(at(NOW + 60), now, JST), "今日 14:06");
        assert_eq!(saved_label(at(NOW + 3 * 86_400), now, JST), "12 月 5 日");
    }

    #[test]
    fn the_local_offset_is_a_whole_number_of_minutes_within_a_day() {
        let offset = local_offset(at(NOW));
        assert!(offset.abs() < 86_400, "{offset}");
        assert_eq!(offset % 60, 0, "{offset}");
    }

    #[test]
    fn lists_titles_newest_first_from_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let store = RequestStore::new(tmp.path());
        let older = store.save_at("# 古い条件書\n", at(NOW - 86_400)).unwrap();
        let newer = store
            .save_at("# 今回の条件: 日本語の題\n\n## ゴール\n", at(NOW))
            .unwrap();
        let same_second = store.save_at("# 同じ秒の 2 つ目\n", at(NOW)).unwrap();

        let docs = store.list().unwrap();

        let got: Vec<_> = docs
            .iter()
            .map(|d| (d.path.clone(), d.title.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                (same_second, Some("同じ秒の 2 つ目".into())),
                (newer, Some("今回の条件: 日本語の題".into())),
                (older, Some("古い条件書".into())),
            ]
        );
        assert_eq!(docs[1].saved_at, at(NOW));
    }

    #[test]
    fn lists_files_without_a_title_and_with_broken_names() {
        let tmp = tempfile::tempdir().unwrap();
        let store = RequestStore::new(tmp.path());
        let dir = tmp.path().join("requests");
        write(
            &dir,
            "conditions-20261201-000000Z.md",
            "本文だけ\n".as_bytes(),
        );
        write(
            &dir,
            "手で付けた名前.md",
            "# 名前を変えた条件書\n".as_bytes(),
        );
        // UTF-8 でない中身も、読める部分は題になる
        write(&dir, "conditions-20261130-000000Z.md", b"# caf\xe9\n");
        // 条件書でないものは出さない
        write(&dir, "notes.txt", b"# txt\n");
        fs::create_dir_all(dir.join("folder.md")).unwrap();

        let docs = store.list().unwrap();

        let titles: Vec<_> = docs.iter().map(|d| d.title.as_deref()).collect();
        // 名前の読めないファイルは更新日時（今）で並ぶので一番上
        assert_eq!(
            titles,
            vec![Some("名前を変えた条件書"), None, Some("caf\u{fffd}")]
        );
        assert_eq!(docs[1].file_name(), "conditions-20261201-000000Z.md");
        let modified = fs::metadata(dir.join("手で付けた名前.md"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(docs[0].saved_at, modified);
    }

    #[test]
    fn an_absent_folder_is_an_empty_list() {
        let tmp = tempfile::tempdir().unwrap();
        let store = RequestStore::new(&tmp.path().join("まだ無い"));
        assert_eq!(store.list().unwrap(), vec![]);
    }

    #[test]
    fn reading_a_missing_file_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let store = RequestStore::new(tmp.path());
        assert!(store.read(&tmp.path().join("無い.md")).is_err());
    }

    fn doc(name: &str) -> SavedDoc {
        SavedDoc {
            path: PathBuf::from(name),
            title: None,
            saved_at: UNIX_EPOCH,
        }
    }

    #[test]
    fn the_browser_starts_at_the_newest_and_stops_at_both_ends() {
        let mut browser = Browser::new(vec![doc("a"), doc("b"), doc("c")]);
        assert_eq!(browser.selected_index(), Some(0));
        assert!(!browser.select_previous());
        assert!(browser.select_next());
        assert!(browser.select_next());
        assert_eq!(browser.selected().unwrap().path, PathBuf::from("c"));
        assert!(!browser.select_next());
        assert!(browser.select(0));
        assert!(!browser.select(0));
        assert!(!browser.select(3));
        assert_eq!(browser.selected_index(), Some(0));
    }

    /// 呼ばれた順に覚える偽物のゴミ箱。`fail_trash`・`fail_restore` を立てると、その操作を失敗させる
    #[derive(Default)]
    struct FakeTrash {
        calls: std::cell::RefCell<Vec<String>>,
        fail_trash: bool,
        fail_restore: bool,
    }

    impl Trash for FakeTrash {
        fn trash(&self, path: &Path) -> io::Result<PathBuf> {
            self.calls
                .borrow_mut()
                .push(format!("trash {}", path.display()));
            if self.fail_trash {
                return Err(io::Error::other("移せない"));
            }
            Ok(Path::new("/Trash").join(path))
        }

        fn restore(&self, trashed: &Path, original: &Path) -> io::Result<()> {
            self.calls.borrow_mut().push(format!(
                "restore {} -> {}",
                trashed.display(),
                original.display()
            ));
            if self.fail_restore {
                return Err(io::Error::other("戻せない"));
            }
            Ok(())
        }
    }

    fn names(browser: &Browser) -> Vec<String> {
        browser.docs().iter().map(SavedDoc::file_name).collect()
    }

    #[test]
    fn trashing_selects_the_next_row_at_the_same_position() {
        let trash = FakeTrash::default();
        let mut browser = Browser::new(vec![doc("a"), doc("b"), doc("c")]);
        browser.select(1);

        assert!(browser.trash_selected(&trash).unwrap());

        assert_eq!(names(&browser), ["a", "c"]);
        // b があった 2 行目に、次の c が来て選ばれる
        assert_eq!(browser.selected_index(), Some(1));
        assert_eq!(browser.selected().unwrap().path, PathBuf::from("c"));
        assert_eq!(browser.removed().unwrap().path, PathBuf::from("b"));
        assert_eq!(*trash.calls.borrow(), ["trash b"]);
    }

    #[test]
    fn trashing_the_last_row_selects_the_one_above() {
        let trash = FakeTrash::default();
        let mut browser = Browser::new(vec![doc("a"), doc("b"), doc("c")]);
        browser.select(2);

        assert!(browser.trash_selected(&trash).unwrap());

        assert_eq!(names(&browser), ["a", "b"]);
        assert_eq!(browser.selected().unwrap().path, PathBuf::from("b"));
    }

    #[test]
    fn trashing_everything_leaves_an_empty_list() {
        let trash = FakeTrash::default();
        let mut browser = Browser::new(vec![doc("a"), doc("b")]);

        assert!(browser.trash_selected(&trash).unwrap());
        assert!(browser.trash_selected(&trash).unwrap());

        assert!(browser.docs().is_empty());
        assert_eq!(browser.selected_index(), None);
        // 空の一覧では何もしない。最後に消したものは戻せるまま
        assert!(!browser.trash_selected(&trash).unwrap());
        assert_eq!(browser.removed().unwrap().path, PathBuf::from("b"));
        assert_eq!(*trash.calls.borrow(), ["trash a", "trash b"]);
    }

    #[test]
    fn undo_puts_the_doc_back_at_its_row_and_selects_it() {
        let trash = FakeTrash::default();
        let mut browser = Browser::new(vec![doc("a"), doc("b"), doc("c")]);
        browser.select(1);
        browser.trash_selected(&trash).unwrap();
        // 消した後に選びを動かしても、元の 2 行目へ戻る
        browser.select(0);

        assert!(browser.undo_remove(&trash).unwrap());

        assert_eq!(names(&browser), ["a", "b", "c"]);
        assert_eq!(browser.selected().unwrap().path, PathBuf::from("b"));
        assert_eq!(browser.removed(), None);
        assert_eq!(*trash.calls.borrow(), ["trash b", "restore /Trash/b -> b"]);
        // 戻せるのは 1 回だけ
        assert!(!browser.undo_remove(&trash).unwrap());
    }

    #[test]
    fn undo_after_emptying_the_list_and_at_the_end() {
        let trash = FakeTrash::default();
        let mut browser = Browser::new(vec![doc("a")]);
        browser.trash_selected(&trash).unwrap();
        assert!(browser.undo_remove(&trash).unwrap());
        assert_eq!(names(&browser), ["a"]);
        assert_eq!(browser.selected_index(), Some(0));

        let mut browser = Browser::new(vec![doc("a"), doc("b")]);
        browser.select(1);
        browser.trash_selected(&trash).unwrap();
        assert!(browser.undo_remove(&trash).unwrap());
        assert_eq!(names(&browser), ["a", "b"]);
        assert_eq!(browser.selected_index(), Some(1));
    }

    #[test]
    fn only_the_last_trashed_doc_can_be_put_back() {
        let trash = FakeTrash::default();
        let mut browser = Browser::new(vec![doc("a"), doc("b"), doc("c")]);
        browser.trash_selected(&trash).unwrap();
        browser.trash_selected(&trash).unwrap();

        assert!(browser.undo_remove(&trash).unwrap());
        assert!(!browser.undo_remove(&trash).unwrap());

        assert_eq!(names(&browser), ["b", "c"]);
        assert_eq!(browser.selected().unwrap().path, PathBuf::from("b"));
    }

    #[test]
    fn a_forgotten_doc_cannot_be_put_back() {
        let trash = FakeTrash::default();
        let mut browser = Browser::new(vec![doc("a"), doc("b")]);
        browser.trash_selected(&trash).unwrap();

        assert!(browser.forget_removed());
        assert!(!browser.forget_removed());
        assert!(!browser.undo_remove(&trash).unwrap());

        assert_eq!(names(&browser), ["b"]);
        assert_eq!(*trash.calls.borrow(), ["trash a"]);
    }

    #[test]
    fn a_failed_trash_keeps_the_list_and_the_last_removed() {
        let mut browser = Browser::new(vec![doc("a"), doc("b"), doc("c")]);
        browser.trash_selected(&FakeTrash::default()).unwrap();
        let failing = FakeTrash {
            fail_trash: true,
            ..FakeTrash::default()
        };

        assert!(browser.trash_selected(&failing).is_err());

        assert_eq!(names(&browser), ["b", "c"]);
        assert_eq!(browser.selected().unwrap().path, PathBuf::from("b"));
        assert_eq!(browser.removed().unwrap().path, PathBuf::from("a"));
    }

    #[test]
    fn a_failed_undo_keeps_the_list_and_forgets_the_doc() {
        let failing = FakeTrash {
            fail_restore: true,
            ..FakeTrash::default()
        };
        let mut browser = Browser::new(vec![doc("a"), doc("b")]);
        browser.trash_selected(&failing).unwrap();

        assert!(browser.undo_remove(&failing).is_err());

        assert_eq!(names(&browser), ["b"]);
        assert_eq!(browser.selected_index(), Some(0));
        assert_eq!(browser.removed(), None);
    }

    #[test]
    fn an_empty_browser_selects_nothing() {
        let mut browser = Browser::new(vec![]);
        assert_eq!(browser.selected_index(), None);
        assert_eq!(browser.selected(), None);
        assert!(!browser.select_next());
        assert!(!browser.select_previous());
    }
}
