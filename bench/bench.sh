#!/usr/bin/env bash
# quick, honest benchmark for the Candela desktop rewrite: old Flutter app vs
# new Rust + GPUI app.
#
# Usage:
#   ./bench.sh /path/to/app [app args...]
#
# The command must be the app's executable (plus any arguments it takes), not a
# launcher such as `cargo run` or `flutter run`: the script measures the process
# it spawns and the window that process maps.
#
# Everything is isolated from a running Candela: every launch gets a private
# CANDELA_INSTANCE_SOCKET and a copy of the config under the run directory. The
# real instance, its socket and the proxy are never touched.
#
# Knobs (environment, all optional):
#   BENCH_LABEL          name in the results table (default: binary basename)
#   BENCH_RUNS           cold-start samples (default 3)
#   BENCH_SETTLE_SECS    settle time before idle metrics (default 15)
#   BENCH_IDLE_SECS      idle CPU window (default 10)
#   BENCH_SCROLL_NOTCHES scrub notches (default 24)
#   BENCH_SCROLL_MS      ms between notches (default 50)
#   BENCH_CONFIG         config to copy (default $CANDELA_CONFIG, else ~/.config/candela/config.yaml)
#   BENCH_OUT_DIR        run directory (default $TMPDIR/candela-bench/run-<timestamp>)
#
# Requires: bash, python3, hyprctl (Hyprland 0.56+ or older string dispatch),
# grim + ImageMagick for the pixel proof, wtype for page navigation, /dev/uinput
# access for wheel injection (ACL on this machine grants it to the user).

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HELPER="$HERE/bench_helper.py"

die() { echo "bench: $*" >&2; exit 1; }
usage() {
  sed -n '2,30p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
  exit 2
}

