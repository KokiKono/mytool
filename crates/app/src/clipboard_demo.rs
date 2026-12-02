//! クリップボード履歴の画面を、作り物の履歴と決めておいた操作で動かす（スクリーンショットと動画用）。
//! 本物のクリップボードは読みも書きもしない。

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use clipboard_history::History;
use gpui::Context;

use crate::clipboard::{ClipboardScreen, FakeClipboard};

/// 起動時に流す操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Wait(Duration),
    /// 検索欄の末尾に打ち込む
    Type(String),
    Up,
    Down,
    Enter,
}

/// 作り物の履歴。左はコピーしてから経った秒数（新しい順に並べる）。
const FAKE_COPIES: &[(u64, &str)] = &[
    (20, "cargo test --workspace"),
    (
        2 * 60 + 10,
        "SELECT id, name\nFROM members\nWHERE joined_at >= '2026-01-01';",
    ),
    (3 * 60 + 40, "https://example.com/docs/getting-started"),
    (
        15 * 60,
        "打ち合わせは 15 時から第 2 会議室です。\n資料は前日までに共有します。",
    ),
    (48 * 60, "select count(*) from orders group by month;"),
    (2 * 3_600, "〒100-0000 架空県見本市サンプル町 1-2-3"),
    (5 * 3_600, "git commit -m \"履歴の画面を足す\""),
    (
        26 * 3_600,
        "TODO: 検索欄にフォーカスがある状態で ↑↓ が一覧に効くか確かめる",
    ),
    (3 * 86_400, "Lorem ipsum dolor sit amet"),
    (
        4 * 86_400,
        "長い文章の例: 一覧の 1 行に収まらない長さの文字列は、右端で切って末尾に省略の記号を付けます。時刻の列には重なりません。",
    ),
];

/// 作り物の履歴と、最後のコピーが残っている偽のクリップボード。常駐のデモ（`resident_demo`）でも使う
pub fn fake_history(now: SystemTime) -> (History, Rc<FakeClipboard>) {
    let mut history = History::default();
    // 古い順にコピーしたことにする。最後に見た中身がクリップボードに残っている状態から始める
    for (ago, text) in FAKE_COPIES.iter().rev() {
        history.observe(Some(text.to_string()), now - Duration::from_secs(*ago));
    }
    let clipboard = Rc::new(FakeClipboard::new(FAKE_COPIES.first().map(|(_, t)| *t)));
    (history, clipboard)
}

fn typing(text: &str, gap: Duration) -> Vec<Step> {
    text.chars()
        .flat_map(|c| [Step::Type(c.to_string()), Step::Wait(gap)])
        .collect()
}

/// `MYTOOL_DEMO` の値から、作り物の履歴・偽のクリップボード・起動時の操作を作る。知らない値なら `None`。
pub fn scenario(name: &str, now: SystemTime) -> Option<(History, Rc<FakeClipboard>, Vec<Step>)> {
    let ms = Duration::from_millis;
    let (history, clipboard) = fake_history(now);
    let steps = match name {
        "list" => vec![],
        "search" => vec![Step::Type("select".into())],
        "empty" => {
            return Some((
                History::default(),
                Rc::new(FakeClipboard::default()),
                vec![],
            ));
        }
        "restore" => {
            // record.sh は起動から 2 秒待って録り始めるので、最初の状態が映るよう間を置く
            let mut steps = vec![Step::Wait(ms(2_500))];
            steps.extend(typing("select", ms(250)));
            steps.extend([
                Step::Wait(ms(900)),
                Step::Down,
                Step::Wait(ms(900)),
                Step::Enter,
            ]);
            steps
        }
        _ => return None,
    };
    Some((history, clipboard, steps))
}

impl ClipboardScreen {
    pub fn run_script(&mut self, steps: Vec<Step>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            for step in steps {
                if let Step::Wait(d) = step {
                    cx.background_executor().timer(d).await;
                    continue;
                }
                if this.update(cx, |this, cx| this.apply(step, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply(&mut self, step: Step, cx: &mut Context<Self>) {
        match step {
            Step::Wait(_) => {}
            Step::Type(text) => self.search().update(cx, |search, cx| {
                let text = format!("{}{}", search.text(), text);
                search.set_text(text, cx);
            }),
            Step::Up => self.select_previous(cx),
            Step::Down => self.select_next(cx),
            Step::Enter => self.restore_selected(cx),
        }
    }
}
