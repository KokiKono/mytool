//! ランチャーの画面を、手元のアプリ一覧を使わずに動かすための作り物のアプリ一覧と、開いたふりをする偽物。
//! `MYTOOL_SCREEN=launcher MYTOOL_DEMO=<台本>` で起動したときと、テストで使う。

use std::cell::RefCell;
use std::io;
use std::time::Duration;

use launcher::{AppEntry, AppSource, Opener};

use crate::launcher::Step;

/// 作り物のアプリの名前。実在の製品名は避ける
const NAMES: &[&str] = &[
    "Calculator",
    "Calendar",
    "Clock Face",
    "Code Studio",
    "Color Picker",
    "Comic Reader",
    "Dictionary",
    "Doodle Canvas",
    "Mail",
    "Maps",
    "Music Composer",
    "Notes",
    "Paint Pad",
    "Photo Viewer",
    "Pocket Scanner",
    "Screen Capture",
    "Sound Mixer",
    "Stopwatch",
    "System Settings",
    "Tea Timer",
    "Terminal",
    "Text Editor",
    "Vivid Slide Creator",
    "Voice Memo Studio",
    "家計簿ノート",
    "写真アルバム",
];

/// 作り物のアプリ一覧。
pub struct FakeApps;

impl AppSource for FakeApps {
    fn apps(&self) -> Vec<AppEntry> {
        NAMES
            .iter()
            .map(|name| AppEntry::new(*name, format!("/Applications/{name}.app")))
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
        // 「co」で絞り込み、名前の先頭・単語の先頭・途中の順に並んだ状態
        "filtered" => vec![Step::Type("co")],
        // 頭文字で探した状態（「vsc」で「Vivid Slide Creator」）
        "initials" => vec![Step::Type("vsc")],
        "no-hits" => vec![Step::Type("xyz")],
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
