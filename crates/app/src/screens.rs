//! どの画面をどう開くかを 1 か所で決める。
//!
//! - 本物の起動は常駐する（[`crate::resident::start`]）。3 つの画面をメニューとショートカットから出し入れする
//! - デモ起動（`MYTOOL_DEMO=<台本>`）は、`MYTOOL_SCREEN=<名前>` で選んだ画面を 1 つのウィンドウに載せ、台本を流す
//!
//! デモのウィンドウの置き方（前面に出さず、画面の外に置く）もここにだけ書く。

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use ::launcher::files::Spotlight;
use ::launcher::system::{MacSystem, RecordingSystem};
use ::launcher::usage::{FileUsageStore, MemoryUsageStore};
use ::launcher::web::WebSettings;
use ::launcher::{AppSource, DirSource, OpenCommand};
use ::resident::Screen;
use ::resident::place::{FilePlaceStore, Saved};
use ::resident::shortcuts::{FileShortcutStore, ShortcutStore};
use clipboard_history::{FilePinStore, History, MemoryPinStore};
use gpui::{
    AnyView, App, AppContext, Application, Bounds, Pixels, Size, Window, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, point, px, size,
};
use hootl::Runs;
use hootl::host::SystemHost;
use hootl::marks::FileLaunchStore;
use request::claude::ClaudeCli;
use request::store::{self, RequestStore};
use request::trash::SystemTrash;

use crate::asker::{Asker, OnThread};
use crate::clipboard::{self, ClipboardScreen, Clock};
use crate::composer::Composer;
use crate::launcher::LauncherView;
use crate::launcher_demo::{FakeApps, FakeBrowser, FakeFiles, FakeIcons, FakeOpener};
use crate::resident::{Screens, Shell};
use crate::resident_demo::ResidentDemo;
use crate::root::Root;
use crate::settings::SettingsView;
use crate::{
    clipboard_demo, demo, launcher, launcher_demo, resident, saved_list_demo, settings,
    settings_demo,
};

/// 画面が「用が済んだ」「閉じたい」を常駐の側へ知らせる。画面は自分のウィンドウを閉じず、どうするかは受け取った側が決める。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenEvent {
    /// ランチャーでアプリを開いた、クリップボード履歴で戻した
    Done,
    /// Esc で閉じようとした
    Dismissed,
}

/// 画面ごとのウィンドウの大きさ。
pub fn window_size(screen: Screen) -> Size<Pixels> {
    match screen {
        Screen::Compose => size(px(760.), px(640.)),
        Screen::Clipboard => size(px(640.), px(560.)),
        Screen::Launcher => size(px(640.), px(440.)),
        Screen::Settings => size(px(560.), px(400.)),
    }
}

/// 常駐の起動で画面を出すウィンドウ。前に出したときの位置と大きさ（`saved`、無ければ初めての位置）に置き、
/// 前面に出してキー入力を受ける。位置の決め方は `resident::place::place` にある
pub fn resident_window(screen: Screen, saved: Option<&Saved>, cx: &App) -> WindowOptions {
    let (display_id, bounds) = crate::resident::window_bounds(screen, saved, cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        focus: true,
        kind: WindowKind::Normal,
        ..Default::default()
    }
}

/// デモ起動のウィンドウ。
///
/// デモはスクリーンショットを撮るための起動で、HOOTL が裏で何度も行う。人の作業中にキー入力を奪わないよう、
/// アプリを前面にしないパネルにする。ただの背面のウィンドウだと他のアプリに隠れ、macOS が描き直さなくなる。
/// パネルは他のアプリより上に浮くので、人の作業の上に出ないよう画面の外に置く。
/// 全部を隠すと gpui が描画を止めて撮れなくなるが、macOS が画面の縁に端を残すので描かれ続ける
pub fn demo_window(window_size: Size<Pixels>, cx: &App) -> WindowOptions {
    let mut bounds = Bounds::centered(None, window_size, cx);
    bounds.origin = point(px(-100_000.), px(0.));
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        focus: false,
        kind: WindowKind::PopUp,
        ..Default::default()
    }
}

