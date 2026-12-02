//! ランチャーの画面を、手元のアプリ一覧を使わずに動かすための作り物のアプリ一覧と、開いたふりをする偽物。
//! `MYTOOL_SCREEN=launcher MYTOOL_DEMO=<台本>` で起動したときと、テストで使う。

use std::cell::RefCell;
use std::io;
use std::time::Duration;

use launcher::{AppEntry, AppSource, Opener};

use crate::launcher::Step;

/// デモのホーム。`~/Applications` に置いたアプリのパスを作るのに使う。利用者のホームのパスを画面に出さないための作り物
pub const HOME: &str = "/home-demo";

/// 作り物のアプリの、表示名・ファイル名（`.app` を除く）・置き場所のフォルダ。実在の製品名は避ける。
/// - 日本語の表示名を持つもの（Finder で日本語の名前が出るアプリ）と、表示名がファイル名と同じものを混ぜる
/// - 置き場所は `/Applications`・`/System/Applications` の直下（行にフォルダを出さない）と、それ以外（出す）を混ぜる。`~` は [`HOME`]
/// - 「画像をまとめて…」は、表示名が長く行に収まらないときの見え方を撮るためのもの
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
        _ => return None,
    };
    Some(steps)
}
