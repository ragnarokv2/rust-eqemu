# Architecture

| Crate or component | Responsibility |
| --- | --- |
| [`rust-login`](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/loginserver/README.md) | Accounts, login, and the server list. |
| [`rust-world`](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/world/README.md) | Character selection, zone assignment, world-wide services and the servertalk hub. |
| [`rust-zone`](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/zone/README.md) | Zone state, client packets, gameplay, NPCs and character persistence. |
| [`rust-ucs`](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/ucs/README.md) and [`rust-queryserv`](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/queryserv/README.md) | Chat and mail, and player-event processing. |
| [`rust-server`](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/server/README.md) and [`eqemu-tools`](https://github.com/ragnarokv2/rust-eqemu/tree/main/crates/tools) | Single-process host, plus the standalone zone launcher and shared-memory builder. |
| `eq-stream`, `eq-servertalk` and [`eq-rof2`](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/eq-rof2/README.md) | Reliable client UDP streams, server-to-server frames, and RoF2 packet translation. |
| `eq-db-repos`, `eqdb-gen` and `eq-db-update` | Database repositories, their generator and the schema-update runner. |
| `eq-map`, `eq-formulas`, `eq-log` and `eq-metrics` | Geometry and navigation, game calculations, logging and instrumentation. |
| `eq-events` and `eq-devtools` | Live HTTP/SSE player event feed and developer utilities. |
| [`eq-quest-lua`](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/eq-quest-lua/README.md), [`eq-bot`](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/eq-bot/README.md) and [`eq-ledger`](https://github.com/ragnarokv2/rust-eqemu/blob/main/docs/ledger/README.md) | Lua quests, a headless test client, and the replacement ledger. |

For crate APIs, generate and open [rustdoc with Cargo](https://doc.rust-lang.org/cargo/commands/cargo-doc.html). For example, `cargo doc -p rust-zone --no-deps --open` opens the zone API from your checkout. The [repository documentation index](https://github.com/ragnarokv2/rust-eqemu/blob/main/docs/README.md) links to more crate guides.

## Zone loop and persistence

A zone runs its game loop on a dedicated thread. It handles incoming packets and world messages, drives timers and advances gameplay such as movement, AI and combat. Most character saves go through a write-behind queue so routine database writes can happen off the tick. The single-process host shares one queue across zones and coordinates zoning so the arriving zone reads after the departing zone’s final save. [Zone internals](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/zone/README.md) · [Host internals](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/server/README.md#how-it-works)

## World and zone

World accepts zone registrations, assigns boot requests and relays messages between services. Standalone zones connect to its TCP servertalk listener. Hosted zones carry the same frame protocol over in-memory channels. Clients still connect to the zone’s UDP socket. [World networking](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/world/README.md#run)

## Quests

The zone drives an mlua engine with vendored LuaJIT on its own thread through `QuestHost`. Scripts are found under `server.directories.quests` (default `quests/`). NPC scripts can match an ID or name, with instance-version and zone paths searched before global matches. Player, zone, item, spell and encounter scripts each have their own lookup rules. The engine dispatches events to local, global and encounter handlers. [Lua engine and script discovery](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/eq-quest-lua/README.md#details)
