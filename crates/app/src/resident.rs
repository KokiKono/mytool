//! メニューバーに常駐して各画面を出す・隠す、GPUI の側の配線。
//! 何をするかは `resident::Resident` が決め、ここは決まったことをウィンドウと OS に伝えるだけにする。
//!
//! 画面を隠すときはウィンドウを閉じ、出すときに同じ画面（Entity）を載せた新しいウィンドウを開く。
//! 画面の中身（書きかけの文、会話、クリップボードの履歴）は Entity に残るので、隠しても失われない。
//! gpui 0.2.2 にはアプリ全体ではなくウィンドウ 1 枚だけを隠す手段が無いため、この形にした。
//!
//! 画面ごとの最後の位置と大きさは、動かす・大きさを変える・隠すたびに覚えて保存し、次に開くウィンドウをそこに置く。
//! 開き直すたびに新しいウィンドウになるので、覚えておかないと毎回真ん中に戻ってしまう。
//!
//! 設定画面でショートカットを変えたら、保存してすぐ登録し直し、メニューの表記も出し直す。
//! 設定画面がキーを待っているあいだは、押した組み合わせを横取りしないよう、グローバルショートカットを全部外す。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{
    AnyWindowHandle, App, Bounds, DisplayId, Entity, PlatformDisplay, Render, Subscription, Window,
    point, px, size,
};
use launcher::AppSource;
use resident::place::{self, Display, PlaceStore, Places, Rect, Saved};
use resident::shortcuts::ShortcutStore;
use resident::{
    Action, Emit, Event, Focus, GlobalHotkey, Installed, Presence, Resident, Screen, Shortcuts,
    StatusMenu,
};

use crate::clipboard::ClipboardScreen;
use crate::composer::Composer;
use crate::launcher::LauncherView;
use crate::screens::{ScreenEvent, resident_window, window_size};
use crate::settings::{OpenSettings, SettingsEvent, SettingsView};

/// OS に触る部分。本物は `resident::macos`、テストでは偽物を渡す。
pub struct Shell {
    pub menu: Box<dyn StatusMenu>,
    pub hotkey: Box<dyn GlobalHotkey>,
    pub presence: Rc<dyn Presence>,
    /// 画面ごとの最後の位置と大きさの保存先
    pub places: Rc<dyn PlaceStore>,
    /// 設定画面で変えたショートカットの保存先。起動したときの割り当ては、設定画面を作る側が読んで渡す
    pub shortcuts: Rc<dyn ShortcutStore>,
}

/// 常駐アプリが出し入れする画面。どれも起動したときに 1 回だけ作り、アプリが終わるまで持ち続ける。
pub struct Screens {
    pub compose: Entity<Composer>,
    pub clipboard: Entity<ClipboardScreen>,
    pub launcher: Entity<LauncherView>,
    /// ショートカットを変える設定画面。今の割り当てはこの画面が持つ
    pub settings: Entity<SettingsView>,
    /// ランチャーを出し直すたびにアプリの一覧を読み直す。常駐中に入れたアプリも探せるようにするため
    pub apps: Rc<dyn AppSource>,
}

