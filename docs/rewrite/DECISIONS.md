# Rewrite decision log

One row per decision that a later reader would otherwise have to reverse-engineer
from the diff. Newest last.

## D1 — Work in `candela-desktop-egui`, keep Flutter as history only

The parent `candela-desktop` checkout still builds the shipped Flutter app. This
tree is a copy without its `.git`, which was turned into a fresh repo whose first
commit is the untouched Flutter tree. The repo was renamed from
`candela-desktop-fastframe` on 2026-11-29, and GitHub redirects the old URL. Every
Rust step therefore diffs against the implementation it replaces, and the Flutter
app stays buildable where it lives until the parity predicate holds.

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

## D7 — Solo mode reads the local JSON endpoint, not Connect/protobuf

`/_local/api/traces` on the sidecar is the whole contract for solo mode. Connect
and protobuf exist for team mode only, so the rewrite can prove the dashboard
path end to end before any codegen is in the tree.

Read from `cmd/candela/traces_handler.go`, not from the Dart model. Two facts
that changed the design:

- The handler clamps `limit` to 200 and always queries the last 7 days. The
  Flutter app asked for 2000 spans for a 30-day view and silently got 200 spans
  of 7-day data. The Rust client clamps to the same 200 and the wide-range view
  states the truncation.
- The payload already carries `cache_read_tokens` and `cache_creation_tokens`.
  The Dart model dropped them before the cache badges could read them, so every
  cache badge in the shipped app read 0%.

## D8 — `AllAssets`, not `Assets`

`gpui_kit::assets::Assets` embeds a 106-icon default bundle and returns `None`
for any other path. GPUI draws nothing for an unresolvable SVG and logs nothing
outside debug builds, so five of eight sidebar icons rendered as blank space.
The app embeds `AllAssets`, which covers the full Lucide and GPUI Kit catalog.

## D9 — The shell holds focus

GPUI dispatches a key event from the focused element. With nothing focused,
every `KeyBinding` in the app silently does nothing. The shell tracks a focus
handle and takes focus on first render, which also keeps shortcuts working after
a click on empty chrome.

## D10 — Theme: colours and tokens are set together

Components paint from `Theme::tokens`, a resolved snapshot, not from
`Theme::colors`. Setting only `colors` leaves every component in the library's
default palette while custom `div`s look right. `theme::apply` rebuilds `tokens`
from `colors` at the end so the two cannot disagree.

## D11 — Only a process this app started can be stopped from here

The proxy or Ollama may already be running because the user started them in a
terminal. The card detects those, reports them, and offers no Stop button: the
app did not create the process and does not know what else depends on it. Killing
it would be a surprise with no undo, and claiming STOPPED while it still runs
would be a lie the next poll would contradict.

Flutter exposed Stop for detected processes with no handle behind it. This is a
deliberate deviation.

## D12 — The proxy's health check is the local traces endpoint

Flutter probed `/v1/models`. That answers 404 on a proxy with no models
configured, so a working proxy reads as stopped. And a proxy serving models while
its trace endpoint is down would read as healthy while every page in this app
fails.

The check is `/_local/api/traces?limit=1`: the endpoint the dashboard actually
depends on. Health here means "the thing this app needs works", not "the process
is listening".

## D13 — Auth refreshes ADC tokens directly, and trusts the id token's email

The ADC file for a user credential holds a client id, secret and refresh token,
which is all the OAuth2 token endpoint needs. No `gcloud` subprocess, same as the
Go CLI.

`expires_in` is honoured (Google answers 3599) and a token counts as expired a
minute early, so a request never starts with one that dies in flight. The id
token's email claim is decoded for a label only: its signature is not verified
because it arrived over TLS in the same response that issued the access token,
and it is never used for an authorization decision.

## D14 — The first-run wizard parses back what it writes

The generated config is read with the app's own parser before it is written, and
the write is refused if the port does not round-trip. A wizard that produces a
file the app cannot read is worse than no wizard.

