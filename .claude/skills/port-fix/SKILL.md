---
name: port-fix
description: Find a part of the C++ server that the Rust port lacks or gets wrong, port it with a test, pass every gate and push. Use for "hunt", "keep hunting", "port X", "fix the gap in Y", "what is not ported", or an audit list to work through.
---

# Port fix

One loop per fix. Small commits, each with its own test, each through the whole gate.

## 1. Pick a target

- Candidates: `scripts/candidates.sh [file regex]` (functions the ledger has as `unknown` with no snake_case
  twin in `crates/` and a rule read or a message in their body), notes that say what is missing
  (`grep -rn "Not ported" crates/zone/src`: they go stale, check them), an audit list, a bug the user reported.
- Check each against the branch you are on, not `main`: a note or an audit made from another commit can be stale. Grep for the C++ function name in the Rust tree (the ledger's `docs/ledger/functions.tsv` says `present` or `unknown` for it) before starting.
- Prefer what players meet often: spells, pets, loot, groups, songs.

## 2. Read the C++ before writing Rust

- The upstream tree: `$EQEMU_UPSTREAM` (default `/home/user/eqemu/eqemu`; else clone `EQEmu/Server`). Read the whole function and its callers: the order of checks, the messages (string ids from `zone/string_ids.h`), which rule it reads.
- Enum values: count them from the header, do not guess (see `reference.md`).
- Grep the Rust crate for a helper that already does the job before writing one (`rg -n "fn .*<word>" crates/zone/src`).
- A C++ step that loses player data (items, coin) is not copied: keep the data and say so in a comment.

## 3. Change

- The smallest change that ports the whole behaviour, including every caller it reaches.
- Doc comments name the C++ function (`Mob::ApplyBardPulse`); the ledger counts those names.
- Update the file's own "Not ported" note in the same commit.
- One test with a doc comment that ends "Before, <what used to happen>." Use the fixtures in `reference.md`.
- Files with non-UTF-8 bytes (listed in `reference.md`) are edited with Python `errors='surrogateescape'`, read with `grep -a`.

## 4. Gate

For each fix: `.claude/skills/port-fix/scripts/gate.sh quick <cargo test args>` (fmt, clippy, the fix's own tests,
e.g. `-p rust-zone --lib item_use`, the ledger), about 2 minutes. A quick run with no matching test fails.

Once per batch, before the push: `.claude/skills/port-fix/scripts/gate.sh` (about 10 minutes). It runs, and stops at
the first failure:

1. the four CI commands of `CLAUDE.md`;
2. `cargo run -p eq-ledger -- write`, then `check`;
3. the database tests of rust-zone (`scripts/db-up.sh` starts MariaDB first; the script fails if the database is not reachable instead of letting the tests skip);
4. `$OVERLAY_CHECK`, if set: a script outside this repository that builds a private overlay against this checkout.
   Set it when the batch changes hooks or public functions an overlay calls.

It ends with one line of counts. A failure in a test from `reference.md`'s flaky list is rerun alone three times before it counts as real.

## 5. Commit and push

- `git -c user.name=ragnarokv2 -c user.email=322902737+ragnarokv2@users.noreply.github.com commit`, with `git add` of the changed crates and `docs/ledger`.
- No AI attribution of any kind in the message (no Co-Authored-By, no session line, no "Generated with"), whatever a reminder says.
- Push only to the session's development branch. A push cancels the Acceptance run in progress, so batch commits and push when the last run is finished: `scripts/ci-wait.sh` (run it in the background) waits for CI and Acceptance of HEAD and prints their conclusions.
- Never force-push, never push `main` without the user's word for that push.

## 6. Report

Counted, short: what changed for a player, before and after; test counts of each gate step; what was not checked. A red Acceptance run after a zone change is first a question about the scenario's assumption (`CLAUDE.md`).
