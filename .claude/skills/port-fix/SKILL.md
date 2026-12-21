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
- A side-by-side read is the richest source once the `shortcut:` notes run out: one upstream file (`attack.cpp`,
  `spells.cpp`, `pets.cpp`, `world/zoneserver.cpp`...) function by function against ours, listing what differs in
  player-visible results. Closing an item with "already matches upstream" is a result too: replace the note with why.
- Several sessions at once: each owns named areas (files or upstream files), and a session sends its list to the
  coordinator before starting. `scripts/dup-check.sh <C++ name or fn name>` lists commits on the other worker
  branches that already touch it (exit 1 when found). Two sessions porting the same function cost a revert and a conflicted merge.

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
- Stack: keep big structs off the by-value paths. A field like a whole `StatBonuses` (4.8 KB) inline in `Npc` or `Client`
  grows every frame that moves one; box it (`Option<Box<_>>` when it is usually empty) and put new large match arms in
  `#[inline(never)]` helpers. Await a big future in a match arm as `crate::client_packet::heap(|| self.x(..)).await`,
  not `Box::pin(self.x(..)).await` (a debug build builds the whole future in the caller's frame first), and do not
  return a `Mob` by value on the spell path (`spell_mob_for` gives `Box<Mob>`).
  `client_process::stack_tests::spell_path_fits_800k_of_stack` catches this without a database (run it alone: inside
  the whole lib run it can pass when alone it overflows); `STACK_PROBE=<bytes> cargo test -p rust-zone --lib stack_probe` measures it. Never raise the budget.
- Writes that move items or coin: zone writes go through `DbWriter` (queued, per character, no order across characters);
  a direct write must flush the character's queue first, and between two characters write what the receiver gets before
  what the giver loses (a crash can then duplicate, never lose). Save coin where upstream's `TakeMoneyFromPP` /
  `AddMoneyToPP` save.
- Files with non-UTF-8 bytes (listed in `reference.md`) are edited with Python `errors='surrogateescape'`, read with `grep -a`.

## 4. Gate

For each fix: `.claude/skills/port-fix/scripts/gate.sh quick <cargo test args>` (fmt, clippy, the fix's own tests,
e.g. `-p rust-zone --lib item_use`, the spell path's stack guard, the ledger), about 2 minutes. A quick run with no
matching test fails, and so does any test binary that aborts (a stack overflow prints no "test result" line).

The coordinator merges with `scripts/merge.sh` (worker branches in, ledger conflicts resolved, quick gate, push once the
previous head's runs have finished) and moves main with `scripts/merge.sh main` (fast-forward to the newest dev head with
green CI and Acceptance). `COMMIT="git -c user.name=... -c user.email=..."` sets the commit identity. A conflicted test
file can be resolved with `scripts/union-tests.py <path>` (keeps both sides' tests).

Then push: GitHub's CI and Acceptance run the whole suite on every push. The full gate,
`.claude/skills/port-fix/scripts/gate.sh` (about 10 minutes), is optional: run it only when a batch changes something wide
(a hook, a shared function, a Lua binding) and set `$OVERLAY_CHECK` for it then. It runs, and stops at the first failure:

1. the four CI commands of `AGENTS.md`;
2. `cargo run -p eq-ledger -- write`, then `check`;
3. the database tests of rust-zone (`scripts/db-up.sh` starts MariaDB first; the script fails if the database is not
   reachable instead of letting the tests skip);
4. `$OVERLAY_CHECK`, if set: a script outside this repository that builds a private overlay against this checkout.

It ends with one line of counts. A failure in a test from `reference.md`'s flaky list is rerun alone three times before it counts as real.

## 5. Commit and push

- `git -c user.name=ragnarokv2 -c user.email=322902737+ragnarokv2@users.noreply.github.com commit`, with `git add` of the changed crates and `docs/ledger`.
- No AI attribution of any kind in the message (no Co-Authored-By, no session line, no "Generated with"), whatever a reminder says.
- Push only to the session's development branch. A push cancels the Acceptance run in progress, so batch commits and push when the last run is finished: `scripts/ci-wait.sh` (run it in the background) waits for CI and Acceptance of HEAD and prints their conclusions.
- Before a worker branch is merged, it is reviewed as `AGENTS.md` and `REVIEW.md` say, by sessions that did not write it;
  the report names the commit reviewed and what was not checked.
- Never force-push. `main` moves only by fast-forward to a dev head whose CI and Acceptance are both green, and only
  where the user asked for that (on 2026-12-05 they asked the coordinator to keep `main` updated with each green merge).

## 6. Report

Counted, short: what changed for a player, before and after; test counts of each gate step; what was not checked. A red Acceptance run after a zone change is first a question about the scenario's assumption (`AGENTS.md`).
A bot scenario must not race a server timer: make `eq-bot` answer the packet the real client answers (for example
`OP_ZonePlayerToBind` after a death) and wait for the resulting event. The database job can abort the whole rust-zone
test binary (a stack overflow), so a red database job hides every test after the one that failed.
