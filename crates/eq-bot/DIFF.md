# WP-BOT3: the differential harness (C++ vs Rust)

`tests/diff_cpp.rs` runs one bot scenario (login, create a character, zone in, wait for NPCs, say, move 12
units, camp) against the vanilla upstream C++ servers and against the Rust servers, then compares what the bot
received per opcode and the database rows the scenario wrote. The report goes to `$EQBOT_DIFF_OUT` (default
`%TEMP%/eqbot-diff-report.json`).

```
set EQEMU_SERVER_DIR=<server folder>                      # database credentials only (read)
set EQBOT_CPP_BIN=<upstream build>/bin/RelWithDebInfo     # the folder with the C++ exes
set EQBOT_CPP_SRC=<upstream source tree>                  # its utils/patches is read
cargo test -p eq-bot --test diff_cpp -- --nocapture      # skips when either variable is missing
```

## What runs, and where

- **C++**: `loginserver.exe`, `world.exe`, `zone.exe` (a dynamic zone) and `shared_memory.exe`, vanilla EQEmu
  1d9cb5c built in a separate build folder (`diff/build-bot.bat` builds it: set `EQBOT_BUILD_ROOT`, and `VCVARS64` unless run from an x64 Native Tools prompt; targets world, zone,
  loginserver, shared_memory; Perl and Lua off). They run from a temp folder with their own
  `eqemu_config.json`/`login.json`, on loopback test ports. Nothing in the server folder is started, stopped or
  written (its `maps`, binaries and the live database are not used).
