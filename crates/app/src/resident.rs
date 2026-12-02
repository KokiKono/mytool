//! メニューバーに常駐して各画面を出す・隠す、GPUI の側の配線。
//! 何をするかは `resident::Resident` が決め、ここは決まったことをウィンドウと OS に伝えるだけにする。
//!
//! 画面を隠すときはウィンドウを閉じ、出すときに同じ画面（Entity）を載せた新しいウィンドウを開く。
//! 画面の中身（書きかけの文、会話、クリップボードの履歴）は Entity に残るので、隠しても失われない。
//! gpui 0.2.2 にはアプリ全体ではなくウィンドウ 1 枚だけを隠す手段が無いため、この形にした。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{AnyWindowHandle, App, Entity, Render, Subscription, Window};
use launcher::AppSource;
use resident::{
    Action, Emit, Event, Focus, GlobalHotkey, Installed, Presence, Resident, Screen, StatusMenu,
};

use crate::clipboard::ClipboardScreen;
use crate::composer::Composer;
use crate::launcher::LauncherView;
use crate::screens::{ScreenEvent, resident_window};

/// OS に触る部分。本物は `resident::macos`、テストでは偽物を渡す。
pub struct Shell {
    pub menu: Box<dyn StatusMenu>,
    pub hotkey: Box<dyn GlobalHotkey>,
    pub presence: Rc<dyn Presence>,
}

/// 常駐アプリが出し入れする画面。どれも起動したときに 1 回だけ作り、アプリが終わるまで持ち続ける。
pub struct Screens {
    pub compose: Entity<Composer>,
    pub clipboard: Entity<ClipboardScreen>,
    pub launcher: Entity<LauncherView>,
    /// ランチャーを出し直すたびにアプリの一覧を読み直す。常駐中に入れたアプリも探せるようにするため
    pub apps: Rc<dyn AppSource>,
}

/// 今開いているウィンドウ。隠している画面は `None`。
#[derive(Default)]
pub struct Windows {
    open: [Option<(AnyWindowHandle, Subscription)>; 3],
}

impl Windows {
    pub fn get(&self, screen: Screen) -> Option<AnyWindowHandle> {
        self.open[index(screen)].as_ref().map(|(w, _)| *w)
    }
}

fn index(screen: Screen) -> usize {
    Screen::ALL.iter().position(|s| *s == screen).unwrap()
}

/// 起動の結果。テストはここから出来事を起こし、開いているウィンドウを調べる。
pub struct Running {
    pub installed: Installed,
    pub emit: Emit,
    pub windows: Rc<RefCell<Windows>>,
}

/// メニューバーのメニューとショートカットを登録し、`first` の画面を前面に出す。
///
/// 起動した直後も画面を出す。ノッチのある画面ではメニューバーのアイコンが隠れることがあり、
/// 起動しても何も出ないと動いているのか分からないため。
pub fn start(cx: &mut App, shell: Shell, screens: Screens, first: Screen) -> Running {
    let Shell {
        mut menu,
        mut hotkey,
        presence,
    } = shell;
    presence.hide_from_dock();

    let (tx, mut rx) = mpsc::unbounded();
    let emit: Emit = Arc::new(move |event| {
        let _ = tx.unbounded_send(event);
    });

    // 画面からの「用が済んだ」「閉じたい」を、その画面の出来事にして流す
    subscribe(cx, &screens.clipboard, Screen::Clipboard, emit.clone());
    subscribe(cx, &screens.launcher, Screen::Launcher, emit.clone());

    let installed = resident::install(
        &mut *menu,
        &mut *hotkey,
        &resident::default_shortcuts(),
        emit.clone(),
    );
    if let Err(e) = &installed.menu {
        eprintln!("mytool: {e}");
    }
    for (_, result) in &installed.hotkeys {
        if let Err(e) = result {
            eprintln!("mytool: {e}");
        }
    }

    let windows = Rc::new(RefCell::new(Windows::default()));
    let mut wiring = Wiring {
        state: Resident::new(),
        screens,
        presence,
        emit: emit.clone(),
        windows: windows.clone(),
    };
    emit(Event::Open(first));
    cx.spawn(async move |cx| {
        // メニューとショートカットは捨てると外れるので、知らせを受け続けるこの間は持っておく
        let _keep = (menu, hotkey);
        while let Some(event) = rx.next().await {
            let action = wiring.state.handle(event);
            if cx.update(|cx| wiring.apply(action, cx)).is_err() {
                break;
            }
        }
    })
    .detach();

    Running {
        installed,
        emit,
        windows,
    }
}

