#!/usr/bin/env bash
# The coordinator's merge of the worker branches into the development branch.
# merge.sh: fetch and merge each worker branch (docs/ledger conflicts resolved, any other conflict stops), rewrite the
#   ledger, run the quick gate on the crates CI tests, then push once the previous head's CI and Acceptance have
#   finished (a push cancels the run in progress).
# merge.sh main: fast-forward origin/main to the newest development head whose CI and Acceptance are both green
#   (if main has commits it lacks, merges origin/main into the development branch, pushes that and stops: the merge
#   commit needs a green run of its own first; never forces).
# WORKERS: the worker branches (default: every origin/ccr-port-*). DEV: the development branch (default: current).
# COMMIT: the git command line for commits (author/committer identity).
set -uo pipefail
cd "$(git rev-parse --show-toplevel)"
HERE=.claude/skills/port-fix/scripts
DEV=${DEV:-$(git branch --show-current)}
COMMIT=${COMMIT:-git}
repo=$(git remote get-url origin | sed -E 's#.*github.com[:/]##; s#\.git$##; s#^git/##')
runs() { gh api "repos/$repo/actions/runs?head_sha=$1&per_page=20" --jq '[.workflow_runs[]|select(.name=="CI" or .name=="Acceptance")]'; }
finished() { [ "$(runs "$1" | jq '[.[]|select(.status!="completed")]|length')" = 0 ]; }
green() { local r; r=$(runs "$1"); [ "$(jq '[.[]|.name]|unique|length' <<<"$r")" = 2 ] &&
  [ "$(jq '[.[]|select(.conclusion!="success")]|length' <<<"$r")" = 0 ]; }
push() { for i in 1 2 3 4; do git push -q "$@" && return 0; sleep $((i * 4)); done; return 1; }

if [ "${1:-}" = main ]; then
  git fetch -q origin main "$DEV"
  sha=$(git rev-parse "origin/$DEV")
  green "$sha" || { echo "merge: origin/$DEV ($sha) is not green on CI and Acceptance; main stays"; exit 1; }
  if ! git merge-base --is-ancestor origin/main "$sha"; then
    git merge -q --no-edit origin/main || { git merge --abort; echo "merge: origin/main does not merge cleanly"; exit 1; }
    # the merge keeps this side's ledger files: rewrite them from the merged source, or CI fails on the merge commit
    cargo run -q -p eq-ledger -- write >/dev/null || { echo "merge: eq-ledger write refused"; exit 1; }
    git diff --quiet docs/ledger || { git add docs/ledger && $COMMIT commit -q -m "Ledger after the merge"; }
    push origin "$DEV" || { echo "merge: push of $DEV failed; main stays"; exit 1; }
    echo "merge: merged origin/main into $DEV ($(git rev-parse HEAD)); main stays until CI and Acceptance are green on it: run this again then"
    exit 1
  fi
  push origin "$sha:main" && echo "merge: main -> $sha"
  exit
fi

rm -rf target/debug/incremental   # the disk fills fast with several sessions' builds
git fetch -q origin '+refs/heads/ccr-port-*:refs/remotes/origin/ccr-port-*'
read -ra workers <<<"${WORKERS:-$(git for-each-ref --format='%(refname:short)' 'refs/remotes/origin/ccr-port-*' | tr '\n' ' ')}"
for b in "${workers[@]}"; do
  n=$(git rev-list --count "HEAD..$b"); echo "merge: $b $n new"; [ "$n" = 0 ] && continue
  git merge -q --no-edit "$b" && continue
  other=$(git diff --name-only --diff-filter=U | grep -v '^docs/ledger/')
  [ -z "$other" ] || { echo "merge: $b conflicts outside docs/ledger (resolve, or union-tests.py for test files):"; echo "$other"; exit 1; }
  if git diff --name-only --diff-filter=U | grep -q evidence.tsv; then python3 - <<'PY'
import re
p = 'docs/ledger/evidence.tsv'; s = open(p).read()
def f(m):
    a = m.group(1).splitlines(True); b = m.group(2).splitlines(True)
    return ''.join(a + [l for l in b if l not in a])
open(p, 'w').write(re.sub(r'<<<<<<< [^\n]*\n(.*?)=======\n(.*?)>>>>>>> [^\n]*\n', f, s, flags=re.S))
PY
  fi
  for f in $(git diff --name-only --diff-filter=U | grep '^docs/ledger/' | grep -v evidence.tsv); do git checkout --ours "$f"; done
  cargo run -q -p eq-ledger -- write >/dev/null || { echo "merge: eq-ledger write refused"; exit 1; }
  git add -A docs/ledger && $COMMIT commit -q --no-edit || exit 1
done
cargo run -q -p eq-ledger -- write >/dev/null || { echo "merge: eq-ledger write refused"; exit 1; }
git diff --quiet docs/ledger || { git add docs/ledger && $COMMIT commit -q -m "Ledger after the merge"; }
"$HERE/gate.sh" quick -p eq-quest-lua -p rust-zone -p rust-world -p eq-formulas -p eq-devtools -p eq-db-repos || exit 1
[ "$(git rev-list --count "origin/$DEV..HEAD")" = 0 ] && { echo "merge: nothing to push"; exit 0; }
prev=$(git rev-parse "origin/$DEV")
until finished "$prev"; do sleep 60; done
push -u origin "$DEV" && echo "merge: pushed $(git rev-parse --short HEAD); previous head $(green "$prev" && echo green || echo NOT green)"
