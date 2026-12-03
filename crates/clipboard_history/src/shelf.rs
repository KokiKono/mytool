//! 履歴とピン留めを合わせた一覧の規則。画面はこれを通して履歴とピン留めを扱う。
//!
//! - 同じ文字列は、ピン留めの側にだけ置く。ピン留めした文字列は履歴から外し、あとで同じ文字列をコピーしても履歴には入れない
//! - ピン留めは履歴の上限（[`crate::DEFAULT_LIMIT`]）に数えないので、履歴が流れても消えない
//! - ピン留めを外した文字列は、最後にコピーした時刻の位置で履歴に戻す（古すぎて上限からあふれるなら戻らない）
//! - ピン留めを変えるたびに [`PinStore`] へ保存する。保存に失敗しても画面の上のピン留めはそのまま使える
//! - 画像はピン留めできない（ピン留めは保存するが、画像は終了後に残さない決まりのため）
//! - ピン留めは文字列だけを保存する。書式（[`crate::formatting`]）を覚えた行をピン留めすると、書式は手放す
//!   （書式の中身をファイルへ書き出さないため）。ピン留めの行は、そのまま戻しても書式は付かない
//! - 行を消せる（[`Shelf::delete`]）。ピン留めの行を消したらピン留めからも外して保存し直す（履歴へは戻さない）
//! - 消した直後の 1 件だけ、[`UNDO_WINDOW`] の間は元の位置に戻せる（[`Shelf::undo_delete`]）。次の行を消すと、
//!   前に消した行はもう戻せない。時間が過ぎたら消した中身も手放す（パスワードなどをメモリに残し続けないため）

use std::io;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use crate::pins::{Pin, PinStore};
use crate::{ClipImage, Content, Entry, History, Kind, Observed, Pasteboard, RestoreAs};

/// 消した行を戻せる時間。画面の「消しました ⌘Z で戻す」も、この間だけ出す
pub const UNDO_WINDOW: Duration = Duration::from_secs(5);

/// 一覧の 1 行が指すもの。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    /// ピン留めの `n` 番目（ピン留めした順）
    Pinned(usize),
    /// 履歴の `n` 番目（新しい順）
    History(usize),
}

/// 検索に合った行。ピン留めの行を先に、履歴の行を後に並べる。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub pinned: Vec<usize>,
    pub history: Vec<usize>,
}

impl Listing {
    pub fn len(&self) -> usize {
        self.pinned.len() + self.history.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 上から `row` 行目が指すもの。見出しは数えない
    pub fn get(&self, row: usize) -> Option<Item> {
        match self.pinned.get(row) {
            Some(&i) => Some(Item::Pinned(i)),
            None => self
                .history
                .get(row - self.pinned.len())
                .map(|&i| Item::History(i)),
        }
    }

    /// `item` が上から何行目にあるか。検索に合っていなければ `None`
    pub fn row_of(&self, item: Item) -> Option<usize> {
        match item {
            Item::Pinned(i) => self.pinned.iter().position(|&p| p == i),
            Item::History(i) => self
                .history
                .iter()
                .position(|&h| h == i)
                .map(|r| r + self.pinned.len()),
        }
    }
}

/// 一覧の 1 行の中身。ピン留めは文字列だけ、履歴は文字列か画像。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clip<'a> {
    Text(&'a str),
    Image(&'a ClipImage),
}

impl Clip<'_> {
    /// 一覧の 1 行に出す形（[`Content::preview`] と同じ）
    pub fn preview(self, max_chars: usize) -> String {
        match self {
            Self::Text(text) => crate::preview(text, max_chars),
            Self::Image(image) => format!("{} {}", crate::IMAGE_WORD, image.size_label()),
        }
    }
}

impl<'a> From<&'a Content> for Clip<'a> {
    fn from(content: &'a Content) -> Self {
        match content {
            Content::Text(text) => Self::Text(text),
            Content::Image(image) => Self::Image(image),
        }
    }
}

/// ピン留めを付け外しした結果。
#[derive(Debug)]
pub struct Toggled {
    /// 付け外しした文字列の、新しい場所。外したら履歴の中の位置（上限からあふれて戻らなければ `None`）
    pub now: Option<Item>,
    /// 保存の結果
    pub saved: io::Result<()>,
}

/// 行を消した結果、または消した行を戻した結果。
#[derive(Debug)]
pub struct Changed {
    /// 戻した行の場所（消したときは `None`）。上限からあふれて戻らなければ `None`
    pub now: Option<Item>,
    /// ピン留めを変えたときだけ、保存の結果。履歴の行は保存しないので `None`
    pub saved: Option<io::Result<()>>,
}