- **Rust**: rust-login (the binary), rust-world (`rust_world::boot` like the binary's startup) and rust-zone,
  in the test process, on loopback ports.
- **Database**: one scratch database `test_eqbot_diff_<pid>` (the database user can only create `test_*`
  databases), a copy of the source schema and content, with the character, account, inventory, guild... tables
  empty and `items` reduced to the starting items. C++ uses the plain tables, Rust uses `zz_rustzone_eqbot<pid>_*`
  copies inside the same database. Dropped at the end, even when the test fails.
- **Test-only C++ patch**: C++ world hard-codes its client UDP port 9000 (`world/main.cpp`). `diff/eqbot-world-udp-port.patch`
  reads `EQEMU_WORLD_UDP_PORT`; unset, the port is 9000 as before. It
  was applied for the build and reverted in the source checkout; the C++ zone also needs a stub `CheckHandin`
  plugin file, which the harness writes into its temp folder.

## Masks (allowed differences, with the reason, in `masks()`)

Session key and account id (login reply, `OP_SendLoginInfo`), the zone's UDP port, world time, `LastLogin`,
spawn (entity) ids, the profile checksum. `OP_ZoneEntry`, `OP_WearChange` and `OP_GroundSpawn` are compared as sets.
NPC movement (`OP_ClientUpdate` from the server) is timing driven and not compared. DB columns: ids, timestamps,
`guid`, `first_login`, `time_creation`, `e_last_invsnapshot` (`VOLATILE_COLS`).

## Result (2026-11-30, after the triage)

Both stacks complete the scenario, including the combat step (the bot walks to the nearest NPC of level 3 or lower,
auto-attacks and the NPC dies on both) and the inventory step (the first item to the cursor and back, `OP_MoveItem`).
Packets of the fight are counted per opcode (`combat_packets` in the report), not compared byte for byte.

Known oracle flake (2026-12-02): in about one run in eight the vanilla C++ side fails its fight step: the first NPC never dies and
the bot then stays at one spot (every walk after that times out), with the Rust side fine. The cause is not found (it is not NPC damage, hit
points, spells or the chase time). Such a run prints `WARNING diff_cpp: the C++ oracle failed ...`, still asserts the Rust side (steps,
experience, no scenario error) and skips the rest of the comparison. The failure text names every try (NPC, its position, the distance,
where the bot ended).

Login and world: identical after the masks. Spawns (`OP_ZoneEntry`, now compared by spawn point and NPC, not by
order): 168 identical, 4 spawn points where the spawn group picked another NPC (RNG), 1 spawn point only the C++ has (a
spawn chance below 100). Unexplained: the player's own spawn and one NPC level roll (the level is random between the
NPC's min and max level, so that one is RNG too).

### Fixed in this triage (rust-zone ports that did not match the C++)
- **`OP_PlayerProfile` InnateSkills** (the 255 vs 0 runs from offset 5020): the Client constructor sets every slot to
  `InnateDisabled` (255) and `Client::InitInnates` enables the racial and class ones. New `crates/zone/src/innates.rs`
  (with tests pinned to the C++ switch), called where the C++ calls it in zone entry.
- **`OP_PlayerProfile` tributes**: `LoadCharacterTribute` sets every slot to `TRIBUTE_NONE` (0xFFFFFFFF) and fills the
  saved ones; the zone left zeros.
- **`OP_PlayerProfile` expansions**: `ReloadExpansionProfileSetting` (client mask 0x7FFFF for RoF2, or the
  `World:ExpansionSettings` rule); the zone sent 0.
- **Empty buff slots** were 0xFFFFFFFE; upstream `SPELLBOOK_UNKNOWN` is 0xFFFFFFFF (the same fix landed on main in 6451546;
  this branch dropped its copy).
- Timestamps in the profile (birthday, last login) are masked, as are item serial numbers in `OP_CharInventory`.
- `character_data.cur_hp` 37 vs 1000 is **not a world bug**: rust-world stores 1000 at creation exactly like
  `world/client.cpp:1776`. The C++ zone then runs `SetHP(m_pp.cur_hp)`, which clamps to the computed max HP; the Rust zone
  has no max HP calculation yet (stats, see below) and saves 1000 back.

### Fixed by the vitals port (zone/vitals)
Max HP, mana and endurance (CalcBonuses for items, CalcMaxHP/Mana/Endurance with the C++'s clamping, the RoF2 client
version), the HP/mana/endurance regen ticks, the rest state (`OP_RestState`, `RestTimer`), `Client::SetLevel` and the
packets `OP_HPUpdate`, `OP_ManaUpdate`, `OP_EnduranceUpdate`, `OP_ManaChange`. The harness now asserts, on every run, that the
profile and the first HP / mana / endurance reports are identical to the C++'s and that the only database differences are
the listed `KNOWN_DB_DIFFS` (which NPC the bot killed, damage rolls, regen tics). The harness's Rust copy of the database
was missing `base_data`, `npc_faction`, `faction_list(_mod)`: with them the zone-in `cur_hp` matches (37, the C++'s 1000 was a
missing max HP), and `RestTimer` follows the fight.
Still open from the same area: in two of the runs the C++ character's endurance stayed at its zone-in value (5) for the whole
scenario while the Rust one regenerated (5 to 12); in a third C++ run it regenerated (17). Both zones tick every 6 seconds and the C++
source says it must regenerate; the cause was not found, so `character_data.endurance` is on the known-differences list as timing.

### Fixed by the doors port (zone/doors)
`OP_SpawnDoor` (70 doors in qeynos, compared door by door), `OP_GroundSpawn` (the 10 world objects and the ground spawn, compared as a
set with the entity ids and the C++'s uninitialised packet tail blanked), and the answers to a door click (`OP_MoveDoor`) and a ground spawn
pickup (`OP_ClickObject`, the item on the cursor) are identical to the C++'s. The bot's door and pickup steps run on both stacks. NPCs open
doors as they move (`OP_MoveDoor` to every client); how many of those a bot sees depends on where it is, so only "there were some" is asserted.
The C++ zone leaves the tail of `OP_GroundSpawn` as heap garbage (it allocates name + sizeof(Object_Struct) - 1 and writes less); the Rust
packet is zero-filled there.
Also fixed in the harness: the Rust zone runs on its own current-thread runtime (its timers use a per-thread clock, so on the shared
multi-thread runtime a timer could fire at once), which had made ground spawns respawn immediately.

### Not ported yet (differences that are the missing feature, not a bug in what exists)
- Equipment materials in spawns: the own spawn's primary-hand material and tint use byte differ (bytes 163 and 308 of the
  spawn). (`OP_WearChange` (9) at zone-in is sent now: `Mob::SendWearChangeAndLighting`.)
- Hunger and thirst (`DoStaminaHungerUpdate`, `OP_Stamina`): `character_data.hunger_level` / `thirst_level` differ after a long run.
- `OP_SendFindableNPCs` (93), `OP_AggroMeterTargetInfo`/`OP_AggroMeterUpdate`, `OP_TargetBuffs`, `OP_TargetHoTT`,
  `OP_XTargetResponse` (3 vs 1), `OP_PlayerStateAdd`, `OP_MobRename`.
- Zone-in extras: `OP_AltCurrency`, `OP_BuffCreate`, `OP_ChangeSize`, `OP_CompletedTasks`, `OP_DzCompass`,
  `OP_DzExpeditionLockoutTimers`, `OP_GuildMOTD`, `OP_ShopParcelIcon`, `OP_TributeTimer`, `OP_TributeUpdate`.
- The combat aftermath that follows from the above: `OP_SimpleMessage` (a message the C++ sends after the kill), a second
  `OP_DeleteSpawn`, a second `OP_ExpUpdate`, three more `OP_SpawnAppearance`.

### Bugs still open (fix in zone/world)
- `OP_SendZonepoints` order: fixed on main in 6451546 (zone points in reverse load order like upstream); the latest run, on
  a tree that has it, shows no difference.
- Nothing else is classified as a port bug at the moment; the `OP_MobRename` body differs (not triaged: it is an NPC name
  string, likely the numbered name suffix).

## Harness notes

- The Rust test world now boots like the binary (`rust_world::boot`), the Rust copy of the database includes
  `npc_types_tint`, and the seeding skips other workers' `zz_*` tables in the source database.
- Spawn comparison is `diff::compare_spawns`; masks have a `custom` blanking function (item serials).
- `EQBOT_DIFF_DUMP=<dir>` writes the first differing packet of every opcode, both sides, as `.bin`.
- The C++ zone is only started after it registered with world (`Auto zone port configuration` in world's log); before that
  world answers `OP_ZoneUnavail`.

## Linux run (2026-12-04)

The C++ servers also build and run on Linux (Ninja, system packages instead of vcpkg); the harness starts them by their
platform name. Four fixes made the session run end to end there: the Rust copy now holds `banned_ips` (a failed query
counts as banned, so the Rust world refused the bot) and the other tables world and zone read at boot; a table the dump
lacks is skipped; the bot takes a ground spawn named `IT35_ACTORDEF`; and the zone's ground spawn is moved 10 units from
the start point (the stock qcat Rod lies in shark water, where the bot died and never camped).

Found and fixed in the zone: NPC corpse names lacked the entity id (``a_rat`s_corpse16``), and the zone controller was
flying (flymode 1) where the C++ sends 0. Masks added: positions (`OP_ClientUpdate`), the buff tic timer, the find list's
entity ids (compared as a set, equal entries matched first), corpse name ids.

Left after the masks, per run: the fight (which NPC, how many: `OP_MobRename`, `OP_AggroMeterTargetInfo`,
`OP_XTargetResponse` and the combat counts), and the zone controller's z (C++ -9999.875, Rust -10000). Four runs in a
row passed.

## Next

Seed the C++ and Rust RNG identically (the C++ `Random` is an mt19937 seeded from `std::random_device`, so a second small
test-only patch like the UDP port one is needed; the Rust `random.rs` already is a port: with both seeded, level, spawn
chance, damage and spawn picks become comparable), then drop the RNG masks. Add spells,
trade and merchant steps (WP-BOT4) as those subsystems land.
