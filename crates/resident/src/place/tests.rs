use super::*;

/// 主の画面。幅 1440・高さ 900 の作り物
fn main_display() -> Display {
    Display::new("main", 1440.0, 900.0)
}

/// 横に並べた外付けの画面。幅 1920・高さ 1080 の作り物
fn external() -> Display {
    Display::new("external", 1920.0, 1080.0)
}

fn saved(display: &str, x: f32, y: f32, w: f32, h: f32) -> Saved {
    Saved {
        display: display.into(),
        rect: Rect::new(x, y, w, h),
    }
}

fn placed(display: &str, x: f32, y: f32, w: f32, h: f32) -> Placement {
    Placement {
        display: display.into(),
        rect: Rect::new(x, y, w, h),
    }
}

#[test]
fn first_time_compose_is_centered_on_the_main_display() {
    // 760×640 を 1440×900 の真ん中に: x = (1440 - 760) / 2 = 340、y = (900 - 640) / 2 = 130
    let p = place(
        Screen::Compose,
        None,
        &[main_display()],
        &main_display(),
        (760.0, 640.0),
    );
    assert_eq!(p, placed("main", 340.0, 130.0, 760.0, 640.0));
}

#[test]
fn first_time_launcher_and_history_sit_high_like_spotlight() {
    // 上と下の余白を 1 : 3 にする。ランチャー 640×440: 余白 900 - 440 = 460 の 1/4 で y = 115
    let launcher = place(
        Screen::Launcher,
        None,
        &[main_display()],
        &main_display(),
        (640.0, 440.0),
    );
    assert_eq!(launcher, placed("main", 400.0, 115.0, 640.0, 440.0));
    // クリップボード履歴 640×560: 余白 340 の 1/4 で y = 85
    let history = place(
        Screen::Clipboard,
        None,
        &[main_display()],
        &main_display(),
        (640.0, 560.0),
    );
    assert_eq!(history, placed("main", 400.0, 85.0, 640.0, 560.0));
    // どちらも、真ん中に置いたとき（y = 230・170）より上にある
    assert!(launcher.rect.y < (900.0 - 440.0) / 2.0);
    assert!(history.rect.y < (900.0 - 560.0) / 2.0);
}

#[test]
fn first_time_on_a_display_smaller_than_the_window_shrinks_to_fit() {
    // 高さ 600 の画面に 640 の要望入力画面: 高さを 600 に縮めて y = 0
    let small = Display::new("small", 1024.0, 600.0);
    let p = place(
        Screen::Compose,
        None,
        std::slice::from_ref(&small),
        &small,
        (760.0, 640.0),
    );
    assert_eq!(p, placed("small", 132.0, 0.0, 760.0, 600.0));
}

#[test]
fn saved_place_that_fits_is_used_as_is() {
    let s = saved("external", 1200.0, 300.0, 700.0, 500.0);
    let p = place(
        Screen::Clipboard,
        Some(&s),
        &[main_display(), external()],
        &main_display(),
        (640.0, 560.0),
    );
    assert_eq!(p, placed("external", 1200.0, 300.0, 700.0, 500.0));
}

#[test]
fn saved_place_on_a_detached_display_goes_to_the_center_of_the_main_display() {
    // 外付けの画面を外した後。覚えた大きさ 700×500 のまま、1440×900 の真ん中: x = 370、y = 200
    let s = saved("external", 1200.0, 300.0, 700.0, 500.0);
    let p = place(
        Screen::Launcher,
        Some(&s),
        &[main_display()],
        &main_display(),
        (640.0, 440.0),
    );
    assert_eq!(p, placed("main", 370.0, 200.0, 700.0, 500.0));
}

#[test]
fn saved_place_entirely_off_its_display_goes_to_the_center_of_the_main_display() {
    // 解像度を下げた後など、覚えた位置（x = 1500）が今の画面（幅 1440）と重ならない
    let s = saved("main", 1500.0, 100.0, 600.0, 400.0);
    let p = place(
        Screen::Compose,
        Some(&s),
        &[main_display()],
        &main_display(),
        (760.0, 640.0),
    );
    assert_eq!(p, placed("main", 420.0, 250.0, 600.0, 400.0));
}

#[test]
fn saved_place_partly_off_the_display_is_pulled_inside() {
    // 右下へ 200 ずつはみ出していた 640×440: 右端・下端がそろうよう x = 1440 - 640 = 800、y = 900 - 440 = 460
    let s = saved("main", 1000.0, 660.0, 640.0, 440.0);
    let p = place(
        Screen::Launcher,
        Some(&s),
        &[main_display()],
        &main_display(),
        (640.0, 440.0),
    );
    assert_eq!(p, placed("main", 800.0, 460.0, 640.0, 440.0));

    // 左上へはみ出していたら、左上の角を画面の角に寄せる
    let s = saved("main", -100.0, -30.0, 640.0, 440.0);
    let p = place(
        Screen::Launcher,
        Some(&s),
        &[main_display()],
        &main_display(),
        (640.0, 440.0),
    );
    assert_eq!(p, placed("main", 0.0, 0.0, 640.0, 440.0));
}

