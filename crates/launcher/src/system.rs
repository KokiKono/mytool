//! ランチャーから行う、画面のロック・スリープ・ゴミ箱を空にするなどのシステムの操作。
//!
//! - [`SystemAction`] — 操作の一覧と、名前・別名・行う前に確かめるかどうか
//! - [`SystemRunner`] — 操作を実際に行う部分。OS に触るので trait の向こうに置き、テストとデモでは [`RecordingSystem`] に差し替える
//! - [`MacSystem`] — macOS で行う本物。行うコマンドは [`command_for`] で決める
//!
//! 一覧に並べる・名前で絞り込む・確かめる状態は [`crate::Launcher`] が持つ

use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::process::Command;

use crate::MatchedName;
use crate::matcher::{self, Match};

/// 開いた記録（[`crate::usage::Usage`]）で操作を数えるときの鍵の頭。アプリのパスは `/` で始まるので、アプリと重ならない
const USAGE_KEY_PREFIX: &str = "mytool-system:";

/// ランチャーから行えるシステムの操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SystemAction {
    LockScreen,
    Sleep,
    DisplaySleep,
    EmptyTrash,
    LogOut,
    Restart,
    ShutDown,
}

impl SystemAction {
    /// 一覧に並べる全部の操作
    pub const ALL: [Self; 7] = [
        Self::LockScreen,
        Self::Sleep,
        Self::DisplaySleep,
        Self::EmptyTrash,
        Self::LogOut,
        Self::Restart,
        Self::ShutDown,
    ];

    /// 候補の行に出す名前
    pub fn name(self) -> &'static str {
        match self {
            Self::LockScreen => "画面をロック",
            Self::Sleep => "スリープ",
            Self::DisplaySleep => "画面をスリープ",
            Self::EmptyTrash => "ゴミ箱を空にする",
            Self::LogOut => "ログアウト",
            Self::Restart => "再起動",
            Self::ShutDown => "システム終了",
        }
    }

    /// 名前のほかに絞り込みに使う別名。英語の呼び方と、日本語の言い換え。
    /// 別名で一致したときは、行の名前の右に一致した別名を添える
    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::LockScreen => &["Lock Screen"],
            Self::Sleep => &["Sleep"],
            Self::DisplaySleep => &["Display Sleep", "Screen Off"],
            Self::EmptyTrash => &["Empty Trash"],
            Self::LogOut => &["Log Out", "Sign Out"],
            Self::Restart => &["Restart", "Reboot"],
            Self::ShutDown => &["Shut Down", "Power Off", "シャットダウン"],
        }
    }

    /// Enter を押したらすぐ行わず、画面の中で確かめるか。
    /// 開いているアプリが閉じる・消したものが戻らない操作は確かめる。ロックとスリープは戻せる（解除すれば元の画面に戻る）ので確かめない
    pub fn needs_confirmation(self) -> bool {
        matches!(
            self,
            Self::EmptyTrash | Self::LogOut | Self::Restart | Self::ShutDown
        )
    }

    /// 確かめるときに出す問い（「ゴミ箱を空にしますか？」）
    pub fn question(self) -> &'static str {
        match self {
            Self::LockScreen => "画面をロックしますか？",
            Self::Sleep => "スリープしますか？",
            Self::DisplaySleep => "画面をスリープしますか？",
            Self::EmptyTrash => "ゴミ箱を空にしますか？",
            Self::LogOut => "ログアウトしますか？",
            Self::Restart => "再起動しますか？",
            Self::ShutDown => "システム終了しますか？",
        }
    }

    /// 開いた記録で、この操作を数える鍵。アプリのパスと同じ記録に入れ、よく使うものを上に出す仕組みに乗せる
    pub fn usage_key(self) -> PathBuf {
        PathBuf::from(format!("{USAGE_KEY_PREFIX}{}", self.id()))
    }

    /// 記録の鍵とデモの台本で使う、変わらない名前
    pub fn id(self) -> &'static str {
        match self {
            Self::LockScreen => "lock-screen",
            Self::Sleep => "sleep",
            Self::DisplaySleep => "display-sleep",
            Self::EmptyTrash => "empty-trash",
            Self::LogOut => "log-out",
            Self::Restart => "restart",
            Self::ShutDown => "shut-down",
        }
    }
}

