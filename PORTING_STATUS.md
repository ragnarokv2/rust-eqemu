# Porting status: EQEmu to Rust

What is ported, what is not, and the limits of what is. Updated as each piece lands.
Upstream reference: EQEmu main (2026-11-17). The local server is built from
`C:\eqdev\NMS-Release\Release-NMS-Server`, which differs from upstream (items, spells, servertalk).

## Not ported yet

| Component | C++ size | State |
|---|---|---|
| world | 23k lines | Next. Needs the RoF2 packet layer and the database layer. |
| zone (the game) | 350k lines | Not started. Includes the Perl (30k) and Lua (41k) quest engines. |
| Perl quest engine | 30k lines + 4,106 quest files | No good Rust embedding: Perl quests need converting to Lua, or a C bridge. |
| Lua quest engine | 41k lines + 3,997 quest files | Not started; `mlua` with LuaJIT is the planned route. |
| RoF2 packet layer (`common/patches/rof2.cpp`) | about 6k of 68k patch lines | In progress (`C:\eqdev\rust-rof2`). |
| Other client versions (Titanium, SoF, SoD, UF, RoF, Larion patches) | rest of the 68k | Not planned: RoF2 only. The loginserver still accepts Titanium and Larion logins. |
| Generated database code (`common/repositories`) | 153k lines | In progress (`C:\eqdev\rust-eqdb`, 223 tables generated). |
| Hand-written repository extensions | many | Only the ones the existing ports use are planned. |
| EQEmu log system (`logsys_categories`, file logs, log reload) | - | Not ported anywhere: every Rust program logs to stdout. |
| Discord webhooks + player event formatter | 1,374 lines | Not ported (queryserv, ucs). |
| `utils/` (map tools, scripts, combat sim) | 28k lines | Not planned. |
| Spire / web admin integration | - | Not checked. |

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

### shared crates
- `eq-stream`: no XOR or compression encode passes (the loginserver and ucs use none; world/zone
  will need them).
- `eq-servertalk`: framing, handshake and hello only. No keepalives (none of the ported programs
  sent them). Each program keeps its own connection loop, config reader and database setup, because
  they differ.

## Upstream C++ bugs found while porting (worth reporting upstream)
- queryserv: LFGuild name/comment SQL injection.
- queryserv: expired LFGuild entries only removed when the DELETE fails.
- ucs: mail status changes do not check ownership.
- loginserver: password-hash upgrade is undone by a later save; the healthcheck never connects.
- eqlaunch: a dead zone process can call into a deleted zone object.
