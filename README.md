# 🕯️ Candela Desktop

Native desktop app for [Candela](https://github.com/candelahq/candela) — the OTel-native
LLM observability platform. Written in Rust with [GPUI](https://gpui.rs), the UI
framework behind Zed.

[![CI](https://github.com/kaioesa/candela-desktop-egui/actions/workflows/ci.yaml/badge.svg)](https://github.com/kaioesa/candela-desktop-egui/actions/workflows/ci.yaml)
[![License](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](LICENSE)

## Build and run

```bash
mise install            # Rust and lefthook at the pinned versions
lefthook install        # git hooks, once per clone
cargo run               # opens the window
```

Without mise: `rust-toolchain.toml` pins the compiler for rustup, and
`flake.nix` provides a shell with the Linux windowing libraries GPUI needs.

On Linux the build needs `libxkbcommon`, `wayland`, `vulkan-loader`, `fontconfig`
and `pkg-config`. A Debian/Ubuntu list is in `.github/workflows/ci.yaml`.

## What it does

### Today
Spend, tokens and latency for the current day, the budget and grant card when a
team backend provides one, the per-model split, and the Local Services card that
starts and stops local runtimes.

### Dashboard
Usage over time with range and scope controls, cost and token charts, per-model
breakdown, and a model filter that narrows the numbers without refetching.

### Traces
Searchable, filterable span table with sortable columns and an expandable detail
row: identifiers, tokens, timing, a latency bar, and prompt/completion text when
the backend stores it.

### Search
Native full-text search over the current window's spans. An id match outranks a
model match, and each row names the field that matched.

### Models and Catalog
The catalog as the team backend reports it, with enable and delete for admins
behind `update_mask`, plus a Usage tab computing per-model cost, cache tier and
output ratio.

### Settings
Config written back with comments intact, prompt-caching controls, optimizations,
start-at-login, the IDE integration below, and the update check. A dedicated
service section finds or installs the `candela` CLI, points the app at any
`config.yaml` on disk (typed, or chosen with the desktop's own file picker, and
remembered across launches), and edits that file as raw YAML in a text box.
Saving validates it with the same parser the app loads with.
The Diagnostics page validates that same resolved file, so an override in
another directory cannot hide a broken config.

### Diagnostics
CLI, config, proxy, runtime and credential checks from one button. Every failure
names the command that fixes it.

### IDE integration
Writes the proxy endpoint into Continue, Zed and Open Design configs by merging
into the user's JSON. Existing entries and unrelated keys survive; running it
twice does not grow the file.

### Desktop behaviour
A tray menu that lists every runtime with its state and port, with Start All and Stop
All, an Update Available entry that stops the runtimes before `brew upgrade --cask`,
Show Window and Quit. Linux draws it as a StatusNotifierItem, macOS as a status item.
Closing the window leaves the app in the tray instead of quitting, a second launch
raises the running instance, and start-at-login writes a freedesktop entry or a
launchd agent that starts hidden. Budget notifications at 80% and 100% go out over
D-Bus on Linux and the system notification centre on macOS.

## Architecture

Three layers, dependencies point down:

| Layer | Owns | Does not |
| --- | --- | --- |
| `src/domain/` | pure types and state transitions | touch files, sockets or processes |
| `src/services/` | every side effect, plus parsing untrusted input | render anything |
| `src/ui/` | GPUI views, entities, theming | perform IO |

`CONTRIBUTING.md` documents the hook contract, the commit format and the two GPUI
traps this codebase hit. `docs/rewrite/` holds the migration plan and a decision
log with the reasoning behind each non-obvious choice.

## Testing

```bash
cargo test --lib          # domain and service tests
cargo test                # plus the headless UI suites
cargo clippy --all-targets --workspace -- -D warnings
```

The UI suites render real GPUI windows headlessly and drive key bindings, so
navigation and page state are asserted in CI without a compositor.

Several tests are real rather than mocked: the process manager spawns
`python3 -m http.server` and stops it, the Connect client round-trips protobuf
over HTTP for the budget, usage and span RPCs, and the tray test asserts the item
registers with the desktop's `StatusNotifierWatcher`.

`scripts/fake-proxy.py` serves the local trace endpoint with realistic spans, so
every page can be built and screenshotted without a proxy or real traffic.

## Benchmark

`bench/bench.sh` measures a desktop build end to end: cold start to first mapped
window, settled RSS, idle CPU, binary size, and the CPU cost of scrolling. Run it
against a Flutter bundle and against this binary on the same machine to compare.

```bash
bench/bench.sh target/release/candela-desktop
```

The script isolates each launch from a running instance, copies the config, and
never touches the real proxy. It needs Hyprland, `grim`, ImageMagick and uinput
access. `bench/README.md` records the method and the latest numbers.

## Relationships

- [`candela`](https://github.com/candelahq/candela) — the CLI and proxy this app reads
- `candela-protos` — the protobuf module, vendored under `proto/`

## Packaging status

Linux builds from source with `cargo build --release`, and a tag publishes a
tarball. macOS packaging (signed `.dmg` and Homebrew cask) is not ported yet: the
Flutter pipeline produced those artifacts, and a Rust build needs its own bundling
and signing before the cask can point at it.

## License

Apache-2.0 — see [LICENSE](LICENSE).
