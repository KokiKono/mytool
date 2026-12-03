//! 起動の可否の判定と、起動したときの印の残し方。OS には触らず、[`MemoryHost`] と [`MemoryLaunchStore`] で確かめる。

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::host::MemoryHost;
use crate::marks::{Marks, MemoryLaunchStore};
use crate::*;

const HOME: &str = "/home/demo";
const SETTINGS: &str = "/home/demo/Library/Application Support/mytool/hootl/settings.json";
const REPO: &str = "/home/demo/src/mytool";
const CONDITIONS: &str =
    "/home/demo/Library/Application Support/mytool/requests/conditions-20261202-031500Z.md";

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

/// 設定・スクリプト・条件書がそろった状態
fn ready() -> (Rc<MemoryHost>, Rc<MemoryLaunchStore>) {
    let host = Rc::new(MemoryHost::default());
    host.put(SETTINGS, r#"{ "repo": "~/src/mytool" }"#);
    host.touch(Path::new(REPO).join(SCRIPT));
    host.touch(CONDITIONS);
    (host, Rc::new(MemoryLaunchStore::default()))
}

fn runs(host: &Rc<MemoryHost>, store: &Rc<MemoryLaunchStore>) -> Runs {
    let (runs, error) = Runs::new(
        SETTINGS.into(),
        Some(HOME.into()),
        host.clone(),
        Box::new(store.clone()),
    );
    assert!(error.is_none());
    runs
}

fn expected_launch() -> Launch {
    Launch {
        repo: REPO.into(),
        script: Path::new(REPO).join("scripts/hootl.sh"),
        conditions: CONDITIONS.into(),
        base: "main".into(),
    }
}

#[test]
fn runs_the_script_in_the_repo_from_main() {
    let (host, store) = ready();
    let mut runs = runs(&host, &store);

    let launch = runs.check(Path::new(CONDITIONS)).unwrap();
    assert_eq!(launch, expected_launch());
    assert_eq!(
        launch.command_label(),
        "scripts/hootl.sh conditions-20261202-031500Z.md main"
    );
    // 確かめるだけでは起動しない
    assert!(host.spawned().is_empty());

    let launched = runs.launch(&launch, at(1_000)).unwrap();
    assert!(launched.save_error.is_none());
    assert_eq!(host.spawned(), vec![expected_launch()]);
    assert_eq!(runs.launched_at(Path::new(CONDITIONS)), Some(at(1_000)));
    assert_eq!(store.saves(), 1);
}

#[test]
fn without_settings_it_tells_where_to_write_the_repo() {
    let (host, store) = ready();
    host.remove(Path::new(SETTINGS));
    let runs = runs(&host, &store);

    let blocked = runs.check(Path::new(CONDITIONS)).unwrap_err();
    assert_eq!(
        blocked,
        Blocked::NoRepo {
            settings: SETTINGS.into()
        }
    );
    let text = blocked.explain(Some(Path::new(HOME)));
    assert_eq!(
        text.headline,
        "回を起動する前に、リポジトリの置き場を設定してください。"
    );
    // どこに: 設定ファイルの場所。何を: repo の書き方の例
    assert_eq!(
        text.steps[0].code.as_deref(),
        Some("~/Library/Application Support/mytool/hootl/settings.json")
    );
    assert_eq!(
        text.steps[1].code.as_deref(),
        Some(r#"{ "repo": "~/src/mytool" }"#)
    );
    assert!(text.steps[2].text.contains("⌘R"));

    // 設定ファイルはあるが repo が無いときも同じ
    host.put(SETTINGS, "{}");
    assert_eq!(
        runs.check(Path::new(CONDITIONS)),
        Err(Blocked::NoRepo {
            settings: SETTINGS.into()
        })
    );
}

#[test]
fn a_broken_settings_file_says_why() {
    let (host, store) = ready();
    host.put(SETTINGS, r#"{ "repo": "src/mytool" }"#);
    let runs = runs(&host, &store);
    let blocked = runs.check(Path::new(CONDITIONS)).unwrap_err();
    assert_eq!(
        blocked,
        Blocked::BadSettings {
            settings: SETTINGS.into(),
            reason: "「repo」の src/mytool は、絶対パスか ~/ から書く".into()
        }
    );
    assert_eq!(
        blocked.explain(Some(Path::new(HOME))).headline,
        "設定ファイルを読めません: 「repo」の src/mytool は、絶対パスか ~/ から書く"
    );
}

#[test]
fn a_repo_without_the_script_is_blocked() {
    let (host, store) = ready();
    host.remove(&Path::new(REPO).join(SCRIPT));
    let runs = runs(&host, &store);
    let blocked = runs.check(Path::new(CONDITIONS)).unwrap_err();
    assert_eq!(
        blocked,
        Blocked::NoScript {
            settings: SETTINGS.into(),
            repo: REPO.into()
        }
    );
    let text = blocked.explain(Some(Path::new(HOME)));
    assert_eq!(
        text.headline,
        "リポジトリの置き場に scripts/hootl.sh がありません。"
    );
    assert_eq!(text.steps[0].code.as_deref(), Some("~/src/mytool"));
    assert_eq!(
        text.steps[1].code.as_deref(),
        Some("~/Library/Application Support/mytool/hootl/settings.json")
    );
}

#[test]
fn a_vanished_conditions_file_is_blocked() {
    let (host, store) = ready();
    host.remove(Path::new(CONDITIONS));
    let runs = runs(&host, &store);
    let blocked = runs.check(Path::new(CONDITIONS)).unwrap_err();
    assert_eq!(
        blocked,
        Blocked::NoConditions {
            conditions: CONDITIONS.into()
        }
    );
    let text = blocked.explain(Some(Path::new(HOME)));
    assert_eq!(
        text.steps[0].code.as_deref(),
        Some("~/Library/Application Support/mytool/requests/conditions-20261202-031500Z.md")
    );
}

#[test]
fn a_failed_spawn_leaves_no_mark() {
    let (host, store) = ready();
    host.fail_spawn(true);
    let mut runs = runs(&host, &store);
    let launch = runs.check(Path::new(CONDITIONS)).unwrap();
    assert!(runs.launch(&launch, at(1_000)).is_err());
    assert_eq!(runs.launched_at(Path::new(CONDITIONS)), None);
    assert_eq!(store.saves(), 0);
}

#[test]
fn a_mark_that_cannot_be_saved_still_counts_as_launched() {
    let (host, store) = ready();
    store.fail_save(true);
    let mut runs = runs(&host, &store);
    let launch = runs.check(Path::new(CONDITIONS)).unwrap();
    let launched = runs.launch(&launch, at(1_000)).unwrap();
    assert!(launched.save_error.is_some());
    // 回は起動したので、このアプリを閉じるまでは印を出す
    assert_eq!(host.spawned().len(), 1);
    assert_eq!(runs.launched_at(Path::new(CONDITIONS)), Some(at(1_000)));
}

#[test]
fn marks_saved_before_are_shown_after_a_restart() {
    let (host, _) = ready();
    let mut before = Marks::default();
    before.record(Path::new(CONDITIONS), at(500));
    let store = Rc::new(MemoryLaunchStore::with(before));
    let mut runs = runs(&host, &store);
    assert_eq!(runs.launched_at(Path::new(CONDITIONS)), Some(at(500)));

    // もう一度起動すると時刻が新しくなり、保存した印も変わる
    let launch = runs.check(Path::new(CONDITIONS)).unwrap();
    runs.launch(&launch, at(900)).unwrap();
    assert_eq!(store.saved().get(Path::new(CONDITIONS)), Some(at(900)));
}

#[test]
fn an_unreadable_mark_file_starts_empty_and_says_why() {
    struct Broken;
    impl marks::LaunchStore for Broken {
        fn load(&self) -> std::io::Result<Marks> {
            Err(std::io::Error::other("壊れている"))
        }
        fn save(&self, _: &Marks) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (host, _) = ready();
    let (runs, error) = Runs::new(SETTINGS.into(), None, host, Box::new(Broken));
    assert_eq!(error.unwrap().to_string(), "壊れている");
    assert_eq!(runs.launched_at(Path::new(CONDITIONS)), None);
}

#[test]
fn paths_under_home_start_with_a_tilde() {
    let home = Some(Path::new(HOME));
    assert_eq!(tilde(Path::new("/home/demo/src/x"), home), "~/src/x");
    assert_eq!(tilde(Path::new("/home/demo"), home), "~");
    assert_eq!(tilde(Path::new("/home/demo2/x"), home), "/home/demo2/x");
    assert_eq!(tilde(&PathBuf::from("/opt/x"), None), "/opt/x");
}