[ $# -ge 1 ] || usage
[ -x "$HELPER" ] || die "helper missing: $HELPER"

RUNS="${BENCH_RUNS:-3}"
SETTLE="${BENCH_SETTLE_SECS:-15}"
IDLE_SECS="${BENCH_IDLE_SECS:-10}"
NOTCHES="${BENCH_SCROLL_NOTCHES:-24}"
NOTCH_MS="${BENCH_SCROLL_MS:-50}"
CONFIG_SRC="${BENCH_CONFIG:-${CANDELA_CONFIG:-$HOME/.config/candela/config.yaml}}"
STAMP="$(date +%Y%m%d-%H%M%S)"
RUN_DIR="${BENCH_OUT_DIR:-${TMPDIR:-/tmp}/candela-bench/run-$STAMP}"

# ---------------------------------------------------------------- prerequisites
command -v python3 >/dev/null || die "python3 is required"
command -v hyprctl >/dev/null || die "hyprctl is required (Wayland/Hyprland)"
command -v wtype >/dev/null || die "wtype is required (page navigation)"
command -v grim >/dev/null || die "grim is required (render/scroll pixel proof)"
command -v compare >/dev/null || die "ImageMagick compare is required (scroll pixel proof)"
[ -f "$CONFIG_SRC" ] || die "config not found: $CONFIG_SRC (set BENCH_CONFIG)"
mkdir -p "$RUN_DIR"

# The app under test.
APP_BIN="$1"
shift
if [[ "$APP_BIN" != */* ]]; then
  APP_BIN="$(command -v "$APP_BIN" || true)"
  [ -n "$APP_BIN" ] || die "not an executable and not on PATH: $1"
fi
APP_BIN="$(readlink -f "$APP_BIN")"
[ -x "$APP_BIN" ] || die "not executable: $APP_BIN"
APP_ARGS=("$@")

LABEL="${BENCH_LABEL:-$(basename "$APP_BIN")}"
APP_RUN="$APP_BIN"
if [ "${BENCH_NO_SNAPSHOT:-0}" != "1" ]; then
  # A snapshot of the exact bytes gives every metric the same binary, and a
  # distinct process name survives a concurrent `pkill -x candela-desktop`
  # from another agent's capture script. Same file, just not the repo path.
  mkdir -p "$RUN_DIR/app"
  SNAP="$RUN_DIR/app/candela-bench-app"
  if cp --reflink=auto -- "$APP_BIN" "$SNAP" 2>/dev/null; then
    chmod +x "$SNAP"
    APP_RUN="$SNAP"
  else
    echo "bench: warning: could not snapshot the binary; running the repo path" >&2
  fi
fi
cp "$CONFIG_SRC" "$RUN_DIR/config.yaml"
chmod 600 "$RUN_DIR/config.yaml"

# ---------------------------------------------------------------- state to restore
ORIG_FOCUS="$(hyprctl activewindow -j | python3 -c 'import json,sys; print(json.load(sys.stdin).get("address") or "-")' 2>/dev/null || echo -)"
ORIG_CURSOR="$(hyprctl cursorpos 2>/dev/null || echo "0,0")"
ORIG_X="$(echo "$ORIG_CURSOR" | cut -d, -f1 | tr -d ' ')"
ORIG_Y="$(echo "$ORIG_CURSOR" | cut -d, -f2 | tr -d ' ')"
[ -n "$ORIG_X" ] || ORIG_X=0
[ -n "$ORIG_Y" ] || ORIG_Y=0

PID=""
cleanup() {
  if [ -n "$PID" ] && kill -0 "$PID" 2>/dev/null; then
    kill -TERM -"$PID" 2>/dev/null || kill -TERM "$PID" 2>/dev/null || true
    for _ in $(seq 1 30); do
      kill -0 "$PID" 2>/dev/null || break
      sleep 0.05
    done
    kill -KILL -"$PID" 2>/dev/null || true
  fi
  python3 "$HELPER" restore "$ORIG_FOCUS" "$ORIG_X" "$ORIG_Y" >/dev/null 2>&1 || true
}
trap cleanup EXIT INT TERM

say() { echo "bench: $*"; }

say "run dir   $RUN_DIR"
say "app       $APP_BIN ${APP_ARGS[*]:-}"
say "label     $LABEL"

# ---------------------------------------------------------------- fingerprint + size
python3 "$HELPER" env "$LABEL" "$APP_BIN" "$APP_RUN" > "$RUN_DIR/env.json"
python3 "$HELPER" size "$APP_BIN" > "$RUN_DIR/size.json"
say "binary    $(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d["mib"], "MiB", "debug_info" if d["debug_info"] else "stripped")' "$RUN_DIR/size.json")"
if [ "$APP_RUN" != "$APP_BIN" ]; then
  say "snapshot  $APP_RUN"
fi

# ---------------------------------------------------------------- 1. cold starts
say "cold start: $RUNS run(s), isolated socket + config"
: > "$RUN_DIR/coldstart.jsonl"
for i in $(seq 1 "$RUNS"); do
  SOCK="$RUN_DIR/cold-$i.sock"
  OUT=""
  for attempt in 1 2 3; do
    OUT="$(python3 "$HELPER" coldstart "$APP_RUN" "$RUN_DIR/config.yaml" "$SOCK" -- "${APP_ARGS[@]}" || true)"
    [ -n "$OUT" ] || OUT='{"ok":false,"error":"helper produced no JSON"}'
    OK="$(echo "$OUT" | python3 -c 'import json,sys; print(1 if json.load(sys.stdin).get("ok") else 0)' 2>/dev/null || echo 0)"
    [ "$OK" = 1 ] && break
    say "  run $i attempt $attempt did not map; retrying"
    sleep 0.5
  done
  echo "$OUT" >> "$RUN_DIR/coldstart.jsonl"
  echo "$OUT" | python3 -c '
import json, sys
d = json.load(sys.stdin)
if d.get("ok"):
    print("  run %s: %s ms (%s)" % (sys.argv[1], d["ms"], d["method"]))
else:
    print("  run %s: FAILED %s" % (sys.argv[1], d.get("error") or d.get("log_tail") or ""))
' "$i" || true
  sleep 0.4
done

# ---------------------------------------------------------------- 2. steady instance
RESTARTS=0
launch_steady() {
  python3 "$HELPER" launch "$APP_RUN" "$RUN_DIR/config.yaml" "$RUN_DIR/instance.sock" \
    "$RUN_DIR/pid" -- "${APP_ARGS[@]}" > "$RUN_DIR/launch.json" || return 1
  PID="$(cat "$RUN_DIR/pid")"
  say "steady pid $PID; settle ${SETTLE}s"
  sleep "$SETTLE"
}

ensure_steady() {
  if [ -z "${PID:-}" ] || ! kill -0 "$PID" 2>/dev/null; then
    say "steady instance died (external kill or crash); relaunching"
    RESTARTS=$((RESTARTS + 1))
    launch_steady || die "could not relaunch the app"
  fi
}

say "launching steady instance"
launch_steady || die "launch failed: $(cat "$RUN_DIR/launch.json" 2>/dev/null)"

python3 "$HELPER" render "$PID" "$RUN_DIR/render.png" > "$RUN_DIR/render.json" || say "render check failed"
say "render    $(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print("drew content" if d.get("drew_content") else "NO CONTENT", d.get("geometry"))' "$RUN_DIR/render.json" 2>/dev/null || echo n/a)"

# ---------------------------------------------------------------- 3. idle RSS
ensure_steady
python3 "$HELPER" rss "$PID" 5 200 > "$RUN_DIR/rss.json" || say "warning: RSS measurement failed"
say "rss       $(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d.get("median_mib"), "MiB")' "$RUN_DIR/rss.json" 2>/dev/null || echo n/a)"

# ---------------------------------------------------------------- 4. idle CPU
ensure_steady
say "idle cpu: ${IDLE_SECS}s window"
python3 "$HELPER" idlecpu "$PID" "$((IDLE_SECS * 1000))" 250 > "$RUN_DIR/idlecpu.json" || say "warning: idle CPU measurement failed"
say "idle cpu  $(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(str(d.get("avg_pct")) + "%")' "$RUN_DIR/idlecpu.json" 2>/dev/null || echo n/a)"

# ---------------------------------------------------------------- 5. scroll proxy
ensure_steady
say "scroll proxy: $NOTCHES notches at ${NOTCH_MS}ms"
python3 "$HELPER" scroll "$PID" "$NOTCHES" "$NOTCH_MS" "$RUN_DIR" > "$RUN_DIR/scroll.json" || say "warning: scroll measurement failed"
say "scroll    $(python3 -c '
import json, sys
d = json.load(open(sys.argv[1]))
if d.get("ok"):
    print("%s%% CPU, %s ms/notch, %s px changed (scrolled=%s)" % (
        d["avg_cpu_pct"], d["ms_cpu_per_notch"], d["pixels_changed"], d["scrolled"]))
else:
    print("FAILED", d.get("error"))
' "$RUN_DIR/scroll.json" 2>/dev/null || echo n/a)"

printf '{"restarts": %d}\n' "$RESTARTS" > "$RUN_DIR/runmeta.json"

# ---------------------------------------------------------------- 6. table
python3 "$HELPER" report "$RUN_DIR" | tee "$RUN_DIR/table.md"
ln -sfn "$RUN_DIR" "${TMPDIR:-/tmp}/candela-bench/latest"
say "results   $RUN_DIR/results.json"
say "          $RUN_DIR/results.md"
