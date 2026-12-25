# eq-bot

A headless RoF2 client for testing EQEmu servers: the Rust ports in this repo, and the vanilla upstream
C++ servers for differential parity tests (see [DIFF.md](DIFF.md)). It is a test tool, not a port of any
upstream program. It has not been used against a real client.

It speaks the client side of the EQ stream (`eq-stream`'s `Connection` in client mode: session
request/response, CRC, sequencing, acks, resends, combined and fragmented packets, keepalive),
logs in through the loginserver, picks a world, creates or picks a character, follows world to the
zone, zones in to `OP_ClientReady`, keeps a model of what the server tells it, and acts (chat, move,
target, auto-attack, camp, zone change, and the actions below).

Besides the basics it can move and use inventory items, click doors and ground objects, loot corpses,
buy from and sell to merchants, cast spells, invite to and run groups and raids, use pet and guild
commands, accept tasks, combine tradeskill items and send GM commands. The `Bot` methods are in `src/bot.rs`.
The soak harness (below) runs many bots through the fight, loot, merchant, group, zone-change and relog loop
and counts real server outcomes; the zone's boot sweep, its oracles and the C++ differential harness are
separate (see the main README).

## API

```rust
use eq_bot::{Bot, Config, Event};
use std::time::Duration;

let mut cfg = Config::new("127.0.0.1:40000".parse()?);          // world's client UDP address
cfg.login_addr = Some("127.0.0.1:40001".parse()?);               // loginserver's RoF2 (SoD) port
let mut bot = Bot::connect(cfg).await?;

let chars = bot.login("user", "password").await?;                // loginserver + world, char select
// bot.create_character(&CharSpec { .. }).await?;                // optional
let mut events = bot.events();                                   // a stream of `Event`s
bot.enter_world(&chars[0].name).await?;                          // zone-in through OP_ClientReady

bot.say("hello");
events.wait_for(|e| matches!(e, Event::Chat(c) if c.text == "hello"), Duration::from_secs(5)).await?;
bot.move_to_and_wait(10.0, 20.0, 3.0, Duration::from_secs(10)).await?;   // 10 Hz position updates
bot.target_name("a decaying skeleton");
bot.auto_attack(true);
bot.camp(Duration::from_secs(30)).await?;                        // OP_Camp, then OP_Logout after 30 s
```

- `Bot::connect(cfg)` opens the loginserver session (or nothing when `login_addr` is `None`; then use
  `login_world(ls_id, key)` with a session key world already holds).
- `bot.model()` / `bot.with_model(|m| ..)`: the world model (`Model`): `me` (name, spawn id, zone,
  position, class/race/level), `spawns` (id to `Spawn`), `target`, `chat`, `zone_points`, `inventory`.
- `bot.wait_until(|m| ..)` polls the model (no race with the action that caused the change);
  `Events::wait_for(pred, timeout)` waits on events (subscribe with `bot.events()` before acting).
- Raw packets: `bot.send_raw(EmuOp, body)`; `Event::Other(op)` reports packets the model does not decode.
- Layer by layer: `net::Link` (the stream), `login::{login, play}`, `wire::*` (packet readers),
  `model::Model::apply` (pure: packet in, events out).

## eq-bot-run

```
eq-bot-run --login 127.0.0.1:25999 --world 127.0.0.1:29000 --user NAME --pass PW [--character NAME]
eq-bot-run --world HOST:PORT --ls-id 4242 --key SESSIONKEY            # no loginserver
          [--server-id N] [--zone-host IP] [--allow-host IP]... [--scenarios login,zone_in,...]
          [--timeout SECS] [--allow-live-ports]
```

Runs `login, zone_in, sees_spawns, sees_doors, click_door, pickup, say, move, target, find, camp` in order
(a failure skips the rest) and prints a JSON report: `{"server": "...", "ok": true, "scenarios": [{"name", "ok", "ms", "detail"}]}`. Exit code
0 all passed, 1 a scenario failed, 2 usage. Add a scenario in `src/scenario.rs`.

