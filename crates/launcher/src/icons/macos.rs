//! macOS で、Finder で見えるアイコンを取り出す（`NSWorkspace.iconForFile:`）。
//! 規則は持たず、[`IconSource`] の口を OS に取り次ぐだけにする。覚えておくのは [`super::IconCache`] がする。

use std::io;
use std::path::Path;

use objc2::AnyThread;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSDeviceRGBColorSpace, NSGraphicsContext, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

use super::IconSource;

/// `NSWorkspace` からアイコンを取り出す。アプリはそのアプリのアイコン、ファイルは種類のアイコン（Finder と同じもの）になる
#[derive(Debug, Default)]
pub struct WorkspaceIcons;

impl IconSource for WorkspaceIcons {
    fn icon_png(&self, path: &Path, pixels: u32) -> io::Result<Vec<u8>> {
        let path = path
            .to_str()
            .ok_or_else(|| io::Error::other("パスを文字にできない"))?;
        // 別のスレッドで呼ぶので、作った Objective-C のものはここで手放す
        autoreleasepool(|_| draw_png(path, pixels))
    }
}

/// アイコンを一辺 `pixels` の四角に描き、PNG にする。
/// アイコンは大きさの違う絵をいくつも持つので、そのまま PNG にすると一番大きい絵（1024 ピクセルなど）になる。
/// 決まった大きさの絵の上に描き直して、小さく保つ
fn draw_png(path: &str, pixels: u32) -> io::Result<Vec<u8>> {
    let side = pixels as isize;
    let icon = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path));
    // SAFETY: planes に null を渡すと、AppKit が絵の置き場を用意する。ほかの引数は RGBA 8 ビットの絵を表す
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            side,
            side,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }
    .ok_or_else(|| io::Error::other("アイコンを描く絵を作れない"))?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)
        .ok_or_else(|| io::Error::other("アイコンを描く先を作れない"))?;
    // 描く先はスレッドごとなので、ほかのスレッドの描画には触れない。描き終えたら元に戻す
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    icon.drawInRect(NSRect::new(
        NSPoint::new(0., 0.),
        NSSize::new(pixels as f64, pixels as f64),
    ));
    context.flushGraphics();
    NSGraphicsContext::restoreGraphicsState_class();
    // SAFETY: 空の設定で PNG に書き出す
    let data = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .ok_or_else(|| io::Error::other("アイコンを PNG にできない"))?;
    Ok(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PNG の頭（IHDR）に書かれた幅と高さ
    fn png_size(png: &[u8]) -> (u32, u32) {
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "PNG ではない");
        let at = |i: usize| u32::from_be_bytes(png[i..i + 4].try_into().unwrap());
        (at(16), at(20))
    }

    #[test]
    fn 別のスレッドから_決まった大きさのpngで取り出せる() {
        // どの Mac にもあるフォルダ（起動ディスクの根）のアイコン。利用者のファイルには触れない
        let png = std::thread::spawn(|| WorkspaceIcons.icon_png(Path::new("/"), 64))
            .join()
            .unwrap()
            .unwrap();
        assert_eq!(png_size(&png), (64, 64));
    }
}
