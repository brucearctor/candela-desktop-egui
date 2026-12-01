# Changelog

All notable changes to Candela Desktop are documented here.

## Unreleased

### Added

- Settings can point the app and the proxy it starts at any `config.yaml` on
  disk. The choice is remembered in `desktop.json`, and both the app and the
  child process receive the same path (`CANDELA_CONFIG`).
- Install the `candela` CLI from Settings when it is missing, through the
  project's Homebrew tap, mise, or `go install`.
- A raw YAML editor for the service configuration. Saving validates the file
  with the app's own parser and writes it atomically; invalid drafts are refused.

### Changed

- Diagnostics now reports the resolved service config path and where the choice
  came from (`--config`, `$CANDELA_CONFIG`, Settings, or the platform default),
  and validates that same file.

### Fixed

- Traces in team mode shows every span in the selected range: the table follows
  the server's pages instead of stopping at the first 200. Solo mode is still
  bounded by the sidecar's own 200-span endpoint, which the page says.
- Scrolling a long table no longer slows down when a row is expanded: Traces and
  Search keep virtualizing while the detail is inline, and Catalog, Models ›
  Catalog and Models › Usage virtualize too. GPUI lays out every child of a
  clipped scroll container, so only the rows on screen are built.
- Debug builds no longer scroll at a third of the release rate: dependencies are
  compiled with optimisations in the `dev` profile.

## v0.9.0 — 2026-11-25

### Rewrite

The app is now Rust with GPUI, the UI framework behind Zed, replacing the Flutter
implementation. Every feature was ported and asserted before the Dart tree was
deleted; the old implementation remains in git history at `e93a8b4`.

- Eight pages: Today, Diagnostics, Dashboard, Traces, Search, Models, Catalog, Settings
- Config read and written in place, comments preserved
- Local proxy endpoint for spans, Connect/protobuf for the team backend (budget, usage, spans)
- Team requests go through the local proxy, which injects the IAP and user tokens itself
- First-run wizard that writes a config it can read back
- Local runtime management: start, stop, logs, health polling
- Starts the proxy at launch when `auto_start_proxy` is set (the default), as the
  Flutter app did
- One instance per machine; a second launch raises the running app
- Closing the window leaves the app in the tray instead of quitting
- Tray menu that lists each runtime with its state and port, with Start All,
  Stop All, Show Window and Quit; Quit stops the runtimes first
- Tray offers an available update and, on a Homebrew install, stops the runtimes
  and runs `brew upgrade --cask`
- Tray icon on Linux (StatusNotifierItem) and macOS (a status item)
- 80% and 100% budget notifications (D-Bus on Linux, native on macOS)
- Start at login, hidden, through the freedesktop autostart directory on Linux and a
  LaunchAgent on macOS
- IDE integration for Continue, Zed and Open Design, merged into the user's JSON
- Update check against the releases feed, with a `brew upgrade --cask` path

### Fixes
- Team budget fields no longer invent data: an absent reset anchor reads "resets
  daily at 00:00 UTC", the server's combined remaining figure is preferred, grant
  expiry is mapped, and each grant shows its own spend bar. Budget alerts de-dup
  by the spend crossing instead of a fabricated period instant.
- Traces and Search only render the visible rows. The table no longer blanks for
  seconds on every 60 s poll, because team mode has a single snapshot writer.
- Team mode sends the selected time window and shows the server's own totals; the
  Dashboard previously summed one 50-span page and undercounted. Today now uses the
  local calendar day and its own backend query, so it no longer goes blank at the
  UTC date rollover.
- A cold start retries a failed fetch for a few seconds while the managed proxy
  comes up, instead of showing "connection refused" until the next poll.

### Not yet

- macOS packaging: the signed `.dmg` and Homebrew cask the Flutter pipeline
  produced need Rust equivalents (bundling, signing, notarisation) before the cask
  can point at a release again.
- Running the macOS tray on a Mac. The status item is implemented and type-checked
  for the macOS target against `tray-icon`, but has only been observed running on
  Linux, where the D-Bus backend is a different implementation.


---

## v0.5.5 — 2026-05-27

### Fixes
- fix: use IAM `generateIdToken` for team backend auth — fixes "Session expired" banner
  - The previous `refresh_token` + `audience` approach failed with `invalid_audience` because gcloud's OAuth client is in a different GCP project than the Candela audience
  - Now uses IAM Credentials API to impersonate `iap_service_account` (mirroring the Go CLI's `iap_token.go`)
- feat: parse `iap_service_account` from config and warn when missing in team mode

---

## v0.5.4 — 2026-05-27

### Fixes
- fix: diagnostics now tests team backend ID token exchange — previously showed "OK" while dashboard showed "Session expired"
- fix: diagnostics now tests connectivity to the remote team backend
- fix: all auth error messages now say `candela auth login` instead of `gcloud auth application-default login`

---

## v0.5.3 — 2026-05-27

### Fixes
- fix: skip `vertex_ai.project` and `vertex_ai.region` validation in team mode — the remote server provides GCP credentials, so these are not required locally

---

## v0.5.2 — 2026-05-25

### Fixes
- fix: wire up update button and fix model breakdown duplicates/cap (#85)
- fix: await `performBrewUpgrade` and show error on failure
- style: set explicit text color on update snackbar

---

## v0.5.1 — 2026-05-25

### Auth Stability
- fix: guard token refresh against stale state after Team→Solo mode switch (#84)
- fix: `_candelaAuth` null-promotion and persist in `configure()` (#83)

### Docs
- Update architecture docs for DashboardController, CandelaAuthService, and test count

---

## v0.5.0 — 2026-05-20

### Riverpod 3.x Migration (#80, #81)
- Migrate `DashboardController` and `DashboardNotifier` to Riverpod 3.x Notifier pattern

### Features
- Dynamic `UserScope` toggle for admin dashboard views (#79)
- Model pricing columns and cache efficiency badges (#77)

### Refactoring
- Replace `gcloud` CLI dependency with native `CandelaAuthService` (#78)
