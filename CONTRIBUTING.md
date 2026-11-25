# Contributing

## Toolchain

Everything the repo needs is pinned in `mise.toml`.

```bash
mise install          # Rust + lefthook at the pinned versions
lefthook install      # wire the hooks into .git/hooks (once per clone)
```

`rust-toolchain.toml` pins the exact compiler, so a stale local toolchain fails
the first hook instead of half-building.

## The hook contract

Lefthook enforces three gates. They are the definition of "ready to review",
not suggestions.

| Gate | Runs | Passing means |
| --- | --- | --- |
| `pre-commit` | `rustfmt` on staged `.rs`, `clippy -D warnings`, `cargo check` on manifest changes | the tree compiles and has no lint debt |
| `commit-msg` | `scripts/check-commit-msg.sh` | the subject parses as a Conventional Commit |
| `pre-push` | `cargo test --workspace`, `cargo fmt --check` | the behaviour behind the change is still true |

Why the split: formatting and lints are cheap and belong before every commit,
because a commit is the unit a reviewer reads. Tests are the expensive gate and
belong before the code leaves the machine, because a push is the unit CI and
teammates consume.

Bypassing a hook (`LEFTHOOK=0`, `--no-verify`) is a review smell. When a hook is
wrong, fix the hook in its own commit. Do not route around it.

## Commits

```
type(scope): imperative summary

body explains why, not what. The diff already says what.
```

Allowed types: `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `build`, `ci`,
`chore`, `style`.

Scopes name the layer the change lives in: `config`, `rpc`, `auth`, `telemetry`,
`process`, `shell`, `theme`, `catalog`, `traces`, `settings`, `diag`, `notify`,
`tray`, `update`.

One commit is one reviewable step. A step that cannot be described in one
subject line is two commits.

## Modules

The tree has three layers, and dependencies only point downward:

```
ui/        GPUI views, entities, theming        (may use services, domain)
services/  IO boundaries: config files, RPC,    (may use domain)
           processes, auth, brew, notifications
domain/    pure types and state transitions      (depends on nothing local)
```

- `domain/` holds the shapes. No file, network, process, or GPUI types.
- `services/` owns every side effect and every timeout. Parsing of untrusted
  input (YAML on disk, JSON over the wire) happens here, producing typed values.
- `ui/` renders. It reads state, sends intents, and never does IO itself.

A view that needs to fetch goes through a service entity, not through `reqwest`.

### Two GPUI footguns worth knowing before you hit them

- **`use super::*` in a `#[cfg(test)] mod tests` inside a UI file breaks the
  build.** UI modules glob `gpui_kit::*`, which includes GPUI's own `test` macro;
  re-globbing it in the child shadows the builtin attribute and the compiler
  reports a recursion limit error. Import the specific items a test needs.
- **A key binding with no focused element does nothing.** Any view that owns
  bindings must track a focus handle and take focus.
