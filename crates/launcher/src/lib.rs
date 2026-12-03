//! アプリやファイルを名前で探して開くランチャーの、GPUI に依存しない部分。
//!
//! - [`matcher`] — 打った文字で名前を絞り込み、並べる順を決める
//! - [`Launcher`] — 検索語・候補・選択位置の状態
//! - [`AppSource`] / [`Opener`] — アプリの一覧を集める部分と、アプリを開く部分。OS に触るので trait の向こうに置く
//! - [`bundle`] — `.app` の中から、Finder に出る表示名を読む
//! - [`calc`] — 検索欄に打った計算式を読んで、答えを出す
//! - [`files`] — 利用者のファイルを名前で探す。索引（Spotlight）は [`files::FileIndex`] の向こうに置き、待ち方と古い結果の捨て方は [`files::FileLookup`] にある
//! - [`fit`] — 行の幅に収まらない名前を、末尾を「…」にして切る
//! - [`icons`] — 候補の行に出すアイコンを取り出す部分（[`icons::IconSource`]）と、一度読んだものを覚えておく規則（[`icons::IconCache`]）
//! - [`web`] — 打った URL を開く行と、打った言葉をブラウザで検索する行。ブラウザで開く部分（[`web::BrowserOpener`]）は trait の向こうに置く
//! - [`system`] — 画面のロック・スリープ・ゴミ箱を空にするなどのシステムの操作の一覧と名前。操作を行う部分（[`system::SystemRunner`]）は trait の向こうに置く
//! - [`usage`] — 開いた回数と最後に開いた時刻の記録と、そこから出すよく使う度合い。保存は [`usage::UsageStore`] の向こうに置く

pub mod bundle;
pub mod calc;
pub mod files;
pub mod fit;
pub mod icons;
pub mod matcher;
mod source;
mod state;
pub mod system;
pub mod usage;
pub mod web;

pub use source::{AppEntry, AppSource, DirSource, FileOpener, OpenCommand, Opener};
pub use state::{FREQUENT_LIMIT, Hit, Launcher, MatchedName, Selected, SystemStep, Target};
