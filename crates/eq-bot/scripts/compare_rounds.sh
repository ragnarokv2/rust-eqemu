#!/bin/sh
# C++ and Rust under the same bot load, interleaved: a short discarded warm-up of each, then ROUNDS x (C++, Rust),
# then medians and spread (compare_median.py). Environment as COMPARE.md; extra:
#   ROUNDS (3)  WARMUP_SECS (30)  EQBOT_COMPARE_OUT (required: one folder, it gets run_<n>_<stack>/ and the summary)
# EQBOT_COMPARE_SERVER_CPUS is passed on to the harness (servers on those CPUs only).
# Before each run it waits until the 1 minute load stays under QUIET_LOAD (0.5) for a minute, and logs the load
# before and after into loads.tsv. Build the test binary first (cargo test --no-run) so no compile overlaps a run.
set -eu
OUT=${EQBOT_COMPARE_OUT:?set EQBOT_COMPARE_OUT}; ROUNDS=${ROUNDS:-3}; QUIET=${QUIET_LOAD:-0.5}
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT"; printf 'run\tstack\tload_before\tload_after\n' > "$OUT/loads.tsv"
load() { cut -d' ' -f1 /proc/loadavg; }
quiet() { # load under $QUIET for 6 samples 10 s apart; gives up after 3 minutes and goes on
  ok=0; n=0
  while [ $ok -lt 6 ] && [ $n -lt 18 ]; do
    if awk -v l="$(load)" -v q="$QUIET" 'BEGIN{exit !(l<q)}'; then ok=$((ok+1)); else ok=0; fi
    n=$((n+1)); sleep 10
  done
}
one() { # name stack secs
  quiet; b=$(load)
  EQBOT_COMPARE_ONLY=$2 EQBOT_COMPARE_SECS=$3 EQBOT_COMPARE_OUT="$OUT/$1_$2" \
    cargo test -p eq-bot --test compare_cpp cpp_and_rust_under_the_same_load -- --ignored --nocapture > "$OUT/$1_$2.log" 2>&1 || {
      # the log is in the artifact, but the step's own output must show why a run died
      echo "compare_cpp failed ($1, $2); panics and the end of its log:"
      grep -a -A12 "panicked at" "$OUT/$1_$2.log" | head -60
      tail -n 30 "$OUT/$1_$2.log"
      exit 1
    }
  printf '%s\t%s\t%s\t%s\n' "$1" "$2" "$b" "$(load)" >> "$OUT/loads.tsv"
}
for s in cpp rust; do one warmup $s "${WARMUP_SECS:-30}"; rm -rf "$OUT/warmup_$s"; done
r=1
while [ $r -le "$ROUNDS" ]; do
  for s in cpp rust; do one "run$r" $s "${EQBOT_COMPARE_SECS:-300}"; done
  r=$((r+1))
done
python3 -I "$HERE/compare_median.py" "$OUT" > "$OUT/summary.md"
cat "$OUT/summary.md"
