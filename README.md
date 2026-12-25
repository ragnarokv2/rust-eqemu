# rust-eqemu

A port of the [EQEmu](https://github.com/EQEmu/EQEmu) server to Rust, one program at a time. Each
Rust binary is a drop-in for one C++ exe: same ports, same database, same config files, so it can run
next to the C++ programs that are not ported yet.

Rust only, no C++ needed: `rust-server` runs the whole server (world, every zone, chat, QueryServ and
the loginserver) in one process (see
["One process for world and zones"](#one-process-for-world-and-zones-rust-server) below).

What is ported, what is not, and every known limit and difference from the C++ is in
[PORTING_STATUS.md](PORTING_STATUS.md). Start there before picking something to work on.

[Documentation](https://ragnarokv2.github.io/rust-eqemu/)

## Contents

- [Status](#status)
- [Build and test](#build-and-test)
- [Run in place of the C++ programs](#run-in-place-of-the-c-programs)
- [One process for world and zones (`rust-server`)](#one-process-for-world-and-zones-rust-server)
- [Metrics](#metrics)
- [Event feed](#event-feed)
- [Bazaar pages](#bazaar-pages)
- [Hot reload](#hot-reload)
- [Extension model for forks](#extension-model-for-forks)
- [Contributing](#contributing)
- [What was deduplicated](#what-was-deduplicated)
- [What stayed separate, and why](#what-stayed-separate-and-why)
- [Differences found between the copies](#differences-found-between-the-copies)
- [Dependencies](#dependencies)
- [Tests per crate](#tests-per-crate)
- [Lines of code (non-blank, test code excluded)](#lines-of-code-non-blank-test-code-excluded)

## Status

| C++ program | Rust | State |
|---|---|---|
| `loginserver.exe` | `crates/loginserver` (`rust-login`) | Ported; live-tested with a RoF2 client |
| `ucs.exe` | `crates/ucs` (`rust-ucs`) | Ported; live-tested (chat channels) |
| `queryserv.exe` | `crates/queryserv` (`rust-queryserv`) | Ported; live-tested (player event rows) |
| `eqlaunch.exe` | `crates/tools` (`eqlaunch`) | Ported; live-tested (starts the zones) |
| `shared_memory.exe` | `crates/tools` (`shared_memory`) | Ported; items and spells files byte-identical to upstream's `shared_memory.exe` on the same database |
| `common/repositories` | `crates/eq-db-repos` + generator `crates/eqdb-gen` | 249 tables generated from the upstream 1d9cb5c base repository headers |
| `common/patches/rof2.cpp` | `crates/eq-rof2` | Ported (113 encoders, 70 decoders); matches the C++ oracle vectors; live-tested (every real-client session goes through it) |
| `world.exe` | `crates/world` (`rust-world`) | Ported: servertalk hub, loginserver link, RoF2 character select/create/delete/enter world, guilds, who, shared tasks and the LDoN adventure manager; live-tested 2026-11-29 (RoF2 client logged in through rust-login + rust-world, created and deleted a character, entered a C++ zone and rust-zone). Also ported: the world CLI, the telnet console, the server event scheduler, the dynamic zone process and the player event logs; not ported: the EQW web interface |
| `zone.exe` | `crates/zone` (`rust-zone`) | A large part of the zone is ported; see "What the zone does" below and the zone sections of PORTING_STATUS.md. Live-tested with a real RoF2 client on 2026-11-29 (core, NPCs, inventory, character delete), 2026-11-30 (combat, loot, merchant selling, the AA window, GM commands, a Lua quest hail, zoning, camp and relog persistence), and 2026-12-03 (trades, duels, charm, healer NPCs, key ring, auras, bind/gate, tasks, raids, instances, NPC emotes, hunger, blocked spells); the failures found in earlier rounds are fixed. A boot sweep starts every zone of the test database (490 of 490). The rest is tested with the eq-bot fake client and C++ oracles only |
| (no upstream program) | `crates/server` (`rust-server`) | The whole server in one process: world, zone threads started on demand (linked to world in memory, sharing their content and one save queue), and the loginserver, ucs and queryserv as threads. Tested with real world and zone code on local ports and run against a MariaDB with an empty schema; not tested with a real client yet. See its README |
| zone geometry (`map.cpp`, `water_map*`, `pathfinder_*`, `position.cpp`) | `crates/eq-map` | Ported from upstream 1d9cb5c; bit-identical to a C++ oracle on 33 zones (~101k vectors) |
| zone game formulas (combat, spells, experience, faction, stats) | `crates/eq-formulas` | Combat, spell, experience, faction and stat formulas behind the `Formulas` trait; exact on C++ oracle cases; the zone computes through it |
| `common/database/database_update`, `database_dump_service` | `crates/eq-db-update` | Ported: the 298 + 1 database update entries (written from upstream's manifests by `eqdb-gen --update-manifest`), the code that checks and applies them, and the `mysqldump` backup before they run; world runs it at boot and as `rust-world database:updates`, zone does not boot while updates are pending. No bot manifest |
| `common/eqemu_logsys` | `crates/eq-log` | Ported: categories, levels per console/file/gmsay/discord, `logs/` files, reload; used by every program. Zone and world register gmsay and Discord log handlers (`log_relay.rs`), and player event webhooks are ported in UCS |
| Lua quest engine (`lua_parser*`, `lua_*` bindings) | `crates/eq-quest-lua` | Lua only (mlua with vendored LuaJIT); used by the zone. The bound API covers every name a large server quest set calls; current inventory counts are in `docs/ledger/lua-api.tsv` (see its README) |
| developer tools (`utils/`, `client_files/`) | `crates/eq-devtools` (`eq-devtools`) | One subcommand per tool: `conf-to-oplist`, `oplist-to-conf` (`utils/scripts/opcode_scripts`), `struct-fields`, `export-spells`, `import-spells`, `parse-crashes`, `import-showeq`, `import-13th-floor` (`utils/scripts`), `xmltojson` (`utils/xmltojson`), `combat-sim` (`utils/combat-sim`), plus `export-client-files` (`client_files/export`) and `import-client-files` (`client_files/import`). Tested against what the original Perl, sed, Go and JavaScript programs wrote for the same files, and on a real database. Two more `utils/` tools live elsewhere: the repository generator (`crates/eqdb-gen`) and the quest example `SpawnManipulation` (`crates/eq-quest-lua/quest-examples`). Remaining in-scope tools are tracked in `docs/ledger/dev-tools.tsv` |
| (test tooling, no upstream program) | `crates/eq-bot` (`eq-bot-run`) | Headless RoF2 bot SDK, scenario runner, C++ differential harness and multi-bot soak harness for testing the servers; see its README |
| (test tooling, no upstream program) | `crates/eq-ledger` (`eq-ledger`) | The replacement ledger: one row per upstream unit (opcodes, GM commands, quest events, the Lua API, spell effect ids, rules, functions, tables, database updates, developer tools) and whether the Rust source has it. `eq-ledger write` writes `docs/ledger/`; `eq-ledger check` runs in CI and fails when the committed ledger is stale or a count of missing units got worse; see `docs/ledger/README.md` |

### What the zone does

Ported from upstream 1d9cb5c (details and limits per subsystem in PORTING_STATUS.md): zone boot, zone-in,
movement, camp, zoning and chat; items and inventory (augments and crystals, bandolier and potion belt,
item clicks and recast timers, titles, surnames, splitting coin, alternate currency, the key ring, duels);
NPC spawning, respawn, movement on the navmesh and AI (aggro, hate, flee, faction, assist); melee, special
attacks and the player skills (feign death, disarm, mend, evade, lay on hands, pick pocket, sense and
track, shielding, translocate, sacrifice and the rest), experience and skill-ups, weapon, spell and AA
procs; spells, buffs, bard songs, NPC spellcasting and pets, with spell effects, focus effects, damage
shields, criticals, runes and blocked buffs; NPC loot tables, global loot and corpses, player death,
corpses, rez and consent; HP, mana, endurance and levels; NPC merchants, guildmaster training, fishing,
foraging and mounts; alternate advancement (purchases, activation with hotkeys and timers, and the leadership AAs); groups,
raids, group roles and XTargets; guilds, guild tribute and personal tribute; the bazaar (trader mode and
the search window), barter, parcels, LFG and LFP; doors, objects, ground spawns and traps; tradeskills, evolving items; tasks and shared tasks
(with world); instances, dynamic zones and expeditions; LDoN chests and adventures (with world);
cross-zone and world-wide quest packets; GM commands (the dispatcher, the `#set`, `#show` and `#find`
families, item, money, spawn, waypoint and NPC editing commands), the GM client opcodes and petitions; the
NPC give window and player to player trades; PvP and duels; auras and traps; the cheat manager; item discovery; player event logs, Discord webhooks, the telnet console and the server event scheduler; zone sharding; and a Lua quest engine with the Lua API the common scripts use (every
name a large server quest set calls, see its README). Saves go through a write-behind queue and the zone loop runs
on its own thread.

### What is not ported yet

- **Zone:** the eight mercenary client opcodes and the runtime GitHub SQL downloads of `#gearup`, `#door` and
  `#object` (kept out on purpose). Every in-scope server inventory in the replacement ledger
  (`docs/ledger/README.md` and the [Status pages](https://ragnarokv2.github.io/rust-eqemu/status/index.html))
  is at zero missing — client opcodes, server opcodes, GM commands, quest events, Lua API, spell effect ids,
  server rules, upstream functions, database tables and database updates (only `dev-tools.tsv` still has
  missing tools). The ledger counts names and handlers, not full behavioural parity.
- **Bots and mercenaries:** not ported at all (out of scope).
- **Quests:** Lua only. Perl quests are not supported and are not planned.
- **Other:** the EQW web interface, other client versions (RoF2 only; the loginserver
  still accepts Titanium and Larion logins), macOS. Linux is built and tested by CI (`.github/workflows/ci.yml`
  and `.github/workflows/acceptance.yml` on Linux arm64) and has a `Dockerfile`, but it is developed mainly on
  Windows x64 and not yet run against a live client on Linux.
- Live-tested with a real client on 2026-12-03: player to player trades (complete, cancel by either side), duels, charm and temporary pets,
  an NPC healer pair, the key ring, an aura cast, bind and gate arrivals (also a point without floor), mail, a task, a raid, an instance,
  NPC emotes, the hunger decay, a non-GM death (the corpse stays in the zone), blocked spells, and the windows of a world forge, the tribute master,
  the LDoN recruiter and a parcel merchant (the combine, tribute and parcel steps themselves could not be driven). Not live-tested yet: shared tasks and expeditions, doors,
  a resurrection, the bazaar, barter, sending and retrieving a parcel, PvP flags, the LDoN adventure itself, evolving items (the Evolution tab is built by the client) and the player skills. They have fake-client tests and, where a C++ oracle exists, oracle tests.

Shared libraries: `crates/eq-stream` (the EQ reliable-UDP client protocol), `crates/eq-servertalk`
(the TCP link between the server programs), `crates/eq-rof2` (RoF2 packet translation), `crates/eq-db-repos`
(the database tables), `crates/eq-db-update` (schema updates), `crates/eq-formulas` (game formulas),
`crates/eq-log` (the log system), `crates/eq-map` (zone geometry), `crates/eq-metrics` (Prometheus metrics)
and `crates/eq-events` (the HTTP event feed).

## Build and test

Needs the Rust version that `rust-toolchain.toml` pins (install [rustup](https://rustup.rs); it fetches that version). The code
is developed on Windows x64 with the MSVC toolchain and builds on Linux too (a C compiler and make for the
vendored LuaJIT); `eqlaunch` and `shared_memory` have both Windows and Unix paths, and `rust-server` was
developed and run on Linux. CI (`.github/workflows/ci.yml`) runs on Ubuntu 24.04 arm64, and
`.github/workflows/acceptance.yml` runs the sharded bot scenarios, database tests, C++/Rust differential
tests (`diff_cpp`) and C++/Rust load comparison (`compare_cpp`) against a PEQ MariaDB there too.

The Lua quest engine (`crates/eq-quest-lua`, used by the zone) builds a vendored LuaJIT with MSVC's
`msvcbuild.bat`, so the Visual Studio C++ build tools must be installed, and the build must run in a shell
where they are found (an "x64 Native Tools" prompt, or after `vcvars64.bat`). If the LuaJIT step fails with
`'minilua' is not recognized`, the environment variable `NoDefaultCurrentDirectoryInExePath` is set: unset
it for the cargo command. Linking the test binaries prints a harmless LNK4098 (LIBCMT) warning.

```
cargo build --release --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo run -p eq-ledger -- check
```

The tests need no server: the ones that do are skipped (they print why). To run them too, point them at
an EQEmu server folder with a reachable MariaDB:

| Variable | What it is | Used by |
|---|---|---|
| `EQEMU_SERVER_DIR` | the server folder (`eqemu_config.json`, `login.json`, `shared/`, `maps/`) | database tests, the shared_memory comparison, `eqdb-gen`, the `eq-map` oracle and real-file fuzz tests |
| `EQEMU_REQUIRE_SERVER` | set to `1` to fail instead of skipping when `EQEMU_SERVER_DIR` is missing | `eq-bot` and Acceptance CI |
| `EQEMU_CPP_DIR` | an upstream EQEmu source tree (1d9cb5c) | the `eq-db-repos` header comparison |
| `EQEMU_UPSTREAM_SHARED_MEMORY` | `shared_memory.exe` built from upstream 1d9cb5c | the shared_memory comparison (skipped when the exe is missing) |
| `EQBOT_CPP_BIN` | the folder with upstream 1d9cb5c `world.exe`, `zone.exe`, `loginserver.exe` and `shared_memory.exe` | the eq-bot C++ differential harness (`cargo test -p eq-bot --test diff_cpp`; skipped without it and `EQEMU_SERVER_DIR`) |
| `EQBOT_CPP_SRC` | the upstream source tree (its `utils/patches` is read) | the same harness |
| `EQBOT_DIFF_OUT`, `EQBOT_DIFF_DUMP` | where the harness writes its report, and a folder for the first differing packet of every opcode | the same harness (optional) |

The eq-bot tests (`cargo test -p eq-bot`) run bots against rust-login, rust-world and rust-zone started in
the test process on loopback ports, with scratch tables. The unit tests need nothing; `tests/full_flow.rs`
needs `EQEMU_SERVER_DIR`. The multi-bot soak tests are ignored by default and need it too (see
[crates/eq-bot/README.md](crates/eq-bot/README.md) and [crates/eq-bot/DIFF.md](crates/eq-bot/DIFF.md)).

Database tests never write to real tables: they create `zz_*` copies with `CREATE TABLE ... LIKE`, use
them, and drop them, even when the test fails. No test binds a port a running server uses.

Every program has an optional bind address, default all interfaces as in the C++: `general.bind_address`
(loginserver), `server.world.bind_address`, `server.zones.bind_address`, `server.ucs.bind_address` and
`server.queryserver.bind_address` in the config file. Set it to `127.0.0.1` to keep a program (and the
Windows Firewall prompt) off the network; the tests do.

One client address may hold 1024 sessions of the loginserver or of world at once
(`general.max_sessions_per_address`, `server.world.max_sessions_per_address`): raise it where a proxy gives
every player the same address.

`rust-zone` (and the shared save queue in `rust-server`) also accepts optional Rust-only database pool
tuning keys under `server.database`: `pool_min` (default 10), `pool_max` (default 100) and
`pool_idle_seconds` (default 120).

## Run in place of the C++ programs

Stop the C++ program first: the Rust one binds the same ports. Run from the server folder, like the C++:

| C++ | Rust |
|---|---|
| `loginserver.exe` | `rust-login.exe [server folder]` |
| `ucs.exe` | `rust-ucs.exe [--config eqemu_config.json] [--opcodes mail_opcodes.conf]` |
| `queryserv.exe` | `rust-queryserv.exe [server folder]` |
| `world.exe` | `rust-world.exe [server folder]` |
| `eqlaunch.exe <name>` | `eqlaunch.exe <launcher name>` |
| `zone.exe [zone[:port] [launcher [instance]]]` | `rust-zone.exe [zone[:port] [launcher [instance]]]` (`dynamic_<x>` or nothing = sleep until world boots one) |
| `shared_memory.exe` | `shared_memory.exe [items] [spells] [-hotfix=<name>] [--shared-dir=<path>]` |

The binaries are in `target/release/`. Each crate's README has the details.

## One process for world and zones (`rust-server`)

Not in the C++: `rust-server [server folder]` is the whole server in one program: world, the launcher,
all the zones, the chat server, QueryServ and (when the folder has a `login.json`) the loginserver. Run it
in place of the separate programs. Same config files, same ports.

- Each zone runs on its own thread with its own tick, so zones do not slow each other down. World boots
  a zone in a sleeping thread; the host keeps `spare_zones` of them ready and starts more as they are used,
  up to `max_zones`. An empty zone that shuts down frees its thread.
- Zones talk to world over in-memory channels instead of TCP.
- The spells, rules, zone table, combat and AA tables are read from the database once, not once per zone,
  and the large ones (spells, combat, AA) are one copy in memory; items are pooled. A zone that starts
  after a database edit reads the changed tables again.
- One save queue for all zones, owned by the host: the saves a zone queued are written even when that
  zone crashes.
- A character that changes zones is handed over: the zone it arrives in waits until the zone it left has
  queued and written its last save, then reads it. (The data still goes through the database.)
- A Rust panic in one zone ends that zone only: the host logs it and starts a replacement. A crash that
  is not a panic (inside LuaJIT, out of memory) takes every zone down, which is the price of one process.
- The loginserver, chat server and QueryServ run as threads and are started again when they end.

```json
{ "server": { "host": { "spare_zones": 2, "max_zones": 40, "static_zones": ["poknowledge"],
                        "login": true, "ucs": true, "queryserv": true } } }
```

All keys are optional; set `login`, `ucs` or `queryserv` to `false` for a program you run on its own.
Details, limits and what is tested: [crates/server/README.md](crates/server/README.md).

## Metrics

Not in the C++: a Prometheus page for the running servers, and `#perf` in game for a GM. It is **off by
default**: with no port configured nothing listens, nothing is timed and nothing extra is sent. It is set in
the server config file, not as a rule (the rule table mirrors upstream's):

```json
{ "server": { "metrics": { "port": 9100 } } }
```

| Program | Page |
|---|---|
| `rust-world` | `http://127.0.0.1:9100/metrics` (the port itself) |
| `rust-zone` | `http://127.0.0.1:<port + 1 + (the zone's UDP port - server.zones.ports.low)>/metrics`, so the first zone world boots is on 9101, the next on 9102 |

Pages are bound to 127.0.0.1 only and have no authentication; put a reverse proxy in front if they must
leave the machine. A port that cannot be bound is logged as a warning and the server runs on without metrics.

Series (histograms use buckets of 100 us, 500 us, 1 ms, 5 ms, 10 ms, 32 ms, 100 ms and 1 s):

- zone tick: `zone_tick_seconds{kind="wall"|"cpu"}`, `zone_tick_lag_seconds`, `zone_phase_seconds{phase}`
- zone health: `zone_tick_worst_microseconds{zone,instance}` (longest tick of the last 60 seconds, only while a
  zone is booted), and `host_zone_panics_total`, `host_zone_restarts_total` (`rust-server`'s counts, restarts being static zones started again; the same on
  every zone's page; 0 for a `rust-zone` process)
- zone state: `zone_clients`, `zone_npcs`, `zone_corpses`, `zone_entity_ids_used`, `zone_groups`, `zone_raids`,
  `zone_world_link_up`, `zone_queryserv_link_up`, `zone_db_queue`, `zone_db_write_seconds`
- saves, with `scope="zone"` (queued by this zone) and `scope="all"` (its whole queue): `zone_db_jobs_waiting`,
  `zone_db_oldest_waiting_milliseconds`, `zone_db_characters_unsaved` (their last save failed),
  `zone_db_writes_total` (`rate()` of it is writes per second), `zone_db_writes_failed_total`,
  `zone_db_write_retries_total`; write times `zone_db_write_seconds` (zone) and `zone_db_write_all_seconds`. The log
  warns once when the oldest waiting save is over 30 s old ("Saves are falling behind") and once when it has
  caught up
- packets: `zone_opcodes_in_total{op}`, `zone_opcodes_out_total{op}`, `zone_opcodes_unhandled_total{op}`,
  `zone_opcode_seconds{op}` (handler time)
- Lua: `zone_lua_script_seconds{script}`, `zone_lua_event_seconds{event}`, `zone_lua_errors_total{script}`
- world: `world_players_online`, `world_zones_up`, `world_zones_booting`, `world_login_link_up`,
  `world_character_logins_total` (use `rate(...[1m])` for logins per minute)

`#perf` (status 100, only with metrics on; it is not in `command_settings` otherwise) prints the last
minute of tick times (p50, p95, p99, max), clients, NPCs, the database queue and the five slowest opcodes and Lua
scripts since boot. A sample scrape config:

```yaml
scrape_configs:
  - job_name: rust-eqemu
    static_configs:
      - targets: ['127.0.0.1:9100', '127.0.0.1:9101', '127.0.0.1:9102']
```

The code is `crates/eq-metrics` (atomics and fixed buckets; the page uses axum, already a dependency of the
loginserver). `SOAK_METRICS=1` runs the eq-bot soak with the zones' metrics on.

## Event feed

Not in the C++, and nothing in the game changes with it: world can publish every player event it receives
from the zones (the same events upstream writes to `player_event_logs`) as a live feed over HTTP, so that a
tool outside the server can react while it happens. It is **off by default**; with no port configured nothing
listens. It is set in the server config file (the same port serves the [bazaar pages](#bazaar-pages)):

```json
{ "server": { "api": { "port": 9200 } } }
```

| Route | Answer |
|---|---|
| `GET /events` | server-sent events: one `id:` (the event's number) and one `data:` (a JSON object) per event, as they happen |
| `GET /events/recent` | a JSON array of the events world still holds, oldest first (`limit=` keeps the newest N, 100 without it) |
| `GET /events/info` | `{"stream", "next_seq", "held", "capacity", "listeners"}` |

Filters, on `/events` and `/events/recent`: `type=` (names or numbers, comma separated: `type=LOOT_ITEM,31`),
`character=` and `zone=` (short name), without regard to case. `since=N` on `/events` first sends the held
events after number N; a reader that reconnects with the `Last-Event-ID` header (a browser's `EventSource`
does) gets what it missed the same way. World holds the last 10,000 events in memory; numbers start at 1
when world starts, and `stream` (world's start time) tells a reader that they started again.

One event:

```json
{"seq":7,"time":1796350489,"type":"LOOT_ITEM","type_id":14,"type_name":"Loot Item","account_id":3,
 "account":"someaccount","character_id":12,"character":"Soandso","guild_id":0,"guild":"","zone_id":45,
 "zone":"qcat","zone_name":"The Qeynos Aqueduct System","instance_id":0,"x":-371.0,"y":329.0,"z":-38.2,
 "heading":0.0,"data":{"item_id":1001,"item_name":"Cloth Cap","charges":1,"npc_id":45001,"corpse_name":"a_rat"}}
```

`data` is the body the zone made for that type, the one upstream stores in `player_event_logs.event_data`.
`type` is `type_name` in capitals with `_` between the words.

```sh
curl -N 'http://127.0.0.1:9200/events?type=LOOT_ITEM,DEATH'
```

Three limits:

- Only event types that are switched on reach the feed, as with the log: of the 58 types, 16 start off
  (among them `Say` 29, `Skill Up` 23 and `Killed NPC` 44; `Killed Named NPC` 45 and `Killed Raid NPC` 46
  start on). The switch is `event_enabled` in `player_event_log_settings`.
- With the rule `Logging:PlayerEventsQSProcess` on (off by default) the zones send their events to queryserv
  and not to world, and the feed stays empty.
- The feed is bound to 127.0.0.1 only and has no authentication: it carries account names and, when `Say`
  is on, what players say. A tool on another machine needs a reverse proxy that adds the access control.

The code is `crates/eq-events` (a ring of the last events and a broadcast channel; axum, as the metrics
page) and `World::player_event` in `crates/world/src/player_events.rs`.

## Bazaar pages

Not in the C++, and read-only: what the traders have listed, what the buyers want and what was sold, as JSON,
on the same port as the event feed (`server.api.port`, bound to 127.0.0.1 only). Every route is a `SELECT` on
tables the game already keeps; nothing is written and the game is the same with the pages on or off. Prices
are in copper, as the tables hold them (1 platinum = 1000).

| Route | Answer |
|---|---|
| `GET /bazaar/listings` | `{"total", "listings": [...]}`: one entry per item a trader has up for sale, cheapest first |
| `GET /bazaar/items` | `{"items": [...]}`: the listings by item (`listings`, `sellers`, `low`, `high`), by name |
| `GET /bazaar/items/{id}` | one item: its `listings`, its `buy_lines`, `sold` (what it sold for) and its last 20 `recent_sales` |
| `GET /bazaar/buylines` | `{"total", "buy_lines": [...]}`: the buy lines of the buyers, the best offer first, with what a buyer gives besides coin (`trade_items`) |
| `GET /bazaar/sales` | `{"days", "scanned", "sales": [...]}`: the sales the server logged, newest first |

Filters: `item=` (part of the name), `item_id=`, `seller=`, `buyer=`, `min_price=`, `max_price=`; on the
sales also `character=` (buyer or seller) and `days=` (7 without it). `limit=` (100 without it, 1,000 at
most) and `offset=` page through; `sort=` is `price`, `-price`, `newest` or `name` on the listings,
`price`, `-price` or `listings` on the items, `price` or `name` on the buy lines.

```sh
curl 'http://127.0.0.1:9200/bazaar/listings?item=dagger&max_price=5000'
```

```json
{"total":1,"listings":[{"id":1,"item_id":9001,"item_name":"Rusty Dagger","icon":592,"charges":1,
 "price":4000,"seller_id":12,"seller":"Soandso","zone_id":151,"instance_id":0,"augments":[],
 "listed":1796350489,"busy":false}]}
```

`sold` of `/bazaar/items/{id}` is `{"days", "sales", "quantity", "low", "high", "average", "last_price",
"last_time"}`; `average` is the coin paid by the number sold. A sale is `{"time", "kind", "item_id",
"item_name", "quantity", "price", "total", "buyer", "seller", "zone_id"}` with `kind` `trader` (bought from
a trader) or `barter` (sold to a buyer).

Three limits of the sales:

- They are read from `player_event_logs` (player events 38 `Trader Purchase` and 53 `Barter Transaction`,
  both on by default), so they go back as far as that table does: `retention_days` of the two types in
  `player_event_log_settings`, 7 days by default.
- A sale shows after world has written its batch of events (rule
  `Logging:BatchPlayerEventProcessIntervalSeconds`); for the moment it happens, read `/events`.
- One request reads the newest 20,000 rows of the two types in its span of days (`scanned` says how many it
  read).

The code is `crates/world/src/bazaar_api.rs`.

## Hot reload

Not in the C++. Nothing reloads unless asked. For a GM or a modder: `#reload quests` loads the quest scripts again in the
running zone (Lua timers survive, nobody is disconnected), `#reload quests reset` also drops the timers,
`#reload quests hard` is the C++ behaviour (script thread rebuilt), and `global` after any of them asks world to do it in
every zone. For a server owner: [docs/modding.md](docs/modding.md). Setting `server.zones.quest_watch` to `true` in `eqemu_config.json` makes a zone reload a quest script
as soon as its file changes. `#reload rules|spells|items|npctypes` swap that content live (also with `global`), `#reload status` says what is running. What reloads and what still needs a restart: see "Hot reload" in
[PORTING_STATUS.md](PORTING_STATUS.md).

## Extension model for forks

The public crates are vanilla upstream EQEmu 1d9cb5c and contain no fork behaviour. A fork keeps its own
behaviour in its own crates and plugs it in through these extension points; every default is the upstream
behaviour, so nothing changes until a fork overrides it. See [docs/forking.md](docs/forking.md) for the full
guide, rule table setup, testing workflow, and a worked example.

- **`WorldHooks`** (`crates/world/src/hooks.rs`): trait object held as `World::hooks`. Methods (async ones
  return a boxed future) are called at the points where world decides character select, creation, entering
  the world and the who list, so a fork can change those rules without editing world. A fork builds
  `rust_world::Hooks { world, rules }` (its hooks plus its rule table) and calls `rust_world::run(dir, hooks)`;
  `Hooks::vanilla()` is what the public `main.rs` passes.
- **zone `Hooks { zone, npc, rules, formulas }`** (`crates/zone/src/lib.rs`): `ZoneHooks` (`src/hooks.rs`) covers
  client packets, character lifecycle, AA masks/timers/activation, extra and ranged skills, kill experience,
  weapon procs, group/loot/transfer checks, client death, tradeskill component supply, `lua_extension` /
  `quest_custom_action` and `world_message` (see [docs/forking.md](docs/forking.md) for the full method table).
  `NpcHooks` (`src/npc_hooks.rs`) covers spawn data (`content_version`, `spawn2_row`, `before_populate`,
  `after_populate`, `npc_type`, `loot_item`, `loot_item_candidates`, `extra_spell_lists`), and `rules` is
  the zone rule table. A fork calls `rust_zone::run(args, cfg_path, hooks)` (or passes both world and zone
  hooks to `rust_server::run(dir, rust_server::Hooks { world, zone })`); `Hooks::vanilla()` is the default.
  Item loading and swapping has a separate `ItemHooks` (`src/item_data.rs`) registered once with
  `item_data::register_hooks`.
  **`formulas`** is an `Arc<eq_formulas::DynFormulas>` (a `dyn Formulas<M = Mob, R = Rules>`): every number the
  zone computes for a mob or a client goes through it (`Rules::f()`): max HP / mana / endurance, the seven
  stats and their caps, AC and ATK, haste, to-hit, defense, mitigation and the damage table, experience and AA
  experience, faction, spell effect values, durations, costs and resists. A fork implements `Formulas` for its
  own type, overrides only the methods it changes (the rest is `Vanilla`) and passes
  `Hooks { formulas: Arc::new(MyFormulas), ..Hooks::vanilla() }`. Besides the upstream formulas it has
  extension points that are the identity by default: `adjust_item_bonuses`, `adjust_aa_bonuses`,
  `adjust_spell_bonuses` (the sums of the item, AA and buff bonuses, before the stats and the maximums are
  computed), `adjust_hp_regen` / `adjust_mana_regen` / `adjust_end_regen` (the regen after the rule
  multiplier), `skill_cap` (after the `skill_caps` lookup) and `base_data_for`. The formulas see the `Mob` snapshot (its
  `char_id` identifies a client, so a fork keeps per-character state in its own hooks, keyed by it).
- **`Formulas`** (`crates/eq-formulas/src/formulas.rs`): the zone formulas as a trait with the upstream
  bodies as default methods. Composed formulas call each other through the trait, so overriding one method
  also changes every formula built on it. Implement the trait on a type and override what differs.
- **`SharedLayout`** (`crates/tools/src/shared_memory.rs`): the item and spell struct layout and load-time
  behaviour of `shared_memory`. The tool is generic over it; the default is the upstream layout. A fork with
  a different layout implements the trait (field fill, per-row and whole-set post-processing, extra rules)
  and builds its own `shared_memory` binary on the library.
- **`eq_rof2::Extension`** (`crates/eq-rof2`, see its README): extra opcodes, encoders and decoders,
  `item_fixup`, `say_link_body_size`, `saylink_item_id` and `placeable`, registered with `eq_rof2::register`
  before first use. `Context::extra_aa` carries the AA entries a fork's profile holds past the stock array.
- **`eq_db_repos::conn::set_connection_charset`** (`crates/eq-db-repos/src/conn.rs`): the charset of every
  database connection, default upstream's `utf8mb4`. Call it before opening any pool.
- **`eq_log` handlers** (`crates/eq-log`): `set_gmsay_handler`, `set_discord_handler` and `set_console_handler`
  on the log system, for a program that wants log lines in GM chat or elsewhere.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Licence: GPL-3.0-or-later, the same as EQEmu, since this is a
port of its code ([LICENSE.md](LICENSE.md)).

## What was deduplicated

**eq-stream.** `rust-ucs/src/proto.rs` was a copy of `rust-login/src/proto.rs` (same sha256 as the
committed loginserver file). There is now one copy. The ucs changes are fields of `eq_stream::Opts`:

| option | loginserver (`Opts::default()`) | ucs |
|---|---|---|
| `resend_delay_ms`, `_factor`, `_min`, `_max` | 30, 1.25, 150, 5000 (C++ defaults) | `Network:ResendDelayBaseMS/Factor/MinMS/MaxMS` rules |
| `stale_connection_ms` | 60000 | 600000 (as `Clientlist::Clientlist`) |
| `max_fragment_total` | 1 MiB | 64 KiB |

**eq-servertalk.** These pieces existed in two to four copies:
- `FrameReader`, `frame`, `message`, `parse_message`: in loginserver, ucs, queryserv and tools.
- `server_hello` and `parse_handshake`: in loginserver and queryserv.
- the handshake builder: in ucs, queryserv (`client_handshake`) and tools.
- the socket writer task (channel to `write_all`): in loginserver and queryserv.

There is one copy of each now. One small helper is new: `check_handshake(payload, credentials)`. It is
the parse-and-compare step that loginserver and queryserv both did, and it returns
Accepted(ident) / Malformed / BadCredentials. Each caller still decides what to do with the result.

## What stayed separate, and why

- **The servertalk connection loops.** There are three client loops and two server loops, and they
  behave differently. One shared loop would change at least one program, so each program keeps its own:
  - The ucs world link only receives. It writes the handshake straight to the socket and reconnects at
    once if that write fails. It logs connect errors with the error text, once per outage, and it logs
    oversized frames and messages it cannot parse.
  - The queryserv world link has a writer task and sends WorldUp/WorldDown to the main loop, which
    sends LFGuild replies through it. It logs a connect failure once per outage without the error text,
    and it drops bad frames silently.
  - The eqlaunch link is part of a single-threaded `select!` loop, next to the 32 ms zone tick. It logs
    every failed connect (every 100 ms) and sets TCP_NODELAY. On connect, and again on every server
    hello, it sends the handshake, LauncherConnectInfo and every zone status. It does not connect at all
    when the world port is 0.
  - Server side, the loginserver handles TCP inside its synchronous event loop. It accepts a handshake
    at any time, requires empty credentials and routes only "World". The queryserv zone server is one
    async task per connection. It takes only the first handshake, requires the world key, routes only
    "Zone", and logs malformed and bad-credential handshakes differently.
- **Keepalive.** None of the four sends servertalk keepalives (world sends `ServerOP_KeepAlive`, and ucs
  and eqlaunch ignore it), so there is nothing to share.
- **eq-config: not created.** The four config readers are similar, but they do not behave the same way:
  - loginserver reads `login.json` by section and key, with typed int/bool/str getters.
  - ucs walks a path. A non-string value comes back as its JSON text (objects too), null gives the
    default, and ports go through `Strings::ToInt`.
  - queryserv reads one key at a time. Strings, numbers and bools become text, anything else gives the
    default, and ports go through Rust `parse` (junk gives 0).
  - tools walks a path with the queryserv value rule, and ports go through `Strings::ToUnsignedInt`.

  The two opcode-file parsers also accept different lines. The loginserver's takes `#` comments, hex or
  decimal values and any key. The ucs one requires the `OP_` prefix and reads only the leading hex
  digits. A shared reader would change what some config or opcode lines parse to.
- **eq-db: not created.** Each crate's connection setup is a five-call `OptsBuilder` chain, and the
  chains differ:
  - loginserver and queryserv set `wait_timeout(None)`.
  - ucs does not.
  - shared_memory sets `SET NAMES utf8mb4` (the charset of upstream's libmariadb) in `setup` and uses one `Conn` instead of a `Pool`.

  The others send no `SET NAMES` and keep mysql_async's default charset, and that is unchanged. A wrapper
  would be as long as each chain. The scratch-table test harnesses are tied to each crate's own `Tables`
  and config, so they stay too.
- Smaller copies were left where they are: `cstr` helpers, `Strings::ToInt` in ucs `text.rs` and tools
  `strings.rs` (they differ on NUL bytes), and the `OP_PLAYER_EVENT` / `OP_SERVER_RELOAD_REQUEST` constants.

## Differences found between the copies

- **Stream.** The three resend/stale options and the 64 KiB fragment cap (see the table above). ucs
  also clamps with `max.max(min)`, so a rule with max below min cannot panic `clamp`; with the
  loginserver's constants this changes nothing. ucs compiled `new_client` for tests only; it is public
  now, because the loginserver's healthcheck uses it.
- **`message()`.** loginserver and queryserv pad an empty payload and the legacy-colliding length
  43061256 to one byte. ucs (test-only) and tools padded only the empty payload. The shared version pads
  both. That cannot change eqlaunch, whose payloads are 64 and 44 bytes, and every receiver drops a
  frame that large (16 MiB cap) anyway.
- **Frame reader.** tools had its own `drain(&mut Vec)`. It reported the oversized length and told a
  zero-length message (dropped silently) apart from a truncated one (logged). That is kept as
  `eqemu_tools::servertalk::events` on top of the shared `FrameReader`, whose `Err` now carries the
  announced length (the other callers ignore it).
- **`parse_handshake`.** The loginserver returned latin1 `String`s and queryserv bytes. The shared one
  returns bytes, and the loginserver compares against `b"World"` and empty credentials, which is the
  same check.
- **`parse_message`.** ucs wrote the bounds check as `len > p.len() - 6`, the others as `6 + len > p.len()`.
  They are the same once `p.len() >= 6` has been checked.

## Dependencies

There is one `Cargo.lock`, merged from the four repo locks; every package keeps the version its repo had
locked. Cargo unifies features across the workspace, so `eqlaunch` and `shared_memory` now compile tokio
with the extra features the other crates enable (`rt-multi-thread`, `sync`). Both declare
`#[tokio::main(flavor = "current_thread")]`, so their runtime is unchanged. Only the exe size grows
(eqlaunch 722 KB to 864 KB).

## Tests per crate

| crate | before (repo) | after | moved |
|---|---|---|---|
| loginserver | 39 unit + 1 e2e | 22 unit + 1 e2e | 15 stream tests to eq-stream, 2 framing tests to eq-servertalk |
| ucs | 36 (incl. itest) | 19 | its 15 stream tests duplicated the loginserver's, so they are one set in eq-stream; 2 framing tests to eq-servertalk |
| queryserv | 23 (incl. itest) | 21 | 2 framing tests to eq-servertalk |
| tools | 7 lib + 2 eqlaunch + 4 shared_memory + 2 fake-world + 1 compare | 6 + 2 + 4 + 2 + 1 | 1 handshake test to eq-servertalk |
| eq-stream | - | 17 | the 15 stream tests + 2 new (fragment cap and resend delays as options) |
| eq-servertalk | - | 8 | 7 moved framing tests + 1 new (`check_handshake`) |
| **total** | **115** | **103** | the 15 duplicate stream tests now run once; 3 tests are new |

## Lines of code (non-blank, test code excluded)

Counted over `src/`, without `#[cfg(test)]` items, `itest.rs` or `tests/`. Comments are included.

| crate | before | after |
|---|---|---|
| loginserver | 2699 | 2010 |
| ucs | 3393 | 2712 |
| queryserv | 2032 | 1940 |
| tools | 2520 | 2468 |
| eq-stream | - | 645 |
| eq-servertalk | - | 117 |
| **total** | **10644** | **9892** |
