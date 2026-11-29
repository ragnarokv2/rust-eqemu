# rust-queryserv (spike)

A throwaway port of EQEmu's `queryserv.exe` to Rust, written to show what porting the server is like.
The spec was the C++ in EQEmu `main` (2026-11-17). The local NMS server source
(`C:\eqdev\NMS-Release\Release-NMS-Server`) matches it apart from license headers.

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

- Discord webhooks for player events (`DiscordManager::QueuePlayerEventMessage`, plus 1,400 lines of formatter).
- EQEmuLogSys: syncing the `logsys_categories` table and file logs. This program logs to stdout; world does
  the same `logsys_categories` sync on boot.
- The legacy (pre-servertalk) world protocol detection on the zone port, and the database ping timer
  (the pool reconnects instead).
- The batch queue is not flushed on Ctrl-C (the C++ doesn't flush it either).

## Run it in place of queryserv.exe

```
cd C:\eqdev\rust-eqemu
cargo build --release -p rust-queryserv
C:\eqdev\rust-eqemu\target\release\rust-queryserv.exe C:\eqdev\server
```

The argument is the server directory or the `eqemu_config.json` path. It defaults to `C:\eqdev\server`.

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
