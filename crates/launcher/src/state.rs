//! 検索語・候補・選択位置の状態。
//!
//! 行は上から、計算式の答えの行（[`Launcher::calc`]。あれば 1 行）、アプリの候補（[`Launcher::hits`]）の順に並ぶ。
//! 選択位置（[`Launcher::selected_index`]）はこの並び全体で数える

use std::cmp::Reverse;
use std::ops::Range;
use std::time::SystemTime;

use crate::calc::{self, CalcRow};
use crate::matcher::{self, Match};
use crate::source::{AppEntry, AppSource, Opener};
use crate::usage::Usage;

/// 何も打っていないときに「よく使う」として上に出す数の上限
pub const FREQUENT_LIMIT: usize = 5;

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

/// 選んでいる行。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selected<'a> {
    Calc(&'a CalcRow),
    App(&'a AppEntry),
}

pub struct Launcher {
    apps: Vec<AppEntry>,
    query: String,
    calc: Option<CalcRow>,
    /// 「=」で始めて、計算式としてだけ扱っている
    calc_only: bool,
    hits: Vec<Hit>,
    /// 何も打っていないとき、[`Self::hits`] の先頭の何件が「よく使う」アプリか
    frequent: usize,
    selected: usize,
    usage: Usage,
    /// よく使う度合いを測る時刻。開いている間に並びが勝手に変わらないよう、作ったときに決める
    now: SystemTime,
}

impl Launcher {
    /// 開いた記録の無い状態で作る
    pub fn new(apps: Vec<AppEntry>) -> Self {
        Self::with_usage(apps, Usage::default(), SystemTime::now())
    }

    /// 開いた記録 `usage` を、`now` の時点の度合いで並べ方に使う
    pub fn with_usage(apps: Vec<AppEntry>, usage: Usage, now: SystemTime) -> Self {
        let mut this = Self {
            apps,
            query: String::new(),
            calc: None,
            calc_only: false,
            hits: vec![],
            frequent: 0,
            selected: 0,
            usage,
            now,
        };
        this.refresh();
        this
    }

    pub fn usage(&self) -> &Usage {
        &self.usage
    }

    /// `app` を `now` に開いたことを記録する。並びは変えない（次に開いたときに反映する）
    pub fn record_open(&mut self, app: &AppEntry, now: SystemTime) {
        self.usage.record_open(&app.path, now);
    }

    /// [`Self::hits`] の先頭の何件が「よく使う」アプリか。打っているときは 0
    pub fn frequent_count(&self) -> usize {
        self.frequent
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

    /// 上から並べたアプリの候補。
    /// - 検索語が空なら、よく使うアプリ（[`Self::frequent_count`] 件）をよく使う順に並べ、残りを名前の順に並べる
    /// - 打っているときは、一致の段（名前の先頭 → 単語の先頭 → 途中）ごとに、よく使うものを上にする
    /// - 「=」で始めたときは空
    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    /// 一番上に出す、計算式の答えの行。検索語が計算式でなければ `None`
    pub fn calc(&self) -> Option<&CalcRow> {
        self.calc.as_ref()
    }

    /// 「=」で始めて、計算式としてだけ扱っている（アプリを探していない）か
    pub fn is_calc_only(&self) -> bool {
        self.calc_only
    }

    /// 計算式の答えの行とアプリの候補を合わせた行の数
    pub fn row_count(&self) -> usize {
        usize::from(self.calc.is_some()) + self.hits.len()
    }

    /// アプリの候補の `hit` 番目が、行全体の何番目か
    pub fn row_of_hit(&self, hit: usize) -> usize {
        usize::from(self.calc.is_some()) + hit
    }

    pub fn app(&self, hit: &Hit) -> &AppEntry {
        &self.apps[hit.app]
    }

    /// 選んでいる行が上から何番目か（計算式の答えの行も数える）。行が無ければ `None`
    pub fn selected_index(&self) -> Option<usize> {
        (self.row_count() > 0).then_some(self.selected)
    }

    /// 選んでいる行
    pub fn selected_row(&self) -> Option<Selected<'_>> {
        let i = self.selected_index()?;
        match (&self.calc, i) {
            (Some(row), 0) => Some(Selected::Calc(row)),
            _ => Some(Selected::App(
                self.app(&self.hits[i - usize::from(self.calc.is_some())]),
            )),
        }
    }

    /// 選んでいるアプリ。計算式の答えの行を選んでいるときは `None`
    pub fn selected(&self) -> Option<&AppEntry> {
        match self.selected_row()? {
            Selected::App(app) => Some(app),
            Selected::Calc(_) => None,
        }
    }

    /// 1 つ下を選ぶ。一番下では止まる
    pub fn select_next(&mut self) {
        if self.selected + 1 < self.row_count() {
            self.selected += 1;
        }
    }

    /// 1 つ上を選ぶ。一番上では止まる
    pub fn select_previous(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    /// 行全体の `index` 番目を選ぶ
    pub fn select(&mut self, index: usize) {
        if index < self.row_count() {
            self.selected = index;
        }
    }

    /// 選んでいるアプリを開く。開いたアプリを返す。アプリを選んでいなければ何もせず `None`
    pub fn open_selected(&self, opener: &dyn Opener) -> Option<(AppEntry, std::io::Result<()>)> {
        let app = self.selected()?.clone();
        let result = opener.open(&app);
        Some((app, result))
    }

    fn refresh(&mut self) {
        self.selected = 0;
        let (calc, calc_only) = calc::row_for_query(&self.query);
        self.calc = calc;
        self.calc_only = calc_only;
        if calc_only {
            self.hits.clear();
            self.frequent = 0;
            return;
        }
        let query = &self.query;
        let mut found: Vec<(usize, MatchedName, Match)> = self
            .apps
            .iter()
            .enumerate()
            .filter_map(|(i, app)| best_match(query, app).map(|(which, m)| (i, which, m)))
            .collect();
        let typed = !query.trim().is_empty();
        let usage = |i: usize| self.usage.rank_score(&self.apps[i].path, self.now);
        if typed {
            // 同じ段の中は、よく使う → 一致の点数 → 一致した名前が短い（打った文字が占める割合が大きい）→ 一致した名前の順
            found.sort_by_cached_key(|(i, which, m)| {
                let matched = name_of(&self.apps[*i], *which);
                let (tier, score) = m.rank();
                (
                    tier,
                    Reverse(usage(*i)),
                    score,
                    matched.chars().count(),
                    matched.to_lowercase(),
                    *i,
                )
            });
            self.frequent = 0;
        } else {
            // 名前の順に並べてから、よく使うものを上限まで先頭に移す。度合いが同じなら名前の順
            found.sort_by_cached_key(|(i, _, _)| (self.apps[*i].name.to_lowercase(), *i));
            let mut frequent: Vec<(usize, u64)> = found
                .iter()
                .enumerate()
                .map(|(pos, (i, _, _))| (pos, usage(*i)))
                .filter(|(_, score)| *score > 0)
                .collect();
            frequent.sort_by_key(|(pos, score)| (Reverse(*score), *pos));
            frequent.truncate(FREQUENT_LIMIT);
            let mut top: Vec<usize> = frequent.iter().map(|(pos, _)| *pos).collect();
            self.frequent = top.len();
            let rest: Vec<usize> = (0..found.len()).filter(|p| !top.contains(p)).collect();
            top.extend(rest);
            let mut slots: Vec<Option<(usize, MatchedName, Match)>> =
                found.into_iter().map(Some).collect();
            found = top.into_iter().filter_map(|p| slots[p].take()).collect();
        }
        self.hits = found
            .into_iter()
            .map(|(i, matched, m)| Hit {
                app: i,
                matched,
                highlights: matcher::byte_ranges(name_of(&self.apps[i], matched), &m.positions),
            })
            .collect();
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
    use std::path::Path;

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

    /// 基準の時刻から `days` 日後
    fn day(days: u64) -> SystemTime {
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000 + days * 86_400)
    }

    /// `opens` の (名前, 開いた回数, 何日目に開いたか) の記録を持たせ、28 日目の時点で並べる
    fn with_opens(names: &[&str], opens: &[(&str, u32, u64)]) -> Launcher {
        let mut usage = Usage::default();
        for (name, times, on) in opens {
            for _ in 0..*times {
                usage.record_open(Path::new(&format!("/Apps/{name}.app")), day(*on));
            }
        }
        Launcher::with_usage(
            names
                .iter()
                .map(|n| AppEntry::new(*n, format!("/Apps/{n}.app")))
                .collect(),
            usage,
            day(28),
        )
    }

    #[test]
    fn empty_query_puts_frequent_apps_first_then_the_rest_by_name() {
        // 28 日目の時点の度合い
        // - Notes: 今日 3 回 → 3
        // - Mail: 今日 1 回 → 1
        // - Maps: 28 日前に 3 回 → 0.75（回数は Notes と同じだが古い）
        // - Clock, Books: 開いていない → 名前の順で後ろ
        let l = with_opens(
            &["Clock", "Mail", "Maps", "Notes", "Books"],
            &[("Notes", 3, 28), ("Mail", 1, 28), ("Maps", 3, 0)],
        );
        assert_eq!(shown(&l), ["Notes", "Mail", "Maps", "Books", "Clock"]);
        assert_eq!(l.frequent_count(), 3);
        assert_eq!(l.selected().unwrap().name, "Notes");
    }

    #[test]
    fn frequent_section_is_capped_and_ties_go_by_name() {
        // B〜G の 6 つを今日 1 回ずつ開いた（度合いが同じ）。A は開いていない。
        // 上に出すのは名前の順で B〜F の 5 件（FREQUENT_LIMIT）。上限で外れた G は、開いていない A と一緒に名前の順で下に並ぶ
        let names = ["G", "F", "E", "D", "C", "B", "A"];
        let opens: Vec<(&str, u32, u64)> = names[..6].iter().map(|n| (*n, 1, 28)).collect();
        let l = with_opens(&names, &opens);
        assert_eq!(l.frequent_count(), FREQUENT_LIMIT);
        assert_eq!(shown(&l), ["B", "C", "D", "E", "F", "A", "G"]);
    }

    #[test]
    fn faded_records_do_not_make_an_app_frequent() {
        // 90 日前に 1 回だけ開いた → 1 × 0.5^(90/14) ≈ 0.01 で MIN_SCORE を下回る
        let mut usage = Usage::default();
        usage.record_open(Path::new("/Apps/Zoo.app"), day(0));
        let l = Launcher::with_usage(
            vec![
                AppEntry::new("Zoo", "/Apps/Zoo.app"),
                AppEntry::new("Ant", "/Apps/Ant.app"),
            ],
            usage,
            day(90),
        );
        assert_eq!(l.frequent_count(), 0);
        assert_eq!(shown(&l), ["Ant", "Zoo"]);
    }

    #[test]
    fn typing_keeps_the_tiers_and_puts_frequent_apps_first_within_a_tier() {
        // 「co」に対して、段ごとに並ぶ
        // - 名前の先頭: Code Studio・Color Picker（続けて一致）、Clock（o は飛ばした先）。
        //   Clock をよく開くので、一致の点数が低くても段の中で一番上。次に、たまに開く Color Picker
        // - 単語の先頭: Music Composer。よく開く Tycoon より度合いは低いが、段が上なので先
        // - 途中: Tycoon。どれよりもよく開くが、段は崩さない
        let mut l = with_opens(
            &[
                "Tycoon",
                "Music Composer",
                "Clock",
                "Color Picker",
                "Code Studio",
            ],
            &[("Clock", 3, 28), ("Color Picker", 1, 28), ("Tycoon", 9, 28)],
        );
        l.set_query("co");
        assert_eq!(
            shown(&l),
            [
                "Clock",
                "Color Picker",
                "Code Studio",
                "Music Composer",
                "Tycoon"
            ]
        );
        assert_eq!(l.frequent_count(), 0);

        // 消すと、何も打っていない並びに戻る
        l.set_query("");
        assert_eq!(l.frequent_count(), 3);
        assert_eq!(shown(&l)[..3], ["Tycoon", "Clock", "Color Picker"]);
    }

    #[test]
    fn record_open_updates_usage_without_reordering() {
        let mut l = launcher(&["Ant", "Bee"]);
        let bee = l.apps()[1].clone();
        l.record_open(&bee, day(0));
        assert_eq!(l.usage().get(&bee.path).unwrap().count, 1);
        assert_eq!(shown(&l), ["Ant", "Bee"]);
    }

    fn calc_text(l: &Launcher) -> Option<String> {
        l.calc().map(|row| match row {
            CalcRow::Answer(a) => format!("= {}", a.shown),
            CalcRow::Problem(e) => e.to_string(),
        })
    }

    #[test]
    fn puts_the_answer_above_the_apps_and_selects_it() {
        let mut l = launcher(&["Timer 1", "Mail"]);
        l.set_query("1+1");
        assert_eq!(calc_text(&l).as_deref(), Some("= 2"));
        assert_eq!(l.row_count(), 1 + l.hits().len());
        assert_eq!(l.selected_index(), Some(0));
        assert!(matches!(l.selected_row(), Some(Selected::Calc(_))));
        assert_eq!(l.selected(), None);

        l.set_query("1");
        assert_eq!(calc_text(&l), None);
        assert_eq!(shown(&l), ["Timer 1"]);
        assert_eq!(l.row_of_hit(0), 0);
    }

    #[test]
    fn moves_between_the_answer_and_the_apps() {
        let mut l = launcher(&["Timer (1)"]);
        l.set_query("(1)");
        assert_eq!(calc_text(&l).as_deref(), Some("= 1"));
        assert_eq!(shown(&l), ["Timer (1)"]);
        assert_eq!(l.row_of_hit(0), 1);

        l.select_next();
        assert_eq!(l.selected().unwrap().name, "Timer (1)");
        // 一番下で止まる
        l.select_next();
        assert_eq!(l.selected_index(), Some(1));
        l.select_previous();
        assert!(matches!(l.selected_row(), Some(Selected::Calc(_))));
        l.select(1);
        assert_eq!(l.selected().unwrap().name, "Timer (1)");
    }

    #[test]
    fn equals_prefix_shows_only_the_expression_row() {
        let mut l = launcher(&["Timer 2", "Mail"]);
        l.set_query("=2");
        assert_eq!(calc_text(&l).as_deref(), Some("= 2"));
        assert!(l.hits().is_empty());
        assert_eq!(l.row_count(), 1);
        assert!(l.is_calc_only());

        l.set_query("=ma");
        assert_eq!(
            calc_text(&l).as_deref(),
            Some("2 文字目の「m」は計算に使えません")
        );
        assert!(l.hits().is_empty());
    }

    #[test]
    fn equals_prefix_drops_the_frequent_section_too() {
        // 何も打っていないときは Mail が「よく使う」。「=」で始めると計算の行だけになり、「よく使う」の件数も 0 に戻る
        let mut l = with_opens(&["Mail", "Notes"], &[("Mail", 1, 28)]);
        assert_eq!(l.frequent_count(), 1);
        l.set_query("=1+1");
        assert_eq!(calc_text(&l).as_deref(), Some("= 2"));
        assert!(l.hits().is_empty());
        assert_eq!(l.frequent_count(), 0);
    }

    #[test]
    fn typed_expression_keeps_the_answer_above_the_tiered_apps() {
        // 「10/2」は計算式でもあり、2 つのアプリの名前にも同じ段で一致する。答えの行が一番上、その下はよく開く Timer 10/2 が先
        let mut l = with_opens(&["Alarm 10/2", "Timer 10/2"], &[("Timer 10/2", 2, 28)]);
        l.set_query("10/2");
        assert_eq!(calc_text(&l).as_deref(), Some("= 5"));
        assert_eq!(shown(&l), ["Timer 10/2", "Alarm 10/2"]);
        assert_eq!(l.row_of_hit(0), 1);
    }

    #[test]
    fn does_not_open_an_app_while_the_answer_is_selected() {
        let opener = FakeOpener::default();
        let mut l = launcher(&["Timer 1"]);
        l.set_query("1*1");
        assert!(l.open_selected(&opener).is_none());
        assert!(opener.opened.borrow().is_empty());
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
