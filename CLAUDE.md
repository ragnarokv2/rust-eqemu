# Working in this repository

## Before every push

CI (`.github/workflows/ci.yml`) runs these four commands and fails on any of them:

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p eq-ledger -- check
```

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

`write` never accepts a count that got worse (more `missing`, more `unknown`, more units no bot names).
It prints the count and exits with 1. Fix the cause; raise a number in `docs/ledger/ratchet.tsv` by hand
only when the worse count is intended, in the same commit.

Do not edit the files of `docs/ledger/` by hand, except `evidence.tsv` (what it is for is in
`docs/ledger/README.md`). `docs/ledger/upstream/` is taken from the upstream C++ tree by
`cargo run -p eq-ledger -- extract <path to upstream>` and only changes when the tool's extraction does.

## Bot scenarios

`.github/workflows/acceptance.yml` runs the scenarios of `crates/eq-bot` against a real database on
Linux x64, Linux arm64 and Windows x64 on every push. A scenario that assumes something about the zone
(a position, a table the zone reads at boot, a spell row) breaks when the zone changes it: a red
Acceptance run after a zone change is first a question about the scenario's assumption. The tables a
scenario copies are listed at the top of `crates/eq-bot/tests/common/mod.rs`, `full_flow.rs` and
`soak.rs`: a table the zone newly reads belongs in those lists. A coverage scenario fails when world or a
zone queries a table it did not copy ("queries on a table the scenario does not copy", with the queries).

The plan these belong to is `docs/replacement-plan.md`.
