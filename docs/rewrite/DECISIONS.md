# Rewrite decision log

One row per decision that a later reader would otherwise have to reverse-engineer
from the diff. Newest last.

## D1 — Work in `candela-desktop-fastframe`, keep Flutter as history only

The parent `candela-desktop` checkout still builds the shipped Flutter app. This
tree is a copy without its `.git`, which was turned into a fresh repo whose first
commit is the untouched Flutter tree. Every Rust step therefore diffs against the
implementation it replaces, and the Flutter app stays buildable where it lives
until the parity predicate holds.

Rejected: a branch in `candela-desktop`. A Rust rewrite in the same working tree
makes `flutter run` impossible to use as a reference during the port.

## D2 — UI stack is `gpui-kit` 0.11, not `gpui` 0.2

`gpui` on crates.io is a snapshot from Oct 2025. The maintained line is published
as the `gpui-pre-*` family (currently 0.3.14, a Nov 2026 Zed snapshot), and
`gpui-kit` pins that family and re-exports it as `gpui`. Depending on `gpui-kit`
gives one dependency, a matching set of macros/platform/web crates, and a styled
component system (tables, charts, inputs, dock layout) that would otherwise be
weeks of hand-rolled widgets.

Rejected: `gpui` 0.2 directly. It would need every widget built from scratch and
would leave the project two major snapshots behind upstream.

Open: `gpui-fast` is a drop-in core with rendering and layout optimisations.
`gpui-kit` exposes it as a feature. Not enabled yet; enabling it changes every
import's resolved crate, so it lands as its own commit with a benchmark once the
parity surface exists.

## D3 — Three layers, dependencies point down

`domain/` (pure types and state transitions) ← `services/` (every side effect) ←
`ui/` (GPUI). The Flutter tree mixed these: `ConfigService` both parsed YAML and
validated it, screens did arithmetic on spans, and widgets started processes.

Encoding the split means the polling rules, budget maths, and config validation
are testable with no window, which is most of the 16k-line Dart test suite.

## D4 — Protobuf from vendored `.proto`, not hand-written serde

`buf.build/candelahq/protos` exports without a token, and the proto sources are
small. Vendoring them under `proto/` and generating with `connectrpc-build` +
`buffa` (the pair the `candela` repo already uses) keeps the wire types exact and
the build offline. Hand-written `serde` structs would drift silently the day the
proto adds a field.

Rejected: consuming the BSR module at build time. It needs network in CI and a
token for private modules.

## D5 — `jiff` for time, not `chrono`

`gpui-component` already depends on `jiff` 1.x. Using a second time crate buys
nothing and forces conversions at every boundary. `Timestamp`/`Zoned` also model
"instant vs civil date" honestly, which the `todayUtc` range needs.

## D6 — Platform fork defaults to Linux first, macOS second

Only Linux can be verified on this machine. Services that differ per OS (tray,
notifications, launch-at-login, brew) sit behind one trait with a Linux
implementation first. macOS implementations land behind `#[cfg(target_os =
"macos")]`, untested here, and are called out as untested in their commits.
Windows is out of scope until the parity predicate holds on Linux and macOS.
