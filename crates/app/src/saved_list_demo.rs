//! 「保存した条件書」の一覧を撮るための、作り物の条件書と作り物のゴミ箱。ファイルには書かず、メモリにだけ置く。
//! 利用者の置き場を読まず、本物のゴミ箱にも触らないので、手元の本物の条件書が写ったり消えたりすることはない。

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use request::saved::{self, Library, SavedDoc};

use crate::composer::NoTrash;
use request::store::{RequestStore, file_stem};
use request::trash::Trash;

use hootl::Runs;
use hootl::host::MemoryHost;
use hootl::marks::{Marks, MemoryLaunchStore};

/// 作り物のゴミ箱の場所。ゴミ箱へ移した条件書は、この下に同じ名前で置いたことにする
const TRASH_DIR: &str = "/demo/.Trash";

/// メモリに置いた条件書。ゴミ箱の偽物も兼ね、ゴミ箱へ移したものは一覧から外して覚えておく。テストでも使う
#[derive(Default)]
pub struct MemoryLibrary {
    docs: Vec<SavedDoc>,
    texts: HashMap<PathBuf, String>,
    /// ゴミ箱の中の場所 → ゴミ箱へ移した条件書
    trashed: RefCell<HashMap<PathBuf, SavedDoc>>,
    /// ゴミ箱へ移して、まだ戻していない条件書の元の場所
    gone: RefCell<Vec<PathBuf>>,
    /// 呼ばれたゴミ箱の操作（「trash 元の場所」「restore ゴミ箱の中 -> 元の場所」）。テストで確かめるために出す
    pub trash_calls: RefCell<Vec<String>>,
    /// 立てると、ゴミ箱へ移す操作を失敗させる
    pub fail_trash: bool,
}

impl MemoryLibrary {
    /// `dir` の下に、`saved_at` に保存したものとして `text` を置く。名前は本物の保存と同じ形にする
    pub fn add(&mut self, dir: &Path, saved_at: SystemTime, text: &str) -> PathBuf {
        self.add_named(dir, &format!("{}.md", file_stem(saved_at)), saved_at, text)
    }

    /// 名前を決めて置く。手で名前を変えたファイルを作るために使う
    pub fn add_named(
        &mut self,
        dir: &Path,
        name: &str,
        saved_at: SystemTime,
        text: &str,
    ) -> PathBuf {
        let path = dir.join(name);
        self.docs.push(SavedDoc {
            path: path.clone(),
            title: saved::title_of(text),
            saved_at,
        });
        self.texts.insert(path.clone(), text.into());
        path
    }
}

impl Library for MemoryLibrary {
    fn list(&self) -> io::Result<Vec<SavedDoc>> {
        let gone = self.gone.borrow();
        let mut docs: Vec<_> = self
            .docs
            .iter()
            .filter(|doc| !gone.contains(&doc.path))
            .cloned()
            .collect();
        saved::sort_newest_first(&mut docs);
        Ok(docs)
    }

    fn read(&self, path: &Path) -> io::Result<String> {
        if self.gone.borrow().iter().any(|p| p == path) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "ゴミ箱へ移した"));
        }
        self.texts
            .get(path)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "無い"))
    }
}

impl Trash for MemoryLibrary {
    fn trash(&self, path: &Path) -> io::Result<PathBuf> {
        self.trash_calls
            .borrow_mut()
            .push(format!("trash {}", path.display()));
        if self.fail_trash {
            return Err(io::Error::other("ゴミ箱へ移せない"));
        }
        let doc = self
            .list()?
            .into_iter()
            .find(|doc| doc.path == path)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "無い"))?;
        let trashed = Path::new(TRASH_DIR).join(path.file_name().unwrap_or_default());
        self.trashed.borrow_mut().insert(trashed.clone(), doc);
        self.gone.borrow_mut().push(path.to_path_buf());
        Ok(trashed)
    }

    fn restore(&self, trashed: &Path, original: &Path) -> io::Result<()> {
        self.trash_calls.borrow_mut().push(format!(
            "restore {} -> {}",
            trashed.display(),
            original.display()
        ));
        if self.trashed.borrow_mut().remove(trashed).is_none() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "ゴミ箱に無い"));
        }
        self.gone.borrow_mut().retain(|p| p != original);
        Ok(())
    }
}

