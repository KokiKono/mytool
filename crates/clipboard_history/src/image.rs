//! コピーした画像 1 枚と、その扱い（hash、大きさの読み取り、縮小画像、形式の変換）。
//!
//! - クリップボードから受け取るのは PNG か TIFF のどちらか 1 つ（両方あれば PNG）。受け取ったバイト列をそのまま覚える
//! - 同じ画像かどうかは、バイト列の hash で見分ける（hash が同じときだけバイト列も比べて、取り違えを防ぐ）
//! - 大きさはファイルの頭（ヘッダ）だけを読んで知る。全体を読み解けない壊れた画像でも、頭が読めれば大きさは出る
//! - 一覧に出す縮小画像と、クリップボードへ戻すときのもう一方の形式は、必要になったときに作る

use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::sync::Arc;

use image::{DynamicImage, ImageReader};

/// macOS の `NSPasteboardTypePNG` と同じ値。
pub const PNG_TYPE: &str = "public.png";
/// macOS の `NSPasteboardTypeTIFF` と同じ値。
pub const TIFF_TYPE: &str = "public.tiff";

/// 検索で画像の行に合う語。画像の行には文字列が無いので、この語（の頭の部分）で探したときだけ出す。
pub const IMAGE_WORD: &str = "画像";

/// 画像の形式。クリップボードで扱うのは PNG と TIFF だけ。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    Png,
    Tiff,
}

impl ImageFormat {
    /// 他のアプリで貼り付けられるよう、クリップボードへ戻すときに書く形式（この順に書く）。
    pub const ALL: [ImageFormat; 2] = [ImageFormat::Png, ImageFormat::Tiff];

    /// クリップボードの型の名前（[`PNG_TYPE`]・[`TIFF_TYPE`]）
    pub fn pasteboard_type(self) -> &'static str {
        match self {
            Self::Png => PNG_TYPE,
            Self::Tiff => TIFF_TYPE,
        }
    }

    /// クリップボードの型の名前から。PNG と TIFF 以外は `None`
    pub fn from_pasteboard_type(ty: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.pasteboard_type() == ty)
    }

    fn codec(self) -> image::ImageFormat {
        match self {
            Self::Png => image::ImageFormat::Png,
            Self::Tiff => image::ImageFormat::Tiff,
        }
    }
}

/// 画像を読み解けなかった・作れなかった。
#[derive(Debug)]
pub struct ImageError(image::ImageError);

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "画像を読めませんでした（{}）", self.0)
    }
}

impl std::error::Error for ImageError {}

impl From<image::ImageError> for ImageError {
    fn from(e: image::ImageError) -> Self {
        Self(e)
    }
}

/// コピーした画像 1 枚。バイト列は `Arc` で持つので、複製しても中身は写さない。
#[derive(Clone)]
pub struct ClipImage {
    format: ImageFormat,
    bytes: Arc<[u8]>,
    hash: u64,
    width: u32,
    height: u32,
}

impl fmt::Debug for ClipImage {
    // バイト列は長いので出さない
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClipImage")
            .field("format", &self.format)
            .field("bytes", &self.bytes.len())
            .field("hash", &format_args!("{:016x}", self.hash))
            .field("size", &self.size_label())
            .finish()
    }
}

impl PartialEq for ClipImage {
    fn eq(&self, other: &Self) -> bool {
        self.same_content(other)
    }
}

impl Eq for ClipImage {}

impl ClipImage {
    /// クリップボードから受け取ったバイト列から作る。頭を読んで大きさが分からなければ（画像でない・壊れている・
    /// 幅か高さが 0）エラー
    pub fn new(format: ImageFormat, bytes: Vec<u8>) -> Result<Self, ImageError> {
        let (width, height) =
            ImageReader::with_format(Cursor::new(&bytes), format.codec()).into_dimensions()?;
        if width == 0 || height == 0 {
            return Err(ImageError(image::ImageError::Limits(
                image::error::LimitError::from_kind(image::error::LimitErrorKind::DimensionError),
            )));
        }
        Ok(Self {
            format,
            hash: content_hash(&bytes),
            bytes: bytes.into(),
            width,
            height,
        })
    }