#[test]
fn saved_size_larger_than_the_display_is_shrunk_then_pulled_inside() {
    // 外付けの画面で 1800×1000 に広げた後、その画面の解像度を 1440×900 に下げた
    let s = saved("external", 50.0, 40.0, 1800.0, 1000.0);
    let smaller = Display::new("external", 1440.0, 900.0);
    let p = place(
        Screen::Compose,
        Some(&s),
        &[main_display(), smaller],
        &main_display(),
        (760.0, 640.0),
    );
    assert_eq!(p, placed("external", 0.0, 0.0, 1440.0, 900.0));
}

#[test]
fn unusable_saved_sizes_fall_back_to_the_first_time_place() {
    let first = place(
        Screen::Launcher,
        None,
        &[main_display()],
        &main_display(),
        (640.0, 440.0),
    );
    for bad in [
        saved("main", 10.0, 10.0, 0.0, 300.0),
        saved("main", 10.0, 10.0, 300.0, -5.0),
        saved("main", 10.0, 10.0, MIN_SIZE - 1.0, 300.0),
        saved("main", f32::NAN, 10.0, 640.0, 440.0),
        saved("main", 10.0, f32::INFINITY, 640.0, 440.0),
    ] {
        let p = place(
            Screen::Launcher,
            Some(&bad),
            &[main_display()],
            &main_display(),
            (640.0, 440.0),
        );
        assert_eq!(p, first, "{bad:?}");
    }
}

#[test]
fn places_round_trip_through_text() {
    let mut places = Places::default();
    places.set(Screen::Compose, saved("main", 12.5, 30.0, 760.0, 640.0));
    places.set(
        Screen::Launcher,
        saved("ABC-123", -200.0, 15.0, 640.0, 440.0),
    );
    let text = places.to_text();
    assert_eq!(
        text,
        "compose\tmain\t12.5\t30\t760\t640\nlauncher\tABC-123\t-200\t15\t640\t440\n"
    );
    assert_eq!(Places::from_text(&text), places);
}

#[test]
fn broken_lines_are_skipped_and_only_those_screens_are_forgotten() {
    let text = "compose\tmain\t1\t2\t760\t640\n\
                clipboard\tmain\tx\t2\t640\t560\n\
                launcher\tmain\t1\t2\n\
                unknown\tmain\t1\t2\t3\t4\n\
                \u{0}\u{1}garbage\n";
    let places = Places::from_text(text);
    assert_eq!(
        places.get(Screen::Compose),
        Some(&saved("main", 1.0, 2.0, 760.0, 640.0))
    );
    assert_eq!(places.get(Screen::Clipboard), None);
    assert_eq!(places.get(Screen::Launcher), None);
}

#[test]
fn file_store_saves_and_loads_back_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut places = Places::default();
    places.set(Screen::Clipboard, saved("main", 100.0, 50.0, 640.0, 560.0));
    FilePlaceStore::new(dir.path()).save(&places).unwrap();
    // 起動し直したつもりで、別の値から読み直す
    let store = FilePlaceStore::new(dir.path());
    assert_eq!(store.path(), dir.path().join("windows.tsv"));
    assert_eq!(store.load(), places);
}

#[test]
fn file_store_creates_the_data_dir() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("not/yet");
    let mut places = Places::default();
    places.set(Screen::Compose, saved("main", 1.0, 2.0, 760.0, 640.0));
    FilePlaceStore::new(&data).save(&places).unwrap();
    assert_eq!(FilePlaceStore::new(&data).load(), places);
}

#[test]
fn file_store_without_a_file_remembers_nothing() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(FilePlaceStore::new(dir.path()).load(), Places::default());
}

#[test]
fn file_store_with_a_broken_file_remembers_nothing_and_screens_open_at_first_place() {
    let dir = tempfile::tempdir().unwrap();
    let store = FilePlaceStore::new(dir.path());
    // 文字として読めないバイト列
    fs::write(store.path(), [0xff, 0xfe, 0x00, 0x80]).unwrap();
    let places = store.load();
    assert_eq!(places, Places::default());
    let p = place(
        Screen::Launcher,
        places.get(Screen::Launcher),
        &[main_display()],
        &main_display(),
        (640.0, 440.0),
    );
    assert_eq!(p, placed("main", 400.0, 115.0, 640.0, 440.0));
}

#[test]
fn memory_store_keeps_what_was_saved() {
    let store = MemoryPlaceStore::default();
    let mut places = Places::default();
    places.set(Screen::Launcher, saved("main", 5.0, 6.0, 640.0, 440.0));
    store.save(&places).unwrap();
    assert_eq!(store.load(), places);
    assert_eq!(store.text(), "launcher\tmain\t5\t6\t640\t440\n");
}

#[test]
fn content_rect_keeps_the_size_from_growing_by_the_title_bar() {
    // 中身 640×440 で開いた窓は、タイトルバー 28 を足した枠 640×468 として読める
    let opened = Rect::new(400.0, 115.0, 640.0, 440.0);
    let frame = Rect::new(opened.x, opened.y, opened.w, opened.h + 28.0);
    let saved = content_rect(frame, (frame.w, frame.h), (opened.w, opened.h));
    // 覚えるのは開いたときと同じ四角。出し直しを何度繰り返しても伸びない
    assert_eq!(saved, opened);
}

#[test]
fn content_rect_without_chrome_is_the_frame_itself() {
    let frame = Rect::new(10.0, 20.0, 300.0, 200.0);
    assert_eq!(content_rect(frame, (300.0, 200.0), (300.0, 200.0)), frame);
}