const CALC: &str = "# 今回の条件: ランチャーで計算する\n\n## ゴール\n\nランチャーの検索欄に `=1+2` と打つと、候補の先頭に計算の結果が出る。\n\n## 受け入れ基準\n\n1. `=` で始まる入力を計算式として解釈し、結果を候補の先頭に出す\n   - 四則演算と括弧を扱う\n   - 解釈できない式は候補を出さない\n2. 結果の候補で Enter を押すと、結果がクリップボードに入る\n3. 計算の解釈は GPUI に依存しない `crates/calc` にあり、テストで確かめている\n\n## やらないこと\n\n- 関数（`sqrt` など）と単位の換算\n\n## 上限\n\n- 2 時間、または `scripts/verify.sh` の実行 40 回\n";
const CLIPBOARD: &str = "# 今回の条件: クリップボードの履歴\n\n## ゴール\n\nコピーしたテキストを 50 件まで覚えておき、選んで貼り付け直せる。\n\n## 受け入れ基準\n\n1. テキストをコピーすると履歴の先頭に入り、51 件目は消える\n2. 履歴の項目を選ぶと、その文字列がクリップボードに入る\n\n## やらないこと\n\n- 画像の履歴\n- 終了後も履歴を残すこと\n\n## 上限\n\n- 2 時間、または `scripts/verify.sh` の実行 40 回\n";
const KEYMAP: &str = "# 今回の条件：キー設定の画面で、割り当ての重なりを知らせる\n\n## ゴール\n\n同じキーを 2 つの操作に割り当てたとき、保存する前に気づける。\n\n## 受け入れ基準\n\n1. 重なった割り当ての行に印を付け、どの操作と重なったかを出す\n2. 重なりが残っていると保存できない\n\n## やらないこと\n\n- OS のショートカットとの重なりの検出\n";
const UNTITLED: &str = "ランチャーの候補に、最近開いたファイルも出したい\n\n- 開いたアプリと同じ一覧に混ぜる\n- まだ AI と話していない思いつきのメモ\n";
const NOTES: &str = "# 常駐の窓の大きさについてのメモ\n\n- 小さい画面では幅を狭くしたい\n";
const PREFIX_ONLY: &str = "# 今回の条件:\n\n## ゴール\n\n題を書き忘れた条件書\n";
const MENU: &str = "# 今回の条件: 常駐アプリのメニューに、画面ごとのショートカットを出す\n\n## ゴール\n\nメニューバーのメニューを開くと、各画面を出すキーが分かる。\n\n## 受け入れ基準\n\n1. メニューの各項目の右に、その画面を出すキーを出す\n\n## やらないこと\n\n- メニューからキーを変えること\n";

/// デモの台本 `name` で使う条件書の置き場とゴミ箱。一覧の台本でなければ、デモの保存先（本物の置き場とは別）を読み、
/// ゴミ箱へは移さない（[`NoTrash`]）
pub fn library(name: &str, data_dir: &Path, now: SystemTime) -> (Rc<dyn Library>, Rc<dyn Trash>) {
    let store = RequestStore::new(data_dir);
    let dir = store.dir().to_path_buf();
    let ago = |secs: u64| now - Duration::from_secs(secs);
    const MIN: u64 = 60;
    const HOUR: u64 = 60 * MIN;
    const DAY: u64 = 24 * HOUR;
    match name {
        "saved-list"
        | "saved-list-tour"
        | "saved-list-trashed"
        | "saved-list-trash-tour"
        | "saved-list-trashed-all"
        | "saved-list-launch-confirm"
        | "saved-list-launch-again"
        | "saved-list-launched"
        | "saved-list-launch-unset"
        | "saved-list-launch-no-script"
        | "saved-list-launch-tour" => {
            let mut library = MemoryLibrary::default();
            library.add(&dir, ago(25 * MIN), CALC);
            library.add(&dir, ago(DAY + 3 * HOUR), CLIPBOARD);
            library.add(&dir, ago(3 * DAY), KEYMAP);
            library.add(&dir, ago(5 * DAY), NOTES);
            library.add(&dir, ago(6 * DAY), PREFIX_ONLY);
            library.add(&dir, ago(9 * DAY), UNTITLED);
            library.add(&dir, ago(40 * DAY), MENU);
            let library = Rc::new(library);
            (library.clone(), library)
        }
        "saved-list-empty" => {
            let library = Rc::new(MemoryLibrary::default());
            (library.clone(), library)
        }
        _ => (Rc::new(store), Rc::new(NoTrash)),
    }
}

/// デモの台本 `name` で使う回の起動。本物の `hootl.sh` は走らせず、起動しようとした内容を覚えるだけの偽物にする。
///
/// - 設定ファイルは作り物のホームの下の `~/src/mytool` を指し、そこに `scripts/hootl.sh` があることにする
/// - `saved-list-launch-unset` は設定ファイルが無い、`saved-list-launch-no-script` は置き場にスクリプトが無い状態
/// - 起動の台本では、3 行目の条件書（キー設定）を 3 日前に起動したことにして、「起動済み」の印が残っている様子を見せる
pub fn runs(name: &str, data_dir: &Path, library: &dyn Library, now: SystemTime) -> Runs {
    let home = crate::demo::home();
    let settings = hootl::settings::path_in(data_dir);
    let repo = home.join("src/mytool");
    let host = MemoryHost::default();
    if name != "saved-list-launch-unset" {
        host.put(&settings, r#"{ "repo": "~/src/mytool" }"#);
    }
    if name != "saved-list-launch-no-script" {
        host.touch(repo.join(hootl::SCRIPT));
    }
    let docs = library.list().unwrap_or_default();
    for doc in &docs {
        host.touch(&doc.path);
    }
    let mut marks = Marks::default();
    if name.starts_with("saved-list-launch")
        && let Some(keymap) = docs.get(2)
    {
        marks.record(
            &keymap.path,
            now - Duration::from_secs(3 * 24 * 60 * 60 + 2 * 60 * 60),
        );
    }
    Runs::new(
        settings,
        Some(home),
        Rc::new(host),
        Box::new(MemoryLaunchStore::with(marks)),
    )
    .0
}
