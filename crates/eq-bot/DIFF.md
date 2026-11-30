# WP-BOT3: the differential harness (C++ vs Rust)

`tests/diff_cpp.rs` runs one bot scenario (login, create a character, zone in, wait for NPCs, say, move 12
units, camp) against the vanilla upstream C++ servers and against the Rust servers, then compares what the bot
received per opcode and the database rows the scenario wrote. The report goes to `$EQBOT_DIFF_OUT` (default
`%TEMP%/eqbot-diff-report.json`).

```
set EQEMU_SERVER_DIR=C:/eqdev/server                     # database credentials only (read)
set EQBOT_CPP_BIN=C:/eqdev/scratch-upstream-build/build-bot/bin/RelWithDebInfo
cargo test -p eq-bot --test diff_cpp -- --nocapture      # skips when either variable is missing
```

## What runs, and where

- **C++**: `loginserver.exe`, `world.exe`, `zone.exe` (a dynamic zone) and `shared_memory.exe`, vanilla EQEmu
  1d9cb5c built in `C:\eqdev\scratch-upstream-build\build-bot` (`diff/build-bot.bat`, targets world, zone,
  loginserver, shared_memory; Perl and Lua off). They run from a temp folder with their own
  `eqemu_config.json`/`login.json`, on loopback test ports. Nothing in `C:\eqdev\server` is started, stopped or
  written (its `maps`, binaries and the live database are not used).
- **Rust**: rust-login (the binary), rust-world (`rust_world::boot` like the binary's startup) and rust-zone,
  in the test process, on loopback ports.
- **Database**: one scratch database `test_eqbot_diff_<pid>` (the database user can only create `test_*`
  databases), a copy of the source schema and content, with the character, account, inventory, guild... tables
  empty and `items` reduced to the starting items. C++ uses the plain tables, Rust uses `zz_rustzone_eqbot<pid>_*`
  copies inside the same database. Dropped at the end, even when the test fails.
- **Test-only C++ patch**: C++ world hard-codes its client UDP port 9000 (`world/main.cpp`). `diff/eqbot-world-udp-port.patch`
  (also in `C:\eqdev\scratch-upstream-build`) reads `EQEMU_WORLD_UDP_PORT`; unset, the port is 9000 as before. It
  was applied for the build and reverted in the source checkout; the C++ zone also needs a stub `CheckHandin`
  plugin file, which the harness writes into its temp folder.

## Masks (allowed differences, with the reason, in `masks()`)

Session key and account id (login reply, `OP_SendLoginInfo`), the zone's UDP port, world time, `LastLogin`,
spawn (entity) ids, the profile checksum. `OP_ZoneEntry`, `OP_WearChange` and `OP_GroundSpawn` are compared as sets.
NPC movement (`OP_ClientUpdate` from the server) is timing driven and not compared. DB columns: ids, timestamps,
`guid`, `first_login`, `time_creation`, `e_last_invsnapshot` (`VOLATILE_COLS`).

## Result (2026-11-30, first run): not zero. The unexplained differences are real

Both scenarios complete. 46 of 67 (link, direction, opcode) groups are identical; login and world match
completely after the masks (all 9 login packets and the whole character create / enter world exchange).

Rust zone does not send (the C++ does) in this scenario: `OP_AltCurrency`, `OP_BuffCreate`, `OP_ChangeSize`,
`OP_CompletedTasks`, `OP_DzCompass`, `OP_DzExpeditionLockoutTimers`, `OP_ExpUpdate`, `OP_GroundSpawn` (10),
`OP_GuildMOTD`, `OP_HPUpdate`, `OP_SendFindableNPCs` (93), `OP_ShopParcelIcon`, `OP_SpawnDoor`, `OP_TributeTimer`,
`OP_TributeUpdate`, `OP_WearChange` (9), 3 of the 4 `OP_SpawnAppearance`.

Same opcode, different body:
- `OP_SendZonepoints`: the zone points come in a different order (C++'s query has no ORDER BY, Rust sorts by `number`).
- `OP_PlayerProfile`: runs of 4 byte values from offset 5020 (stride 4); to triage (likely the spellbook or memorized-spell
  fill value, 0xFFFFFFFF vs 0).
- `OP_CharInventory`: item serial numbers (the same cause as the one-off `inventory.guid` values; masked in the DB rows).
- `OP_ZoneEntry` (174 each): 74 differ. The NPC sets are not the same, because spawn groups pick their NPC at
  random; a field by field comparison keyed on the spawn point is future work.
- DB: `character_data.cur_hp` is 37 in C++ and 1000 in Rust right after creation (the Rust create path stores a
  placeholder; the C++ zone recomputes on first load).

Fixed during the work (so they are not findings): the Rust test world now boots like the binary (rules and variables
from the database): that removed the `OP_ExpansionInfo` and `OP_MOTD` differences. The earlier `OP_SendCharInfo`
`Tutorial` difference disappeared with the same change.

## Next

Triage the remaining diffs into Rust bugs (fix in the zone/world workers) and masked RNG; add the combat and inventory
scenarios (WP-BOT4) by adding steps to `run_bot`; make the zone point and NPC comparisons structural.
