# Candela desktop: quick old-vs-new benchmark

A small, repeatable benchmark for the desktop rewrite: the shipped Flutter app
(old) versus the Rust app (new). **The new app is built on GPUI, not egui** — the
code is unchanged; this note just names the framework accurately.

The benchmark is deliberately modest: five numbers, one command, about a minute
of measurement, and an explicit list of what it does *not* measure.

```
bench.sh <app-executable> [app args...]
```

Example (the run recorded below):

```bash
BENCH_LABEL=rust-gpui-release bench/bench.sh target/release/candela-desktop
```

The command must be the app executable itself, not a launcher (`cargo run`,
`flutter run`). For a Flutter Linux build that is the bundle executable:

```bash
bench/bench.sh \
  ../candela-desktop/build/linux/x64/release/bundle/candela_desktop
```

Files:

- `bench/bench.sh` — orchestration, ~1 minute per run.
- `bench/bench_helper.py` — clock, `/proc`, Hyprland, uinput and image-diff
  primitives used by the shell script.
- `${TMPDIR:-/tmp}/candela-bench/run-<stamp>/` — one run: `results.json`,
  `results.md`, screenshots, config copy and a byte-exact snapshot of the binary.
- `${TMPDIR:-/tmp}/candela-bench/latest` — symlink to the newest run.

## Results — Rust + GPUI (measured now)

Machine: AMD Ryzen 5 7535HS (6 cores / 12 threads), 31 GiB RAM, NVIDIA RTX 3050
laptop GPU (plus Radeon integrated), Wayland on Hyprland 0.56.2, one 2560x1440
monitor at scale 1.25 (2048x1152 logical, 144 Hz), `CONFIG_HZ=100`.

The shipped shape is the **release** build, so that is the headline. The debug
numbers are kept below as the before/after used while fixing list performance.
Config: a copy of the real team config, `CANDELA_CONFIG` or the well-known path;
the proxy on `127.0.0.1:8181` was already running and was not touched.

### Release (52.4 MiB, stripped)

| Metric | Rust + GPUI | Flutter (old app) | Definition |
| --- | --- | --- | --- |
| Cold start to first mapped window | **261.7 ms** median (n=3: 702.3 / 251.6 / 261.7) | requires Flutter SDK | `exec` → Hyprland `openwindow` event for that pid |
| Idle RSS after settling | **158.2 MiB** (n=5, max 158.2) | requires Flutter SDK | `/proc/<pid>/status` `VmRSS`, 15 s after first map |
| Idle CPU, fixed window | **0.30 %** (30 ms CPU / 10 s) | requires Flutter SDK | process `utime+stime` over 10 s at 100 Hz |
| Binary size | **52.4 MiB** | requires Flutter SDK | apparent file size; Flutter bundle auto-summed too |
| Scroll proxy | **4.96 % CPU, 2.50 ms CPU per notch** (24 notches, pixels moved) | requires Flutter SDK | high-res wheel notches while sampling `/proc` CPU |

Run 1 of the cold start paid page-cache misses after the build. Runs 2 and 3 are
the steady number, 251.6 and 261.7 ms.

### Debug (883,980,872 bytes, kept for comparison)

| Metric | Rust + GPUI (debug) | Flutter (old app) | Definition |
| --- | --- | --- | --- |
| Cold start to first mapped window | 732.5 ms median (n=3) | requires Flutter SDK | same |
| Idle RSS after settling | 211.5 MiB | requires Flutter SDK | same |
| Idle CPU, fixed window | 0.30 % | requires Flutter SDK | same |
| Binary size | 843.0 MiB | requires Flutter SDK | same |
| Scroll proxy | 35.5 % CPU, 17.92 ms CPU per notch | requires Flutter SDK | same |

The script's scroll proxy lands on whatever page is showing (Settings in these
runs), so it measures the cost of a notch generically. The table that motivated
the work was measured separately with the same uinput wheel and `/proc` method:
60 notches over the 200-row Traces table cost 240 ms of CPU in the release build,
4.0 ms per notch, and 1.89 s in debug, about 31 ms per notch.

