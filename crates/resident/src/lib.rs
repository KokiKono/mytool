//! メニューバーに常駐し、メニューとショートカットで要望入力画面を出す・隠す部分のうち、GPUI に依存しないもの。
//!
//! - 「出す・隠す」の状態遷移（[`Resident`]）
//! - メニューバーのメニューとグローバルショートカットの登録（[`StatusMenu`] と [`GlobalHotkey`] の向こう）
//! - アプリを Dock から外す・前面に出す・隠す（[`Presence`] の向こう）
//!
//! OS に触る本物は [`macos`] にある。テストでは偽物に差し替える。

#[cfg(target_os = "macos")]
pub mod macos;

use std::sync::Arc;

/// 画面の外から届く出来事。メニュー・ショートカット・ウィンドウの操作を、この 1 つの型にそろえて状態遷移に渡す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// メニューの「要望を書く」を選んだ
    Compose,
    /// グローバルショートカットを押した
    Toggle,
    /// ウィンドウの閉じるボタンを押した。アプリは終わらせず、隠すだけにする
    CloseRequested,
    /// ウィンドウが前面（キー入力を受ける状態）になった・外れた
    Activated(bool),
    /// メニューの「終了」を選んだ
    Quit,
}

/// 状態遷移の結果、画面の側で行うこと。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// 要望入力画面を前面に出し、入力欄にフォーカスを入れる
    Show,
    /// 要望入力画面を隠し、直前に使っていたアプリへ戻す
    Hide,
    Quit,
    Nothing,
}

/// 要望入力画面がいま見えているか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Hidden,
    /// `active` はウィンドウが前面にあってキー入力を受けているか。
    /// 他のアプリをクリックすると、見えたまま `false` になる
    Shown {
        active: bool,
    },
}

/// 「出す・隠す」の状態遷移。
///
/// ショートカットは、画面が前面にあるときだけ隠す。他のアプリの後ろにあるときに押したら、隠さずに前面へ出す。
/// 他のアプリで作業中に押す人は書きたくて押しているので、後ろにある画面を隠すと 2 回押させることになるため。
#[derive(Debug)]
pub struct Resident {
    visibility: Visibility,
}

impl Resident {
    pub fn new(visibility: Visibility) -> Self {
        Self { visibility }
    }

    pub fn visibility(&self) -> Visibility {
        self.visibility
    }

    pub fn handle(&mut self, event: Event) -> Action {
        use Visibility::*;
        let (next, action) = match (self.visibility, event) {
            (_, Event::Quit) => (self.visibility, Action::Quit),
            (Shown { active: true }, Event::Toggle) => (Hidden, Action::Hide),
            (_, Event::Toggle | Event::Compose) => (Shown { active: true }, Action::Show),
            (_, Event::CloseRequested) => (Hidden, Action::Hide),
            // 隠した後にウィンドウが前面から外れた知らせが遅れて届いても、隠したままにする
            (Hidden, Event::Activated(false)) => (Hidden, Action::Nothing),
            (_, Event::Activated(active)) => (Shown { active }, Action::Nothing),
        };
        self.visibility = next;
        action
    }
}

/// グローバルショートカットのキー。今は既定の ⌥⌘Space だけを使う（変える設定画面は作らない）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Space,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub control: bool,
    pub option: bool,
    pub shift: bool,
    pub command: bool,
    pub key: Key,
}

impl Shortcut {
    /// 既定のショートカット ⌥⌘Space。
    pub const DEFAULT: Self = Self {
        control: false,
        option: true,
        shift: false,
        command: true,
        key: Key::Space,
    };

    /// メニューや案内に出す表記。macOS のメニューと同じ ⌃⌥⇧⌘ の順に並べる。
    pub fn label(&self) -> String {
        let mut s = String::new();
        for (on, mark) in [
            (self.control, "⌃"),
            (self.option, "⌥"),
            (self.shift, "⇧"),
            (self.command, "⌘"),
        ] {
            if on {
                s.push_str(mark);
            }
        }
        s.push_str(match self.key {
            Key::Space => "Space",
        });
        s
    }
}

/// メニューバーのメニューの 1 行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    /// 選ぶと `event` が届く行。`shortcut` は行の右に出す表記
    Item {
        label: String,
        shortcut: Option<Shortcut>,
        event: Event,
    },
    /// 選べない案内の行（ショートカットを登録できなかったときの説明に使う）
    Note(String),
    Separator,
}

/// 出来事を画面の側へ届ける口。メニューやショートカットの知らせは OS のコールバックから来るので、
/// どのスレッドから呼ばれても安全なものにする。
pub type Emit = Arc<dyn Fn(Event) + Send + Sync>;

/// メニューバーにアイコンとメニューを出す。
pub trait StatusMenu {
    /// 登録したアイコンとメニューは、この値を捨てるまで出たままにする。
    fn install(&mut self, entries: &[MenuEntry], emit: Emit) -> Result<(), String>;
}

