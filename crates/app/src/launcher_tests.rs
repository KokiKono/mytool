use std::cell::RefCell;
use std::rc::Rc;

use ::launcher::usage::{FileUsageStore, MemoryUsageStore, UsageStore};
use ::launcher::{AppEntry, AppSource};
use clipboard_history::FakePasteboard;
use gpui::{Entity, EntityInputHandler, TestAppContext, VisualTestContext};

use crate::launcher::{self, LauncherView, Notice, RowText};
use crate::launcher_demo::{self, FakeApps, FakeOpener};
use crate::screens::ScreenEvent;

fn open(
    cx: &mut TestAppContext,
    opener: Rc<FakeOpener>,
) -> (Entity<LauncherView>, &mut VisualTestContext) {
    open_with(
        cx,
        opener,
        Rc::default(),
        Rc::new(MemoryUsageStore::default()),
    )
}

fn open_with_store(
    cx: &mut TestAppContext,
    opener: Rc<FakeOpener>,
    store: Rc<dyn UsageStore>,
) -> (Entity<LauncherView>, &mut VisualTestContext) {
    open_with(cx, opener, Rc::default(), store)
}

fn open_with_clipboard(
    cx: &mut TestAppContext,
    opener: Rc<FakeOpener>,
    clipboard: Rc<FakePasteboard>,
) -> (Entity<LauncherView>, &mut VisualTestContext) {
    open_with(cx, opener, clipboard, Rc::new(MemoryUsageStore::default()))
}

fn open_with(
    cx: &mut TestAppContext,
    opener: Rc<FakeOpener>,
    clipboard: Rc<FakePasteboard>,
    store: Rc<dyn UsageStore>,
) -> (Entity<LauncherView>, &mut VisualTestContext) {
    cx.update(launcher::bind_keys);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let view = LauncherView::with_usage(FakeApps.apps(), opener, clipboard, store, cx);
        view.focus_input(window, cx);
        view
    });
    cx.run_until_parked();
    (view, cx)
}

/// 画面が常駐の側へ送った知らせ（用が済んだ・閉じたい）を覚える。画面は自分ではウィンドウを閉じない
fn events(
    view: &Entity<LauncherView>,
    cx: &mut VisualTestContext,
) -> Rc<RefCell<Vec<ScreenEvent>>> {
    let got = Rc::new(RefCell::new(Vec::new()));
    let sink = got.clone();
    cx.update(|_, cx| {
        cx.subscribe(view, move |_, e: &ScreenEvent, _| {
            sink.borrow_mut().push(*e)
        })
        .detach()
    });
    got
}

/// その要素を描いたことがあるか。gpui は描くたびに記録を消さないので、一度出たものが消えたことはこれでは確かめられない
fn shows(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn shown(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |v, _| {
        let s = v.state();
        s.hits().iter().map(|h| s.hit_name(h).to_string()).collect()
    })
}

fn selected(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |v, _| v.state().selected().map(|a| a.name.clone()))
}

fn input_text(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, cx| v.input().read(cx).text().to_string())
}

#[gpui::test]
fn lists_every_app_before_typing(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());

    assert_eq!(shown(&view, cx).len(), FakeApps.apps().len());
    // 表示名の順。英字の名前が先、日本語の表示名が後
    assert_eq!(selected(&view, cx).as_deref(), Some("Clock Face"));
    assert!(shows(cx, "hit-0"));
    assert!(!shows(cx, "no-hits"));
}

#[gpui::test]
fn typing_narrows_the_list_and_marks_the_matched_letters(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());

    cx.simulate_input("vsc");

    assert_eq!(shown(&view, cx), ["Vivid Slide Creator"]);
    view.read_with(cx, |v, _| {
        // 「V」「S」「C」の 3 文字を強調する
        assert_eq!(v.state().hits()[0].highlights, [0..1, 6..7, 12..13]);
    });
}

