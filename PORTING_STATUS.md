# Porting status: EQEmu to Rust

What is ported, what is not, and the limits of what is. Updated as each piece lands.
Upstream reference: EQEmu main (2026-11-17). The local server is built from
`C:\eqdev\NMS-Release\Release-NMS-Server`, which differs from upstream (items, spells, servertalk).

## Not ported yet

| Component | C++ size | State |
|---|---|---|
| world | 23k lines | Next. The RoF2 packet layer and the database layer it needs are ported. |
| zone (the game) | 350k lines | Not started. Includes the Perl (30k) and Lua (41k) quest engines. |
| Perl quest engine | 30k lines + 4,106 quest files | No good Rust embedding: Perl quests need converting to Lua, or a C bridge. |
| Lua quest engine | 41k lines + 3,997 quest files | Not started; `mlua` with LuaJIT is the planned route. |
| Other client versions (Titanium, SoF, SoD, UF, RoF, Larion patches) | rest of the 68k | Not planned: RoF2 only. The loginserver still accepts Titanium and Larion logins. |
| Database tables missing from the local schema | 41 C++ headers | Not generated: 26 `bot_*`, 12 `merc_*`, 3 `account_character_set*` (not in `peq`); `launcher` has no integer key (the C++ skips it too). The other 223 are ported (`crates/eq-db-repos`). |
| Hand-written repository extensions | 71 files, 235 methods | 9 files / 29 methods ported (the tables the ports use); 62 files / about 206 methods remain. |
| EQEmu log system (`logsys_categories`, file logs, log reload) | - | Not ported anywhere: every Rust program logs to stdout. |
| Discord webhooks + player event formatter | 1,374 lines | Not ported (queryserv, ucs). |
| `utils/` (map tools, scripts, combat sim) | 28k lines | Not planned. |
| Spire / web admin integration | - | Not checked. |
| Linux / macOS | - | Not built or tested: developed on Windows x64; `eqlaunch` and `shared_memory` use Windows APIs (process launch, named mutexes, mapped files). CI runs on Windows only. |

## Ported: limits and differences

### loginserver (`crates/loginserver`) - live tested 2026-11-29 (RoF2 login to world)
- Not ported: LSPX / external loginserver (its web route always answers "Credentials invalid!"),
  the command-handler CLI (account management), legacy servertalk worlds, writing default opcode
  files when one is missing (refuses to start instead).
- Token login: fails like the C++ (the C++ never implemented it).
- Kept C++ bug: after an old password hash is upgraded, the account is saved again with the old hash.
- Fixed vs C++: the healthcheck works (the C++ one never connects); malformed packets are dropped
  instead of read past the end.
