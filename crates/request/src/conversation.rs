use std::path::PathBuf;
use std::sync::Arc;

use crate::store::Store;
use crate::{Ask, AskError, Reply, prompt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub role: Role,
    /// 末尾の空白を落とした文。画面は描くたびにこれを複製せず参照だけ増やす
    pub text: Arc<str>,
}

impl Message {
    fn new(role: Role, text: &str) -> Self {
        Self {
            role,
            text: text.trim_end().into(),
        }
    }
}

/// 返答を待っている問い合わせの種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pending {
    Reply,
    Draft,
}

/// 問い合わせ 1 回ごとに配る札。返答を受け取るときに出させ、今待っている問い合わせの返答かを見分ける。
/// 会話を片付けた後に届いた前の会話の返答を、新しい会話に混ぜないために使う
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket(u64);

/// 返答を待っているあいだに持つもの。
#[derive(Debug)]
struct Waiting {
    ticket: Ticket,
    kind: WaitingFor,
}

#[derive(Debug)]
enum WaitingFor {
    /// 失敗したら、末尾の空白も含めて送った原文をそのまま入力欄に戻す
    Reply {
        sent: String,
    },
    Draft,
}

/// 画面の下に 1 つだけ出す知らせ。次の操作を始めると消える。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Error(String),
    Saved {
        path: PathBuf,
        /// 条件書に足りない見出し。空なら全部そろっている
        missing: Vec<&'static str>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejected {
    /// 前の問い合わせの返答をまだ待っている
    Busy,
    Empty,
}

/// [`Conversation::receive`] の結果。呼び出し側がすることを表す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Received {
    Reply,
    /// 条件書を受け取って保存を試みた。結果は [`Conversation::notice`] に出る
    Draft,
    /// 送った文を、[`restore_input`] で入力欄に戻す
    Failed {
        restore: Option<String>,
    },
    /// 今待っている問い合わせの返答ではないので捨てた。片付ける前の会話の返答など。画面は何も変えない
    Discarded,
}

/// 返答が失敗して戻ってきた `sent` と、待つあいだに入力欄へ書き足した `typed` をつなぐ。
/// 書き足した分は消さず、戻した文の後ろに残す。
pub fn restore_input(sent: String, typed: &str) -> String {
    if typed.is_empty() {
        sent
    } else {
        format!("{sent}\n{typed}")
    }
}

#[derive(Debug, Default)]
pub struct Conversation {
    messages: Vec<Message>,
    session_id: Option<String>,
    waiting: Option<Waiting>,
    notice: Option<Notice>,
    /// 条件書を保存できたときの発言の数。その後に発言が増えていなければ、会話は条件書に残っている
    saved_len: Option<usize>,
    /// 次に配る札の番号。片付けても戻さず、前の会話の札と重ならないようにする
    next_ticket: u64,
}