/// 起動の入口。`MYTOOL_DEMO` があればデモ、無ければ常駐する。
pub fn run() {
    let screen = std::env::var("MYTOOL_SCREEN").ok();
    match std::env::var("MYTOOL_DEMO").ok() {
        Some(name) => run_demo(screen.as_deref(), &name),
        None => run_resident(screen.as_deref()),
    }
}

/// デモで開く画面。`MYTOOL_SCREEN` の値に対応する
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemoScreen {
    /// 名前なし。要望入力画面
    Compose,
    Clipboard,
    Launcher,
    Settings,
    /// `resident`。常駐の出し入れを 1 つのウィンドウの中で再現する
    Resident,
}

impl DemoScreen {
    pub fn from_env(name: Option<&str>) -> Option<Self> {
        match name {
            None => Some(Self::Compose),
            Some("resident") => Some(Self::Resident),
            Some(other) => Screen::from_env_name(other).map(|s| match s {
                Screen::Compose => Self::Compose,
                Screen::Clipboard => Self::Clipboard,
                Screen::Launcher => Self::Launcher,
                Screen::Settings => Self::Settings,
            }),
        }
    }

    fn window_size(self) -> Size<Pixels> {
        match self {
            Self::Compose => window_size(Screen::Compose),
            Self::Clipboard => window_size(Screen::Clipboard),
            Self::Launcher => window_size(Screen::Launcher),
            Self::Settings => window_size(Screen::Settings),
            Self::Resident => crate::resident_demo::WINDOW_SIZE,
        }
    }
}

/// デモの作り物の条件書を本物の置き場に混ぜない。保存先のパスは画面に出るので、作り物のホームの下にする
fn demo_data_dir(name: &str) -> PathBuf {
    match std::env::var_os("MYTOOL_DATA_DIR") {
        Some(_) => store::data_dir(),
        None => demo::data_dir(name),
    }
}

fn run_demo(screen: Option<&str>, name: &str) {
    let screen = DemoScreen::from_env(screen)
        .unwrap_or_else(|| panic!("MYTOOL_SCREEN={} は知らない値", screen.unwrap_or_default()));
    let name = name.to_string();
    let data_dir = demo_data_dir(&name);
    Application::new().run(move |cx: &mut App| {
        let window = open_demo(screen, &name, &data_dir, cx);
        // gpui のテストのウィンドウは AppKit の窓を持たないので、open_demo の中ではなく本物の起動でだけ呼ぶ
        window
            .update(cx, |_, window, _| never_become_key(window))
            .expect("デモのウィンドウが開いていない");
    });
}

