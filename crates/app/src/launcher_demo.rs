//! ランチャーの画面を、手元のアプリ一覧とファイルを使わずに動かすための作り物のアプリ一覧・ファイル一覧と、開いたふりをする偽物。
//! `MYTOOL_SCREEN=launcher MYTOOL_DEMO=<台本>` で起動したときと、テストで使う。

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use clipboard_history::ImageFormat;
use clipboard_history::image::sample;
use launcher::files::{FileFind, FileIndex};
use launcher::icons::IconSource;
use launcher::system::{RecordingSystem, SystemAction};
use launcher::usage::Usage;
use launcher::web::BrowserOpener;
use launcher::{AppEntry, AppSource, FileOpener, Opener};

use crate::launcher::Step;

/// デモのホーム。`~/Applications` に置いたアプリのパスを作るのに使う。利用者のホームのパスを画面に出さないための作り物
pub const HOME: &str = "/home-demo";

/// 作り物のアプリの、表示名・ファイル名（`.app` を除く）・置き場所のフォルダ。実在の製品名は避ける。
/// - 日本語の表示名を持つもの（Finder で日本語の名前が出るアプリ）と、表示名がファイル名と同じものを混ぜる
/// - 置き場所は `/Applications`・`/System/Applications` の直下（行にフォルダを出さない）と、それ以外（出す）を混ぜる。`~` は [`HOME`]
/// - 「画像をまとめて…」は、表示名が長く行に収まらないときの見え方を撮るためのもの
/// - 「Interval Timer 10-2」は、計算式（`10-2`）を打ったときに、答えの行の下にアプリの候補も並ぶ様子を撮るためのもの。
///   名前に「/」を入れるとファイルのパスが区切られてしまうので、「-」にしている
const APPS: &[(&str, &str, &str)] = &[
    (
        "画像をまとめて縮小して書き出す変換ツール・プロフェッショナル版",
        "Batch Image Resizer",
        "/Applications/Graphics Tools",
    ),
    ("計算機", "Calculator", "/System/Applications"),
    ("カレンダー", "Calendar", "/System/Applications"),
    ("Clock Face", "Clock Face", "/Applications"),
    ("Code Studio", "Code Studio", "/Applications"),
    (
        "カラーピッカー",
        "Color Picker",
        "/System/Applications/Utilities",
    ),
    ("Comic Reader", "Comic Reader", "~/Applications"),
    ("辞書", "Dictionary", "/System/Applications"),
    ("Doodle Canvas", "Doodle Canvas", "~/Applications"),
    ("メール", "Mail", "/System/Applications"),
    ("マップ", "Maps", "/System/Applications"),
    ("Music Composer", "Music Composer", "/Applications"),
    ("メモ", "Notes", "/System/Applications"),
    ("Paint Pad", "Paint Pad", "/Applications"),
    ("写真ビューア", "Photo Viewer", "/System/Applications"),
    ("Pocket Scanner", "Pocket Scanner", "/Applications"),
    (
        "スクリーンキャプチャ",
        "Screen Capture",
        "/System/Applications/Utilities",
    ),
    ("Sound Mixer", "Sound Mixer", "/Applications"),
    ("ストップウォッチ", "Stopwatch", "/System/Applications"),
    ("システム設定", "System Settings", "/System/Applications"),
    (
        "Interval Timer 10-2",
        "Interval Timer 10-2",
        "/Applications",
    ),
    ("Tea Timer", "Tea Timer", "/Applications"),
    ("ターミナル", "Terminal", "/System/Applications/Utilities"),
    ("テキストエディット", "Text Editor", "/Applications"),
    (
        "Vivid Slide Creator",
        "Vivid Slide Creator",
        "/Applications",
    ),
    ("Voice Memo Studio", "Voice Memo Studio", "/Applications"),
    ("家計簿ノート", "家計簿ノート", "/Applications"),
    ("写真アルバム", "写真アルバム", "/Applications"),
];

/// 作り物のアプリ一覧。
pub struct FakeApps;

impl AppSource for FakeApps {
    fn apps(&self) -> Vec<AppEntry> {
        APPS.iter()
            .map(|(name, file, folder)| {
                let folder = folder.replacen('~', HOME, 1);
                AppEntry::localized(*name, *file, format!("{folder}/{file}.app"))
            })
            .collect()
    }
}

