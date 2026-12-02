//! ランチャーの画面を、手元のアプリ一覧を使わずに動かすための作り物のアプリ一覧と、開いたふりをする偽物。
//! `MYTOOL_SCREEN=launcher MYTOOL_DEMO=<台本>` で起動したときと、テストで使う。

use std::cell::RefCell;
use std::io;
use std::time::{Duration, SystemTime};

use launcher::usage::Usage;
use launcher::{AppEntry, AppSource, Opener};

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

/// 台本ごとの、作り物の開いた記録。「frequent」で始まる台本にだけ持たせ、ほかの台本の見た目は変えない
pub fn usage(scenario: &str, now: SystemTime) -> Usage {
    let mut usage = Usage::default();
    if !scenario.starts_with("frequent") {
        return usage;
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

/// 開いたふりをして、開こうとしたアプリを覚えておく。
#[derive(Default)]
pub struct FakeOpener {
    opened: RefCell<Vec<AppEntry>>,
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

impl Opener for FakeOpener {
    fn open(&self, app: &AppEntry) -> io::Result<()> {
        self.opened.borrow_mut().push(app.clone());
        if self.fail {
            Err(io::Error::other("デモのため開けない"))
        } else {
            Ok(())
        }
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
        _ => return None,
    };
    Some(steps)
}