/// 一致した名前の文字。`matched` は [`best_match`] が返したもの
pub fn label(action: SystemAction, matched: MatchedName) -> &'static str {
    match matched {
        MatchedName::Alias(i) => action.aliases()[i],
        MatchedName::Name | MatchedName::FileName => action.name(),
    }
}

/// 名前と別名のうち、いちばんよく一致したもの。同じくらいなら、行に出す名前、別名の並びの前のものを選ぶ
pub fn best_match(query: &str, action: SystemAction) -> Option<(MatchedName, Match)> {
    let labels = std::iter::once(MatchedName::Name)
        .chain((0..action.aliases().len()).map(MatchedName::Alias));
    let mut best: Option<(MatchedName, Match)> = None;
    for which in labels {
        let Some(m) = matcher::find(query, label(action, which)) else {
            continue;
        };
        if best.as_ref().is_none_or(|(_, b)| m.rank() < b.rank()) {
            best = Some((which, m));
        }
    }
    best
}

/// システムの操作を実際に行う。
pub trait SystemRunner {
    fn run(&self, action: SystemAction) -> io::Result<()>;
}

/// macOS で操作を行う本物。テストとデモでは使わない
pub struct MacSystem;

impl SystemRunner for MacSystem {
    fn run(&self, action: SystemAction) -> io::Result<()> {
        let (program, args) = command_for(action);
        let status = Command::new(program).args(args).status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "{program} が失敗した（{status}）"
            )))
        }
    }
}

