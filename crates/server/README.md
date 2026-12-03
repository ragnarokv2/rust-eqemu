# rust-server

World and every zone in one process. Not in the C++, where world, each zone and the launcher that starts
the zones are programs of their own. It replaces `rust-world` + `eqlaunch` + the `rust-zone` processes;
`rust-login`, `rust-ucs` and `rust-queryserv` stay separate programs and connect to it as they connect to
`rust-world`. It runs Rust zones only: a C++ `zone.exe` can still connect to its world port, but nothing
here starts one.

`rust-world`, `rust-zone` and `eqlaunch` are unchanged and remain the way to run one process per zone.

## Run

Stop `world.exe`/`rust-world`, the launcher and the zones first, then from the server folder:

```
rust-server [server folder]
```

It reads the same `eqemu_config.json` and binds the same ports: world's TCP and UDP port, and one UDP port
per booted zone out of `server.zones.ports`. No launcher is needed.

Ctrl-C, SIGTERM or SIGHUP shuts down in order: every zone saves and kicks its clients and flushes its
write queue, then world stops. Zones get 60 seconds for it.

## Settings

All optional, in `eqemu_config.json`:

```json
{ "server": { "host": { "spare_zones": 2, "max_zones": 40, "static_zones": ["poknowledge", "bazaar:7010"] } } }
```

| Key | Default | Meaning |
|---|---|---|
| `spare_zones` | 2 | how many zones the host keeps asleep, ready for world to boot a zone in. When world takes one, the host starts another |
| `max_zones` | the size of `server.zones.ports` | the most zone threads at once (static ones included). Never more than the port range holds |
| `static_zones` | none | zones that are always up, as `zone[:port]`. Started at boot and again whenever they end |

## How it works

- **World** is `rust-world`'s code on its own thread (`rust_world::run_hosted`).
- **Each zone** is `rust-zone`'s `Server` on its own thread, with its own event loop, 32 ms tick, database
  pool and UDP port (`rust_zone::run_hosted`). Zones do not share game state; a slow zone does not slow
  another one down.
- **The world link** of a hosted zone is a pair of channels (`src/link.rs`) carrying the same servertalk
  frames the TCP connection would. World sees it as one more zone connection.
- **Zones on demand**: world boots a zone in a sleeping one, exactly as it does with launcher zones. A
  hosted zone whose zone shuts down ends its thread instead of going back to sleep, so every boot starts
  from a fresh `Server`; the host tops the spares up again (`src/zones.rs`).
- **Shared content** (`rust_zone::host::ContentCache`): the rules, variables, zone table, spells, combat
  tables and AA tables are read from the database by the first zone only. The large ones (spells, combat
  and AA tables) are one copy in memory for all zones; the small ones (rules, variables, zone table) are
  copied into each zone, which may reload its own. Before a
  zone takes the shared copy it asks the database for `CHECKSUM TABLE` of the source tables, so a zone that
  starts after an edit reads again, as a new zone process would. Content read while a query failed is not
  shared: the next zone reads for itself. Items are pooled across zones too
  (`PooledItems`): as with the C++ shared memory file, a pooled item stays as it was read until
  `#reload items`.
- **A panic in one zone** ends that zone's thread only. The host logs it (zone, instance, clients, the
  panic message), closes that zone's world connection so world drops its players as after a zone crash, and
  starts a replacement. A zone thread that ends within 10 seconds of its start makes the next start wait
  (250 ms, doubling, up to 30 s).
- **A stuck zone loop** (no pass for 10 seconds) is logged as a warning, once per incident. It is not
  killed: a thread cannot be stopped from outside.

## Limits

- A fault that is not a Rust panic (a crash inside LuaJIT, stack overflow, out of memory, `abort`) takes
  the whole process down, every zone with it. With one process per zone it takes one zone.
- A Lua script that never returns blocks its zone forever; the host only warns. Restart the server to
  clear it.
- Every zone still has its own database pool: connections grow with the number of zones.
- The metrics pages are unchanged: world on `server.metrics.port`, each zone on its own port after it.
- `rust-login`, `rust-ucs` and `rust-queryserv` are not folded in.

## Tests

`cargo test -p rust-server` needs no database: `tests/host.rs` runs a real world (offline) and real zone
threads on local ports and checks that the spares connect over the in-memory link, that world boots a zone
in one and the host replaces it, that a panic in one zone leaves the others running and is replaced, that
static zones come back, that `max_zones` and the start holdoff are kept, and that shutdown stops everything.
The content cache and the item pool are tested in `crates/zone` (`host.rs`, `item_data.rs`; the
database parts need `EQEMU_SERVER_DIR`).

Not tested with a real client or a real PEQ database yet.

## Server forks

`rust_server::run(dir, Hooks { world, zone })` is the whole program; a fork passes its own
`rust_world::Hooks` and `rust_zone::Hooks`, as it does to the two separate programs.
