//! クリップボード履歴の画面を、作り物の履歴と決めておいた操作で動かす（スクリーンショットと動画用）。
//! 本物のクリップボードは読みも書きもしない。ピン留めはメモリにだけ置き、利用者のピン留めのファイルは読みも書きもしない。

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use clipboard_history::image::sample;
use clipboard_history::{
    ClipImage, FakePasteboard, FormatKind, Formatting, History, ImageFormat, Pin,
};
use gpui::Context;

use crate::clipboard::ClipboardScreen;

/// 起動時に流す操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Wait(Duration),
    /// 検索欄の末尾に打ち込む
    Type(String),
    Up,
    Down,
    Enter,
    /// ⇧Enter。選んでいる行を整えて、書式を付けずに戻す
    ShiftEnter,
    /// ⌘P。選んでいる行をピン留めする（ピン留めの行なら外す）
    TogglePin,
    /// ⌘⌫。選んでいる行を消す
    Delete,
    /// ⌘Z。直前に消した行を戻す
    Undo,
    /// 検索欄を空にする
    ClearSearch,
    /// 右のプレビューを、この高さ（ピクセル）だけ下へスクロールする
    ScrollPreview(u32),
    /// Tab。絞り込む種類を次へ（すべて → 文字 → 画像 → URL）
    NextKind,
    /// ⇧Tab。絞り込む種類を前へ
    PreviousKind,
    /// ほかのアプリが文字列をコピーしたことにする。`types` は文字列のほかに載せる型（「履歴に残さないで」の印など）
    Copy {
        text: String,
        types: Vec<&'static str>,
    },
    /// ほかのアプリが画像をコピーしたことにする（作り物の画像）
    CopyImage {
        format: ImageFormat,
        bytes: Vec<u8>,
    },
}

