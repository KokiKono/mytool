//! メニューバーに常駐して要望入力画面を出す・隠す、GPUI の側の配線。
//! 何をするかは `resident::Resident` が決め、ここは決まったことをウィンドウと OS に伝えるだけにする。

use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{
    App, AppContext, Bounds, Context, WindowBounds, WindowHandle, WindowKind, WindowOptions, px,
    size,
};
use resident::{
    Action, Emit, Event, GlobalHotkey, Installed, Presence, Resident, Shortcut, StatusMenu,
    Visibility,
};

use crate::composer::Composer;

/// OS に触る部分。本物は `resident::macos`、テストでは偽物を渡す。
pub struct Shell {
    pub menu: Box<dyn StatusMenu>,
    pub hotkey: Box<dyn GlobalHotkey>,
    pub presence: Rc<dyn Presence>,
}

/// 要望入力画面を開いて前面に出し、メニューバーのメニューとショートカットを登録する。
///
/// 閉じるボタンではウィンドウを閉じずに隠すので、書きかけの文と会話は `Composer` に残ったままになる。
/// 起動した直後も画面を出す。ノッチのある画面ではメニューバーのアイコンが隠れることがあり、
/// 起動しても何も出ないと動いているのか分からないため。
pub fn start(
    cx: &mut App,
    shell: Shell,
    build: impl FnOnce(&mut Context<Composer>) -> Composer + 'static,
) -> (WindowHandle<Composer>, Installed) {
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

    let bounds = Bounds::centered(None, size(px(760.), px(640.)), cx);
    let window = {
        let emit = emit.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: true,
                kind: WindowKind::Normal,
                ..Default::default()
            },
            move |window, cx| {
                let close = emit.clone();
                window.on_window_should_close(cx, move |_, _| {
                    close(Event::CloseRequested);
                    false
                });
                cx.new(|cx| {
                    cx.observe_window_activation(window, move |_, window, _| {
                        emit(Event::Activated(window.is_window_active()));
                    })
                    .detach();
                    let composer = build(cx);
                    composer.focus_input(window, cx);
                    composer
                })
            },
        )
        .expect("ウィンドウを開けなかった")
    };

    let installed = resident::install(&mut *menu, &mut *hotkey, Shortcut::DEFAULT, emit);
    if let Err(e) = &installed.menu {
        eprintln!("mytool: {e}");
    }
    if let Err(e) = &installed.hotkey {
        eprintln!("mytool: {e}");
    }
    presence.bring_to_front();

    cx.spawn(async move |cx| {
        // メニューとショートカットは捨てると外れるので、知らせを受け続けるこの間は持っておく
        let _keep = (menu, hotkey);
        let mut state = Resident::new(Visibility::Shown { active: true });
        while let Some(event) = rx.next().await {
            match state.handle(event) {
                Action::Show => {
                    presence.bring_to_front();
                    let _ = window.update(cx, |composer, window, cx| {
                        window.activate_window();
                        composer.focus_input(window, cx);
                    });
                }
                Action::Hide => presence.hide(),
                Action::Quit => {
                    let _ = cx.update(|cx| cx.quit());
                }
                Action::Nothing => {}
            }
        }
    })
    .detach();

    (window, installed)
}