The debug scroll cost is what the list fix was measured against: the old table
laid out and painted all 200 rows on every scroll frame, where a full rebuild
measured 130–240 ms. After virtualization and row caching the same path costs
about 31 ms per frame in debug, and 4.0 ms per notch on Traces in release.

The Flutter column cannot be filled on this machine: `flutter` and `dart` are
not installed, there is no built bundle in the sibling Flutter tree
(`../candela-desktop`), and building one is therefore impossible here. The
script accepts the Flutter bundle executable and will produce the same columns
on a machine that has the SDK — after `flutter build linux --release`.

### How to read these numbers

- **Cold start** is *mapped*, not *painted*. It is the time from
  `subprocess.Popen` to the Hyprland event socket (`$XDG_RUNTIME_DIR/hypr/<sig>/.socket2.sock`)
  reporting `openwindow` for the new window's address, with the address first
  verified to belong to the spawned pid. The event is read with a 5 ms
  `select()` loop, so the timing resolution is about 5 ms. It does not include
  the app's first completed frame.
- The three runs are sequential. Run 1 can pay page-cache misses; here all three
  sat within 61 ms of each other because the binary had just been built and
  launched by another process. All samples are reported; the median is the
  headline.
- **Idle RSS** is one sample = one `VmRSS` read. Five reads, 200 ms apart, after
  15 s of no interaction. It excludes GPU/VRAM allocations and shared library
  pages attributed elsewhere.
- **Idle CPU** is process-wide `utime+stime` from `/proc/<pid>/stat` over a fixed
  10 s window, sampled every 250 ms (40 samples). At `CLK_TCK=100` one tick is
  10 ms, so the quantisation is 0.1 % over 10 s. It includes the app's 250 ms UI
  tick and its 3 s local-process poll, and no other process.
- **Binary size** is the apparent size of the executable file. If the executable
  sits next to `data/` or `lib/` (a Flutter Linux bundle), the whole bundle is
  summed into `bundle_mib` as well; that is what a fair Flutter comparison
  should use.
- **Scroll proxy** is a cost proxy, not a latency. A synthetic `/dev/uinput`
  mouse is created, the pointer is placed over the window, six down-notches
  prove the content moves (ImageMagick `compare -metric AE` on two `grim`
  screenshots of the window), then 24 alternating down/up notches run at 20 Hz
  while process CPU is read at each notch. Alternating direction keeps the page
  near one offset so the run does not end at the top or bottom and stop
  repainting. Reported: average CPU %, CPU milliseconds per notch, and the
  pixel-change proof.

  Frame time and input-to-paint latency are **not** measured: the app has no
  frame instrumentation, and a Wayland screencopy (`grim`) costs tens of
  milliseconds per capture, so polling for a changed pixel would measure the
  capture path, not the app. The CPU cost of repainting under wheel input is the
  honest proxy available without touching the code.

## Order of operations

1. Resolve the executable, snapshot it, copy the config, save the focused window
   and cursor position.
2. Binary size + environment fingerprint (one `sha256sum` pass, ~1 s for 843 MiB).
3. Cold start × 3. Each run gets a fresh socket path; the process is killed
   (SIGTERM to its process group, SIGKILL after 3 s) as soon as the window maps.
4. Launch one steady instance, wait 15 s.
5. Render check: `grim` the window and require non-uniform pixels (stddev > 0.01),
   so a blank or uncomposited window is caught.
6. RSS (5 samples), idle CPU (10 s), scroll proxy (24 notches).
7. Write `results.json` / `results.md`; restore focus and cursor; kill the
   instance.

Total wall time is about 50 s plus the 843 MiB snapshot copy.

## Isolation and safety

A real Candela instance was running with the team config and the proxy on 8181.
The benchmark never touches either:

- Every launch gets `CANDELA_CONFIG=<run>/config.yaml` (a copy) and
  `CANDELA_INSTANCE_SOCKET=<run>/…sock`, so the real instance's socket is never
  contested. The app is a singleton; this is the isolation the app itself
  supports.
