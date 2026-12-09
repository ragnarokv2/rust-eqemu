#!/usr/bin/env bash
# Every test binary of crates/eq-bot (a top-level file of tests/) must be in exactly one shard of the
# "Bot scenarios" matrix in acceptance.yml.
set -euo pipefail
cd "$(dirname "$0")/.."
bad=0
for f in crates/eq-bot/tests/*.rs; do
  t=$(basename "$f" .rs)
  n=$(grep -E '^ +tests: ' .github/workflows/acceptance.yml | grep -cw -- "$t" || true)
  [ "$n" = 1 ] || { echo "test binary '$t' is in $n shards of .github/workflows/acceptance.yml (want 1)"; bad=1; }
done
exit $bad
