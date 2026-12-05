# Design: prove the client opcodes and GM commands against the C++ server, automatically

Date: 2026-12-05. Status: draft for approval. A reviewer read it as a builder would; its questions are answered below ("After the review").

## Intent

The Rust port is nearly complete by count (`docs/ledger/README.md`) but little of it is proven equal to the
C++ server: one hand-written scenario (`crates/eq-bot/tests/diff_cpp.rs`) is compared against upstream, on a
machine with a hand-built Windows C++ server, and never in CI. Proof is slow because every check is written
by hand. The owner wants to prove faster.

This design makes proof come from data the project already has: the ledger lists every zone client opcode no
bot sends and every GM command no bot types, with what the upstream handler expects. A generator turns each
row into a probe; CI runs every probe against the vanilla C++ servers and the Rust servers and compares what
comes back. A row whose probe matches is proven at the `differential` level of `docs/replacement-plan.md`
section 4. This is the first batch of the plan's gate G2 ("same packets").

## Goals

1. **The C++ servers in CI.** A workflow builds upstream EQEmu 1d9cb5c on Linux once (cached by commit and
   patch), so every differential test runs on GitHub, not only on a hand-built Windows machine.
2. **Probes generated from the ledger, not written by hand:**
   - one per zone client opcode that a RoF2 client can send and no bot sends today (about 200 rows of
     `zone-client-opcodes.tsv` with a RoF2 number and an empty `eq-bot` column);
   - one per GM command no bot types (113 rows of `gm-commands.tsv`).
3. **One run compares them all.** Both stacks are started once per run, as programs, on scratch databases
   (the process stacks of `crates/eq-bot/tests/compare_cpp.rs`). A bot runs the probes in a fixed order; for
   each probe the packets each server sends back are captured and compared per opcode, after masks.
4. **Results the project can count.**
   - A file `docs/ledger/differential.tsv` lists every probe with its result: `equal`, `differs`
     (with the first difference) or `known` (a recorded difference with its reason).
   - The ledger README counts them, and `ratchet.tsv` gets a line so that the number of `equal` probes cannot
     drop and a new `differs` fails the check, the same way the ledger guards its other counts.
5. **A difference becomes work.** Each `differs` row is a defect to fix in the Rust port (with the
   `port-fix` skill) or a mask or `known` entry with a written reason. Nothing is masked silently.

## Non-goals

- Probes for what quests call (Lua functions and events). That is batch 2, after this one.
- Comparing calculations directly by compiling the C++ functions (`eq-formulas` oracle). It runs alongside
  this, separately.
- Fixing the differences the probes find. This design finds them and records them; fixing is ordinary
  port work afterwards.
- Performance. `compare_cpp` already measures it; this reuses its stack start only.
- The world client opcodes, the server-to-server opcodes and the login server. Only the zone client opcodes
  and GM commands are in this batch.

## Anti-goals

The work fails, even if it runs, if:

- **it goes green by masking.** Every mask and every `known` row needs a written reason, as `DIFF.md` requires
  today. A probe whose whole reply is masked does not count as `equal`.
- **CI turns flaky.** A probe that gives different results run to run, on the same commit, does not count; it
  is listed as unstable until its cause is masked with a reason or made deterministic.
- **a probe changes the live database or server folder.** Everything runs on loopback ports and scratch
  databases, as `diff_cpp` and `compare_cpp` do now.

## Constraints

- Upstream reference: EQEmu commit 1d9cb5c, the same as the ledger. Test-only patches to the C++ are allowed
  and are kept in `crates/eq-bot/diff/` (today: the world UDP port). They must not change behaviour when their
  variable is unset.
- The C++ build: no recipe exists yet. The other cloud session reported (2026-12-05) that it never built the
  C++ servers: it only has the source, at upstream 57a09d4, to read while porting. The workflow's build step is
  written from upstream's own build files (its CMake options and its CI) with Lua and Perl off, and is the first
  open item of the plan.
- The database: the PEQ dump, as the Acceptance workflow loads it (cached per ISO week).
- CI time: each push runs fmt, clippy, tests and the ledger check today. The C++ build and the probe run
  must not slow those down.
- The repository's rules apply: the four CI checks (CLAUDE.md), the ledger rewrite with each change it
  counts, and no AI attribution in commits.

## Approaches considered

| | Approach | Trade-off | Decision |
|---|---|---|---|
| A | C++ in CI and probes generated from the ledger | up-front work on the C++ build and the generator; then each new row costs nearly nothing to prove | **picked** by the owner |
| B | record real client sessions and replay them against both | proves what players do, grows with play time; the owner's server is customized (NMS), so its sessions do not replay against vanilla C++, and timing makes replays noisy | later, as ongoing checking after the switch |
| C | compile the C++ calculation functions and compare on random inputs | exact and fast, but only for pure math; says nothing about packets or the database | runs alongside, not part of this batch |

The owner also chose the order of batches: first what a client and a GM can send (this design), then what the
quests call.

## How it works

### 1. The C++ build workflow

A workflow `.github/workflows/differential.yml`:

1. builds upstream 1d9cb5c with the patches of `crates/eq-bot/diff/` (Lua and Perl off), and caches the binaries
   keyed by the commit and the patch files' hash;
2. loads the PEQ dump into MariaDB, as `acceptance.yml` does;
3. builds the Rust servers in release;
4. runs the probe test and `diff_cpp`, and uploads the reports.

It runs nightly, on demand, and on a push to `main` that changes `crates/zone`, `crates/world`, `crates/eq-bot`
or `docs/ledger`. It does not block other CI jobs; a failure is visible as a red run like Acceptance.

### 2. The generator

`eq-ledger` (or a small module of `eq-bot`) reads the two ledger files and writes the probe list:

