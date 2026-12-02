//! 設定画面のデモの台本（`MYTOOL_SCREEN=settings MYTOOL_DEMO=<名前>`）。ショートカットは既定から始め、OS には登録しない。

use std::time::Duration;

use resident::Screen::{Clipboard, Compose, Launcher};

use crate::settings::Step;

pub fn scenario(name: &str) -> Option<Vec<Step>> {
    let steps = match name {
        // 3 つのショートカットが並んだ状態
        "list" => vec![],
        // ランチャーの欄を押し、⌃⌥ を押さえてキーを待っている状態
        "recording" => vec![Step::Click(Launcher), Step::Hold("ctrl-alt")],
        // 要望の欄で、クリップボード履歴が使っている ⌃⌘V を押した状態
        "taken" => vec![Step::Click(Compose), Step::Press("ctrl-cmd-v")],
        // 修飾キーなしで K を押した状態
        "no-modifier" => vec![Step::Click(Compose), Step::Press("k")],
        // 配列で位置が変わる記号（⌘[）を押した状態。理由の文言が一番長い
        "unsupported" => vec![Step::Click(Compose), Step::Press("cmd-[")],
        // クリップボード履歴を ⌃⌥V に変えたが、他のアプリが使っていて登録できなかった状態
        "taken-by-other-app" => vec![
            Step::Click(Clipboard),
            Step::Press("ctrl-alt-v"),
            Step::TakenByOtherApp(Clipboard),
        ],
        // 変える・受け付けない・外す・既定に戻すの流れ（動画用）。録画は起動の 2 秒後に始まるので、最初に待つ
        "tour" => vec![
            Step::Wait(Duration::from_millis(3000)),
            Step::Click(Launcher),
            // ⌃⌥ を押さえかけて離し、修飾キーなしで K を押した
            Step::Hold("ctrl-alt"),
            Step::Hold(""),
            Step::Press("k"),
            Step::Wait(Duration::from_millis(1200)),
            Step::Press("ctrl-cmd-v"),
            Step::Wait(Duration::from_millis(1200)),
            Step::Hold("ctrl-alt"),
            Step::Press("ctrl-alt-l"),
            Step::Wait(Duration::from_millis(600)),
            Step::Click(Clipboard),
            Step::Press("backspace"),
            Step::Wait(Duration::from_millis(1200)),
            Step::Reset,
            Step::Wait(Duration::from_millis(1500)),
        ],
        _ => return None,
    };
    Some(steps)
}