#[gpui::test]
fn arrows_move_the_selection_and_enter_opens_it(cx: &mut TestAppContext) {
    let opener = Rc::new(FakeOpener::default());
    let (view, cx) = open(cx, opener.clone());
    let events = events(&view, cx);

    cx.simulate_input("so");
    assert_eq!(
        shown(&view, cx)[..2],
        ["Sound Mixer".to_string(), "ストップウォッチ".to_string()]
    );
    cx.simulate_keystrokes("down down up");
    assert_eq!(selected(&view, cx).as_deref(), Some("ストップウォッチ"));

    cx.simulate_keystrokes("enter");

    assert_eq!(opener.opened(), ["ストップウォッチ"]);
    // Enter は入力欄に改行を入れない
    assert_eq!(input_text(&view, cx), "so");
    // 開いたら、用が済んだことを知らせる（常駐の側がランチャーの画面だけを隠す）
    assert_eq!(*events.borrow(), [ScreenEvent::Done]);
    assert_eq!(cx.windows().len(), 1, "画面は自分ではウィンドウを閉じない");
}

#[gpui::test]
fn up_and_down_stop_at_the_ends(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());

    cx.simulate_input("sound");
    cx.simulate_keystrokes("up down down");

    assert_eq!(selected(&view, cx).as_deref(), Some("Sound Mixer"));
}

#[gpui::test]
fn escape_asks_to_close_without_opening_anything(cx: &mut TestAppContext) {
    let opener = Rc::new(FakeOpener::default());
    let (view, cx) = open(cx, opener.clone());
    let events = events(&view, cx);

    cx.simulate_keystrokes("escape");

    assert_eq!(*events.borrow(), [ScreenEvent::Dismissed]);
    assert!(opener.opened().is_empty());
}

#[gpui::test]
fn shows_that_nothing_matches(cx: &mut TestAppContext) {
    let opener = Rc::new(FakeOpener::default());
    let (view, cx) = open(cx, opener.clone());
    let events = events(&view, cx);

    cx.simulate_input("xyz");

    assert!(shown(&view, cx).is_empty());
    assert!(shows(cx, "no-hits"));
    // 候補が無いときの Enter は何もしない
    cx.simulate_keystrokes("enter");
    assert!(opener.opened().is_empty());
    assert!(events.borrow().is_empty());

    // 消して打ち直せば、また候補が出る
    cx.simulate_keystrokes("backspace backspace backspace");
    assert!(!shown(&view, cx).is_empty());
}

#[gpui::test]
fn keys_used_by_the_ime_are_left_to_it_while_composing(cx: &mut TestAppContext) {
    let opener = Rc::new(FakeOpener::default());
    let (view, cx) = open(cx, opener.clone());
    let input = view.read_with(cx, |v, _| v.input().clone());
    let events = events(&view, cx);

    // IME が変換中の文字を置いた状態
    cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "かけい", None, window, cx)
        })
    });
    cx.simulate_keystrokes("down enter escape");

    assert!(opener.opened().is_empty());
    assert!(events.borrow().is_empty());

    // 確定した後の Enter で開く
    cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_text_in_range(None, "家計", window, cx)
        })
    });
    assert_eq!(selected(&view, cx).as_deref(), Some("家計簿ノート"));
    cx.simulate_keystrokes("enter");
    assert_eq!(opener.opened(), ["家計簿ノート"]);
}

#[gpui::test]
fn failing_to_open_keeps_the_window_and_says_why(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::new(FakeOpener::failing()));
    let events = events(&view, cx);

    cx.simulate_input("mail");
    cx.simulate_keystrokes("enter");

    assert!(events.borrow().is_empty(), "開けなかったら画面を隠さない");
    view.read_with(cx, |v, _| {
        assert!(
            matches!(v.notice(), Some(Notice::Failed(m)) if m.contains("「メール」を開けなかった"))
        );
    });
    assert!(shows(cx, "launcher-notice"));

    // 打ち直したら知らせを消す
    cx.simulate_input("x");
    view.read_with(cx, |v, _| assert_eq!(v.notice(), None));
}

#[gpui::test]
fn clicking_a_row_opens_that_app(cx: &mut TestAppContext) {
    let opener = Rc::new(FakeOpener::default());
    let (_, cx) = open(cx, opener.clone());

    let row = cx.debug_bounds("hit-2").unwrap();
    cx.simulate_click(row.center(), gpui::Modifiers::none());

    assert_eq!(opener.opened(), ["Comic Reader"]);
}

