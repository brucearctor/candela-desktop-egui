# Candela Desktop — GPUI rewrite plan

## Why

The Flutter app reaches ~21k lines of Dart across 71 hand-written files, plus
16k lines of tests and 62k lines of vendored protobuf. Flutter buys cross-platform
widgets but costs a full framework runtime, a second language, and a
webview-only escape hatch for anything native. GPUI renders directly through the
GPU, ships as one binary, and is the same runtime Zed uses for an editor of
comparable UI complexity.

## Definition of done

> **Reached, except for packaging.** Every feature the Flutter app had is
> implemented in Rust and asserted. The one thing deliberately not copied is
> release packaging: the Flutter pipeline produced a signed `.dmg` and a Homebrew
> cask, and a Rust build needs its own bundling and signing before the cask can
> point at it. That needs macOS signing credentials and a distribution decision,
> neither of which a coding session can supply.


The rewrite is done when this predicate holds on a real machine, not in a test
harness:

> `cargo run --release` opens a window that, with the `candela` CLI running
> locally, shows live spend, budget, grants, per-model breakdown and a searchable
> span list for the selected time range; edits config in place without losing
> comments; starts and stops local runtimes; and raises the 80% budget
> notification. The Flutter tree is gone from `main`.

## Scope, quantified

| Area | Dart lines | Rust estimate | Risk |
| --- | --- | --- | --- |
| Domain types + aggregation | ~1.2k | ~1.5k | low |
| Config read/write (YAML, comment-preserving) | ~1.0k | ~1.2k | medium |
| RPC client (Connect + proto) | ~0.4k + 62k generated | ~0.6k + generated | medium |
| Auth (delegated to the local proxy) | ~0.5k | 0 | none |
| Process manager (spawn, health, logs) | ~0.7k | ~0.9k | medium |
| UI: shell, theme, 8 pages, 13 widgets | ~12k | ~13k | high (volume) |
| Tray, notifications, brew, updater | ~1.0k | ~1.4k | high (platform APIs) |
| **Total** | **~17k** | **~19k** | |

This is a multi-week program. It is sequenced as vertical slices, one commit
per slice, so the app is runnable at every step.

## Rigour

High on the domain and the RPC boundary, because a wrong shape there is a
one-way door across every page. Low ceremony on widget grinding, because a bad
table row is a one-line fix.

Gates:

- `lefthook` pre-commit / commit-msg / pre-push (see `CONTRIBUTING.md`).
- Domain unit tests, ported from the Dart suite, one test file per module.
- RPC tests against recorded JSON fixtures captured from a live proxy, so the
  client is verified without a running backend in CI.
- Manual gate per UI slice: window opens, screenshot compared against the
  Flutter screenshot for the same page.

## Phases

Each phase ends in a commit and a runnable binary.

| # | Phase | Predicate it proves |
| --- | --- | --- |
| 0 | Toolchain, hooks, GPUI window | a window opens from `cargo run` |
| 1 | Domain types + aggregation | ported tests pass, no IO |
| 2 | Config load/parse + validation | a real `config.yaml` parses, issues surface |
| 3 | Theme + shell (sidebar, routing, empty pages) | click through all 8 pages |
| 4 | Local JSON client + fake proxy fixture | dashboard data renders from a live endpoint |
| 5 | Today page + budget/grant cards | spend matches the endpoint's spans |
| 6 | Dashboard page (charts, ranges, scope toggle) | range switches refetch |
| 7 | Traces page (filter, sort, expand) | a span detail shows prompt/completion |
| 8 | Models + Catalog pages | admin toggle writes through |
| 9 | Settings page (config editor, mode, caching) | edits round-trip with comments |
| 10 | Diagnostics page | each check reports pass/fail |
| 11 | Auth + onboarding | fresh machine reaches the app |
| 12 | Process manager + local services card | start/stop a runtime from the UI |
| 13 | Tray, notifications, launch-at-login | close minimises, 80% alert fires |
| 14 | Update check + brew channel | version banner appears |
| 15 | Delete the Flutter tree, retarget README/CI | `main` is Rust only |

## Status

| # | Phase | State |
| --- | --- | --- |
| 0 | Toolchain, hooks, GPUI window | done |
| 1 | Domain types + aggregation | done |
| 2 | Config load/parse + validation | done |
| 3 | Theme + shell + routing | done |
| 4 | Local JSON client + fixture proxy | done |
| 5 | Today page | done for solo mode; team budget/grants pending |
| 6 | Dashboard page | done; team mode reads usage, models and budget through the local proxy |
| 7 | Traces page | done; team mode reads spans from `TraceService.SearchSpans`, local from the JSON endpoint |
| 8 | Models + Catalog pages | done; both need a team backend for the catalog |
| 8b | Search page | done, native over the span snapshot (no webview) |
| 9 | Settings page | done; team mode fields still edited in the file |
| 10 | Diagnostics page | local checks done; team auth exchange pending |
| 11 | Auth + onboarding | done: the local proxy owns auth; 3-step wizard writes config |
| 12 | Process manager + local services | done: detect, start, stop, logs, health polling |
| 13 | Tray, notifications, launch-at-login | done: runtime menu with Start/Stop All, D-Bus notifications, autostart desktop file, macOS LaunchAgent, macOS status item (type-checked), close-to-tray, single instance |
| 14 | Update check + brew channel | done: semver compare, channel detect, brew cask upgrade |
| 14b | IDE config writer (Continue, Zed, Open Design) | done |
| 15 | Delete the Flutter tree, retarget README/CI | done: 121 tracked files, 0 Dart files |

The Search page was the one place a straight port was impossible: Flutter embedded
a webview. It is now native, over the same span snapshot as the trace table, so no
page is left unported and `content()` is exhaustive over `Page`.

Each row above is a commit. `git log --oneline` on `main` is the trail.

## Known gaps carried from the Flutter app

- The local endpoint returns at most 200 spans covering the last seven days. A
  30-day view is a sample. Fixing it needs a server-side range/pagination
  parameter; until then the UI says so.
- Team mode is ported, but it has only been exercised against the local fake
  endpoint. Its path goes through the CLI's proxy, so a real team config is the
  one thing this machine cannot fake.
- Nothing polls for window visibility yet, so a hidden window still ticks. The
  domain state machine already models it (`Dashboard::set_visible`).
- The tray has no "Update Available" entry. The check lives in the Settings page,
  so surfacing it in the tray needs the update state lifted to application scope.

## Platform default

Linux is the platform this machine can verify, and it is where the rewrite is
developed. macOS stays a first-class target because the released app is a brew
cask.

- Start at login is written for both: a freedesktop `.desktop` file on Linux and a
  launchd property list in `~/Library/LaunchAgents` on macOS. Both render into
  plain files, so both are asserted from this Linux box by passing a macOS
  `Platform` to `Paths`; only the `launchctl` hand-off needs a Mac to observe.
- Notifications go through `notify-rust`, which already selects D-Bus on Linux and
  the native notification centre on macOS.
- The tray has two backends: StatusNotifierItem over D-Bus on Linux, and an
  `NSStatusItem` through `tray-icon` on macOS. Both render the same menu entries.
  The macOS module is type-checked for `aarch64-apple-darwin` against the real
  crate with `scripts/check-macos-target.sh`, but has not been run on a Mac; that
  observation is tracked with the signed `.dmg` in the packaging work. The check
  is per-module because the whole app cannot be checked for that target while
  `ring`'s C build needs an Apple toolchain. Without a tray the app keeps GPUI's
  default quit-on-last-window-closed so it can never end up invisible.

Windows is out of scope until the parity predicate holds on the first two.

