//! 画面（ウィンドウ）をどこに、どの大きさで出すかを決める規則と、最後の位置と大きさの保存。
//!
//! 座標は gpui に合わせ、ウィンドウがある画面（ディスプレイ）の左上を原点にした論理ピクセルで持つ。
//! gpui 0.2.2 はディスプレイどうしの並び（どの画面がどの画面の右にあるか）を教えないので、
//! 「どの画面の上の、どこか」を組で覚える。画面は再起動しても変わらない UUID で見分ける。
//!
//! - 初めて出すとき: 要望入力画面は主の画面の真ん中、ランチャーとクリップボード履歴は主の画面の上寄りの真ん中（[`initial`]）
//! - 覚えた画面が今つながっていない、または覚えた位置がその画面と重ならない: 主の画面の真ん中（[`place`]）
//! - 一部だけはみ出す: 画面に収まるよう縮め、寄せる

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::Screen;

/// ディスプレイの上の四角。`x`・`y` は左上の角。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// 2 つの四角が重なる部分の面積。重ならなければ 0。
    fn overlap(&self, other: &Rect) -> f32 {
        let w = (self.x + self.w).min(other.x + other.w) - self.x.max(other.x);
        let h = (self.y + self.h).min(other.y + other.h) - self.y.max(other.y);
        if w <= 0.0 || h <= 0.0 { 0.0 } else { w * h }
    }

    /// ファイルから読んだ値などで、置ける四角か。小さすぎるウィンドウは、つかめず元に戻せないので置かない
    fn is_usable(&self) -> bool {
        [self.x, self.y, self.w, self.h]
            .iter()
            .all(|v| v.is_finite())
            && self.w >= MIN_SIZE
            && self.h >= MIN_SIZE
    }
}

/// 覚えた大きさをそのまま使ってよい最小の幅と高さ。これより小さければ、初めての大きさに戻す
pub const MIN_SIZE: f32 = 120.0;

/// 今つながっているディスプレイ 1 枚。`id` は再起動しても変わらない見分けの名前（macOS ではディスプレイの UUID）。
#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    pub id: String,
    pub w: f32,
    pub h: f32,
}

impl Display {
    pub fn new(id: impl Into<String>, w: f32, h: f32) -> Self {
        Self {
            id: id.into(),
            w,
            h,
        }
    }

    fn rect(&self) -> Rect {
        Rect::new(0.0, 0.0, self.w, self.h)
    }
}

/// 1 つの画面の、最後の位置と大きさ。`display` は、そのときウィンドウがあったディスプレイの `id`。
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub display: String,
    pub rect: Rect,
}

/// 出す場所。`display` のディスプレイの上の `rect` に出す。
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub display: String,
    pub rect: Rect,
}

/// 初めて出すときの位置。
///
/// 要望入力画面は腰を据えて書く画面なので真ん中に出す。ランチャーとクリップボード履歴は、作業の途中に一瞬使う画面なので、
/// Spotlight と同じく上寄りに出し、画面の下半分にある作業中の内容を隠しにくくする（上と下の余白を 1 : 3 にする）。
/// 画面より大きいときは、画面の大きさまで縮める。
pub fn initial(screen: Screen, size: (f32, f32), primary: &Display) -> Placement {
    let w = size.0.min(primary.w);
    let h = size.1.min(primary.h);
    let x = (primary.w - w) / 2.0;
    let y = match screen {
        Screen::Compose => (primary.h - h) / 2.0,
        Screen::Clipboard | Screen::Launcher => (primary.h - h) / 4.0,
    };
    Placement {
        display: primary.id.clone(),
        rect: Rect::new(x, y, w, h),
    }
}

/// 覚えた位置（無ければ初めての位置）から、今のディスプレイの並びで出す場所を決める。
///
/// - 覚えていない、または覚えた値が壊れている（大きさが小さすぎる・数でない）: [`initial`]
/// - 覚えたディスプレイが今つながっていない、または覚えた位置がそのディスプレイとまったく重ならない
///   （ディスプレイを外した、解像度を下げた後など）: 覚えた大きさのまま、主の画面の真ん中
/// - 一部だけはみ出す: はみ出さないよう縮めてから、ディスプレイの内側へ寄せる
///
/// `primary` は主の画面。`displays` に含まれていなくてもよい。
pub fn place(
    screen: Screen,
    saved: Option<&Saved>,
    displays: &[Display],
    primary: &Display,
    default_size: (f32, f32),
) -> Placement {
    let Some(saved) = saved.filter(|s| s.rect.is_usable()) else {
        return initial(screen, default_size, primary);
    };
    let on = displays
        .iter()
        .find(|d| d.id == saved.display)
        .filter(|d| saved.rect.overlap(&d.rect()) > 0.0);
    match on {
        Some(display) => Placement {
            display: display.id.clone(),
            rect: fit(saved.rect, display),
        },
        None => {
            let w = saved.rect.w.min(primary.w);
            let h = saved.rect.h.min(primary.h);
            Placement {
                display: primary.id.clone(),
                rect: Rect::new((primary.w - w) / 2.0, (primary.h - h) / 2.0, w, h),
            }
        }
    }
}