/// デモのウィンドウを開き、台本を流し始める。
pub fn open_demo(
    screen: DemoScreen,
    name: &str,
    data_dir: &std::path::Path,
    cx: &mut App,
) -> WindowHandle<Root> {
    // デモはキーを割り当てず、どの入力欄にもフォーカスを入れない。台本は入力欄へ直に書き込むので、キーは要らない。
    // パネルが何かの拍子にキー入力を受ける窓になると、人が別のアプリで打った文字が入力欄に入り、
    // 撮ったものに写ってしまう（実際に録画へ入った）。フォーカスが無ければ gpui は OS の文字入力を受け取らない。
    // それでも人の打鍵が見えない窓に吸い込まれて失われるので、パネル自体も key window にさせない（never_become_key）
    cx.open_window(demo_window(screen.window_size(), cx), |window, cx| {
        let root: AnyView = match screen {
            DemoScreen::Compose => demo_composer(name, data_dir, cx).into(),
            DemoScreen::Clipboard => {
                let demo = clipboard_demo::scenario(name, SystemTime::now())
                    .unwrap_or_else(|| panic!("MYTOOL_DEMO={name} は知らない値"));
                let now: Clock = Rc::new(SystemTime::now);
                cx.new(|cx| {
                    // デモのピン留めは作り物で、メモリにだけ置く。利用者のピン留めを読まず、書き込みもしない
                    let mut screen = ClipboardScreen::with_pins(
                        demo.history,
                        Rc::new(MemoryPinStore::new(demo.pins)),
                        demo.clipboard.clone(),
                        now,
                        cx,
                    );
                    screen.ignore_os_input(cx);
                    screen.start_polling(cx);
                    screen.run_script(demo.steps, demo.clipboard, cx);
                    screen
                })
                .into()
            }
            DemoScreen::Launcher => {
                let steps = launcher_demo::scenario(name)
                    .unwrap_or_else(|| panic!("MYTOOL_DEMO={name} はランチャーの台本に無い"));
                cx.new(|cx| {
                    // デモの記録は作り物で、メモリにだけ置く。利用者の記録を読まず、書き込みもしない
                    let usage = launcher_demo::usage(name, SystemTime::now());
                    let opener = Rc::new(FakeOpener::default());
                    let mut view = LauncherView::with_usage(
                        FakeApps.apps(),
                        opener.clone(),
                        // 答えを入れる先も偽物にする。デモで本物のクリップボードを書き換えない
                        Rc::new(clipboard_history::FakePasteboard::default()),
                        Rc::new(MemoryUsageStore::new(usage)),
                        cx,
                    );
                    // ファイルも作り物の一覧から引く。本物の索引（Spotlight）は読まない
                    view.enable_files(
                        Rc::new(FakeFiles::new(launcher_demo::files_delay(name))),
                        opener,
                    );
                    view.set_home(Some(PathBuf::from(launcher_demo::HOME)));
                    // アイコンも作り物（一色の四角）にする。手元のアプリやファイルのアイコンは読まない
                    view.enable_icons(Arc::new(FakeIcons::default()));
                    // ブラウザも偽物にする。利用者の設定ファイルは読まず、既定の雛形で検索の URL を作る
                    view.enable_web(WebSettings::default(), Rc::new(FakeBrowser::default()));
                    // システムの操作も偽物にする。行おうとしたことを覚えるだけで、画面のロックやゴミ箱を空にすることはしない
                    view.enable_system(Rc::new(RecordingSystem::default()));
                    view.run_script(steps, window, cx);
                    view
                })
                .into()
            }
            DemoScreen::Settings => {
                let steps = settings_demo::scenario(name)
                    .unwrap_or_else(|| panic!("MYTOOL_DEMO={name} は設定画面の台本に無い"));
                // 割り当ては既定から始め、利用者の設定を読まない。変えても保存も登録もしない
                cx.new(|cx| {
                    let mut view = SettingsView::new(Default::default(), cx);
                    view.run_script(steps, cx);
                    view
                })
                .into()
            }
            // MYTOOL_DEMO は要望入力画面の台本（window-position だけは位置を覚える流れの台本）。ほかの画面は作り物のデータで動かす
            DemoScreen::Resident => {
                let (composer_script, tour) = crate::resident_demo::tour(name);
                let composer = demo_composer(composer_script, data_dir, cx);
                cx.new(|cx| {
                    let mut demo = ResidentDemo::new(composer, cx);
                    demo.play_tour(tour, cx);
                    demo
                })
                .into()
            }
        };
        cx.new(|_| Root(root))
    })
    .expect("ウィンドウを開けなかった")
}

