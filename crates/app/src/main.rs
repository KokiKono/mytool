use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Application, Bounds, WindowBounds, WindowKind, WindowOptions, point, prelude::*, px, size,
};
use mytool::asker::{Asker, OnThread};
use mytool::composer::Composer;
use mytool::resident::{self, Shell};
use mytool::resident_demo::ResidentDemo;
use mytool::root::Root;
use mytool::{demo, text_area};
use request::claude::ClaudeCli;
use request::store::{self, RequestStore};

fn main() {
    // MYTOOL_SCREEN で開く画面を選ぶ。無ければ要望入力画面
    if std::env::var("MYTOOL_SCREEN").as_deref() == Ok("launcher") {
        return mytool::launcher::run(std::env::var("MYTOOL_DEMO").ok());
    }
    let demo = std::env::var("MYTOOL_DEMO").ok();
    if std::env::var("MYTOOL_SCREEN").as_deref() == Ok("clipboard") {
        return mytool::clipboard::run(demo);
    }
    let screen = std::env::var("MYTOOL_SCREEN").ok();
    // デモはスクリーンショットを撮るための起動で、HOOTL が裏で何度も行う。人の作業中にキー入力を奪わないよう、
    // アプリを前面にしないパネルにする。ただの背面のウィンドウだと他のアプリに隠れ、macOS が描き直さなくなる
    let foreground = demo.is_none();
    // デモの作り物の条件書を本物の置き場に混ぜない。保存先のパスは画面に出るので、作り物のホームの下にする
    let data_dir = match &demo {
        Some(name) if std::env::var_os("MYTOOL_DATA_DIR").is_none() => demo::data_dir(name),
        _ => store::data_dir(),
    };
    // MYTOOL_DEMO があれば偽の AI で動かし、決めておいた操作を流す（スクリーンショット用）
    let (asker, steps): (Rc<dyn Asker>, _) = match demo {
        Some(name) => {
            let (assistant, steps) =
                demo::scenario(&name).unwrap_or_else(|| panic!("MYTOOL_DEMO={name} は知らない値"));
            (Rc::new(assistant), steps)
        }
        None => (
            Rc::new(OnThread(Arc::new(ClaudeCli::new(data_dir.join("claude"))))),
            vec![],
        ),
    };
    let store = Box::new(RequestStore::new(&data_dir));

    Application::new().run(move |cx: &mut App| {
        text_area::bind_keys(cx);
        // 通常の起動は Dock に出さず、メニューバーとショートカットから要望入力画面を出す
        if foreground {
            let shell = Shell {
                menu: Box::new(::resident::macos::Tray::default()),
                hotkey: Box::new(::resident::macos::Hotkey::default()),
                presence: Rc::new(::resident::macos::App::new().expect("メインスレッドの外にいる")),
            };
            resident::start(cx, shell, move |cx| Composer::new(asker, store, cx));
            return;
        }
        let mut bounds = Bounds::centered(None, size(px(760.), px(640.)), cx);
        // デモのパネルは他のアプリより上に浮くので、人の作業の上に出ないよう画面の外に置く。
        // 全部を隠すと gpui が描画を止めて撮れなくなるが、macOS が画面の縁に端を残すので描かれ続ける
        if !foreground {
            bounds.origin = point(px(-100_000.), px(0.));
        }
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: foreground,
                kind: if foreground {
                    WindowKind::Normal
                } else {
                    WindowKind::PopUp
                },
                ..Default::default()
            },
            |window, cx| {
                let composer = cx.new(|cx| {
                    let mut composer = Composer::new(asker, store, cx);
                    // ここを通るのはデモの起動だけ。置き場所の表記も作り物のホームを基準にする
                    composer.set_home(demo::home());
                    composer.focus_input(window, cx);
                    composer.run_script(steps, cx);
                    composer
                });
                // MYTOOL_SCREEN=resident は、常駐の出す・隠すを要望入力画面ごと再現して見せる
                let screen = match screen.as_deref() {
                    None => composer.into(),
                    Some("resident") => cx.new(|cx| ResidentDemo::new(composer, window, cx)).into(),
                    Some(name) => panic!("MYTOOL_SCREEN={name} は知らない値"),
                };
                cx.new(|_| Root(screen))
            },
        )
        .expect("ウィンドウを開けなかった");
        if foreground {
            cx.activate(true);
        }
    });
}