    pub fn format(&self) -> ImageFormat {
        self.format
    }

    /// 受け取ったままのバイト列
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// バイト列の hash。同じ実行の中でだけ比べる（保存はしない）
    pub fn hash(&self) -> u64 {
        self.hash
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// 覚えておくのに使うメモリ（バイト列の長さ）
    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    /// 中身が同じ画像か。hash で見分け、hash が同じときだけバイト列も比べる
    pub fn same_content(&self, other: &Self) -> bool {
        self.hash == other.hash && self.bytes == other.bytes
    }

    /// 「1280×720」のような大きさの表記
    pub fn size_label(&self) -> String {
        format!("{}×{}", self.width, self.height)
    }

    /// `format` の形式のバイト列。受け取った形式なら写すだけ、違えば読み解いて作り直す
    pub fn encode(&self, format: ImageFormat) -> Result<Vec<u8>, ImageError> {
        if format == self.format {
            return Ok(self.bytes.to_vec());
        }
        encode(&self.decode()?, format)
    }

    /// クリップボードへ戻すときに書く、PNG と TIFF の両方のバイト列（[`ImageFormat::ALL`] の順）。
    /// もう一方の形式を作れないときは、受け取った形式だけを返す（貼り付けられるアプリは減るが、戻せないよりよい）
    pub fn representations(&self) -> Vec<(ImageFormat, Vec<u8>)> {
        let decoded = self.decode().ok();
        ImageFormat::ALL
            .into_iter()
            .filter_map(|format| {
                if format == self.format {
                    return Some((format, self.bytes.to_vec()));
                }
                let bytes = encode(decoded.as_ref()?, format).ok()?;
                Some((format, bytes))
            })
            .collect()
    }

    /// 縦横の比を保って `max` × `max` に収めた縮小画像（PNG）。元が小さければ大きくはしない
    pub fn thumbnail(&self, max: u32) -> Result<Vec<u8>, ImageError> {
        let image = self.decode()?;
        let image = if image.width() <= max && image.height() <= max {
            image
        } else {
            image.thumbnail(max, max)
        };
        encode(&image, ImageFormat::Png)
    }

    fn decode(&self) -> Result<DynamicImage, ImageError> {
        Ok(image::load_from_memory_with_format(
            &self.bytes,
            self.format.codec(),
        )?)
    }
}

fn content_hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

fn encode(image: &DynamicImage, format: ImageFormat) -> Result<Vec<u8>, ImageError> {
    // TIFF は 16 ビットや浮動小数の色を書けない組み合わせがあるので、8 ビットの RGBA にそろえてから書く
    let image = DynamicImage::ImageRgba8(image.to_rgba8());
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, format.codec())?;
    Ok(out.into_inner())
}

/// 検索語 `query`（前後の空白を落として小文字にしたもの）で画像の行を出すか。
/// 空なら出す（全件）。それ以外は [`IMAGE_WORD`] の頭の部分（「画」「画像」）のときだけ出す。
/// 打ちかけの「画」でも出すのは、1 文字ずつ絞り込まれていく様子を文字列の行とそろえるため
pub fn image_matches(query: &str) -> bool {
    query.is_empty() || IMAGE_WORD.starts_with(query)
}

/// テストとデモで使う作り物の画像。リポジトリの中で描く単色と図形だけで、利用者の画像は使わない。
pub mod sample {
    use image::{Rgba, RgbaImage};

    use super::{ClipImage, ImageFormat, encode};

    /// `rgb` 一色の画像を `format` で書いたバイト列
    pub fn solid(width: u32, height: u32, rgb: [u8; 3], format: ImageFormat) -> Vec<u8> {
        let [r, g, b] = rgb;
        draw(width, height, format, |_, _| [r, g, b])
    }

