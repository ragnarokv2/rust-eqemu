# Documentation index

Repository documentation, grouped by purpose.

## Project

- Read the [rust-eqemu book](https://ragnarokv2.github.io/rust-eqemu/) for setup, architecture, contributor guides and generated status. [Build the book locally](book/README.md).
- [README.md](../README.md): What this is, what works, how to run it, build and test.
- [CONTRIBUTING.md](../CONTRIBUTING.md): This project ports the EQEmu server to Rust one program at a time, and the C++ is the spec.
- [AGENTS.md](../AGENTS.md): The commands CI runs and fails on before every push, and the rules for the generated ledger and the bot scenarios.

## Porting plan and status

- [PORTING_STATUS.md](../PORTING_STATUS.md): What is ported, what is not, and the limits of what is.
- [replacement-plan.md](replacement-plan.md): When rust-eqemu is a 100% replacement for the C++ server; the reference is upstream EQEmu 1d9cb5c, and every number is counted with the method named next to it.
- [bots-mercs-plan.md](bots-mercs-plan.md): State of the server bot and mercenary port, and what differs from the C++.
- [adr/](adr): Design decisions that span crates.
- [ledger/README.md](ledger/README.md): The generated replacement ledger, one row per upstream unit in one file per inventory, written by `cargo run -p eq-ledger -- write`.

## Extending

- [forking.md](forking.md): How a custom server keeps its own rules, formulas, packet extensions and hooks in a separate Cargo workspace, without forking rust-eqemu.
- [modding.md](modding.md): How a server owner changes the server without rebuilding it: quests, Lua mods, rules, database content, `#reload`, and the `quest-check` script checker.

- [plugins.md](plugins.md): Plugins that change the server's behaviour.
- [extension-points.md](extension-points.md): The traits and hooks a fork overrides.

## Running a server

- [book/src/quick-start.md](book/src/quick-start.md): First start, separate programs and client settings.
- [metrics.md](metrics.md): Prometheus page and `#perf`.
- [event-feed.md](event-feed.md): Player events as a live HTTP feed.
- [bazaar-pages.md](bazaar-pages.md): Read-only JSON of bazaar listings, buy lines and sales.
- [hot-reload.md](hot-reload.md): What reloads without a restart.
- [SAVE_SAFETY.md](SAVE_SAFETY.md): Which saves can lose or double items, coins or points when the database fails or the server is killed, and their state.
- [content-audit.md](content-audit.md): `eq-devtools content-audit`, a read-only check of a server's database and maps for broken content.

## Per crate

- [crates/eq-bot/README.md](../crates/eq-bot/README.md): A headless RoF2 client for testing EQEmu servers: the Rust ports in this repo, and the vanilla upstream C++ servers for differential parity tests.
- [crates/eq-bot/DIFF.md](../crates/eq-bot/DIFF.md): The differential harness, which runs one bot scenario against the vanilla upstream C++ servers and the Rust servers and compares what the bot received and the database rows written.
- [crates/eq-bot/COMPARE.md](../crates/eq-bot/COMPARE.md): The C++ and the Rust servers under the same bot load, one after the other: step latencies, failures, memory, CPU time and crashes side by side.
- [crates/eq-quest-lua/README.md](../crates/eq-quest-lua/README.md): The Lua quest engine of EQEmu's zone (upstream 1d9cb5c) on mlua with a vendored LuaJIT; Lua is the only quest interface.
- [crates/eq-rof2/README.md](../crates/eq-rof2/README.md): A port of EQEmu's RoF2 client patch layer, which converts the server's internal packet structs to the RoF2 wire format and back.
- [crates/loginserver/README.md](../crates/loginserver/README.md): A port of EQEmu's loginserver (`rust-login`) to Rust, with the C++ source as the spec.
- [crates/queryserv/README.md](../crates/queryserv/README.md): A port of EQEmu's `queryserv.exe` (`rust-queryserv`) to Rust, specified by the C++ in EQEmu `main` (2026-11-17).
- [crates/server/README.md](../crates/server/README.md): The whole server in one process: world, every zone, the chat server (ucs), QueryServ and, when the server folder has a `login.json`, the loginserver.
- [crates/ucs/README.md](../crates/ucs/README.md): A port of EQEmu's UCS (chat channels and mail for EverQuest clients) to Rust, a drop-in for `ucs.exe`.
- [crates/world/README.md](../crates/world/README.md): A drop-in for EQEmu's `world.exe` (upstream 1d9cb5c); what is ported and what is not is in the world section of PORTING_STATUS.md.
- [crates/zone/README.md](../crates/zone/README.md): A port of EQEmu's `zone.exe` (vanilla upstream 1d9cb5c, RoF2 clients only).
