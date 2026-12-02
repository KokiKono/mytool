//! メニューバーに常駐し、メニューとショートカットで各画面を出す・隠す部分のうち、GPUI に依存しないもの。
//!
//! - 画面ごとの「出す・隠す」の状態遷移（[`Resident`]）
//! - メニューバーのメニューとグローバルショートカットの登録（[`StatusMenu`] と [`GlobalHotkey`] の向こう）
//! - アプリを Dock から外す・前面に出す・隠す（[`Presence`] の向こう）
//! - 画面ごとの位置と大きさを決め、覚える（[`place`]）
//!
//! OS に触る本物は [`macos`] にある。テストでは偽物に差し替える。

#[cfg(target_os = "macos")]
pub mod macos;
pub mod place;

use std::sync::Arc;

/// 常駐アプリが出し入れする画面。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Screen {
    /// 要望を AI と練って条件書にする画面
    Compose,
    /// クリップボード履歴
    Clipboard,
    /// アプリを名前で探して開くランチャー
    Launcher,
}

impl Screen {
    /// メニューに並べる順。
    pub const ALL: [Screen; 3] = [Screen::Compose, Screen::Clipboard, Screen::Launcher];

    /// メニューの行の名前。
    pub fn label(self) -> &'static str {
        match self {
            Screen::Compose => "要望を書く",
            Screen::Clipboard => "クリップボード履歴",
            Screen::Launcher => "アプリを開く",
        }
    }

    /// 既定のショートカット。クリップボード履歴は ⌥⌘V が Finder の「項目をここに移動」と重なるので ⌃⌘V にする
    pub fn shortcut(self) -> Shortcut {
        match self {
            Screen::Compose => Shortcut::new(&[Modifier::Option, Modifier::Command], Key::Space),
            Screen::Clipboard => Shortcut::new(&[Modifier::Control, Modifier::Command], Key::V),
            Screen::Launcher => Shortcut::new(&[Modifier::Option, Modifier::Command], Key::O),
        }
    }

    /// `MYTOOL_SCREEN` に書く名前から引く。要望入力画面は名前を書かない起動なので、ここでは引かない
    pub fn from_env_name(name: &str) -> Option<Self> {
        match name {
            "clipboard" => Some(Screen::Clipboard),
            "launcher" => Some(Screen::Launcher),
            _ => None,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// 画面の外から届く出来事。メニュー・ショートカット・ウィンドウの操作を、この 1 つの型にそろえて状態遷移に渡す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// メニューでその画面の行を選んだ
    Open(Screen),
    /// その画面のグローバルショートカットを押した
    Toggle(Screen),
    /// ウィンドウの閉じるボタンや Esc で閉じようとした。アプリは終わらせず、その画面を隠すだけにする
    Close(Screen),
    /// その画面で用が済んだ（ランチャーでアプリを開いた、クリップボード履歴で戻した）
    Done(Screen),
    /// その画面のウィンドウが前面（キー入力を受ける状態）になった・外れた
    Activated(Screen, bool),
    /// メニューの「終了」を選んだ
    Quit,
}

/// 画面を隠した後、キー入力をどこへ渡すか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// 隠した画面は前面に無かった。今の前面をそのままにする
    Keep,
    /// 隠した画面を出す前に使っていた mytool の画面へ戻す
    Screen(Screen),
    /// mytool の外の、直前に使っていたアプリへ戻す。ほかの画面は見えたまま残す
    OtherApp,
    /// もう見えている画面が無いので、アプリごと隠して直前に使っていたアプリへ戻す
    HideApp,
}

/// 状態遷移の結果、画面の側で行うこと。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// その画面を前面に出し、入力欄にフォーカスを入れる。隠れていた画面なら `fresh` で、検索語などを空に戻す
    Show {
        screen: Screen,
        fresh: bool,
    },
    /// その画面だけを隠し、`focus` へキー入力を渡す
    Hide {
        screen: Screen,
        focus: Focus,
    },
    Quit,
    Nothing,
}

/// 1 つの画面がいま見えているか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Hidden,
    /// `active` はウィンドウが前面にあってキー入力を受けているか。
    /// 他のアプリや別の画面をクリックすると、見えたまま `false` になる
    Shown {
        active: bool,
    },
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    visibility: Visibility,
    /// この画面を出したときに前面にあった mytool の画面。隠すときにそこへ戻す
    came_from: Option<Screen>,
}