`tests/full_flow.rs` has a level 20 wizard cast a direct damage spell
at an NPC (the spell row, the memorized gem and mana are seeded in the scratch tables) and checks `OP_BeginCast` and the NPC's health. The C++
diff harness has no cast step: the characters it compares are created at run time on both stacks, with no spell seeded.

GM command scenarios (not in the default list): `gm_commands` on a GM account (`scenario::GM`: login, zone_in,
sees_spawns, gm_commands, camp) says `#gm`, `#level`, `#heal`, `#spawn`, `#npctypespawn`, `#summonitem`, `#kill` and others and checks
the server's text answers; `gm_refused` on a player account (`scenario::GM_REFUSED`) checks the refusals. The bot decodes `OP_SpecialMesg`
(`Event::Text`, `Model::texts`).

## Safety

- A bot only connects to the addresses in its `Config`: the loginserver, world, and the zone server
  world names, which must be on the world's host (or in `allowed_hosts`). A zone address on any other
  host is refused.
- `eq-bot-run` refuses the live server ports (5998 5999 6000 7778 9000 9001 9500 15900, 7000-7100)
  unless `--allow-live-ports` is given.
- The integration test starts its own servers on 127.0.0.1 with ephemeral ports and `zz_rustzone_eqbot<pid>_*`
  scratch tables (dropped afterwards, even on failure). It never points at a live server.

## Packets decoded

Server to client (RoF2 wire layouts, read from the encoders in `eq-rof2`): `OP_SendCharInfo`,
`OP_ZoneServerInfo`, `OP_PlayerProfile` (race/class/level/gender, zone, instance, position, name anchor),
`OP_ZoneEntry` / `OP_NewSpawn` (id, name, level, NPC flag, race, class, gender, HP percent, body type,
position, heading), `OP_DeleteSpawn`, `OP_ClientUpdate` (the EQ19/EQ12 bit-packed position),
`OP_HPUpdate`, `OP_MobHealth`, `OP_ChannelMessage`, `OP_SimpleMessage` / `OP_FormattedMessage` (string id),
`OP_NewZone` (short and long name), `OP_SendZonepoints`, `OP_RequestClientZoneChange`, `OP_ZoneChange`,
`OP_TargetCommand` / `OP_TargetMouse` / `OP_TargetReject`, `OP_CharInventory` (item count and the first
slot only). Login server: handshake, `OP_LoginAccepted` (DES), `OP_ServerListResponse`,
`OP_PlayEverquestResponse`. Every reader is bounds checked: a short packet is ignored, never a panic.

## Limits (v1)

- Movement is a straight line at a fixed speed (default 28 units/s); no pathing, no collision, no zone
  maps. The heading is `atan2(dx, dy)` scaled to 0..512, not the client's table.
- The position update animation and deltas are minimal (idle animation 0, velocity as deltas).
- Inventory: only the item count and first slot are decoded; item bodies are not. Moves are sent as raw slots.
- Zone changes: the packet flow (`OP_RequestClientZoneChange` -> `OP_ZoneChange` -> world with the
  zoning flag -> `OP_ZoneServerInfo` -> new zone-in) is exercised by the soak harness (neighbour zone and back).
- No mail. A two-bot player trade runs in `tests/full_flow.rs`.
- Only RoF2, only against a server that talks the login opcodes of `login_opcodes_sod.conf`.

## Tests

`cargo test -p eq-bot`: unit tests (stream: acks, out of order, loss and resend, fragments; wire readers;
model; login crypto and layouts; scenario skipping) and `tests/full_flow.rs`, which with
`EQEMU_SERVER_DIR` set starts rust-login (the real binary, scratch `login_*` tables through
`RUST_LOGIN_TABLE_PREFIX`), rust-world and rust-zone in-process, and runs a bot through login, character
creation, zone-in with NPC spawns, say, move, target and camp, then runs the scenario list.