The wizard takes the window instead of floating over the app: with no config the
app has no port to poll and no providers to manage, so there is nothing behind it
to show.

## D15 — Team budget comes through the proxy, and its missing fields are real

`GetDashboardData` goes to the local proxy, which forwards it and injects the IAP
and user credentials. D20 corrected the original belief that the app should call
the remote directly.

Three shapes the wire forced:

- A missing budget context means no budget, not a zero budget. `$0 of $0` reads
  as an exhausted allowance.
- Grants can arrive without a budget; that is a real configuration.
- The dashboard handler currently sends no grant expiry and no period fields, so
  the client must not invent a countdown. The wire type does carry an expiry, and
  the client maps it when it arrives. This replaced the earlier claim that the
  type has no expiry.

The usage summary and per-model rows are mapped now, so totals, series and the
model table come from the server in team mode. There is no per-call series in the
response, only a total; it is spread evenly across the window and the chart says
"evenly spread" rather than presenting a flat line as measurement.

Spans come from a second RPC, `TraceService.SearchSpans`, because the dashboard
response carries aggregates and totals cannot be turned back into rows without
inventing them. The two calls fail independently on purpose: a failed span call
leaves the budget and totals on screen.

That wire span does carry `gen_ai.input_content` and `output_content`, so the detail
panel shows prompt and completion text in team mode. It does not carry cache
counters, so team rows report none rather than a fabricated zero.

## D16 — Notifications go over D-Bus, not through GTK

`org.freedesktop.Notifications` via notify-rust needs no main loop, no thread
affinity and no GTK. A GTK-based notification or tray library wants the main
thread, which GPUI already owns, so leaning on it would have meant fighting the
framework for the thing the framework is built around.

The notifier is a trait with a recording implementation, which is what lets the
alert path be asserted end to end: seeded budget at 85%, one banner, a second poll
silent, a new period re-arming.

## D17 — GPUI has no close veto, so the tray design has to change

