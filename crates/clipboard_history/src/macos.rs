//! macOS の本物のクリップボード（`NSPasteboard.generalPasteboard`）。
//! 規則は持たず、[`Pasteboard`] の 4 つを OS にそのまま取り次ぐだけにする。

use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

use crate::pasteboard::{ChangeCount, Pasteboard};

/// OS のクリップボード。
#[derive(Debug, Default)]
pub struct SystemPasteboard;

impl SystemPasteboard {
    fn board(&self) -> objc2::rc::Retained<NSPasteboard> {
        NSPasteboard::generalPasteboard()
    }
}

impl Pasteboard for SystemPasteboard {
    fn change_count(&self) -> ChangeCount {
        self.board().changeCount()
    }

    fn types(&self) -> Vec<String> {
        self.board()
            .types()
            .map(|types| types.iter().map(|t| t.to_string()).collect())
            .unwrap_or_default()
    }

    fn text(&self) -> Option<String> {
        // SAFETY: AppKit が定める定数を読むだけ
        let ty = unsafe { NSPasteboardTypeString };
        self.board().stringForType(ty).map(|s| s.to_string())
    }

    fn write_text(&self, text: &str) {
        let board = self.board();
        board.clearContents();
        // SAFETY: AppKit が定める定数を読むだけ
        let ty = unsafe { NSPasteboardTypeString };
        board.setString_forType(&NSString::from_str(text), ty);
    }
}
