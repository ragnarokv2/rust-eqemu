# rust-zone

A port of EQEmu's `zone.exe`, core only: it connects to world as a zone, boots a zone when world
asks (or at start for a static zone), lets a RoF2 client zone in, walk, talk (say/shout/OOC/
auction/tells through world), use `/who all`, zone out through zone points, camp and log out, and
saves the character's position. The character's inventory (ported from vanilla upstream EQEmu)
is loaded at zone-in and sent to the client, and items can be moved, equipped, stacked, split, put
in bags, moved in and out of the bank (with a banker NPC near), destroyed and summoned, each change
saved to `inventory`/`sharedbank` as zone.exe saves it. It also populates the zone with its NPCs
(spawn2, spawn groups, npc_types, spawn conditions and events, respawn timers in respawn_times, the
spawn and despawn packets) and moves them when idle (roambox, grids/waypoints, MobMovementManager
updates, the navmesh and FindBestZ from `crates/eq-map`). There are no spells, combat, loot,
quests, trades, merchants or GM commands yet.
What is and is not ported, function by function, is in [PORTING_STATUS.md](../../PORTING_STATUS.md).

## Run

From the server folder (it reads `eqemu_config.json` and `assets/patches/patch_RoF2.conf` there),
with zone.exe's arguments:

```
rust-zone.exe                      sleep until world boots a zone (like zone.exe with no args)
rust-zone.exe dynamic_rust         the same, with a launched name world shows in #zonestatus
rust-zone.exe qeynos2              static: boot North Qeynos now
rust-zone.exe qeynos2:7095         static, on UDP port 7095 (otherwise world assigns one)
```

World assigns the UDP port from `server.zones.ports` when none is given (ServerOP_SetConnectInfo).

## Live test next to the C++ zones

1. `cargo build --release -p rust-zone`, then from `C:\eqdev\server`:
   `..\wt\rust-zone-core\target\release\rust-zone.exe dynamic_rust`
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

A server fork changes item behaviour through `item_data::register_hooks` (see PORTING_STATUS.md,
"Hooks for forks").

## NPCs

The NPC port follows vanilla upstream EQEmu (main 1d9cb5c). At boot `Zone::Init` loads the grids,
clears expired respawn timers, loads the spawn conditions/events and spawn groups, and builds the
spawn points; each point spawns on its timer from then on. The map, water map and navmesh are read
from `server.directories.maps` (default `Maps/`): `base/<map>.map`, `water/<map>.wtr`,
`nav/<map>.nav`. Without them NPCs walk in straight lines, as in the C++.

A server fork that spawns differently (instance template versions, extra NPCs after the load)
sets `Server::npc_hooks` to its own `npc_hooks::NpcHooks`; the default is `npc_hooks::Vanilla`.

### Oracles

`oracle/build.sh <EQEmu source root> <glm include dir> <fmt include dir>` (MSVC 2022, Windows)
compiles the upstream `spawngroup.cpp` and `mob_movement_manager.cpp` (with `position.cpp`) and
functions extracted verbatim from `waypoints.cpp`, `entity.cpp`, `eqtime.cpp`, `spawn2.cpp`,
`strings.cpp` and `misc_functions.cpp` on the shims in `oracle/shim_*`, and rewrites
`oracle/vectors/*.txt`. `src/oracle_tests.rs` replays them. The build folder
(`target/zone-npc-oracle`) is not committed.

`tools/gen_race_heights.py <EQEmu source root>` regenerates `src/race_heights.rs` from
`common/races.cpp`.
