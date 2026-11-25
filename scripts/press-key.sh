#!/usr/bin/env bash
# Drives the running app's keyboard shortcuts, so navigation is verified by
# rendering a page rather than by reading the routing code.
#
# Usage: scripts/press-key.sh <combo> [output.png]
#   scripts/press-key.sh ctrl-4 /tmp/traces.png
set -euo pipefail

combo="${1:?usage: press-key.sh <combo> [output.png]}"
out="${2:-}"
title="Candela"

app() {
  hyprctl clients -j | python3 -c "
import json,sys
for c in json.load(sys.stdin):
    if c.get('title') == '$title':
        print(c['address'])
        break
"
}

addr="$(app)"
if [ -z "$addr" ]; then
  echo "window '$title' is not open" >&2
  exit 1
fi

hyprctl dispatch focuswindow "address:$addr" >/dev/null 2>&1 || true
sleep 0.3

case "$combo" in
  ctrl-*) wtype -M ctrl -k "${combo#ctrl-}" -m ctrl ;;
  *) wtype -k "$combo" ;;
esac

sleep 0.6

if [ -n "$out" ]; then
  geo="$(hyprctl clients -j | python3 -c "
import json,sys
for c in json.load(sys.stdin):
    if c.get('title') == '$title':
        x, y = c['at']; w, h = c['size']; print(f'{x},{y} {w}x{h}'); break
")"
  grim -g "$geo" "$out"
  echo "pressed $combo, captured $out"
fi