/// 作り物の「開いた記録」。(表示名, 開いた回数, 何日前に開いたか)。
/// - 「ターミナル」「Code Studio」「メモ」はよく開く。「カラーピッカー」はたまに開く
/// - 「Clock Face」は 40 日前に開いたきりで、度合いが小さい（「よく使う」の一番下）
const OPENS: &[(&str, u32, u64)] = &[
    ("ターミナル", 12, 0),
    ("Code Studio", 8, 1),
    ("メモ", 5, 2),
    ("カラーピッカー", 2, 3),
    ("Clock Face", 3, 40),
];

/// 「system-frequent」の台本で持たせる、システムの操作の作り物の記録（操作、行った回数、何日前か）。
/// 「画面をロック」は毎日のように行い、「画面をスリープ」はたまに行う
const SYSTEM_RUNS: &[(SystemAction, u32, u64)] = &[
    (SystemAction::LockScreen, 20, 0),
    (SystemAction::DisplaySleep, 4, 1),
];

/// 台本ごとの、作り物の開いた記録。「frequent」で始まる台本と「system-frequent」にだけ持たせ、ほかの台本の見た目は変えない
pub fn usage(scenario: &str, now: SystemTime) -> Usage {
    let mut usage = Usage::default();
    let with_system = scenario == "system-frequent";
    if !scenario.starts_with("frequent") && !with_system {
        return usage;
    }
    if with_system {
        for (action, times, days_ago) in SYSTEM_RUNS {
            let at = now - Duration::from_secs(days_ago * 24 * 60 * 60);
            for _ in 0..*times {
                usage.record_open(&action.usage_key(), at);
            }
        }
    }
    let apps = FakeApps.apps();
    for (name, times, days_ago) in OPENS {
        let app = apps
            .iter()
            .find(|a| a.name == *name)
            .expect("記録に書いたアプリは作り物の一覧にある");
        let at = now - Duration::from_secs(days_ago * 24 * 60 * 60);
        for _ in 0..*times {
            usage.record_open(&app.path, at);
        }
    }
    usage
}

/// 作り物のファイル。[`HOME`] からの相対パス。実在の会社名・人名は避ける。
/// - 「ノート」は、アプリ（家計簿ノート）とファイルが両方出る状態を撮るためのもの
/// - 「見積」は、ファイルだけが一致する状態を撮るためのもの
/// - 4 段より深いフォルダは、置き場所の表記の間が「…」になる
/// - `Library` の下と隠しファイルは、候補に出ないことを見せるためのもの（索引は返すが、並べるときに外す）
const FILES: &[&str] = &[
    "Documents/会議ノート.md",
    "Documents/読書ノート.txt",
    "Documents/家計簿/家計簿ノート_2026.csv",
    "Desktop/ノート整理のコツ.pdf",
    "Documents/講義/2026/前期/統計学/ノート第3回.pdf",
    "Documents/議事録/ノート_全体ミーティング_第12回_議事録の清書と確認済みの最終版.md",
    "Library/Caches/ノート一覧.db",
    ".ノート下書き.md",
    "Documents/見積書_2026-11.pdf",
    "Documents/仕事/取引先/案件A/見積/見積書_改訂版.pdf",
    "Downloads/見積もりメモ.txt",
    "Desktop/見積の書き方.pdf",
    "Documents/cooking-recipes.md",
    "Documents/contract-draft.txt",
    "Pictures/旅行/海辺の写真.jpg",
];

/// 作り物のファイル一覧を引く、偽の索引。`mdfind -name` と同じく、名前に検索語を含むもの（大文字と小文字は区別しない）を返す。
/// 結果は `delay` の後に別のスレッドから届く（0 ならすぐ届く）。引いた検索語を覚えておく
pub struct FakeFiles {
    delay: Duration,
    asked: RefCell<Vec<String>>,
}

impl FakeFiles {
    pub fn new(delay: Duration) -> Self {
        Self {
            delay,
            asked: RefCell::default(),
        }
    }

    /// 引いた検索語。古い順
    pub fn asked(&self) -> Vec<String> {
        self.asked.borrow().clone()
    }

    /// `query` に一致する作り物のファイルのパス
    pub fn matching(query: &str) -> Vec<PathBuf> {
        let query = query.to_lowercase();
        FILES
            .iter()
            .map(|f| Path::new(HOME).join(f))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_lowercase().contains(&query))
            })
            .collect()
    }
}

