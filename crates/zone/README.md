# rust-zone

A port of EQEmu's `zone.exe` (vanilla upstream 1d9cb5c, RoF2 clients only). It connects to world as a
zone, boots a zone when world asks (or at start for a static zone), lets a RoF2 client zone in, walk,
talk (say/shout/OOC/auction/tells through world), use `/who all`, zone out through zone points, camp and
log out, and saves the character's position. The character's inventory (ported from vanilla upstream EQEmu)
is loaded at zone-in and sent to the client, and items can be moved, equipped, stacked, split, put
in bags, moved in and out of the bank (with a banker NPC near), destroyed and summoned, each change
saved to `inventory`/`sharedbank` as zone.exe saves it. It also populates the zone with its NPCs
(spawn2, spawn groups, npc_types, spawn conditions and events, respawn timers in respawn_times, the
spawn and despawn packets) and moves them when idle (roambox, grids/waypoints, MobMovementManager
updates, the navmesh and FindBestZ from `crates/eq-map`).

Since then the zone has gained, each from upstream: NPC AI (aggro, hate, flee, faction, assist, emotes);
melee, special attacks and the player skills with experience and skill-ups; spells, buffs, blocked spells,
bard songs, NPC spellcasting and pets (summoned, charmed, swarm, suspended), with spell effects, focus
effects, procs, criticals, damage shields and runes; NPC loot, global loot and corpses, player death,
corpses and resurrection; HP, mana, endurance, hunger/thirst and levels; NPC merchants, guildmaster
training, fishing, foraging, mounts and controllable boats; alternate advancement (purchases, activation
and leadership AAs); groups, raids and XTargets; guilds, guild halls, guild bank, guild tribute and
personal tribute; the bazaar (trader mode and the search window), barter, parcels and LFG/LFP; doors,
objects, ground spawns, traps and the key ring; tradeskills and evolving items; tasks and shared tasks;
instances, dynamic zones, zone sharding and expeditions; LDoN chests and adventures (with world); PvP and
duels; auras; cross-zone and world-wide quest packets; the cheat manager, item discovery, player event
logs, the server event scheduler and zone state saving; GM commands, the GM client opcodes and petitions;
the NPC give window and player-to-player trades; the zone websocket API and sidecar HTTP mode; and a Lua
quest engine (`crates/eq-quest-lua`, Lua only, no Perl). Rust-only additions include live hot reload
(`#reload`) and Prometheus metrics (`server.metrics.port`, `#perf`).

Out of scope / not ported: bots and mercenaries (the eight mercenary client opcodes), Perl quests,
non-RoF2 clients, and the runtime GitHub SQL downloads of `#gearup`, `#door` and `#object`. Live
inventory counts are tracked in [docs/ledger/README.md](../../docs/ledger/README.md).

Live-tested with a real RoF2 client on 2026-11-29 (core, NPCs, inventory, character delete), 2026-11-30
(combat, loot, merchant selling, the AA window, GM commands, a Lua quest hail, zoning, camp and relog
persistence), and 2026-12-03 (trades, duels, charm, healer NPCs, key ring, auras, bind/gate, tasks, raids,
instances, NPC emotes, hunger, blocked spells). Other subsystems have fake-client (`eq-bot`) tests and C++
oracle tests only. What is and is not ported, subsystem by subsystem, is in
[PORTING_STATUS.md](../../PORTING_STATUS.md).

It can also run as a thread of `rust-server` (the whole server in one process; `run_hosted` in `src/lib.rs`):
see [crates/server/README.md](../server/README.md). The zone loop runs on its own large-stack thread; most
saves go through a write-behind queue, and the quest engine has its own thread. Options in
`eqemu_config.json`: `server.zones.bind_address` (default all interfaces), `server.zones.ports`,
`server.zones.quest_watch` (auto-reload changed quest scripts), `server.metrics.port`,
`server.auto_database_updates`, and `server.database.pool_min` / `pool_max` / `pool_idle_seconds`
(defaults 10 / 100 / 120 s). Lua quests are read from `server.directories.quests` (default `quests/`).