impl Conversation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    pub fn pending(&self) -> Option<Pending> {
        self.waiting.as_ref().map(|w| match w.kind {
            WaitingFor::Reply { .. } => Pending::Reply,
            WaitingFor::Draft => Pending::Draft,
        })
    }

    /// 今待っている問い合わせの札。返答が届いたら [`Conversation::receive`] に渡す
    pub fn ticket(&self) -> Option<Ticket> {
        self.waiting.as_ref().map(|w| w.ticket)
    }

    /// 発言も、返答待ちも無い
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.waiting.is_none()
    }

    /// ここまでの発言が全部、保存できた条件書に入っている。
    /// 保存の後に発言を足したら、足した分は条件書に無いので偽になる
    pub fn is_saved(&self) -> bool {
        self.saved_len == Some(self.messages.len())
    }

    /// 片付ける前に利用者に確かめるか。会話が始まっていて、まだ条件書に残していないときだけ確かめる。
    /// 条件書を保存した後や、会話が空のときは、片付けても失うものが無いので確かめない
    pub fn needs_confirm_to_clear(&self) -> bool {
        !self.is_empty() && !self.is_saved()
    }

    /// 会話を片付けて、新しい要望を始められる状態に戻す。
    /// 発言・知らせ・返答待ちを消し、AI とのセッションも捨てて次の発言から新しく始める。
    /// 待っていた返答は札が合わなくなるので、後で届いても [`Received::Discarded`] になる
    pub fn clear(&mut self) {
        *self = Self {
            next_ticket: self.next_ticket,
            ..Self::default()
        };
    }

    fn wait(&mut self, kind: WaitingFor) {
        let ticket = Ticket(self.next_ticket);
        self.next_ticket += 1;
        self.waiting = Some(Waiting { ticket, kind });
    }

    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn can_draft(&self) -> bool {
        self.waiting.is_none() && self.messages.iter().any(|m| m.role == Role::Assistant)
    }

    /// 発言を会話に足し、AI に渡す問い合わせを返す。
    pub fn send(&mut self, text: &str) -> Result<Ask, Rejected> {
        if self.waiting.is_some() {
            return Err(Rejected::Busy);
        }
        if text.trim().is_empty() {
            return Err(Rejected::Empty);
        }
        self.messages.push(Message::new(Role::User, text));
        self.wait(WaitingFor::Reply {
            sent: text.to_string(),
        });
        self.notice = None;
        Ok(Ask {
            prompt: text.to_string(),
            resume: self.session_id.clone(),
        })
    }

    /// ここまでのやり取りから条件書を書かせる問い合わせを返す。
    pub fn request_draft(&mut self) -> Result<Ask, Rejected> {
        if self.waiting.is_some() {
            return Err(Rejected::Busy);
        }
        if !self.can_draft() {
            return Err(Rejected::Empty);
        }
        self.wait(WaitingFor::Draft);
        self.notice = None;
        Ok(Ask {
            prompt: prompt::DRAFT.to_string(),
            resume: self.session_id.clone(),
        })
    }

    /// 届いた返答を会話に足す。条件書なら `store` に保存し、足りない見出しを調べて知らせる。
    /// `ticket` は問い合わせたときの [`Conversation::ticket`]。今待っている札と違えば何も変えずに捨てる
    pub fn receive(
        &mut self,
        ticket: Ticket,
        result: Result<Reply, AskError>,
        store: &dyn Store,
    ) -> Received {
        if self.ticket() != Some(ticket) {
            // 待っていない・片付ける前の会話への返答は捨てる。セッションも引き継がない
            return Received::Discarded;
        }
        let Some(Waiting { kind: waiting, .. }) = self.waiting.take() else {
            unreachable!("札が合ったので待っている");
        };
        if let Ok(reply) = &result {
            self.session_id = Some(reply.session_id.clone());
        }
        match (waiting, result) {
            (WaitingFor::Reply { .. }, Ok(reply)) => {
                self.messages
                    .push(Message::new(Role::Assistant, &reply.text));
                Received::Reply
            }
            (WaitingFor::Draft, Ok(reply)) => {
                let markdown = prompt::strip_fence(&reply.text);
                self.messages.push(Message::new(Role::Assistant, &markdown));
                self.notice = Some(match store.save(&markdown) {
                    Ok(path) => {
                        self.saved_len = Some(self.messages.len());
                        Notice::Saved {
                            path,
                            missing: prompt::missing_sections(&markdown),
                        }
                    }
                    Err(error) => Notice::Error(format!("条件書を保存できなかった: {error}")),
                });
                Received::Draft
            }
            (WaitingFor::Reply { sent }, Err(error)) => {
                // 届かなかった発言は会話から外して入力欄に戻す。残すと次に送ったとき二重になる
                let last = self.messages.pop();
                debug_assert!(last.is_some_and(|m| m.role == Role::User));
                self.notice = Some(Notice::Error(error.to_string()));
                Received::Failed {
                    restore: Some(sent),
                }
            }
            (WaitingFor::Draft, Err(error)) => {
                self.notice = Some(Notice::Error(error.to_string()));
                Received::Failed { restore: None }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::io;

    /// 保存した中身を覚えておく偽の保存先。`fail` なら保存に失敗する。
    #[derive(Default)]
    struct FakeStore {
        fail: bool,
        saved: RefCell<Vec<String>>,
    }

    impl Store for FakeStore {
        fn save(&self, markdown: &str) -> io::Result<PathBuf> {
            if self.fail {
                return Err(io::Error::other("書けない"));
            }
            self.saved.borrow_mut().push(markdown.to_string());
            Ok(PathBuf::from("/tmp/x.md"))
        }
    }

    /// 今待っている問い合わせへの返答として受け取らせる
    fn receive_with(
        c: &mut Conversation,
        result: Result<Reply, AskError>,
        store: &FakeStore,
    ) -> Received {
        let ticket = c.ticket().expect("返答を待っている");
        c.receive(ticket, result, store)
    }

    fn receive_with_fake(c: &mut Conversation, result: Result<Reply, AskError>) -> Received {
        receive_with(c, result, &FakeStore::default())
    }

    fn reply(text: &str, session: &str) -> Result<Reply, AskError> {
        Ok(Reply {
            text: text.into(),
            session_id: session.into(),
        })
    }

    #[test]
    fn first_send_starts_a_new_session_and_later_sends_resume_it() {
        let mut c = Conversation::new();
        let first = c.send("メモ帳がほしい").unwrap();
        assert_eq!(first.resume, None);
        receive_with_fake(&mut c, reply("何を保存しますか", "s-1"));

        let second = c.send("テキストだけ").unwrap();
        assert_eq!(second.resume.as_deref(), Some("s-1"));
        receive_with_fake(&mut c, reply("分かりました", "s-2"));

        let third = c.send("以上").unwrap();
        assert_eq!(third.resume.as_deref(), Some("s-2"));
    }

    #[test]
    fn messages_are_kept_in_the_order_they_happened() {
        let mut c = Conversation::new();
        c.send("一").unwrap();
        receive_with_fake(&mut c, reply("二", "s"));
        c.send("三").unwrap();
        receive_with_fake(&mut c, reply("四", "s"));
        let log: Vec<_> = c.messages().iter().map(|m| (m.role, &*m.text)).collect();
        assert_eq!(
            log,
            [
                (Role::User, "一"),
                (Role::Assistant, "二"),
                (Role::User, "三"),
                (Role::Assistant, "四"),
            ]
        );
    }

    #[test]
    fn cannot_send_while_waiting_or_with_blank_text() {
        let mut c = Conversation::new();
        assert_eq!(c.send("  \n "), Err(Rejected::Empty));
        c.send("一").unwrap();
        assert_eq!(c.pending(), Some(Pending::Reply));
        assert_eq!(c.send("二"), Err(Rejected::Busy));
        assert_eq!(c.request_draft(), Err(Rejected::Busy));
    }

    #[test]
    fn failure_returns_the_sent_text_and_keeps_the_session() {
        let mut c = Conversation::new();
        c.send("一").unwrap();
        receive_with_fake(&mut c, reply("二", "s-1"));
        c.send("三").unwrap();

        let got = receive_with_fake(
            &mut c,
            Err(AskError::TimedOut(std::time::Duration::from_secs(5))),
        );

        assert_eq!(
            got,
            Received::Failed {
                restore: Some("三".into())
            }
        );
        assert_eq!(c.messages().len(), 2);
        assert_eq!(c.pending(), None);
        assert_eq!(c.session_id(), Some("s-1"));
        assert!(matches!(c.notice(), Some(Notice::Error(m)) if m.contains("5 秒")));
        // 戻した文をもう一度送れる
        assert_eq!(c.send("三").unwrap().resume.as_deref(), Some("s-1"));
    }

    #[test]
    fn sending_again_clears_the_previous_error() {
        let mut c = Conversation::new();
        c.send("一").unwrap();
        receive_with_fake(&mut c, Err(AskError::NotFound("claude".into())));
        assert!(c.notice().is_some());
        c.send("一").unwrap();
        assert_eq!(c.notice(), None);
    }

    #[test]
    fn draft_needs_at_least_one_reply() {
        let mut c = Conversation::new();
        assert!(!c.can_draft());
        assert_eq!(c.request_draft(), Err(Rejected::Empty));
        c.send("一").unwrap();
        assert!(!c.can_draft());
        receive_with_fake(&mut c, reply("二", "s"));
        assert!(c.can_draft());
    }

    #[test]
    fn draft_is_asked_in_the_same_session_saved_and_checked_for_missing_sections() {
        let mut c = Conversation::new();
        c.send("一").unwrap();
        receive_with_fake(&mut c, reply("二", "s-1"));

        let ask = c.request_draft().unwrap();
        assert_eq!(ask.resume.as_deref(), Some("s-1"));
        assert_eq!(ask.prompt, prompt::DRAFT);
        assert_eq!(c.pending(), Some(Pending::Draft));

        let store = FakeStore::default();
        let got = receive_with(
            &mut c,
            reply("```markdown\n# 今回の条件: x\n\n## ゴール\n```", "s-2"),
            &store,
        );

        assert_eq!(got, Received::Draft);
        assert_eq!(*store.saved.borrow(), ["# 今回の条件: x\n\n## ゴール\n"]);
        assert_eq!(
            &*c.messages().last().unwrap().text,
            "# 今回の条件: x\n\n## ゴール"
        );
        assert_eq!(
            c.notice(),
            Some(&Notice::Saved {
                path: PathBuf::from("/tmp/x.md"),
                missing: vec!["## 受け入れ基準", "## やらないこと", "## 上限"],
            })
        );
        assert!(c.can_draft());
    }

    #[test]
    fn draft_that_cannot_be_saved_shows_an_error_and_keeps_the_conversation() {
        let mut c = Conversation::new();
        c.send("一").unwrap();
        receive_with_fake(&mut c, reply("二", "s-1"));
        c.request_draft().unwrap();

        let store = FakeStore {
            fail: true,
            ..Default::default()
        };
        let got = receive_with(&mut c, reply("# 今回の条件: x\n", "s-2"), &store);

        assert_eq!(got, Received::Draft);
        assert!(
            matches!(c.notice(), Some(Notice::Error(m)) if m == "条件書を保存できなかった: 書けない")
        );
        assert_eq!(c.messages().len(), 3);
        assert!(c.can_draft());
    }

    #[test]
    fn failed_send_gives_back_the_text_exactly_as_typed() {
        let mut c = Conversation::new();
        c.send("一\n\n").unwrap();
        assert_eq!(&*c.messages()[0].text, "一");

        let got = receive_with_fake(&mut c, Err(AskError::NotFound("claude".into())));

        assert_eq!(
            got,
            Received::Failed {
                restore: Some("一\n\n".into())
            }
        );
    }

    #[test]
    fn restored_text_goes_before_what_was_typed_while_waiting() {
        assert_eq!(restore_input("送った文".into(), ""), "送った文");
        assert_eq!(
            restore_input("送った文".into(), "書き足した文"),
            "送った文\n書き足した文"
        );
        assert_eq!(restore_input("一\n".into(), "二"), "一\n\n二");
    }

    #[test]
    fn failed_draft_keeps_the_conversation() {
        let mut c = Conversation::new();
        c.send("一").unwrap();
        receive_with_fake(&mut c, reply("二", "s-1"));
        c.request_draft().unwrap();

        let got = receive_with_fake(&mut c, Err(AskError::Failed("x".into())));

        assert_eq!(got, Received::Failed { restore: None });
        assert_eq!(c.messages().len(), 2);
        assert!(c.can_draft());
    }

    /// 一往復して、AI の返答を 1 つ受け取った会話
    fn one_turn() -> Conversation {
        let mut c = Conversation::new();
        c.send("一").unwrap();
        receive_with_fake(&mut c, reply("二", "s-1"));
        c
    }

    fn saved_once() -> Conversation {
        let mut c = one_turn();
        c.request_draft().unwrap();
        receive_with_fake(&mut c, reply("# 今回の条件: x\n", "s-2"));
        c
    }

    #[test]
    fn an_empty_conversation_is_cleared_without_asking() {
        let c = Conversation::new();
        assert!(c.is_empty());
        assert!(!c.needs_confirm_to_clear());
    }

    #[test]
    fn an_unsaved_conversation_asks_before_clearing() {
        // 送っただけで、まだ返答が来ていなくても確かめる
        let mut c = Conversation::new();
        c.send("一").unwrap();
        assert!(c.needs_confirm_to_clear());

        assert!(one_turn().needs_confirm_to_clear());
    }

    #[test]
    fn a_saved_conversation_is_cleared_without_asking() {
        let c = saved_once();
        assert!(c.is_saved());
        assert!(!c.needs_confirm_to_clear());
    }

    #[test]
    fn talking_after_saving_asks_again_because_the_new_lines_are_not_in_the_file() {
        let mut c = saved_once();
        c.send("やっぱり画像も").unwrap();
        assert!(!c.is_saved());
        assert!(c.needs_confirm_to_clear());
    }

    #[test]
    fn a_draft_that_failed_to_save_still_asks() {
        let mut c = one_turn();
        c.request_draft().unwrap();
        let store = FakeStore {
            fail: true,
            ..Default::default()
        };
        receive_with(&mut c, reply("# 今回の条件: x\n", "s-2"), &store);
        assert!(c.needs_confirm_to_clear());

        // 条件書の問い合わせが失敗したときも、会話は残っていないので確かめる
        let mut c = one_turn();
        c.request_draft().unwrap();
        receive_with_fake(&mut c, Err(AskError::Failed("x".into())));
        assert!(c.needs_confirm_to_clear());
    }

    #[test]
    fn clearing_forgets_messages_notice_and_session() {
        let mut c = saved_once();
        assert!(c.notice().is_some());

        c.clear();

        assert!(c.messages().is_empty());
        assert_eq!(c.notice(), None);
        assert_eq!(c.session_id(), None);
        assert_eq!(c.pending(), None);
        assert!(!c.can_draft());
        assert!(!c.needs_confirm_to_clear());
        // 次の発言は前のセッションを続けず、新しく始める
        assert_eq!(c.send("新しい要望").unwrap().resume, None);
    }

    #[test]
    fn a_reply_that_arrives_after_clearing_is_discarded() {
        let mut c = one_turn();
        c.send("三").unwrap();
        let old = c.ticket().unwrap();

        c.clear();
        let got = c.receive(
            old,
            reply("前の会話への返答", "s-old"),
            &FakeStore::default(),
        );

        assert_eq!(got, Received::Discarded);
        assert!(c.messages().is_empty());
        assert_eq!(c.session_id(), None);
        assert_eq!(c.notice(), None);
    }

    #[test]
    fn an_old_reply_is_not_mixed_into_the_new_conversation_even_while_it_waits() {
        let mut c = one_turn();
        c.send("三").unwrap();
        let old = c.ticket().unwrap();
        c.clear();

        // 新しい会話で送り、その返答を待っているあいだに前の会話の返答が届く
        c.send("新しい要望").unwrap();
        let fresh = c.ticket().unwrap();
        assert_ne!(old, fresh);
        let got = c.receive(
            old,
            reply("前の会話への返答", "s-old"),
            &FakeStore::default(),
        );

        assert_eq!(got, Received::Discarded);
        assert_eq!(c.pending(), Some(Pending::Reply));
        assert_eq!(c.messages().len(), 1);
        assert_eq!(c.session_id(), None);

        // 待っていた新しい返答は受け取れる
        let got = c.receive(fresh, reply("新しい返答", "s-new"), &FakeStore::default());
        assert_eq!(got, Received::Reply);
        let log: Vec<_> = c.messages().iter().map(|m| &*m.text).collect();
        assert_eq!(log, ["新しい要望", "新しい返答"]);
        assert_eq!(c.session_id(), Some("s-new"));
    }

    #[test]
    fn an_old_failure_does_not_put_text_back_or_show_an_error() {
        let mut c = one_turn();
        c.send("三").unwrap();
        let old = c.ticket().unwrap();
        c.clear();

        let got = c.receive(
            old,
            Err(AskError::Failed("x".into())),
            &FakeStore::default(),
        );

        assert_eq!(got, Received::Discarded);
        assert_eq!(c.notice(), None);
    }

    #[test]
    fn an_old_draft_is_not_saved_after_clearing() {
        let mut c = one_turn();
        c.request_draft().unwrap();
        let old = c.ticket().unwrap();
        c.clear();

        let store = FakeStore::default();
        let got = c.receive(old, reply("# 今回の条件: x\n", "s-2"), &store);

        assert_eq!(got, Received::Discarded);
        assert!(store.saved.borrow().is_empty());
        assert!(!c.is_saved());
    }

    #[test]
    fn a_reply_that_arrives_when_nothing_is_awaited_is_discarded() {
        let mut c = one_turn();
        let used = Ticket(0);
        let got = c.receive(used, reply("二度目", "s-x"), &FakeStore::default());
        assert_eq!(got, Received::Discarded);
        assert_eq!(c.messages().len(), 2);
        assert_eq!(c.session_id(), Some("s-1"));
    }
}
