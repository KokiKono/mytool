# mytool で作業するエージェントへ

mytool は macOS 用の常駐ツールで、GPUI（Zed の UI フレームワーク）で作る。外部のアプリ（クリップボード履歴、ランチャー、キー設定など）を少しずつこの 1 本に取り込んでいく。

## このリポジトリは public

次のものをコミットしない。`scripts/leak-check.sh` が pre-commit・CI・採点器で止めるが、検査に頼らず書かないこと。

- 実在の会社名・社内のプロダクト名・人名・取引先名
- ホームディレクトリの絶対パス（`~` か `$HOME` で書く）、メールアドレス（例には `example.com`）
- トークン・鍵・パスワード
- 利用者の実データ（クリップボードの中身、実際のログ、実際に入力された要望文）

実データは開発にも使わない。テストとスクリーンショットは、リポジトリ内の作り物のデータだけで行う。見ていないものは書きようがないので、これが一番確実な対策になる。

## 構成

- `crates/app` — GPUI のシェル（バイナリ名 `mytool`）
- 機能を足すときは `crates/<機能名>` を作り、GPUI に依存しない部分（状態遷移・パース・保存）をそちらに寄せる。GPUI に依存する部分は `#[gpui::test]` でしか確かめられないので、薄く保つ
- OS や外部プロセス（`claude` CLI、クリップボード、ファイルの保存先）には trait を挟み、テストでは偽物に差し替える

## 確かめ方

- `scripts/verify.sh` — fmt / clippy / test / 漏洩検査。全部通ること
- `scripts/screenshot.sh <png>` — アプリを起動してウィンドウを撮る。見た目を変えたら撮って自分で見る
- `scripts/record.sh <mp4> [秒]` — アプリを起動してウィンドウを動画で録る。動きを変えたら録る
- 撮るときはデモ起動（`MYTOOL_DEMO`）にする。デモのウィンドウはフォーカスを奪わず、画面の外に置く（`crates/app/src/main.rs`）。人の作業中に撮るので、新しく足す画面もこの置き方に合わせ、デモ以外の起動で撮らない

## HOOTL で動いているとき（`MYTOOL_HOOTL=1`）

`scripts/hootl.sh` が回ごとの worktree（ブランチ `hootl/<日時>-<条件書の名前>`）を作り、そこで対話なしで起動している。今回の条件は `$MYTOOL_RUN_DIR/CONDITIONS.md` にある。リポジトリ直下の `CONDITIONS.md` とは別物のことがある。

- 人には質問しない。迷ったら、選んだ案・選ばなかった案・理由を `$MYTOOL_RUN_DIR/DECISIONS.md` に書いて先に進む
- push・PR の作成はしない。コミットはしてよい（今のブランチで）。push と PR の作成は、回を起動した側が REPORT.md と media を読んで行う
- PR に載せるスクリーンショットと動画は `$MYTOOL_RUN_DIR/media/` に置く。REPORT.md に、ファイルごとに何の状態を写したものかを書く。見た目や動きを変えた回では、変えた画面を必ず撮る
- ハーネス（`scripts/`・`.claude/`・`.githooks/`・`.github/`・`.gitleaks.toml`・`.gitignore`・`rust-toolchain.toml`・rustfmt や clippy の設定・`.cargo/`・`CONDITIONS.md`・`AGENTS.md`・`CLAUDE.md`）は変えない。終了の判定は開始時点の内容と比べるので、変えると終われない。変える必要があると考えたら、理由を DECISIONS.md と REPORT.md に書いて人に委ねる
- 終わる前に `auditor` サブエージェントを前面で起動し（バックグラウンドにしない）、終わるまで待ってから指摘を直す
- `$MYTOOL_RUN_DIR/REPORT.md` に、受け入れ基準ごとの結果と確かめ方を書く。最後に「次の回に回すこと」の節を作り、見送ったものと、その回で測らないと分からなかったことを並べる（無ければ「なし」）
- 上限（`$MYTOOL_RUN_DIR/CONDITIONS.md` の「## 上限」）は Stop hook が時間と `verify-history.jsonl` の件数で見ている。上限に達しても受け入れ基準を満たせないときは、`$MYTOOL_RUN_DIR/GIVEUP.md` に、どこで詰まったか・次に人が何を決めればよいかを書いて止まる
