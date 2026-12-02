//! グローバルショートカットの組み合わせ、画面ごとの割り当て（[`Shortcuts`]）、受け付けるかの検査（[`check`]）と保存。
//!
//! - 使えるキーは、どのキーボード配列でも同じ位置にあり、名前で言えるものに絞る（[`Key`]）。
//!   記号の多くは JIS と US で位置が違い、押した文字から OS に登録するキーを決められないため
//! - 割り当ては `shortcuts.tsv` に 1 行 1 画面で保存する。壊れていたら全部を既定に戻す

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::Screen;

/// グローバルショートカットに使えるキー。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// A〜Z（大文字で持つ）
    Letter(char),
    /// 0〜9
    Digit(u8),
    /// F1〜F12
    F(u8),
    Space,
    Return,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Comma,
    Period,
    Slash,
    Minus,
    Semicolon,
}

impl Key {
    pub const V: Key = Key::Letter('V');
    pub const O: Key = Key::Letter('O');

    /// gpui のキーの名前（`a`・`1`・`f1`・`space`・`enter`・`left`・`,` など）から引く。保存ファイルにも同じ名前で書く
    pub fn from_name(name: &str) -> Option<Key> {
        let key = match name {
            "space" => Key::Space,
            "enter" => Key::Return,
            "tab" => Key::Tab,
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            "down" => Key::Down,
            "," => Key::Comma,
            "." => Key::Period,
            "/" => Key::Slash,
            "-" => Key::Minus,
            ";" => Key::Semicolon,
            _ => {
                let mut chars = name.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) if c.is_ascii_alphabetic() => {
                        Key::Letter(c.to_ascii_uppercase())
                    }
                    (Some(c), None) if c.is_ascii_digit() => Key::Digit(c as u8 - b'0'),
                    _ => {
                        let n: u8 = name.strip_prefix('f')?.parse().ok()?;
                        if !(1..=12).contains(&n) {
                            return None;
                        }
                        Key::F(n)
                    }
                }
            }
        };
        Some(key)
    }

    /// [`Key::from_name`] で引ける名前。
    pub fn name(self) -> String {
        match self {
            Key::Letter(c) => c.to_ascii_lowercase().to_string(),
            Key::Digit(d) => d.to_string(),
            Key::F(n) => format!("f{n}"),
            Key::Space => "space".into(),
            Key::Return => "enter".into(),
            Key::Tab => "tab".into(),
            Key::Left => "left".into(),
            Key::Right => "right".into(),
            Key::Up => "up".into(),
            Key::Down => "down".into(),
            Key::Comma => ",".into(),
            Key::Period => ".".into(),
            Key::Slash => "/".into(),
            Key::Minus => "-".into(),
            Key::Semicolon => ";".into(),
        }
    }

    /// メニューや設定画面に出す表記。
    pub fn label(self) -> String {
        match self {
            Key::Letter(c) => c.to_string(),
            Key::Digit(d) => d.to_string(),
            Key::F(n) => format!("F{n}"),
            Key::Space => "Space".into(),
            Key::Return => "Return".into(),
            Key::Tab => "Tab".into(),
            Key::Left => "←".into(),
            Key::Right => "→".into(),
            Key::Up => "↑".into(),
            Key::Down => "↓".into(),
            other => other.name(),
        }
    }

    /// ⇧ だけと組み合わせると、文字の入力（大文字・記号）とぶつかるキーか。F1〜F12 と矢印は文字を打たない
    fn types_text(self) -> bool {
        !matches!(
            self,
            Key::F(_) | Key::Left | Key::Right | Key::Up | Key::Down
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
    Control,
    Option,
    Shift,
    Command,
}

/// 修飾キーとキー 1 つの組み合わせ。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
        s.push_str(&self.key.label());
        s
    }

    /// 保存ファイルに書く形。`control+option+command+space` のように、修飾キーを ⌃⌥⇧⌘ の順に `+` でつなぐ
    pub fn to_name(&self) -> String {
        let mut parts: Vec<String> = [
            (self.control, "control"),
            (self.option, "option"),
            (self.shift, "shift"),
            (self.command, "command"),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| name.to_string())
        .collect();
        parts.push(self.key.name());
        parts.join("+")
    }

    /// [`Shortcut::to_name`] の形を読む。修飾キーの順は問わない
    pub fn from_name(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split('+').collect();
        let (key, modifiers) = parts.split_last()?;
        let mut s = Shortcut::new(&[], Key::from_name(key)?);
        for m in modifiers {
            let flag = match *m {
                "control" => &mut s.control,
                "option" => &mut s.option,
                "shift" => &mut s.shift,
                "command" => &mut s.command,
                _ => return None,
            };
            if *flag {
                return None;
            }
            *flag = true;
        }
        Some(s)
    }

    fn has_modifier(&self) -> bool {
        self.control || self.option || self.shift || self.command
    }
}

