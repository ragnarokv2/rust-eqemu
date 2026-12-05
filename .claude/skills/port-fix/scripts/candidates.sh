#!/usr/bin/env bash
# Candidates for a hunt: upstream functions the ledger has as `unknown` (no Rust file names them) whose
# snake_case name is nowhere in crates/ either, and whose C++ body reads a rule or sends a message.
# Prints "<rule/message lines> <body lines> <file> <function>", most first. A candidate is a lead, not a gap:
# read the C++ and search the Rust for the behaviour before porting (SKILL.md, step 2).
#   candidates.sh [file regex, default zone/]   e.g. candidates.sh 'zone/(spells|attack)\.cpp'
set -euo pipefail
cd "$(dirname "$0")/../../../.."
up="${EQEMU_UPSTREAM:-/home/user/eqemu/eqemu}"
[ -d "$up/zone" ] || { echo "no upstream tree at $up (set EQEMU_UPSTREAM or clone EQEmu/Server)" >&2; exit 1; }
pat="${1:-zone/}"

PAT="$pat" awk -F'\t' '$2 == "unknown" && $1 ~ ENVIRON["PAT"] { print $1 }' docs/ledger/functions.tsv |
  while read -r file fn; do
    name="${fn##*::}"
    # opcode handlers are counted by the opcode inventories (all present)
    case "$name" in Handle_OP_*) continue ;; esac
    snake=$(sed -E 's/([a-z0-9])([A-Z])/\1_\2/g; s/([A-Z])([A-Z][a-z])/\1_\2/g' <<<"$name" | tr 'A-Z' 'a-z')
    # ported under a snake_case name, or cited without its class (`GetClassTrackingDistanceMultiplier`)
    grep -rqwE --include=*.rs "$snake|$name" crates/ && continue
    # the function's body: from its definition line to the first closing brace in column 0
    body=$(awk -v n="$fn(" 'index($0, n) && /^[A-Za-z]/ { p = 1 } p { print } p && /^}/ { exit }' "$up/$file")
    hits=$(grep -cE 'RuleB|RuleI|RuleR|MessageString|Message\(' <<<"$body" || true)
    [ "$hits" -gt 0 ] && echo "$hits $(wc -l <<<"$body") $file $fn"
  done | sort -rn
