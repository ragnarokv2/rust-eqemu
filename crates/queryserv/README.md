# rust-queryserv

A port of EQEmu's `queryserv.exe` to Rust. The spec is the C++ in EQEmu `main` (2026-11-17). It is
live-tested (player event rows from a GM command, zoning and speech).

## Run it in place of queryserv.exe

It can also run as a thread of `rust-server` (the whole server in one process; `run_hosted` in `src/lib.rs`):
see [crates/server/README.md](../server/README.md). `src/main.rs` only starts the library.

```
cd <the repository folder>
cargo build --release -p rust-queryserv
target\release\rust-queryserv.exe <server folder>
```

The argument is the server directory or the `eqemu_config.json` path. It defaults to the current folder.

## What it does (same as the C++)

- **Zone link (server):** listens on `server.queryserver.port` (default 9500) and speaks plaintext servertalk.
  It answers hello, accepts a handshake when the credentials equal `server.world.key`, and routes only
  connections that identify as `Zone`. Each new zone gets `ServerOP_SendPlayerEventSettings`.
- **World link (client):** connects to `server.world.tcp` as `QueryServ` with the downgrade handshake,
  and reconnects every 100 ms.
- `ServerOP_PlayerEvent` (zone): decodes the cereal-binary `PlayerEventContainer` and queues the log row.
  Every `Logging:BatchPlayerEventProcessIntervalSeconds`, or once the queue reaches `ChunkSize`, it writes
  `player_event_logs` with one InsertMany. When `etl_enabled` is set it also writes the ETL tables
  (loot_items, merchant_sell/purchase, npc_handin(+entries), trade(+entries), speech, killed_npc, aa_purchase).
  `event_data` is read exactly as cereal's JSON loader reads it, quirks included. One example: zero augments
  are left out of the JSON, so loading stops there and the fields after them come out as zero.
- Startup `Init`: deletes settings rows for unimplemented events and REPLACEs the missing ones. When
  `Logging:PlayerEventsQSProcess` is on, it also loads the ETL next ids (`SHOW TABLE STATUS`) and runs
  retention truncation, which then repeats hourly.
- `ServerOP_QueryServGeneric` / LFGuild (world): all six sub-ops, the `lfguild` rows, and the replies
  (`ServerOP_QueryServGeneric`, `ServerOP_LFGuildUpdate`) byte for byte, including the declared sizes.
  Entries expire every 60 s.
- `ServerOP_QSSendQuery` (world): runs the relayed SQL text.
- `ServerOP_ServerReloadRequest` type Logs: reloads the player event settings and resends them to all zones.
- Rules come from the main database (`default` rule set, then `variables.RuleSet` on top), as `RuleManager` does.

The SQL is built as text, exactly as the C++ repositories build it (`Strings::Escape`, `std::to_string`,
`FROM_UNIXTIME(..|null)`). Unit tests compare it against the strings the C++ would produce.

## Deliberate differences

- LFGuild SQL escapes names and comments. The C++ formats them raw, so a `'` breaks the query or injects SQL.
- LFGuild expiry removes expired entries from memory. In the C++ an `if` with no body means they are only
  erased when the DELETE fails.
- Malformed or truncated packets are logged and dropped. The C++ reads past the buffer.
- Frames larger than 16 MiB drop the peer.

## Skipped

- Discord webhooks for player events in queryserv itself (in upstream 1d9cb5c and this workspace, Discord
  player-event webhooks run in UCS: see [crates/ucs/README.md](../ucs/README.md)).
- The legacy (pre-servertalk) world protocol detection on the zone port and the database ping timer
  (neither is in upstream 1d9cb5c; the pool reconnects on its own).
- The batch queue is not flushed on Ctrl-C (the C++ doesn't flush it either).

## Tests

`cargo test` runs the unit tests (struct layouts and sizes, the SQL each path writes, reply packets, and
malformed input) and an integration test. In that test a fake world and fake zones talk to the server over
localhost on ephemeral ports. Every write goes to `zz_rustqs_*` copies (`CREATE TABLE ... LIKE`), which are
dropped afterwards, even on failure. The integration test skips if the database is unreachable. Table-name
overrides exist only under `cfg(test)`.

## Borrowed code

The servertalk framing (`FrameReader`, `frame`, `message`, `parse_message`, `parse_handshake`), first copied
from the loginserver, is now the shared `eq-servertalk` crate (re-exported by `src/wire.rs`), together with
the handshake credential check and the socket writer task. The scratch-table test harness pattern was copied
from the loginserver's `src/db.rs` and stays here.