/// 今開いているウィンドウ。隠している画面は `None`。
#[derive(Default)]
pub struct Windows {
    open: [Option<(AnyWindowHandle, [Subscription; 2])>; 4],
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
    /// 起動したときの登録の結果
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
        menu,
        hotkey,
        presence,
        places: place_store,
        shortcuts: shortcut_store,
    } = shell;
    presence.hide_from_dock();

    let (tx, mut rx) = mpsc::unbounded();
    let emit: Emit = Arc::new(move |event| {
        let _ = tx.unbounded_send(event);
    });

    // 画面からの「用が済んだ」「閉じたい」を、その画面の出来事にして流す
    subscribe(cx, &screens.clipboard, Screen::Clipboard, emit.clone());
    subscribe(cx, &screens.launcher, Screen::Launcher, emit.clone());
    subscribe(cx, &screens.settings, Screen::Settings, emit.clone());

    // ⌘, は mytool のどの画面が前面にあっても設定画面を開く
    let open_settings = emit.clone();
    cx.on_action(move |_: &OpenSettings, _| open_settings(Event::Open(Screen::Settings)));

    let registrar = Rc::new(RefCell::new(Registrar {
        menu,
        hotkey,
        store: shortcut_store,
        emit: emit.clone(),
    }));
    let shortcuts = *screens.settings.read(cx).editor().shortcuts();
    let installed = registrar.borrow_mut().install(&shortcuts);
    screens
        .settings
        .update(cx, |s, cx| s.registered(&installed.hotkeys, cx));
    let changes = registrar.clone();
    cx.subscribe(
        &screens.settings,
        move |settings, event: &SettingsEvent, cx| {
            let mut registrar = changes.borrow_mut();
            match *event {
                SettingsEvent::Suspend => registrar.suspend(),
                SettingsEvent::Apply { shortcuts, save } => {
                    if save && let Err(e) = registrar.store.save(&shortcuts) {
                        eprintln!("mytool: ショートカットを保存できなかった: {e}");
                    }
                    let installed = registrar.install(&shortcuts);
                    settings.update(cx, |s, cx| s.registered(&installed.hotkeys, cx));
                }
            }
        },
    )
    .detach();

    let windows = Rc::new(RefCell::new(Windows::default()));
    let mut wiring = Wiring {
        state: Resident::new(),
        screens,
        presence,
        emit: emit.clone(),
        windows: windows.clone(),
        places: Remembered {
            places: Rc::new(RefCell::new(place_store.load())),
            store: place_store,
        },
    };
    emit(Event::Open(first));
    cx.spawn(async move |cx| {
        // メニューとショートカットは捨てると外れるので、知らせを受け続けるこの間は持っておく
        let _keep = registrar;
        while let Some(event) = rx.next().await {
            // 設定画面がキーを待ったまま他のアプリへ移ったら、待つのをやめてショートカットを登録し直す。
            // 待ったままだと、外したショートカットが戻らない
            if event == Event::Activated(Screen::Settings, false) {
                let settings = wiring.screens.settings.clone();
                if cx
                    .update(|cx| settings.update(cx, |s, cx| s.cancel(cx)))
                    .is_err()
                {
                    break;
                }
            }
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

/// メニューとグローバルショートカットの登録口と、ショートカットの保存先。設定を変えるたびに使う
struct Registrar {
    menu: Box<dyn StatusMenu>,
    hotkey: Box<dyn GlobalHotkey>,
    store: Rc<dyn ShortcutStore>,
    emit: Emit,
}

impl Registrar {
    /// ショートカットを登録し直し、結果に合わせてメニューを出し直す
    fn install(&mut self, shortcuts: &Shortcuts) -> Installed {
        let installed = resident::install(
            &mut *self.menu,
            &mut *self.hotkey,
            shortcuts,
            self.emit.clone(),
        );
        if let Err(e) = &installed.menu {
            eprintln!("mytool: {e}");
        }
        for (_, result) in &installed.hotkeys {
            if let Err(e) = result {
                eprintln!("mytool: {e}");
            }
        }
        installed
    }

    /// グローバルショートカットを全部外す。メニューはそのまま
    fn suspend(&mut self) {
        self.hotkey.register(&[], self.emit.clone());
    }
}

struct Wiring {
    state: Resident,
    screens: Screens,
    presence: Rc<dyn Presence>,
    emit: Emit,
    windows: Rc<RefCell<Windows>>,
    places: Remembered,
}

/// 覚えている位置と大きさと、その保存先。ウィンドウの知らせから書き換えるので、ウィンドウの側と分け合う
#[derive(Clone)]
struct Remembered {
    places: Rc<RefCell<Places>>,
    store: Rc<dyn PlaceStore>,
}

impl Remembered {
    /// ウィンドウの今の位置と大きさを覚え、保存する。値が変わらなければ書かない
    fn remember(&self, screen: Screen, window: &Window, cx: &App) {
        // 全画面にしているときは、全画面を抜けたときに戻る位置を覚える
        let restore = window.window_bounds().get_bounds();
        let frame = window.bounds().size;
        let content = window.viewport_size();
        let Some(display) = window.display(cx) else {
            return;
        };
        // 開くときに渡す大きさは中身の大きさなので、タイトルバーの分を引いて覚える（place::content_rect）
        let rect = place::content_rect(
            Rect::new(
                restore.origin.x.into(),
                restore.origin.y.into(),
                restore.size.width.into(),
                restore.size.height.into(),
            ),
            (frame.width.into(), frame.height.into()),
            (content.width.into(), content.height.into()),
        );
        let saved = Saved {
            display: display_key(&*display),
            rect,
        };
        if self.places.borrow().get(screen) == Some(&saved) {
            return;
        }
        self.places.borrow_mut().set(screen, saved);
        if let Err(e) = self.store.save(&self.places.borrow()) {
            eprintln!("mytool: 画面の位置を保存できなかった: {e}");
        }
    }
}

/// ディスプレイを、つなぎ直しても再起動しても変わらない名前で見分ける。UUID が取れなければ番号で代える
fn display_key(display: &dyn PlatformDisplay) -> String {
    match display.uuid() {
        Ok(uuid) => uuid.to_string(),
        Err(_) => format!("display-{}", u32::from(display.id())),
    }
}

/// 画面を出すディスプレイと、その上の位置と大きさ。`saved` は前に出したときの位置と大きさ。
/// gpui の座標は、ウィンドウを出すディスプレイの左上が原点
pub fn window_bounds(
    screen: Screen,
    saved: Option<&Saved>,
    cx: &App,
) -> (Option<DisplayId>, Bounds<gpui::Pixels>) {
    let platform: Vec<_> = cx.displays();
    let to_display = |d: &Rc<dyn PlatformDisplay>| {
        let b = d.bounds();
        Display::new(display_key(&**d), b.size.width.into(), b.size.height.into())
    };
    let displays: Vec<Display> = platform.iter().map(to_display).collect();
    let primary = cx
        .primary_display()
        .map(|d| to_display(&d))
        .or_else(|| displays.first().cloned())
        // ディスプレイが 1 枚も分からないときの仮の画面
        .unwrap_or_else(|| Display::new("", 1440., 900.));
    let default = window_size(screen);
    let placed = place::place(
        screen,
        saved,
        &displays,
        &primary,
        (default.width.into(), default.height.into()),
    );
    let display_id = platform
        .iter()
        .zip(&displays)
        .find(|(_, d)| d.id == placed.display)
        .map(|(p, _)| p.id());
    let r = placed.rect;
    (
        display_id,
        Bounds::new(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
    )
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
                if screen == Screen::Settings {
                    self.screens.settings.update(cx, |s, cx| s.cancel(cx));
                }
                let closed = self.windows.borrow_mut().open[index(screen)].take();
                if let Some((window, _subscriptions)) = closed {
                    let _ = window.update(cx, |_, window, cx| {
                        self.places.remember(screen, window, cx);
                        window.remove_window();
                    });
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
            Action::Quit => {
                for screen in Screen::ALL {
                    let open = self.windows.borrow().get(screen);
                    if let Some(window) = open {
                        let _ = window.update(cx, |_, window, cx| {
                            self.places.remember(screen, window, cx);
                        });
                    }
                }
                cx.quit();
            }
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
            Screen::Settings => self.screens.settings.update(cx, |s, cx| s.cancel(cx)),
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
            Screen::Settings => self.screens.settings.read(cx).focus(window),
        }
    }

    fn open(&self, screen: Screen, cx: &mut App) {
        let opened = match screen {
            Screen::Compose => self.open_with(screen, self.screens.compose.clone(), cx),
            Screen::Clipboard => self.open_with(screen, self.screens.clipboard.clone(), cx),
            Screen::Launcher => self.open_with(screen, self.screens.launcher.clone(), cx),
            Screen::Settings => self.open_with(screen, self.screens.settings.clone(), cx),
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
    ) -> Result<(AnyWindowHandle, [Subscription; 2]), String> {
        let mut subscriptions = None;
        let options = resident_window(screen, self.places.places.borrow().get(screen), cx);
        let window = cx.open_window(options, |window, cx| {
            // 閉じるボタンではウィンドウを閉じず、隠す出来事にする（閉じるのは隠すときにこちらで行う）
            let close = self.emit.clone();
            window.on_window_should_close(cx, move |_, _| {
                close(Event::Close(screen));
                false
            });
            let emit = self.emit.clone();
            let places = self.places.clone();
            subscriptions = Some(view.update(cx, |_, cx| {
                [
                    cx.observe_window_activation(window, move |_, window, _| {
                        emit(Event::Activated(screen, window.is_window_active()));
                    }),
                    // 動かした・大きさを変えたらすぐ覚える。隠さずに終わった（ログアウトなど）ときも、次に同じ位置で出せるように
                    cx.observe_window_bounds(window, move |_, window, cx| {
                        places.remember(screen, window, cx);
                    }),
                ]
            }));
            self.focus(screen, window, cx);
            view
        });
        let window = window.map_err(|e| e.to_string())?;
        Ok((
            window.into(),
            subscriptions.expect("ウィンドウを作るときに登録する"),
        ))
    }
}
