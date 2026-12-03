//! 本物の `claude` を呼ばずに画面の状態を作るための偽の AI と、作り物のやり取り。
//! `MYTOOL_DEMO` で起動したときと、テストで使う。

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use futures::channel::oneshot;
use futures::future::{self, BoxFuture, FutureExt};
use request::{Ask, AskError, Reply};

use crate::asker::Asker;
use crate::composer::Step;

/// 偽の AI が 1 回の問い合わせにどう応えるか。
#[derive(Clone, Debug)]
pub enum Behavior {
    Reply(&'static str),
    /// 間を置いてから返答する。返答待ちの表示が動く様子を録るために使う
    After(Duration, &'static str),
    /// 返答しない。返答待ちの画面を撮るために使う
    Hang,
    Fail(AskError),
}

/// 決めておいた順に応える偽の AI。受け取った問い合わせを覚えておく。
pub struct ScriptedAssistant {
    behaviors: Mutex<Vec<Behavior>>,
    asked: Mutex<Vec<Ask>>,
}

impl ScriptedAssistant {
    pub fn new(behaviors: Vec<Behavior>) -> Self {
        Self {
            behaviors: Mutex::new(behaviors),
            asked: Mutex::new(Vec::new()),
        }
    }

    pub fn asked(&self) -> Vec<Ask> {
        self.asked.lock().unwrap().clone()
    }
}

/// 返答はその場で決まるので、スレッドを立てずに済んだ future で返す。
impl Asker for ScriptedAssistant {
    fn ask(&self, ask: Ask) -> BoxFuture<'static, Result<Reply, AskError>> {
        let n = {
            let mut asked = self.asked.lock().unwrap();
            asked.push(ask);
            asked.len()
        };
        let behavior = {
            let mut behaviors = self.behaviors.lock().unwrap();
            if behaviors.is_empty() {
                Behavior::Reply("（偽の AI の返答はここまで）")
            } else {
                behaviors.remove(0)
            }
        };
        match behavior {
            Behavior::Reply(text) => future::ready(Ok(Reply {
                text: text.into(),
                session_id: format!("fake-session-{n}"),
            }))
            .boxed(),
            Behavior::After(delay, text) => {
                let (tx, rx) = oneshot::channel();
                std::thread::spawn(move || {
                    std::thread::sleep(delay);
                    let _ = tx.send(Reply {
                        text: text.into(),
                        session_id: format!("fake-session-{n}"),
                    });
                });
                async move {
                    rx.await
                        .map_err(|_| AskError::Failed("偽の AI が止まった".into()))
                }
                .boxed()
            }
            Behavior::Hang => future::pending().boxed(),
            Behavior::Fail(error) => future::ready(Err(error)).boxed(),
        }
    }
}

const USER_1: &str =
    "クリップボードの履歴を見たい。\n直近のものから選んで貼り付けられるようにしたい。";
const AI_1: &str = "いくつか確かめさせてください。\n1. 履歴は何件まで残しますか（例: 100 件）\n2. 画像も対象にしますか、テキストだけですか\n3. アプリを終了しても履歴を残しますか";
const USER_2: &str = "テキストだけで 50 件。終了したら消えてよい。";
const AI_2: &str = "分かりました。受け入れ基準の案です。\n1. テキストをコピーすると履歴の先頭に入り、51 件目は消える\n2. 履歴の項目を選ぶと、その文字列がクリップボードに入る\n\n画像の履歴と、終了後も残す機能は「やらないこと」に回します。";
const DRAFT: &str = "# 今回の条件: クリップボードの履歴\n\n## ゴール\n\nコピーしたテキストを 50 件まで覚えておき、選んで貼り付け直せる。\n\n## 受け入れ基準\n\n1. テキストをコピーすると履歴の先頭に入り、51 件目は消える\n2. 履歴の項目を選ぶと、その文字列がクリップボードに入る\n\n## やらないこと\n\n- 画像の履歴\n- 終了後も履歴を残すこと\n\n## 上限\n\n- 2 時間、または scripts/verify.sh の実行 40 回\n";

const USER_3: &str = "履歴の一覧はどう出すのがよい？";
const AI_3: &str = "メニューバーから開く小さな一覧を提案します。\n- 1 行に 1 件、先頭の 40 文字だけを出す\n- 上下の矢印キーで選び、Enter で貼り付ける\n- 一覧を開いたまま文字を打つと、その文字を含む項目だけに絞り込む。絞り込みは大文字と小文字を区別せず、ひらがなとカタカナも区別しない\n\n絞り込みまで今回に入れると重いので、次の回に回してもよいです。";
const USER_4: &str = "絞り込みは次の回にする。";
const AI_4: &str = "了解です。今回の受け入れ基準をまとめ直します。\n1. テキストをコピーすると履歴の先頭に入り、51 件目は消える\n2. メニューバーから一覧を開き、矢印キーで選んで Enter で貼り付けられる\n   一覧には先頭の 40 文字だけを出す\n3. アプリを終了すると履歴は消える\n\n「条件書にする」を押すと、この内容で書き出します。";
const USER_5: &str = "それでお願いします。";
const AI_5: &str = "はい。下の「条件書にする」を押してください。";

/// 見出し・いろいろな記号の箇条書き・入れ子・「`コード`」を混ぜた返答と条件書。書き方の幅を見せる台本で使う
const FORMAT_USER: &str = "ランチャーで計算もしたい。";
const FORMAT_REPLY: &str = "## 確かめたいこと\n\n次の 3 点を教えてください。\n1) 計算式はどこに打ちますか\n   ・今の検索欄にそのまま打つ\n   ・`=` で始めたときだけ計算にする\n2) 結果をどう使いますか\n3) 対応する記号の範囲\n\n### 今の案\n\n・`1+2*3` のような四則演算だけを扱う\n  • 括弧は入れ子にできる\n  • 割り切れないときは小数 6 桁まで出す\n・Enter で結果を `クリップボード` に入れる\n\n閉じていない `記号 や **太字** はそのまま出します。";
const FORMAT_SHORT_REPLY: &str = "分かりました。`=` で始まる入力だけを計算にします。";
const FORMAT_DRAFT: &str = "# 今回の条件: ランチャーで計算する\n\n## ゴール\n\nランチャーの検索欄に `=1+2` と打つと、候補の先頭に計算の結果が出る。\n\n## 受け入れ基準\n\n1．`=` で始まる入力を計算式として解釈し、結果を候補の先頭に出す\n  - 四則演算と括弧を扱う\n  - 解釈できない式は候補を出さない\n2．結果の候補で Enter を押すと、結果がクリップボードに入る\n3．計算の解釈は GPUI に依存しない `crates/calc` にあり、テストで確かめている\n\n### 確かめ方\n\n* `scripts/verify.sh` が全部通る\n* デモで `=12/5` を打った画面を撮る\n\n## やらないこと\n\n- 関数（`sqrt` など）と単位の換算\n\n## 上限\n\n- 2 時間、または `scripts/verify.sh` の実行 40 回\n";

/// 「新しい要望」を押す前に、入力欄に書きかけておく文
const TYPING: &str = "やっぱり話を変えて";
/// 片付けた後に書き始める次の要望
const NEXT_REQUEST: &str = "ランチャーで計算もしたい";

/// 返答待ちの表示が動く様子を録れるだけの間
const THINK: Duration = Duration::from_millis(2500);
/// 返答を読んでから次を送るまでの間
const READ: Duration = Duration::from_millis(1200);

/// デモで `~` とみなす作り物のホーム。保存先のパスは画面に出るので、本物のホームの外に置く
pub fn home() -> PathBuf {
    PathBuf::from("/tmp/mytool-demo/home")
}

/// デモの条件書の保存先。本物の置き場に混ぜないよう、作り物のホームの下にする。
/// `saved-long` は、置き場所が長くて途中を「…」で詰める様子を撮るための深い場所
pub fn data_dir(name: &str) -> PathBuf {
    let rest = match name {
        "saved-long" => {
            "Documents/プロジェクト/二〇二六年度/道具づくり/要望の置き場/とても長い名前のフォルダ/mytool"
        }
        _ => "Library/Application Support/mytool",
    };
    home().join(rest)
}

/// `MYTOOL_DEMO` の値から、偽の AI と起動時に流す操作を作る。知らない値なら `None`。
pub fn scenario(name: &str) -> Option<(ScriptedAssistant, Vec<Step>)> {
    let two_sends = || vec![Step::Send(USER_1.into()), Step::Send(USER_2.into())];
    let (behaviors, steps) = match name {
        "idle" => (vec![], vec![]),
        "two-turns" => (
            vec![Behavior::Reply(AI_1), Behavior::Reply(AI_2)],
            two_sends(),
        ),
        "waiting" => (vec![Behavior::Reply(AI_1), Behavior::Hang], two_sends()),
        "error" => (
            vec![
                Behavior::Reply(AI_1),
                Behavior::Fail(AskError::TimedOut(request::claude::DEFAULT_TIMEOUT)),
            ],
            two_sends(),
        ),
        "saved" | "saved-long" => {
            let mut steps = two_sends();
            steps.push(Step::Draft);
            (
                vec![
                    Behavior::Reply(AI_1),
                    Behavior::Reply(AI_2),
                    Behavior::Reply(DRAFT),
                ],
                steps,
            )
        }
        // 書き方の幅。`formats` は返答だけ、`formats-saved` は条件書にした後（返答は上へ送られる）
        "formats" => (
            vec![Behavior::Reply(FORMAT_REPLY)],
            vec![Step::Send(FORMAT_USER.into())],
        ),
        "formats-saved" => (
            vec![Behavior::Reply(FORMAT_REPLY), Behavior::Reply(FORMAT_DRAFT)],
            vec![Step::Send(FORMAT_USER.into()), Step::Draft],
        ),
        // 条件書の先頭の「# 」の見出しまで見えるよう、返答を短くして一覧を上へ戻す
        "formats-draft-top" => (
            vec![
                Behavior::Reply(FORMAT_SHORT_REPLY),
                Behavior::Reply(FORMAT_DRAFT),
            ],
            vec![
                Step::Send(FORMAT_USER.into()),
                Step::Draft,
                Step::Wait(READ),
                Step::ScrollToTop,
            ],
        ),
        // 「新しい要望」。条件書にしていない会話で押し、片付ける前に確かめる表示が出た状態
        "new-request-confirm" => {
            let mut steps = two_sends();
            steps.push(Step::Type(TYPING.into()));
            steps.push(Step::NewRequest);
            (vec![Behavior::Reply(AI_1), Behavior::Reply(AI_2)], steps)
        }
        // 確かめる表示で「片付ける」を押した直後。会話・書きかけの文が消え、入力欄にフォーカスがある
        "new-request-cleared" => {
            let mut steps = two_sends();
            steps.push(Step::Type(TYPING.into()));
            steps.push(Step::NewRequest);
            steps.push(Step::ConfirmNewRequest);
            (vec![Behavior::Reply(AI_1), Behavior::Reply(AI_2)], steps)
        }
        // ⌘N から片付けるまでを録る台本。会話の途中で書きかけのまま ⌘N を押し、確かめてから片付ける
        "new-request" => (
            vec![Behavior::Reply(AI_1), Behavior::Reply(AI_2)],
            vec![
                Step::Send(USER_1.into()),
                Step::Send(USER_2.into()),
                // 録り始める前に起動を待つ分も、会話が出たままにしておく
                Step::Wait(READ * 3),
                Step::Type(TYPING.into()),
                Step::Wait(READ),
                Step::NewRequest,
                Step::Wait(READ * 2),
                Step::ConfirmNewRequest,
                Step::Wait(READ),
                Step::Type(NEXT_REQUEST.into()),
            ],
        ),
        // 会話が長くなって一覧がスクロールする様子を録る台本。
        // 途中で一覧を上へ戻し、そのあいだに届いた返答では位置が動かず札が出ることも見せる
        "long" => (
            vec![
                Behavior::After(THINK, AI_1),
                Behavior::After(THINK, AI_2),
                Behavior::After(THINK, AI_3),
                Behavior::After(THINK, AI_4),
                Behavior::After(THINK, AI_5),
            ],
            vec![
                Step::Wait(READ),
                Step::Send(USER_1.into()),
                Step::Wait(THINK + READ),
                Step::Send(USER_2.into()),
                Step::Wait(THINK + READ),
                Step::Send(USER_3.into()),
                Step::Wait(THINK + READ),
                Step::Send(USER_4.into()),
                Step::Wait(THINK + READ),
                Step::Send(USER_5.into()),
                // 返答を待っているあいだに上へ戻って読み始める
                Step::Wait(READ),
                Step::ScrollToTop,
                Step::Wait(THINK + READ),
                Step::JumpToLatest,
            ],
        ),
        // 保存した条件書の一覧（⌘O）。会話と書きかけの文がある状態で開く。条件書は saved_list_demo の作り物
        "saved-list" => {
            let mut steps = two_sends();
            steps.push(Step::Type(TYPING.into()));
            steps.push(Step::OpenSavedList);
            (vec![Behavior::Reply(AI_1), Behavior::Reply(AI_2)], steps)
        }
        // 保存した条件書が 0 件のときの一覧
        "saved-list-empty" => (vec![], vec![Step::OpenSavedList]),
        // 一覧を開いて行を選び、Esc で会話と書きかけの文のところへ戻るまでを録る台本
        "saved-list-tour" => (
            vec![Behavior::Reply(AI_1), Behavior::Reply(AI_2)],
            vec![
                Step::Send(USER_1.into()),
                Step::Send(USER_2.into()),
                Step::Type(TYPING.into()),
                // 録り始める前に起動を待つ分も、会話が出たままにしておく
                Step::Wait(READ * 6),
                Step::OpenSavedList,
                Step::Wait(READ * 2),
                Step::SelectSaved(1),
                Step::Wait(READ),
                Step::SelectSaved(2),
                Step::Wait(READ),
                Step::SelectSaved(3),
                Step::Wait(READ * 2),
                Step::CloseSavedList,
            ],
        ),
        // 一覧で 2 行目の条件書を ⌘⌫ でゴミ箱へ移した直後。画面下に戻せる案内が 5 秒出ているうちに撮る
        "saved-list-trashed" => (
            vec![],
            vec![Step::OpenSavedList, Step::SelectSaved(1), Step::TrashSaved],
        ),
        // 一覧を全部ゴミ箱へ移して空になった直後。空の一覧の案内と、戻せる案内が並ぶ
        "saved-list-trashed-all" => (vec![], {
            let mut steps = vec![Step::OpenSavedList];
            steps.extend(std::iter::repeat_n(Step::TrashSaved, 7));
            steps
        }),
        // 行を選んで ⌘⌫ でゴミ箱へ移し、⌘Z で元の行へ戻すまでを録る台本。最後の行を消すと 1 つ上が選ばれるところも見せる
        "saved-list-trash-tour" => (
            vec![],
            vec![
                // 録り始める前に起動を待つ分も、一覧を出したままにしておく
                Step::OpenSavedList,
                Step::Wait(READ * 6),
                Step::SelectSaved(1),
                Step::Wait(READ * 2),
                Step::TrashSaved,
                Step::Wait(READ * 3),
                Step::UndoTrash,
                Step::Wait(READ * 3),
                Step::SelectSaved(6),
                Step::Wait(READ * 2),
                Step::TrashSaved,
                Step::Wait(READ * 3),
                Step::UndoTrash,
                Step::Wait(READ * 3),
            ],
        ),
        // 一覧で 2 行目の条件書を選び、⌘R で回を起動する前に確かめる表示を出したところ
        "saved-list-launch-confirm" => (
            vec![],
            vec![Step::OpenSavedList, Step::SelectSaved(1), Step::LaunchSaved],
        ),
        // 3 日前に起動済みの条件書（3 行目）を、もう一度起動しようとしたところ。前に起動した時刻を添える
        "saved-list-launch-again" => (
            vec![],
            vec![Step::OpenSavedList, Step::SelectSaved(2), Step::LaunchSaved],
        ),
        // 2 行目の条件書で回を起動した直後。画面下の知らせと、行の「起動済み」の印が出る
        "saved-list-launched" => (
            vec![],
            vec![
                Step::OpenSavedList,
                Step::SelectSaved(1),
                Step::LaunchSaved,
                Step::ConfirmLaunch,
            ],
        ),
        // 設定ファイルにリポジトリの置き場が無いときに ⌘R を押したところ。何をどこに書くかを出す
        "saved-list-launch-unset" => (vec![], vec![Step::OpenSavedList, Step::LaunchSaved]),
        // 設定ファイルの置き場に scripts/hootl.sh が無いときに ⌘R を押したところ
        "saved-list-launch-no-script" => (vec![], vec![Step::OpenSavedList, Step::LaunchSaved]),
        // ⌘R で確かめる表示を出し、Esc でやめ、もう一度 ⌘R から Enter で起動するまでを録る台本
        "saved-list-launch-tour" => (
            vec![],
            vec![
                // 録り始める前に起動を待つ分も、一覧を出したままにしておく
                Step::OpenSavedList,
                Step::Wait(READ * 6),
                Step::SelectSaved(1),
                Step::Wait(READ * 2),
                Step::LaunchSaved,
                Step::Wait(READ * 3),
                Step::CancelLaunch,
                Step::Wait(READ * 2),
                Step::LaunchSaved,
                Step::Wait(READ * 3),
                Step::ConfirmLaunch,
                Step::Wait(READ * 4),
            ],
        ),
        _ => return None,
    };
    Some((ScriptedAssistant::new(behaviors), steps))
}
