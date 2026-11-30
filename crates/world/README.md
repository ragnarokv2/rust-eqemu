# rust-world

Drop-in for EQEmu's `world.exe` (upstream EQEmu 1d9cb5c). What is ported and what is not:
the world section of [PORTING_STATUS.md](../../PORTING_STATUS.md).

## Run

Stop `world.exe` first, then from the server folder:

```
rust-world.exe [server folder]
```

It reads `eqemu_config.json` there and uses the same ports as world.exe:

- TCP `server.world.tcp.port` (9000): servertalk for zones, ucs, queryserv, eqlaunch (shared key
  `server.world.key`)
- UDP 9000: RoF2 clients
- TCP to each `server.world.loginserverN`

The telnet console (9001) is not ported and not opened. Zones, ucs, queryserv and eqlaunch are
servertalk clients that retry the world port on their own, so they reconnect when rust-world comes
up (rust-ucs/queryserv/eqlaunch: verified in their ports; the C++ zones: expected, not live-tested).
Restart the zones with world anyway for a first live test, so every zone re-registers cleanly.

## Tests

```
cargo test -p rust-world
EQEMU_SERVER_DIR=C:\eqdev\server cargo test -p rust-world --test client_flow
```

`client_flow` needs the database; it copies the tables it uses into `zz_rustworld_*` and drops them.

## Generated files

- `src/structs.rs`, `src/structs_zone.rs`: `tools/regen_structs.sh <pdbgen.exe> <dump.json>`
  (eq-rof2's `tools/pdbgen --json`, on a layoutdump of the upstream headers), then
  `python tools/check_structs.py src/structs.rs <upstream tree>`.
- `src/ops.rs`: `python tools/gen_ops.py <upstream tree> src/ops.rs`
- `src/rule_defaults.rs`: `python tools/gen_rules.py <ruletypes.h> src/rule_defaults.rs`

## Hooks

`rust_world::run(dir, Hooks)` takes a `WorldHooks` implementation (`src/hooks.rs`, every default
method is the upstream behaviour) and a rule table. `main.rs` passes `Hooks::vanilla()`. A server
fork (for example the private rust-eqemu-nms) supplies its own hooks and rule table and calls `run`.
