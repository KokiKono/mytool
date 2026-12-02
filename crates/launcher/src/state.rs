//! 検索語・候補・選択位置の状態。

use std::ops::Range;

use crate::matcher::{self, Match};
use crate::source::{AppEntry, AppSource, Opener};

/// 打った文字が、アプリのどちらの名前に一致したか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchedName {
    /// 表示名（[`AppEntry::name`]）。何も打っていないときと、表示名とファイル名が同じアプリもこちら
    Name,
    /// ファイル名（[`AppEntry::file_name`]）
    FileName,
}

/// 候補 1 件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// [`Launcher::apps`] の何番目か
    pub app: usize,
    pub matched: MatchedName,
    /// 一致したほうの名前のうち、強調するバイトの範囲
    pub highlights: Vec<Range<usize>>,
}

pub struct Launcher {
    apps: Vec<AppEntry>,
    query: String,
    hits: Vec<Hit>,
    selected: usize,
}

impl Launcher {
    pub fn new(apps: Vec<AppEntry>) -> Self {
        let mut this = Self {
            apps,
            query: String::new(),
            hits: vec![],
            selected: 0,
        };
        this.refresh();
        this
    }

    pub fn from_source(source: &dyn AppSource) -> Self {
        Self::new(source.apps())
    }

    pub fn apps(&self) -> &[AppEntry] {
        &self.apps
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// 検索語を変える。選択は一番上の候補に戻す
    pub fn set_query(&mut self, query: &str) {
        if self.query == query {
            return;
        }
        self.query = query.to_string();
        self.refresh();
    }

    /// 上から並べた候補。検索語が空なら全部のアプリを名前順に並べる
    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    pub fn app(&self, hit: &Hit) -> &AppEntry {
        &self.apps[hit.app]
    }

    /// 選んでいる候補が上から何番目か。候補が無ければ `None`
    pub fn selected_index(&self) -> Option<usize> {
        (!self.hits.is_empty()).then_some(self.selected)
    }

    pub fn selected(&self) -> Option<&AppEntry> {
        self.selected_index().map(|i| self.app(&self.hits[i]))
    }

    /// 1 つ下を選ぶ。一番下では止まる
    pub fn select_next(&mut self) {
        if self.selected + 1 < self.hits.len() {
            self.selected += 1;
        }
    }

    /// 1 つ上を選ぶ。一番上では止まる
    pub fn select_previous(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub fn select(&mut self, index: usize) {
        if index < self.hits.len() {
            self.selected = index;
        }
    }

    /// 選んでいるアプリを開く。開いたアプリを返す。候補が無ければ何もせず `None`
    pub fn open_selected(&self, opener: &dyn Opener) -> Option<(AppEntry, std::io::Result<()>)> {
        let app = self.selected()?.clone();
        let result = opener.open(&app);
        Some((app, result))
    }

    fn refresh(&mut self) {
        let query = &self.query;
        let mut found: Vec<(usize, MatchedName, Match)> = self
            .apps
            .iter()
            .enumerate()
            .filter_map(|(i, app)| best_match(query, app).map(|(which, m)| (i, which, m)))
            .collect();
        // 同じ段・同じ点数なら、一致した名前が短い（打った文字が占める割合が大きい）→ 一致した名前の順。
        // 何も打っていないときは表示名の順だけで並べる
        let typed = !query.trim().is_empty();
        found.sort_by_cached_key(|(i, which, m)| {
            let app = &self.apps[*i];
            let matched = name_of(app, *which);
            let len = if typed { matched.chars().count() } else { 0 };
            (m.rank(), len, matched.to_lowercase(), *i)
        });
        self.hits = found
            .into_iter()
            .map(|(i, matched, m)| Hit {
                app: i,
                matched,
                highlights: matcher::byte_ranges(name_of(&self.apps[i], matched), &m.positions),
            })
            .collect();
        self.selected = 0;
    }
}

fn name_of(app: &AppEntry, which: MatchedName) -> &str {
    match which {
        MatchedName::Name => &app.name,
        MatchedName::FileName => &app.file_name,
    }
}

/// 表示名とファイル名のうち、よく一致したほう。同じくらいなら、画面に出ている表示名を選ぶ
fn best_match(query: &str, app: &AppEntry) -> Option<(MatchedName, Match)> {
    let by_name = matcher::find(query, &app.name).map(|m| (MatchedName::Name, m));
    if !app.has_other_file_name() {
        return by_name;
    }
    let by_file = matcher::find(query, &app.file_name).map(|m| (MatchedName::FileName, m));
    match (by_name, by_file) {
        (Some(n), Some(f)) if f.1.rank() < n.1.rank() => Some(f),
        (Some(n), _) => Some(n),
        (None, f) => f,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io;

    use super::*;

    fn launcher(names: &[&str]) -> Launcher {
        Launcher::new(
            names
                .iter()
                .map(|n| AppEntry::new(*n, format!("/Apps/{n}.app")))
                .collect(),
        )
    }

    fn shown(l: &Launcher) -> Vec<&str> {
        l.hits().iter().map(|h| l.app(h).name.as_str()).collect()
    }

    #[test]
    fn empty_query_lists_every_app_by_name_ignoring_case() {
        let l = launcher(&["notes", "Calendar", "Mail"]);
        assert_eq!(shown(&l), ["Calendar", "Mail", "notes"]);
        assert_eq!(l.selected_index(), Some(0));
    }

    #[test]
    fn ranks_name_start_then_word_start_then_middle() {
        // 「co」に対して
        // - Code Studio / Color Picker: 名前の先頭で続けて一致
        // - Clock: 名前の先頭で一致するが、o は飛ばした先
        // - Music Composer: 2 語目の先頭で一致
        // - Tycoon: 単語の途中で一致
        // - Mail: c が無いので出ない
        let mut l = launcher(&[
            "Tycoon",
            "Music Composer",
            "Mail",
            "Clock",
            "Color Picker",
            "Code Studio",
        ]);
        l.set_query("CO");
        assert_eq!(
            shown(&l),
            [
                "Code Studio",
                "Color Picker",
                "Clock",
                "Music Composer",
                "Tycoon"
            ]
        );
        assert_eq!(l.hits()[3].highlights, vec![6..8]);
    }

    #[test]
    fn initials_find_multi_word_names() {
        let mut l = launcher(&["Visual Studio Code", "Voice Memos", "Preview"]);
        l.set_query("vsc");
        assert_eq!(shown(&l), ["Visual Studio Code"]);
        assert_eq!(l.hits()[0].highlights, [0..1, 7..8, 14..15]);
    }

    #[test]
    fn no_hits_leaves_nothing_selected() {
        let mut l = launcher(&["Mail"]);
        l.set_query("zzz");
        assert!(l.hits().is_empty());
        assert_eq!(l.selected_index(), None);
        assert_eq!(l.selected(), None);
    }

    #[test]
    fn selection_moves_and_stops_at_both_ends_and_resets_on_typing() {
        let mut l = launcher(&["A1", "A2", "A3"]);
        l.select_previous();
        assert_eq!(l.selected_index(), Some(0));
        l.select_next();
        l.select_next();
        l.select_next();
        assert_eq!(l.selected().unwrap().name, "A3");

        l.set_query("a");
        assert_eq!(l.selected_index(), Some(0));
    }

    fn localized(apps: &[(&str, &str)]) -> Launcher {
        Launcher::new(
            apps.iter()
                .map(|(name, file)| AppEntry::localized(*name, *file, format!("/Apps/{file}.app")))
                .collect(),
        )
    }

    /// 候補ごとに、表示名と、どちらの名前で一致したか
    fn shown_with_field(l: &Launcher) -> Vec<(&str, MatchedName)> {
        l.hits()
            .iter()
            .map(|h| (l.app(h).name.as_str(), h.matched))
            .collect()
    }

    #[test]
    fn finds_apps_by_either_the_display_name_or_the_file_name() {
        let mut l = localized(&[
            ("計算機", "Calculator"),
            ("システム設定", "System Settings"),
            ("Mail", "Mail"),
        ]);
        l.set_query("計算");
        assert_eq!(shown_with_field(&l), [("計算機", MatchedName::Name)]);
        assert_eq!(l.hits()[0].highlights, vec![0..6]);

        l.set_query("calc");
        assert_eq!(shown_with_field(&l), [("計算機", MatchedName::FileName)]);
        // 強調はファイル名「Calculator」の中の位置
        assert_eq!(l.hits()[0].highlights, vec![0..4]);

        // 表示名とファイル名が同じアプリは、表示名で一致したことにする
        l.set_query("mail");
        assert_eq!(shown_with_field(&l), [("Mail", MatchedName::Name)]);
    }

    #[test]
    fn ranks_each_app_by_the_name_that_matched_better() {
        // 「se」に対して
        // - Settings Hub: 表示名の先頭
        // - システム設定: ファイル名「System Settings」の 2 語目の先頭
        // - Base Camp: 表示名の途中
        let mut l = localized(&[
            ("Base Camp", "Base Camp"),
            ("システム設定", "System Settings"),
            ("Settings Hub", "Settings Hub"),
        ]);
        l.set_query("se");
        assert_eq!(
            shown_with_field(&l),
            [
                ("Settings Hub", MatchedName::Name),
                ("システム設定", MatchedName::FileName),
                ("Base Camp", MatchedName::Name),
            ]
        );
    }

    #[test]
    fn prefers_the_display_name_when_both_match_equally() {
        let mut l = localized(&[("Notes Pro", "Notes")]);
        l.set_query("notes");
        // どちらも名前の先頭で続けて一致する。点数が同じなので、画面に出ている表示名で一致したことにする
        assert_eq!(shown_with_field(&l), [("Notes Pro", MatchedName::Name)]);
    }

    #[test]
    fn kana_query_finds_katakana_display_names() {
        let mut l = localized(&[("カレンダー", "Calendar"), ("計算機", "Calculator")]);
        l.set_query("かれんだー");
        assert_eq!(shown_with_field(&l), [("カレンダー", MatchedName::Name)]);
    }

    #[test]
    fn empty_query_sorts_by_display_name_without_highlights() {
        let l = localized(&[
            ("計算機", "Calculator"),
            ("Mail", "Mail"),
            ("Atlas", "Zeta"),
        ]);
        assert_eq!(
            shown_with_field(&l),
            [
                ("Atlas", MatchedName::Name),
                ("Mail", MatchedName::Name),
                ("計算機", MatchedName::Name)
            ]
        );
        assert!(l.hits().iter().all(|h| h.highlights.is_empty()));
    }

    #[derive(Default)]
    struct FakeOpener {
        opened: RefCell<Vec<AppEntry>>,
    }

    impl Opener for FakeOpener {
        fn open(&self, app: &AppEntry) -> io::Result<()> {
            self.opened.borrow_mut().push(app.clone());
            Ok(())
        }
    }

    struct FakeSource;

    impl AppSource for FakeSource {
        fn apps(&self) -> Vec<AppEntry> {
            vec![AppEntry::new("Notes", "/Apps/Notes.app")]
        }
    }

    #[test]
    fn opens_the_selected_app_through_the_opener() {
        let opener = FakeOpener::default();
        let mut l = Launcher::from_source(&FakeSource);
        let (app, result) = l.open_selected(&opener).unwrap();
        assert_eq!(app.name, "Notes");
        assert!(result.is_ok());
        assert_eq!(opener.opened.borrow().len(), 1);

        l.set_query("x");
        assert!(l.open_selected(&opener).is_none());
        assert_eq!(opener.opened.borrow().len(), 1);
    }
}
