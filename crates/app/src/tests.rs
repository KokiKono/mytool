use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use futures::channel::oneshot;
use futures::future::BoxFuture;
use gpui::{Entity, EntityInputHandler, TestAppContext, VisualTestContext};
use request::place::FileOpener;
use request::store::{RequestStore, Store};
use request::{Ask, AskError, Notice, Pending, Reply, Role, prompt};

use crate::asker::Asker;
use crate::composer::Composer;
use crate::demo::{Behavior, ScriptedAssistant};

type Answer = oneshot::Sender<Result<Reply, AskError>>;

/// 返答を届ける時機をテストが決める偽の AI。届けたら `run_until_parked` で画面まで進む。
#[derive(Default)]
pub(crate) struct GatedAsker {
    waiting: RefCell<Vec<(Ask, Answer)>>,
}

impl GatedAsker {
    pub(crate) fn asked(&self) -> Vec<Ask> {
        self.waiting
            .borrow()
            .iter()
            .map(|(a, _)| a.clone())
            .collect()
    }

    pub(crate) fn respond(&self, result: Result<Reply, AskError>) {
        let (_, tx) = self.waiting.borrow_mut().remove(0);
        tx.send(result).unwrap();
    }
}

impl Asker for GatedAsker {
    fn ask(&self, ask: Ask) -> BoxFuture<'static, Result<Reply, AskError>> {
        let (tx, rx) = oneshot::channel();
        self.waiting.borrow_mut().push((ask, tx));
        Box::pin(async move { rx.await.unwrap() })
    }
}

/// 保存に必ず失敗する保存先。
struct BrokenStore;

impl Store for BrokenStore {
    fn save(&self, _: &str) -> io::Result<PathBuf> {
        Err(io::Error::other("ディスクがいっぱい"))
    }
}

pub(crate) fn open_with(
    cx: &mut TestAppContext,
    asker: Rc<dyn Asker>,
    store: Box<dyn Store>,
) -> (Entity<Composer>, &mut VisualTestContext) {
    cx.update(crate::composer::bind_keys);
    let (composer, cx) = cx.add_window_view(|window, cx| {
        let composer = Composer::new(asker, store, cx);
        composer.focus_input(window, cx);
        composer
    });
    cx.run_until_parked();
    (composer, cx)
}

pub(crate) fn open<'a>(
    cx: &'a mut TestAppContext,
    asker: Rc<dyn Asker>,
    data_dir: &Path,
) -> (Entity<Composer>, &'a mut VisualTestContext) {
    open_with(cx, asker, Box::new(RequestStore::new(data_dir)))
}

pub(crate) fn input_text(composer: &Entity<Composer>, cx: &mut VisualTestContext) -> String {
    composer.read_with(cx, |c, cx| c.input().read(cx).text().to_string())
}

fn reply(text: &'static str) -> Behavior {
    Behavior::Reply(text)
}

#[gpui::test]
fn starts_with_an_empty_focused_input(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (composer, cx) = open(cx, Rc::new(ScriptedAssistant::new(vec![])), tmp.path());

    cx.simulate_input("abc");

    assert_eq!(input_text(&composer, cx), "abc");
    composer.read_with(cx, |c, _| assert!(c.conversation().messages().is_empty()));
}

#[gpui::test]
fn enter_adds_a_newline_and_cmd_enter_sends(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Rc::new(ScriptedAssistant::new(vec![reply("返答")]));
    let (composer, cx) = open(cx, fake.clone(), tmp.path());

    cx.simulate_input("ab");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("cd");
    assert_eq!(input_text(&composer, cx), "ab\ncd");
    assert!(fake.asked().is_empty());

    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();

    assert_eq!(fake.asked()[0].prompt, "ab\ncd");
    assert_eq!(input_text(&composer, cx), "");
    composer.read_with(cx, |c, _| {
        let log: Vec<_> = c
            .conversation()
            .messages()
            .iter()
            .map(|m| (m.role, m.text.clone()))
            .collect();
        assert_eq!(
            log,
            [
                (Role::User, "ab\ncd".into()),
                (Role::Assistant, "返答".into())
            ]
        );
    });
}

#[gpui::test]
fn enter_while_composing_neither_sends_nor_adds_a_newline(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Rc::new(ScriptedAssistant::new(vec![reply("返答")]));
    let (composer, cx) = open(cx, fake.clone(), tmp.path());
    let input = composer.read_with(cx, |c, _| c.input().clone());

    // IME が変換中の文字を置いた状態
    cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "にほん", None, window, cx)
        })
    });
    cx.simulate_keystrokes("enter");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();

    assert_eq!(input_text(&composer, cx), "にほん");
    assert!(fake.asked().is_empty());

    // IME が確定した後は、Enter で改行が入る
    cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_text_in_range(None, "日本", window, cx)
        })
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(input_text(&composer, cx), "日本\n");
}

