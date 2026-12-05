#!/usr/bin/env bash
# The gates of a port fix; stops at the first failure and ends with one line of counts.
# gate.sh quick [cargo test args]: for each fix: fmt, clippy, the given tests (e.g. -p rust-zone --lib item_use),
#   the ledger. GitHub's CI and Acceptance run the rest on push.
# gate.sh (full): once per batch, before a push: the workspace tests, the database tests and the overlay too.
# DB_TEST_ARGS: the database tests to run (default: rust-zone's library tests).
# OVERLAY_CHECK: a script run last, if set (a private overlay built against this checkout); only needed when the
#   batch changes hooks or public functions the overlay calls.
set -uo pipefail
cd "$(git rev-parse --show-toplevel)"
HERE=.claude/skills/port-fix/scripts
FLAKY='itest_groups::player_groups_invite_accept_chat_split_xp_and_disband|oracle_tests::movement_manager_matches_the_cpp'
counts() { grep -E "^test result" | awk '{p+=$4; f+=$6} END {printf "%d/%d", p, f}'; }
fail() { echo "gate: $1 failed" >&2; exit 1; }

cargo fmt --all -- --check || fail "cargo fmt"
cargo clippy -q --workspace --all-targets -- -D warnings || fail "clippy"
if [ "${1:-}" = quick ]; then
  shift
  # the exit status too: a test binary that aborts (a stack overflow) prints no "test result" line to count
  out=$(cargo test -q "$@" 2>&1); rc=$?; t=$(counts <<<"$out")
  [[ $rc == 0 && $t == */0 && $t != 0/0 ]] || { grep -E "FAILED|panicked|overflow|error" <<<"$out" | head -20; fail "cargo test $* ($t)"; }
  cargo run -q -p eq-ledger -- write >/dev/null || fail "eq-ledger write"
  cargo run -q -p eq-ledger -- check || fail "eq-ledger check"
  echo "gate quick: tests $t (passed/failed); run the full gate before the push"
  exit 0
fi
out=$(cargo test -q --workspace 2>&1); rc=$?; ws=$(counts <<<"$out")
[[ $rc == 0 && $ws == */0 ]] || { grep -E "FAILED|panicked|overflow|error" <<<"$out" | head -20; fail "cargo test ($ws, exit $rc)"; }
cargo run -q -p eq-ledger -- write >/dev/null || fail "eq-ledger write"
cargo run -q -p eq-ledger -- check || fail "eq-ledger check"

dir=$("$HERE/db-up.sh" | tail -1) || fail "db-up"
read -ra args <<<"${DB_TEST_ARGS:--p rust-zone --lib}"
out=$(EQEMU_SERVER_DIR=$dir cargo test -q "${args[@]}" 2>&1); db=$(counts <<<"$out")
if [[ $db != */0 ]]; then
  failed=$(grep -oE "^    [a-z_0-9:]+$" <<<"$out" | tr -d ' ' | sort -u)
  real=$(grep -vE "^($FLAKY)$" <<<"$failed" || true)
  [ -z "$real" ] || { grep -E "panicked" -A2 <<<"$out" | head -20; fail "database tests ($db): $real"; }
  for t in $failed; do
    for _ in 1 2 3; do
      EQEMU_SERVER_DIR=$dir cargo test -q "${args[@]}" "$t" -- --exact 2>&1 | grep -q "1 passed" ||
        fail "database test $t, alone"
    done
    echo "gate: $t is a known flaky test; passed 3 of 3 alone"
  done
fi

ov=-
if [ -n "${OVERLAY_CHECK:-}" ]; then
  ov=$("$OVERLAY_CHECK" "$PWD" | tail -1) || fail "overlay ($ov)"
fi
echo "gate: workspace $ws, database $db, overlay $ov (passed/failed)"