/// 消して、まだ戻せる 1 件。
#[derive(Debug)]
struct Deleted {
    removed: Removed,
    /// 消した時刻。ここから [`UNDO_WINDOW`] の間だけ戻せる
    at: SystemTime,
}

/// 消したものと、消す前の位置
#[derive(Debug)]
enum Removed {
    Pin { pin: Pin, index: usize },
    History { entry: Entry, index: usize },
}

pub struct Shelf {
    history: History,
    pins: Vec<Pin>,
    store: Rc<dyn PinStore>,
    /// 直前に消した 1 件
    deleted: Option<Deleted>,
}

impl Shelf {
    /// `store` からピン留めを読んで始める。読めない・壊れているときは、ピン留めなしで始めてエラーを返す
    /// （画面は開ける。次にピン留めを変えたときの保存で、壊れたファイルは退避してから置き換わる）
    pub fn open(history: History, store: Rc<dyn PinStore>) -> (Self, Option<io::Error>) {
        let (pins, error) = match store.load() {
            Ok(pins) => (pins, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        let mut shelf = Self {
            history,
            pins: Vec::new(),
            store,
            deleted: None,
        };
        for pin in pins {
            // 手で書き換えたファイルなどで、空の文字列や重なりがあっても 1 つにまとめる
            if pin.text.trim().is_empty() || shelf.is_pinned(&pin.text) {
                continue;
            }
            shelf.history.remove_text(&pin.text);
            shelf.pins.push(pin);
        }
        (shelf, error)
    }

    /// ピン留めしていない履歴（新しい順）。
    pub fn history(&self) -> &History {
        &self.history
    }

    /// ピン留め（ピン留めした順）。
    pub fn pins(&self) -> &[Pin] {
        &self.pins
    }

    pub fn is_pinned(&self, text: &str) -> bool {
        self.pins.iter().any(|p| p.text == text)
    }

    /// `item` の中身と、最後にコピーした時刻。
    pub fn get(&self, item: Item) -> Option<(Clip<'_>, SystemTime)> {
        match item {
            Item::Pinned(i) => self.pins.get(i).map(|p| (Clip::Text(&p.text), p.copied_at)),
            Item::History(i) => self
                .history
                .entries()
                .get(i)
                .map(|e| ((&e.content).into(), e.copied_at)),
        }
    }

    /// `item` が書式も覚えている行か（ピン留めの行と画像の行は覚えない）
    pub fn has_formatting(&self, item: Item) -> bool {
        match item {
            Item::Pinned(_) => false,
            Item::History(i) => self
                .history
                .entries()
                .get(i)
                .is_some_and(Entry::has_formatting),
        }
    }

    /// `item` をピン留めできるか（またはもう外せるか）。履歴の画像はピン留めできない
    pub fn can_toggle_pin(&self, item: Item) -> bool {
        match self.get(item) {
            Some((Clip::Text(_), _)) => true,
            Some((Clip::Image(_), _)) | None => false,
        }
    }

    /// クリップボードを見る（[`History::observe`]）。ピン留めした文字列のコピーは履歴に入れず、
    /// ピン留めの「最後にコピーした時刻」だけを進める。
    pub fn observe(&mut self, board: &dyn Pasteboard, at: SystemTime) -> Observed {
        let pins = &mut self.pins;
        // 履歴に入れる前に見分ける。入れてから取り除くと、上限で押し出された 1 件が戻らない
        self.history.observe_with(board, at, |text| {
            match pins.iter_mut().find(|p| p.text == text) {
                Some(pin) => {
                    pin.copied_at = at;
                    false
                }
                None => true,
            }
        })
    }

    /// `query` を含むピン留めと履歴。並びはそれぞれの並び（ピン留めした順・新しい順）のまま。
    /// 大文字と小文字は区別しない。前後の空白は無視し、空なら全件を返す
    pub fn search(&self, query: &str) -> Listing {
        self.search_in(Kind::All, query)
    }

    /// [`Shelf::search`] の結果を、さらに種類 `kind` の行だけに絞る。ピン留めの行も履歴の行と同じ規則
    /// （[`Kind::includes`]）で絞る。並びは変えない
    pub fn search_in(&self, kind: Kind, query: &str) -> Listing {
        let query = query.trim().to_lowercase();
        Listing {
            pinned: self
                .pins
                .iter()
                .enumerate()
                .filter(|(_, p)| kind.includes_text(&p.text) && crate::contains(&p.text, &query))
                .map(|(i, _)| i)
                .collect(),
            history: self.history.search_in(kind, &query),
        }
    }

    /// 履歴の行ならピン留めし（ピン留めの一番下に足す）、ピン留めの行ならピン留めを外して履歴へ戻す。
    /// どちらも保存する。`item` が無いか画像なら（[`Shelf::can_toggle_pin`]）何もしない
    pub fn toggle_pin(&mut self, item: Item, at: SystemTime) -> Option<Toggled> {
        if !self.can_toggle_pin(item) {
            return None;
        }
        let now = match item {
            Item::History(i) => {
                let entry = self.history.remove(i)?;
                let Content::Text(text) = entry.content else {
                    unreachable!("画像はピン留めしない（can_toggle_pin で除いた）");
                };
                self.pins.push(Pin {
                    text,
                    pinned_at: at,
                    copied_at: entry.copied_at,
                });
                Some(Item::Pinned(self.pins.len() - 1))
            }
            Item::Pinned(i) => {
                if i >= self.pins.len() {
                    return None;
                }
                let pin = self.pins.remove(i);
                self.history
                    .insert_by_time(&pin.text, pin.copied_at)
                    .map(Item::History)
            }
        };
        Some(Toggled {
            now,
            saved: self.store.save(&self.pins),
        })
    }

    /// `item` の行を消す。ピン留めの行ならピン留めからも外して保存する。消した行は [`UNDO_WINDOW`] の間だけ
    /// [`Shelf::undo_delete`] で戻せる（その前に消していた行は、もう戻せない）。`item` が無ければ何もしない
    pub fn delete(&mut self, item: Item, at: SystemTime) -> Option<Changed> {
        let (removed, saved) = match item {
            Item::History(index) => {
                let entry = self.history.remove(index)?;
                (Removed::History { entry, index }, None)
            }
            Item::Pinned(index) => {
                if index >= self.pins.len() {
                    return None;
                }
                let pin = self.pins.remove(index);
                (
                    Removed::Pin { pin, index },
                    Some(self.store.save(&self.pins)),
                )
            }
        };
        self.deleted = Some(Deleted { removed, at });
        Some(Changed { now: None, saved })
    }

    /// `now` の時点で、直前に消した行を戻せるか（消してから [`UNDO_WINDOW`] が経つ前か）
    pub fn can_undo_delete(&self, now: SystemTime) -> bool {
        self.deleted
            .as_ref()
            .is_some_and(|d| within_undo(d.at, now))
    }

    /// 戻せる時間が過ぎていたら、消した中身を手放す。手放したら true
    pub fn expire_deleted(&mut self, now: SystemTime) -> bool {
        if self.deleted.is_some() && !self.can_undo_delete(now) {
            self.deleted = None;
            return true;
        }
        false
    }

    /// 消した中身を手放し、もう戻せなくする
    pub fn forget_deleted(&mut self) {
        self.deleted = None;
    }

    /// 直前に消した行を、消す前の位置に戻す。戻せる時間（[`UNDO_WINDOW`]）が過ぎていたら何もしない。
    ///
    /// - ピン留めの行は、ピン留めの消す前の位置に戻して保存する。消したあとに同じ文字列をコピーして履歴に入っていたら、
    ///   履歴からは外す（同じ文字列はピン留めの側にだけ置く決まり）
    /// - 履歴の行は [`History::put_back`] で戻す。同じ文字列をピン留めし直していたら、ピン留めのほうの場所を返す
    pub fn undo_delete(&mut self, now: SystemTime) -> Option<Changed> {
        if !self.can_undo_delete(now) {
            return None;
        }
        let deleted = self.deleted.take()?;
        let changed = match deleted.removed {
            Removed::Pin { pin, index } => {
                if let Some(i) = self.pins.iter().position(|p| p.text == pin.text) {
                    return Some(Changed {
                        now: Some(Item::Pinned(i)),
                        saved: None,
                    });
                }
                self.history.remove_text(&pin.text);
                let i = index.min(self.pins.len());
                self.pins.insert(i, pin);
                Changed {
                    now: Some(Item::Pinned(i)),
                    saved: Some(self.store.save(&self.pins)),
                }
            }
            Removed::History { entry, index } => {
                let pinned = entry
                    .text()
                    .and_then(|text| self.pins.iter().position(|p| p.text == text));
                let now = match pinned {
                    Some(i) => Some(Item::Pinned(i)),
                    None => self.history.put_back(entry, index).map(Item::History),
                };
                Changed { now, saved: None }
            }
        };
        Some(changed)
    }

    /// `item` の中身をクリップボードへ書き戻す。履歴の行は先頭へ移す（[`History::restore`]）。
    /// ピン留めの行は並びを変えず、最後にコピーした時刻だけを進める。戻した中身を返す
    pub fn restore(
        &mut self,
        item: Item,
        board: &dyn Pasteboard,
        at: SystemTime,
    ) -> Option<Content> {
        self.restore_as(item, board, at, RestoreAs::AsCopied)
    }

    /// [`Shelf::restore`] と同じだが、戻し方を `how` で選ぶ（[`History::restore_as`]）。
    /// [`RestoreAs::Tidied`] ならピン留めの行も整えた文字列を戻す。並びと保存している文字列は変えない
    pub fn restore_as(
        &mut self,
        item: Item,
        board: &dyn Pasteboard,
        at: SystemTime,
        how: RestoreAs,
    ) -> Option<Content> {
        match item {
            Item::History(i) => self.history.restore_as(i, board, at, how),
            Item::Pinned(i) => {
                let pin = self.pins.get_mut(i)?;
                pin.copied_at = at;
                let written = crate::write_as(board, &Content::Text(pin.text.clone()), None, how);
                self.history.note_own_write(board);
                Some(written)
            }
        }
    }
}

/// `deleted_at` に消した行を、`now` の時点でまだ戻せるか。時計が戻っていて `now` のほうが前なら戻せる
fn within_undo(deleted_at: SystemTime, now: SystemTime) -> bool {
    now.duration_since(deleted_at)
        .map_or(true, |elapsed| elapsed < UNDO_WINDOW)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::FakePasteboard;
    use crate::pins::{FilePinStore, MemoryPinStore};

    fn t(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + secs)
    }

    /// 古い順にコピーした履歴。`(コピーした時刻の秒, 文字列)`
    fn history(copies: &[(u64, &str)]) -> History {
        let mut h = History::default();
        for (at, text) in copies {
            h.push(text, t(*at));
        }
        h
    }

    fn open(h: History) -> (Shelf, Rc<MemoryPinStore>) {
        let store = Rc::new(MemoryPinStore::default());
        let (shelf, error) = Shelf::open(h, store.clone());
        assert!(error.is_none());
        (shelf, store)
    }

    fn pinned(s: &Shelf) -> Vec<&str> {
        s.pins().iter().map(|p| p.text.as_str()).collect()
    }

    fn texts(s: &Shelf) -> Vec<&str> {
        s.history()
            .entries()
            .iter()
            .map(|e| e.text().unwrap_or("<画像>"))
            .collect()
    }

    #[test]
    fn pinning_moves_the_text_from_the_history_to_the_bottom_of_the_pins_and_saves() {
        let (mut s, store) = open(history(&[(0, "a"), (1, "b"), (2, "c")]));
        // 履歴は新しい順に c, b, a

        let toggled = s.toggle_pin(Item::History(1), t(10)).unwrap();
        assert_eq!(toggled.now, Some(Item::Pinned(0)));
        assert!(toggled.saved.is_ok());
        let toggled = s.toggle_pin(Item::History(0), t(11)).unwrap();
        assert_eq!(toggled.now, Some(Item::Pinned(1)));

        // ピン留めした順（b を先、c を後）。同じ文字列は履歴に残らない
        assert_eq!(pinned(&s), ["b", "c"]);
        assert_eq!(texts(&s), ["a"]);
        assert_eq!(store.saves(), 2);
        assert_eq!(store.saved(), s.pins());
        assert_eq!(s.pins()[0].pinned_at, t(10));
        assert_eq!(s.pins()[0].copied_at, t(1));
    }

    #[test]
    fn pinning_again_unpins_and_puts_the_text_back_where_it_was_copied() {
        let (mut s, store) = open(history(&[(0, "a"), (1, "b"), (2, "c")]));
        s.toggle_pin(Item::History(1), t(10)); // b

        let toggled = s.toggle_pin(Item::Pinned(0), t(20)).unwrap();

        // b は 1 秒にコピーしたので、c（2 秒）と a（0 秒）の間に戻る
        assert_eq!(toggled.now, Some(Item::History(1)));
        assert_eq!(texts(&s), ["c", "b", "a"]);
        assert!(s.pins().is_empty());
        assert_eq!(store.saved(), []);
        assert_eq!(store.saves(), 2);
    }

    #[test]
    fn pins_survive_the_history_limit() {
        // クリップボードから実際に入る経路（observe）で、150 件コピーする
        let board = FakePasteboard::new(Some("定型文"));
        let (mut s, _) = open(History::default());
        s.observe(&board, t(0));
        s.toggle_pin(Item::History(0), t(1));

        for i in 0..150 {
            board.copy(&format!("item {i}"));
            s.observe(&board, t(10 + i));
        }

        assert_eq!(pinned(&s), ["定型文"]);
        // ピン留めは履歴の 100 件に数えない
        assert_eq!(s.history().len(), 100);
        assert_eq!(texts(&s)[99], "item 50");
    }

    #[test]
    fn copying_a_pinned_text_with_a_full_history_drops_nothing() {
        // 履歴が 100 件で埋まっているときに、ピン留めの文字列をコピーしても、一番古い履歴は押し出されない
        let board = FakePasteboard::new(Some("定型文"));
        let (mut s, _) = open(History::default());
        s.observe(&board, t(0));
        s.toggle_pin(Item::History(0), t(1));
        for i in 0..100 {
            board.copy(&format!("item {i}"));
            s.observe(&board, t(10 + i));
        }

        board.copy("定型文");
        assert_eq!(s.observe(&board, t(500)), Observed::Added);

        assert_eq!(s.history().len(), 100);
        assert_eq!(texts(&s)[99], "item 0");
        assert_eq!(s.pins()[0].copied_at, t(500));
    }

    #[test]
    fn unpinning_a_text_older_than_a_full_history_drops_it() {
        let (mut s, _) = open(history(&[(0, "古い定型文")]));
        s.toggle_pin(Item::History(0), t(1));
        for i in 0..100 {
            s.history.push(&format!("item {i}"), t(10 + i));
        }

        let toggled = s.toggle_pin(Item::Pinned(0), t(500)).unwrap();

        assert_eq!(toggled.now, None);
        assert_eq!(s.history().len(), 100);
        assert!(!texts(&s).contains(&"古い定型文"));
    }

    #[test]
    fn copying_a_pinned_text_again_keeps_it_only_in_the_pins() {
        let board = FakePasteboard::new(Some("a"));
        let (mut s, _) = open(History::default());
        s.observe(&board, t(0));
        s.toggle_pin(Item::History(0), t(1));

        board.copy("a");
        assert_eq!(s.observe(&board, t(30)), Observed::Added);

        assert_eq!(pinned(&s), ["a"]);
        assert!(s.history().is_empty());
        assert_eq!(s.pins()[0].copied_at, t(30));
        // 外すと、最後にコピーした時刻（30 秒）の位置へ戻る
        board.copy("b");
        s.observe(&board, t(20 + 40));
        s.toggle_pin(Item::Pinned(0), t(70));
        assert_eq!(texts(&s), ["b", "a"]);
        assert_eq!(s.history().entries()[1].copied_at, t(30));
    }

    #[test]
    fn restoring_a_pin_keeps_its_place_and_is_not_counted_as_a_new_copy() {
        let board = FakePasteboard::new(Some("今の中身"));
        let (mut s, store) = open(history(&[(0, "a"), (1, "b")]));
        s.observe(&board, t(2));
        s.toggle_pin(Item::History(2), t(3)); // a
        s.toggle_pin(Item::History(1), t(4)); // b
        let saves = store.saves();

        assert_eq!(
            s.restore(Item::Pinned(1), &board, t(5)),
            Some(Content::Text("b".into()))
        );

        assert_eq!(board.content().as_deref(), Some("b"));
        assert_eq!(pinned(&s), ["a", "b"]);
        assert_eq!(s.pins()[1].copied_at, t(5));
        // 自分で書き戻した分は新しいコピーとして数えない
        assert_eq!(s.observe(&board, t(6)), Observed::Unchanged);
        assert_eq!(texts(&s), ["今の中身"]);
        // 戻しただけでは保存しない（並びもピン留めも変わらない）
        assert_eq!(store.saves(), saves);
    }

    #[test]
    fn search_narrows_both_the_pins_and_the_history() {
        let (mut s, _) = open(history(&[
            (0, "SELECT 1"),
            (1, "お疲れさまです"),
            (2, "select name from members"),
            (3, "メールの署名"),
        ]));
        // 履歴は新しい順に: 署名, select name, お疲れさま, SELECT 1
        s.toggle_pin(Item::History(3), t(10)); // SELECT 1
        s.toggle_pin(Item::History(0), t(11)); // 署名

        let listing = s.search("  Select ");

        assert_eq!(listing.pinned, [0]);
        assert_eq!(texts(&s)[listing.history[0]], "select name from members");
        assert_eq!(listing.len(), 2);
        assert_eq!(s.search("").len(), 4);
        assert!(s.search("見つからない").is_empty());
    }

    #[test]
    fn listing_rows_put_the_pins_first() {
        let listing = Listing {
            pinned: vec![2, 0],
            history: vec![1, 5],
        };
        let rows: Vec<_> = (0..5).map(|r| listing.get(r)).collect();
        assert_eq!(
            rows,
            [
                Some(Item::Pinned(2)),
                Some(Item::Pinned(0)),
                Some(Item::History(1)),
                Some(Item::History(5)),
                None
            ]
        );
        assert_eq!(listing.row_of(Item::History(5)), Some(3));
        assert_eq!(listing.row_of(Item::Pinned(0)), Some(1));
        assert_eq!(listing.row_of(Item::History(9)), None);
    }

    #[test]
    fn toggling_a_missing_item_does_nothing() {
        let (mut s, store) = open(history(&[(0, "a")]));
        assert!(s.toggle_pin(Item::History(3), t(1)).is_none());
        assert!(s.toggle_pin(Item::Pinned(0), t(1)).is_none());
        assert_eq!(store.saves(), 0);
    }

    #[test]
    fn opening_takes_saved_pins_out_of_the_history() {
        let store = Rc::new(MemoryPinStore::new(vec![
            Pin {
                text: "b".into(),
                pinned_at: t(0),
                copied_at: t(0),
            },
            // 重なりと空白だけのものは捨てる
            Pin {
                text: "b".into(),
                pinned_at: t(1),
                copied_at: t(1),
            },
            Pin {
                text: "  ".into(),
                pinned_at: t(1),
                copied_at: t(1),
            },
        ]));
        let (s, error) = Shelf::open(history(&[(0, "a"), (1, "b")]), store);

        assert!(error.is_none());
        assert_eq!(pinned(&s), ["b"]);
        assert_eq!(texts(&s), ["a"]);
    }

    #[test]
    fn pins_are_back_after_restarting_and_the_history_is_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        {
            let (mut s, _) = Shelf::open(
                history(&[(0, "定型文"), (1, "ただのコピー")]),
                Rc::new(FilePinStore::new(dir.path())),
            );
            s.toggle_pin(Item::History(1), t(2)).unwrap().saved.unwrap();
        }

        // 起動し直すと履歴は空から始まり、ピン留めだけが戻る
        let (s, error) = Shelf::open(History::default(), Rc::new(FilePinStore::new(dir.path())));
        assert!(error.is_none());
        assert_eq!(pinned(&s), ["定型文"]);
        assert!(s.history().is_empty());
        let saved = std::fs::read_to_string(dir.path().join("clipboard/pins.json")).unwrap();
        assert!(!saved.contains("ただのコピー"));
    }