/// ディスプレイからはみ出す分を縮め、内側へ寄せる。
fn fit(rect: Rect, display: &Display) -> Rect {
    let w = rect.w.min(display.w);
    let h = rect.h.min(display.h);
    Rect::new(
        rect.x.clamp(0.0, display.w - w),
        rect.y.clamp(0.0, display.h - h),
        w,
        h,
    )
}

/// 覚える四角を、OS が教える窓の枠から求める。
///
/// gpui は窓を開くとき、渡した大きさを中身（タイトルバーを除いた部分）の大きさとして使い、位置は枠の左上に合わせる。
/// 一方、開いた後に読める位置と大きさは、タイトルバーを含む枠のもの。枠の大きさをそのまま覚えると、
/// 出し直すたびにタイトルバーの分だけ窓が伸びていくので、位置は枠の左上、大きさは中身の大きさにそろえる。
///
/// - `restore`: 覚えたい枠（全画面にしているときは、全画面を抜けたときに戻る枠）
/// - `frame` と `content`: 今の枠と中身の大きさ（幅, 高さ）。差がタイトルバーなどの縁の大きさ
pub fn content_rect(restore: Rect, frame: (f32, f32), content: (f32, f32)) -> Rect {
    let chrome_w = (frame.0 - content.0).max(0.0);
    let chrome_h = (frame.1 - content.1).max(0.0);
    Rect::new(
        restore.x,
        restore.y,
        restore.w - chrome_w,
        restore.h - chrome_h,
    )
}

/// 画面ごとに覚えた位置と大きさ。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    saved: HashMap<Screen, Saved>,
}

impl Places {
    pub fn get(&self, screen: Screen) -> Option<&Saved> {
        self.saved.get(&screen)
    }

    pub fn set(&mut self, screen: Screen, saved: Saved) {
        self.saved.insert(screen, saved);
    }

    /// 保存ファイルの中身。1 行に 1 画面、タブ区切りで「画面の名前・ディスプレイ・x・y・幅・高さ」。
    /// 人が開いても読めるよう、表の形にする
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for screen in Screen::ALL {
            if let Some(s) = self.saved.get(&screen) {
                out.push_str(&format!(
                    "{}\t{}\t{}\t{}\t{}\t{}\n",
                    file_name(screen),
                    s.display,
                    s.rect.x,
                    s.rect.y,
                    s.rect.w,
                    s.rect.h
                ));
            }
        }
        out
    }

    /// 保存ファイルの中身を読む。読めない行は飛ばす。その画面は覚えていないことになり、初めての位置で出す
    pub fn from_text(text: &str) -> Self {
        let mut places = Self::default();
        for line in text.lines() {
            if let Some((screen, saved)) = parse_line(line) {
                places.set(screen, saved);
            }
        }
        places
    }
}

fn file_name(screen: Screen) -> &'static str {
    match screen {
        Screen::Compose => "compose",
        Screen::Clipboard => "clipboard",
        Screen::Launcher => "launcher",
    }
}

fn parse_line(line: &str) -> Option<(Screen, Saved)> {
    let cols: Vec<&str> = line.split('\t').collect();
    let [name, display, x, y, w, h] = cols.as_slice() else {
        return None;
    };
    let screen = Screen::ALL.into_iter().find(|s| file_name(*s) == *name)?;
    if display.is_empty() {
        return None;
    }
    let num = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
    Some((
        screen,
        Saved {
            display: display.to_string(),
            rect: Rect::new(num(x)?, num(y)?, num(w)?, num(h)?),
        },
    ))
}

/// 覚えた位置と大きさの保存先。本物は [`FilePlaceStore`]、テストやデモでは [`MemoryPlaceStore`]。
pub trait PlaceStore {
    /// 読めなかったとき（初めての起動、ファイルが壊れている）は、何も覚えていないものとして返す
    fn load(&self) -> Places;
    fn save(&self, places: &Places) -> io::Result<()>;
}

/// データの置き場の下の `windows.tsv` に保存する。
pub struct FilePlaceStore {
    path: PathBuf,
}

impl FilePlaceStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("windows.tsv"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl PlaceStore for FilePlaceStore {
    fn load(&self) -> Places {
        // 文字として読めない（壊れた）ファイルも、無いのと同じに扱う
        fs::read_to_string(&self.path)
            .map(|text| Places::from_text(&text))
            .unwrap_or_default()
    }

    fn save(&self, places: &Places) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        // 書きかけで落ちても前のファイルが壊れないよう、別の名前に書いてから置き換える
        let tmp = self.path.with_extension("tsv.tmp");
        fs::write(&tmp, places.to_text())?;
        fs::rename(&tmp, &self.path)
    }
}

/// ファイルに書かず、覚えるだけの保存先。中身は保存した文字列で持ち、本物と同じく読み直す。
#[derive(Default)]
pub struct MemoryPlaceStore {
    text: Mutex<String>,
}

impl MemoryPlaceStore {
    pub fn new(text: &str) -> Self {
        Self {
            text: Mutex::new(text.into()),
        }
    }

    /// 保存した中身（ファイルなら書かれた文字列）。
    pub fn text(&self) -> String {
        self.text.lock().unwrap().clone()
    }
}

impl PlaceStore for MemoryPlaceStore {
    fn load(&self) -> Places {
        Places::from_text(&self.text())
    }

    fn save(&self, places: &Places) -> io::Result<()> {
        *self.text.lock().unwrap() = places.to_text();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