#[gpui::test]
fn rows_matched_by_file_name_show_the_file_name(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());

    // 「calc」は「計算機」のファイル名「Calculator」に一致する
    cx.simulate_input("calc");

    assert_eq!(shown(&view, cx), ["計算機"]);
    view.read_with(cx, |v, _| {
        let s = v.state();
        let hit = &s.hits()[0];
        assert_eq!(hit.matched, ::launcher::MatchedName::FileName);
        // 表示名は強調せず、添えた「Calculator.app」の「Calc」を強調する
        assert_eq!(
            RowText::new(s.app(hit).unwrap(), hit, None),
            RowText {
                name: ("計算機".into(), vec![]),
                file_name: Some(("Calculator.app".into(), std::iter::once(0..4).collect())),
                folder: None,
                badge: None,
            }
        );
    });
    assert!(shows(cx, "hit-0-file-name"));
}

#[gpui::test]
fn rows_matched_by_display_name_do_not_show_the_file_name(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());

    cx.simulate_input("けいさん");
    assert!(shown(&view, cx).is_empty());

    cx.simulate_keystrokes("backspace backspace backspace backspace");
    cx.simulate_input("計算");
    assert_eq!(shown(&view, cx), ["計算機"]);
    view.read_with(cx, |v, _| {
        let s = v.state();
        let hit = &s.hits()[0];
        assert_eq!(hit.matched, ::launcher::MatchedName::Name);
        // 「計算」の 6 バイトを表示名の側で強調し、ファイル名は添えない
        assert_eq!(
            RowText::new(s.app(hit).unwrap(), hit, None),
            RowText {
                name: ("計算機".into(), std::iter::once(0..6).collect()),
                file_name: None,
                folder: None,
                badge: None,
            }
        );
    });
    // 何も打っていない間も、表示名で一致したことになるので、ファイル名は一度も描かない
    assert!(!shows(cx, "hit-0-file-name"));
}

#[gpui::test]
fn folders_are_shown_only_outside_the_common_folders(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());
    view.update(cx, |v, _| v.set_home(Some(launcher_demo::HOME.into())));

    // 「co」の候補のうち、カラーピッカー（/System/Applications/Utilities）と Comic Reader（~/Applications）だけにフォルダを出す
    cx.simulate_input("co");

    let folders: Vec<(String, Option<String>)> = view.update_in(cx, |v, window, _| {
        let s = v.state();
        (0..s.hits().len())
            .map(|i| {
                (
                    s.hit_name(&s.hits()[i]).to_string(),
                    v.row_text(i, window).folder,
                )
            })
            .filter(|(_, f)| f.is_some())
            .collect()
    });
    assert_eq!(
        folders,
        [
            (
                "カラーピッカー".to_string(),
                Some("/System/Applications/Utilities".to_string())
            ),
            (
                "Comic Reader".to_string(),
                Some("~/Applications".to_string())
            ),
        ]
    );
    // 一番上の Code Studio は /Applications の直下なので出さない
    cx.run_until_parked();
    assert!(shows(cx, "hit-1-folder"));
    assert!(!shows(cx, "hit-0-folder"));
}

#[gpui::test]
fn long_display_names_end_with_an_ellipsis_and_keep_the_file_name(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());
    // 本物の起動と同じ幅にする（テストの窓は広い）
    cx.simulate_resize(gpui::size(gpui::px(640.), gpui::px(440.)));

    cx.simulate_input("resizer");

    let (row, width, viewport) = view.update_in(cx, |v, window, _| {
        let row = v.row_text(0, window);
        let width = LauncherView::row_width(&row, window);
        (row, width, f32::from(window.viewport_size().width))
    });
    // 切った後の行（表示名・添えたファイル名・フォルダと、余白・間）が窓の幅に収まる
    assert!(width <= viewport, "{width} > {viewport}");
    let (name, highlights) = &row.name;
    assert!(name.ends_with('…'), "{name}");
    assert!(name.starts_with("画像をまとめて"), "{name}");
    // 強調は添えたファイル名の側に残る
    assert!(highlights.is_empty());
    assert_eq!(
        row.file_name,
        Some((
            "Batch Image Resizer.app".into(),
            std::iter::once(12..19).collect()
        ))
    );
    assert_eq!(row.folder.as_deref(), Some("/Applications/Graphics Tools"));
}

