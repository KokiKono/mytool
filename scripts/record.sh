#!/usr/bin/env bash
# mytool を起動してウィンドウの範囲を動画で録る。動きのある変更を PR で見せるために使う。
#   scripts/record.sh <出力 .mov> [録る秒数] [起動を待つ秒数]
# 起動を待ってから録り始めるので、最初の動きを録りたいときは MYTOOL_DEMO の台本（crates/app/src/demo.rs）の側で間を置く。
# 範囲で録るので、ウィンドウの上に重なったものも写る。端末アプリに「画面収録」の許可が要る。
set -Eeuo pipefail

out="${1:?出力先の .mov を指定する}"
seconds="${2:-8}"
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=lib/launch-app.sh
source "$repo/scripts/lib/launch-app.sh"
launch_app "${3:-2}"

mkdir -p "$(dirname "$out")"
screencapture -x -v -V"$seconds" -R"$window_rect" "$out"
echo "$out"
