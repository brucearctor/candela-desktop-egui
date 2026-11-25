#!/usr/bin/env bash
# Rejects commit messages that do not parse as Conventional Commits.
#
# Allowed types are the ones this repo actually uses. A merge commit and a
# revert commit are exempt: git writes those subjects itself.
set -euo pipefail

message_file="${1:?usage: check-commit-msg.sh <commit-msg-file>}"
subject="$(head -n 1 "$message_file")"

case "$subject" in
  "Merge "* | "Revert "* | "fixup! "* | "squash! "*) exit 0 ;;
esac

pattern='^(feat|fix|refactor|perf|test|docs|build|ci|chore|style)(\([a-z0-9._/-]+\))?!?: [a-z].*[^.]$'

if [[ ! "$subject" =~ $pattern ]]; then
  cat >&2 <<'EOF'
Commit subject rejected.

  type(scope): imperative summary

  type   feat | fix | refactor | perf | test | docs | build | ci | chore | style
  scope  optional, lowercase, names the area (config, rpc, shell, theme, ...)
  summary lowercase, imperative, no trailing period

Examples
  feat(catalog): render per-model pricing table
  fix(config): keep comments when rewriting cache TTL
EOF
  printf '\nGot: %s\n' "$subject" >&2
  exit 1
fi