#[gpui::test]
fn short_display_names_are_not_cut(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());
    cx.simulate_resize(gpui::size(gpui::px(640.), gpui::px(440.)));

    cx.simulate_input("cal");

    let names: Vec<String> = view.update_in(cx, |v, window, _| {
        (0..v.state().hits().len())
            .map(|i| v.row_text(i, window).name.0)
            .collect()
    });
    assert_eq!(names, ["カレンダー", "計算機"]);
}

#[gpui::test]
fn hiragana_finds_katakana_names(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());

    cx.simulate_input("かれんだー");

    assert_eq!(shown(&view, cx), ["カレンダー"]);
}

#[gpui::test]
fn demo_scenarios_reach_their_screens(cx: &mut TestAppContext) {
    for (name, query, hits, opened) in [
        ("idle", "", FakeApps.apps().len(), None),
        ("filtered", "co", 0, None),
        ("initials", "vsc", 1, None),
        ("no-hits", "xyz", 0, None),
        ("pick", "so", 0, Some("ストップウォッチ")),
        ("kana", "すと", 0, None),
        ("japanese", "写真", 0, None),
        ("file-name", "cal", 0, None),
        ("long-name", "resizer", 1, None),
        ("frequent", "", FakeApps.apps().len(), None),
        ("frequent-filtered", "co", 0, None),
        ("calc", "(1200+34.5)*3", 0, None),
        ("calc-apps", "10-2", 1, None),
        ("calc-full-width", "（１２＋３）×４", 0, None),
        ("equals", "=2/3", 0, None),
        ("equals-error", "=12**3", 0, None),
        ("divide-zero", "100/(5-5)", 0, None),
        (
            "equals-long",
            "=1.2.3.4.5.6.7.8.9.10.11.12.13.14.15.16.17.18.19.20",
            0,
            None,
        ),
        ("calc-typing", "(1200+34", 0, None),
        ("copy", "(1200+34.5)*3", 0, None),
    ] {
        let opener = Rc::new(FakeOpener::default());
        let steps = launcher_demo::scenario(name).unwrap();
        let usage = launcher_demo::usage(name, std::time::SystemTime::now());
        let (view, vcx) =
            open_with_store(cx, opener.clone(), Rc::new(MemoryUsageStore::new(usage)));
        view.update_in(vcx, |v, window, cx| v.run_script(steps, window, cx));
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(20));
        vcx.run_until_parked();

        assert_eq!(input_text(&view, vcx), query, "{name}");
        let names = shown(&view, vcx);
        match name {
            // PR に載せる画面の並び。名前の先頭 → 単語の先頭 → 途中。
            // 「カラーピッカー」「計算機」「辞書」はファイル名（Color Picker・Calculator・Dictionary）で一致している
            "filtered" => assert_eq!(
                names,
                [
                    "Code Studio",
                    "カラーピッカー",
                    "Comic Reader",
                    "計算機",
                    "Clock Face",
                    "Music Composer",
                    "Vivid Slide Creator",
                    "辞書",
                    "Voice Memo Studio",
                ]
            ),
            // 何も打っていないとき、よく開く順に 5 件、その後に残りを名前の順
            "frequent" => assert_eq!(
                names[..6],
                [
                    "ターミナル",
                    "Code Studio",
                    "メモ",
                    "カラーピッカー",
                    "Clock Face",
                    "Comic Reader",
                ]
            ),
            // 「filtered」と同じ「co」。名前の先頭の段の中で、よく開く「Code Studio」「カラーピッカー」「Clock Face」が上に来る。
            // よく開く「ターミナル」は「co」に一致しないので出ない。下の段の並びは「filtered」と同じ
            "frequent-filtered" => assert_eq!(
                names,
                [
                    "Code Studio",
                    "カラーピッカー",
                    "Clock Face",
                    "Comic Reader",
                    "計算機",
                    "Music Composer",
                    "Vivid Slide Creator",
                    "辞書",
                    "Voice Memo Studio",
                ]
            ),
            // ひらがなの「すと」で、カタカナの名前の先頭 → 途中
            "kana" => assert_eq!(names, ["ストップウォッチ", "テキストエディット"]),
            "japanese" => assert_eq!(names, ["写真アルバム", "写真ビューア"]),
            "file-name" => assert_eq!(names, ["カレンダー", "計算機"]),
            "pick" => assert_eq!(
                names,
                [
                    "Sound Mixer",
                    "ストップウォッチ",
                    "Code Studio",
                    "Voice Memo Studio",
                    "Vivid Slide Creator",
                    "Music Composer",
                ]
            ),
            _ => assert_eq!(names.len(), hits, "{name}"),
        }
        let expected: Vec<String> = opened.into_iter().map(String::from).collect();
        assert_eq!(opener.opened(), expected, "{name}");
        if opened.is_some() {
            view.read_with(vcx, |v, _| {
                assert!(matches!(v.notice(), Some(Notice::Opened(_))));
            });
        }
    }
    assert!(launcher_demo::scenario("unknown").is_none());
}

