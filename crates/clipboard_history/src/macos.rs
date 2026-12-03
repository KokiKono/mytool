//! macOS の本物のクリップボード（`NSPasteboard.generalPasteboard`）。
//! 規則は持たず、[`Pasteboard`] の口を OS にそのまま取り次ぐだけにする。画像の形式の変換は [`crate::image`] がする。

use objc2_app_kit::{NSPasteboard, NSPasteboardType, NSPasteboardTypeString};
use objc2_foundation::{NSData, NSString};

use crate::formatting::FormatKind;
use crate::image::ImageFormat;
use crate::pasteboard::{ChangeCount, Pasteboard};

/// `format` のクリップボードの型。AppKit の `NSPasteboardTypePNG`・`NSPasteboardTypeTIFF` と同じ値（[`crate::PNG_TYPE`]・[`crate::TIFF_TYPE`]）から作り、
/// 型の名前を [`ImageFormat`] の 1 か所にまとめる
fn image_type(format: ImageFormat) -> objc2::rc::Retained<NSPasteboardType> {
    NSString::from_str(format.pasteboard_type())
}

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

    fn formatting(&self, kind: FormatKind) -> Option<Vec<u8>> {
        let data = self
            .board()
            .dataForType(&NSString::from_str(kind.pasteboard_type()))?;
        Some(data.to_vec())
    }

    fn write_formatted_text(&self, text: &str, formatting: &[(FormatKind, Vec<u8>)]) {
        let board = self.board();
        board.clearContents();
        // SAFETY: AppKit が定める定数を読むだけ
        let ty = unsafe { NSPasteboardTypeString };
        board.setString_forType(&NSString::from_str(text), ty);
        for (kind, bytes) in formatting {
            board.setData_forType(
                Some(&NSData::with_bytes(bytes)),
                &NSString::from_str(kind.pasteboard_type()),
            );
        }
    }

    fn image(&self) -> Option<(ImageFormat, Vec<u8>)> {
        let board = self.board();
        ImageFormat::ALL.into_iter().find_map(|format| {
            let data = board.dataForType(&image_type(format))?;
            Some((format, data.to_vec()))
        })
    }

    fn write_image(&self, representations: &[(ImageFormat, Vec<u8>)]) {
        let board = self.board();
        board.clearContents();
        for (format, bytes) in representations {
            board.setData_forType(Some(&NSData::with_bytes(bytes)), &image_type(*format));
        }
    }
}

/// 利用者の Mac に設定された地域の時差（`NSTimeZone.localTimeZone`）。夏時間の切り替えも OS に任せる
#[derive(Debug, Default)]
pub struct SystemTimeZone;

impl crate::detail::TimeZone for SystemTimeZone {
    fn utc_offset(&self, at: std::time::SystemTime) -> i32 {
        let secs = match at.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs_f64(),
            Err(e) => -e.duration().as_secs_f64(),
        };
        let date = objc2_foundation::NSDate::dateWithTimeIntervalSince1970(secs);
        let zone = objc2_foundation::NSTimeZone::localTimeZone();
        zone.secondsFromGMTForDate(&date) as i32
    }
}
