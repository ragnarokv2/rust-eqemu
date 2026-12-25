#!/bin/bash
# Fetch the workspace's crates so cargo fmt, clippy, test and the ledger work offline in a cloud session.
set -euo pipefail

if [ "${CLAUDE_CODE_REMOTE:-}" != "true" ]; then
  exit 0
fi

cd "${CLAUDE_PROJECT_DIR:-.}"

# the compiler and components that rust-toolchain.toml pins, as in CI (nothing to do when already installed)
rustup toolchain install --no-self-update

# The vendored LuaJIT (mlua) builds with cc and make
if ! command -v cc >/dev/null || ! command -v make >/dev/null; then
  apt-get update
  apt-get install -y build-essential
fi

# Fetch only when Cargo.lock or this script changed since the last fetch that succeeded
registry="${CARGO_HOME:-$HOME/.cargo}/registry"
mkdir -p "$registry"
hashes="$registry/.session-start-$(basename "$PWD").sha256"
if ! sha256sum --check --status "$hashes" 2>/dev/null; then
  rm -f "$hashes"
  cargo fetch --locked
  sha256sum "$PWD/.claude/hooks/session-start.sh" "$PWD/Cargo.lock" > "$hashes"
fi