/// 画面ごとの「出す・隠す」の状態遷移。ある画面の出し入れで、ほかの画面の見え方は変えない。
///
/// ショートカットは、その画面が前面にあるときだけ隠す。他のアプリの後ろにあるときに押したら、隠さずに前面へ出す。
/// 他のアプリで作業中に押す人はその画面を使いたくて押しているので、後ろにある画面を隠すと 2 回押させることになるため。
///
/// 前面の画面を隠したら、その画面を出す前にいた場所へキー入力を戻す。クリップボード履歴で戻した直後に
/// 貼り付けられるよう、元のアプリ（または元の mytool の画面）へ返す。
#[derive(Debug)]
pub struct Resident {
    slots: [Slot; 3],
}

impl Resident {
    /// どの画面も隠れた状態から始める。
    pub fn new() -> Self {
        Self {
            slots: [Slot {
                visibility: Visibility::Hidden,
                came_from: None,
            }; 3],
        }
    }

    pub fn visibility(&self, screen: Screen) -> Visibility {
        self.slots[screen.index()].visibility
    }

    /// 前面にある画面。
    pub fn active(&self) -> Option<Screen> {
        Screen::ALL
            .into_iter()
            .find(|s| self.visibility(*s) == Visibility::Shown { active: true })
    }

    pub fn handle(&mut self, event: Event) -> Action {
        use Visibility::*;
        match event {
            Event::Quit => Action::Quit,
            Event::Toggle(screen) if self.visibility(screen) == (Shown { active: true }) => {
                self.hide(screen)
            }
            Event::Toggle(screen) | Event::Open(screen) => self.show(screen),
            Event::Close(screen) | Event::Done(screen) => match self.visibility(screen) {
                Hidden => Action::Nothing,
                Shown { .. } => self.hide(screen),
            },
            Event::Activated(screen, active) => {
                // 隠した後にウィンドウが前面から外れた知らせが遅れて届いても、隠したままにする
                if self.visibility(screen) == Hidden {
                    return Action::Nothing;
                }
                // 後ろにあった画面をクリックして前に戻したときは、戻る先をクリックする前にいた場所にする。
                // 他のアプリからクリックしたなら他のアプリ（mytool の外）、別の画面からなら、その画面
                if active && self.visibility(screen) != (Shown { active: true }) {
                    let from = self.active().filter(|s| *s != screen);
                    for s in Screen::ALL {
                        if s != screen && self.visibility(s) != Hidden {
                            self.set(s, Shown { active: false });
                        }
                    }
                    self.slots[screen.index()].came_from = from;
                }
                self.set(screen, Shown { active });
                Action::Nothing
            }
        }
    }

    fn set(&mut self, screen: Screen, visibility: Visibility) {
        self.slots[screen.index()].visibility = visibility;
    }

    fn show(&mut self, screen: Screen) -> Action {
        let fresh = self.visibility(screen) == Visibility::Hidden;
        let from = self.active().filter(|s| *s != screen);
        for s in Screen::ALL {
            if s != screen && self.visibility(s) != Visibility::Hidden {
                self.set(s, Visibility::Shown { active: false });
            }
        }
        // 後ろにあった画面を他のアプリから前へ出し直したときは、戻る先もその他のアプリ（mytool の外）にする
        self.slots[screen.index()].came_from = from;
        self.set(screen, Visibility::Shown { active: true });
        Action::Show { screen, fresh }
    }

    fn hide(&mut self, screen: Screen) -> Action {
        let was_active = self.visibility(screen) == Visibility::Shown { active: true };
        let came_from = self.slots[screen.index()].came_from.take();
        self.set(screen, Visibility::Hidden);
        let focus = if !was_active {
            Focus::Keep
        } else if let Some(back) = came_from.filter(|s| self.visibility(*s) != Visibility::Hidden) {
            self.set(back, Visibility::Shown { active: true });
            Focus::Screen(back)
        } else if Screen::ALL
            .iter()
            .any(|s| self.visibility(*s) != Visibility::Hidden)
        {
            Focus::OtherApp
        } else {
            Focus::HideApp
        };
        Action::Hide { screen, focus }
    }
}