impl FileIndex for FakeFiles {
    fn find(&self, query: &str) -> FileFind {
        self.asked.borrow_mut().push(query.to_string());
        let found = Self::matching(query);
        if self.delay.is_zero() {
            return Box::pin(futures::future::ready(Ok(found)));
        }
        let (tx, rx) = futures::channel::oneshot::channel();
        let delay = self.delay;
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            let _ = tx.send(found);
        });
        Box::pin(async move {
            rx.await
                .map_err(|_| io::Error::other("デモの索引が止まった"))
        })
    }
}

/// アイコンを読めない作り物のアプリ。読めなかった行が、空きのまま出ることを撮るためのもの
pub const BROKEN_ICON_APP: &str = "Pocket Scanner";

/// 作り物のアイコン。一色の四角の PNG を返す。本物のアイコン（`NSWorkspace`）は読まない。
/// - アプリはアプリごとに色を変え、隣り合う行を見分けられるようにする
/// - ファイルは拡張子ごとに色を決める（PDF は赤、テキストは灰色など）。同じ種類のファイルは同じ色になる
/// - [`BROKEN_ICON_APP`] は読めない
///
/// 読んだパスを覚えておく（同じパスを 2 回読まないことを確かめるのに使う）
#[derive(Default)]
pub struct FakeIcons {
    read: Mutex<Vec<PathBuf>>,
}

impl FakeIcons {
    /// 読んだパス。古い順
    pub fn read(&self) -> Vec<PathBuf> {
        self.read.lock().unwrap().clone()
    }

    /// `path` のアイコンの色
    fn color(path: &Path) -> [u8; 3] {
        const APP_COLORS: &[[u8; 3]] = &[
            [0x4f, 0x8a, 0xd9],
            [0x3f, 0xa8, 0x6b],
            [0xd9, 0x8a, 0x3a],
            [0xa8, 0x5c, 0xd0],
            [0x2f, 0xa9, 0xb0],
            [0xc9, 0x4f, 0x6d],
            [0x8c, 0x9a, 0x3a],
        ];
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        match extension {
            "app" => {
                let name = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                // 何も打っていないときは表示名の順に並ぶので、その順で色を順に割り当て、隣り合う行の色を変える
                let shown = APPS.iter().find(|(_, file, _)| *file == name).map(|a| a.0);
                let rank = shown.map_or(0, |shown| {
                    APPS.iter().filter(|(other, _, _)| *other < shown).count()
                });
                APP_COLORS[rank % APP_COLORS.len()]
            }
            "pdf" => [0xd0, 0x45, 0x3c],
            "md" | "txt" => [0xb8, 0xb8, 0xb8],
            "csv" => [0x3c, 0x9a, 0x50],
            "jpg" => [0x8a, 0x6c, 0xd8],
            _ => [0x70, 0x70, 0x70],
        }
    }
}

impl IconSource for FakeIcons {
    fn icon_png(&self, path: &Path, pixels: u32) -> io::Result<Vec<u8>> {
        self.read.lock().unwrap().push(path.to_path_buf());
        if path.file_stem().and_then(|n| n.to_str()) == Some(BROKEN_ICON_APP) {
            return Err(io::Error::other("デモのため読めないアイコン"));
        }
        Ok(sample::solid(
            pixels,
            pixels,
            Self::color(path),
            ImageFormat::Png,
        ))
    }
}

/// 台本ごとの、偽の索引が結果を返すまでの時間。「探しています…」を撮る台本だけ長くする
pub fn files_delay(scenario: &str) -> Duration {
    match scenario {
        "files-searching" => Duration::from_secs(600),
        _ => Duration::from_millis(400),
    }
}

/// 開いたふりをして、開こうとしたアプリとファイル、Finder で表示しようとしたファイルを覚えておく。
#[derive(Default)]
pub struct FakeOpener {
    opened: RefCell<Vec<AppEntry>>,
    opened_files: RefCell<Vec<PathBuf>>,
    revealed: RefCell<Vec<PathBuf>>,
    fail: bool,
}

impl FakeOpener {
    /// 必ず失敗する偽物
    pub fn failing() -> Self {
        Self {
            fail: true,
            ..Self::default()
        }
    }