    /// 背景 `bg` に、`fg` の円と、その右下に重なる四角を描いた画像を `format` で書いたバイト列
    pub fn shapes(
        width: u32,
        height: u32,
        bg: [u8; 3],
        fg: [u8; 3],
        format: ImageFormat,
    ) -> Vec<u8> {
        let (w, h) = (width as f32, height as f32);
        let (cx, cy, r) = (w * 0.4, h * 0.45, w.min(h) * 0.28);
        let accent = [255 - fg[0], 255 - fg[1] / 2, fg[2] / 2 + 100];
        draw(width, height, format, |x, y| {
            let (x, y) = (x as f32, y as f32);
            let in_circle = (x - cx).powi(2) + (y - cy).powi(2) <= r * r;
            let in_square = x >= w * 0.5 && x <= w * 0.85 && y >= h * 0.5 && y <= h * 0.88;
            match (in_circle, in_square) {
                (_, true) => accent,
                (true, false) => fg,
                _ => bg,
            }
        })
    }

    /// [`solid`] を [`ClipImage`] にしたもの
    pub fn solid_image(width: u32, height: u32, rgb: [u8; 3], format: ImageFormat) -> ClipImage {
        ClipImage::new(format, solid(width, height, rgb, format)).expect("作り物の画像が読めない")
    }

    fn draw(
        width: u32,
        height: u32,
        format: ImageFormat,
        pixel: impl Fn(u32, u32) -> [u8; 3],
    ) -> Vec<u8> {
        let image = RgbaImage::from_fn(width, height, |x, y| {
            let [r, g, b] = pixel(x, y);
            Rgba([r, g, b, 255])
        });
        encode(&image.into(), format).expect("作り物の画像を書けない")
    }
}

#[cfg(test)]
mod tests {
    use super::sample::{shapes, solid, solid_image};
    use super::*;

    #[test]
    fn the_size_is_read_from_png_and_tiff() {
        for format in ImageFormat::ALL {
            let image = ClipImage::new(format, solid(1280, 720, [10, 20, 30], format)).unwrap();
            assert_eq!((image.width(), image.height()), (1280, 720), "{format:?}");
            assert_eq!(image.size_label(), "1280×720");
            assert_eq!(image.format(), format);
        }
    }

    #[test]
    fn the_size_comes_from_the_header_even_if_the_rest_is_cut_off() {
        // 末尾（画素の続きと終わりの印）を切った PNG。大きさは読めるが、全体は読み解けない
        let mut bytes = solid(300, 200, [1, 2, 3], ImageFormat::Png);
        bytes.truncate(bytes.len() - 20);
        let image = ClipImage::new(ImageFormat::Png, bytes).unwrap();
        assert_eq!(image.size_label(), "300×200");
        assert!(image.thumbnail(64).is_err());
    }

    #[test]
    fn bytes_that_are_not_an_image_are_rejected() {
        assert!(ClipImage::new(ImageFormat::Png, b"not an image".to_vec()).is_err());
        assert!(ClipImage::new(ImageFormat::Tiff, Vec::new()).is_err());
        // PNG を TIFF として渡されたときも読めない
        let png = solid(4, 4, [0, 0, 0], ImageFormat::Png);
        assert!(ClipImage::new(ImageFormat::Tiff, png).is_err());
    }

    #[test]
    fn the_same_bytes_are_the_same_image_and_different_bytes_are_not() {
        let a = solid_image(64, 64, [255, 0, 0], ImageFormat::Png);
        let again = solid_image(64, 64, [255, 0, 0], ImageFormat::Png);
        // 色だけ違う。大きさが同じでも別の画像
        let other_color = solid_image(64, 64, [0, 0, 255], ImageFormat::Png);
        // 同じ絵でも形式が違えばバイト列が違うので別の画像として扱う
        let as_tiff = solid_image(64, 64, [255, 0, 0], ImageFormat::Tiff);

        assert_eq!(a.hash(), again.hash());
        assert!(a.same_content(&again));
        assert!(!a.same_content(&other_color));
        assert_ne!(a.hash(), other_color.hash());
        assert!(!a.same_content(&as_tiff));
    }

