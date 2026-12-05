# The C++ and the Rust servers under the same load

`tests/compare_cpp.rs` runs the same bot load against the vanilla upstream C++ servers and then against the Rust
servers, on the same machine, and writes one report with both side by side: what the bots measured (how long each
step took, what failed) and what the server processes used (memory, CPU time, whether one ended). `diff_cpp`
checks that the two servers *behave* the same; this measures how they *run*.

```
EQEMU_SERVER_DIR=<server folder>             # its eqemu_config.json names the source database (read only)
EQBOT_CPP_BIN=<upstream build>/bin           # the C++ programs, built as DIFF.md says
EQBOT_CPP_SRC=<upstream source tree>         # its utils/patches is read
cargo test -p eq-bot --test compare_cpp -- --ignored --nocapture
```

Without `EQBOT_CPP_BIN` and `EQBOT_CPP_SRC` only the Rust side runs: a baseline of this machine, and a check that
the harness works here.

| Variable | Default | |
|---|---|---|
| `EQBOT_COMPARE_BOTS` | 10 | bots playing at once |
| `EQBOT_COMPARE_SECS` | 300 | how long they play |
| `EQBOT_COMPARE_ZONES` | 3 | sleeping zone processes each stack starts (the bots use two zones) |
| `EQBOT_COMPARE_STEPS` | the comparable steps | the soak steps each loop runs, by name, comma separated |
| `EQBOT_RUST_BIN` | a `cargo build --release` of this tree | a folder with `rust-login`, `rust-world`, `rust-zone` |
| `EQBOT_COMPARE_OUT` | `$EQBOT_SOAK_OUT`, else the temp folder's `eqbot-soak` | where `compare_<time>.md` and `.json` go |

## On GitHub

The Acceptance workflow's job "comparison, Rust side (linux-x64)" runs the Rust side on every push: a release
build, 5 bots for 2 minutes, on the PEQ dump. The report goes to the job summary and to two notices (the table,
and what the bots and the log scan found), and the files to the artifact `compare-rust-linux-x64`. It fails only
when no bot finishes a loop; the figures are a baseline of a shared runner, to read across runs, not a limit.
The C++ side is not built there yet (see `docs/superpowers/specs/2026-12-05-differential-probes-design.md`).

## What runs

- **The same way for both.** Each stack runs as programs (the login server, world and the zone processes), from
  a temp folder of its own with the same `eqemu_config.json` and `login.json`, on free loopback ports. The C++ side
  also runs `shared_memory` first, as its start needs it. Both world programs read their client port from
  `EQEMU_WORLD_UDP_PORT` (the C++ through the test patch of DIFF.md).
- **The same data.** Each stack gets a scratch database `test_eqbot_cmp_<pid>_<cpp|rust>`, a copy of the source
  database's content with no accounts or characters, dropped at the end. In both, the default rule set gets
  `Zone:KillProcessOnDynamicShutdown = false` (a zone process outlives its zone, as the soak has it) and
  `Zone:ClientLinkdeadMS = 0`, and the bots' class may reach 100 in its weapon skills and offense at the first
  levels, so that a fight measures the server and not the dice.
- **The same load.** `MultiBotRunner`, the soak's loop, with the steps that both can do without quest scripts
  (the C++ build of DIFF.md has no Lua or Perl) and with stock PEQ content: zone in, walk, say, target, fight,
  loot, group, zone to the neighbour zone and back, camp and log in again (`StepKind::COMPARABLE`).
- **The same measuring.** The bots time each step from their side. A thread reads every server process's memory
  and CPU time each second (`procstat`: `/proc` on Linux, the process API on Windows). The soak's scan for
  error lines reads both stacks' logs.

## Reading the report

The summary table has a row per measure, a column per stack, their ratio (Rust divided by C++: below 1 means Rust
has less of it) and which way is better.

- **Stack ready**: from starting the first program to world registered with the login server and every zone
  process with world. The C++ figure includes `shared_memory`.
- **Loops completed, step failures, disconnects**: how much the bots got done and how often a step failed.
- **Server processes that ended**: nothing stops a process during a run, so a process that ended crashed.
- **Server log errors**: log lines that name an error, a panic or a fatal condition. The two servers do not log
  the same things, so compare this within one stack across runs more than across stacks.
- **Memory**: the sum over the stack's processes of each one's peak (and mean) resident memory.
- **CPU time**: the CPU time all the stack's processes used while the bots played; per loop, divided by the loops
  the bots completed, which corrects for one stack getting more done.
- **Per step**: median and 95th percentile in milliseconds, and failures. For `zone_in`, *first* is the first bot's
  log in, character creation and zone in, which waits for the zone to boot.

Below the table, each stack's processes with their own figures. Logs stay in the temp folders the run names.

## Fair comparison

- Use an optimized C++ build (RelWithDebInfo or Release) against the Rust release build. A debug build of
  either says nothing.
- Run on an otherwise quiet machine, and run both a few times: a single run of a few minutes varies.
- The order is C++ first, then Rust. The database server keeps its cache between the two; run the comparison
  twice and use the second report if the first stack's numbers look cold.
- The bots run on the same machine and take CPU too; their share is the same for both stacks.
