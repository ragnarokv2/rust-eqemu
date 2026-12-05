#!/bin/bash
# Fetch the workspace's crates so cargo fmt, clippy, test and the ledger work offline in a cloud session.
set -euo pipefail

if [ "${CLAUDE_CODE_REMOTE:-}" != "true" ]; then
  exit 0
fi

cd "${CLAUDE_PROJECT_DIR:-.}"

# rust-toolchain.toml names the components; rustup installs whichever is missing
# rust-toolchain.toml says "stable" and CI builds with the newest one: an older stable in the container
# cannot build what CI builds, so bring it up to date once a day
stamp="${RUSTUP_HOME:-$HOME/.rustup}/.session-start-updated"
if [ "$(cat "$stamp" 2>/dev/null)" != "$(date +%F)" ]; then
  rustup update stable --no-self-update
  date +%F > "$stamp"
fi
if ! cargo fmt --version >/dev/null 2>&1 || ! cargo clippy --version >/dev/null 2>&1; then
  rustup component add rustfmt clippy
fi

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