    #[test]
    fn a_broken_pins_file_still_opens_with_no_pins() {
        let dir = tempfile::tempdir().unwrap();
        let store = FilePinStore::new(dir.path());
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::fs::write(store.path(), "壊れた中身").unwrap();

        let (mut s, error) = Shelf::open(history(&[(0, "a")]), Rc::new(store));

        assert_eq!(error.unwrap().kind(), io::ErrorKind::InvalidData);
        assert!(s.pins().is_empty());
        assert_eq!(texts(&s), ["a"]);
        // そのままピン留めできて、保存もできる
        assert!(s.toggle_pin(Item::History(0), t(1)).unwrap().saved.is_ok());
    }

    #[test]
    fn images_cannot_be_pinned_and_stay_in_the_history() {
        use crate::ImageFormat;
        use crate::image::sample::solid_image;

        let (mut s, store) = open(history(&[(0, "a")]));
        s.history
            .push_image(solid_image(8, 8, [1, 2, 3], ImageFormat::Png), t(1));

        assert!(!s.can_toggle_pin(Item::History(0)));
        assert!(s.can_toggle_pin(Item::History(1)));
        assert!(s.toggle_pin(Item::History(0), t(2)).is_none());

        assert!(s.pins().is_empty());
        assert_eq!(texts(&s), ["<画像>", "a"]);
        assert_eq!(store.saves(), 0);
        assert!(matches!(s.get(Item::History(0)), Some((Clip::Image(_), at)) if at == t(1)));
    }