- Not live-tested: Titanium login, account auto-creation, password-hash upgrade, web API.
- Least certain: nothing left after the RoF2 live test; Titanium/Larion byte layouts unverified.
- **Live bug (2026-11-29), world link:** after an hour or two the C++ world's end of the 5998 link
  was gone (netstat: only the loginserver's half, still ESTABLISHED), world.exe did not reconnect, and
  the loginserver kept the world listed and sent each play request (sequence 5..35) into the link with
  no answer; the client showed "unknown error". Logs had no timestamps.
  - Compared with the C++: world and loginserver send no keepalive on this link (no ServerOP_KeepAlive,
    no SO_KEEPALIVE); the C++ removes a world only when its TCPConnection disconnects (EOF, read error
    or a failed uv_write); a play request for a world that is not listed is only logged ("invalid id"),
    and the client gets no reply. The Rust already removed a world on EOF and read errors, but a failed
    write only stopped the writer task: the world stayed listed and later sends were dropped silently.
    The world's first frames could also reach the event loop before its `TcpOpen` (and be dropped).
  - Fixed: a write error now ends the connection and removes the world like the C++; dropping a world
    closes its socket through the writer (no task abort); `TcpOpen` is queued before reading starts; the
    removal log says why (closed by world, read/write error, duplicate, bad handshake); every log line
    has a `[YYYY-MM-DD HH:MM:SS]` local-time stamp (UTC off Windows); each forwarded play request logs
    how long ago that world last sent LSStatus (a C++ world sends it every 15 s). Tests: a fake world
    that registers, then closes (FIN) or resets (linger 0), is removed and a following play request
    sends nothing; a world the loginserver drops sees its socket close. The old build also handled
    the FIN and reset cases, so the tests pin the C++ behavior but do not reproduce the live state.
  - Still unexplained: why world.exe lost its end without reconnecting. An ESTABLISHED half on loopback
    means no FIN or RST ever arrived, and 30 play requests got no RST, so a TCP endpoint was still
    accepting the data. A dead world socket would have reset the link and removed the world (old build
    included). The C++ loginserver would have shown the same silence here. The new status-age log line
    tells next time whether world was still sending (link alive, world not answering) or had gone quiet.

### ucs (`crates/ucs`) - live tested 2026-11-29 (chat login, channel join and message)
- Not ported: Discord (`ServerOP_PlayerEvent`, `ServerOP_DiscordWebhookMessage` logged and dropped);
  log settings / "reload logs" does nothing.
- Kept C++ bugs: `setmessagestatus` does not check mail ownership (any client can mark or delete any
  mail id); a password on a temporary channel saves it to `chatchannels`; mail notifications need the
  exact name capitalisation.
- Fixed vs C++: values are bound as SQL parameters; overlong inputs are truncated or ignored.
- Config: `files.mail_opcodes` is empty locally, so it reads `assets/opcodes/mail_opcodes.conf`.
- Not live-tested: mail; item-link conversion for older clients; packet loss; non-ASCII text.

### queryserv (`crates/queryserv`) - live tested 2026-11-29 (GM command, zoning, speech rows)
- Not ported: Discord webhooks, `logsys_categories` sync, file logging, old-protocol world detection
  on the zone port, the database ping timer.
- Kept C++ quirk: a trade/loot event that omits empty augment slots stops parsing there (detail rows
  mostly zero after the first missing field).
- Fixed vs C++: LFGuild name/comment escaped (C++ is injectable); expired LFGuild entries are removed
  (C++ only removes them when the DELETE fails); frames over 16 MiB drop the connection.
- Not live-tested: ETL detail rows (loot, trade, merchant, hand-in), LFGuild replies in zone,
  non-ASCII text (mysql_async is utf8mb4).

### eqlaunch (`crates/tools`) - live tested 2026-11-29 (started the 5 dynamic zones)
- Not ported: database log settings, file logging.
- Fixed vs C++: no call into a deleted zone object when a process dies; 16 MB frame cap; the zone log
  is opened with normal buffering.
- Not live-tested: restarting a crashed zone, stop/restart from world.

### shared_memory (`crates/tools`) - live tested 2026-11-29 (byte-identical items and spells)
- Layouts come from `C:\eqdev\server\zone.pdb` (MSVC x64). Changing `item_data.h` or `spdat.h` and
  rebuilding zone means regenerating `layout.rs` (`tools/pdbdump`, `tools/genlayout.py`).
- Not ported: the UPDATE that blanks `hotfix_name` when it equals `hotfix_` (logged only); content
  flags / expansion loading (only affects a log line); C++ float-parser edge cases (hex floats,
  underflow) that do not occur in the data.
- Out-of-range writes are skipped instead of corrupting memory.
- Extra flag: `--shared-dir=PATH`.

### database layer (`crates/eq-db-repos`, generator `crates/eqdb-gen`)
- 223 tables generated from the live schema with the C++ generator's type rules and full method set
  (FindOne, GetWhere, InsertOne/Many, UpdateOne, DeleteOne/Where, Count, ReplaceOne/Many, ...).
  Regenerate from the workspace root: `cargo run -p eqdb-gen`.
- Differences: methods return `Result`; FindOne/DeleteOne take the key's own type; writes bind values
  (`Stmt::to_cpp_text()` gives the C++ text); InsertMany/ReplaceMany split above 65,535 values;
  reserved-word columns (`from`, `to`, `mod`) are quoted (the C++ SQL for `mail` and
  `faction_list_mod` is a syntax error); 4 extension methods escaped that the C++ pastes raw.
- Kept C++ behavior: the key is the first integer primary-key column (`rule_values` UpdateOne/DeleteOne
  act on the whole ruleset); InsertOne returns 0 for tables without auto-increment; insert id cut to
  32 bits; `decimal` is f32; datetime as UNIX time (NULL = -1).
- 6 C++ headers are out of date with the live schema (account, character_data, character_pet_name,
  player_event_npc_handin_entries, sharedbank, spell_buckets): the Rust follows the live schema.
- Uncertain: charset is latin1 (the C++ client library default, not observed live), set through
  mysql_async `setup` so pooled connections keep it; floats are bound exactly where the C++ writes 6
  decimals; zero bytes and blobs stored exactly (the C++ writes `x00` and does not escape blobs);
  `bit`, `set`, unsigned `double` mappings untested (not in the schema).
- `bugs` and `login_server_admins` cannot be inserted with default values (the C++ fails the same way).
- The existing ports (loginserver, ucs, queryserv, tools) still use their own hand-written SQL; switching
  them to this layer is not done.

### RoF2 packet layer (`crates/eq-rof2`) - not live-tested
- Ported from the public NMS-Release `common/patches/rof2.cpp` (with `rof2_ops.h`, `rof2_structs.h`,
  `eq_packet_structs.h`, `emu_oplist.h`, `utils/patches/patch_RoF2.conf`). All 113 ENCODEs and 70 DECODEs,
  `SerializeItem`, and the slot converters are ported. Struct layouts come from `zone.pdb`: 349 structs, with
  sizes and 2,803 field offsets checked against an MSVC compile of the public headers.
- Tested: 3,506 vectors recorded by a C++ oracle (the real rof2.cpp, linked against the server's
  `common.lib`) match byte for byte; random and truncated input never panics.
- Item packets carry `EQ::ItemInstance*` pointers, not bytes. The caller passes an `ItemResolver` in
  `Context` that maps those pointer values to `ItemInstance`s. A Rust world or zone has to supply it.
- Evolving items: the C++ sends 4 uninitialised stack bytes in `EvolvingItem_Struct`, and the Rust sends
  zeros. The oracle generates no evolving items, so that path has no vectors.
- `bool` fields of the emu structs are read and copied as `u8`. The vectors only use 0 and 1 (other values
  are undefined behaviour in the C++).
- `Context::now` stands in for `time(nullptr)` (OP_TaskDescription). The caller sets it, and the default is 0.
- An opcode with no `patch_RoF2.conf` line gets wire opcode 0, which is what the C++ stream sends.
- Not ported: `RoF2::Register` / `Reload` (stream identification and opcode-file reload) and the opcode
  bypass. Those belong to the stream layer that world and zone will need.
- Server forks: opcodes and handlers that a server fork adds live in that fork's own
  extension crate, which registers them through `eq_rof2::register`. None of them are in this crate.

### shared crates
- `eq-stream`: no XOR or compression encode passes (the loginserver and ucs use none; world/zone
  will need them).
- `eq-servertalk`: framing, handshake and hello only. No keepalives: the C++ world<->loginserver
  link and the C++ queryserv have none; ucs and eqlaunch handle ServerOP_KeepAlive in their own loops. The writer
  task returns its write error, so a caller can drop the peer as the C++ does. Each program keeps its own connection loop, config reader and database setup, because
  they differ.

## Upstream C++ bugs found while porting (worth reporting upstream)
- queryserv: LFGuild name/comment SQL injection.
- queryserv: expired LFGuild entries only removed when the DELETE fails.
- ucs: mail status changes do not check ownership.
- loginserver: password-hash upgrade is undone by a later save; the healthcheck never connects.
- eqlaunch: a dead zone process can call into a deleted zone object.
