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

## Interleaved rounds, medians (`scripts/compare_rounds.sh`)

One run of a few minutes varies, and a machine drifts. The script runs a short warm-up of each stack (discarded, so
the database pages are cached for both), then `ROUNDS` (3) times C++ then Rust, each as its own run
(`EQBOT_COMPARE_ONLY=cpp|rust`), and `scripts/compare_median.py` prints the median and the min-max of each measure per
stack, the ratio of the medians, and "within noise" where the gap is smaller than the run-to-run spread. It waits
before each run until the 1 minute load average stays under 0.5 for a minute (3 minutes at most) and logs the load
before and after every run (`loads.tsv`). `EQBOT_COMPARE_SERVER_CPUS=2,3` runs the server programs under
`taskset -c` on those CPUs so that the bots and the database keep the others (Linux). Build everything first
(`cargo build --release` and `cargo test -p eq-bot --test compare_cpp --no-run`) so that no compile overlaps a run.

```
EQBOT_COMPARE_OUT=<folder> EQBOT_COMPARE_BOTS=10 EQBOT_COMPARE_SECS=300 EQBOT_COMPARE_SERVER_CPUS=2,3 \
  EQBOT_CPP_BIN=... EQBOT_CPP_SRC=... EQEMU_SERVER_DIR=... crates/eq-bot/scripts/compare_rounds.sh
```

## Building the C++ side on Linux

`diff/build-linux.sh <upstream source> <build dir>` builds `world zone loginserver shared_memory` (RelWithDebInfo,
`-O2 -g`, Perl off, Lua on) from Ubuntu 24.04 packages instead of vcpkg (the package list is in the script's header).
It applies the test patch of DIFF.md to the source tree and reverts it afterwards, fetches upstream's websocketpp
submodule (the system copy does not compile as C++20), and uses `diff/linux-shims/` for what Ubuntu lacks (CMake
configs for MariaDB, libsodium, libuv, Detour and header-only Boost, and cereal's bundled rapidjson). It uses ccache.

## On GitHub

The Acceptance workflow's job "comparison, C++ and Rust (linux-arm64)" runs on main, pull requests into main and dispatched runs, after the job `C++ servers`
has put upstream at the pinned commit (`CPP_SHA`, the one the port is compared with), built with `build-linux.sh`, into
`actions/cache` (`.github/actions/cpp-servers`: keyed on the commit and the build files; ccache when it has to build). It
builds the Rust release servers, and runs `compare_rounds.sh` with 5 bots for 90 s, 3 rounds, servers on CPUs 2-3.
The median table goes to the job summary and a notice, what the bots and the log scan found to a second notice, and
every run's files to the artifact `compare-linux-arm64`. It fails only when the harness breaks (a build fails, a
stack does not start, no bot finishes a loop); the numbers are never a limit. Runtime: see the job's last runs;
a cold C++ build adds its compile time to
the `C++ servers` job (limit 150 minutes; this job's is 90). The database is a service container, so it is not pinned to CPUs. Not compared: anything that needs quest scripts (the load loop runs the script-free
`StepKind::COMPARABLE` steps). See also `docs/superpowers/specs/2026-12-05-differential-probes-design.md`.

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
- **The same load.** `MultiBotRunner`, the soak's loop, with the steps that both can run without quest scripts
  and with stock PEQ content: zone in, walk, say, target, fight,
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
- Run on an otherwise quiet machine, and run both a few times: a single run of a few minutes varies. Use
  `compare_rounds.sh` for that: it interleaves the stacks and takes medians.
- In a single `compare_cpp` run the order is C++ first, then Rust, and the database server keeps its cache between
  the two; the rounds script warms both up first.
- The bots run on the same machine and take CPU too; their share is the same for both stacks.

## How long zoning takes (`zoning_latency`)

`cargo test -p eq-bot --test compare_cpp zoning_latency -- --ignored --nocapture` (with `EQEMU_SERVER_DIR`; the Rust
programs of `EQBOT_RUST_BIN`) zones one character to the neighbour zone and back, `EQBOT_ZONING_HOPS` (20) times,
and prints the median time between the packets of a zoning, and the one hop whose zone had to boot.

## The zone threads of one `rust-server` (`rust_server_zone_scaling`)

The same file has a second, manual test: one `rust-server` process with `EQBOT_SCALE_ZONES` static zones (8 by
default), `EQBOT_SCALE_BOTS` bots in each (2) logging in, walking and talking for `EQBOT_SCALE_SECS` (60), after
`EQBOT_SCALE_SETTLE` seconds (15) in which the zones are up and idle. It prints, per zone and over all zones, what
one zone-loop pass costs (`zone_tick_seconds` wall and CPU, `zone_tick_lag_seconds`, read from each zone's
`/metrics`), the CPU of each thread of the process (`/proc/<pid>/task`), and the connections MariaDB counts: with
the zones up, at the peak and 20 s after the last client left. `EQBOT_SCALE_POOL_MAX` sets
`server.database.pool_max`. `EQBOT_RUST_BIN` is a folder with `rust-server`.

```
EQEMU_SERVER_DIR=<server folder> EQBOT_SCALE_ZONES=32 \
  cargo test -p eq-bot --test compare_cpp rust_server_zone_scaling -- --ignored --nocapture
```

Raise MariaDB's `max_connections` for 32 zones (`set global max_connections=1000`): at the default of 151 zone-ins
fail with error 1040 (see the connection numbers above). Two micro benchmarks time the shared pieces on their
own: `cargo test -p eq-log --release --lib -- --ignored --nocapture log_lines_of_scoped_threads` and
`cargo test -p rust-zone --release --lib -- --ignored --nocapture shared_queue_submit_cost`.

## A crowd in one zone (`crowd_in_one_zone`)

25, 50, 100 and 200 level 60 clerics in North Qeynos against release programs: a raid that melees and nukes
four dummies (half), walkers that talk (a quarter), buffers (a quarter). Per step of one minute it prints the
zone's tick times (`#perf`), the time from an OP_Consider to its answer, datagrams and bytes the zone sends
(an iptables counter, needs root), CPU and memory, and from `/metrics` the tick phases and opcodes that cost
most. Pin the servers to one CPU and the bots (and the database) to the others:

```
EQEMU_SERVER_DIR=<server folder> EQBOT_RUST_BIN=<release programs> EQBOT_COMPARE_SERVER_CPUS=0 \
  taskset -c 1-3 cargo test --release -p eq-bot --test compare_cpp -- --ignored --nocapture crowd
```

`EQBOT_CROWD_STEPS` (25,50,100,200) and `EQBOT_CROWD_SECS` (60) change the steps.