    #[test]
    fn search_finds_images_in_the_history_only_by_the_image_word() {
        use crate::ImageFormat;
        use crate::image::sample::solid_image;

        let (mut s, _) = open(history(&[(0, "画像の貼り方メモ")]));
        s.toggle_pin(Item::History(0), t(1));
        s.history
            .push_image(solid_image(8, 8, [1, 2, 3], ImageFormat::Png), t(2));
        s.history.push("ふつうの文字列", t(3));

        let listing = s.search("画像");
        assert_eq!(listing.pinned, [0]);
        assert_eq!(listing.history, [1]);
        assert_eq!(s.search("ふつう").history, [0]);
        assert_eq!(s.search("8×8").len(), 0);
    }

    #[test]
    fn kind_narrows_the_pins_and_the_history_by_the_same_rule() {
        use crate::ImageFormat;
        use crate::image::sample::solid_image;

        let (mut s, _) = open(history(&[
            (0, "https://example.com/pinned"),
            (1, "ピン留めのメモ"),
            (2, "画像の貼り方メモ"),
            (3, "  https://example.com/docs  "),
            (4, "資料は https://example.com にあります"),
        ]));
        s.history
            .push_image(solid_image(8, 8, [1, 2, 3], ImageFormat::Png), t(5));
        // 履歴は新しい順に: 画像, 資料は…, docs の URL, 画像の貼り方, ピン留めのメモ, pinned の URL
        s.toggle_pin(Item::History(5), t(10)); // pinned の URL
        s.toggle_pin(Item::History(4), t(11)); // ピン留めのメモ
        // ピン留め: [pinned の URL, ピン留めのメモ]
        // 履歴: [画像, 資料は…, docs の URL, 画像の貼り方]

        let all = s.search_in(Kind::All, "");
        assert_eq!((all.pinned.len(), all.history.len()), (2, 4));
        assert_eq!(all, s.search(""));

        let urls = s.search_in(Kind::Url, "");
        assert_eq!(urls.pinned, [0]);
        assert_eq!(texts(&s)[urls.history[0]], "  https://example.com/docs  ");
        assert_eq!(urls.history.len(), 1);

        // 文に URL を含むだけの行は「文字」
        let text = s.search_in(Kind::Text, "");
        assert_eq!(text.pinned, [1]);
        assert_eq!(text.history, [1, 3]);

        // ピン留めは文字列だけなので、「画像」には残らない
        let images = s.search_in(Kind::Image, "");
        assert_eq!(images.pinned, Vec::<usize>::new());
        assert_eq!(images.history, [0]);
    }

