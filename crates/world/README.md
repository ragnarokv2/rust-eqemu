# rust-world

Drop-in for EQEmu's `world.exe` (upstream EQEmu 1d9cb5c). What is ported and what is not:
the world section of [PORTING_STATUS.md](../../PORTING_STATUS.md).

Live-tested with a real RoF2 client (2026-11-29) through rust-login: character select, character create,
character delete and entering a C++ zone and rust-zone, next to rust-ucs, rust-queryserv and eqlaunch.
Besides the servertalk hub it handles guilds (with the guild tribute timers), the who/LFG relays for the
zone, shared tasks (`shared_tasks.rs`: requests, members, invites, leader changes) and the LDoN adventure
manager (`adventure.rs`: requests, instances, kill counts, win and loss, the leaderboards). The telnet
console (`console.rs`) opens when `server.world.telnet.enabled` is true. Not ported: the web interface. The option `server.world.bind_address` (default all
interfaces) sets the address of the servertalk TCP listener and the client UDP socket.

## Run

It can also run as a thread of `rust-server` (the whole server in one process; `run_hosted` in `src/lib.rs`):
see [crates/server/README.md](../server/README.md).

Stop `world.exe` first, then from the server folder:

```
rust-world.exe [server folder]
```

One-shot CLI commands run in the current folder and exit (`rust-world --help` lists them):
`world:version`, `database:version`, `database:schema`, `database:set-account-status`, `database:dump`,
`database:updates [--skip-backup]`, `character:copy-character`, `etl:settings` and `db_version`. At normal
startup, with `server.auto_database_updates` enabled (the default), world checks and applies pending
upstream schema updates via `crates/eq-db-update` (with a `mysqldump` backup first).

Optional Rust-only config keys in `eqemu_config.json`: `server.world.bind_address` (default `0.0.0.0`),
`server.metrics.port` (Prometheus `/metrics`, 127.0.0.1 only) and `server.api.port` (live event feed
and read-only bazaar JSON pages, 127.0.0.1 only; see the [main README](../../README.md)).

It reads `eqemu_config.json` there and uses the same ports as world.exe:

- TCP `server.world.tcp.port` (9000): servertalk for zones, ucs, queryserv, eqlaunch (shared key
  `server.world.key`)
- UDP 9000: RoF2 clients
- TCP to each `server.world.loginserverN`

The telnet console (`server.world.telnet.port`, default 9001) is opened only when `server.world.telnet.enabled` is true. Zones, ucs, queryserv and eqlaunch are
servertalk clients that retry the world port on their own, so they reconnect when rust-world comes
up (rust-ucs/queryserv/eqlaunch: verified in their ports; the C++ zones: expected, not live-tested).
Restart the zones with world anyway for a first live test, so every zone re-registers cleanly.

## Tests

```
cargo test -p rust-world
EQEMU_SERVER_DIR=<server folder> cargo test -p rust-world --test client_flow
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
fork supplies its own hooks and rule table and calls `run`.
