# Contributing

This project ports the EQEmu server to Rust one program at a time. The C++ is the spec: a port should
behave exactly like the program it replaces, so it can be swapped in on a real server.

## Before you start

- Read [PORTING_STATUS.md](PORTING_STATUS.md) and [docs/ledger/README.md](docs/ledger/README.md): what is ported, what is not, and the known limits.
- Pick an open item from `PORTING_STATUS.md` or `docs/ledger/` (bots, mercenaries, Perl quests and non-RoF2 clients are out of scope), or open an issue describing what you want to port or fix, so work is not done twice.
- The upstream C++ is at https://github.com/EQEmu/EQEmu. Name the commit or tree you ported from in
  your pull request; servers built from forks (with their own item or servertalk changes) can differ.

## Rules for a port

1. **Keep the C++ behavior, bugs included.** Port a bug as it is and list it in PORTING_STATUS.md under
   "Kept C++ bugs". Fix it in a separate pull request, so a port and a behavior change are never mixed.
   Exceptions are crashes and security holes (out-of-bounds reads, SQL injection): fix those in the
   port and list them under "Fixed vs C++".
2. **Every network input is untrusted.** Clients and other servers can send anything: no `unwrap`,
   indexing past a buffer or `panic!` on packet data. Malformed input is logged and dropped.
3. **Pin behavior to the C++ in tests.** Packet layouts and sizes against the C++ structs, the exact
   SQL a path writes, and the bytes a reply contains. Say in the test where the expected values came
   from (the C++ source, a harness built from it, or captured traffic).
4. **Database tests never write to real tables.** Create `zz_<crate>_*` copies (`CREATE TABLE ... LIKE`),
   use them, and drop them even when the test fails. Table-name overrides are test-only.
5. **Tests must pass without a server.** A test that needs `EQEMU_SERVER_DIR` or a database skips
   itself with a message when they are missing, so CI and contributors without a server stay green.
6. **Never bind the ports a server uses** in tests (5998, 5999, 6000, 7778, 9000, 9001, 9500, 15900, 7000-7100): use
   ephemeral ports.
7. **Update PORTING_STATUS.md** in the same pull request: what you ported, what you skipped, where it
   differs from the C++, and what is not live-tested yet. If it changes what the README says is ported
   or not ported, update the README too.

## Checks

Run the `fmt`, `clippy`, `test` and `eq-ledger -- check` commands from [Build and test](README.md#build-and-test) and
`.github/check-lint-ratchet.py` before opening a pull request; CI runs the same (see [AGENTS.md](AGENTS.md) for the lint
and ledger rules).

The compiler is pinned in `rust-toolchain.toml`. Raise it after each Rust release (every six weeks) in its own
pull request: change `channel`, fix what the new clippy finds, and CI must pass.

Building the zone needs the MSVC build tools (its Lua engine compiles a vendored LuaJIT); see "Build and
test" in the README.

Tests bind and connect to 127.0.0.1 only (a test that binds 0.0.0.0 triggers a Windows Firewall prompt
for every rebuilt binary). Every program has one optional bind address, default all interfaces as in C++ (the config keys are listed
under [Build and test](README.md#build-and-test)). A test that starts a
program, or a config one reads (eqlaunch-started zones read the same file), sets it to `127.0.0.1`.

If you have an EQEmu server, also run the tests with `EQEMU_SERVER_DIR` set, and live-test your port
in place of the C++ program (see the README). Say in the pull request what you tested live.

### The all-zones sweep (before a release)

`itest_sweep::sweep_all_zones` boots every zone of your database one after another on scratch
copies (`zz_rustzone_sweep_*` tables; the real tables are only read) and loads every quest script of
every NPC type that spawns, reporting boot failures, panics, timeouts and Lua load errors per zone.
It is ignored by default (about 15 minutes in release, 3 GB of RAM, a reachable database):

```
EQEMU_SERVER_DIR=<server folder> SWEEP_OUT=sweep.md   cargo test --release -p rust-zone --lib sweep_all_zones -- --ignored --nocapture
```

`SWEEP_ONLY=zone1,zone2` runs those zones only, `SWEEP_LIMIT=n` the first n, `SWEEP_TRACE=1` prints
the zone log as it arrives (to find where a zone hangs), and `SWEEP_EXERCISE=1` exercises NPC hail,
hand-in, attack and signal events on spawned NPCs. A Lua error that names a function the
script itself never defines, or one that is not in upstream's `lua_*.cpp`, is a quest script bug,
not a missing binding.

## Shared code

Reuse `eq-stream` (client UDP protocol), `eq-servertalk` (server-to-server TCP) and `eq-db-repos`
(database tables) instead of copying them. If one does not fit, extend it with an option whose default
keeps every existing caller's behavior.

## Licence

Contributions are GPL-3.0-or-later, the same as EQEmu (see [Contributing](README.md#contributing) in the
README and [LICENSE.md](LICENSE.md)).