#[gpui::test]
fn shows_waiting_and_keeps_accepting_input_until_the_reply_arrives(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Rc::new(GatedAsker::default());
    let (composer, cx) = open(cx, fake.clone(), tmp.path());

    cx.simulate_input("要望");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
    assert_eq!(fake.asked().len(), 1);

    // 返答はまだ来ていない。そのあいだも入力欄は打てる
    composer.read_with(cx, |c, _| {
        assert_eq!(c.conversation().pending(), Some(Pending::Reply))
    });
    cx.simulate_input("次の文");
    assert_eq!(input_text(&composer, cx), "次の文");

    fake.respond(Ok(Reply {
        text: "質問です".into(),
        session_id: "s-1".into(),
    }));
    cx.run_until_parked();

    composer.read_with(cx, |c, _| {
        let last = c.conversation().messages().last().unwrap();
        assert_eq!((last.role, &*last.text), (Role::Assistant, "質問です"));
    });
    assert_eq!(input_text(&composer, cx), "次の文");
}

#[gpui::test]
fn failure_puts_the_sent_text_before_what_was_typed_while_waiting(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Rc::new(GatedAsker::default());
    let (composer, cx) = open(cx, fake.clone(), tmp.path());

    cx.simulate_input("送った文");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
    cx.simulate_input("書き足した文");

    fake.respond(Err(AskError::TimedOut(std::time::Duration::from_millis(
        300,
    ))));
    cx.run_until_parked();

    assert_eq!(input_text(&composer, cx), "送った文\n書き足した文");
    composer.read_with(cx, |c, _| {
        assert!(
            matches!(c.conversation().notice(), Some(Notice::Error(m)) if m.contains("0.3 秒"))
        );
    });
}

#[gpui::test]
fn second_message_resumes_the_first_session(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Rc::new(ScriptedAssistant::new(vec![reply("一"), reply("二")]));
    let (_, cx) = open(cx, fake.clone(), tmp.path());

    cx.simulate_input("最初");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
    cx.simulate_input("続き");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();

    let asked = fake.asked();
    assert_eq!(asked[0].resume, None);
    assert_eq!(asked[1].resume.as_deref(), Some("fake-session-1"));
}

#[gpui::test]
fn failure_shows_an_error_and_puts_the_text_back(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Rc::new(ScriptedAssistant::new(vec![Behavior::Fail(
        AskError::NotFound("claude".into()),
    )]));
    let (composer, cx) = open(cx, fake, tmp.path());

    cx.simulate_input("消えては困る文");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();

    assert_eq!(input_text(&composer, cx), "消えては困る文");
    composer.read_with(cx, |c, _| {
        assert!(c.conversation().messages().is_empty());
        assert!(
            matches!(c.conversation().notice(), Some(Notice::Error(m)) if m.contains("claude が見つからない"))
        );
    });
}

#[gpui::test]
fn draft_is_saved_as_markdown_and_its_path_is_shown(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let doc =
        "# 今回の条件: x\n\n## ゴール\n\n## 受け入れ基準\n\n1. a\n\n## やらないこと\n\n## 上限\n";
    let fake = Rc::new(ScriptedAssistant::new(vec![reply("質問"), reply(doc)]));
    let (composer, cx) = open(cx, fake.clone(), tmp.path());

    cx.simulate_input("要望");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
    composer.update(cx, |c, cx| c.draft(cx));
    cx.run_until_parked();

    assert_eq!(fake.asked()[1].prompt, prompt::DRAFT);
    assert_eq!(fake.asked()[1].resume.as_deref(), Some("fake-session-1"));
    let (path, missing) = composer.read_with(cx, |c, _| match c.conversation().notice() {
        Some(Notice::Saved { path, missing }) => (path.clone(), missing.clone()),
        other => panic!("{other:?}"),
    });
    assert!(path.starts_with(tmp.path().join("requests")));
    assert_eq!(path.extension().unwrap(), "md");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), doc);
    assert!(missing.is_empty());
}

