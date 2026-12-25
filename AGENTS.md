# Working in this repository

## Before every push

CI (`.github/workflows/ci.yml`) runs these five commands and fails on any of them:

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
.github/check-lint-ratchet.py
cargo test --workspace
cargo run -p eq-ledger -- check
.github/check-doc-links.py
```

The third counts, per crate, `allow` attributes, undocumented unsafe blocks and `let _` on a `#[must_use]` value:
fix the new code. When a count fell, run it with `write` and commit `.github/lint-ratchet.tsv`.

## Hook traits (`ZoneHooks`, `NpcHooks`, `WorldHooks`, `ItemHooks`)

They are the plugin interface (`crates/eq-plugin`, `docs/plugins.md`). Adding, removing or changing a method
there needs: the method forwarded in `crates/eq-plugin/src/chain_*.rs`, a row in `docs/plugins.md`, `API_VERSION`
raised (minor for a new method with a vanilla default, major otherwise) and `api.txt` rewritten with
`EQ_PLUGIN_BLESS=1 cargo test -p eq-plugin --test api`; `cargo test -p eq-plugin` fails without them.

## Porting rules

- The spec is upstream EQEmu/Server at 1d9cb5c, in `$EQEMU_UPSTREAM` (default `/home/user/eqemu/eqemu`),
  read-only (a hook refuses edits there). Read the whole C++ function and its callers before porting;
  the `cpp-analyst` subagent does that read. The workflow is the `port-fix` skill.
- Public main matches upstream, quirks included. A fork's behaviour goes behind a hook in its own repo.
  Guards against data loss, crashes and security holes stay even where the C++ lacks them.
- Another entity is its `u16` id into `EntityList`; never hold a reference to it (`docs/adr/0001-entity-model.md`).
  A choice that spans crates gets an ADR in `docs/adr/` (`0000-template.md`).
- A branch is reviewed by the `parity-reviewer` subagent (and `unsafe-auditor` for unsafe, layout or
  concurrency) before it lands, never by the session that wrote it; `REVIEW.md` says how hard to look.
- A Stop hook blocks finishing while Rust changed and fmt or the ledger check fails.

## Working method

- New behaviour that is not a port gets a short spec before code: ask about the edge cases first, then name the test
  that decides when it is done. For a port the C++ is the spec.
- One concern per commit, checked with the quick gate (`port-fix` skill). A slice that drifts from the spec is
  discarded and restarted with what it taught, not patched further.
- An option that was tried or weighed and dropped goes into the commit message ("Rejected: X, because Y"), or into the
  ADR when the choice spans crates: the reviewer reads it.
- Done means: the tests ran and their output is in the report, no check was weakened to get there, and what was not
  checked is listed.
- A mistake made twice becomes a test, a lint, a hook or a CI step. This file takes only what a check cannot decide.

## The ledger (`docs/ledger/`)

`docs/ledger/` is generated from the source. The last CI command fails when it does not match what the
source gives, so a commit that changes what the ledger counts must carry the rewritten ledger:

```
cargo run -p eq-ledger -- write
git add docs/ledger
```

Run it after adding or removing any of these: a client opcode handler (a `match` arm on `OP_x` in zone
or world), a server opcode handler, a GM command or `#set` / `#show` / `#find` sub command, a quest event
that is raised, a Lua binding (method, function, constant, property), a spell effect id that the zone
handles, a rule read by name (`"Category:Name"`), a table of `crates/eq-db-repos`, a database update,
or a name in a file of `crates/eq-bot` (the ledger also counts which units a bot scenario names). When in
doubt, run it: without a change to count it leaves the files as they are.

Merging a branch: run `git config merge.ledger.driver true` once in the clone. `.gitattributes` then makes a
merge keep this side's generated ledger files instead of conflicting on them (README.md, ratchet.tsv and
the rest); run `write` after the merge to rewrite them from the merged source. `evidence.tsv` merges as text.

`write` never accepts a count that got worse (more `missing`, more `unknown`, more units no bot names).
It prints the count and exits with 1. Fix the cause; raise a number in `docs/ledger/ratchet.tsv` by hand
only when the worse count is intended, in the same commit.

Do not edit the files of `docs/ledger/` by hand, except `evidence.tsv` (what it is for is in
`docs/ledger/README.md`). `docs/ledger/upstream/` is taken from the upstream C++ tree by
`cargo run -p eq-ledger -- extract <path to upstream>` and only changes when the tool's extraction does.

## Bot scenarios

`.github/workflows/acceptance.yml` runs the scenarios of `crates/eq-bot` against a real database on
Linux arm64 (the server's platform) on every push, sharded across four `bots (linux-arm64-1..4)` jobs.
`.github/check-bot-shards.sh` enforces that every top-level `crates/eq-bot/tests/*.rs` test binary appears
in exactly one shard (prefer adding new scenario modules to an existing `bundle_*.rs` test binary rather
than adding a standalone top-level test file). A scenario that assumes something about the zone
(a position, a table the zone reads at boot, a spell row) breaks when the zone changes it: a red
Acceptance run after a zone change is first a question about the scenario's assumption. The tables a
scenario copies are listed at the top of `crates/eq-bot/tests/common/mod.rs`, `full_flow.rs` and
`soak.rs`: a table the zone newly reads belongs in those lists. A coverage scenario fails when world or a
zone queries a table it did not copy ("queries on a table the scenario does not copy", with the queries).

A push to a branch other than main runs only the bot shards and the database tests. The C++ jobs below (C++ servers,
both differentials, comparison) run on main, on a pull request into main and on `workflow_dispatch`. To run them for
a branch: `gh api -X POST repos/{owner}/{repo}/actions/workflows/acceptance.yml/dispatches -f ref=<branch>`.

The same workflow has these other jobs on Linux arm64:
- "database tests (linux-arm64)": the tests of `crates/zone`, `crates/world`, `crates/loginserver`,
  `crates/ucs`, `crates/queryserv` and `crates/eq-db-repos` that read a database (they skip without
  `EQEMU_SERVER_DIR`, so `cargo test` here and the CI workflow do not run them) against the PEQ dump with
  the two characters of `.github/acceptance-characters.sql`. Such a test sets what it needs in its scratch
  copy (class, GM, bind point, rows of its own): what it reads from the real tables is the stock PEQ data,
  not a live server's.
- "C++ servers (linux-arm64)": builds upstream C++ 1d9cb5c (with Lua on) into the cache the next three jobs use
  (`.github/actions/cpp-servers`, also used by `fuzz.yml`).
- "differential, C++ vs Rust (linux-arm64-<shard>)": runs `cargo test -p eq-bot --test diff_cpp` with each shard's
  test names. `.github/check-diff-shards.py` (in the CI workflow) enforces that every `diff_cpp` test is selected by
  exactly one step.
- "differential stats, C++ vs Rust (linux-arm64)": character creation, stats and regeneration against the same
  C++ build (`crates/eq-bot/DIFF_STATS.md`).
- "comparison, C++ and Rust (linux-arm64)": runs interleaved `compare_cpp` rounds of that C++ build against the
  Rust release binaries.

When editing `docs/**`, `.github/workflows/book.yml` runs `python3 docs/book/generate_status.py`,
`mdbook build docs/book` and `lychee --offline --include-fragments 'docs/book/book/**/*.html'` (see
`docs/book/README.md`).

The plan these belong to is `docs/replacement-plan.md`.
