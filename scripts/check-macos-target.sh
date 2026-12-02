#!/bin/sh
# Type-checks the macOS-only code without a Mac.
#
# The app cannot be checked for `aarch64-apple-darwin` as a whole: `ring` builds C
# for the target and needs an Apple toolchain. The macOS tray module, though, only
# needs `tray-icon` and the two domain modules, all pure Rust, so this compiles
# exactly those for the macOS target and nothing else.
#
# It type-checks; it does not run. NSStatusItem behaviour still needs a Mac.
set -eu

repo=$(cd "$(dirname "$0")/.." && pwd)
work=${TMPDIR:-/tmp}/candela-macos-check
rm -rf "$work"
mkdir -p "$work/src"

cat > "$work/Cargo.toml" <<EOF
[package]
name = "candela-macos-check"
version = "0.0.0"
edition = "2024"

[dependencies]
async-channel = "2"
jiff = "1"

[target.'cfg(target_os = "macos")'.dependencies]
tray-icon = "0.21"
EOF

# Match the repo's pinned toolchain, which is the one that has the macOS std.
if [ -f "$repo/rust-toolchain.toml" ]; then
    cp "$repo/rust-toolchain.toml" "$work/rust-toolchain.toml"
fi

cat > "$work/src/lib.rs" <<EOF
pub mod domain {
    #[path = "$repo/src/domain/process.rs"]
    pub mod process;
    #[path = "$repo/src/domain/tray.rs"]
    pub mod tray;
}

#[path = "$repo/src/services/tray.rs"]
pub mod tray;
EOF

cd "$work"
exec cargo check --target aarch64-apple-darwin
