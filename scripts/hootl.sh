#!/usr/bin/env bash
# HOOTL の 1 回分を、対話なしで起動する。終わるまで人は触らない。
#   scripts/hootl.sh [条件書] [分岐元]           新しい回を始める（省くと CONDITIONS.md と HEAD）
#   scripts/hootl.sh resume <runs/の回> <指示>   終わった回に指示を渡して、同じ会話の続きで直させる
# 作業場所の worktree（../<repo>.hootl-<回>）は PR にしたら消してよい。判断の記録・撮ったもの・
# 会話のログ（log.jsonl）は runs/<回>/ に残る（gitignore 済み）。
# 条件書は runs/<回>/ に写して渡すので、並べて走らせても互いの条件書がぶつからない。
#
# 初回だけ、HOOTL 専用の claude の設定ディレクトリにログインしておく:
#   CLAUDE_CONFIG_DIR=~/.config/mytool/claude claude auth login
set -Eeuo pipefail
# 本体を { } で囲み、実行の前に最後まで読み込ませる。bash は実行しながらファイルを読み進めるので、
# 回が走っている間にこのファイルを書き換えると、終わった後にずれた位置から読んで別の行を実行してしまう
{

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo"
# 普段の ~/.claude（個人のルール・スキル・記憶）を読ませない。public リポジトリで作業させるので、
# 私的な文脈はそもそも見せない。claude.ai のコネクタ（メールや Slack）は --strict-mcp-config で外れる
config_dir="${MYTOOL_HOOTL_CLAUDE_CONFIG_DIR:-$HOME/.config/mytool/claude}"

die() {
  echo "hootl: $*" >&2
  exit 1
}

# claude の hook や Bash はこの環境を受け継ぐ。brew の rustup は keg-only で、
# zsh を通らずに起動されると PATH に無いので、ここで 1 回だけ足す
if ! command -v cargo >/dev/null 2>&1; then
  for dir in "$HOME/.cargo/bin" /opt/homebrew/opt/rustup/bin; do
    [[ -x "$dir/cargo" ]] && PATH="$dir:$PATH"
  done
fi

# 対話なしなので、質問や権限の確認では止まらない（AskUserQuestion は設定で禁じ、auto モードは確認せず拒否する）
# resume は別のプロセスから起動するので、回の状態は起動時に書いた hootl.env から読む
run_claude() { # <回の記録> <会話の扱い（--session-id か --resume）> <指示文>
  local run_dir="$1" work base session_id limit_sec verify_per_round done_runs
  # shellcheck source=/dev/null
  source "$run_dir/hootl.env"
  # 上限は 1 回の起動ごとに数える。resume では、それまでの verify の回数に 1 回分の上限を足す
  done_runs="$({ wc -l <"$run_dir/verify-history.jsonl"; } 2>/dev/null || echo 0)"
  export PATH CLAUDE_CONFIG_DIR="$config_dir" CARGO_TARGET_DIR="$work/target"
  export MYTOOL_HOOTL=1 MYTOOL_RUN_DIR="$run_dir" MYTOOL_BASE="$base" MYTOOL_LIMIT_SEC="$limit_sec"
  MYTOOL_STARTED_AT="$(date +%s)"
  export MYTOOL_LIMIT_VERIFY="$((done_runs + verify_per_round))" MYTOOL_STARTED_AT
  rm -f "$run_dir/.notified" "$run_dir/.gate"
  cd "$work"
  echo "hootl: ${work}（ブランチ $(git branch --show-current)）で起動する。記録は $run_dir" >&2
  # 長い回の途中で Mac が眠ると止まるので、claude が動いているあいだはスリープさせない
  # --add-dir は値を複数取るので、後ろに別のオプションを置いて区切る
  caffeinate -i claude -p "$3" \
    "$2" "$session_id" \
    --add-dir "$run_dir" \
    --permission-mode auto \
    --setting-sources project \
    --strict-mcp-config \
    --settings "$run_dir/harness/hootl-settings.json" \
    --output-format stream-json --verbose >>"$run_dir/log.jsonl" || true
  # ふだんは Stop hook（stop-gate.sh）が知らせる。落ちた・利用上限に来たなど、hook を通らずに終わったときはここで知らせる
  if [[ ! -f "$run_dir/.notified" ]]; then
    osascript -e "display notification \"止まった（Stop hook を通らずに）: $(basename "$run_dir")\" with title \"mytool HOOTL\"" >/dev/null 2>&1 || true
  fi
  jq -r 'select(.type == "result") | .result' "$run_dir/log.jsonl" | tail -n 1
  for f in GIVEUP.md REPORT.md AUDIT.md; do
    [[ -f "$run_dir/$f" ]] && echo "hootl: $run_dir/$f"
  done
  return 0
}

if [[ "${1:-}" == resume ]]; then
  run_dir="$(cd "${2:?runs/ の回を指定する}" && pwd)"
  note="${3:?渡す指示を書く}"
  # Stop hook は AUDIT.md があれば監査済み、GIVEUP.md があれば諦めたとみなして終わらせるので、直す前に外す
  rm -f "$run_dir/AUDIT.md"
  [[ -f "$run_dir/GIVEUP.md" ]] && mv "$run_dir/GIVEUP.md" "$run_dir/GIVEUP-$(date +%H%M%S).md"
  run_claude "$run_dir" --resume "前の作業への指示が届いた。指示に沿って直し、REPORT.md を更新し、auditor をもう一度前面で起動してから終わること。

$note"
  exit 0
fi

conditions="${1:-CONDITIONS.md}"
base="$(git rev-parse "${2:-HEAD}^{commit}")" || die "分岐元 ${2:-HEAD} が見つからない"
[[ -f "$conditions" ]] || die "条件書 $conditions が無い"

# --- 起動前の検査。ここで落ちるものは、走らせてからエージェントに直させない
for cmd in cargo gitleaks jq git claude caffeinate uuidgen; do
  command -v "$cmd" >/dev/null 2>&1 || die "$cmd が見つからない"
done
# HEAD から作ると、未コミットの変更は worktree に入らないまま始まる。分岐元を指定したときは HEAD と関係ないので見ない
if [[ -z "${2:-}" ]]; then
  [[ -z "$(git status --porcelain)" ]] ||
    die "未コミットの変更がある。worktree は HEAD から作るので、コミットしてから起動する"
fi
deny="${MYTOOL_DENYLIST_FILE:-$HOME/.config/mytool/deny.txt}"
grep -qvE '^[[:space:]]*(#|$)' "$deny" 2>/dev/null || die "禁止語リスト $deny が空（scripts/setup.sh）"
CLAUDE_CONFIG_DIR="$config_dir" claude auth status >/dev/null 2>&1 ||
  die "HOOTL 用の claude にログインしていない: CLAUDE_CONFIG_DIR=$config_dir claude auth login"

# 上限は条件書の「## 上限」から読み、stop-gate.sh が外から守る（エージェントの自己申告に任せない）
limits="$(awk '/^## /{on = ($0 == "## 上限")} on' "$conditions")"
hours="$(grep -oE '[0-9]+(\.[0-9]+)? *時間' <<<"$limits" | head -1 | grep -oE '[0-9.]+' || true)"
verify_per_round="$(grep -oE '実行 *[0-9]+ *回' <<<"$limits" | head -1 | grep -oE '[0-9]+' || true)"
[[ -n "$hours" && -n "$verify_per_round" ]] ||
  die "$conditions の「## 上限」から時間と verify.sh の回数を読めない（例: 2 時間、または \`scripts/verify.sh\` の実行 40 回）"
limit_sec="$(awk -v h="$hours" 'BEGIN { printf "%d", h * 3600 }')"

# --- 回ごとの作業場所。普段のチェックアウトを占有せず、複数の回を並べて走らせられる
# 同じ秒に並べて起動しても名前がぶつからないよう、条件書の名前を足す
name="$(date +%Y%m%d-%H%M%S)-$(basename "$conditions" .md)"
run_dir="$repo/runs/$name"
work="$(dirname "$repo")/$(basename "$repo").hootl-$name"
session_id="$(uuidgen | tr '[:upper:]' '[:lower:]')"
git worktree add --quiet -b "hootl/$name" "$work" "$base"
# ビルドの置き場は回ごとに分ける。cargo は worktree が違っても同じ名前の crate の成果物を区別しないので、
# 共有すると並べて走る回が互いの成果物を上書きし、古い成果物でビルドする。普段の置き場を APFS の複製で写して、
# gpui を一から組む数分を省く
if [[ -d "$repo/target" ]]; then
  cp -cR "$repo/target" "$work/target" 2>/dev/null || echo "hootl: ビルドの置き場を写せなかった。一から組む" >&2
fi
mkdir -p "$run_dir/harness"
cp "$conditions" "$run_dir/CONDITIONS.md"
# hook と設定は開始時点の写しを使う。作業場所や普段のチェックアウトを書き換えても終わり方は変わらない
cp scripts/hooks/stop-gate.sh .claude/hootl-settings.json "$run_dir/harness/"
declare -p work base session_id limit_sec verify_per_round >"$run_dir/hootl.env"

# 専用の設定ディレクトリでは初回の案内と信頼の確認が出て止まるので、済ませた扱いにしておく
claude_json="$config_dir/.claude.json"
[[ -f "$claude_json" ]] || echo '{}' >"$claude_json"
jq --arg p "$work" '.hasCompletedOnboarding = true | .projects[$p].hasTrustDialogAccepted = true' \
  "$claude_json" >"$claude_json.$$"
mv "$claude_json.$$" "$claude_json"

run_claude "$run_dir" --session-id "$run_dir/CONDITIONS.md を読み、今回の条件を確認してから作業を始めてください。記録は $run_dir に残してください。"
exit 0
}
