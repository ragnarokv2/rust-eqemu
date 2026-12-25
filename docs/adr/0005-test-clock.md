# ADR 0005: One clock for the servers and the bots, faster only in a test build

Status: Accepted
Date: 2026-12-25

**Use a speed above 1 only for waiting (spawns, lockouts, buffs, day and night), not for fight figures.** At 10x on
4 cores (debug build, zone in the test process) players swung up to 8 times less often per game second than at 1x.

## Context
A bot run waits most of its life: cast times, recasts, regeneration tics, respawns, sleeps in the scenarios. The C++
reads the system clock everywhere, and so did the port (zone, world, ucs, loginserver, queryserv, eq-db-repos,
eq-quest-lua, eq-bot). The tests use real sockets and a real database, so tokio's paused time cannot drive them.

## Decision
All time of the servers and the bots goes through `crates/eq-clock`, and only its `fast` feature
(`--features eq-clock/fast`, then `EQ_CLOCK=<speed>@<unix seconds of the anchor>`) makes game time run faster than
the wall clock.

- **Game time** is scaled: `eq_clock::Instant`, `system_now()`, `sleep`, `timeout`, `interval`, and in SQL
  `sql_now()` / `sql_unix_time()`.
- **The wall clock** (`eq_clock::real`) stays real: resend and keep-alive of the stream, database, lock and
  connection limits, reconnect backoff, log stamps, metrics, latency probes, file times.
- **In the bots** (`eq-bot/fast`): a sleep is game time, but one longer than 20 ms is never cut below 20 ms, the
  real work behind it (`eq_bot::time::sleep`). A limit on a wait is not scaled (reaching it is the failure); a
  deadline that waits for a game event is, and so is a window that watches what happens for N seconds. Latency and
  load measurements and the bot's side of the stream are real. Captured packets carry game time, so a fight
  statistic is per game second. A comparison with the C++ server refuses any speed but 1.
- The date is `anchor + (wall - anchor) * speed`, a function of the wall date alone: every process agrees, and a
  restart with the same setting continues the date (the downtime counted at speed, so no saved time is in the
  future).
- A zone that cannot keep up sets `eq_clock::take_lagged()` and the bot harness fails the run.
- A fast server says so at boot. A normal build with `EQ_CLOCK` set warns that it ignores it.
- The bot harness builds its fast servers into `target/fast`, so `target/debug` and `target/release` never hold one by
  accident. Build one by hand with `--target-dir target/fast` too.

## Consequences
- Without the feature every call is the call of the standard library or tokio behind an inlined newtype, and the SQL
  text is unchanged. `Instant` being its own type, mixing game and wall time does not compile.
- `clippy.toml` refuses a direct read of the system clock. A library or tool that is not part of a server or bot
  uses `eq_clock::real` or allows the lint with its reason. A test of eq-clock refuses `NOW()` and
  `UNIX_TIMESTAMP()` in the SQL of the other crates.
- One anchor belongs to one copy of a database: a later anchor, or a normal build afterwards, finds the saved dates
  in the future. Not for a database that is kept.
- Not scaled: `DEFAULT CURRENT_TIMESTAMP` columns, `os.time` / `os.date` of quest scripts, the calendar of the event
  scheduler on Windows (`GetLocalTime`), the C++ server of the
  differential and comparison runs.
- Timers have 1 ms resolution, so the jitter of a tick grows with the speed.

## Rejected
- Scaling the bots' limits on a wait: a zone boot and the database are real work, and a passing run saves nothing.
- A fixed epoch for the date: the date ends up years ahead, and 32-bit dates overflow.
- Process start (or midnight) as the epoch: a restart moves the date back.
- Scaling monotonic time only: AA and discipline reuse, item recast, lockouts, instance and data bucket expiry are
  compared by date.
- libfaketime for the database: a dependency that also changes MariaDB's own timeouts.
- `SET @@timestamp` per connection: the pool resets it, and it freezes time.
- Re-exporting the std and tokio functions in a normal build: clippy resolves them to the banned paths, and the
  `std::time::Instant` type would mix with game time without an error.
