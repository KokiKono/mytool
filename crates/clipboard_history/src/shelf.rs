//! 履歴とピン留めを合わせた一覧の規則。画面はこれを通して履歴とピン留めを扱う。
//!
//! - 同じ文字列は、ピン留めの側にだけ置く。ピン留めした文字列は履歴から外し、あとで同じ文字列をコピーしても履歴には入れない
//! - ピン留めは履歴の上限（[`crate::DEFAULT_LIMIT`]）に数えないので、履歴が流れても消えない
//! - ピン留めを外した文字列は、最後にコピーした時刻の位置で履歴に戻す（古すぎて上限からあふれるなら戻らない）
//! - ピン留めを変えるたびに [`PinStore`] へ保存する。保存に失敗しても画面の上のピン留めはそのまま使える
//! - 画像はピン留めできない（ピン留めは保存するが、画像は終了後に残さない決まりのため）

use std::io;
use std::rc::Rc;
use std::time::SystemTime;

use crate::pins::{Pin, PinStore};
use crate::{ClipImage, Content, History, Observed, Pasteboard};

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

pub struct Shelf {
    history: History,
    pins: Vec<Pin>,
    store: Rc<dyn PinStore>,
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
        let query = query.trim().to_lowercase();
        Listing {
            pinned: self
                .pins
                .iter()
                .enumerate()
                .filter(|(_, p)| crate::contains(&p.text, &query))
                .map(|(i, _)| i)
                .collect(),
            history: self.history.search(&query),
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

    /// `item` の中身をクリップボードへ書き戻す。履歴の行は先頭へ移す（[`History::restore`]）。
    /// ピン留めの行は並びを変えず、最後にコピーした時刻だけを進める。戻した中身を返す
    pub fn restore(
        &mut self,
        item: Item,
        board: &dyn Pasteboard,
        at: SystemTime,
    ) -> Option<Content> {
        match item {
            Item::History(i) => self.history.restore(i, board, at),
            Item::Pinned(i) => {
                let pin = self.pins.get_mut(i)?;
                pin.copied_at = at;
                board.write_text(&pin.text);
                self.history.note_own_write(board);
                Some(Content::Text(pin.text.clone()))
            }
        }
    }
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
}
