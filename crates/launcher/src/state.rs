//! 検索語・候補・選択位置の状態。
//!
//! 行は上から、URL を開く行（[`Launcher::web`] が [`WebRow::Open`]。あれば 1 行）、計算式の答えの行（[`Launcher::calc`]。あれば 1 行）、
//! アプリの候補（[`Launcher::hits`]）、ファイルの候補（[`Launcher::file_hits`]）、ブラウザで検索する行（[`Launcher::web`] が
//! [`WebRow::Search`]。あれば 1 行）の順に並ぶ。選択位置（[`Launcher::selected_index`]）はこの並び全体で数える。
//!
//! アプリの候補には、[`Launcher::enable_system`] を呼んだときだけ、画面のロックなどのシステムの操作（[`SystemAction`]）も混ぜる。
//! 操作もアプリと同じ規則で絞り込み、同じ開いた記録でよく使うものを上に出す。確かめが要る操作は、1 度目の Enter で
//! [`Launcher::confirming`] に入り、2 度目の Enter で行う
//!
//! URL の行と検索の行は、[`Launcher::enable_web`] を呼んだときだけ出す。URL の行は打った文字を開くことがいちばんありそうなので
//! 一番上に置いて選び、検索の行はほかの候補を押しのけないよう一番下に置く。ほかに候補が無いときは、検索の行が唯一の行なので選ばれる
//!
//! ファイルの候補があるときは、アプリの候補を上位 [`FOLDED_APPS_SHOWN`] 件だけ行にし、残りを「ほかのアプリ N 件」の 1 行
//! （[`Selected::MoreApps`]）にまとめる。アプリが多くても、窓をスクロールせずにファイルの上位まで見えるようにするため

use std::cmp::Reverse;
use std::io;
use std::ops::Range;
use std::path::PathBuf;
use std::time::{Instant, SystemTime};

use crate::calc::{self, CalcRow};
use crate::files::{FileHit, FileLookup};
use crate::matcher::{self, Match};
use crate::source::{AppEntry, AppSource, Opener};
use crate::system::{self, SystemAction, SystemRunner};
use crate::usage::Usage;
use crate::web::{self, BrowserOpener, WebRow};

/// 何も打っていないときに「よく使う」として上に出す数の上限
pub const FREQUENT_LIMIT: usize = 5;

/// ファイルの候補があるときに、まとめずに出すアプリの候補の数
pub const FOLDED_APPS_SHOWN: usize = 5;

/// 打った文字が、アプリのどちらの名前に一致したか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchedName {
    /// 表示名（[`AppEntry::name`]）。何も打っていないときと、表示名とファイル名が同じアプリもこちら
    Name,
    /// ファイル名（[`AppEntry::file_name`]）
    FileName,
    /// システムの操作の別名（[`SystemAction::aliases`] の何番目か）
    Alias(usize),
}

/// 候補が指すもの。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// [`Launcher::apps`] の何番目か
    App(usize),
    System(SystemAction),
}

/// 候補 1 件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub target: Target,
    pub matched: MatchedName,
    /// 一致したほうの名前のうち、強調するバイトの範囲
    pub highlights: Vec<Range<usize>>,
}

