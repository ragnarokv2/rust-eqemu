#!/usr/bin/env bash
# Waits until CI and Acceptance of a commit (default HEAD) are both finished, then prints their conclusions.
# Run it in the background: Acceptance takes about 40 minutes.
set -euo pipefail
sha=$(git rev-parse "${1:-HEAD}")
repo=$(git remote get-url origin | sed -E 's#.*github.com[:/]##; s#\.git$##; s#^git/##')
until out=$(gh api "repos/$repo/actions/runs?head_sha=$sha&per_page=20" \
  --jq '[.workflow_runs[] | {name, status, conclusion}]' 2>/dev/null) &&
  [ "$(jq length <<<"$out")" -ge 2 ] &&
  [ "$(jq '[.[] | select(.status != "completed")] | length' <<<"$out")" = 0 ]; do
  sleep 60
done
jq -r '.[] | "\(.name): \(.conclusion)"' <<<"$out"
