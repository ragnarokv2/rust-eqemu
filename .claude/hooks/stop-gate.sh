#!/usr/bin/env bash
# Stop: while Rust changed in the working tree, fmt and the ledger must pass before the session finishes
# (the two CI checks that are quick; clippy and the tests stay with the port-fix gate and CI).
set -uo pipefail
cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0
[ -z "$(git status --porcelain -- '*.rs' '*Cargo.toml' 2>/dev/null)" ] && exit 0
if ! out=$(cargo fmt --all -- --check 2>&1); then
  echo "cargo fmt --all -- --check fails; run cargo fmt --all before finishing:" >&2
  echo "$out" | tail -n 30 >&2
  exit 2
fi
if ! out=$(cargo run -q -p eq-ledger -- check 2>&1); then
  echo "the ledger is not current; run 'cargo run -p eq-ledger -- write' and add docs/ledger:" >&2
  echo "$out" | tail -n 20 >&2
  exit 2
fi
exit 0