- The binary is copied to `<run>/app/candela-bench-app` and that copy is
  executed. Every metric therefore measures one immutable set of bytes, and a
  concurrent `pkill -x candela-desktop` (another agent's screenshot script was
  doing exactly that during development) cannot kill the run. The snapshot's
  SHA-256 is in `results.json`; `BENCH_NO_SNAPSHOT=1` runs the original path.
- The proxy is only read through the app's normal polling. Nothing calls
  start/stop on it, and `port: 8181` is unchanged.
- Focus and cursor position are saved before the run and restored after it.
  During the scroll step the window takes focus for a few seconds.
- No repository file is written; the benchmark lives entirely under
  `/tmp/candela-bench`.

`results.json.environment.live_instances` lists other real Candela processes seen
at start (informational only; they are not sampled).

## What was not measured

- Frame time, frame pacing, input-to-paint latency (see above).
- GPU time and VRAM: `VmRSS` is host memory; the app renders through Vulkan on
  the NVIDIA GPU.
- Network and backend latency. A team fetch to the production remote happens on
  startup and every 60 s (50 s cache TTL); the metrics are local-process metrics
  and do not time it.
- Release-build performance. The recorded numbers are a **debug** build with
  debug info, 843 MiB. A release build was being produced by another process
  during this session but was not available in time; release-vs-release is the
  fair comparison, especially for binary size and cold start. Re-run the script
  against `target/release/candela-desktop` when it exists.
- The old Flutter app, for lack of a Flutter SDK and a built bundle.
- Tray-only startup (`--tray-only`) and window reopen after close.

## Caveats specific to this run

- Another agent was rebuilding the same repo and launching its own Candela
  instance during the session. The measured run started at
  `2026-11-26T00:33:28-0300` with 1-minute load average 3.23, decaying from a
  build; a single-job `cargo build --release` was running. Only the benchmark
  pid was sampled, and the binary snapshot pins the bytes, but cold start and
  scroll CPU can be a little pessimistic under load.
- The window is tiled by Hyprland and landed at 1005x544 logical pixels; scroll
  content is the Settings page, which overflows there. Different tile sizes
  change how many pixels a notch moves but not the CPU-per-notch measurement
  much.
- Scroll input needs the details discovered while building this: GPUI acts on
  `REL_WHEEL_HI_RES` (plain `REL_WHEEL` alone was ignored), the uinput device
  must declare `BTN_LEFT` or libinput tags it as a keyboard, positive
  `REL_WHEEL` scrolls up, and a programmatic `hyprctl` cursor warp does not
  update pointer focus until a real motion event follows. The helper does all
  four; without them the scroll step honestly reports `scrolled: false` instead
  of inventing a number.

## results.json

Top-level keys: `generated_at`, `started_at`, `label`, `app` (path, bytes, MiB,
SHA-256, mtime, `file(1)` description, stripped/debug-info, bundle size),
`environment` (kernel, Hyprland version, monitors, `CLK_TCK`, load average,
live instances), `cold_start` (all samples, median/min/max, method),
`idle_rss`, `idle_cpu`, `scroll` (window, page, notches, CPU, pixel proof,
attempts), `render`, `launch`, `runmeta` (relaunch count), `notes`.

Every metric file also exists on its own (`size.json`, `rss.json`, …) next to
the screenshots, so a disputed number can be traced back.

## Running the Flutter side later

On a machine with the Flutter SDK:

```bash
cd /home/kesa/Work/open/oss-apps/candela-desktop
flutter build linux --release
/tmp/candela-bench/bench.sh \
  build/linux/x64/release/bundle/candela_desktop \
  --label flutter-release
```

Notes for that run: close any running Candela first (the old app may not honor
`CANDELA_INSTANCE_SOCKET`), keep the same compositor scale and window layout,
and prefer an otherwise idle machine. The script still copies the config and
sets the socket env vars; if the old app ignores them the "secondary instance"
path will show up as a failed cold start instead of a wrong number.