/// デモのウィンドウが、キー入力を受けるウィンドウ（key window）にならないようにする。
///
/// gpui のデモのウィンドウ（`WindowKind::PopUp`）は NSPanel で、`canBecomeKeyWindow` が常に YES を返す。
/// そのため、アプリが前面に出ていなくても、OS がこのパネルを key window にすることがある。
/// そうなると、人がほかのアプリで打った文字が画面の外の見えないウィンドウへ吸い込まれて失われる。
/// そこで、デモのウィンドウだけを、`canBecomeKeyWindow` と `canBecomeMainWindow` が NO を返す子クラスに差し替える
#[cfg(target_os = "macos")]
fn never_become_key(window: &Window) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: ns_view は gpui が持つ生きた NSView。差し替え先は今のクラスの子クラスに限り（下で確かめる）、
    // 子クラスは ivar を足さず、メソッドを 2 つ上書きするだけなので、gpui のパネルとしての中身（ivar・dealloc）はそのまま使える
    unsafe {
        let view: &AnyObject = handle.ns_view.cast::<AnyObject>().as_ref();
        let ns_window: *mut AnyObject = msg_send![view, window];
        let Some(ns_window) = ns_window.as_ref() else {
            return;
        };
        // 子クラスの親は最初に呼んだときのクラスで決まる。別のクラスのウィンドウ（GPUIWindow など）で呼ばれたら、
        // 親子関係の無いクラスへ差し替えることになるので、差し替えない
        let current = ns_window.class();
        let never_key = never_key_class(current);
        if never_key.superclass() == Some(current) {
            AnyObject::set_class(ns_window, never_key);
        }
    }
}

#[cfg(target_os = "macos")]
fn never_key_class(
    superclass: &'static objc2::runtime::AnyClass,
) -> &'static objc2::runtime::AnyClass {
    use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
    use objc2::sel;
    use std::sync::OnceLock;

    extern "C-unwind" fn no(_: *mut AnyObject, _: Sel) -> Bool {
        Bool::NO
    }

    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"MytoolNeverKeyPanel", superclass)
            .expect("同じ名前のクラスがすでにある");
        // SAFETY: どちらも引数なしで BOOL を返す NSWindow のメソッドで、型が合っている
        unsafe {
            builder.add_method(
                sel!(canBecomeKeyWindow),
                no as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool,
            );
            builder.add_method(
                sel!(canBecomeMainWindow),
                no as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool,
            );
        }
        builder.register()
    })
}

#[cfg(not(target_os = "macos"))]
fn never_become_key(_: &Window) {}

/// 偽の AI で動き、決めておいた操作を流す要望入力画面。
fn demo_composer(name: &str, data_dir: &std::path::Path, cx: &mut App) -> gpui::Entity<Composer> {
    let (assistant, steps) =
        demo::scenario(name).unwrap_or_else(|| panic!("MYTOOL_DEMO={name} は知らない値"));
    let store = Box::new(RequestStore::new(data_dir));
    cx.new(|cx| {
        let mut composer = Composer::new(Rc::new(assistant), store, cx);
        // 置き場所の表記も作り物のホームを基準にする
        composer.set_home(demo::home());
        let (library, trash) = saved_list_demo::library(name, data_dir, SystemTime::now());
        composer.set_library(library.clone());
        composer.set_trash(trash);
        // 回の起動は偽物にし、本物の hootl.sh は走らせない。設定と「起動済み」の印もメモリに置く
        composer.set_runs(saved_list_demo::runs(
            name,
            data_dir,
            &*library,
            SystemTime::now(),
        ));
        composer.run_script(steps, cx);
        composer
    })
}