/// どのアプリでも使う基本の操作。全部のアプリで効かなくなるので、グローバルショートカットにさせない。
/// ⌘, は mytool の「設定…」に使う
const RESERVED: [(bool, Key); 12] = [
    (false, Key::Letter('Q')),
    (false, Key::Letter('W')),
    (false, Key::Letter('C')),
    (false, Key::Letter('V')),
    (false, Key::Letter('X')),
    (false, Key::Letter('Z')),
    (true, Key::Letter('Z')),
    (false, Key::Letter('A')),
    (false, Key::Letter('S')),
    (false, Key::Tab),
    (false, Key::Space),
    (false, Key::Comma),
];

/// ショートカットを受け付けない理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// 使えないキー。中身は押したキーの表記
    Unsupported(String),
    /// 修飾キーを 1 つも押していない
    NoModifier(Shortcut),
    /// 修飾キーが ⇧ だけで、文字を打つキーと組み合わせた
    ShiftOnly(Shortcut),
    /// どのアプリでも使う基本の操作（⌘C など）
    Reserved(Shortcut),
    /// ほかの画面で使っている
    Taken { shortcut: Shortcut, by: Screen },
}

impl Rejection {
    /// 設定画面のその欄の下に出す説明。
    pub fn message(&self) -> String {
        match self {
            Rejection::Unsupported(key) => format!(
                "{key} はショートカットに使えません。A〜Z・0〜9・F1〜F12・Space・矢印などと組み合わせてください"
            ),
            Rejection::NoModifier(s) => format!(
                "{} だけでは使えません。⌘ ⌥ ⌃ ⇧ のどれかと一緒に押してください",
                s.label()
            ),
            Rejection::ShiftOnly(s) => format!(
                "{} は文字の入力とぶつかります。⌘ ⌥ ⌃ のどれかも一緒に押してください",
                s.label()
            ),
            Rejection::Reserved(s) => {
                format!("{} はどのアプリでも使う操作なので使えません", s.label())
            }
            Rejection::Taken { shortcut, by } => {
                format!("{} は「{}」で使っています", shortcut.label(), by.label())
            }
        }
    }
}

/// 画面ごとのショートカット。`None` はショートカットなし（メニューからだけ開く）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcuts {
    keys: [Option<Shortcut>; 3],
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            keys: Screen::WITH_SHORTCUT.map(Screen::default_shortcut),
        }
    }
}

impl Shortcuts {
    pub fn get(&self, screen: Screen) -> Option<Shortcut> {
        slot(screen).and_then(|i| self.keys[i])
    }

    /// 検査せずに入れる。利用者の操作から入れるときは、先に [`check`] を通す
    pub fn set(&mut self, screen: Screen, shortcut: Option<Shortcut>) {
        if let Some(i) = slot(screen) {
            self.keys[i] = shortcut;
        }
    }

    /// ショートカットのある画面と、そのショートカット。メニューに並べる順
    pub fn bindings(&self) -> Vec<(Screen, Shortcut)> {
        Screen::WITH_SHORTCUT
            .into_iter()
            .filter_map(|s| self.get(s).map(|k| (s, k)))
            .collect()
    }

    /// 保存ファイルの中身。1 行に 1 画面、タブ区切りで「画面の名前・組み合わせ」。ショートカットなしは `none`
    pub fn to_text(&self) -> String {
        Screen::WITH_SHORTCUT
            .iter()
            .map(|s| {
                let value = self.get(*s).map_or("none".into(), |k| k.to_name());
                format!("{}\t{value}\n", s.file_name())
            })
            .collect()
    }