    pub fn opened(&self) -> Vec<String> {
        self.opened
            .borrow()
            .iter()
            .map(|a| a.name.clone())
            .collect()
    }
}

impl FakeOpener {
    pub fn opened_files(&self) -> Vec<PathBuf> {
        self.opened_files.borrow().clone()
    }

    pub fn revealed(&self) -> Vec<PathBuf> {
        self.revealed.borrow().clone()
    }

    fn result(&self) -> io::Result<()> {
        if self.fail {
            Err(io::Error::other("デモのため開けない"))
        } else {
            Ok(())
        }
    }
}

impl FileOpener for FakeOpener {
    fn open_file(&self, path: &Path) -> io::Result<()> {
        self.opened_files.borrow_mut().push(path.to_path_buf());
        self.result()
    }

    fn reveal(&self, path: &Path) -> io::Result<()> {
        self.revealed.borrow_mut().push(path.to_path_buf());
        self.result()
    }
}

impl Opener for FakeOpener {
    fn open(&self, app: &AppEntry) -> io::Result<()> {
        self.opened.borrow_mut().push(app.clone());
        self.result()
    }
}

/// ブラウザで開いたふりをして、開こうとした URL を覚えておく。デモで本物のブラウザを開かない
#[derive(Default)]
pub struct FakeBrowser {
    opened: RefCell<Vec<String>>,
    fail: bool,
}

impl FakeBrowser {
    /// 必ず失敗する偽物
    pub fn failing() -> Self {
        Self {
            fail: true,
            ..Self::default()
        }
    }

    pub fn opened(&self) -> Vec<String> {
        self.opened.borrow().clone()
    }
}

impl BrowserOpener for FakeBrowser {
    fn open_url(&self, url: &str) -> io::Result<()> {
        self.opened.borrow_mut().push(url.to_string());
        if self.fail {
            Err(io::Error::other("デモのため開けない"))
        } else {
            Ok(())
        }
    }
}

/// 台本ごとの、システムの操作の偽物。「system-running」だけは結果を届けず、終わるのを待っている様子を出す
pub fn system_runner(scenario: &str) -> RecordingSystem {
    match scenario {
        "system-running" => RecordingSystem::holding(),
        _ => RecordingSystem::default(),
    }
}

