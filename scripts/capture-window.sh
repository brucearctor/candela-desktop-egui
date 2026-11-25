#!/usr/bin/env bash
# Launches the app and captures its window, so a UI change is verified by pixels
# rather than by "the process stayed alive".
#
# Usage: scripts/capture-window.sh <output.png> [binary]
set -euo pipefail

out="${1:?usage: capture-window.sh <output.png> [binary]}"
bin="${2:-target/debug/candela-desktop}"
title="Candela"

geometry() {
  hyprctl clients -j | python3 -c "
import json,sys
for c in json.load(sys.stdin):
    if c.get('title') == '$title':
        x, y = c['at']
        w, h = c['size']
        print(f'{x},{y} {w}x{h}')
        break
"
}

app() {
  hyprctl clients -j | python3 -c "
import json,sys
for c in json.load(sys.stdin):
    if c.get('title') == '$title':
        print(c['address'])
        break
"
}

# A stale instance owns a window with the same title, and the capture below
# would find that one instead of the build under test.
pkill -x candela-desktop 2>/dev/null || true
sleep 0.5

setsid "$bin" >/tmp/candela-run.log 2>&1 &
pid=$!
trap 'kill -TERM -"$pid" 2>/dev/null || true' EXIT

for _ in $(seq 1 40); do
  addr="$(app)"
  [ -n "$addr" ] && break
  sleep 0.25
done

if [ -z "${addr:-}" ]; then
  echo "window '$title' never appeared; log follows" >&2
  cat /tmp/candela-run.log >&2
  exit 1
fi

hyprctl dispatch focuswindow "address:$addr" >/dev/null 2>&1 || true
sleep 1

geo="$(geometry)"
if [ -z "$geo" ]; then
  echo "window '$title' vanished before capture" >&2
  exit 1
fi

grim -g "$geo" "$out"
echo "captured $geo -> $out"
