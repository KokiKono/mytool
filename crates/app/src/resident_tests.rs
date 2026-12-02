//! 常駐の配線（`resident::start`）とデモ画面のテスト。メニュー・ショートカット・アプリの見え方は偽物にする。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::{AppContext, Entity, Focusable, TestAppContext, VisualTestContext, WindowHandle};
use request::store::RequestStore;
use resident::{Emit, Event, GlobalHotkey, MenuEntry, Presence, Shortcut, StatusMenu, Visibility};

use crate::composer::Composer;
use crate::demo::ScriptedAssistant;
use crate::resident::{Shell, start};
use crate::resident_demo::{ResidentDemo, TOUR, TourStep};
use crate::text_area;

/// 偽のメニューとショートカットが受け取った「知らせる口」。テストはここから出来事を起こす。
#[derive(Clone, Default)]
struct Emitters(Arc<Mutex<Vec<Emit>>>);

impl Emitters {
    fn emit(&self, event: Event) {
        let emitters = self.0.lock().unwrap();
        assert!(
            !emitters.is_empty(),
            "メニューもショートカットも登録されていない"
        );
        emitters[0](event);
    }
}

struct FakeMenu {
    emitters: Emitters,
    entries: Rc<RefCell<Vec<MenuEntry>>>,
}

impl StatusMenu for FakeMenu {
    fn install(&mut self, entries: &[MenuEntry], emit: Emit) -> Result<(), String> {
        *self.entries.borrow_mut() = entries.to_vec();
        self.emitters.0.lock().unwrap().push(emit);
        Ok(())
    }
}

struct FakeHotkey {
    emitters: Emitters,
    registered: Rc<RefCell<Option<Shortcut>>>,
}

impl GlobalHotkey for FakeHotkey {
    fn register(&mut self, shortcut: Shortcut, emit: Emit) -> Result<(), String> {
        *self.registered.borrow_mut() = Some(shortcut);
        self.emitters.0.lock().unwrap().push(emit);
        Ok(())
    }
}

/// 呼ばれた順に覚えておく偽物。
#[derive(Default)]
struct FakePresence(RefCell<Vec<&'static str>>);

impl FakePresence {
    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

impl Presence for FakePresence {
    fn hide_from_dock(&self) {
        self.0.borrow_mut().push("hide_from_dock");
    }
    fn bring_to_front(&self) {
        self.0.borrow_mut().push("bring_to_front");
    }
    fn hide(&self) {
        self.0.borrow_mut().push("hide");
    }
}

struct Started<'a> {
    window: WindowHandle<Composer>,
    composer: Entity<Composer>,
    cx: &'a mut VisualTestContext,
    emitters: Emitters,
    presence: Rc<FakePresence>,
    entries: Rc<RefCell<Vec<MenuEntry>>>,
    registered: Rc<RefCell<Option<Shortcut>>>,
}

impl Started<'_> {
    fn send(&mut self, event: Event) {
        self.emitters.emit(event);
        self.cx.run_until_parked();
    }

    fn input_text(&mut self) -> String {
        self.composer
            .read_with(self.cx, |c, cx| c.input().read(cx).text().to_string())
    }

    /// 偽の `Presence::hide` は何もしないので、隠してもフォーカスは入力欄に残る。
    /// 出したときにフォーカスを入れ直すことを確かめるため、先に外しておく
    fn blur(&mut self) {
        self.cx.update(|window, _| window.blur());
        assert!(!self.input_focused());
    }

    fn window_active(&mut self) -> bool {
        self.cx.update(|window, _| window.is_window_active())
    }

    fn input_focused(&mut self) -> bool {
        let composer = self.composer.clone();
        self.cx.update(|window, cx| {
            composer
                .read(cx)
                .input()
                .focus_handle(cx)
                .is_focused(window)
        })
    }
}

fn start_with_fakes<'a>(cx: &'a mut TestAppContext, data_dir: &std::path::Path) -> Started<'a> {
    let emitters = Emitters::default();
    let presence = Rc::new(FakePresence::default());
    let entries = Rc::new(RefCell::new(Vec::new()));
    let registered = Rc::new(RefCell::new(None));
    let shell = Shell {
        menu: Box::new(FakeMenu {
            emitters: emitters.clone(),
            entries: entries.clone(),
        }),
        hotkey: Box::new(FakeHotkey {
            emitters: emitters.clone(),
            registered: registered.clone(),
        }),
        presence: presence.clone(),
    };
    let store = Box::new(RequestStore::new(data_dir));
    let window = cx.update(|cx| {
        crate::composer::bind_keys(cx);
        let asker = Rc::new(ScriptedAssistant::new(vec![]));
        start(cx, shell, move |cx| Composer::new(asker, store, cx)).0
    });
    let composer = window.root(cx).unwrap();
    let cx = VisualTestContext::from_window(window.into(), cx).into_mut();
    cx.run_until_parked();
    Started {
        window,
        composer,
        cx,
        emitters,
        presence,
        entries,
        registered,
    }
}