/// デモ 1 本分。
pub struct Demo {
    pub history: History,
    /// 最初からピン留めしてある作り物の文字列（ピン留めした順）
    pub pins: Vec<Pin>,
    /// 画面が読む偽のクリップボード。台本の [`Step::Copy`] もここへ書く
    pub clipboard: Rc<FakePasteboard>,
    pub steps: Vec<Step>,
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

/// `formatted` と `tidy` の台本で履歴に混ぜる、書式付きでコピーしたことにする作り物の文字列。
/// 左はコピーしてから経った秒数。Web のページや文書からコピーしたときのように、前後の空白・改行や、行末の空白、
/// 何行も続く空行を付けてある。1 件目は、ページの字下げごとコピーしたように全行に共通の字下げ（4 文字）も付けてある
const FAKE_FORMATTED: &[(u64, &str)] = &[
    (
        45,
        "\n    見本の製品ページの見出し   \n\n\n\n    本文の 1 行目です。   \n        字下げした補足の行\n\n",
    ),
    (
        8 * 60,
        "見本の議事録  \n- 決まったこと: 次回は 10 日\n- 宿題: 資料の見直し\n\n",
    ),
    (3 * 3_600 + 5 * 60, "  架空の会社案内の住所欄  "),
];

/// 作り物の書式（RTF と HTML）。中身は `text` を太字にしただけのもの
fn fake_formatting(text: &str) -> Option<Formatting> {
    let escaped = text.replace('&', "&amp;").replace('<', "&lt;");
    Formatting::keep(vec![
        (FormatKind::Rtf, b"{\\rtf1\\ansi {\\b sample}}".to_vec()),
        (
            FormatKind::Html,
            format!("<b style=\"font-size:18px;color:#c03\">{escaped}</b>").into_bytes(),
        ),
    ])
}

/// 作り物の文字列に、書式付きの作り物の文字列（[`FAKE_FORMATTED`]）を混ぜた履歴と、一番新しい文字列が残っている偽のクリップボード
pub fn fake_history_with_formatting(now: SystemTime) -> (History, Rc<FakePasteboard>) {
    let at = |ago: u64| now - Duration::from_secs(ago);
    let clipboard = Rc::new(FakePasteboard::new(Some(FAKE_COPIES[0].1)));
    let mut copies: Vec<(u64, &str, bool)> = FAKE_COPIES
        .iter()
        .map(|(ago, text)| (*ago, *text, false))
        .chain(FAKE_FORMATTED.iter().map(|(ago, text)| (*ago, *text, true)))
        .collect();
    copies.sort_by_key(|(ago, ..)| std::cmp::Reverse(*ago));
    let mut history = History::default();
    for (ago, text, formatted) in copies {
        let formatting = formatted.then(|| fake_formatting(text)).flatten();
        history.push_formatted(text, formatting, at(ago));
    }
    history.note_own_write(&*clipboard);
    (history, clipboard)
}

/// 作り物のピン留め。左はピン留めしてから経った秒数（ピン留めした順に並べる）
const FAKE_PINS: &[(u64, &str)] = &[
    (
        9 * 86_400,
        "いつもお世話になっております。\n以下の件、ご確認をお願いいたします。",
    ),
    (6 * 86_400, "https://example.com/meeting/weekly"),
    (2 * 86_400, "SELECT * FROM members WHERE id = ?;"),
];

/// 作り物の画像 1 枚。リポジトリの中で描いた単色と図形だけで、利用者の画像は使わない
struct FakeImage {
    /// コピーしてから経った秒数
    ago: u64,
    width: u32,
    height: u32,
    format: ImageFormat,
    /// 背景の色と、図形の色（`None` なら一色だけ）
    bg: [u8; 3],
    fg: Option<[u8; 3]>,
}

impl FakeImage {
    fn bytes(&self) -> Vec<u8> {
        match self.fg {
            Some(fg) => sample::shapes(self.width, self.height, self.bg, fg, self.format),
            None => sample::solid(self.width, self.height, self.bg, self.format),
        }
    }
}

/// `images` の台本で履歴に混ぜる作り物の画像（新しい順）。スクリーンショットらしい横長の PNG、
/// TIFF の単色、縦長の TIFF の図形
const FAKE_IMAGES: &[FakeImage] = &[
    FakeImage {
        ago: 90,
        width: 1280,
        height: 720,
        format: ImageFormat::Png,
        bg: [32, 52, 92],
        fg: Some([240, 170, 60]),
    },
    FakeImage {
        ago: 30 * 60,
        width: 640,
        height: 480,
        format: ImageFormat::Tiff,
        bg: [60, 150, 90],
        fg: None,
    },
    FakeImage {
        ago: 3 * 3_600,
        width: 300,
        height: 600,
        format: ImageFormat::Tiff,
        bg: [230, 230, 220],
        fg: Some([180, 60, 120]),
    },
];

/// プレビューの台本で履歴に足す、作り物の長い複数行の文字列（会議のメモ）。プレビューの高さに収まらない行数にして、
/// プレビューの中だけでスクロールすることと、長い URL の折り返しを見せる
pub const FAKE_MEMO: &str = "週次の打ち合わせメモ（作り物）

日時: 12 月 3 日 15:00〜16:00
場所: 第 2 会議室

1. 先週の振り返り
   - 一覧の検索が速くなった
   - 画像の行に縮小画像が出るようになった
2. 今週やること
   - プレビューで中身を全部見られるようにする
   - 資料の置き場所をそろえる
3. 決まったこと
   - 資料は前日の 17 時までに共有する
   - 議事録は当番が書く

参考: https://example.com/docs/meetings/weekly/2026-12-03/agenda-and-notes?section=decisions

宿題
- 資料のひな形を作る（担当: 見本さん）
- 次回の会議室を取る（担当: 例示さん）
- 先週の宿題の残りを確かめる

次回は 12 月 10 日 15:00 から。
資料が間に合わないときは、前日までにひと言ください。";

/// 折り返しの台本で履歴に足す、作り物の長い箇条書きのメモ。箇条書き・入れ子・中黒・番号付きの長い項目で、
/// 折り返した行が本文の頭にそろうこと（ぶら下げ字下げ）と、「。」「、」「）」が行の頭に来ないこと（行頭禁則）を見せる。
/// プレビューの高さに収まらない長さにして、右端のスクロールバーも出す
pub const FAKE_WRAP_MEMO: &str = "リリース前の確認メモ（作り物）

- 一覧の行を選ぶと、右のプレビューに中身が全部出る。長い行は折り返して続きを見せる。
- 箇条書きの 2 行目以降は、1 行目の本文の頭にそろえる。印の下に字が回り込まないので、項目の切れ目が分かる。
  - 入れ子の項目も、自分の字下げの位置にそろえる。深くしても読める。
・中黒の項目も同じ。句読点や閉じ括弧（「。」や「）」など）が行の頭に来ないよう、折り返す位置を前にずらす。
1. 番号付きの手順も、番号の後ろの本文の頭にそろえる。手順が長くなっても番号だけが左に見える。
2. 次の手順。プレビューの高さを超えたら、右端に細いスクロールバーが出る。
3. 最後の手順（ここまで来たら確認は終わり）。

印の無い行は、折り返しても左端から続ける。普通の文章はこれまでどおり読める。

宿題
- 見本さんが、確認の手順を次回までに書き足す（担当: 見本さん）。
- 例示さんが、次の会議室を取る。";

/// 禁則の台本で履歴に足す、作り物のメモ。デモの窓のプレビュー（1 行に全角 19 字）で折り返すと、
/// 開く括弧「「」「（」が行の終わりに、小書きの仮名「ェ」「ッ」・長音「ー」・繰り返し記号「々」が行の頭に来る行を並べ、
/// それらを避けて自然な位置で折り返すこと（行末禁則・行頭禁則）を見せる
pub const FAKE_KINSOKU_MEMO: &str = "折り返しの確認メモ（作り物）

次の打ち合わせでは、まず最初に資料の「確認の手順」を読み合わせる。
細かい部分は、来週の打ち合わせまでにチェックして直す。
準備ができたら、画面の右上にある青いロックを外す。
読みにくい箇所は、次の回でまとめてコピーし、レビューに回す。
作業の順番は、担当の人がそれぞれ日々（毎朝）確かめる。
見直しの会には、毎週の決まった曜日に人々が集まる。";

/// プレビューの台本で [`FAKE_MEMO`] をコピーしたことにする時刻（何秒前か）。一覧では「cargo test」の次に並ぶ
const FAKE_MEMO_AGO: u64 = 60;

/// プレビューの台本で使う履歴。文字列と画像を混ぜた履歴に、長い複数行のメモを足す
pub fn fake_history_for_preview(now: SystemTime) -> (History, Rc<FakePasteboard>) {
    let (mut history, clipboard) = fake_history_with_images(now);
    history.insert_by_time(FAKE_MEMO, now - Duration::from_secs(FAKE_MEMO_AGO));
    (history, clipboard)
}

/// `images-restore` の台本で、録っている間に新しくコピーする作り物の画像（スクリーンショットらしい PNG）
pub fn fake_new_image() -> Vec<u8> {
    sample::shapes(1440, 900, [20, 20, 28], [90, 200, 220], ImageFormat::Png)
}

/// 作り物の文字列と画像を混ぜた履歴と、一番新しい文字列が残っている偽のクリップボード
pub fn fake_history_with_images(now: SystemTime) -> (History, Rc<FakePasteboard>) {
    let at = |ago: u64| now - Duration::from_secs(ago);
    let clipboard = Rc::new(FakePasteboard::new(Some(FAKE_COPIES[0].1)));
    // 文字列と画像を、コピーした時刻の古い順に入れる（History は先頭に入れていく）
    let mut copies: Vec<(u64, Option<&str>, Option<&FakeImage>)> = FAKE_COPIES
        .iter()
        .map(|(ago, text)| (*ago, Some(*text), None))
        .chain(FAKE_IMAGES.iter().map(|i| (i.ago, None, Some(i))))
        .collect();
    copies.sort_by_key(|(ago, ..)| std::cmp::Reverse(*ago));
    let mut history = History::default();
    for (ago, text, image) in copies {
        if let Some(text) = text {
            history.push(text, at(ago));
        } else if let Some(image) = image {
            let image =
                ClipImage::new(image.format, image.bytes()).expect("作り物の画像が読めない");
            history.push_image(image, at(ago));
        }
    }
    // 一番新しい文字列はクリップボードに残っているもの。起動してすぐに重ねて数えないよう、今の変更回数を覚える
    history.note_own_write(&*clipboard);
    (history, clipboard)
}

/// 作り物のピン留め。最後にコピーした時刻はピン留めした時刻と同じにする
pub fn fake_pins(now: SystemTime) -> Vec<Pin> {
    FAKE_PINS
        .iter()
        .map(|(ago, text)| {
            let at = now - Duration::from_secs(*ago);
            Pin {
                text: (*text).into(),
                pinned_at: at,
                copied_at: at,
            }
        })
        .collect()
}

/// 作り物の履歴と、最後のコピーが残っている偽のクリップボード。常駐のデモ（`resident_demo`）でも使う
pub fn fake_history(now: SystemTime) -> (History, Rc<FakePasteboard>) {
    let at = |ago: u64| now - Duration::from_secs(ago);
    let mut history = History::default();
    // 古い順にコピーしたことにする。一番新しいものは、クリップボードに残っている状態から読ませる
    let (newest, older) = FAKE_COPIES.split_first().expect("作り物の履歴が空");
    for (ago, text) in older.iter().rev() {
        history.push(text, at(*ago));
    }
    let clipboard = Rc::new(FakePasteboard::new(Some(newest.1)));
    history.observe(&*clipboard, at(newest.0));
    (history, clipboard)
}

fn copy(text: &str, types: &[&'static str]) -> Step {
    Step::Copy {
        text: text.into(),
        types: types.to_vec(),
    }
}

fn typing(text: &str, gap: Duration) -> Vec<Step> {
    text.chars()
        .flat_map(|c| [Step::Type(c.to_string()), Step::Wait(gap)])
        .collect()
}

/// `concealed` の台本で、印を付けてコピーする作り物の文字列。どれも一覧に出てはいけない
pub const FAKE_CONCEALED: &[(&str, &str)] = &[
    (
        "org.nspasteboard.ConcealedType",
        "作り物のパスワード-印その1",
    ),
    ("com.agilebits.onepassword", "作り物のパスワード-印その2"),
    (
        "org.nspasteboard.TransientType",
        "作り物の一時的な文字列-印その3",
    ),
    (
        "org.nspasteboard.AutoGeneratedType",
        "作り物の自動の文字列-印その4",
    ),
];

/// 種類で絞り込む台本（`kind-*`）で履歴に足す、作り物の URL。左はコピーしてから経った秒数。
/// 文の中に URL を含むだけの行は「文字」に入ることを見せるため、2 件目は文にしてある
const FAKE_URLS: &[(u64, &str)] = &[
    (7 * 60, "https://example.org/blog/2026/12/release-notes"),
    (
        30 * 60,
        "議事録はこちらです https://example.com/notes/weekly",
    ),
    (6 * 3_600, "http://localhost:8080/admin/settings"),
];

/// 種類で絞り込む台本で使う履歴。文字列と画像を混ぜた履歴に、[`FAKE_URLS`] を足す
pub fn fake_history_with_urls(now: SystemTime) -> (History, Rc<FakePasteboard>) {
    let (mut history, clipboard) = fake_history_with_images(now);
    for (ago, text) in FAKE_URLS {
        history.insert_by_time(text, now - Duration::from_secs(*ago));
    }
    (history, clipboard)
}

/// `delete` の台本で、間違ってコピーしたことにして消す作り物の文字列
pub const FAKE_MISTAKE: &str = "作り物のパスワード（間違ってコピーした例）";

/// `MYTOOL_DEMO` の値から、作り物の履歴・偽のクリップボード・起動時の操作を作る。知らない値なら `None`。
pub fn scenario(name: &str, now: SystemTime) -> Option<Demo> {
    let ms = Duration::from_millis;
    let (history, clipboard) = fake_history(now);
    let mut pins = Vec::new();
    let steps = match name {
        "list" => vec![],
        "search" => vec![Step::Type("select".into())],
        "empty" => {
            return Some(Demo {
                history: History::default(),
                pins,
                clipboard: Rc::new(FakePasteboard::default()),
                steps: vec![],
            });
        }
        // ピン留めが 3 件ある一覧
        "pins" => {
            pins = fake_pins(now);
            vec![]
        }
        // ピン留めと履歴の両方を「select」で絞り込んだところ
        "pins-search" => {
            pins = fake_pins(now);
            vec![Step::Type("select".into())]
        }
        // 起動し直した直後。ピン留めだけが残り、履歴は空
        "pins-only" => {
            return Some(Demo {
                history: History::default(),
                pins: fake_pins(now),
                clipboard: Rc::new(FakePasteboard::default()),
                steps: vec![],
            });
        }
        // 履歴の行を ⌘P でピン留めし、検索で両方から絞り込み、最後にピン留めを 1 つ外す
        "pin" => {
            pins = fake_pins(now)[..2].to_vec();
            let pause = ms(900);
            // record.sh は起動から 2 秒待って録り始めるので、最初の状態が映るよう間を置く
            let mut steps = vec![Step::Wait(ms(2_500))];
            // ピン留め 2 行の下の、履歴の 2 行目（SQL の文）まで降りる
            for _ in 0..3 {
                steps.extend([Step::Down, Step::Wait(ms(450))]);
            }
            steps.extend([Step::Wait(pause), Step::TogglePin, Step::Wait(ms(1_800))]);
            steps.extend(typing("select", ms(200)));
            steps.extend([Step::Wait(ms(1_800)), Step::ClearSearch, Step::Wait(pause)]);
            // 一番上のピン留めを外すと、最後にコピーした時刻の位置で履歴に戻る
            steps.extend([Step::TogglePin, Step::Wait(ms(2_000))]);
            steps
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
        // 文字列と画像が混ざった一覧
        "images" => {
            let (history, clipboard) = fake_history_with_images(now);
            return Some(Demo {
                history,
                pins: fake_pins(now)[..1].to_vec(),
                clipboard,
                steps: vec![],
            });
        }
        // 「画像」で絞り込んだところ。画像の行だけが残る
        "images-search" => {
            let (history, clipboard) = fake_history_with_images(now);
            return Some(Demo {
                history,
                pins: fake_pins(now)[..1].to_vec(),
                clipboard,
                steps: vec![Step::Type("画像".into())],
            });
        }
        // 画像を新しくコピーすると先頭に入り、⌘P では「ピン留めできない」と知らせ、Enter でクリップボードへ戻す
        "images-restore" => {
            let (history, clipboard) = fake_history_with_images(now);
            let pause = ms(1_200);
            // record.sh は起動から 2 秒待って録り始めるので、最初の状態が映るよう間を置く
            let mut steps = vec![
                Step::Wait(ms(2_500)),
                Step::CopyImage {
                    format: ImageFormat::Png,
                    bytes: fake_new_image(),
                },
                Step::Wait(ms(1_800)),
            ];
            // 先頭（今コピーした画像）から、2 つ目の画像（1280×720）まで降りる
            for _ in 0..2 {
                steps.extend([Step::Down, Step::Wait(ms(500))]);
            }
            steps.extend([Step::Wait(pause), Step::TogglePin, Step::Wait(ms(2_200))]);
            steps.push(Step::Enter);
            steps.push(Step::Wait(ms(2_000)));
            return Some(Demo {
                history,
                pins: Vec::new(),
                clipboard,
                steps,
            });
        }
        // 右のプレビューに、選んでいる長い複数行のメモを全部出したところ。一覧はピン留め 1 行・「cargo test」・メモの順
        "preview" => {
            let (history, clipboard) = fake_history_for_preview(now);
            return Some(Demo {
                history,
                pins: fake_pins(now)[..1].to_vec(),
                clipboard,
                steps: vec![Step::Down, Step::Down],
            });
        }
        // 長い箇条書きのメモを選び、折り返した行が本文の頭にそろい、句読点が行の頭に来ず、右端にスクロールバーが出たところ。
        // 一覧はピン留め 1 行・「cargo test」・メモの順
        // `preview-wrap-scrolled` は下までスクロールして、つまみが下端へ動いたところ。
        // `preview-wrap-scroll` は動画用で、少しずつ下まで送り、上へ戻す。収まる行（cargo test）を選ぶとつまみが消える
        "preview-wrap" | "preview-wrap-scrolled" | "preview-wrap-scroll" => {
            let (mut history, clipboard) = fake_history_with_images(now);
            history.insert_by_time(FAKE_WRAP_MEMO, now - Duration::from_secs(FAKE_MEMO_AGO));
            let mut steps = vec![Step::Down, Step::Down];
            match name {
                "preview-wrap-scrolled" => steps.push(Step::ScrollPreview(10_000)),
                "preview-wrap-scroll" => {
                    // record.sh は起動から 2 秒待って録り始めるので、最初の状態が映るよう間を置く
                    steps.insert(0, Step::Wait(ms(2_500)));
                    // メモを選んで、つまみが上端にある状態を見せてから送る
                    steps.push(Step::Wait(ms(1_200)));
                    for _ in 0..8 {
                        steps.extend([Step::Wait(ms(250)), Step::ScrollPreview(30)]);
                    }
                    steps.extend([
                        Step::Wait(ms(1_200)),
                        Step::Up,
                        Step::Wait(ms(1_500)),
                        Step::Down,
                        Step::Wait(ms(1_500)),
                    ]);
                }
                _ => {}
            }
            return Some(Demo {
                history,
                pins: fake_pins(now)[..1].to_vec(),
                clipboard,
                steps,
            });
        }
        // 禁則を見せるメモを選び、開く括弧を行の終わりに、「ッ」「ー」などを行の頭に置かずに折り返したところ。
        // 一覧はピン留め 1 行・「cargo test」・メモの順
        "preview-kinsoku" => {
            let (mut history, clipboard) = fake_history_with_images(now);
            history.insert_by_time(FAKE_KINSOKU_MEMO, now - Duration::from_secs(FAKE_MEMO_AGO));
            return Some(Demo {
                history,
                pins: fake_pins(now)[..1].to_vec(),
                clipboard,
                steps: vec![Step::Down, Step::Down],
            });
        }
        // 画像の行（1280×720）を選び、プレビューに大きく出したところ
        "preview-image" => {
            let (history, clipboard) = fake_history_for_preview(now);
            return Some(Demo {
                history,
                pins: fake_pins(now)[..1].to_vec(),
                clipboard,
                steps: vec![Step::Down, Step::Down, Step::Down],
            });
        }
        // 「資料」で絞り込み、プレビューで一致した部分を強調したところ。先頭のメモを選んでいる
        "preview-search" => {
            let (history, clipboard) = fake_history_for_preview(now);
            return Some(Demo {
                history,
                pins: fake_pins(now)[..1].to_vec(),
                clipboard,
                steps: vec![Step::Type("資料".into())],
            });
        }
        // ↑↓ で選び直すとプレビューが切り替わり、検索で絞ると一致した部分が強調される流れ（動画用）
        "preview-browse" => {
            let (history, clipboard) = fake_history_for_preview(now);
            // record.sh は起動から 2 秒待って録り始めるので、最初の状態が映るよう間を置く
            let mut steps = vec![Step::Wait(ms(2_500))];
            // ピン留め・cargo test・メモ・画像・SQL・画像…と、文字列と画像を交互に見ていく
            for _ in 0..6 {
                steps.extend([Step::Down, Step::Wait(ms(900))]);
            }
            steps.extend([Step::Wait(ms(600))]);
            steps.extend(typing("資料", ms(400)));
            steps.extend([Step::Wait(ms(1_500)), Step::Down, Step::Wait(ms(1_500))]);
            steps.extend([Step::Up, Step::Wait(ms(1_500))]);
            return Some(Demo {
                history,
                pins: fake_pins(now)[..1].to_vec(),
                clipboard,
                steps,
            });
        }
        // 間違ってコピーした作り物のパスワードを ⌘⌫ で消した直後。画面の下に「消しました ⌘Z で戻す」が出ている。
        // screenshot.sh は起動から 4 秒で撮り、案内は消してから 5 秒出るので、1.5 秒あたりで消す
        "delete" => {
            pins = fake_pins(now)[..2].to_vec();
            vec![
                Step::Wait(ms(400)),
                copy(FAKE_MISTAKE, &[]),
                // 画面は 0.5 秒ごとにクリップボードを見るので、一覧に入るのを待つ
                Step::Wait(ms(900)),
                // 新しいコピーが入ると一番上（ピン留めの 1 行目）を選ぶので、ピン留め 2 行の下の履歴の先頭まで降りる
                Step::Down,
                Step::Down,
                Step::Wait(ms(200)),
                Step::Delete,
            ]
        }
        // 消して ⌘Z で戻す流れ。ピン留めの行・検索で絞った履歴の行・画像の行を消して戻し、
        // 最後は戻さずに置いて、案内が時間で消えるところまで録る
        "delete-undo" => {
            let (history, clipboard) = fake_history_with_images(now);
            let pause = ms(1_400);
            // record.sh は起動から 2 秒待って録り始めるので、最初の状態が映るよう間を置く
            let mut steps = vec![Step::Wait(ms(2_500))];
            // 1. ピン留めの 2 行目を消して戻す
            steps.extend([Step::Down, Step::Wait(ms(700))]);
            steps.extend([
                Step::Delete,
                Step::Wait(pause),
                Step::Undo,
                Step::Wait(pause),
            ]);
            // 2. 「select」で絞り、履歴の行を消して戻す。絞り込みはそのまま
            steps.extend(typing("select", ms(180)));
            steps.extend([Step::Wait(ms(700)), Step::Down, Step::Wait(ms(700))]);
            steps.extend([
                Step::Delete,
                Step::Wait(pause),
                Step::Undo,
                Step::Wait(pause),
            ]);
            steps.extend([Step::ClearSearch, Step::Wait(ms(900))]);
            // 3. 画像の行（ピン留め 2 行の下の、履歴の 2 行目）を消して戻す
            for _ in 0..3 {
                steps.extend([Step::Down, Step::Wait(ms(450))]);
            }
            steps.extend([
                Step::Delete,
                Step::Wait(pause),
                Step::Undo,
                Step::Wait(pause),
            ]);
            // 4. 1 つ上の行を消したまま置くと、案内は 5 秒で消え、もう戻せない
            steps.extend([Step::Up, Step::Wait(ms(700))]);
            steps.extend([Step::Delete, Step::Wait(ms(6_500))]);
            return Some(Demo {
                history,
                pins: fake_pins(now)[..2].to_vec(),
                clipboard,
                steps,
            });
        }
        // 書式付きでコピーした行に「書式あり」の印が付いた一覧。書式付きの 1 行目（上から 2 行目）を選んでおく
        "formatted" => {
            let (history, clipboard) = fake_history_with_formatting(now);
            return Some(Demo {
                history,
                pins,
                clipboard,
                steps: vec![Step::Wait(ms(300)), Step::Down],
            });
        }
        // 書式付きの行（上から 2 行目）を選び、⇧Enter で整えて戻す。整えた文字列が知らせに出る
        "tidy" => {
            let (history, clipboard) = fake_history_with_formatting(now);
            // record.sh は起動から 2 秒待って録り始めるので、最初の状態が映るよう間を置く
            return Some(Demo {
                history,
                pins,
                clipboard,
                steps: vec![
                    Step::Wait(ms(2_500)),
                    Step::Down,
                    Step::Wait(ms(1_200)),
                    Step::ShiftEnter,
                ],
            });
        }
        // 種類で絞り込んだところ。`kind-image` は Tab を 2 回押して「画像」、`kind-url` は ⇧Tab で「URL」、
        // `kind-none` は「画像」を選んで「メモ」と打ち、画像の行が 0 件になったところ。
        // `kind-switch` は動画用で、Tab で 1 つずつ回して「すべて」に戻り、⇧Tab で「URL」へ戻る
        "kind-image" | "kind-url" | "kind-none" | "kind-switch" => {
            let (history, clipboard) = fake_history_with_urls(now);
            let steps = match name {
                "kind-image" => vec![Step::NextKind, Step::NextKind],
                "kind-url" => vec![Step::PreviousKind],
                "kind-none" => vec![Step::NextKind, Step::NextKind, Step::Type("メモ".into())],
                _ => {
                    // record.sh は起動から 2 秒待って録り始めるので、最初の状態が映るよう間を置く
                    let mut steps = vec![Step::Wait(ms(2_500))];
                    for _ in 0..4 {
                        steps.extend([Step::NextKind, Step::Wait(ms(1_500))]);
                    }
                    steps.extend([Step::PreviousKind, Step::Wait(ms(1_000))]);
                    steps.extend([Step::Down, Step::Wait(ms(1_200))]);
                    steps
                }
            };
            return Some(Demo {
                history,
                pins: fake_pins(now),
                clipboard,
                steps,
            });
        }
        "concealed" => {
            // 印の無いコピーで印付きのコピーを挟む。画面は 0.5 秒ごとに見に行くので、1 件ずつ見えるよう間を空ける
            let gap = ms(700);
            let mut steps = vec![copy("印の無いコピー 1（一覧に入る）", &[]), Step::Wait(gap)];
            for (marker, text) in FAKE_CONCEALED {
                steps.extend([copy(text, &[marker]), Step::Wait(gap)]);
            }
            steps.push(copy(
                "印の無いコピー 2（一覧に入る。間にコピーした印付きの 4 件は入らない）",
                &[],
            ));
            steps
        }
        _ => return None,
    };
    Some(Demo {
        history,
        pins,
        clipboard,
        steps,
    })
}

impl ClipboardScreen {
    /// 台本を流す。[`Step::Copy`] は `clipboard`（偽物）へ書く。
    pub fn run_script(
        &mut self,
        steps: Vec<Step>,
        clipboard: Rc<FakePasteboard>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            for step in steps {
                match step {
                    Step::Wait(d) => {
                        cx.background_executor().timer(d).await;
                        continue;
                    }
                    Step::Copy { text, types } => {
                        clipboard.copy_with_types(&text, &types);
                        continue;
                    }
                    Step::CopyImage { format, bytes } => {
                        clipboard.copy_image(format, bytes, &[]);
                        continue;
                    }
                    _ => {}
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
            Step::Wait(_) | Step::Copy { .. } | Step::CopyImage { .. } => {}
            Step::Type(text) => self.search().update(cx, |search, cx| {
                let text = format!("{}{}", search.text(), text);
                search.set_text(text, cx);
            }),
            Step::Up => self.select_previous(cx),
            Step::Down => self.select_next(cx),
            Step::Enter => self.restore_selected(cx),
            Step::ShiftEnter => self.restore_selected_tidied(cx),
            Step::TogglePin => self.toggle_pin_selected(cx),
            Step::Delete => self.delete_selected(cx),
            Step::Undo => self.undo_delete(cx),
            Step::ClearSearch => self
                .search()
                .update(cx, |search, cx| search.set_text(String::new(), cx)),
            Step::ScrollPreview(dy) => self.scroll_preview_by(dy as f32, cx),
            Step::NextKind => self.next_kind(cx),
            Step::PreviousKind => self.previous_kind(cx),
        }
    }
}
