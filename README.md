# rust-eqemu

A port of the [EQEmu](https://github.com/EQEmu/EQEmu) server to Rust, for Rain of Fear 2 (RoF2) clients.
The reference is upstream EQEmu at `1d9cb5c`: same ports, same database, same config files. Each program can
replace its C++ program on its own, or `rust-server` runs the whole server in one process.

[Documentation](https://ragnarokv2.github.io/rust-eqemu/)

## What works

It has been played on with real clients on Linux arm64 ([what was tried](PORTING_STATUS.md)).

| C++ program | Rust program | Crate |
|---|---|---|
| `world.exe` | `rust-world` | `crates/world` |
| `zone.exe` | `rust-zone` | `crates/zone` |
| `loginserver.exe` | `rust-login` (also accepts Titanium and Larion logins) | `crates/loginserver` |
| `ucs.exe` | `rust-ucs` | `crates/ucs` |
| `queryserv.exe` | `rust-queryserv` | `crates/queryserv` |
| `eqlaunch.exe` | `eqlaunch` | `crates/tools` |
| `shared_memory.exe` | `shared_memory` | `crates/tools` |
| (none) | `rust-server`, all of the above but `shared_memory` in one process | `crates/server` |

- Quests are Lua.
- Server bots and mercenaries are ported. They are off unless the rules `Bots:Enabled` and `Mercs:AllowMercs`
  are on. They have bot scenarios and unit tests, but no comparison against the C++
  ([state and differences](docs/bots-mercs-plan.md)).
- World runs pending database updates when it starts.
- Added on top of the C++: [metrics](docs/metrics.md), an [event feed](docs/event-feed.md) and
  [bazaar pages](docs/bazaar-pages.md) (all off until a port is set), [hot reload](docs/hot-reload.md) and
  [extension points for forks](docs/extension-points.md).

How far this is checked:

- The [replacement ledger](docs/ledger/README.md) has one row per upstream opcode, GM command, quest event,
  Lua name, spell effect, rule, function, table and database update. In scope, none is missing. It checks
  that a name is in the Rust source, not that it behaves like the C++.
- Behaviour is checked by unit tests, C++ oracles, a headless client (`crates/eq-bot`), some C++ against
  Rust comparisons, and live tests with a real client.
- [PORTING_STATUS.md](PORTING_STATUS.md) records the live tests, and the limits and differences of each part.
  Read it before you pick something to work on.

## What does not

- Perl quests. They have to be converted to Lua.
- Zones for clients other than RoF2.
- Five of the upstream developer tools ([list](docs/ledger/dev-tools.tsv), rows marked `missing`).
- `#gearup` and `#door` do not download SQL while the server runs. This is on purpose.
- Not covered by the recorded live tests: shared tasks, expeditions, doors, resurrection, the bazaar, barter,
  sending parcels, PvP flags, LDoN adventures, evolving items, player skills, bots and mercenaries.
- macOS is not built or tested.

## Run it

You need an EQEmu server folder (`eqemu_config.json`, opcode files, maps, quests) and a MariaDB with an
EQEmu database. Stop any C++ programs that hold the same ports. The [quick start](docs/book/src/quick-start.md)
also covers separate processes and the client settings.

Linux (needs [rustup](https://rustup.rs), a C compiler and make):

```sh
cargo build --release --workspace
cd /path/to/server-folder
/path/to/rust-eqemu/target/release/rust-server
```

Windows x64 (needs rustup and the Visual Studio C++ build tools; use an "x64 Native Tools" prompt):

```bat
cargo build --release --workspace
cd C:\path\to\server-folder
C:\path\to\rust-eqemu\target\release\rust-server.exe
```

`rust-server` starts world, the zones, chat and QueryServ, and the loginserver when the folder has a
`login.json`. [Its settings and limits](crates/server/README.md).

Linux arm64 builds of the separate programs (not `rust-server` or `eqlaunch`) are on the
[releases page](https://github.com/ragnarokv2/rust-eqemu/releases). There is also a [Dockerfile](Dockerfile);
its first lines give the commands.

## Run in place of the C++ programs

Each program binds the same ports as the C++ one and runs from the server folder. On Windows add `.exe`.

| C++ | Rust |
|---|---|
| `loginserver` | `rust-login [server folder]` |
| `ucs` | `rust-ucs [--config eqemu_config.json] [--opcodes mail_opcodes.conf]` |
| `queryserv` | `rust-queryserv [server folder]` |
| `world` | `rust-world [server folder]` |
| `eqlaunch <name>` | `eqlaunch <launcher name>` |
| `zone [zone[:port] [launcher [instance]]]` | `rust-zone [zone[:port] [launcher [instance]]]` |
| `shared_memory` | `shared_memory [items] [spells] [-hotfix=<name>] [--shared-dir=<path>]` |

## Build and test

`rust-toolchain.toml` pins the Rust version. CI runs on Ubuntu 24.04 arm64. Before a push:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p eq-ledger -- check
.github/check-doc-links.py
```

On Windows the build needs the "x64 Native Tools" prompt for LuaJIT. If it fails with
`'minilua' is not recognized`, unset `NoDefaultCurrentDirectoryInExePath`. An LNK4098 warning is harmless.

Tests that need a server skip without one. They work on `zz_*` copies of tables.

| Variable | What it is |
|---|---|
| `EQEMU_SERVER_DIR` | a server folder with a reachable database |
| `EQEMU_REQUIRE_SERVER` | `1`: fail instead of skip |
| `EQEMU_CPP_DIR` | the upstream source tree, for the table header comparison |
| `EQEMU_UPSTREAM_SHARED_MEMORY` | upstream `shared_memory.exe`, for the file comparison |
| `EQBOT_CPP_BIN`, `EQBOT_CPP_SRC` | upstream binaries and source, for the [C++ comparison](crates/eq-bot/DIFF.md) |
| `EQBOT_DIFF_OUT`, `EQBOT_DIFF_DUMP` | optional report and packet folders of that comparison |

Config keys that only the Rust programs read:

- `general.bind_address`, `server.world.bind_address`, `server.zones.bind_address`,
  `server.ucs.bind_address`, `server.queryserver.bind_address`: default all interfaces.
- `general.max_sessions_per_address`, `server.world.max_sessions_per_address`: default 1024. Raise it when
  a proxy gives every player the same address.
- `server.database.pool_min` (10), `pool_max` (100), `pool_idle_seconds` (120): the zone
  database pool. A zone inside `rust-server` keeps 1 connection and drops idle ones after 10 s instead.

## Guides

| Subject | Page |
|---|---|
| Setup, architecture, status | [the book](https://ragnarokv2.github.io/rust-eqemu/) |
| Change a server without rebuilding | [modding](docs/modding.md), [plugins](docs/plugins.md) |
| Custom servers on top of this one | [forking](docs/forking.md), [extension points](docs/extension-points.md) |
| Check a database and maps | [content audit](docs/content-audit.md) |
| Everything else | [documentation index](docs/README.md) |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md). The C++ is the spec. Licence:
GPL-3.0-or-later, the same as EQEmu, since this is a port of its code ([LICENSE.md](LICENSE.md)).
