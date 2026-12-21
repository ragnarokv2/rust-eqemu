#!/usr/bin/env bash
# PreToolUse on Edit|Write: the C++ reference and the generated ledger are not edited by hand.
set -uo pipefail
f=$(jq -r '.tool_input.file_path // empty')
[ -z "$f" ] && exit 0
up="${EQEMU_UPSTREAM:-/home/user/eqemu/eqemu}"
case "$f" in
  "$up"/*)
    echo "The C++ reference ($up, EQEmu/Server 1d9cb5c) is read-only: it is the spec. Port the behaviour in crates/." >&2
    exit 2 ;;
esac
rel="${f#"${CLAUDE_PROJECT_DIR:-$PWD}"/}"
case "$rel" in
  docs/ledger/evidence.tsv) ;;
  docs/ledger/*)
    echo "docs/ledger is generated: run 'cargo run -p eq-ledger -- write' (only evidence.tsv is edited by hand; see AGENTS.md)." >&2
    exit 2 ;;
esac
exit 0