#[gpui::test]
fn reset_clears_the_query_and_notice_and_reloads_the_apps(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::new(FakeOpener::failing()));
    cx.simulate_input("mail");
    cx.simulate_keystrokes("enter");
    assert!(view.read_with(cx, |v, _| v.notice().is_some()));

    // 常駐中に新しいアプリを入れた
    let mut apps = FakeApps.apps();
    apps.push(AppEntry::new(
        "Zebra Notes",
        "/Applications/Zebra Notes.app",
    ));
    view.update(cx, |v, cx| v.reset(apps, cx));

    assert_eq!(input_text(&view, cx), "");
    assert_eq!(view.read_with(cx, |v, _| v.notice().cloned()), None);
    assert_eq!(selected(&view, cx).as_deref(), Some("Clock Face"));
    cx.simulate_input("zebra");
    assert_eq!(shown(&view, cx), ["Zebra Notes"]);
}

#[gpui::test]
fn frequent_apps_come_first_under_a_heading(cx: &mut TestAppContext) {
    let usage = launcher_demo::usage("frequent", std::time::SystemTime::now());
    let (view, cx) = open_with_store(cx, Rc::default(), Rc::new(MemoryUsageStore::new(usage)));

    assert_eq!(view.read_with(cx, |v, _| v.state().frequent_count()), 5);
    assert_eq!(selected(&view, cx).as_deref(), Some("ターミナル"));
    assert!(shows(cx, "section-frequent"));
    assert!(shows(cx, "section-rest"));
    // 見出しの下に、よく使うアプリの行がある
    let heading = cx.debug_bounds("section-frequent").unwrap();
    let first = cx.debug_bounds("hit-0").unwrap();
    assert!(heading.bottom() <= first.top());
    let rest = cx.debug_bounds("section-rest").unwrap();
    assert!(cx.debug_bounds("hit-4").unwrap().bottom() <= rest.top());
    assert!(rest.bottom() <= cx.debug_bounds("hit-5").unwrap().top());
}

#[gpui::test]
fn no_heading_without_records(cx: &mut TestAppContext) {
    let (_, cx) = open(cx, Rc::default());
    assert!(!shows(cx, "section-frequent"));
    assert!(!shows(cx, "section-rest"));
}

#[gpui::test]
fn opening_an_app_records_and_saves_it(cx: &mut TestAppContext) {
    let store = Rc::new(MemoryUsageStore::default());
    let (_, cx) = open_with_store(cx, Rc::default(), store.clone());

    cx.simulate_input("sound");
    cx.simulate_keystrokes("enter");

    assert_eq!(store.saves(), 1);
    let path = FakeApps
        .apps()
        .into_iter()
        .find(|a| a.name == "Sound Mixer")
        .unwrap()
        .path;
    assert_eq!(store.saved().get(&path).unwrap().count, 1);
}

#[gpui::test]
fn failing_to_open_records_nothing(cx: &mut TestAppContext) {
    let store = Rc::new(MemoryUsageStore::default());
    let (_, cx) = open_with_store(cx, Rc::new(FakeOpener::failing()), store.clone());

    cx.simulate_input("sound");
    cx.simulate_keystrokes("enter");

    assert_eq!(store.saves(), 0);
    assert!(store.saved().is_empty());
}