`EQEMU_SERVER_DIR` is a folder with an `eqemu_config.json` whose `server.database` names a PEQ database. The variables the tests read are listed in the [main README](../../README.md#build-and-test).
Without it the tests that need a database skip themselves; with `EQEMU_REQUIRE_SERVER` set as well, a
test that would skip fails instead. With it set, a database that does not answer fails the test (it does not skip:
a dead local database must not look like a pass). The Acceptance workflow (`.github/workflows/acceptance.yml`) runs
all `eq-bot` test binaries sharded across four jobs (checked by `.github/check-bot-shards.sh`), two soak
runs, the crate database tests, the `diff_cpp` differential scenarios (with C++ built with Lua enabled)
and the `compare_cpp` load comparison against a MariaDB with the PEQ dump on Linux arm64 on every push. On
Linux, `crates/eq-bot/acceptance-db.sh` sets up the same database and server folder on your
own machine (it needs `mariadb-server` and `unzip`) and prints the command to run:

```
crates/eq-bot/acceptance-db.sh
EQEMU_SERVER_DIR=$PWD/target/acceptance/server EQEMU_REQUIRE_SERVER=1 \
  cargo test -p eq-bot --test full_flow --test coverage --no-fail-fast
```

### A faster clock

Made for runs that wait (spawns, lockouts, buffs, day and night). Fight figures need `--release`, a speed of 10 or
less and some slack on swing rates: see [ADR 0005](../../docs/adr/0005-test-clock.md). Add `--features fast` and set the speed and an anchor date:

```
EQ_CLOCK=10@$(date +%s) cargo test -p eq-bot --features fast --test full_flow -- --nocapture
```

The date written to the database runs ahead, so use a throwaway database. What must run at 1x is listed in
`eq_bot::time::REAL_TIME_ONLY`.

A fight scenario on real data wants a release build, 10x or less and one test at a time (`<file>` is the file in
`tests/`; the database is the one `acceptance-db.sh` sets up). The first release build takes about 9 minutes on 4 cores.

```
EQEMU_SERVER_DIR=$PWD/target/acceptance/server EQEMU_REQUIRE_SERVER=1 EQ_CLOCK=10@$(date +%s) \
  cargo test --release -p eq-bot --features fast --target-dir target/fast --test <file> <test name> \
  -- --nocapture --test-threads=1
```

## Soak harness

`src/soak.rs` and `tests/soak.rs` run N bots at once through a loop: zone in, walk, say, target, fight and
kill, loot, buy and sell, cast, group up in pairs, zone to a neighbour zone and back, camp and relog. Every
step checks a real server outcome counted from packets. The report lists latency per step, packet counts,
disconnects, zone main-loop timing and memory, and `scripts/soak_scan.py` scans the server log for errors
and panics. The tests are ignored by default and need `EQEMU_SERVER_DIR`:

```
cargo test -p eq-bot --test soak -- --ignored test_soak_5_bots_2_min --nocapture
```

## C++ differential harness

`tests/diff_cpp.rs` runs scripted scenarios (`basic`, `merchant`, `inventory`, `group`, `trade`, `quest`,
`spells`, `kill`) against the vanilla upstream C++ world, zone and loginserver and against the Rust
servers, and diffs the packets and database rows. It runs automatically in the Acceptance workflow's
`diff-cpp` job; locally it needs `EQEMU_SERVER_DIR` (database credentials, read only), `EQBOT_CPP_BIN` and
`EQBOT_CPP_SRC`, and skips without them. How to build the C++ side, the masks and the results are in
[DIFF.md](DIFF.md).

## C++ and Rust under the same load

`tests/compare_cpp.rs` runs the soak's bot loop against the C++ servers and then the Rust servers, each as
programs on its own scratch database, and writes one report: step latencies, failures, memory, CPU time and
crashed processes side by side. How to run it and read the report is in [COMPARE.md](COMPARE.md).