/// 操作ごとに行うコマンド。
/// - スリープは `pmset`
/// - 画面のロックは、OS の「画面をロック」のキー（⌃⌘Q）を System Events から送る
/// - ゴミ箱は Finder に空にさせる
/// - ログアウト・再起動・システム終了は、loginwindow に「確かめずに行う」ほうの Apple Event（`rlgo`・`rrst`・`rsdn`）を送る。
///   ランチャーの画面で確かめた後なので、OS のダイアログで二度確かめさせない
pub fn command_for(action: SystemAction) -> (&'static str, Vec<&'static str>) {
    let osascript = |script| ("osascript", vec!["-e", script]);
    match action {
        SystemAction::LockScreen => osascript(
            r#"tell application "System Events" to keystroke "q" using {control down, command down}"#,
        ),
        SystemAction::Sleep => ("pmset", vec!["sleepnow"]),
        SystemAction::DisplaySleep => ("pmset", vec!["displaysleepnow"]),
        SystemAction::EmptyTrash => osascript(r#"tell application "Finder" to empty trash"#),
        SystemAction::LogOut => osascript(r#"tell application "loginwindow" to «event aevtrlgo»"#),
        SystemAction::Restart => osascript(r#"tell application "loginwindow" to «event aevtrrst»"#),
        SystemAction::ShutDown => {
            osascript(r#"tell application "loginwindow" to «event aevtrsdn»"#)
        }
    }
}

/// 行おうとした操作を覚えるだけの偽物。テストとデモで使い、本物の操作は行わない
#[derive(Default)]
pub struct RecordingSystem {
    ran: RefCell<Vec<SystemAction>>,
    fail: bool,
}

impl RecordingSystem {
    /// 行おうとすると失敗を返す偽物
    pub fn failing() -> Self {
        Self {
            ran: RefCell::default(),
            fail: true,
        }
    }

    /// 行おうとした操作。失敗を返したものも含む
    pub fn ran(&self) -> Vec<SystemAction> {
        self.ran.borrow().clone()
    }
}

impl SystemRunner for RecordingSystem {
    fn run(&self, action: SystemAction) -> io::Result<()> {
        self.ran.borrow_mut().push(action);
        if self.fail {
            Err(io::Error::other("デモのため行わない"))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_seven_actions_with_their_japanese_names() {
        let names: Vec<&str> = SystemAction::ALL.iter().map(|a| a.name()).collect();
        assert_eq!(
            names,
            [
                "画面をロック",
                "スリープ",
                "画面をスリープ",
                "ゴミ箱を空にする",
                "ログアウト",
                "再起動",
                "システム終了"
            ]
        );
    }

    #[test]
    fn only_actions_that_cannot_be_undone_need_confirmation() {
        let confirmed: Vec<SystemAction> = SystemAction::ALL
            .into_iter()
            .filter(|a| a.needs_confirmation())
            .collect();
        assert_eq!(
            confirmed,
            [
                SystemAction::EmptyTrash,
                SystemAction::LogOut,
                SystemAction::Restart,
                SystemAction::ShutDown
            ]
        );
    }

    #[test]
    fn questions_name_the_action() {
        assert_eq!(
            SystemAction::EmptyTrash.question(),
            "ゴミ箱を空にしますか？"
        );
        assert_eq!(SystemAction::ShutDown.question(), "システム終了しますか？");
    }

    #[test]
    fn matches_by_japanese_name_or_english_alias() {
        // 「lock」は名前（画面をロック）に無い文字なので、別名「Lock Screen」で一致する
        let (label, m) = best_match("lock", SystemAction::LockScreen).unwrap();
        assert_eq!(label, MatchedName::Alias(0));
        assert_eq!(m.positions, [0, 1, 2, 3]);

        let (label, _) = best_match("ロック", SystemAction::LockScreen).unwrap();
        assert_eq!(label, MatchedName::Name);

        // 2 つ目の別名でも見つかる
        let (label, _) = best_match("reboot", SystemAction::Restart).unwrap();
        assert_eq!(label, MatchedName::Alias(1));

        assert!(best_match("lock", SystemAction::Sleep).is_none());
    }

    #[test]
    fn hiragana_finds_the_katakana_name() {
        let (label, _) = best_match("ごみ", SystemAction::EmptyTrash).unwrap();
        assert_eq!(label, MatchedName::Name);
    }

    #[test]
    fn usage_keys_do_not_look_like_app_paths_and_differ_per_action() {
        let keys: std::collections::HashSet<PathBuf> =
            SystemAction::ALL.iter().map(|a| a.usage_key()).collect();
        assert_eq!(keys.len(), SystemAction::ALL.len());
        assert!(keys.iter().all(|k| !k.starts_with("/")));
    }

    #[test]
    fn commands_do_not_ask_again_through_os_dialogs() {
        assert_eq!(
            command_for(SystemAction::Sleep),
            ("pmset", vec!["sleepnow"])
        );
        assert_eq!(
            command_for(SystemAction::DisplaySleep),
            ("pmset", vec!["displaysleepnow"])
        );
        // 画面のロックは OS の「画面をロック」のキー（⌃⌘Q）、ゴミ箱は Finder に空にさせる
        let (program, args) = command_for(SystemAction::LockScreen);
        assert_eq!(program, "osascript");
        assert!(args[1].contains(r#"keystroke "q" using {control down, command down}"#));
        let (program, args) = command_for(SystemAction::EmptyTrash);
        assert_eq!(program, "osascript");
        assert!(args[1].contains(r#"tell application "Finder" to empty trash"#));
        // ログアウト・再起動・システム終了は「確かめずに行う」ほうの Apple Event
        for (action, event) in [
            (SystemAction::LogOut, "aevtrlgo"),
            (SystemAction::Restart, "aevtrrst"),
            (SystemAction::ShutDown, "aevtrsdn"),
        ] {
            let (program, args) = command_for(action);
            assert_eq!(program, "osascript");
            assert!(args[1].contains(event), "{action:?}: {args:?}");
        }
    }

    #[test]
    fn the_fake_remembers_what_it_was_asked_to_do() {
        let fake = RecordingSystem::default();
        fake.run(SystemAction::LockScreen).unwrap();
        assert_eq!(fake.ran(), [SystemAction::LockScreen]);

        let failing = RecordingSystem::failing();
        assert!(failing.run(SystemAction::EmptyTrash).is_err());
        assert_eq!(failing.ran(), [SystemAction::EmptyTrash]);
    }
}
