#!/usr/bin/env bash
# Headless screenshot of the app (Linux, Xvfb + Mesa lavapipe).
#
#   scripts/screenshot.sh out.png [wait_seconds] [settings.json] [-- xdotool commands... [;; more...]]
#
# Uses an isolated config dir so it never touches your real settings. If a
# settings.json is given it is installed as the app's settings first (e.g. to
# preload repositories). After waiting, optional xdotool args are run (e.g.
# `key ctrl+2`) and the app gets 2 more seconds before the capture.
set -euo pipefail
out=${1:?usage: screenshot.sh out.png [wait] [settings.json] [-- xdotool args]}
wait=${2:-8}
settings=${3:-}
shift $(( $# < 3 ? $# : 3 )) || true
[[ "${1:-}" == "--" ]] && shift || true

root=$(cd "$(dirname "$0")/.." && pwd)
bin="$root/target/debug/yardmaster"
[[ -x "$bin" ]] || { echo "build first: cargo build -p ym-app" >&2; exit 1; }

export DISPLAY=${SCREENSHOT_DISPLAY:-:99}
if ! xdpyinfo >/dev/null 2>&1; then
  Xvfb "$DISPLAY" -screen 0 1600x1000x24 >/dev/null 2>&1 &
  sleep 1
fi
export VK_ICD_FILENAMES=${VK_ICD_FILENAMES:-/usr/share/vulkan/icd.d/lvp_icd.json}

cfg=$(mktemp -d)
mkdir -p "$cfg/yardmaster"
[[ -n "$settings" ]] && cp "$settings" "$cfg/yardmaster/settings.json"
XDG_CONFIG_HOME="$cfg" RUST_LOG=${RUST_LOG:-warn} "$bin" > "$cfg/app.log" 2>&1 &
pid=$!
sleep "$wait"
win=""
for w in $(xdotool search --pid "$pid" 2>/dev/null); do
  # Pick the big, visible app window (not the 1x1 helper windows).
  if xwininfo -id "$w" | grep -q 'Map State: IsViewable' && \
     [[ $(xwininfo -id "$w" | awk '/Width:/{print $2}') -gt 100 ]]; then win=$w; break; fi
done
if [[ $# -gt 0 && -n "$win" ]]; then
  xdotool windowactivate --sync "$win" 2>/dev/null || xdotool windowfocus "$win" || true
  # The literal argument WIN is replaced by the app window id, e.g.
  #   -- mousemove --window WIN 100 180 click 1
  # A literal ";;" argument starts a new xdotool invocation (needed after
  # `type`, which takes every remaining argument as text).
  args=()
  for a in "$@" ";;"; do
    if [[ "$a" == ";;" ]]; then
      [[ ${#args[@]} -gt 0 ]] && xdotool "${args[@]}"
      args=()
    elif [[ "$a" == WIN ]]; then args+=("$win"); else args+=("$a"); fi
  done
  sleep "${SCREENSHOT_AFTER:-2}"
fi
if [[ -n "$win" ]]; then import -window "$win" "$out"; else import -window root "$out"; fi
kill "$pid" 2>/dev/null || true
wait "$pid" 2>/dev/null || true
echo "screenshot: $out"
echo "--- app log (tail) ---"; tail -20 "$cfg/app.log"
rm -rf "$cfg"