- **Opcode probes.** One per row with a RoF2 number and no bot. The body is built from what the ledger note
  says the upstream handler checks:
  - "reads nothing": an empty body;
  - "tests the packet's size against `sizeof(X)`": a zero-filled body of the size of `X` as the RoF2 client
    sends it (from the RoF2 structs of `crates/eq-rof2`, or the decode table when the RoF2 patch translates
    it);
  - otherwise, or when the size cannot be found: the probe is listed as `not generated` with the reason, and
    counted, so the gap is visible.

  A table of overrides (a hand-written body or a set-up step, per opcode) covers opcodes where an all-zero
  packet means nothing (for example, one that needs a target or an item on the cursor). Overrides are added
  as the first results show which ones need them.
- **GM command probes.** One per GM command with no bot: the bot's account has GM status, and the probe says
  the command with no arguments and then with the first example from its upstream help text. What is compared
  is the messages the server sends back and any state packets that follow.

### 3. The probe run

One test (`crates/eq-bot/tests/probes_cpp.rs`):

1. starts each stack as programs on its own scratch database (the `start` of `compare_cpp.rs`, moved to a module
   both tests use);
2. logs in one bot per stack, creates the same character and zones in;
3. for each probe, in a fixed order: sends it, then sends a marker (a `/say` with the probe's name) and collects
   everything the server sends until the marker's echo. That bounds each probe's reply without guessing a
   time;
4. if a probe disconnects the bot, records that as its result, logs in again and goes on;
5. compares each probe's replies between the stacks per opcode, with the masks of `diff_cpp` (entity ids,
   times, ports, serial numbers) plus any added with a reason;
6. writes `differential.tsv` and a Markdown report.

Random numbers: probes are chosen to avoid chance where possible. Seeding both servers' random number
generators the same (the next step `DIFF.md` already names) is a follow-up, not a prerequisite: a probe that
depends on chance is listed as unstable until then.

### 4. The ledger

- `differential.tsv`: `unit`, `result` (`equal`, `differs`, `known`, `unstable`, `not generated`), `detail`.
  Written by the probe run in CI, committed by a person (or a bot commit) when it changes.
- `docs/ledger/README.md` gets a table of the counts; `ratchet.tsv` gets the number of `equal` rows, which may
  not drop.
- A probe that is `equal` also fills the `eq-bot` column of its row (it is now named by a bot scenario).

## Decided by the owner

- Approach A, with C alongside and B later.
- This batch covers what a client and a GM can send; quest calls come next.

## Calls made in this design (the owner can change them)

- The probe run reuses `compare_cpp`'s process stacks rather than `diff_cpp`'s in-process Rust server, so both
  sides run the same way.
- The workflow is separate from `ci.yml` and does not block the other checks.
- A difference fails the run only when it is new: the ratchet, as the ledger does.
- The calls listed under "After the review".
- Zero-filled bodies first; per-opcode overrides only where the first results need them.
- Seeding the random numbers is a follow-up.

## After the review

A reviewer read this design as the builder would and asked seven questions. One was the owner's to answer;
the owner had gone to sleep, so the recommendation stands as a call until the owner changes it.

**Proof per probe (the owner's question, answered as a call): packets first, rows where a probe writes.**
Section 4 of the replacement plan defines `differential` as packets *and* database rows. Each probe compares the
packets. The probes whose upstream handler writes to the database (GM commands and opcodes that change the
character, its inventory or its skills; listed in the overrides table as `writes`) also dump the character's rows
before and after on both stacks and compare the change, with the per-table masks of `diff_cpp`
(`VOLATILE_COLS`). Only a probe whose packets and, where it writes, rows are equal counts as `equal`. The other
choice was rows for every probe from the start: about twice the work and a slower run.

**The other six, settled as calls:**

1. **`differential.tsv` is an input, like `evidence.tsv`.** `eq-ledger write` does not build it; `check` checks
   its form (every unit is a row of its inventory, every `known` row has a reason). The probe run writes its
   results to a report, and a person copies the changes into the file, keeping the reasons of `known` rows.
   CLAUDE.md's rule on `docs/ledger/` gets `differential.tsv` added next to `evidence.tsv`.
2. **The `eq-bot` column stays what it is.** The generator lives in `eq-ledger`, outside `crates/eq-bot`, so it
   does not name every row at once. The probes are counted on their own (the `differential.tsv` table in the
   README); a probe that is `equal` does not change the `eq-bot` column.
3. **The differential workflow turns red on a probe that was `equal` in the committed file and is not now**, or
   on a new `differs`. It compares its run with the committed file. It does not block merging. A person commits
   new results; no bot pushes.
4. See the owner's question above.
5. **Quest scripts are off on both stacks:** each runs from a folder with empty quest folders (the C++ build has no
   Lua). The marker is a `/say`, which both echo without a script. The build recipe is the open item (see
   Constraints).
6. **Each probe starts from a known state:** the bot logs out and back in between probes (a few seconds each).
   Probes that change level, class, zone or death get a fresh character. One difference then cannot spread into
   later probes.
7. **Commands that end a process or lock out the bot** (`#shutdown`, `#worldshutdown`, `#zoneshutdown`,
   `#crashtest`, `#reloadworld`, `#suspend`, `#ban`, `#kick` of the bot, and the like) are on a deny list and
   counted as `not generated` with the reason. Their arguments, and the example arguments of every probed
   command, are written by hand in the overrides table, since upstream's help text shows placeholders.

## Left to the builder

- Where the generator lives (`eq-ledger` or `eq-bot`), and the exact format of the overrides table.
- The marker technique's details (a say echo, or another round trip that both servers answer in order).
- How long the probe run takes, and whether to split it across jobs.
- Which masks beyond `diff_cpp`'s are needed; each with its reason.
