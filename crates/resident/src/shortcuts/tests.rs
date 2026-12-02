use super::*;
use crate::Screen::{Clipboard, Compose, Launcher, Settings};

fn combo(modifiers: &[Modifier], key: Key) -> Shortcut {
    Shortcut::new(modifiers, key)
}

use Modifier::{Command, Control, Option as Opt, Shift};

#[test]
fn key_names_round_trip_and_read_like_macos() {
    for (name, key, label) in [
        ("a", Key::Letter('A'), "A"),
        ("7", Key::Digit(7), "7"),
        ("f12", Key::F(12), "F12"),
        ("space", Key::Space, "Space"),
        ("enter", Key::Return, "Return"),
        ("left", Key::Left, "←"),
        (",", Key::Comma, ","),
    ] {
        assert_eq!(Key::from_name(name), Some(key), "{name}");
        assert_eq!(key.name(), name);
        assert_eq!(key.label(), label);
    }
    // F13 以上・名前の付いていない記号・修飾キーだけの名前は使えない
    for name in ["f13", "f0", "[", "@", "shift", "escape", ""] {
        assert_eq!(Key::from_name(name), None, "{name}");
    }
}

#[test]
fn shortcut_text_lists_modifiers_in_macos_order_and_reads_back() {
    let s = combo(&[Command, Shift, Control], Key::Letter('K'));
    assert_eq!(s.label(), "⌃⇧⌘K");
    assert_eq!(s.to_name(), "control+shift+command+k");
    assert_eq!(Shortcut::from_name("command+shift+control+k"), Some(s));
    for broken in ["", "command+", "command+command+k", "hyper+k", "command+@"] {
        assert_eq!(Shortcut::from_name(broken), None, "{broken}");
    }
}

#[test]
fn accepts_a_free_combination_with_a_modifier() {
    let current = Shortcuts::default();
    assert_eq!(
        check(Launcher, combo(&[Control, Opt], Key::Letter('L')), &current),
        Ok(())
    );
    // ⇧ だけでも、文字を打たないキー（F1〜F12・矢印）なら受け付ける
    assert_eq!(
        check(Launcher, combo(&[Shift], Key::F(5)), &current),
        Ok(())
    );
    // 自分の今の組み合わせを押し直すのは重なりではない
    assert_eq!(
        check(Compose, Compose.default_shortcut().unwrap(), &current),
        Ok(())
    );
}

#[test]
fn rejects_combinations_without_a_modifier() {
    let current = Shortcuts::default();
    for key in [Key::Letter('L'), Key::F(1), Key::Space] {
        let s = combo(&[], key);
        assert_eq!(
            check(Launcher, s, &current),
            Err(Rejection::NoModifier(s)),
            "{key:?}"
        );
    }
}

#[test]
fn rejects_shift_alone_with_a_key_that_types_text() {
    let s = combo(&[Shift], Key::Letter('L'));
    let rejected = check(Launcher, s, &Shortcuts::default()).unwrap_err();
    assert_eq!(rejected, Rejection::ShiftOnly(s));
    assert_eq!(
        rejected.message(),
        "⇧L は文字の入力とぶつかります。⌘ ⌥ ⌃ のどれかも一緒に押してください"
    );
}

#[test]
fn rejects_editing_commands_every_app_uses() {
    for s in [
        combo(&[Command], Key::Letter('C')),
        combo(&[Command], Key::V),
        combo(&[Command, Shift], Key::Letter('Z')),
        combo(&[Command], Key::Comma),
    ] {
        assert_eq!(
            check(Launcher, s, &Shortcuts::default()),
            Err(Rejection::Reserved(s))
        );
    }
    // ⌥ や ⌃ を足せば、ぶつからないので使える
    assert_eq!(
        check(
            Launcher,
            combo(&[Command, Opt], Key::Letter('C')),
            &Shortcuts::default()
        ),
        Ok(())
    );
}

#[test]
fn rejects_a_combination_another_screen_uses_and_names_it() {
    let taken = Launcher.default_shortcut().unwrap();
    let rejected = check(Compose, taken, &Shortcuts::default()).unwrap_err();
    assert_eq!(
        rejected,
        Rejection::Taken {
            shortcut: taken,
            by: Launcher
        }
    );
    assert_eq!(rejected.message(), "⌥⌘O は「アプリを開く」で使っています");
}

#[test]
fn a_removed_shortcut_frees_its_combination() {
    let mut current = Shortcuts::default();
    let launcher = Launcher.default_shortcut().unwrap();
    current.set(Launcher, None);
    assert_eq!(check(Compose, launcher, &current), Ok(()));
    assert_eq!(current.bindings().len(), 2);
}

#[test]
fn settings_screen_has_no_shortcut() {
    let mut current = Shortcuts::default();
    current.set(Settings, Some(combo(&[Command, Opt], Key::Letter('S'))));
    assert_eq!(current.get(Settings), None);
    assert_eq!(current, Shortcuts::default());
}

#[test]
fn saved_text_round_trips_including_removed_shortcuts() {
    let mut s = Shortcuts::default();
    s.set(Clipboard, None);
    s.set(Launcher, Some(combo(&[Control, Opt], Key::F(3))));
    let text = s.to_text();
    assert_eq!(
        text,
        "compose\toption+command+space\nclipboard\tnone\nlauncher\tcontrol+option+f3\n"
    );
    assert_eq!(Shortcuts::from_text(&text), Some(s));
}

#[test]
fn screens_missing_from_the_file_keep_their_default() {
    let read = Shortcuts::from_text("launcher\tcontrol+option+l\n").unwrap();
    assert_eq!(read.get(Compose), Compose.default_shortcut());
    assert_eq!(
        read.get(Launcher),
        Some(combo(&[Control, Opt], Key::Letter('L')))
    );
}

#[test]
fn broken_or_unsafe_files_are_not_used() {
    for text in [
        // 読めない行
        "compose\t⌥⌘Space\n",
        "launcher control+option+l\n",
        "unknown\tcontrol+k\n",
        // 修飾キーなし（手で書き換えた）
        "launcher\tl\n",
        // 2 つの画面で重なる
        "compose\toption+command+o\n",
    ] {
        assert_eq!(Shortcuts::from_text(text), None, "{text:?}");
    }
}

#[test]
fn file_store_saves_under_the_data_dir_and_falls_back_to_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("mytool");
    let store = FileShortcutStore::new(&data_dir);
    assert_eq!(store.path(), data_dir.join("shortcuts.tsv"));
    assert_eq!(store.load(), Shortcuts::default(), "初めての起動は既定");

    let mut s = Shortcuts::default();
    s.set(Compose, Some(combo(&[Control, Opt], Key::Space)));
    store.save(&s).unwrap();
    // 起動し直したつもりで、別の値から読み直す
    assert_eq!(FileShortcutStore::new(&data_dir).load(), s);

    fs::write(store.path(), "compose\tbroken\n").unwrap();
    assert_eq!(store.load(), Shortcuts::default(), "壊れていたら既定");
    fs::write(store.path(), [0xff, 0xfe, 0x00]).unwrap();
    assert_eq!(
        store.load(),
        Shortcuts::default(),
        "文字として読めなくても既定"
    );
}

#[test]
fn memory_store_reads_back_what_it_saved() {
    let store = MemoryShortcutStore::default();
    assert_eq!(store.load(), Shortcuts::default());
    let mut s = Shortcuts::default();
    s.set(Clipboard, None);
    store.save(&s).unwrap();
    assert_eq!(store.load(), s);
    assert!(store.text().contains("clipboard\tnone"));
}