#[gpui::test]
fn draft_that_cannot_be_saved_shows_an_error(cx: &mut TestAppContext) {
    let fake = Rc::new(ScriptedAssistant::new(vec![
        reply("質問"),
        reply("# 今回の条件: x\n"),
    ]));
    let (composer, cx) = open_with(cx, fake, Box::new(BrokenStore));

    cx.simulate_input("要望");
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
    assert!(cx.debug_bounds("notice").is_none());
    composer.update(cx, |c, cx| c.draft(cx));
    cx.run_until_parked();

    composer.read_with(cx, |c, _| {
        assert_eq!(
            c.conversation().notice(),
            Some(&Notice::Error(
                "条件書を保存できなかった: ディスクがいっぱい".into()
            ))
        );
        assert!(c.conversation().can_draft());
    });
    assert!(cx.debug_bounds("notice").is_some());
}

#[gpui::test]
fn demo_scenarios_reach_their_screens(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    for (name, messages) in [
        ("two-turns", 4),
        ("error", 2),
        ("saved", 5),
        ("saved-long", 5),
    ] {
        let (fake, steps) = crate::demo::scenario(name).unwrap();
        let (composer, vcx) = open(cx, Rc::new(fake), tmp.path());
        composer.update(vcx, |c, cx| c.run_script(steps, cx));
        vcx.run_until_parked();
        composer.read_with(vcx, |c, _| {
            assert_eq!(c.conversation().messages().len(), messages, "{name}");
        });
    }
    // 動画用の台本は本物の時間で間を置くので、ここでは流さず、あることだけ確かめる
    assert!(crate::demo::scenario("long").is_some());
    assert!(crate::demo::scenario("unknown").is_none());
}

/// 一覧が枠からはみ出すだけの長い返答
const LONG_REPLY: &str =
    "確かめます。\n1. 一つ目\n2. 二つ目\n3. 三つ目\n4. 四つ目\n5. 五つ目\n6. 六つ目";

/// 撮影と同じ大きさの窓で開き、返答の時機をテストが決める偽の AI をつなぐ
fn open_gated(
    cx: &mut TestAppContext,
) -> (Entity<Composer>, Rc<GatedAsker>, &mut VisualTestContext) {
    let fake = Rc::new(GatedAsker::default());
    let tmp = tempfile::tempdir().unwrap();
    let (composer, cx) = open(cx, fake.clone(), tmp.path());
    cx.simulate_resize(gpui::size(gpui::px(760.), gpui::px(640.)));
    cx.run_until_parked();
    (composer, fake, cx)
}

fn send(text: &str, cx: &mut VisualTestContext) {
    cx.simulate_input(text);
    cx.simulate_keystrokes("cmd-enter");
    cx.run_until_parked();
}

fn respond(fake: &GatedAsker, text: &str, cx: &mut VisualTestContext) {
    fake.respond(Ok(Reply {
        text: text.into(),
        session_id: "s".into(),
    }));
    cx.run_until_parked();
}

/// (上端からスクロールした量, スクロールできる最大量)
fn scroll_of(composer: &Entity<Composer>, cx: &mut VisualTestContext) -> (f32, f32) {
    composer.read_with(cx, |c, _| {
        let handle = c.log_scroll();
        (
            -f32::from(handle.offset().y),
            f32::from(handle.max_offset().height),
        )
    })
}

#[gpui::test]
fn log_starts_below_the_header_and_stays_there_when_it_overflows(cx: &mut TestAppContext) {
    let (composer, fake, cx) = open_gated(cx);
    send("要望", cx);
    respond(&fake, "質問です", cx);

    let header = cx.debug_bounds("header").unwrap();
    let log = cx.debug_bounds("log").unwrap();
    let first = cx.debug_bounds("message-0").unwrap();
    assert!(log.top() >= header.bottom(), "{log:?} / {header:?}");
    assert!(first.top() >= header.bottom(), "{first:?} / {header:?}");
    // 一覧が枠に収まっているあいだは、上端をぼかさない。
    // gpui 0.2.2 の debug_bounds は前のフレームの要素を残すので、無いことは状態で見る
    composer.read_with(cx, |c, _| assert!(!c.shows_top_fade()));

    for n in 0..4 {
        send(&format!("続き {n}"), cx);
        respond(&fake, LONG_REPLY, cx);
    }
    // 一覧がはみ出してスクロールしても、一覧の枠は見出しの下から始まる
    let (_, max) = scroll_of(&composer, cx);
    assert!(max > 0.0);
    let header = cx.debug_bounds("header").unwrap();
    let log = cx.debug_bounds("log").unwrap();
    assert!(log.top() >= header.bottom(), "{log:?} / {header:?}");
    // 上へはみ出した分は、見出しのすぐ下でぼかして切る
    composer.read_with(cx, |c, _| assert!(c.shows_top_fade()));
    let fade = cx
        .debug_bounds("log-fade")
        .expect("スクロールしたのに上端をぼかしていない");
    assert_eq!(fade.top(), log.top());
    assert!(fade.bottom() > fade.top());
}