/// 選んでいる行。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selected<'a> {
    Calc(&'a CalcRow),
    App(&'a AppEntry),
    /// システムの操作の行
    System(SystemAction),
    File(&'a FileHit),
    /// アプリの候補の残りをまとめた「ほかのアプリ N 件」の行。中身はまとめたアプリの数
    MoreApps(usize),
    /// URL を開く行か、ブラウザで検索する行
    Web(&'a WebRow),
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
    /// ファイルも探すときだけ `Some`（[`Self::enable_files`]）
    files: Option<FileLookup>,
    /// 「ほかのアプリ N 件」の行を開いて、アプリの候補を全部出している。打ち直すと閉じる
    apps_expanded: bool,
    /// ファイルが 0 件になっても、アプリをまとめたままにする。「ほかのアプリ」の行を選んでいる間に結果が届いたときに立てる。
    /// 打ち直すと下ろす
    keep_folded: bool,
    /// URL を開く行と検索の行を出すときだけ `Some`。中身は検索の URL の雛形（[`Self::enable_web`]）
    search_template: Option<String>,
    /// 今の検索語で出す、URL を開く行か検索の行
    web: Option<WebRow>,
    /// 打ち直してから、利用者が ↑↓ やクリックで選ぶ行を動かした。打ち直すと下ろす
    moved: bool,
    /// システムの操作も候補に混ぜる（[`Self::enable_system`]）
    system: bool,
    /// 1 度目の Enter を押して、確かめている操作。打ち直す・選ぶ行を動かすと下ろす
    confirming: Option<SystemAction>,
}

/// 操作の行で Enter を押した結果。
pub enum SystemStep {
    /// 確かめが要るので、まだ行わずに問いを出す
    Asking(SystemAction),
    /// 始めた。終わり（失敗）は [`system::SystemRun`] で後から届く
    Started(SystemAction, system::SystemRun),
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
            files: None,
            apps_expanded: false,
            keep_folded: false,
            search_template: None,
            web: None,
            moved: false,
            system: false,
            confirming: None,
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

    /// 操作 `action` を `now` に行ったことを記録する。アプリと同じ記録に入れ、よく使う度合いを同じ規則で測る
    pub fn record_system(&mut self, action: SystemAction, now: SystemTime) {
        self.usage.record_open(&action.usage_key(), now);
    }

    /// 画面のロック・スリープなどのシステムの操作を、アプリの候補に混ぜて出すようにする
    pub fn enable_system(&mut self) {
        self.system = true;
        self.refresh();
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

    /// ファイルも探すようにする。`home` は、ファイルの置き場所を `~` から書き、`~/Library` をファイルの候補から外すため
    pub fn enable_files(&mut self, home: Option<PathBuf>) {
        self.files = Some(FileLookup::new(home));
        self.refresh_files(Instant::now());
    }

    /// URL を開く行と、ブラウザで検索する行を出すようにする。検索の URL は `search_template` の
    /// [`web::QUERY_MARK`] を打った言葉に置き換えて作る
    pub fn enable_web(&mut self, search_template: impl Into<String>) {
        self.search_template = Some(search_template.into());
        self.refresh();
    }

    /// 今の検索語で出す、URL を開く行（一番上）か、ブラウザで検索する行（一番下）。出さないときは `None`
    pub fn web(&self) -> Option<&WebRow> {
        self.web.as_ref()
    }

    /// URL を開く行が、行全体の何番目か。出していなければ `None`
    pub fn row_of_url(&self) -> Option<usize> {
        matches!(self.web, Some(WebRow::Open(_))).then_some(0)
    }

    /// 計算式の答えの行が、行全体の何番目か。出していなければ `None`
    pub fn row_of_calc(&self) -> Option<usize> {
        self.calc
            .is_some()
            .then(|| usize::from(self.row_of_url().is_some()))
    }

    /// ブラウザで検索する行が、行全体の何番目か（いつも一番下）。出していなければ `None`
    pub fn row_of_search(&self) -> Option<usize> {
        matches!(self.web, Some(WebRow::Search(_)))
            .then(|| self.row_of_file(self.file_hits().len()))
    }

    /// アプリ・ファイル・計算式の答えの候補が 1 件でもあるか。URL の行・検索の行・「ほかのアプリ」の行は数えない
    pub fn has_candidates(&self) -> bool {
        self.calc.is_some() || !self.hits.is_empty() || !self.file_hits().is_empty()
    }

    /// アプリの候補より上に置く行（URL の行と計算式の答えの行）の数
    fn head_rows(&self) -> usize {
        usize::from(self.row_of_url().is_some()) + usize::from(self.calc.is_some())
    }

    /// 検索語を変える。選択は一番上の候補に戻す
    pub fn set_query(&mut self, query: &str) {
        self.set_query_at(query, Instant::now());
    }

    /// 検索語を `now` に変える。ファイルを引くなら、引き始めてよい時刻を返す（その時刻に [`Self::poll_files`] を呼ぶ）。
    /// ファイルを引くのは、[`crate::files::MIN_QUERY_CHARS`] 文字以上で、計算式でも「=」で始めたのでもないとき
    pub fn set_query_at(&mut self, query: &str, now: Instant) -> Option<Instant> {
        if self.query == query {
            return None;
        }
        self.query = query.to_string();
        self.refresh();
        self.refresh_files(now)
    }

    fn refresh_files(&mut self, now: Instant) -> Option<Instant> {
        let searchable = !self.calc_only && !calc::looks_like_expression(&self.query);
        self.files.as_mut()?.set_query(&self.query, searchable, now)
    }

    /// 引き始めてよい時刻を過ぎていれば、ファイルを引く検索語を返す
    pub fn poll_files(&mut self, now: Instant) -> Option<String> {
        self.files.as_mut()?.poll(now)
    }

    /// `query` でファイルを引いた結果が届いた。今の検索語と違えば捨てて `false` を返す。
    /// ファイルの行を選んでいたときは、同じファイルが新しい候補にもあればそれを選び続け、無ければファイルの先頭を選ぶ。
    /// 結果が届いた瞬間に Enter を押しても、選んでいなかったファイルを開かないため
    pub fn deliver_files(&mut self, query: &str, result: io::Result<Vec<PathBuf>>) -> bool {
        let selected_file = match self.selected_row() {
            Some(Selected::File(f)) => Some(f.path.clone()),
            _ => None,
        };
        let selected_hit = self.selected_hit();
        let on_more_apps = matches!(self.selected_row(), Some(Selected::MoreApps(_)));
        let on_search = matches!(self.selected_row(), Some(Selected::Web(WebRow::Search(_))));
        let Some(files) = self.files.as_mut() else {
            return false;
        };
        if !files.deliver(query, result) {
            return false;
        }
        // 届いたファイルでアプリをまとめると、選んでいたアプリが「ほかのアプリ」の中に隠れることがある。
        // アプリを順に見ている途中なので、まとめずに全部出したままにして、選んでいる行を見えるままにする
        if selected_hit.is_some_and(|hit| hit >= self.shown_hit_count()) {
            self.apps_expanded = true;
        }
        // 「ほかのアプリ」の行を選んでいる間にファイルが 0 件で届いても、まとめを解かない。解くと同じ位置にアプリが来て、
        // 届いた瞬間の Enter で、選んでいなかったアプリを開いてしまう
        if on_more_apps {
            self.keep_folded = true;
        }
        if let Some(path) = selected_file {
            let first = self.row_of_file(0);
            let at = self.file_hits().iter().position(|f| f.path == path);
            self.selected = match (at, self.file_hits().is_empty()) {
                (Some(i), _) => first + i,
                (None, false) => first,
                // ファイルが無くなったら、その上の行（アプリなど）を選ぶ。上に何も無ければ一番上（検索の行があればそれ）
                (None, true) => self.row_of_file(0).saturating_sub(1),
            };
        }
        // 自分で動かして検索の行を選んでいる間にファイルが届いても、検索の行を選び続ける。届いた瞬間の Enter で、選んでいなかったファイルを開かないため。
        // ほかに行が無くて検索の行が選ばれていただけのときは、一番上（届いたファイルの 1 件目）を選ぶ。ファイルを探していた人が、
        // 届いたファイルまで ↑ で戻らずに済むようにするため
        if on_search
            && self.moved
            && let Some(row) = self.row_of_search()
        {
            self.selected = row;
        }
        true
    }

    /// 上から並べたファイルの候補。アプリの候補の下に出す
    pub fn file_hits(&self) -> &[FileHit] {
        self.files.as_ref().map_or(&[], |f| f.hits())
    }

    /// 今の検索語でファイルを引く（引いた）か。偽なら「ファイル」の見出しを出さない
    pub fn files_active(&self) -> bool {
        self.files.as_ref().is_some_and(|f| f.is_active())
    }

    /// ファイルを引くのを待っているか、引いている途中か
    pub fn files_searching(&self) -> bool {
        self.files.as_ref().is_some_and(|f| f.is_searching())
    }

    /// ファイルの候補の `file` 番目が、行全体の何番目か
    pub fn row_of_file(&self, file: usize) -> usize {
        self.head_rows() + self.shown_hit_count() + usize::from(self.folded_count() > 0) + file
    }

    /// アプリの候補のうち、1 件ずつ行にして出す数。[`Self::hits`] の先頭からこの数だけを出す
    pub fn shown_hit_count(&self) -> usize {
        if self.folds_apps() {
            FOLDED_APPS_SHOWN
        } else {
            self.hits.len()
        }
    }

    /// 「ほかのアプリ N 件」の行にまとめているアプリの数。まとめていなければ 0
    pub fn folded_count(&self) -> usize {
        self.hits.len() - self.shown_hit_count()
    }

    /// 「ほかのアプリ N 件」の行が、行全体の何番目か。まとめていなければ `None`
    pub fn row_of_more_apps(&self) -> Option<usize> {
        (self.folded_count() > 0).then(|| self.row_of_hit(self.shown_hit_count()))
    }

    /// 「ほかのアプリ N 件」の行を開き、アプリの候補を全部出す。まとめていなければ何もせず `false`。
    /// 選択位置は動かさない。開いた後は、まとめていたアプリの 1 件目を選んでいることになる
    pub fn expand_apps(&mut self) -> bool {
        if self.folded_count() == 0 {
            return false;
        }
        self.apps_expanded = true;
        true
    }

    /// ファイルの候補が 1 件以上あり（[`Self::keep_folded`] のときは 0 件でも）、アプリの候補が [`FOLDED_APPS_SHOWN`] 件より多く、まだ開いていないとき、アプリをまとめる。
    /// 1 件だけ余るときも同じ規則でまとめる（行の数は同じになるが、「上位 5 件」という見え方をいつも同じにする）
    fn folds_apps(&self) -> bool {
        !self.apps_expanded
            && (self.keep_folded || !self.file_hits().is_empty())
            && self.hits.len() > FOLDED_APPS_SHOWN
    }

    /// 選んでいるアプリの行が、アプリの候補の何番目か
    fn selected_hit(&self) -> Option<usize> {
        match self.selected_row()? {
            Selected::App(_) | Selected::System(_) => Some(self.selected - self.head_rows()),
            _ => None,
        }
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

    /// URL の行・計算式の答えの行・アプリの候補・「ほかのアプリ」の行・ファイルの候補・検索の行を合わせた行の数
    pub fn row_count(&self) -> usize {
        self.row_of_file(self.file_hits().len()) + usize::from(self.row_of_search().is_some())
    }

    /// アプリの候補の `hit` 番目が、行全体の何番目か
    pub fn row_of_hit(&self, hit: usize) -> usize {
        self.head_rows() + hit
    }

    /// 候補が指すアプリ。システムの操作なら `None`
    pub fn app(&self, hit: &Hit) -> Option<&AppEntry> {
        match hit.target {
            Target::App(i) => Some(&self.apps[i]),
            Target::System(_) => None,
        }
    }

    /// 候補の行に出す名前（アプリの表示名か、操作の名前）
    pub fn hit_name(&self, hit: &Hit) -> &str {
        match hit.target {
            Target::App(i) => &self.apps[i].name,
            Target::System(action) => action.name(),
        }
    }

    /// 選んでいる行が上から何番目か（URL の行・計算式の答えの行・検索の行も数える）。行が無ければ `None`
    pub fn selected_index(&self) -> Option<usize> {
        (self.row_count() > 0).then_some(self.selected)
    }

    /// 選んでいる行
    pub fn selected_row(&self) -> Option<Selected<'_>> {
        let i = self.selected_index()?;
        if self.row_of_url() == Some(i) || self.row_of_search() == Some(i) {
            return self.web.as_ref().map(Selected::Web);
        }
        if let (Some(row), true) = (&self.calc, self.row_of_calc() == Some(i)) {
            return Some(Selected::Calc(row));
        }
        let first_file = self.row_of_file(0);
        if i >= first_file {
            return self.file_hits().get(i - first_file).map(Selected::File);
        }
        if self.row_of_more_apps() == Some(i) {
            return Some(Selected::MoreApps(self.folded_count()));
        }
        Some(match self.hits[i - self.head_rows()].target {
            Target::App(app) => Selected::App(&self.apps[app]),
            Target::System(action) => Selected::System(action),
        })
    }

    /// 選んでいるアプリ。計算式の答えの行やファイルの行を選んでいるときは `None`
    pub fn selected(&self) -> Option<&AppEntry> {
        match self.selected_row()? {
            Selected::App(app) => Some(app),
            Selected::Calc(_)
            | Selected::File(_)
            | Selected::MoreApps(_)
            | Selected::Web(_)
            | Selected::System(_) => None,
        }
    }

    /// 選んでいるファイル。ファイルの行を選んでいなければ `None`
    pub fn selected_file(&self) -> Option<&FileHit> {
        match self.selected_row()? {
            Selected::File(file) => Some(file),
            _ => None,
        }
    }

    /// 1 つ下を選ぶ。一番下では止まる
    pub fn select_next(&mut self) {
        self.moved = true;
        if self.selected + 1 < self.row_count() {
            self.move_to(self.selected + 1);
        }
    }

    /// 1 つ上を選ぶ。一番上では止まる
    pub fn select_previous(&mut self) {
        self.moved = true;
        self.move_to(self.selected.saturating_sub(1));
    }

    /// 行全体の `index` 番目を選ぶ
    pub fn select(&mut self, index: usize) {
        if index < self.row_count() {
            self.moved = true;
            self.move_to(index);
        }
    }

    /// 選ぶ行を変える。別の行に移ったら、確かめていた操作をやめる。確かめている行を選び直しただけ（クリックの 2 度目など）ならやめない
    fn move_to(&mut self, index: usize) {
        if index != self.selected {
            self.confirming = None;
        }
        self.selected = index;
    }

    /// 1 度目の Enter を押して、確かめている操作。確かめていないか、選んでいる行がその操作でなくなっていれば `None`
    pub fn confirming(&self) -> Option<SystemAction> {
        let action = self.confirming?;
        (self.selected_row() == Some(Selected::System(action))).then_some(action)
    }

    /// 確かめていた操作をやめる。確かめていなければ何もせず `false`
    pub fn cancel_confirmation(&mut self) -> bool {
        let active = self.confirming().is_some();
        self.confirming = None;
        active
    }

    /// 選んでいる操作を始める。確かめが要る操作は、1 度目は [`SystemStep::Asking`] を返して確かめる状態にし、
    /// 確かめている間にもう一度呼ぶと行う。操作の行を選んでいなければ何もせず `None`。
    /// 開いた記録は付けない（行えたときに呼び出し側が [`Self::record_system`] で付ける）
    pub fn run_selected_system(&mut self, runner: &dyn SystemRunner) -> Option<SystemStep> {
        let Some(Selected::System(action)) = self.selected_row() else {
            return None;
        };
        if action.needs_confirmation() && self.confirming() != Some(action) {
            self.confirming = Some(action);
            return Some(SystemStep::Asking(action));
        }
        self.confirming = None;
        Some(SystemStep::Started(action, runner.run(action)))
    }

    /// 選んでいるアプリを開く。開いたアプリを返す。アプリを選んでいなければ何もせず `None`
    pub fn open_selected(&self, opener: &dyn Opener) -> Option<(AppEntry, std::io::Result<()>)> {
        let app = self.selected()?.clone();
        let result = opener.open(&app);
        Some((app, result))
    }

    /// URL の行か検索の行を選んでいれば、その URL をブラウザで開く。開いた行と URL を返す。選んでいなければ何もせず `None`
    pub fn open_selected_web(
        &self,
        opener: &dyn BrowserOpener,
    ) -> Option<(WebRow, String, io::Result<()>)> {
        let Some(Selected::Web(row)) = self.selected_row() else {
            return None;
        };
        let url = row.url(self.search_template.as_deref()?);
        let result = opener.open_url(&url);
        Some((row.clone(), url, result))
    }

    fn refresh(&mut self) {
        self.selected = 0;
        self.moved = false;
        self.confirming = None;
        self.apps_expanded = false;
        self.keep_folded = false;
        let (calc, calc_only) = calc::row_for_query(&self.query);
        self.calc = calc;
        self.calc_only = calc_only;
        // 「=」で始めたときは計算だけをする。計算式に見える文字では、検索の行を出さない（[`web::row_for_query`]）
        self.web = match &self.search_template {
            Some(_) if !calc_only => {
                web::row_for_query(&self.query, calc::looks_like_expression(&self.query))
            }
            _ => None,
        };
        if calc_only {
            self.hits.clear();
            self.frequent = 0;
            return;
        }
        let query = &self.query;
        let mut found: Vec<(Target, MatchedName, Match)> = self
            .apps
            .iter()
            .enumerate()
            .filter_map(|(i, app)| {
                best_match(query, app).map(|(which, m)| (Target::App(i), which, m))
            })
            .collect();
        if self.system {
            found.extend(SystemAction::ALL.into_iter().filter_map(|action| {
                system::best_match(query, action)
                    .map(|(which, m)| (Target::System(action), which, m))
            }));
        }
        let typed = !query.trim().is_empty();
        let usage = |t: Target| match t {
            Target::App(i) => self.usage.rank_score(&self.apps[i].path, self.now),
            Target::System(action) => self.usage.rank_score(&action.usage_key(), self.now),
        };
        // 名前が同じときの並びを決めるための順番。アプリが先、操作は一覧の順
        let order = |t: Target| match t {
            Target::App(i) => i,
            Target::System(action) => {
                self.apps.len()
                    + SystemAction::ALL
                        .iter()
                        .position(|a| *a == action)
                        .unwrap_or(0)
            }
        };
        if typed {
            // 同じ段の中は、よく使う → 一致の点数 → 一致した名前が短い（打った文字が占める割合が大きい）→ 一致した名前の順
            found.sort_by_cached_key(|(t, which, m)| {
                let matched = self.matched_text(*t, *which);
                let (tier, score) = m.rank();
                (
                    tier,
                    Reverse(usage(*t)),
                    score,
                    matched.chars().count(),
                    matched.to_lowercase(),
                    order(*t),
                )
            });
            self.frequent = 0;
        } else {
            // 名前の順に並べてから、よく使うものを上限まで先頭に移す。度合いが同じなら名前の順
            found.sort_by_cached_key(|(t, _, _)| {
                (
                    self.matched_text(*t, MatchedName::Name).to_lowercase(),
                    order(*t),
                )
            });
            let mut frequent: Vec<(usize, u64)> = found
                .iter()
                .enumerate()
                .map(|(pos, (t, _, _))| (pos, usage(*t)))
                .filter(|(_, score)| *score > 0)
                .collect();
            frequent.sort_by_key(|(pos, score)| (Reverse(*score), *pos));
            frequent.truncate(FREQUENT_LIMIT);
            let mut top: Vec<usize> = frequent.iter().map(|(pos, _)| *pos).collect();
            self.frequent = top.len();
            let rest: Vec<usize> = (0..found.len()).filter(|p| !top.contains(p)).collect();
            top.extend(rest);
            let mut slots: Vec<Option<(Target, MatchedName, Match)>> =
                found.into_iter().map(Some).collect();
            found = top.into_iter().filter_map(|p| slots[p].take()).collect();
        }
        self.hits = found
            .into_iter()
            .map(|(target, matched, m)| Hit {
                target,
                matched,
                highlights: matcher::byte_ranges(self.matched_text(target, matched), &m.positions),
            })
            .collect();
    }

    /// 候補 `target` の、`which` の名前
    fn matched_text(&self, target: Target, which: MatchedName) -> &str {
        match target {
            Target::App(i) => name_of(&self.apps[i], which),
            Target::System(action) => system::label(action, which),
        }
    }
}

fn name_of(app: &AppEntry, which: MatchedName) -> &str {
    match which {
        MatchedName::Name | MatchedName::Alias(_) => &app.name,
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
        l.hits().iter().map(|h| l.hit_name(h)).collect()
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
            .map(|h| (l.hit_name(h), h.matched))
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

    /// `now` に `query` と打ち、待ち時間の後に `files`（ホーム `/h` の下の相対パス）が索引から届いたことにする
    fn type_and_deliver(l: &mut Launcher, query: &str, files: &[&str], now: Instant) {
        let due = l.set_query_at(query, now).expect("ファイルを引く検索語");
        let asked = l.poll_files(due).expect("待ち時間の後に引く");
        assert_eq!(asked, query);
        let paths = files
            .iter()
            .map(|f| PathBuf::from(format!("/h/{f}")))
            .collect();
        assert!(l.deliver_files(&asked, Ok(paths)));
    }

    fn with_home(names: &[&str]) -> Launcher {
        let mut l = launcher(names);
        l.enable_files(Some(PathBuf::from("/h")));
        l
    }

    fn file_names(l: &Launcher) -> Vec<&str> {
        l.file_hits().iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn file_rows_come_after_the_app_rows() {
        let mut l = with_home(&["Notes", "Numbers"]);
        type_and_deliver(&mut l, "no", &["Documents/notes.txt"], Instant::now());
        assert_eq!(shown(&l), ["Notes"]);
        assert_eq!(file_names(&l), ["notes.txt"]);
        assert_eq!(l.row_count(), 2);
        assert_eq!(l.row_of_file(0), 1);
        l.select_next();
        assert!(matches!(l.selected_row(), Some(Selected::File(f)) if f.name == "notes.txt"));
        assert_eq!(l.selected(), None);
        assert_eq!(l.selected_file().unwrap().name, "notes.txt");
        // 一番下で止まる
        l.select_next();
        assert_eq!(l.selected_index(), Some(1));
    }

    #[test]
    fn only_files_can_match() {
        let mut l = with_home(&["Mail"]);
        type_and_deliver(&mut l, "見積", &["Documents/見積書.pdf"], Instant::now());
        assert!(l.hits().is_empty());
        assert_eq!(l.selected_file().unwrap().name, "見積書.pdf");
    }

    #[test]
    fn does_not_search_files_for_short_queries_or_expressions() {
        let now = Instant::now();
        let mut l = with_home(&["Timer 10-2"]);
        // 1 文字
        assert_eq!(l.set_query_at("n", now), None);
        assert!(!l.files_active());
        // 計算式（答えが出る式・打ちかけの式・アプリの名前にも一致する式）
        for q in ["1+1", "(1200+34", "10-2"] {
            assert_eq!(l.set_query_at(q, now), None, "{q}");
            assert!(!l.files_active(), "{q}");
            assert!(!l.files_searching(), "{q}");
        }
        // 「=」で始めた
        assert_eq!(l.set_query_at("=ab", now), None);
        assert!(!l.files_active());
        // 2 文字の名前なら引く
        assert!(l.set_query_at("ti", now).is_some());
        assert!(l.files_active());
        assert!(l.files_searching());
    }

    #[test]
    fn switching_to_an_expression_clears_the_files() {
        let now = Instant::now();
        let mut l = with_home(&[]);
        type_and_deliver(&mut l, "12", &["Documents/12月.txt"], now);
        assert_eq!(file_names(&l), ["12月.txt"]);
        l.set_query_at("12+", now);
        l.set_query_at("12+3", now);
        assert!(l.file_hits().is_empty());
        assert_eq!(l.row_count(), 1);
    }

    #[test]
    fn keeps_the_selected_file_when_new_results_arrive() {
        let now = Instant::now();
        let mut l = with_home(&[]);
        type_and_deliver(
            &mut l,
            "re",
            &["a/report.pdf", "a/read.md", "a/rest.txt"],
            now,
        );
        assert_eq!(file_names(&l), ["read.md", "rest.txt", "report.pdf"]);
        l.select(1);
        // 同じ検索語の結果がもう一度届き、並びが変わった。選んでいた rest.txt を選び続ける
        assert!(l.deliver_files("re", Ok(vec!["/h/a/rest.txt".into(), "/h/a/re.txt".into()])));
        assert_eq!(file_names(&l), ["re.txt", "rest.txt"]);
        assert_eq!(l.selected_file().unwrap().name, "rest.txt");
        // 選んでいたファイルが無くなったら、ファイルの先頭を選ぶ
        assert!(l.deliver_files("re", Ok(vec!["/h/a/red.txt".into()])));
        assert_eq!(l.selected_file().unwrap().name, "red.txt");
        // ファイルが 1 つも無くなったら、残った行の一番下を選ぶ（行が無ければ選ばない）
        assert!(l.deliver_files("re", Ok(vec![])));
        assert_eq!(l.selected_index(), None);
    }

    #[test]
    fn app_selection_is_untouched_by_arriving_files() {
        let now = Instant::now();
        let mut l = with_home(&["Reader", "Recorder"]);
        let due = l.set_query_at("re", now).unwrap();
        l.select_next();
        assert_eq!(l.selected().unwrap().name, "Recorder");
        l.poll_files(due);
        assert!(l.deliver_files("re", Ok(vec!["/h/report.pdf".into()])));
        assert_eq!(l.selected().unwrap().name, "Recorder");
    }

    #[test]
    fn drops_file_results_for_an_older_query() {
        let now = Instant::now();
        let mut l = with_home(&[]);
        let due = l.set_query_at("re", now).unwrap();
        assert_eq!(l.poll_files(due).as_deref(), Some("re"));
        l.set_query_at("rep", due);
        assert!(!l.deliver_files("re", Ok(vec!["/h/read.md".into()])));
        assert!(l.file_hits().is_empty());
        assert!(l.files_searching());
    }

    #[test]
    fn does_not_search_files_unless_enabled() {
        let mut l = launcher(&["Notes"]);
        assert_eq!(l.set_query_at("notes", Instant::now()), None);
        assert!(!l.files_active());
        assert!(!l.deliver_files("notes", Ok(vec!["/h/notes.txt".into()])));
        assert_eq!(l.row_count(), 1);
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

    /// 「no」と打つと、名前の先頭で一致する 8 件。同じ段・同じ長さなので、名前の順（No1 … No8）に並ぶ
    const EIGHT_APPS: [&str; 8] = ["No1", "No2", "No3", "No4", "No5", "No6", "No7", "No8"];

    fn eight_apps() -> Launcher {
        with_home(&EIGHT_APPS)
    }

    #[test]
    fn folds_apps_beyond_five_when_files_are_found() {
        // アプリ 8 件・ファイル 2 件。行は アプリ 5 件 →「ほかのアプリ 3 件」→ ファイル 2 件 の 8 行
        let mut l = eight_apps();
        type_and_deliver(
            &mut l,
            "no",
            &["Documents/notes.txt", "Documents/novel.md"],
            Instant::now(),
        );
        assert_eq!(l.hits().len(), 8, "まとめる前の件数はそのまま");
        assert_eq!(l.shown_hit_count(), FOLDED_APPS_SHOWN);
        assert_eq!(l.folded_count(), 3);
        assert_eq!(l.row_of_more_apps(), Some(5));
        assert_eq!(l.row_of_file(0), 6);
        assert_eq!(l.row_count(), 8);

        // ↓ を 5 回で「ほかのアプリ」の行。もう 1 回でファイルの先頭
        for _ in 0..5 {
            l.select_next();
        }
        assert_eq!(l.selected_row(), Some(Selected::MoreApps(3)));
        assert_eq!(l.selected(), None);
        assert_eq!(l.selected_file(), None);
        l.select_next();
        assert_eq!(l.selected_file().unwrap().name, file_names(&l)[0]);
    }

    #[test]
    fn expanding_shows_every_app_and_keeps_the_cursor_on_the_first_folded_app() {
        let mut l = eight_apps();
        type_and_deliver(&mut l, "no", &["Documents/notes.txt"], Instant::now());
        l.select(5);
        assert!(l.expand_apps());
        // 開くと 8 件全部が行になり、「ほかのアプリ」の行は無くなる。選んでいた位置には、まとめていた 1 件目（No6）が来る
        assert_eq!(l.shown_hit_count(), 8);
        assert_eq!(l.folded_count(), 0);
        assert_eq!(l.row_of_more_apps(), None);
        assert_eq!(l.selected().unwrap().name, "No6");
        assert_eq!(l.row_of_file(0), 8);
        assert_eq!(l.row_count(), 9);
        // もう開いているので、2 回目は何もしない
        assert!(!l.expand_apps());
    }

    #[test]
    fn typing_again_folds_the_apps_again() {
        let now = Instant::now();
        let mut l = eight_apps();
        type_and_deliver(&mut l, "no", &["Documents/notes.txt"], now);
        assert!(l.expand_apps());
        // 「no」→「no 」のように打ち直すと、まとめた行は閉じた状態に戻る（届くまでの間も、残したファイルの候補でまとめる）
        l.set_query_at("No", now);
        assert_eq!(l.folded_count(), 3);
        assert_eq!(l.selected_index(), Some(0));
    }

    #[test]
    fn does_not_fold_without_file_hits() {
        let now = Instant::now();
        let mut l = eight_apps();
        // まだ引いていない（待ち時間の途中）
        let due = l.set_query_at("no", now).unwrap();
        assert!(l.file_hits().is_empty());
        assert_eq!(l.folded_count(), 0);
        assert_eq!(l.row_count(), 8);
        // 引いたが 0 件
        let asked = l.poll_files(due).unwrap();
        assert!(l.deliver_files(&asked, Ok(vec![])));
        assert_eq!(l.folded_count(), 0);
        assert_eq!(l.row_count(), 8);
        assert!(!l.expand_apps(), "まとめていなければ開くものも無い");
        // ファイルを探さない（ファイルの検索を有効にしていない）
        let mut plain = launcher(&EIGHT_APPS);
        plain.set_query("no");
        assert_eq!(plain.folded_count(), 0);
    }

    #[test]
    fn does_not_fold_an_expression() {
        // 「t1」に一致するアプリ 6 件とファイル 1 件でまとめた後、計算式「1+0」に打ち直す。
        // 計算式ではファイルを引かず候補も消すので、答えの行の下にアプリ 6 件を全部出す
        // 名前に「1+0」を含めて、計算式に打ち直してもアプリの候補に残るようにする
        let names = ["T1+0", "T1+0a", "T1+0b", "T1+0c", "T1+0d", "T1+0e"];
        let mut l = with_home(&names);
        type_and_deliver(&mut l, "t1", &["Documents/t1.txt"], Instant::now());
        assert_eq!(l.folded_count(), 1);
        l.set_query("1+0");
        assert!(l.calc().is_some());
        assert!(l.file_hits().is_empty());
        assert_eq!(l.hits().len(), 6);
        assert_eq!(l.folded_count(), 0);
        assert_eq!(l.row_count(), 1 + 6);
    }

    #[test]
    fn five_apps_or_fewer_are_never_folded() {
        let mut l = with_home(&["No1", "No2", "No3", "No4", "No5"]);
        type_and_deliver(&mut l, "no", &["Documents/notes.txt"], Instant::now());
        assert_eq!(l.folded_count(), 0);
        assert_eq!(l.row_of_more_apps(), None);
        assert_eq!(l.row_of_file(0), 5);
    }

    #[test]
    fn keeps_a_selected_hidden_app_visible_when_files_arrive() {
        // ファイルが届く前に 7 件目のアプリを選んでいた。届いてまとめると隠れるので、まとめずに全部出したままにする
        let now = Instant::now();
        let mut l = eight_apps();
        let due = l.set_query_at("no", now).unwrap();
        l.select(6);
        let asked = l.poll_files(due).unwrap();
        assert!(l.deliver_files(&asked, Ok(vec!["/h/Documents/notes.txt".into()])));
        assert_eq!(l.folded_count(), 0);
        assert_eq!(l.selected().unwrap().name, "No7");

        // 上位 5 件の中を選んでいたときは、まとめても選んだアプリはそのまま見えている
        let mut l = eight_apps();
        let due = l.set_query_at("no", now).unwrap();
        l.select(2);
        let asked = l.poll_files(due).unwrap();
        assert!(l.deliver_files(&asked, Ok(vec!["/h/Documents/notes.txt".into()])));
        assert_eq!(l.folded_count(), 3);
        assert_eq!(l.selected().unwrap().name, "No3");
    }

    #[test]
    fn keeps_the_folded_row_when_no_files_arrive_while_it_is_selected() {
        // 「no」でまとめた後「No」に打ち直す。届くまでは前のファイルが残るのでまとめたまま。「ほかのアプリ」の行を選んだところへ 0 件が届く
        let now = Instant::now();
        let mut l = eight_apps();
        type_and_deliver(&mut l, "no", &["Documents/notes.txt"], now);
        let due = l.set_query_at("No", now).unwrap();
        l.select(5);
        assert_eq!(l.selected_row(), Some(Selected::MoreApps(3)));
        let asked = l.poll_files(due).unwrap();
        assert!(l.deliver_files(&asked, Ok(vec![])));
        // まとめを解かず、「ほかのアプリ」の行を選んだまま。届いた瞬間の Enter でアプリを開かない
        assert!(l.file_hits().is_empty());
        assert_eq!(l.selected_row(), Some(Selected::MoreApps(3)));
        assert_eq!(l.selected(), None);
        // 開けば全部出る
        assert!(l.expand_apps());
        assert_eq!(l.folded_count(), 0);
        // 打ち直すと、ファイルが無いので全部出す（基準 2 のとおり）
        l.set_query_at("no", now);
        assert_eq!(l.folded_count(), 0);
    }

    // --- URL を開く行とブラウザで検索する行 ---

    const TEMPLATE: &str = "https://search.example.com/?q={query}";

    fn with_web(names: &[&str]) -> Launcher {
        let mut l = launcher(names);
        l.enable_web(TEMPLATE);
        l
    }

    /// ブラウザで開こうとした URL を覚える偽物
    #[derive(Default)]
    struct FakeBrowser {
        opened: RefCell<Vec<String>>,
    }

    impl BrowserOpener for FakeBrowser {
        fn open_url(&self, url: &str) -> io::Result<()> {
            self.opened.borrow_mut().push(url.to_string());
            Ok(())
        }
    }

    fn selected_web(l: &Launcher) -> Option<&WebRow> {
        match l.selected_row()? {
            Selected::Web(row) => Some(row),
            _ => None,
        }
    }

    #[test]
    fn a_url_gets_a_selected_open_row_on_top_and_no_search_row() {
        // 「Docs」は「docs.example.com」の頭に一致するが、URL の行がその上に来て選ばれる
        let mut l = with_web(&["Docs Viewer", "Mail"]);
        l.set_query("docs.example.com/guide");
        assert_eq!(
            l.web(),
            Some(&WebRow::Open("https://docs.example.com/guide".into()))
        );
        assert_eq!(l.row_of_url(), Some(0));
        assert_eq!(l.row_of_search(), None);
        assert_eq!(l.row_of_hit(0), 1);
        assert_eq!(l.row_count(), 1 + l.hits().len());
        assert_eq!(
            selected_web(&l),
            Some(&WebRow::Open("https://docs.example.com/guide".into()))
        );

        let browser = FakeBrowser::default();
        let (row, url, result) = l.open_selected_web(&browser).unwrap();
        assert!(result.is_ok());
        assert_eq!(row, WebRow::Open("https://docs.example.com/guide".into()));
        assert_eq!(url, "https://docs.example.com/guide");
        assert_eq!(*browser.opened.borrow(), ["https://docs.example.com/guide"]);
    }

    #[test]
    fn with_no_candidates_the_search_row_is_the_only_row_and_selected() {
        let mut l = with_web(&["Mail"]);
        l.set_query("  paper cranes ");
        assert!(!l.has_candidates());
        assert_eq!(l.row_count(), 1);
        assert_eq!(l.row_of_search(), Some(0));
        assert_eq!(l.selected_index(), Some(0));
        assert_eq!(
            selected_web(&l),
            Some(&WebRow::Search("paper cranes".into()))
        );
        // アプリは選んでいないので、アプリとしては開かない
        assert_eq!(l.selected(), None);

        // Enter で、雛形に言葉をパーセントエンコードして埋めた URL を開く
        let browser = FakeBrowser::default();
        let (_, url, _) = l.open_selected_web(&browser).unwrap();
        assert_eq!(url, "https://search.example.com/?q=paper%20cranes");
        assert_eq!(
            *browser.opened.borrow(),
            ["https://search.example.com/?q=paper%20cranes"]
        );
    }

    #[test]
    fn with_matching_apps_the_search_row_goes_last_and_the_top_app_stays_selected() {
        let names = ["Tycoon", "Music Composer", "Mail", "Clock", "Code Studio"];
        let mut plain = launcher(&names);
        let mut l = with_web(&names);
        plain.set_query("co");
        l.set_query("co");
        // アプリの並びと選ばれる行は、検索の行を出さないときと同じ
        assert_eq!(shown(&l), shown(&plain));
        assert_eq!(l.selected_index(), plain.selected_index());
        assert_eq!(l.selected().unwrap().name, "Code Studio");
        // 検索の行は一番下に 1 行足される
        assert_eq!(l.row_count(), plain.row_count() + 1);
        assert_eq!(l.row_of_search(), Some(plain.row_count()));
        for _ in 0..10 {
            l.select_next();
        }
        assert_eq!(selected_web(&l), Some(&WebRow::Search("co".into())));
        // 検索の行を選んでいないときは、ブラウザで開かない
        l.select_previous();
        let browser = FakeBrowser::default();
        assert!(l.open_selected_web(&browser).is_none());
        assert!(browser.opened.borrow().is_empty());
    }

    #[test]
    fn expressions_keep_their_rows_and_selection() {
        let names = ["Interval Timer 10-2", "Mail"];
        for query in ["1+2", "10-2", "(1200+34", "=2/3", "=12**3", "100/(5-5)"] {
            let mut plain = launcher(&names);
            let mut l = with_web(&names);
            plain.set_query(query);
            l.set_query(query);
            assert_eq!(l.web(), None, "{query} には URL の行も検索の行も出さない");
            assert_eq!(l.row_count(), plain.row_count(), "{query}");
            assert_eq!(l.selected_index(), plain.selected_index(), "{query}");
            assert_eq!(l.calc(), plain.calc(), "{query}");
            assert_eq!(shown(&l), shown(&plain), "{query}");
            assert_eq!(l.row_of_calc(), plain.calc().map(|_| 0), "{query}");
        }
    }

    #[test]
    fn nothing_typed_shows_no_web_row() {
        let mut l = with_web(&["Mail", "Notes"]);
        assert_eq!(l.web(), None);
        assert_eq!(l.row_count(), 2);
        l.set_query("   ");
        assert_eq!(l.web(), None);
    }

    #[test]
    fn web_rows_stay_hidden_until_enabled() {
        let mut l = launcher(&["Mail"]);
        l.set_query("example.com");
        assert_eq!(l.web(), None);
        assert_eq!(l.row_count(), 0);
        l.set_query("paper");
        assert_eq!(l.web(), None);
        assert_eq!(l.selected_index(), None);
    }

    #[test]
    fn the_search_row_sits_below_the_files() {
        let mut l = with_home(&["Notes", "Numbers"]);
        l.enable_web(TEMPLATE);
        type_and_deliver(&mut l, "no", &["Documents/notes.txt"], Instant::now());
        // Notes → notes.txt → 検索の行
        assert_eq!(l.row_count(), 3);
        assert_eq!(l.row_of_file(0), 1);
        assert_eq!(l.row_of_search(), Some(2));
        assert_eq!(l.selected().unwrap().name, "Notes");
    }

    #[test]
    fn files_arriving_take_the_selection_from_a_search_row_that_was_only_there_by_default() {
        // アプリが無く、ファイルを待つ間は検索の行だけが出て選ばれている。届いたら一番上（ファイルの 1 件目）を選ぶ
        let mut l = with_home(&["Mail"]);
        l.enable_web(TEMPLATE);
        let now = Instant::now();
        let due = l.set_query_at("report", now).unwrap();
        assert_eq!(selected_web(&l), Some(&WebRow::Search("report".into())));
        let asked = l.poll_files(due).unwrap();
        l.deliver_files(&asked, Ok(vec![PathBuf::from("/h/Documents/report-a.txt")]));
        assert_eq!(l.selected_file().unwrap().name, "report-a.txt");
        assert_eq!(l.row_of_search(), Some(1));
    }

    #[test]
    fn files_arriving_keep_a_search_row_the_user_moved_to() {
        // Notes を選んでいたところから ↓ で検索の行へ動かした。その後にファイルが届いても検索の行を選び続ける
        let mut l = with_home(&["Notes"]);
        l.enable_web(TEMPLATE);
        let now = Instant::now();
        let due = l.set_query_at("note", now).unwrap();
        l.select_next();
        assert_eq!(selected_web(&l), Some(&WebRow::Search("note".into())));
        let asked = l.poll_files(due).unwrap();
        l.deliver_files(
            &asked,
            Ok(vec![
                PathBuf::from("/h/a/note-1.txt"),
                PathBuf::from("/h/a/note-2.txt"),
            ]),
        );
        assert_eq!(l.row_of_search(), Some(3));
        assert_eq!(l.selected_index(), Some(3));
        assert_eq!(selected_web(&l), Some(&WebRow::Search("note".into())));
    }

    #[test]
    fn a_selected_file_that_disappears_moves_to_the_row_above_not_to_the_search_row() {
        let mut l = with_home(&["Notes"]);
        l.enable_web(TEMPLATE);
        let now = Instant::now();
        type_and_deliver(&mut l, "note", &["a/note-1.txt"], now);
        l.select_next();
        assert_eq!(l.selected_file().unwrap().name, "note-1.txt");
        // 同じ検索語で引き直したら、ファイルが無くなった
        assert!(l.deliver_files("note", Ok(vec![])));
        assert_eq!(l.selected().unwrap().name, "Notes");
    }

    #[test]
    fn equals_prefix_shows_no_web_row_even_for_a_url_like_text() {
        let mut l = with_web(&["Mail"]);
        l.set_query("=example.com");
        assert!(l.is_calc_only());
        assert_eq!(l.web(), None);
        assert!(matches!(l.selected_row(), Some(Selected::Calc(_))));
    }

    // ---- システムの操作 ----

    /// 始めた操作の結果が届くまで待つ
    fn finished(step: SystemStep) -> (SystemAction, io::Result<()>) {
        match step {
            SystemStep::Started(action, run) => (action, futures::executor::block_on(run)),
            SystemStep::Asking(action) => panic!("{action:?} を始めずに確かめている"),
        }
    }

    fn with_system(names: &[&str]) -> Launcher {
        let mut l = launcher(names);
        l.enable_system();
        l
    }

    #[test]
    fn system_actions_stay_hidden_until_enabled() {
        let mut l = launcher(&["Mail"]);
        l.set_query("lock");
        assert!(l.hits().is_empty());
    }

    #[test]
    fn finds_actions_by_the_english_alias_and_highlights_the_alias() {
        let mut l = with_system(&["Mail", "Clock"]);
        l.set_query("lock");
        // 「Lock Screen」は別名の先頭で一致するので、途中で一致する「Clock」より上
        assert_eq!(shown(&l), ["画面をロック", "Clock"]);
        let hit = &l.hits()[0];
        assert_eq!(hit.target, Target::System(SystemAction::LockScreen));
        assert_eq!(hit.matched, MatchedName::Alias(0));
        assert_eq!(hit.highlights, vec![0..4]);
        assert_eq!(l.app(hit), None);
        assert_eq!(
            l.selected_row(),
            Some(Selected::System(SystemAction::LockScreen))
        );
        // アプリを開く操作の対象にはしない
        assert_eq!(l.selected(), None);
    }

    #[test]
    fn finds_actions_by_the_japanese_name() {
        let mut l = with_system(&["Mail"]);
        l.set_query("スリープ");
        // 名前の先頭で一致する「スリープ」が、途中で一致する「画面をスリープ」より上
        assert_eq!(shown(&l), ["スリープ", "画面をスリープ"]);
        assert_eq!(l.hits()[0].matched, MatchedName::Name);

        l.set_query("ごみ");
        assert_eq!(shown(&l), ["ゴミ箱を空にする"]);
    }

    #[test]
    fn every_listed_action_can_be_found_by_both_names() {
        let mut l = with_system(&[]);
        for (query, name) in [
            ("画面をロック", "画面をロック"),
            ("lock", "画面をロック"),
            ("スリープ", "スリープ"),
            ("sleep", "スリープ"),
            ("画面をスリープ", "画面をスリープ"),
            ("display sleep", "画面をスリープ"),
            ("ゴミ箱を空にする", "ゴミ箱を空にする"),
            ("empty trash", "ゴミ箱を空にする"),
            ("ログアウト", "ログアウト"),
            ("logout", "ログアウト"),
            ("再起動", "再起動"),
            ("restart", "再起動"),
            ("システム終了", "システム終了"),
            ("shutdown", "システム終了"),
        ] {
            l.set_query(query);
            assert_eq!(shown(&l).first(), Some(&name), "「{query}」");
        }
    }

    #[test]
    fn empty_query_lists_actions_among_the_apps_by_name() {
        let l = with_system(&["Mail", "メモ"]);
        // アプリも操作も、名前の文字の順に混ぜて並ぶ（英字 → かな → 漢字）
        assert_eq!(
            shown(&l),
            [
                "Mail",
                "ゴミ箱を空にする",
                "システム終了",
                "スリープ",
                "メモ",
                "ログアウト",
                "再起動",
                "画面をスリープ",
                "画面をロック",
            ]
        );
        assert_eq!(l.hits().len(), 2 + SystemAction::ALL.len());
    }

    #[test]
    fn frequently_run_actions_rise_like_frequent_apps() {
        let mut usage = Usage::default();
        for _ in 0..4 {
            usage.record_open(&SystemAction::LockScreen.usage_key(), day(27));
        }
        usage.record_open(Path::new("/Apps/Mail.app"), day(27));
        let mut l = Launcher::with_usage(
            vec![
                AppEntry::new("Mail", "/Apps/Mail.app"),
                AppEntry::new("Notes", "/Apps/Notes.app"),
            ],
            usage,
            day(28),
        );
        l.enable_system();
        // 何も打っていないときは「よく使う」に、開いた回数の多い順で並ぶ
        assert_eq!(l.frequent_count(), 2);
        assert_eq!(&shown(&l)[..2], ["画面をロック", "Mail"]);

        // 打っているときも、同じ段の中でよく使うものが上に来る。「画面」はどちらも名前の先頭で一致し、
        // 記録が無ければ短い「画面をロック」が上だが、「画面をスリープ」を 2 回行うと「画面をスリープ」が上に来る
        let mut fresh = with_system(&[]);
        fresh.set_query("画面");
        assert_eq!(shown(&fresh), ["画面をロック", "画面をスリープ"]);
        let mut l = Launcher::with_usage(vec![], Usage::default(), day(28));
        l.record_system(SystemAction::DisplaySleep, day(28));
        l.record_system(SystemAction::DisplaySleep, day(28));
        // 記録は並びをすぐには変えない（アプリと同じ）。次に開いたときに反映する
        let mut l = Launcher::with_usage(vec![], l.usage().clone(), day(28));
        l.enable_system();
        l.set_query("画面");
        assert_eq!(shown(&l), ["画面をスリープ", "画面をロック"]);
    }

    #[test]
    fn lock_runs_at_once_without_asking() {
        let mut l = with_system(&[]);
        l.set_query("lock");
        let runner = system::RecordingSystem::default();
        let step = l.run_selected_system(&runner).unwrap();
        assert!(matches!(finished(step), (SystemAction::LockScreen, Ok(()))));
        assert_eq!(runner.ran(), [SystemAction::LockScreen]);
        assert_eq!(l.confirming(), None);
    }

    #[test]
    fn emptying_the_trash_asks_first_and_runs_on_the_second_enter() {
        let mut l = with_system(&[]);
        l.set_query("empty trash");
        let runner = system::RecordingSystem::default();
        let first = l.run_selected_system(&runner).unwrap();
        assert!(matches!(
            first,
            SystemStep::Asking(SystemAction::EmptyTrash)
        ));
        assert_eq!(l.confirming(), Some(SystemAction::EmptyTrash));
        assert!(runner.ran().is_empty());

        let second = l.run_selected_system(&runner).unwrap();
        assert!(matches!(
            finished(second),
            (SystemAction::EmptyTrash, Ok(()))
        ));
        assert_eq!(runner.ran(), [SystemAction::EmptyTrash]);
        assert_eq!(l.confirming(), None);
    }

    #[test]
    fn every_action_that_needs_asking_asks_and_the_others_do_not() {
        for action in SystemAction::ALL {
            let mut l = with_system(&[]);
            l.set_query(action.name());
            assert_eq!(l.selected_row(), Some(Selected::System(action)));
            let runner = system::RecordingSystem::default();
            let step = l.run_selected_system(&runner).unwrap();
            assert_eq!(
                matches!(step, SystemStep::Asking(_)),
                action.needs_confirmation(),
                "{action:?}"
            );
        }
    }

    #[test]
    fn cancelling_the_question_runs_nothing() {
        let mut l = with_system(&[]);
        l.set_query("restart");
        let runner = system::RecordingSystem::default();
        l.run_selected_system(&runner);
        assert!(l.cancel_confirmation());
        assert_eq!(l.confirming(), None);
        // 確かめていないときにやめても、やめるものは無い（Esc は画面を閉じるのに使う）
        assert!(!l.cancel_confirmation());
        // やめた後の Enter は、また問いから始める
        let again = l.run_selected_system(&runner).unwrap();
        assert!(matches!(again, SystemStep::Asking(SystemAction::Restart)));
        assert!(runner.ran().is_empty());
    }

    #[test]
    fn moving_or_typing_drops_the_question() {
        let mut l = with_system(&["Reboot Helper"]);
        l.set_query("reboot");
        // 一致した名前が短い「再起動」（別名 Reboot）が上
        assert_eq!(shown(&l), ["再起動", "Reboot Helper"]);
        let runner = system::RecordingSystem::default();
        l.run_selected_system(&runner);
        assert_eq!(l.confirming(), Some(SystemAction::Restart));

        // 一番上で ↑ を押しても行は動かないので、問いは残る
        l.select_previous();
        assert_eq!(l.confirming(), Some(SystemAction::Restart));
        // 同じ行のクリック（選び直し）でも残る
        l.select(0);
        assert_eq!(l.confirming(), Some(SystemAction::Restart));

        l.select_next();
        assert_eq!(l.confirming(), None);
        l.select_previous();
        // 戻ってきても、問いからやり直す
        assert!(matches!(
            l.run_selected_system(&runner),
            Some(SystemStep::Asking(SystemAction::Restart))
        ));
        l.set_query("reboo");
        assert_eq!(l.confirming(), None);
        assert!(runner.ran().is_empty());
    }

    #[test]
    fn running_needs_an_action_row() {
        let mut l = with_system(&["Mail"]);
        l.set_query("mail");
        assert!(
            l.run_selected_system(&system::RecordingSystem::default())
                .is_none()
        );
    }

    #[test]
    fn a_failed_run_is_reported_and_not_retried_without_asking_again() {
        let mut l = with_system(&[]);
        l.set_query("shutdown");
        let runner = system::RecordingSystem::failing();
        l.run_selected_system(&runner);
        let ran = l.run_selected_system(&runner).unwrap();
        assert!(matches!(finished(ran), (SystemAction::ShutDown, Err(_))));
        assert!(matches!(
            l.run_selected_system(&runner),
            Some(SystemStep::Asking(SystemAction::ShutDown))
        ));
        assert_eq!(runner.ran(), [SystemAction::ShutDown]);
    }
}