#[gpui::test]
fn starts_out_of_the_dock_with_the_menu_and_shortcut_and_a_focused_input(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = start_with_fakes(cx, tmp.path());

    assert_eq!(s.presence.take(), ["hide_from_dock", "bring_to_front"]);
    assert_eq!(*s.registered.borrow(), Some(Shortcut::DEFAULT));
    let labels: Vec<_> = s
        .entries
        .borrow()
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["要望を書く", "終了"]);
    assert!(s.input_focused());
}

#[gpui::test]
fn shortcut_hides_and_shows_keeping_the_draft(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = start_with_fakes(cx, tmp.path());
    s.cx.simulate_input("書きかけ");
    s.presence.take();

    s.send(Event::Toggle);
    assert_eq!(s.presence.take(), ["hide"]);

    s.blur();
    s.send(Event::Toggle);
    assert_eq!(s.presence.take(), ["bring_to_front"]);
    assert!(s.input_focused());
    assert!(s.window_active(), "ウィンドウを前面にする");
    assert_eq!(s.input_text(), "書きかけ");
}

#[gpui::test]
fn showing_again_while_asking_to_clear_keeps_typing_out_of_the_input(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = start_with_fakes(cx, tmp.path());
    s.cx.simulate_input("要望");
    s.cx.simulate_keystrokes("cmd-enter");
    s.cx.run_until_parked();
    s.cx.simulate_keystrokes("cmd-n");
    s.cx.run_until_parked();
    let messages = |s: &mut Started| {
        s.composer
            .read_with(s.cx, |c, _| c.conversation().messages().len())
    };
    assert!(
        s.composer
            .read_with(s.cx, |c, _| c.is_confirming_new_request())
    );
    assert_eq!(messages(&mut s), 2);

    s.send(Event::Toggle);
    s.blur();
    s.send(Event::Toggle);

    // 出し直しても確かめる表示は残り、打った文字や ⌘Enter は覆いの裏の入力欄に届かない
    assert!(
        s.composer
            .read_with(s.cx, |c, _| c.is_confirming_new_request())
    );
    assert!(!s.input_focused());
    s.cx.simulate_input("x");
    s.cx.simulate_keystrokes("cmd-enter");
    s.cx.run_until_parked();
    assert_eq!(s.input_text(), "");
    assert_eq!(messages(&mut s), 2);
    // esc で戻れば入力欄に戻る
    s.cx.simulate_keystrokes("escape");
    s.cx.run_until_parked();
    assert!(s.input_focused());
}

#[gpui::test]
fn close_button_hides_without_closing_and_compose_brings_it_back(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = start_with_fakes(cx, tmp.path());
    s.cx.simulate_input("書きかけ");
    s.presence.take();

    let closed = s.cx.simulate_close();
    s.cx.run_until_parked();
    assert!(!closed, "閉じるボタンでウィンドウを閉じない");
    assert_eq!(s.presence.take(), ["hide"]);
    assert!(s.window.root(s.cx).is_ok(), "ウィンドウと画面は残っている");

    s.blur();
    s.send(Event::Compose);
    assert_eq!(s.presence.take(), ["bring_to_front"]);
    assert!(s.input_focused());
    assert!(s.window_active(), "ウィンドウを前面にする");
    assert_eq!(s.input_text(), "書きかけ");
}

#[gpui::test]
fn shortcut_brings_a_window_behind_other_apps_forward(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = start_with_fakes(cx, tmp.path());
    s.presence.take();

    // テストの環境ではウィンドウが前面にならないので、いったん前面にしてから他のアプリへ移す
    s.cx.update(|window, _| window.activate_window());
    s.cx.run_until_parked();
    assert!(s.cx.update(|window, _| window.is_window_active()));
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    s.send(Event::Toggle);

    assert_eq!(s.presence.take(), ["bring_to_front"]);
}

#[gpui::test]
fn demo_tour_hides_and_shows_and_keeps_the_draft(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    cx.update(text_area::bind_keys);
    let store = Box::new(RequestStore::new(tmp.path()));
    let (demo, cx) = cx.add_window_view(|window, cx| {
        let composer =
            cx.new(|cx| Composer::new(Rc::new(ScriptedAssistant::new(vec![])), store, cx));
        ResidentDemo::new(composer, window, cx)
    });

    let mut seen = Vec::new();
    for (_, step) in TOUR {
        demo.update_in(cx, |demo, window, cx| {
            demo.apply(*step, window, cx);
            if let TourStep::Event(..) = step {
                seen.push(demo.visibility());
            }
        });
    }

    use Visibility::*;
    assert_eq!(
        seen,
        [
            Hidden,                  // ⌥⌘Space で隠す
            Shown { active: true },  // メニューの「要望を書く」で出す
            Hidden,                  // 閉じるボタンで隠す
            Shown { active: true },  // ⌥⌘Space で出す
            Shown { active: false }, // 他のアプリをクリックして後ろに回る
            Shown { active: true },  // ⌥⌘Space で隠さずに前へ出す
        ]
    );
    let TourStep::Type(draft) = TOUR[0].1 else {
        panic!("台本の最初は書きかけの文を置く手にする");
    };
    let text = demo.read_with(cx, |demo, cx| {
        demo.composer().read(cx).input().read(cx).text().to_string()
    });
    assert_eq!(text, draft, "隠して出し直しても書きかけの文が残る");
}
