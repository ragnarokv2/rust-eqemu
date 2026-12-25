# rust-server

The whole server in one process: world, every zone, the chat server (ucs), QueryServ and, when the server
folder has a `login.json`, the loginserver. Not in the C++, where each of these and the launcher that
starts the zones are programs of their own. It replaces `rust-world` + `eqlaunch` + the `rust-zone`
processes + `rust-ucs` + `rust-queryserv` + `rust-login`. It runs Rust zones only: a C++ `zone.exe` can
still connect to its world port, but nothing here starts one.

The separate programs are unchanged and remain the way to run one process per program or per zone.

## Run

Stop the programs it replaces first (it binds their ports), then from the server folder:

```
rust-server [server folder]
```

It reads the same `eqemu_config.json` (and `login.json`) and binds the same ports as the separate
programs: world's TCP and UDP port, one UDP port per booted zone out of `server.zones.ports`, the chat
port, the QueryServ port and the loginserver's ports. No launcher is needed.

Ctrl-C, SIGTERM or SIGHUP shuts down in order: every zone saves and kicks its clients, the save queue is
written out, world stops, then QueryServ, the chat server and the loginserver. Zones get 45 seconds for it.

## Settings

All optional, in `eqemu_config.json`:

```json
{ "server": { "host": { "spare_zones": 2, "max_zones": 40, "static_zones": ["poknowledge", "bazaar:7010"],
                        "login": true, "ucs": true, "queryserv": true } } }
```

| Key | Default | Meaning |
|---|---|---|
| `spare_zones` | 2 | how many zones the host keeps asleep, ready for world to boot a zone in. When world takes one, the host starts another |
| `max_zones` | the size of `server.zones.ports` | the most zone threads at once (static ones included). Never more than the port range holds |
| `static_zones` | none | zones that are always up, as `zone[:port]`. Started at boot and again whenever they end |
| `login` | on when the server folder has a `login.json` | run the loginserver in this process. Set `false` when it runs elsewhere (or you use a public loginserver) |
| `ucs` | `true` | run the chat server in this process |
| `queryserv` | `true` | run QueryServ in this process |

Set a switch to `false` for a program you keep running on its own: two of them cannot bind the same port
(the one in this process logs the error and tries again, up to once a minute).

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
  tables, evolving item rows and AA tables are read from the database by the first zone only. The large ones
  (spells, combat tables, evolving item rows and AA tables) are one copy in memory for all zones; the small ones (rules, variables, zone table) are
  copied into each zone, which may reload its own. Before a
  zone takes the shared copy it asks the database for `CHECKSUM TABLE` of the source tables, so a zone that
  starts after an edit reads again, as a new zone process would. Content read while a query failed is not
  shared: the next zone reads for itself. Items are pooled across zones too
  (`PooledItems`): as with the C++ shared memory file, a pooled item stays as it was read until
  `#reload items`.
- **One save queue** (`src/saves.rs`): the zones queue their database saves on one write-behind queue
  that the host owns, with a thread and a database pool of its own. What a zone has queued is written
  whatever becomes of that zone, and the saves of one character run in the order they were queued, also
  across zones. At shutdown the host waits for the queue.
- **Character hand over** (`rust_zone::host::Handoffs`): a zone that sends a character on to another
  zone holds it until the character's last save there is queued (when the client's connection to it
  ends); the zone the character arrives in waits for that, and for the queue to write those saves, before
  it reads the character. Between separate zone processes nothing ties the two together: the second zone
  reads whatever is in the tables when the client arrives. The character's data still travels through
  the database; what is handed over in memory is the moment it is complete there. A zone that ends or
  crashes lets go of what it held, and the arriving zone waits 10 seconds at most.
- **The loginserver, the chat server and QueryServ** (`src/services.rs`) are their crates' code
  (`run_hosted`), each on a thread and runtime of its own. They talk to world and the zones over the same
  local sockets as when they are separate programs; nothing of theirs is shared with world or the zones.
  One that ends (a port is taken, a file is missing) or panics is started again after a wait that doubles
  from 2 seconds up to a minute; the rest of the server runs on.
- **A panic in one zone** ends that zone's thread only. The host logs it (zone, instance, clients, the
  panic message), closes that zone's world connection so world drops its players as after a zone crash, and
  starts a replacement. The saves that zone had queued are still written; what its players did since
  their last save is lost, as after a zone crash. A zone thread that ends within 10 seconds of its start makes the next start wait
  (250 ms, doubling, up to 30 s).
- **A stuck zone loop** (no pass for 10 seconds) is logged as a warning, once per incident. It is not
  killed: a thread cannot be stopped from outside.

## Limits

- A fault that is not a Rust panic (a crash inside LuaJIT, stack overflow, out of memory, `abort`) takes
  the whole process down, every zone with it. With one process per zone it takes one zone.
- A Lua script that never returns blocks its zone forever; the host only warns. Restart the server to
  clear it.
- Every zone still has its own database pool for reads, so connections grow with the number of zones:
  raise the database's `max_connections` above MariaDB's 151 for more than a few dozen. Limits per pool
  are `server.database.pool_min`, `pool_max` and `pool_idle_seconds` (a zone thread: 1 / 100 / 10 s when
  unset). A boot or zone-in the server has no connection for waits up to 5 s; a boot still refused ends
  the zone, which is started again.
- The metrics pages are unchanged: world on `server.metrics.port`, each zone on its own port after it.
  With the shared save queue, `zone_db_queue` counts the queued saves of all zones.
- The loaded character is not passed from zone to zone in memory: the next zone reads it from the
  database, after the hand over above made sure everything is written.
- The loginserver's health check (`/probes/healthcheck`), which ends a stand-alone `rust-login` that
  does not answer its own login, only reports here: it must not end world and the zones.

## Tests

`cargo test -p rust-server` needs no database: `tests/host.rs` runs a real world (offline) and real zone
threads on local ports and checks that the spares connect over the in-memory link, that world boots a zone
in one and the host replaces it, that a panic in one zone leaves the others running and is replaced, that
static zones come back, that `max_zones` and the start holdoff are kept, and that shutdown stops everything.
The unit tests cover the save queue outliving a zone thread that panics (`saves.rs`) and a service being
started again after a failed start and after a panic, and stopped with its tasks (`services.rs`).
The content cache, the item pool, the shared queue and the hand over are tested in `crates/zone`
(`host.rs`, `item_data.rs`, `writer.rs`, `client_process.rs`; the database parts need `EQEMU_SERVER_DIR`).

Run by hand against a MariaDB with a generated, empty schema: world, three zones, the loginserver, the
chat server and QueryServ came up in one process, world registered with the loginserver, the chat server
and QueryServ connected to world, and SIGTERM shut everything down in order.

It has since been run on Linux arm64 with real clients.

## Server forks

`rust_server::run(dir, Hooks { world, zone })` is the whole program; a fork passes its own
`rust_world::Hooks` and `rust_zone::Hooks`, as it does to the two separate programs.
