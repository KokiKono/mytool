#!/usr/bin/env bash
# mytool を起動してウィンドウを動画で録る。動きのある変更を PR で見せるために使う。
#   scripts/record.sh <出力 .mp4> [録る秒数] [起動を待つ秒数]
# 起動を待ってから録り始めるので、最初の動きを録りたいときは MYTOOL_DEMO の台本（crates/app/src/demo.rs）の側で間を置く。
# デモのウィンドウは画面の外にあるので、画面の範囲ではなくウィンドウを撮り続けてつなぐ。コマ数は 1 秒に数枚になる。
set -Eeuo pipefail

out="${1:?出力先の .mp4 を指定する}"
seconds="${2:-8}"
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
command -v ffmpeg >/dev/null || { echo "ffmpeg が要る（brew install ffmpeg）" >&2; exit 1; }
# shellcheck source=lib/launch-app.sh
source "$repo/scripts/lib/launch-app.sh"
launch_app "${3:-2}"

frames="$(mktemp -d)"
trap 'kill "$pid" 2>/dev/null || true; rm -rf "$frames"' EXIT
n=0
end=$((SECONDS + seconds))
while ((SECONDS < end)); do
  screencapture -o -x -l"$window_id" "$frames/$(printf %05d "$n").png"
  n=$((n + 1))
done
mkdir -p "$(dirname "$out")"
# H.264 は縦横が偶数でないと書けない
ffmpeg -loglevel error -y -framerate "$(awk -v n="$n" -v s="$seconds" 'BEGIN { printf "%.2f", n / s }')" \
  -i "$frames/%05d.png" -vf 'scale=trunc(iw/2)*2:trunc(ih/2)*2' -pix_fmt yuv420p "$out"
echo "$out"