/// 他のアプリが前面でも効くショートカットを登録する。押すたびに [`Event::Toggle`] を届ける。
pub trait GlobalHotkey {
    fn register(&mut self, shortcut: Shortcut, emit: Emit) -> Result<(), String>;
}

/// アプリ全体の見え方を変える。
pub trait Presence {
    /// Dock とアプリの切り替え（⌘Tab）に出さない
    fn hide_from_dock(&self);
    /// 隠していたら戻し、他のアプリより前に出す
    fn bring_to_front(&self);
    /// アプリのウィンドウを隠し、直前に使っていたアプリへ戻す
    fn hide(&self);
}

/// 登録の結果。メニューを出せたかどうかと、ショートカットを登録できなかった理由。
#[derive(Debug, PartialEq, Eq)]
pub struct Installed {
    pub menu: Result<(), String>,
    pub hotkey: Result<(), String>,
}

/// ショートカットを登録し、その結果を反映したメニューを出す。
///
/// ショートカットが他のアプリと重なって登録できなくても止めない。メニューの「要望を書く」からは使えるので、
/// 登録できなかったことをメニューの中に書いて知らせる。
pub fn install(
    menu: &mut dyn StatusMenu,
    hotkey: &mut dyn GlobalHotkey,
    shortcut: Shortcut,
    emit: Emit,
) -> Installed {
    let registered = hotkey.register(shortcut, emit.clone());
    let entries = menu_entries(shortcut, registered.is_ok());
    Installed {
        menu: menu.install(&entries, emit),
        hotkey: registered,
    }
}

/// メニューの中身。ショートカットを登録できたときだけ、「要望を書く」の右にその表記を出す。
pub fn menu_entries(shortcut: Shortcut, hotkey_registered: bool) -> Vec<MenuEntry> {
    let mut entries = vec![MenuEntry::Item {
        label: "要望を書く".into(),
        shortcut: hotkey_registered.then_some(shortcut),
        event: Event::Compose,
    }];
    if !hotkey_registered {
        entries.push(MenuEntry::Note(format!(
            "{} は他のアプリが使っていて登録できなかった",
            shortcut.label()
        )));
    }
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::Item {
        label: "終了".into(),
        shortcut: None,
        event: Event::Quit,
    });
    entries
}

/// メニューバーのアイコンの絵（RGBA、`ICON_SIZE` 四方、Retina 向けに 2 倍の細かさ）。
/// 吹き出しの形で、中に 3 つの点を抜く。macOS がメニューバーの明暗に合わせて塗り直すよう、
/// 色は黒だけにして濃さ（アルファ）で形を表す。
pub const ICON_SIZE: u32 = 32;

pub fn icon_rgba() -> Vec<u8> {
    const SAMPLES: u32 = 4;
    let size = ICON_SIZE;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut hits = 0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let px = x as f32 + (sx as f32 + 0.5) / SAMPLES as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SAMPLES as f32;
                    if in_bubble(px, py) {
                        hits += 1;
                    }
                }
            }
            let alpha = (hits * 255 / (SAMPLES * SAMPLES)) as u8;
            rgba.extend_from_slice(&[0, 0, 0, alpha]);
        }
    }
    rgba
}

/// 32 四方の座標で、吹き出しの内側（点の穴を除く）か。
fn in_bubble(x: f32, y: f32) -> bool {
    let body = in_rounded_rect(x, y, (3.0, 5.0, 29.0, 23.0), 6.0);
    // 左下へ伸びる尾。(8,22)・(15,22)・(7,29) の三角形
    let tail = in_triangle((x, y), (8.0, 22.0), (15.0, 22.0), (7.0, 29.0));
    let dot = [10.0, 16.0, 22.0]
        .iter()
        .any(|cx| (x - cx).powi(2) + (y - 14.0).powi(2) < 2.2_f32.powi(2));
    (body || tail) && !dot
}

fn in_rounded_rect(x: f32, y: f32, (l, t, r, b): (f32, f32, f32, f32), radius: f32) -> bool {
    if x < l || x > r || y < t || y > b {
        return false;
    }
    let cx = x.clamp(l + radius, r - radius);
    let cy = y.clamp(t + radius, b - radius);
    (x - cx).powi(2) + (y - cy).powi(2) <= radius.powi(2)
}

fn in_triangle(p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
    let side = |p: (f32, f32), q: (f32, f32), r: (f32, f32)| {
        (p.0 - r.0) * (q.1 - r.1) - (q.0 - r.0) * (p.1 - r.1)
    };
    let d1 = side(p, a, b);
    let d2 = side(p, b, c);
    let d3 = side(p, c, a);
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

#[cfg(test)]
mod tests;