#[gpui::test]
fn a_broken_record_file_still_opens_and_is_rewritten(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = FileUsageStore::new(dir.path());
    std::fs::create_dir_all(file.path().parent().unwrap()).unwrap();
    std::fs::write(file.path(), "{ broken").unwrap();
    let path = file.path().to_path_buf();

    let (view, cx) = open_with_store(cx, Rc::default(), Rc::new(file));

    // 記録が無いときと同じ、名前の順の一覧で開く
    assert_eq!(shown(&view, cx).len(), FakeApps.apps().len());
    assert_eq!(selected(&view, cx).as_deref(), Some("Clock Face"));
    assert!(!shows(cx, "section-frequent"));

    cx.simulate_input("sound");
    cx.simulate_keystrokes("enter");

    // 壊れたファイルは、開いたアプリ 1 件の記録で置き換わる
    let usage = FileUsageStore::at(path).load().unwrap();
    assert_eq!(usage.len(), 1);
}

#[gpui::test]
fn reset_reloads_the_records_so_the_last_opened_app_comes_first(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx) = open_with_store(cx, Rc::default(), Rc::new(FileUsageStore::new(dir.path())));
    assert!(!shows(cx, "section-frequent"));

    cx.simulate_input("sound");
    cx.simulate_keystrokes("enter");
    // 常駐では画面を作り直さず、出し直すときに reset する
    view.update(cx, |v, cx| v.reset(FakeApps.apps(), cx));

    assert_eq!(selected(&view, cx).as_deref(), Some("Sound Mixer"));
    assert!(shows(cx, "section-frequent"));
}

/// 一番上の、計算式の答えの行に出している文字
fn calc_text(view: &Entity<LauncherView>, cx: &mut VisualTestContext) -> Option<String> {
    use ::launcher::calc::CalcRow;
    view.read_with(cx, |v, _| {
        v.state().calc().map(|row| match row {
            CalcRow::Answer(a) => format!("= {}", a.shown),
            CalcRow::Problem(e) => e.to_string(),
        })
    })
}

#[gpui::test]
fn an_expression_shows_the_answer_above_the_apps(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());

    cx.simulate_input("10-2");

    assert_eq!(calc_text(&view, cx).as_deref(), Some("= 8"));
    assert!(shows(cx, "calc"));
    // アプリの候補は答えの行の下に今までどおり並ぶ
    assert_eq!(shown(&view, cx), ["Interval Timer 10-2"]);
    let (calc, app) = (
        cx.debug_bounds("calc").unwrap(),
        cx.debug_bounds("hit-0").unwrap(),
    );
    assert!(calc.bottom() <= app.top(), "答えの行がアプリの候補より上");
    // 答えの行を選んでいる。↓ でアプリへ移れる
    assert_eq!(
        view.read_with(cx, |v, _| v.state().selected_index()),
        Some(0)
    );
    assert_eq!(selected(&view, cx), None);
    cx.simulate_keystrokes("down");
    assert_eq!(selected(&view, cx).as_deref(), Some("Interval Timer 10-2"));
}

#[gpui::test]
fn enter_on_the_answer_copies_it_and_says_so(cx: &mut TestAppContext) {
    let opener = Rc::new(FakeOpener::default());
    let clipboard = Rc::new(FakePasteboard::default());
    let (view, cx) = open_with_clipboard(cx, opener.clone(), clipboard.clone());
    let events = events(&view, cx);

    cx.simulate_input("(1200+34.5)*3");
    assert_eq!(calc_text(&view, cx).as_deref(), Some("= 3,703.5"));
    cx.simulate_keystrokes("enter");

    // 貼り付けた先で数として読めるよう、「,」を付けずに入れる
    assert_eq!(clipboard.content().as_deref(), Some("3703.5"));
    assert!(opener.opened().is_empty());
    assert_eq!(
        view.read_with(cx, |v, _| v.notice().cloned()),
        Some(Notice::Copied("3703.5".into()))
    );
    assert!(shows(cx, "launcher-notice"));
    // 常駐の側が画面を隠せるよう、用が済んだことを知らせる
    assert_eq!(*events.borrow(), [ScreenEvent::Done]);
}

