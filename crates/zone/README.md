# rust-zone

A port of EQEmu's `zone.exe`, core only: it connects to world as a zone, boots a zone when world
asks (or at start for a static zone), lets a RoF2 client zone in, walk, talk (say/shout/OOC/
auction/tells through world), use `/who all`, zone out through zone points, camp and log out, and
saves the character's position. There are no NPCs, items, spells, combat, quests or GM commands yet.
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
