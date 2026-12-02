# shellcheck shell=bash
# screenshot.sh と record.sh が source する。

# mytool を起動して wait_sec 秒待ち、本体のウィンドウを探す。
# window_id と window_rect（x,y,w,h）を決める。終了時に mytool を止める
launch_app() { # <wait_sec>
  local repo
  repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
  cargo build --quiet --manifest-path "$repo/Cargo.toml" -p mytool
  "${CARGO_TARGET_DIR:-$repo/target}/debug/mytool" &
  pid=$!
  trap 'kill "$pid" 2>/dev/null || true' EXIT
  sleep "$1"

  # window_rect は record.sh だけが使う
  # shellcheck disable=SC2034
  read -r window_id window_rect < <(swift - "$pid" <<'SWIFT'
import CoreGraphics
let pid = Int32(CommandLine.arguments[1])!
// 画面収録の許可が無いと onScreen の情報が欠けるので全件から探す。
// GPUI は見えない補助ウィンドウも持つので、面積が最大のものを本体とみなす。
// デモ起動は前面に出ないパネル（ポップアップの階層）なので、階層では絞らない。
let list = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]
func bounds(_ w: [String: Any]) -> [String: Double] {
    w[kCGWindowBounds as String] as? [String: Double] ?? [:]
}
func area(_ w: [String: Any]) -> Double {
    let b = bounds(w)
    return (b["Width"] ?? 0) * (b["Height"] ?? 0)
}
let mine = list.filter { ($0[kCGWindowOwnerPID as String] as? Int32) == pid }
if let w = mine.max(by: { area($0) < area($1) }) {
    let b = bounds(w)
    let rect = ["X", "Y", "Width", "Height"].map { String(Int(b[$0] ?? 0)) }.joined(separator: ",")
    print(w[kCGWindowNumber as String] as! Int, rect)
}
SWIFT
  ) || true
  if [[ -z "${window_id:-}" ]]; then
    echo "mytool のウィンドウが見つからない（起動に失敗したか、待ち時間が足りない）" >&2
    exit 1
  fi
}