    #[test]
    fn kind_and_query_both_apply() {
        use crate::ImageFormat;
        use crate::image::sample::solid_image;

        let (mut s, _) = open(history(&[
            (0, "https://example.com/docs"),
            (1, "docs のメモ"),
        ]));
        s.history
            .push_image(solid_image(8, 8, [1, 2, 3], ImageFormat::Png), t(2));
        // 履歴: [画像, docs のメモ, docs の URL]

        assert_eq!(s.search_in(Kind::Url, "DOCS").history, [2]);
        assert_eq!(s.search_in(Kind::Text, "docs").history, [1]);
        assert_eq!(s.search_in(Kind::All, "docs").history, [1, 2]);
        // 画像の行は検索の文字では当たらないので、「画像」で何か打つと 0 件になる
        assert!(s.search_in(Kind::Image, "docs").is_empty());
        // 「画像」と打ったときだけは画像の行に当たる（検索の決まりのまま）
        assert_eq!(s.search_in(Kind::Image, "画像").history, [0]);
        assert!(s.search_in(Kind::Url, "メモ").is_empty());
    }

    // ---- 消す・戻す ----

    #[test]
    fn deleting_a_history_row_and_undoing_puts_it_back_in_place() {
        let (mut s, store) = open(history(&[(0, "a"), (1, "b"), (2, "c")]));
        // 新しい順に c, b, a

        let changed = s.delete(Item::History(1), t(10)).unwrap();
        assert!(changed.saved.is_none());
        assert_eq!(texts(&s), ["c", "a"]);
        // 履歴の行は保存しない
        assert_eq!(store.saves(), 0);
        assert!(s.can_undo_delete(t(10)));

        let undone = s.undo_delete(t(12)).unwrap();
        assert_eq!(undone.now, Some(Item::History(1)));
        assert_eq!(texts(&s), ["c", "b", "a"]);
        assert_eq!(s.history().entries()[1].copied_at, t(1));
        // 戻せるのは 1 回だけ
        assert!(s.undo_delete(t(12)).is_none());
    }