#[gpui::test]
fn new_messages_scroll_to_the_end_unless_reading_above(cx: &mut TestAppContext) {
    let (composer, fake, cx) = open_gated(cx);
    for n in 0..4 {
        send(&format!("要望 {n}"), cx);
        respond(&fake, LONG_REPLY, cx);
        let (offset, max) = scroll_of(&composer, cx);
        assert_eq!(offset, max, "{n} 回目の返答で最後まで送っていない");
    }
    assert!(scroll_of(&composer, cx).1 > 0.0, "一覧がはみ出していない");

    // 送ったあと、返答を待つあいだに上へ戻って読み始める
    send("もう一つ", cx);
    composer.update(cx, |c, cx| {
        c.log_scroll()
            .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        cx.notify();
    });
    cx.run_until_parked();
    respond(&fake, LONG_REPLY, cx);

    assert_eq!(scroll_of(&composer, cx).0, 0.0, "読んでいる位置が動いた");
    composer.read_with(cx, |c, _| assert!(c.has_unread()));
    assert!(cx.debug_bounds("unread").is_some());

    // 札を押すと最後まで送り、札は消える
    let chip = cx.debug_bounds("unread").unwrap();
    cx.simulate_click(chip.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    let (offset, max) = scroll_of(&composer, cx);
    assert_eq!(offset, max);
    // gpui 0.2.2 の debug_bounds は前のフレームで描いた要素を消さないので、札が消えたことは状態で見る
    composer.read_with(cx, |c, _| assert!(!c.has_unread()));
}

#[gpui::test]
fn sending_scrolls_to_the_end_even_when_reading_above(cx: &mut TestAppContext) {
    let (composer, fake, cx) = open_gated(cx);
    for n in 0..4 {
        send(&format!("要望 {n}"), cx);
        respond(&fake, LONG_REPLY, cx);
    }
    composer.update(cx, |c, cx| {
        c.log_scroll()
            .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        cx.notify();
    });
    cx.run_until_parked();

    send("自分で送った", cx);

    let (offset, max) = scroll_of(&composer, cx);
    assert_eq!(offset, max);
    assert!(cx.debug_bounds("waiting").is_some());
}

#[gpui::test]
fn waiting_shows_elapsed_seconds_at_the_end_of_the_log(cx: &mut TestAppContext) {
    let (composer, fake, cx) = open_gated(cx);
    send("要望", cx);

    let label = |composer: &Entity<Composer>, cx: &mut VisualTestContext| {
        composer.read_with(cx, |c, cx| c.waiting_label(cx))
    };
    assert_eq!(
        label(&composer, cx).as_deref(),
        Some("AI が考えています…（0 秒）")
    );
    // 待ちの表示は会話の末尾（送った発言の下）に出る
    let waiting = cx.debug_bounds("waiting").unwrap();
    assert!(waiting.top() >= cx.debug_bounds("message-0").unwrap().bottom());

    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(
        label(&composer, cx).as_deref(),
        Some("AI が考えています…（3 秒）")
    );

    respond(&fake, "質問です", cx);
    assert_eq!(label(&composer, cx), None);
}

/// 開く操作を覚えておく偽物。`fail` なら失敗を返す
#[derive(Default)]
pub(crate) struct FakeOpener {
    pub(crate) calls: RefCell<Vec<(&'static str, PathBuf)>>,
    pub(crate) fail: bool,
}

impl FileOpener for FakeOpener {
    fn reveal(&self, path: &Path) -> io::Result<()> {
        self.calls.borrow_mut().push(("reveal", path.to_path_buf()));
        if self.fail {
            return Err(io::Error::other("見つからない"));
        }
        Ok(())
    }

    fn open(&self, path: &Path) -> io::Result<()> {
        self.calls.borrow_mut().push(("open", path.to_path_buf()));
        if self.fail {
            return Err(io::Error::other("見つからない"));
        }
        Ok(())
    }
}

/// 作り物のホームの下へ条件書を保存したところまで進め、保存したパスを返す
fn save_draft<'a>(
    cx: &'a mut TestAppContext,
    home: &Path,
    opener: Rc<FakeOpener>,
) -> (Entity<Composer>, PathBuf, &'a mut VisualTestContext) {
    let data_dir = home.join("Library/Application Support/mytool");
    let fake = Rc::new(ScriptedAssistant::new(vec![
        reply("質問"),
        reply("# 今回の条件: x\n"),
    ]));
    let (composer, cx) = open(cx, fake, &data_dir);
    cx.simulate_resize(gpui::size(gpui::px(760.), gpui::px(640.)));
    composer.update(cx, |c, _| {
        c.set_home(home.to_path_buf());
        c.set_opener(opener);
    });
    send("要望", cx);
    composer.update(cx, |c, cx| c.draft(cx));
    cx.run_until_parked();
    let path = composer.read_with(cx, |c, _| c.saved_path().unwrap().to_path_buf());
    (composer, path, cx)
}

#[gpui::test]
fn saved_notice_shows_the_file_name_and_a_short_place(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (composer, path, cx) = save_draft(cx, home.path(), Rc::default());

    let place = composer.read_with(cx, |c, _| c.saved_place().unwrap());
    assert_eq!(place.file_name, path.file_name().unwrap().to_string_lossy());
    assert!(place.file_name.starts_with("conditions-"));
    assert_eq!(place.dir, "~/Library/Application Support/mytool/requests");
    assert!(cx.debug_bounds("saved-file").is_some());
    assert!(cx.debug_bounds("saved-dir").is_some());
    // 置き場所が右の操作に重ならないことは、テストの窓では文字の幅を測れない（NoopTextSystem）ので、
    // 撮影（media/saved.png・saved-long.png）で確かめている。ここでは置き場所の行が操作より左にあることだけを見る
    let dir = cx.debug_bounds("saved-dir").unwrap();
    let reveal = cx.debug_bounds("reveal").unwrap();
    assert!(dir.right() <= reveal.left(), "{dir:?} {reveal:?}");
}

#[gpui::test]
fn reveal_and_open_pass_the_saved_path(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let opener = Rc::new(FakeOpener::default());
    let (composer, path, cx) = save_draft(cx, home.path(), opener.clone());

    let reveal = cx.debug_bounds("reveal").unwrap();
    cx.simulate_click(reveal.center(), gpui::Modifiers::none());
    let open_file = cx.debug_bounds("open-file").unwrap();
    cx.simulate_click(open_file.center(), gpui::Modifiers::none());

    assert_eq!(
        *opener.calls.borrow(),
        vec![("reveal", path.clone()), ("open", path)]
    );
    composer.read_with(cx, |c, _| assert_eq!(c.open_error(), None));
}

#[gpui::test]
fn failing_to_open_is_shown_in_the_notice(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let opener = Rc::new(FakeOpener {
        fail: true,
        ..Default::default()
    });
    let (composer, _, cx) = save_draft(cx, home.path(), opener);

    let open_file = cx.debug_bounds("open-file").unwrap();
    cx.simulate_click(open_file.center(), gpui::Modifiers::none());

    composer.read_with(cx, |c, _| {
        assert_eq!(c.open_error(), Some("「開く」に失敗した: 見つからない"));
    });
    assert!(cx.debug_bounds("open-error").is_some());
    // 次の操作で知らせが消えると、失敗の知らせも一緒に消える。押したあとは入力欄から外れているので、直接送る
    composer.update(cx, |c, cx| {
        c.input()
            .update(cx, |input, cx| input.set_text("続き".into(), cx));
        c.send(cx);
    });
    cx.run_until_parked();
    // gpui のテストの窓は描いた要素の位置を消さずに持ち続けるので、消えたことは画面ではなく状態で確かめる
    composer.read_with(cx, |c, _| {
        assert_eq!(c.conversation().notice(), None);
        assert_eq!(c.open_error(), None);
    });
}

#[test]
fn demo_saves_under_a_made_up_home_and_the_long_one_is_shortened() {
    let home = crate::demo::home();
    assert!(!home.starts_with(std::env::var_os("HOME").unwrap_or_default()));
    let place = |name| {
        let path = crate::demo::data_dir(name).join("requests/conditions-20261202-031500Z.md");
        assert!(path.starts_with(&home));
        request::place::Place::new(&path, Some(&home), 56)
    };
    assert_eq!(
        place("saved").dir,
        "~/Library/Application Support/mytool/requests"
    );
    let long = place("saved-long");
    assert!(long.dir.starts_with("~/…/"), "{}", long.dir);
    assert!(long.dir.ends_with("/mytool/requests"), "{}", long.dir);
    assert!(request::place::width(&long.dir) <= 56);
}
