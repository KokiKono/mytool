#!/usr/bin/env bash
# mytool を起動してウィンドウだけを撮る。エージェントが見た目を自分で確かめるために使う。
#   scripts/screenshot.sh <出力 PNG> [起動を待つ秒数]
# 端末アプリに「画面収録」の許可が要る（初回だけ人が許可する）。
set -Eeuo pipefail

out="${1:?出力先の PNG を指定する}"
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=lib/launch-app.sh
source "$repo/scripts/lib/launch-app.sh"
launch_app "${2:-4}"

mkdir -p "$(dirname "$out")"
screencapture -o -x -l"$window_id" "$out"
echo "$out"
