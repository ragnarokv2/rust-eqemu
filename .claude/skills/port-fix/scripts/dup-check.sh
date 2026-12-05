#!/usr/bin/env bash
# Before porting a function: is it already being ported on another worker branch?
# dup-check.sh <C++ name or Rust word>...: lists commits on the worker branches (not yet in HEAD) whose diff adds or
# removes that word. Exits 1 when any is found. WORKER_BRANCHES: the refs to search (default: origin/ccr-port-*).
set -uo pipefail
cd "$(git rev-parse --show-toplevel)"
[ $# -gt 0 ] && [ -n "$1" ] || { echo "usage: dup-check.sh <name>..." >&2; exit 2; }
git fetch -q origin '+refs/heads/ccr-port-*:refs/remotes/origin/ccr-port-*' 2>/dev/null || true
read -ra refs <<<"$(git for-each-ref --format='%(refname:short)' "refs/remotes/${WORKER_BRANCHES:-origin/ccr-port-*}" | tr '\n' ' ')"
[ ${#refs[@]} -gt 0 ] || { echo "dup-check: no worker branches"; exit 0; }
found=0
for w in "$@"; do
  for r in "${refs[@]}"; do
    hits=$(git log --oneline -S "$w" "$r" --not HEAD -- crates 2>/dev/null)
    [ -z "$hits" ] || { echo "$w on $r:"; sed 's/^/  /' <<<"$hits"; found=1; }
  done
done
[ $found = 0 ] && echo "dup-check: none of [$*] is on ${refs[*]} beyond HEAD"
exit $found
