# ADR 0005: One clock for the servers and the bots, faster only in a test build

Status: Accepted
Date: 2026-12-25

**Use a speed above 1 for waiting (spawns, lockouts, buffs, day and night). For fight figures build with `--release`,
stay at 10 or below, and allow swing rates up to 4% low.** A debug build does not keep up: at 10x with 30 fighters on
4 cores players swung up to 8 times less often per game second.

## Measured
4 cores, release build, the zone in the test process, the Rust side of the combat statistics (240 game seconds of
fight; wall time includes the boot). Two runs where two figures are given.

| | 1x | 10x | 20x |
|---|---|---|---|
| wall time of one test | 287 s | 71 s | 53-59 s |
| 30 players, swings/s: warrior 20 / 60, monk 20 / 60 | 2.79-2.91 / 4.06-4.18, 0.42-0.43 / 0.61-0.63 | 2.81-2.84 / 3.89-3.99, 0.41-0.42 / 0.61-0.63 | 2.81 / 3.95, 0.42 / 0.62 |
| NPC melee, swings/s: warrior 20 / 60, monk 20 / 60, special | 2.99 / 4.06, 3.01 / 4.05, 2.14 | 3.02 / 4.00, 2.99 / 4.01, 2.06 | the zone fell behind, the run failed |
| NPC nukes: cast in 2160 s, landed | 237, 90% | 238, 89% | 246, 90% |

At 10x hit rates and mean damage are within noise of 1x. The lower swing rates (warrior 60 most) are probably the
tick jitter below: a timer restarts from the tick that saw it expire.

Regeneration and one player's casting, release build, the Rust server at 1x against 10x (not against C++):

| | 1x | 10x |
|---|---|---|
| hp per tick over 10 game minutes: standing warrior, the same buffed, sitting cleric, sitting shaman | 7, 37, 54, 60 | the same |
| mana per tick: sitting cleric, sitting shaman | 42, 36 | the same |
| game seconds between ticks, at most | 6.02 | 6.04 |
| 5 s cast, from the cast bar to its end | 5.02-5.03 | 5.00-5.05 |
| 10 s recast: a cast ending 8.5-8.7 s after the last one / 11.5-11.7 s after | refused / taken | the same |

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