/// `MYTOOL_DEMO` の値から、起動時に流す操作を作る。知らない値なら `None`。
pub fn scenario(name: &str) -> Option<Vec<Step>> {
    let steps = match name {
        // 何も打っていない状態
        "idle" => vec![],
        // 「co」で絞り込み、名前の先頭・単語の先頭・途中の順に並んだ状態。表示名で一致したものとファイル名で一致したものが混ざる
        "filtered" => vec![Step::Type("co")],
        // 頭文字で探した状態（「vsc」で「Vivid Slide Creator」）
        "initials" => vec![Step::Type("vsc")],
        "no-hits" => vec![Step::Type("xyz")],
        // ひらがなで打って、カタカナの表示名を絞り込んだ状態（「すと」で「ストップウォッチ」「テキストエディット」）
        "kana" => vec![Step::Type("すと")],
        // 漢字で打って、日本語の表示名を絞り込んだ状態（「写真」で「写真アルバム」「写真ビューア」）
        "japanese" => vec![Step::Type("写真")],
        // ファイル名で一致した状態（「cal」で「計算機」「カレンダー」。ファイル名「Calculator」「Calendar」を添えて強調する）
        "file-name" => vec![Step::Type("cal")],
        // 長い表示名の行が、ファイル名で一致した状態。表示名のほうを切り、添えたファイル名は残す
        "long-name" => vec![Step::Type("resizer")],
        // 打って絞り込み、↓ で選び、Enter で開く流れ（動画用）。録画は起動の 2 秒後に始まるので、最初に待つ
        "pick" => vec![
            Step::Wait(Duration::from_millis(3000)),
            Step::Type("so"),
            Step::Wait(Duration::from_millis(900)),
            Step::Down,
            Step::Down,
            Step::Up,
            Step::Wait(Duration::from_millis(500)),
            Step::Enter,
        ],
        // 開いた記録がある状態で、何も打っていない（「よく使う」の見出しの下に、よく開くアプリが並ぶ）
        "frequent" => vec![],
        // 開いた記録がある状態で「co」と打った。段（名前の先頭 → 単語の先頭 → 途中）の中で、よく開くものが上に来る
        "frequent-filtered" => vec![Step::Type("co")],
        // 計算式を打った状態。一番上に、3 桁ごとに「,」を付けた答えの行が出る（(1200 + 34.5) × 3 = 3,703.5）
        "calc" => vec![Step::Type("(1200+34.5)*3")],
        // 計算式がアプリの名前にも一致する状態。答えの行の下に、アプリの候補が今までどおり並ぶ
        "calc-apps" => vec![Step::Type("10-2")],
        // 全角で打った計算式（（１２＋３）×４ = 60）
        "calc-full-width" => vec![Step::Type("（１２＋３）×４")],
        // 「=」で始めて、計算式としてだけ扱った状態。アプリの候補を出さない（2 / 3 を小数 10 桁へ丸める）
        "equals" => vec![Step::Type("=2/3")],
        // 「=」で始めた読めない式。どこが読めないかを出す
        "equals-error" => vec![Step::Type("=12**3")],
        // 「=」で始めた読めない式の知らせが長く、行に収まらないので末尾を「…」で切った状態
        "equals-long" => vec![Step::Type(
            "=1.2.3.4.5.6.7.8.9.10.11.12.13.14.15.16.17.18.19.20",
        )],
        // 計算式を打っている途中（括弧が閉じていない）。アプリが無いことではなく、続きを打てば答えが出ることを伝える
        "calc-typing" => vec![Step::Type("(1200+34")],
        // 0 で割った状態
        "divide-zero" => vec![Step::Type("100/(5-5)")],
        // 計算式を打ち、Enter で答えをクリップボードに入れる流れ（動画用）。録画は起動の 2 秒後に始まるので、最初に待つ
        "copy" => vec![
            Step::Wait(Duration::from_millis(3000)),
            Step::Type("(1200+34.5)*3"),
            Step::Wait(Duration::from_millis(1200)),
            Step::Enter,
        ],
        // アプリとファイルが両方一致した状態。アプリ「家計簿ノート」の下に「ファイル」の見出しとファイルが並ぶ
        "files" => vec![Step::Type("ノート")],
        // ファイルだけが一致した状態（「見積」に一致するアプリは無い）
        "files-only" => vec![Step::Type("見積")],
        // 索引を引いている途中。見出しの横に「探しています…」が出る（デモの索引は返事をしない）
        "files-searching" => vec![Step::Type("ノート")],
        // 打って、ファイルが届くのを待ち、↓ でファイルを選んで Enter で開く流れ（動画用）。録画は起動の 2 秒後に始まるので、最初に待つ
        "files-open" => vec![
            Step::Wait(Duration::from_millis(3000)),
            Step::Type("見積"),
            Step::Wait(Duration::from_millis(1500)),
            Step::Down,
            Step::Wait(Duration::from_millis(500)),
            Step::Enter,
        ],
        // アプリ 9 件とファイル 2 件が一致した状態。アプリは上位 5 件だけを出し、残り 4 件を「ほかのアプリ 4 件」の行にまとめる。
        // ファイルが届くまで待ってから撮る
        "files-folded" => vec![Step::Type("co"), Step::Wait(Duration::from_millis(1500))],
        // 「files-folded」から ↓ で「ほかのアプリ」の行を選び、→ で開いた状態。アプリ 9 件が全部並び、まとめていた 1 件目を選んでいる
        "files-expanded" => vec![
            Step::Type("co"),
            Step::Wait(Duration::from_millis(1500)),
            Step::Down,
            Step::Down,
            Step::Down,
            Step::Down,
            Step::Down,
            Step::Right,
        ],
        // 「ほかのアプリ」の行を選んで Enter で開く流れ（動画用）。録画は起動の 2 秒後に始まるので、最初に待つ
        "files-expand" => vec![
            Step::Wait(Duration::from_millis(3000)),
            Step::Type("co"),
            Step::Wait(Duration::from_millis(1500)),
            Step::Down,
            Step::Down,
            Step::Down,
            Step::Down,
            Step::Down,
            Step::Wait(Duration::from_millis(800)),
            Step::Enter,
            Step::Wait(Duration::from_millis(800)),
            Step::Down,
            Step::Down,
            Step::Down,
            Step::Down,
            Step::Down,
        ],
        // ファイルを選んで ⌘Enter で Finder に表示する流れ（動画用）
        "files-reveal" => vec![
            Step::Wait(Duration::from_millis(3000)),
            Step::Type("ノート"),
            Step::Wait(Duration::from_millis(1500)),
            Step::Down,
            Step::Down,
            Step::Wait(Duration::from_millis(500)),
            Step::CmdEnter,
        ],
        // URL を打った状態。一番上に「開く: https://example.com/docs/getting-started」の行が出て選ばれる。ファイルが届くまで待ってから撮る
        "web-url" => vec![
            Step::Type("example.com/docs/getting-started"),
            Step::Wait(Duration::from_millis(1500)),
        ],
        // 手元のサーバーの URL を打った状態。一番上に「開く: http://localhost:3000」の行が出て選ばれる（https ではなく http を補う）
        "web-localhost" => vec![
            Step::Type("localhost:3000"),
            Step::Wait(Duration::from_millis(1500)),
        ],
        // アプリ・ファイル・計算のどれにも一致しない言葉。「ブラウザで検索」の行だけが出て選ばれ、下に一致しない旨が出る
        "web-search-empty" => vec![
            Step::Type("折り鶴の折り方"),
            Step::Wait(Duration::from_millis(1500)),
        ],
        // アプリ（家計簿ノート）とファイルが一致する言葉。「ブラウザで検索」の行は一番下に出て、選ばれるのは一番上のアプリのまま
        "web-search-bottom" => vec![
            Step::Type("ノート"),
            Step::Wait(Duration::from_millis(1500)),
        ],
        // 一致しない言葉を打って Enter でブラウザで検索する流れ（動画用）。デモのブラウザは偽物で、開いたふりをして知らせだけを出す
        "web-search-enter" => vec![
            Step::Wait(Duration::from_millis(3000)),
            Step::Type("paper crane"),
            Step::Wait(Duration::from_millis(1500)),
            Step::Enter,
        ],
        // 「ロック」と打った状態。システムの操作「画面をロック」が、印と「システム」の札を付けて出る
        "system-lock" => vec![Step::Type("ロック")],
        // 英語の別名「lock」で探した状態。「画面をロック」に別名「Lock Screen」を添えて強調し、アプリ「Clock Face」と並ぶ
        "system-lock-en" => vec![Step::Type("lock")],
        // 「スリープ」と打った状態。「スリープ」と「画面をスリープ」が並ぶ
        "system-sleep" => vec![Step::Type("スリープ")],
        // 「ゴミ箱」と打って Enter を押し、画面の下に「ゴミ箱を空にしますか？」の問いが出た状態。デモの操作は偽物で、何も消さない
        "system-confirm" => vec![
            Step::Type("ゴミ箱"),
            Step::Wait(Duration::from_millis(600)),
            Step::Enter,
        ],
        // 「lock」と打って Enter を押し、確かめずにすぐ行った状態。デモの操作は偽物で、画面はロックせず知らせだけを出す
        "system-run" => vec![
            Step::Type("lock"),
            Step::Wait(Duration::from_millis(600)),
            Step::Enter,
        ],
        // 操作をよく行った記録がある状態で、何も打っていない。「よく使う」の見出しの下に、アプリと並んで操作が出る
        "system-frequent" => vec![],
        // 「trash」と打って Enter で問いを出し、Esc でやめ、もう一度 Enter で問いを出して Enter で行う流れ（動画用）。
        // 録画は起動の 2 秒後に始まるので、最初に待つ。デモの操作は偽物で、何も消さない
        "system-confirm-flow" => vec![
            Step::Wait(Duration::from_millis(3000)),
            Step::Type("trash"),
            Step::Wait(Duration::from_millis(1000)),
            Step::Enter,
            Step::Wait(Duration::from_millis(1500)),
            Step::Escape,
            Step::Wait(Duration::from_millis(1200)),
            Step::Enter,
            Step::Wait(Duration::from_millis(1500)),
            Step::Enter,
        ],
        // 「ゴミ箱」で Enter を 2 回押し、空にし終えるのを待っている状態。デモの操作は偽物で、結果をずっと届けない（何も消さない）
        "system-running" => vec![
            Step::Type("ゴミ箱"),
            Step::Wait(Duration::from_millis(600)),
            Step::Enter,
            Step::Wait(Duration::from_millis(600)),
            Step::Enter,
        ],
        _ => return None,
    };
    Some(steps)
}