    #[test]
    fn the_byte_len_is_the_length_of_the_received_bytes() {
        let bytes = solid(32, 16, [9, 9, 9], ImageFormat::Tiff);
        let len = bytes.len();
        assert_eq!(
            ClipImage::new(ImageFormat::Tiff, bytes).unwrap().byte_len(),
            len
        );
    }

    #[test]
    fn representations_are_png_and_tiff_of_the_same_picture() {
        for format in ImageFormat::ALL {
            let image = ClipImage::new(format, shapes(120, 80, [0; 3], [200; 3], format)).unwrap();

            let reps = image.representations();

            assert_eq!(
                reps.iter().map(|(f, _)| *f).collect::<Vec<_>>(),
                ImageFormat::ALL
            );
            // 受け取った形式は受け取ったまま、もう一方は同じ大きさ・同じ画素で作り直す
            let received = reps.iter().find(|(f, _)| *f == format).unwrap();
            assert_eq!(received.1, image.bytes());
            let pixels = |f: ImageFormat, b: &[u8]| {
                image::load_from_memory_with_format(b, f.codec())
                    .unwrap()
                    .to_rgba8()
            };
            for (f, bytes) in &reps {
                let read = ClipImage::new(*f, bytes.clone()).unwrap();
                assert_eq!(read.size_label(), "120×80");
                assert_eq!(pixels(*f, bytes), pixels(format, image.bytes()), "{f:?}");
            }
        }
    }

    #[test]
    fn a_broken_image_is_restored_only_in_the_received_format() {
        let mut bytes = solid(300, 200, [1, 2, 3], ImageFormat::Png);
        bytes.truncate(bytes.len() - 20);
        let image = ClipImage::new(ImageFormat::Png, bytes.clone()).unwrap();

        assert_eq!(image.representations(), [(ImageFormat::Png, bytes)]);
    }

    #[test]
    fn the_thumbnail_fits_in_the_box_and_keeps_the_aspect_ratio() {
        // 左: 元の大きさ、右: 64×64 に収めた縮小画像の大きさ
        let cases = [
            ((1280, 720), (64, 36)),
            ((300, 600), (32, 64)),
            ((40, 20), (40, 20)), // 小さいものは大きくしない
        ];
        for ((w, h), expected) in cases {
            let image = solid_image(w, h, [0, 128, 0], ImageFormat::Tiff);
            let thumb = ClipImage::new(ImageFormat::Png, image.thumbnail(64).unwrap()).unwrap();
            assert_eq!((thumb.width(), thumb.height()), expected, "{w}×{h}");
        }
    }

    #[test]
    fn only_the_image_word_finds_images() {
        // 左: 検索語（前後の空白を落として小文字にしたもの）、右: 画像の行を出すか
        let cases = [
            ("", true),
            ("画像", true),
            ("画", true), // 打ちかけ
            ("像", false),
            ("画像です", false),
            ("png", false),
            ("1280", false),
            ("image", false),
        ];
        for (query, expected) in cases {
            assert_eq!(image_matches(query), expected, "{query:?}");
        }
    }

    #[test]
    fn pasteboard_types_map_to_formats() {
        assert_eq!(
            ImageFormat::from_pasteboard_type("public.png"),
            Some(ImageFormat::Png)
        );
        assert_eq!(
            ImageFormat::from_pasteboard_type("public.tiff"),
            Some(ImageFormat::Tiff)
        );
        assert_eq!(ImageFormat::from_pasteboard_type("public.jpeg"), None);
    }
}