/// 本物の起動。Dock に出さず、メニューバーとショートカットから各画面を出す。
/// `MYTOOL_SCREEN` があれば、起動した直後に出す画面をそれにする（無ければ要望入力画面）
fn run_resident(screen: Option<&str>) {
    let first = match screen {
        None => Screen::Compose,
        Some(name) => Screen::from_env_name(name)
            .unwrap_or_else(|| panic!("MYTOOL_SCREEN={name} は知らない値")),
    };
    let data_dir = store::data_dir();
    let asker: Rc<dyn Asker> = Rc::new(OnThread(Arc::new(ClaudeCli::new(data_dir.join("claude")))));
    let store = Box::new(RequestStore::new(&data_dir));
    // 「保存した条件書」の一覧は、条件書の保存先と同じ置き場を読む
    let library = Rc::new(RequestStore::new(&data_dir));
    let home = std::env::var_os("HOME").map(PathBuf::from);
    // 一覧から HOOTL の回を起動する。リポジトリの置き場は hootl/settings.json に利用者が書き、印は hootl/launches.json に置く
    let (runs, marks_error) = Runs::new(
        hootl::settings::path_in(&data_dir),
        home.clone(),
        Rc::new(SystemHost::new(SystemHost::log_in(&data_dir))),
        Box::new(FileLaunchStore::new(&data_dir)),
    );
    if let Some(e) = marks_error {
        eprintln!("「起動済み」の印を読めないので、印の無い状態で始める: {e}");
    }
    let apps: Rc<dyn AppSource> = Rc::new(DirSource::standard(home.as_deref()));
    // 壊れていたら既定で起動する（FileShortcutStore::load）
    let shortcut_store: Rc<dyn ShortcutStore> = Rc::new(FileShortcutStore::new(&data_dir));

    Application::new().run(move |cx: &mut App| {
        crate::composer::bind_keys(cx);
        launcher::bind_keys(cx);
        clipboard::bind_keys(cx);
        settings::bind_keys(cx);
        let now: Clock = Rc::new(SystemTime::now);
        let pasteboard = clipboard::system_pasteboard();
        let screens = Screens {
            compose: cx.new(|cx| {
                let mut composer = Composer::new(asker, store, cx);
                composer.set_library(library);
                // 一覧で消した条件書は、すぐには消さず macOS のゴミ箱へ移す
                composer.set_trash(Rc::new(SystemTrash));
                composer.set_runs(runs);
                composer
            }),
            clipboard: cx.new(|cx| {
                // ピン留めだけを mytool のデータの置き場の下に保存する。履歴は保存しない
                let mut screen = ClipboardScreen::with_pins(
                    History::default(),
                    Rc::new(FilePinStore::new(&store::data_dir())),
                    pasteboard.clone(),
                    now,
                    cx,
                );
                // 画面を隠しているあいだもコピーを覚え続ける
                screen.start_polling(cx);
                screen
            }),
            launcher: cx.new(|cx| {
                // 置き場は要望入力画面の条件書と同じ mytool のデータの置き場の下
                let usage_store = Rc::new(FileUsageStore::new(&store::data_dir()));
                let mut view = LauncherView::with_usage(
                    apps.apps(),
                    Rc::new(OpenCommand),
                    pasteboard,
                    usage_store,
                    cx,
                );
                // ファイルは Spotlight の索引から、ホームの下だけを引く
                if let Some(home) = &home {
                    view.enable_files(Rc::new(Spotlight::new(home.clone())), Rc::new(OpenCommand));
                }
                view.set_home(home);
                // アイコンは Finder と同じもの（NSWorkspace）を、別のスレッドで読む
                view.enable_icons(Arc::new(::launcher::icons::WorkspaceIcons));
                // 検索の URL の雛形は mytool のデータの置き場の下の launcher/web.json から読む。無い・使えないときは既定の雛形
                let web = WebSettings::load_or_default(&WebSettings::path_in(&data_dir), |e| {
                    eprintln!("ランチャーの検索の設定を使えないので、既定の雛形で検索する: {e}");
                });
                view.enable_web(web, Rc::new(OpenCommand));
                // 画面のロック・スリープ・ゴミ箱を空にするなどの操作も、アプリと同じ一覧に出す
                view.enable_system(Rc::new(MacSystem));
                view
            }),
            settings: cx.new(|cx| SettingsView::new(shortcut_store.load(), cx)),
            apps,
        };
        let shell = Shell {
            menu: Box::new(::resident::macos::Tray::default()),
            hotkey: Box::new(::resident::macos::Hotkey::default()),
            presence: Rc::new(::resident::macos::App::new().expect("メインスレッドの外にいる")),
            places: Rc::new(FilePlaceStore::new(&data_dir)),
            shortcuts: shortcut_store,
        };
        resident::start(cx, shell, screens, first);
    });
}