#[gpui::test]
fn clicking_the_answer_copies_it(cx: &mut TestAppContext) {
    let clipboard = Rc::new(FakePasteboard::default());
    let (_view, cx) = open_with_clipboard(cx, Rc::default(), clipboard.clone());

    cx.simulate_input("２＊（３＋４）");
    let row = cx.debug_bounds("calc").unwrap();
    cx.simulate_click(row.center(), gpui::Modifiers::none());

    assert_eq!(clipboard.content().as_deref(), Some("14"));
}

#[gpui::test]
fn equals_prefix_hides_the_apps_and_says_what_cannot_be_read(cx: &mut TestAppContext) {
    let clipboard = Rc::new(FakePasteboard::default());
    let (view, cx) = open_with_clipboard(cx, Rc::default(), clipboard.clone());
    let events = events(&view, cx);

    cx.simulate_input("=10");
    assert_eq!(calc_text(&view, cx).as_deref(), Some("= 10"));
    // 「10」はアプリ「Interval Timer 10-2」にも一致するが、「=」で始めたのでアプリは出さない
    assert!(shown(&view, cx).is_empty());
    assert!(!shows(cx, "no-hits"));

    cx.simulate_input("**3");
    assert_eq!(
        calc_text(&view, cx).as_deref(),
        Some("5 文字目の「*」の前に数がありません")
    );
    // 答えが無いので、Enter では何も入れず、画面も隠さない
    cx.simulate_keystrokes("enter");
    assert_eq!(clipboard.content(), None);
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn dividing_by_zero_says_so_instead_of_an_answer(cx: &mut TestAppContext) {
    let clipboard = Rc::new(FakePasteboard::default());
    let (view, cx) = open_with_clipboard(cx, Rc::default(), clipboard.clone());

    cx.simulate_input("100/(5-5)");

    assert_eq!(calc_text(&view, cx).as_deref(), Some("0 では割れません"));
    cx.simulate_keystrokes("enter");
    assert_eq!(clipboard.content(), None);
}

#[gpui::test]
fn app_names_and_half_typed_expressions_show_no_answer_row(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());

    cx.simulate_input("1+");
    assert_eq!(calc_text(&view, cx), None);
    // 消してアプリの名前を打つ
    cx.simulate_keystrokes("backspace backspace");
    cx.simulate_input("mail");
    assert_eq!(calc_text(&view, cx), None);
    assert_eq!(selected(&view, cx).as_deref(), Some("メール"));
}

#[gpui::test]
fn a_half_typed_expression_says_the_answer_will_come(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());

    cx.simulate_input("(1200+34");

    // 打ちかけの式には答えの行を出さず、アプリが無いことの代わりに、続きを打てば答えが出ることを伝える
    assert_eq!(calc_text(&view, cx), None);
    assert!(shows(cx, "no-hits"));
    let (text, _) = view.read_with(cx, |v, _| v.empty_text());
    assert_eq!(text.as_ref(), "計算式の続きを打つと、ここに答えが出ます");

    // アプリの名前で見つからないときは、今までどおり
    cx.simulate_input("xyz");
    let (text, _) = view.read_with(cx, |v, _| v.empty_text());
    assert_eq!(text.as_ref(), "「(1200+34xyz」に一致するアプリはありません");
}

#[gpui::test]
fn long_problems_are_cut_with_an_ellipsis_to_fit_the_row(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, Rc::default());
    cx.simulate_resize(gpui::size(gpui::px(640.), gpui::px(440.)));

    // 「=」の後の長い読めない数。知らせ全体は 640px の行に収まらない
    cx.simulate_input("=1.2.3.4.5.6.7.8.9.10.11.12.13.14.15.16.17.18.19.20");
    let (line, _) = view
        .update_in(cx, |v, window, _| v.calc_line(window))
        .unwrap();
    assert!(line.starts_with("2 文字目からの「1.2.3"), "{line}");
    assert!(line.ends_with('…'), "{line}");

    // 短い答えは切らない
    cx.simulate_input("+");
    cx.simulate_keystrokes("cmd-a backspace");
    cx.simulate_input("=1+2");
    let (line, _) = view
        .update_in(cx, |v, window, _| v.calc_line(window))
        .unwrap();
    assert_eq!(line, "= 3");
}