## Run

From the server folder (it reads `eqemu_config.json` and `assets/patches/patch_RoF2.conf` there),
with zone.exe's arguments:

```
rust-zone.exe                      sleep until world boots a zone (like zone.exe with no args)
rust-zone.exe dynamic_rust         the same, with a launched name world shows in #zonestatus
rust-zone.exe qeynos2              static: boot North Qeynos now
rust-zone.exe qeynos2:7095         static, on UDP port 7095 (otherwise world assigns one)
rust-zone.exe sidecar:serve-http [--port N] [--key SECRET]   sidecar HTTP API (test controller, loot simulator)
rust-zone.exe tests:zone-state     test zone-state save/restore cycle on soldungb (test servers only)
```

World assigns the UDP port from `server.zones.ports` when none is given (ServerOP_SetConnectInfo).

## Live test next to the C++ zones

1. `cargo build --release -p rust-zone` (needs the MSVC build tools for LuaJIT, see the [main README](../../README.md#build-and-test)), then from
   the server folder: `<repository folder>\target\release\rust-zone.exe dynamic_rust`
   (world, login and the C++ zones keep running; this is one more zone process).
2. World only picks a sleeping zone that connected earlier, so either boot a zone nobody is in on it
   by hand (`#zonestatus` lists it as `dynamic_rust`; `#zonebootup <its id> <short name>`), or start
   it static for a zone no C++ zone has loaded: `rust-zone.exe qeynos2`.
3. `#zone <short name>` (or walk in) with a RoF2 client; camp out to check the saved position.

Stop it with Ctrl-C (it saves and world-kicks its clients, as zone.exe does on shutdown).

## Inventory oracle

`tests/inventory_oracle.rs` replays `tests/vectors/inventory.txt`, which a C++ oracle built from the
upstream sources recorded (`harness/items`: the real `item_instance.cpp`, `inventory_profile.cpp`,
`item_data.cpp` and `eq_limits.cpp`, with stubs for logging, rules and the database). To rebuild it
(MSVC 2022; `build.bat` fetches header-only fmt and cereal into `build/deps`):

```
cd crates\zone\harness\items
set EQEMU_CPP_DIR=<upstream EQEmu tree>
build.bat
python gen.py > build\scenarios.txt
build\oracle.exe build\scenarios.txt > ..\..\tests\vectors\inventory.txt
```

A server fork changes item behaviour through `item_data::register_hooks` (see
[docs/forking.md](../../docs/forking.md)).

## NPCs

The NPC port follows vanilla upstream EQEmu (main 1d9cb5c). At boot `Zone::Init` loads the grids,
clears expired respawn timers, loads the spawn conditions/events and spawn groups, and builds the
spawn points; each point spawns on its timer from then on. The map, water map and navmesh are read
from `server.directories.maps` (default `Maps/`): `base/<map>.map`, `water/<map>.wtr`,
`nav/<map>.nav`. Without them NPCs walk in straight lines, as in the C++.

A server fork that spawns differently (instance template versions, extra NPCs after the load, loot
substitutions, extra spell lists) passes its own `npc_hooks::NpcHooks` through `rust_zone::Hooks` (see
[docs/forking.md](../../docs/forking.md)); the default is `npc_hooks::Vanilla`.

### Oracles

`oracle/build.sh <EQEmu source root> <glm include dir> <fmt include dir>` (MSVC 2022, Windows)
compiles the upstream `spawngroup.cpp` and `mob_movement_manager.cpp` (with `position.cpp`) and
functions extracted verbatim from `waypoints.cpp`, `entity.cpp`, `eqtime.cpp`, `spawn2.cpp`,
`strings.cpp` and `misc_functions.cpp` on the shims in `oracle/shim_*`, and rewrites
`oracle/vectors/*.txt`. `src/oracle_tests.rs` replays them. The build folder
(`target/zone-npc-oracle`) is not committed.

`tools/gen_race_heights.py <EQEmu source root>` regenerates `src/race_heights.rs` from
`common/races.cpp`.