    #[test]
    fn deleting_a_pin_also_removes_it_from_the_saved_pins_and_undo_saves_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = Shelf::open(
            history(&[(0, "a"), (1, "b"), (2, "c")]),
            Rc::new(FilePinStore::new(dir.path())),
        );
        s.toggle_pin(Item::History(2), t(3)); // a
        s.toggle_pin(Item::History(1), t(4)); // b
        s.toggle_pin(Item::History(0), t(5)); // c
        assert_eq!(pinned(&s), ["a", "b", "c"]);
        let file = dir.path().join("clipboard/pins.json");

        let changed = s.delete(Item::Pinned(1), t(10)).unwrap();
        assert!(changed.saved.unwrap().is_ok());
        assert_eq!(pinned(&s), ["a", "c"]);
        // ピン留めを外したときと違い、履歴へも戻さない
        assert!(s.history().is_empty());
        // 保存ファイルからも消えている。起動し直しても戻らない
        assert!(!std::fs::read_to_string(&file).unwrap().contains("\"b\""));
        let (reopened, _) = Shelf::open(History::default(), Rc::new(FilePinStore::new(dir.path())));
        assert_eq!(pinned(&reopened), ["a", "c"]);

        // ⌘Z で元の位置（真ん中）に戻り、保存ファイルにも戻る
        let undone = s.undo_delete(t(11)).unwrap();
        assert_eq!(undone.now, Some(Item::Pinned(1)));
        assert!(undone.saved.unwrap().is_ok());
        assert_eq!(pinned(&s), ["a", "b", "c"]);
        let (reopened, _) = Shelf::open(History::default(), Rc::new(FilePinStore::new(dir.path())));
        assert_eq!(pinned(&reopened), ["a", "b", "c"]);
        assert_eq!(reopened.pins()[1].pinned_at, t(4));
    }

    #[test]
    fn undo_is_possible_only_within_the_undo_window_and_then_the_content_is_dropped() {
        let (mut s, _) = open(history(&[(0, "作り物のパスワード"), (1, "b")]));
        s.delete(Item::History(1), t(100));
        let window = UNDO_WINDOW.as_secs();

        // 消してから UNDO_WINDOW 秒の直前までは戻せる
        assert!(s.can_undo_delete(t(100 + window - 1)));
        assert!(!s.expire_deleted(t(100 + window - 1)));
        // UNDO_WINDOW 秒ちょうどで戻せなくなり、消した中身も手放す
        assert!(!s.can_undo_delete(t(100 + window)));
        assert!(s.undo_delete(t(100 + window)).is_none());
        assert!(s.expire_deleted(t(100 + window)));
        assert!(s.deleted.is_none());
        assert_eq!(texts(&s), ["b"]);
    }

    #[test]
    fn only_the_last_deletion_can_be_undone() {
        let (mut s, _) = open(history(&[(0, "a"), (1, "b"), (2, "c")]));
        s.delete(Item::History(0), t(10)); // c
        s.delete(Item::History(0), t(11)); // b

        assert_eq!(s.undo_delete(t(12)).unwrap().now, Some(Item::History(0)));
        assert_eq!(texts(&s), ["b", "a"]);
        assert!(s.undo_delete(t(12)).is_none());
    }

    #[test]
    fn forget_deleted_makes_undo_impossible() {
        let (mut s, _) = open(history(&[(0, "a")]));
        s.delete(Item::History(0), t(10));
        s.forget_deleted();
        assert!(!s.can_undo_delete(t(10)));
        assert!(s.undo_delete(t(10)).is_none());
        assert!(s.history().is_empty());
    }

    #[test]
    fn deleting_a_missing_row_does_nothing() {
        let (mut s, store) = open(history(&[(0, "a")]));
        assert!(s.delete(Item::History(3), t(1)).is_none());
        assert!(s.delete(Item::Pinned(0), t(1)).is_none());
        assert!(!s.can_undo_delete(t(1)));
        assert_eq!(store.saves(), 0);
    }

    #[test]
    fn undoing_a_pin_copied_again_meanwhile_takes_it_out_of_the_history() {
        let board = FakePasteboard::new(Some("定型文"));
        let (mut s, _) = open(History::default());
        s.observe(&board, t(0));
        s.toggle_pin(Item::History(0), t(1));
        s.delete(Item::Pinned(0), t(2));
        // 消したあとに同じ文字列をコピーしたので、履歴に入った
        board.copy("定型文");
        s.observe(&board, t(3));
        assert_eq!(texts(&s), ["定型文"]);

        let undone = s.undo_delete(t(4)).unwrap();

        // 同じ文字列はピン留めの側にだけ置く
        assert_eq!(undone.now, Some(Item::Pinned(0)));
        assert_eq!(pinned(&s), ["定型文"]);
        assert!(s.history().is_empty());
    }

    #[test]
    fn undoing_a_history_row_pinned_again_meanwhile_points_at_the_pin() {
        let board = FakePasteboard::new(Some("a"));
        let (mut s, store) = open(History::default());
        s.observe(&board, t(0));
        s.delete(Item::History(0), t(1));
        board.copy("a");
        s.observe(&board, t(2));
        s.toggle_pin(Item::History(0), t(3));
        let saves = store.saves();

        let undone = s.undo_delete(t(4)).unwrap();

        assert_eq!(undone.now, Some(Item::Pinned(0)));
        assert_eq!(pinned(&s), ["a"]);
        assert!(s.history().is_empty());
        assert_eq!(store.saves(), saves);
    }

    #[test]
    fn image_rows_can_be_deleted_and_undone() {
        use crate::ImageFormat;
        use crate::image::sample::solid_image;

        let (mut s, _) = open(history(&[(0, "a")]));
        let image = solid_image(8, 8, [1, 2, 3], ImageFormat::Png);
        s.history.push_image(image.clone(), t(1));
        s.history.push("b", t(2));
        // 新しい順に b, 画像, a

        s.delete(Item::History(1), t(10)).unwrap();
        assert_eq!(texts(&s), ["b", "a"]);

        assert_eq!(s.undo_delete(t(11)).unwrap().now, Some(Item::History(1)));
        assert_eq!(texts(&s), ["b", "<画像>", "a"]);
        assert_eq!(s.history().entries()[1].content.image(), Some(&image));
    }
}