fn subscribe<V: gpui::EventEmitter<ScreenEvent>>(
    cx: &mut App,
    view: &Entity<V>,
    screen: Screen,
    emit: Emit,
) {
    cx.subscribe(view, move |_, event: &ScreenEvent, _| {
        emit(match event {
            ScreenEvent::Done => Event::Done(screen),
            ScreenEvent::Dismissed => Event::Close(screen),
        })
    })
    .detach();
}

struct Wiring {
    state: Resident,
    screens: Screens,
    presence: Rc<dyn Presence>,
    emit: Emit,
    windows: Rc<RefCell<Windows>>,
}

impl Wiring {
    fn apply(&mut self, action: Action, cx: &mut App) {
        match action {
            Action::Show { screen, fresh } => {
                self.presence.bring_to_front();
                if fresh {
                    self.reset(screen, cx);
                }
                let open = self.windows.borrow().get(screen);
                match open {
                    Some(window) => self.activate(screen, window, cx),
                    None => self.open(screen, cx),
                }
            }
            Action::Hide { screen, focus } => {
                let closed = self.windows.borrow_mut().open[index(screen)].take();
                if let Some((window, _subscription)) = closed {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                }
                match focus {
                    Focus::Keep => {}
                    Focus::Screen(back) => {
                        let open = self.windows.borrow().get(back);
                        if let Some(window) = open {
                            self.activate(back, window, cx);
                        }
                    }
                    Focus::OtherApp => self.presence.yield_focus(),
                    Focus::HideApp => self.presence.hide(),
                }
            }
            Action::Quit => cx.quit(),
            Action::Nothing => {}
        }
    }

    /// 隠していた画面を出し直す前に、前に出したときの検索語などを消す。要望入力画面は書きかけを残す
    fn reset(&self, screen: Screen, cx: &mut App) {
        match screen {
            Screen::Compose => {}
            Screen::Clipboard => self.screens.clipboard.update(cx, |s, cx| s.reset(cx)),
            Screen::Launcher => {
                let apps = self.screens.apps.apps();
                self.screens.launcher.update(cx, |s, cx| s.reset(apps, cx));
            }
        }
    }

    fn activate(&self, screen: Screen, window: AnyWindowHandle, cx: &mut App) {
        let _ = window.update(cx, |_, window, cx| {
            window.activate_window();
            self.focus(screen, window, cx);
        });
    }

    fn focus(&self, screen: Screen, window: &mut Window, cx: &mut App) {
        match screen {
            Screen::Compose => self
                .screens
                .compose
                .update(cx, |s, cx| s.focus_input(window, cx)),
            Screen::Clipboard => self
                .screens
                .clipboard
                .update(cx, |s, cx| s.focus_search(window, cx)),
            Screen::Launcher => self
                .screens
                .launcher
                .update(cx, |s, cx| s.focus_input(window, cx)),
        }
    }

    fn open(&self, screen: Screen, cx: &mut App) {
        let opened = match screen {
            Screen::Compose => self.open_with(screen, self.screens.compose.clone(), cx),
            Screen::Clipboard => self.open_with(screen, self.screens.clipboard.clone(), cx),
            Screen::Launcher => self.open_with(screen, self.screens.launcher.clone(), cx),
        };
        match opened {
            Ok(open) => self.windows.borrow_mut().open[index(screen)] = Some(open),
            Err(e) => eprintln!("mytool: {} のウィンドウを開けなかった: {e}", screen.label()),
        }
    }

    fn open_with<V: Render>(
        &self,
        screen: Screen,
        view: Entity<V>,
        cx: &mut App,
    ) -> Result<(AnyWindowHandle, Subscription), String> {
        let mut subscription = None;
        let window = cx.open_window(resident_window(screen, cx), |window, cx| {
            // 閉じるボタンではウィンドウを閉じず、隠す出来事にする（閉じるのは隠すときにこちらで行う）
            let close = self.emit.clone();
            window.on_window_should_close(cx, move |_, _| {
                close(Event::Close(screen));
                false
            });
            let emit = self.emit.clone();
            subscription = Some(view.update(cx, |_, cx| {
                cx.observe_window_activation(window, move |_, window, _| {
                    emit(Event::Activated(screen, window.is_window_active()));
                })
            }));
            self.focus(screen, window, cx);
            view
        });
        let window = window.map_err(|e| e.to_string())?;
        Ok((
            window.into(),
            subscription.expect("ウィンドウを作るときに登録する"),
        ))
    }
}