    /// 保存ファイルの中身を読む。読めない行がある、または組み合わせが [`check`] を通らないときは `None`。
    /// 書いていない画面は既定のまま
    pub fn from_text(text: &str) -> Option<Self> {
        let mut out = Self::default();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let (name, value) = line.split_once('\t')?;
            let screen = Screen::WITH_SHORTCUT
                .into_iter()
                .find(|s| s.file_name() == name)?;
            let shortcut = match value {
                "none" => None,
                other => Some(Shortcut::from_name(other)?),
            };
            out.set(screen, shortcut);
        }
        // 手で書き換えて重ねた・修飾キーを外したものは、登録すると他のアプリの入力を奪うので使わない
        let valid = out
            .bindings()
            .iter()
            .all(|(screen, shortcut)| check(*screen, *shortcut, &out).is_ok());
        valid.then_some(out)
    }
}

fn slot(screen: Screen) -> Option<usize> {
    Screen::WITH_SHORTCUT.iter().position(|s| *s == screen)
}

/// `screen` のショートカットを `shortcut` に変えてよいか。`current` は今の割り当て（`screen` の今の値は見ない）
pub fn check(screen: Screen, shortcut: Shortcut, current: &Shortcuts) -> Result<(), Rejection> {
    if !shortcut.has_modifier() {
        return Err(Rejection::NoModifier(shortcut));
    }
    let shift_only = shortcut.shift && !(shortcut.control || shortcut.option || shortcut.command);
    if shift_only && shortcut.key.types_text() {
        return Err(Rejection::ShiftOnly(shortcut));
    }
    let command_only = shortcut.command && !(shortcut.control || shortcut.option);
    if command_only && RESERVED.contains(&(shortcut.shift, shortcut.key)) {
        return Err(Rejection::Reserved(shortcut));
    }
    if let Some((by, _)) = current
        .bindings()
        .into_iter()
        .find(|(s, k)| *s != screen && *k == shortcut)
    {
        return Err(Rejection::Taken { shortcut, by });
    }
    Ok(())
}

/// ショートカットの割り当ての保存先。本物は [`FileShortcutStore`]、テストとデモでは [`MemoryShortcutStore`]。
pub trait ShortcutStore {
    /// 保存したものが無い・読めない・壊れているときは既定を返す
    fn load(&self) -> Shortcuts;
    fn save(&self, shortcuts: &Shortcuts) -> io::Result<()>;
}

/// データの置き場の下の `shortcuts.tsv` に保存する。
pub struct FileShortcutStore {
    path: PathBuf,
}

impl FileShortcutStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("shortcuts.tsv"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl ShortcutStore for FileShortcutStore {
    fn load(&self) -> Shortcuts {
        let Ok(text) = fs::read_to_string(&self.path) else {
            return Shortcuts::default();
        };
        Shortcuts::from_text(&text).unwrap_or_else(|| {
            eprintln!(
                "mytool: {} が読めないので、既定のショートカットで起動する",
                self.path.display()
            );
            Shortcuts::default()
        })
    }

    fn save(&self, shortcuts: &Shortcuts) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        // 書きかけで落ちても前のファイルが壊れないよう、別の名前に書いてから置き換える
        let tmp = self.path.with_extension("tsv.tmp");
        fs::write(&tmp, shortcuts.to_text())?;
        fs::rename(&tmp, &self.path)
    }
}

/// ファイルに書かず、覚えるだけの保存先。中身は保存した文字列で持ち、本物と同じく読み直す。
#[derive(Default)]
pub struct MemoryShortcutStore {
    text: Mutex<String>,
}

impl MemoryShortcutStore {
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

impl ShortcutStore for MemoryShortcutStore {
    fn load(&self) -> Shortcuts {
        Shortcuts::from_text(&self.text()).unwrap_or_default()
    }

    fn save(&self, shortcuts: &Shortcuts) -> io::Result<()> {
        *self.text.lock().unwrap() = shortcuts.to_text();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