impl Default for Resident {
    fn default() -> Self {
        Self::new()
    }
}

/// グローバルショートカットのキー（変える設定画面は作らないので、既定で使うものだけ）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Space,
    V,
    O,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
    Control,
    Option,
    Shift,
    Command,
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
    pub const fn new(modifiers: &[Modifier], key: Key) -> Self {
        let mut s = Self {
            control: false,
            option: false,
            shift: false,
            command: false,
            key,
        };
        let mut i = 0;
        while i < modifiers.len() {
            match modifiers[i] {
                Modifier::Control => s.control = true,
                Modifier::Option => s.option = true,
                Modifier::Shift => s.shift = true,
                Modifier::Command => s.command = true,
            }
            i += 1;
        }
        s
    }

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
            Key::V => "V",
            Key::O => "O",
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

/// 他のアプリが前面でも効くショートカットを登録する。押すたびに、組にした出来事を届ける。
pub trait GlobalHotkey {
    /// 登録の結果を `bindings` と同じ順に返す。1 つが登録できなくても、残りは登録する
    fn register(&mut self, bindings: &[(Shortcut, Event)], emit: Emit) -> Vec<Result<(), String>>;
}

/// アプリ全体の見え方を変える。
pub trait Presence {
    /// Dock とアプリの切り替え（⌘Tab）に出さない
    fn hide_from_dock(&self);
    /// 隠していたら戻し、他のアプリより前に出す
    fn bring_to_front(&self);
    /// アプリのウィンドウを隠し、直前に使っていたアプリへ戻す
    fn hide(&self);
    /// ウィンドウは見えたまま、キー入力を直前に使っていたアプリへ返す
    fn yield_focus(&self);
}

/// 登録の結果。メニューを出せたかどうかと、画面ごとのショートカットを登録できなかった理由。
#[derive(Debug, PartialEq, Eq)]
pub struct Installed {
    pub menu: Result<(), String>,
    pub hotkeys: Vec<(Screen, Result<(), String>)>,
}

/// 各画面のショートカットを登録し、その結果を反映したメニューを出す。
///
/// ショートカットが他のアプリと重なって登録できなくても止めない。メニューの行からは使えるので、
/// 登録できなかったことをメニューの中に書いて知らせる。
pub fn install(
    menu: &mut dyn StatusMenu,
    hotkey: &mut dyn GlobalHotkey,
    screens: &[(Screen, Shortcut)],
    emit: Emit,
) -> Installed {
    let bindings: Vec<_> = screens
        .iter()
        .map(|(screen, shortcut)| (*shortcut, Event::Toggle(*screen)))
        .collect();
    let mut results = hotkey.register(&bindings, emit.clone());
    // 偽物や本物が数を間違えても、足りない分は登録できなかったことにする
    results.resize_with(screens.len(), || Err("登録の結果が返らなかった".into()));
    let hotkeys: Vec<_> = screens.iter().map(|(s, _)| *s).zip(results).collect();
    let rows: Vec<_> = screens
        .iter()
        .zip(&hotkeys)
        .map(|((screen, shortcut), (_, result))| (*screen, *shortcut, result.is_ok()))
        .collect();
    Installed {
        menu: menu.install(&menu_entries(&rows), emit),
        hotkeys,
    }
}

/// 既定のショートカットの組。
pub fn default_shortcuts() -> Vec<(Screen, Shortcut)> {
    Screen::ALL.iter().map(|s| (*s, s.shortcut())).collect()
}

/// メニューの中身。ショートカットを登録できた画面だけ、行の右にその表記を出す。
/// `rows` は (画面, ショートカット, 登録できたか)
pub fn menu_entries(rows: &[(Screen, Shortcut, bool)]) -> Vec<MenuEntry> {
    let mut entries = Vec::new();
    for (screen, shortcut, registered) in rows {
        entries.push(MenuEntry::Item {
            label: screen.label().into(),
            shortcut: registered.then_some(*shortcut),
            event: Event::Open(*screen),
        });
        if !registered {
            entries.push(MenuEntry::Note(format!(
                "{} は他のアプリが使っていて登録できなかった",
                shortcut.label()
            )));
        }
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