The platform trait exposes `on_close`, which fires after the window closes. There
is no way to intercept and hide instead, and once the last window is gone the
event loop is finished. So the Flutter behaviour ("close hides, tray icon brings
it back") cannot be reproduced by intercepting close alone.

The reachable shape is a StatusNotifierItem on D-Bus (`ksni`, pure Rust, no GTK)
that owns the Show and Quit menu items. That is now implemented and verified
without a panel that draws tray icons: the item registers with the desktop's
StatusNotifierWatcher, answers `org.kde.StatusNotifierItem` on the bus, and its
menu is a `com.canonical.dbusmenu` object at `/MenuBar`.

Measured, not assumed: the item must be started **before** GPUI's run loop. Started
from inside the loop, its D-Bus connection opened but never owned
`org.kde.StatusNotifierItem-<pid>-1`, so no panel could see it; before the loop it
registers every time. `main` starts it first for that reason.

Still true: closing the window ends the process. GPUI exposes no close veto, so
"minimise to tray" is not reachable until either GPUI grows one or the window is
replaced by a hidden one that the tray re-shows.

## D18 — IDE config writes merge into the user's JSON, never replace it

These files belong to other tools. The merge functions are pure over
`serde_json::Value` so the rules are testable without a real install, and two
properties are asserted per tool: everything not ours survives, and running the
merge twice produces the same bytes.

Open Design's `.od/` directory is required to exist and is never created. Its
absence is the signal that the directory is not a project, and creating one would
litter a path the user never pointed at.

## D19 — The Flutter tree is deleted, and the cask with it

The rewrite replaced every feature, so the old implementation left the repo. It is
in git history at the baseline commit, which is what makes the deletion safe.

`Casks/candela-desktop.rb` went too. It installs a `.dmg` the Rust build does not
produce, so leaving it would publish a cask that installs a stale Flutter binary.
Packaging for macOS is its own piece of work: bundling, signing and notarisation
before a cask can point anywhere.

`schemas/config.v1.json` stayed. No code reads it, but it specifies the YAML
`services/config.rs` parses, and deleting it would separate the parser from its
specification.

## D20 — Team mode talks to the local proxy, and the app mints no tokens

Corrected after reading `cmd/candela/main.go` rather than trusting the transport I
had built. The CLI registers `mux.Handle("/", remoteProxy)`: unmatched paths are
forwarded to the configured remote and the proxy injects both headers itself, an
IAP ID token in `Authorization` and the caller's access token in `X-Candela-Auth`.

So team-mode RPCs go to `http://127.0.0.1:<port>`, exactly like solo ones, and the
app attaches no credentials. My first version sent them to the remote with an ADC
access token, which would fail at IAP with a 401 that reads like a credential
problem while being an architecture problem.

Consequence: `services/auth.rs` and `domain/auth.rs` were deleted. They read ADC
files and refreshed access tokens directly, which the proxy now owns end to end.
Twenty-one tests over code nothing calls is cruft, not coverage. Diagnostics still
reports ADC state, using its own small parse.

## D21 — A tray app stays alive when its window closes, and there is one of it

GPUI's Linux default quits when the last window closes, which is wrong for an app
whose whole point is a tray icon: the icon would outlive nothing. `QuitMode::Explicit`
keeps the process, and only the tray's Quit calls `cx.quit()`. When there is no tray
(no session bus, or macOS) the default is left in place, so a window close cannot
strand an invisible process.

The tray and instance polls are spawned from the application, not from the window.
The first version spawned them from `Shell`, which was a real bug: a task spawned
from the shell dies with its window, so the tray click that was supposed to reopen
the window could never arrive.

One instance per machine is a Unix socket in the runtime directory, not a lock
file. A `flock` tells you someone holds the lock but gives no way to say "show
yourself"; the socket is the lock and the channel. A stale socket from a crash is
detected by *asking* rather than by connecting, because a bound socket with no
listener still accepts, and it is replaced, so a crash cannot make the app
unlaunchable.

`--tray-only` exists so a login start does not pop a window, and so the
closed-window state is reachable in a test without a compositor that can deliver a
close.

## D22 — Start at login on macOS is a LaunchAgent file

The Flutter app used macOS's login-item machinery. The Rust app writes the plist
launchd reads from `~/Library/LaunchAgents` instead: `RunAtLoad`, `--tray-only`, and
no `KeepAlive`, so quitting from the tray stays quit.

The alternative was `SMAppService`, the modern Apple API, which needs a bundled,
signed `.app` to register anything. Since packaging is still the open item, the
file-based agent is the version that works today and is not tied to a bundle id
that does not exist yet.

It also happens to be testable here: the rendering and the read-back are plain
files, and `Paths` takes the platform as an argument, so the macOS path is asserted
from Linux. Only the `launchctl` hand-off remains unobserved, because it needs a Mac.

## D23 — One tray menu, rendered by two backends

The Flutter tray was not just Show and Quit: it listed every runtime with its glyph,
name, state and port, offered Start All and Stop All depending on what was running,
and stopped its runtimes before quitting. The Rust tray had only Show and Quit, so
the menu itself was carried over as data in `domain/tray.rs` and drawn by both
platform backends. The strings are copied from the Dart, down to the two spaces
after a glyph and the `:` before a port.

That forced one architectural correction. The menu has to report and control
runtimes while there is no window, so `DashboardStore` and `ProcessStore` moved to
application scope and `Shell::with_shared` borrows them. The reopened window shows
the poll that kept running instead of starting cold, and the tray's Start All can
spawn a runtime with nothing on screen.

Quit now stops every runtime first, with a 600 ms grace period before the loop
exits, which is what the Flutter tray did. A proxy left running would outlive the
only window that shows it. Stop All keeps the existing safety rule: a runtime this
app did not spawn is reported stopped, never killed.

The macOS backend is `tray-icon` (the Rust equivalent of Flutter's `tray_manager`):
an `NSStatusItem` with an `NSMenu`, created on the main thread inside the GPUI loop,
left click showing the window and right click opening the menu, as in the Dart. The
icon is drawn in code as a candle because the Flutter tree's icon assets left with
the Flutter tree; it is rendered as a template image so the menu bar tints it.

Verification is split honestly. The Linux backend is exercised live over the
session bus: the menu a panel reads, Start All and Stop All with no window, Show
Window, and Quit stopping the spawned processes. The macOS module is type-checked
against the real `tray-icon` crate by compiling it for `aarch64-apple-darwin` in a
scratch crate, which `scripts/check-macos-target.sh` automates; the app itself
cannot be checked for that target while `ring`'s C build needs an Apple toolchain.
Runtime behaviour of the status item still needs a Mac.

Still missing from the Flutter menu: the "Update Available" entry. Update checking
lives in the Settings page today, so showing it in the tray needs the check lifted
to application scope the same way the process rows were.

## D24 — The update check lives at application scope, and the tray acts on it

The Flutter tray offered `↑  Update Available (version)` and, on click, stopped every
runtime and ran `brew upgrade --cask` — but only for a Homebrew install. The Rust
check lived inside `SettingsPage`, so the tray could not know about it and the menu
entry could not exist.

`UpdateStore` now owns the check at application scope: the Settings page observes it,
the tray reads `available()` from it, and both therefore report the same verdict. The
check still runs once at startup, which is what the Dart `UpdateService` did — it had
no timer either.

The tray click mirrors `_performUpdate`: self-upgrade only when
`install_channel().can_self_upgrade()`, otherwise print the instructions for the
channel that is actually installed. Stop All runs first, followed by the same 600 ms
grace period Quit uses, so brew is not replacing files a proxy is still running from.

`CANDELA_UPDATE_FEED` overrides the release URL. Without a seam like this the update
path could only be tested by publishing a release; with it, a local file server
drives the whole path. That is how the live check below was done.

Measured over the session bus, app hard-linked under `/tmp/homebrew/bin` so the
channel is genuinely Homebrew:

  startup with feed v99.0.0 -> ↑ Update Available (99.0.0) in the panel's menu
  Start All                  -> ● Running :11434 / ● Running :9191
  click Update               -> listeners 0, brew log: upgrade --cask
                               candelahq/tap/candela-desktop, app logged
                               "upgraded; restart to run the new version"

One deliberate copy: without an update the Dart menu produced two adjacent
separators, and this menu does too. Tidying that would be a deviation from the copy,
not a bug fix.

## D25 — Team mode is verified against a real deployment

The open question in D20 was whether the proxy path worked outside a fixture. It
does: with the Azra config (`remote: https://candela.azratransfer.com`,
`iap_service_account` set) and that machine's ADC, the CLI resolves
`iap-impersonation`, the proxy fronts 35 remote models, and the app's Dashboard and
Traces pages show the backend's own numbers through
`DashboardService/GetDashboardData` and `TraceService/SearchSpans`.

One operational detail is worth remembering because it looks like a credential
failure: the CLI reads ADC from `CLOUDSDK_CONFIG` for `candela auth status`, but its
proxy auth strategy goes through `google.FindDefaultCredentials`, which only honours
`GOOGLE_APPLICATION_CREDENTIALS`. Without the second variable the proxy logs
`failed to resolve auth strategy` and serves no team data, while `auth status` still
says the credentials are valid.

The app spawns the same real CLI for Start All, inheriting its environment, and Stop
All closes the port, so the managed proxy and the manual one are the same process
shape. Details and a snapshot of the data are in `TEAM-VERIFICATION.md`.

## D26 — Auto-starting the proxy happens on the detection, not on a timer

Flutter started the proxy in `initState` when `auto_start_proxy` was true, the proxy
was installed, and it was not already running. The Rust app only detected, so a
launch with the real Azra config left the dashboard empty until someone pressed Start
All.

`ProcessStore::detect` now starts the proxy when that observation says `Stopped`,
using `should_auto_start_proxy(configured, installed, state)` and the real binary
check. Doing it on the detection rather than at construction means a proxy that is
already up is never doubled, and the same code covers the config reload after
onboarding.

Measured: proxy stopped, app launched, `:8181` listening after 2 s, the tray showing
`● Running :8181`, and `GetDashboardData` answering 200 without any interaction.

## D27 — Team totals come from the server, and Today is the local day

A real team config exposed two wrong numbers that the fixture could not. The
Dashboard said 50 calls and $0.34; the backend said 540 and $9.86 for the same 7d
window. The 50/$0.34 came from summing the first `SearchSpans` page, and the page
was 50 rows because the request sent neither a `time_range` nor a page size.

The fixes, in order of the defect:

- `GetDashboardData` and `SearchSpans` now carry the window the UI claims to show.
  The server aggregates that window; the charts and cards stop disagreeing.
- Team totals come from the response's `summary`, not from spans. Only a server
  aggregate can count calls that did not fit on a page. The per-model filter takes
  the model row's exact totals and scales the range's series by its share, because
  the backend returns no per-model series.
- Today fetches its own window, and that window is the local calendar day. The
  Flutter app used UTC midnight to match the web dashboard while printing the local
  date, so at 21:00 in UTC-3 the page said "today" and showed zero. A page whose
  header is a local date should describe that date.
- The server sends no cost or token series in this deployment, so those two charts
  bucket the fetched span page for a shape and scale it to the exact total. The
  calls chart keeps its existing even spread, labelled as a spread.

One more defect surfaced while verifying: the first dashboard request runs at the
same instant as the auto-started proxy, so a cold launch painted "connection
refused" for a whole poll interval. A failed fetch now retries every 2 s, five
times, and a success resets the count.

Measured on the Azra backend after the fix: Dashboard 7d shows $9.86 / 540 calls /
13.0M in / 69.1k out; Today shows $9.83 / 529 calls / 12.8M in / 68.1k out, which
match the backend's answers for those windows. The budget card still reports the
server's `spent_usd` of $0.00; that is what the backend sends, not a display bug.

## D28 — Budget truth over fabricated metadata

The audit against the Dart client and the Go handler found nine divergences. The
ones fixed here, in order of visible harm:

- The server's budget context carries no `period_end`, so both clients fabricated
  `now + 24h`. The label now says "resets daily at 00:00 UTC" when there is no
  anchor, and `Budget::period_end` is `Option`.
- Alert de-duplication no longer keys on that fabricated instant. A threshold
  re-arms when spend falls back below it, which also covers a limit raised
  mid-period. Without this, an 85%-spent budget re-fired every 60 s poll.
- The server's `total_remaining_usd` is now kept and preferred over the client
  recomputation, clamped to `[0, 1e9]`. The recomputation floors the budget at
  zero and sums every grant, so it could disagree with the proxy's enforcement.
- Grant `expires_at` is mapped from the wire instead of discarded.
- Each grant row shows its own bar, `$spent / $amount`, percentage, expiry, and
  issuer, as the Dart waterfall card did.
- `team::fetch_allowance` was dead and is gone.

Deliberately not done:

- **Legacy RPC fallback.** Dart falls back to `GetMyUsage`/`GetModelBreakdown`
  when `GetDashboardData` is Unimplemented. The current server implements it, and
  the Dart fallback's budget path is already stale (today's `GetMyUsage` returns
  no budget). A fallback would be dead code unless an old deployment is named;
  it stays an open item.
- **Reverting the Today headline to `budget.spentUsd`.** Dart preferred it, and
  it reads `$0.00` on this backend because local-proxy traffic never charges the
  budget. The headline keeps the local day's usage. That is a deliberate
  divergence, recorded in D27.

## D29 — Lists render only the visible slice

Two defects made Traces and Search feel broken:

- `refresh()` ran the local solo fetch in team mode as well. The local store is
  empty, answers in under a millisecond, and its success published an empty solo
  snapshot over the team one. The table blanked for the whole team round-trip,
  every 60 s. Measured: empty state for 2.48 s and 2.40 s, 60.19 s apart, with no
  error shown. `refresh()` now has one writer per mode.
- Both tables rendered every row through `overflow_y_scrollbar`, and GPUI does not
  cull clipped children, so a scroll frame pre-painted and painted all 200 rows.
  Collapsed rows now go through `uniform_list` with a fixed 36 px height; only the
  visible range is built. The inline expanded detail keeps the plain container,
  because it changes the row height.

After: a 72 s capture of the Traces table has no blank frames (lowest standard
deviation 0.0868 against a 0.106 median), and the 60 s refresh peaks at 50 ms of
CPU in a debug build where the old full rebuild cost 130–240 ms.

Filtering and sorting are also cached per snapshot and filter, for both tables, so
a scroll frame reuses the computed rows instead of copying the span page. Measured
in the debug build with a synthetic wheel: 60 ticks cost 1.89 s of CPU, about 31 ms
per frame, against a full 200-row rebuild of 130–240 ms. A release build is the
number that matters for users; the debug figure is the before/after comparison.

The collapsed/expanded split turned out to be the wrong shape. Opening a row to
read a span is the common case, and it put the table straight back on the
container that lays out every row per frame. Both tables now go through `list`,
which measures row heights and re-measures only the row that expanded: the inline
detail stays, and the frame cost stays bounded in both states. Catalog, Models ›
Catalog and Models › Usage had the same unbounded container and are virtualized
the same way; per-model usage is cached per snapshot instead of re-aggregating a
copy of the span page on every render.

The dev profile also compiles dependencies at `opt-level = 2`, the app crate at 1.
Unoptimised GPUI lays out and shapes text for every visible row, and a debug build
scrolled at about a third of the release rate — which reads as a janky app, not a
slow build.

## D30 — One selected service config, one install path, and a raw editor

The app and the CLI it starts must read the same file. A path chosen in Settings
is stored in `desktop.json` in the app's config directory, never inside
`config.yaml`: that file belongs to the CLI, and the desktop must not add keys the
CLI rejects.
The resolution order is `--config`, `$CANDELA_CONFIG`, the saved choice, then the
platform default, and Diagnostics shows which one is in effect. The active path
is also passed to a proxy this app spawns as `CANDELA_CONFIG`, so a run started
from the UI cannot silently fall back to the default file.

The path can be typed or chosen with the dialog the session already ships (Zenity
or KDialog on Linux, `osascript` on macOS). GPUI has no file dialog, and pulling
a portal or GTK client into a tray app that deliberately avoids GTK is more
stack than one field is worth; when no chooser exists, the path field still
covers "any directory" with `~` expansion.

Installing the CLI happens from the same section. Homebrew is first because that
is the channel the project documents. Next is mise installing the GitHub release,
which works without a Go toolchain on `PATH` and without an activated shell. A
system Go is the last fallback. `go install` is not the mise path because
candela's `go.mod` carries `exclude` directives, which Go rejects for module
installs. The runner is injected, so the tests assert the real argument lists
against a fake `brew`, `mise`, or `go` rather than requiring one on the test
machine.

The raw YAML box saves by calling the same `parse_str` the app uses on load, then
writes atomically with `0o600`. A draft that does not parse is rejected and the
existing file is left untouched. The editor is not overwritten while it has
unsaved text; a structured toggle says so instead of discarding the draft.

## D31 — The span table follows the server's pages

`TraceService.SearchSpans` answers one page at a time, 1000 rows at most per
request. The table asked for exactly 200 and never followed `next_page_token`, so
a 533-span window rendered 200 rows — and the header read "200 of 200", which
looked like the whole range. `fetch_spans` now walks the token chain, with three
ways out if the server misbehaves: an empty page, no next token, or the same
token it was given. A page size is transport, not a cap.

Solo mode is a different story and not ours to change: `/_local/api/traces`
clamps `limit` to 200 inside the sidecar (`cmd/candela/traces_handler.go`), so the
client asks for that maximum, no longer clamps it a second time, and the page
still says the sample is the newest 200 spans.
