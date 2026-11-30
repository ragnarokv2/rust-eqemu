# Porting status: EQEmu to Rust

What is ported, what is not, and the limits of what is. Updated as each piece lands.
Upstream reference: EQEmu main (2026-11-17). The local server is built from
`C:\eqdev\NMS-Release\Release-NMS-Server`, which differs from upstream (items, spells, servertalk).

## Not ported yet

| Component | C++ size | State |
|---|---|---|
| world (the rest) | see the world section | Ported: the hub, loginserver link and RoF2 character select. Not ported: the parts listed under world below. |
| zone (the game) | 350k lines | Core started (`crates/zone`, see below): boot, zone-in, movement, camp, zoning, chat. No NPCs, items, spells, combat, quests. Includes the Perl (30k) and Lua (41k) quest engines. |
| world | 23k lines | Next. Needs the RoF2 packet layer and the database layer. |
| zone (the game) | 350k lines | Not started, except its geometry (`crates/eq-map`, below). Includes the Perl (30k) and Lua (41k) quest engines. |
| zone (the game) | 350k lines | Not started; its game formulas are in `crates/eq-formulas` (see below). Includes the Perl (30k) and Lua (41k) quest engines. |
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
  instead of read past the end; an auto-create insert that fails (a concurrent login for the same
  new name won it) only succeeds if this password verifies against the row in the database, so a
  login never writes its hash over another request's account (the C++ runs logins synchronously).
- Login packet password: raw bytes as the C++ (offset after the username's bytes, hashed as sent).
  Difference left: a non-ASCII username byte is looked up in MySQL as its UTF-8 form (the C++ sends
  the raw byte).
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
- Fixed vs C++: values are bound as SQL parameters; overlong inputs are truncated or ignored; at most
  4096 client UDP datagrams wait for the main loop (more are dropped and counted), so a flood while it
  awaits MySQL cannot exhaust memory.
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

### world (`crates/world`, `rust-world`) - live-tested 2026-11-29 (RoF2 login, character select, enter world into a C++ zone; with Rust loginserver, eqlaunch, queryserv, ucs and 5 C++ zones). Character creation live-tested too: a RoF2 client created a Human Warrior and entered West Freeport. Delete not live-tested yet
Ported from the public NMS-Release tree (`origin/main`), including NMS's public world changes
(multiclass via the `GestaltClasses` bucket with class stored as Bard, EoM character slot/set unlocks,
character sets, seasonal characters). Struct layouts are generated from `world.pdb`/`zone.pdb`
(`tools/regen_structs.sh`, compile-time size/offset asserts; field names checked against the public
headers with `tools/check_structs.py`); rule defaults from the public `ruletypes.h`.
- Ported: servertalk server (handshake with the shared key; Zone, Launcher, QueryServ, UCS; zone
  list, group-id ranges, auto zone ports, zone boot/assignment, `#zonestatus`, `#lock`, `#uptime`,
  world time, zone locks, server reloads relayed and staggered, shutdown timers); every relay case of
  `ZoneServer::HandleMessage` (groups, raids, tells with the tell queue, channels, emotes, voice
  macros, rez, ZoneToZone, client list and keepalives, who/friends/LFG/LFP, guild relays and guild
  tribute timers, spawn conditions, consent, bazaar/barter/parcels, QS/UCS relays); launchers
  (`launcher`/`launcher_zones`, dynamics, boot timer); the loginserver client (NewLSInfo, LSStatus
  every 15 s, UsertoWorldReq/Resp incl. legacy, LSClientAuth incl. legacy, fatal error, remote addr,
  account update, zone boot/sleep/info, player join/leave/zone change); client list entries (stale
  check, CheckAuth with account auto-create and `honorlsworldadmin`, per-IP limits/exemptions);
  RoF2 clients on UDP 9000 (eq-stream + stream identification by the RoF2 login signature, eq-rof2
  translation): login, guild list, LogServer, ApproveWorld, EnterWorld, ExpansionInfo, max chars,
  membership, character sets, char info (equipment, tints, binds repair, multiclass class pick),
  name approval and reservation, random names, char create request, character creation (SoF+
  validation against `char_create_combinations`, start zones, skills/languages, starting items,
  `SaveCharacterCreate` rows, GestaltClasses/seasonal buckets), delete (soft/hard), checksums,
  enter world (go home/tutorial checks, instances, group update, MOTD, mail key, chat server),
  zone auto-boot, IncomingClient, AcceptWorldEntrance, ZoneServerInfo/ZoneUnavail; boot cleanup
  (groups, raids, guild online, snapshots, trader/buyer, buckets, corpses, instances, timers).
- Fork hook: `World::create_hook` (`client::CreateHook`, default `AllowAll`) can refuse a character
  creation (race/class/deity/start zone); world then answers OP_ApproveName 0 like any failed create.
- Not ported: telnet console (world.cpp `console`, so tells to `*name` and console chat echo go
  nowhere), EQW/web interface and the HTTP API, AdventureManager (LDoN; adventure opcodes are
  dropped), SharedTaskManager (shared task opcodes dropped), world's DynamicZone cache (dz messages
  that only route to a character are handled, cache updates are broadcast unchanged, DzCreated /
  member status / bulk status / seconds-remaining are dropped, no expiry), world-side PlayerEventLogs
  (events are dropped unless `Logging:PlayerEventsQSProcess` sends them to queryserv), the world event
  scheduler, WorldContentService zone routing to static global instances, Titanium/SoF..RoF clients,
  the CLI commands, `UpdateOrphanedRules` / `UpdateInjectedRules` / `RestoreRuleNotes` (they would
  delete or rewrite rules this build does not know), auto database updates, the content database,
  `ZoneStateSpawns` purges, legacy (pre-servertalk) peers, log settings.
- Differences: items for char select and starting items are read from `items` instead of shared
  memory (no hotfix); the RoF2 opcode table is compiled into eq-rof2 (NMS-Release
  `patch_RoF2.conf`) instead of read from `assets/patches/`; starting items with no slot go to the
  first free general slot only (no bag fallback); instance expiry is checked as `start_time +
  duration` here; a second servertalk handshake on a connection is ignored.
- Kept C++ bugs: `LSBootUpdate(zone, true)` sends ServerOP_LSZoneBoot with instance 1 (boot timer and
  SendLSZones); `ServerOP_Motd` saves nothing (`SetRule("MOTD")` is not a rule); AcceptWorldEntrance
  falls through to ZoneToZone; BuyerMessaging falls into the unknown-opcode log; LFG matches' second
  pass skips the match filter; LFP matches copy 384 of 432 member bytes; char select
  rewrites binds 1-3 from home whenever there are fewer than 5; tint `UseTint` is the top byte of the
  colour; the zone-not-found path moves the character to arena but keeps its zone id; the random-name
  loop draws a new length each test; `BootDynamics(0)` stops every zone and keeps the count;
  `CheckBannedIPs` treats a failed query as banned; `EQLConfig` escapes `len & 0x3F` chars; guild
  tribute cost reads both levels from the second tribute.
- Fixed vs C++: every struct read is bounded (short packets are zero-padded instead of read past the
  end; `strcpy` of unterminated names is cut at the field); the loginserver name in
  GetAccountIDFromLSID is escaped; `%` in names is not a format string; an empty `launcher` row does
  not read row[0]; a ghosted launcher's link is not deleted under its live connection; material slots
  above 8 are ignored; packets shorter than the opcode are dropped; who/friends reply sizes are kept
  but never overrun; at most 4096 client UDP datagrams wait for the main loop (more are dropped and
  counted), so a flood while it awaits the database cannot exhaust memory.
- Not live-tested: everything. Tested with fakes: zones/launcher/UCS/loginserver over localhost TCP
  (`tests/servertalk_hub.rs`) and a RoF2 client over UDP through login, char select, create and enter
  world (`tests/client_flow.rs`, needs `EQEMU_SERVER_DIR` and the database; writes only
  `zz_rustworld_*` copies).

### zone core (`crates/zone`, `rust-zone`) - not live-tested
- Live-tested 2026-11-29: a RoF2 client went from a C++ zone into rust-zone (static qeynos2) through rust-world, walked, chatted (say, the UCS channel joins) and camped; character_data saved zone 2 and the camp position, and the currency row was unchanged. With rust-login, rust-world, rust-ucs, rust-queryserv and C++ zones alongside.
Ported from `NMS-Release origin/main` (public tree). What each C++ function became:

- **zone/main.cpp**: argument handling (`zone[:port] [launcher [instance]]`, `dynamic_*` = sleep),
  config, DB connect, `LoadRules`, `LoadVariables`, `ZoneStore::LoadZones`,
  `WorldContentService::SetExpansionContext/ReloadContentFlags`, the 32 ms loop, opening the client
  UDP port once the zone port is known (`EQStreamManagerInterfaceOptions(port, false,
  RuleB(Network, CompressZoneStream))` + the four resend rules), the stream identifier, ctrl-c.
  Not ported: items/spells shared memory (spells: `SPDAT_RECORDS` and `player_1` read from
  `spells_new`; item names from `items`), guilds, factions, titles, tributes, evolving items,
  profanity list, commands, bot commands, NPC scale, tasks, quest parsers and the plugin check,
  event scheduler, saylinks, websocket API, `UpdateWhoTimer` keepalive, DB ping, content database
  (multi-tenancy: content is read from `database`, logged).
- **zone/worldserver.cpp**: `Connect`/`OnConnected` (SetLaunchName, SetConnectInfo, SetZone,
  ZoneConnected emote, GetTimeSync, LSZoneBoot), `SetZoneData`, `SendEmoteMessage`,
  `SendChannelMessage`, `HandleMessage` for KeepAlive, SetConnectInfo, ChannelMessage, EmoteMessage,
  AcceptWorldEntrance, ZoneToZoneRequest (both directions), WhoAllReply, Motd, ShutdownAll,
  ZoneShutdown, ZoneBootup, ZoneIncClient, DropClient, KickPlayer, MultiLineMsg, Uptime (falls into
  Petition like the C++), ZoneReboot, SyncWorldTime, ChangeWID, OOCMute, UCSServerStatusReply.
  The other ~140 cases (groups, raids, guilds, petitions, rezz, CZ/WW, DZ, tasks, adventures,
  reloads, bazaar, parcels, ZonePlayer/#summon, KillPlayer, Revoke...) are logged and dropped.
- **common/net/servertalk_client_connection.cpp**: the client link (100 ms reconnect, downgrade
  handshake, OnConnect on connect and on server hello) for world and queryserv.
- **zone/queryserv.cpp**: `CheckForConnectState` (connects when `Logging:PlayerEventsQSProcess`),
  `HandleMessage` (PlayerEventLogSettings logged, not decoded). Not ported: turning the link off
  at runtime, `SendQuery`.
- **zone/zone.cpp**: constructor fields, `Bootup`, `Init` (LoadZoneCFG with file-name fallback,
  default ruleset switch, timezone, `LoadStaticZonePoints` with content filtering and virtual
  points split out), `LoadZoneCFG`, `AddAuth/RemoveAuth/GetAuth` + the 60 s stale sweep,
  `Process` (dynamic auto-shutdown, weather, auth sweep), `Shutdown`, `~Zone` (SetZoneData(0)),
  `GetTimeSync`, `RequestUCSServerStatus`, `SetUCSServerAvailable`, `StartShutdownTimer` (zone row
  `shutdowndelay`), `ChangeWeather/HasWeather/weatherSend`, `GetClosestZonePoint(WithoutZone)`,
  `GetZoneDescription`. Not ported: map/water/pathing, LDoN traps, DZ templates, global loot, grids,
  spawn conditions/groups/spawn2, corpses, traps, adventure, ground spawns, objects, doors, blocked
  spells, veteran rewards, alt currencies, NPC emotes, AA, base data, merchants, global buffs,
  mercs, petitions, data bucket cache, instance timers, zone state saving, `ClearExpiredRespawnTimers`
  and `QGlobalPurge` (DELETEs the C++ runs at boot), quest hot reload.
- **common/zone_store.cpp**, **common/content/world_content_service.cpp**,
  **content_filter_criteria.h**, **common/eqtime.cpp**, **common/timer.cpp**, **common/rulesys.cpp**
  (`LoadRules/SetRule`, every ruletypes.h default generated by `tools/gen_rules.py`),
  **common/strings.cpp** (ToInt/ToUnsignedInt/ToFloat/ToBool/IsNumber/MillisecondsToTime),
  **common/eqemu_config.cpp** (the zone's fields).
- **common/eq_stream_ident.cpp / eqstream.cpp / eq_stream_proxy.cpp**: RoF2_world and RoF2_zone
  signatures (first opcode + length, OP_AckPacket skipped), 30 s identify timeout, opcodes from the
  server's `patch_RoF2.conf` (fallback: eq-rof2's copy), translation through `eq-rof2`.
- **zone/client_packet.cpp**: `HandlePacket`; connecting handlers `ZoneEntry`, `ApproveZone`,
  `ClientError`, `ClientReady`, `ClientUpdate` (as ClientReady), `ReqClientSpawn`, `ReqNewZone`,
  `SendAAStats`, `SendExpZonein`, `SetServerFilter` (size check only), `SpawnAppearance`,
  `WearChange`, `WorldObjectsSent`, `ZoneComplete`; `CompleteConnect` (UpdateWho, connected state,
  SendAllPackets, timers, zone flags, the GM state message, `EnteringMessages` without the saylink,
  weather, first-login/last_login update + trader cleanup, `client_data_loaded`, RequestTellQueue,
  CanEnterZone check); connected handlers `ClientUpdate`, `Camp`, `Logout`, `Save`, `SaveOnZoneReq`,
  `ZoneChange`, `ChannelMessage`, `WhoAllRequest` (/who all), `CAuth` (NMS client check), `Jump`.
  `Handle_Connect_OP_ZoneEntry` follows the C++ order: auth/antighost, account, the guild/LFG
  select, SetIngame, shared plat, the character loads below, safe-point fix, LDoN clamps, empty buffs,
  group clear, OP_PlayerProfile, OP_ZoneEntry (hp 1, z+6), OP_ZoneSpawns, OP_TimeOfDay,
  OP_CharInventory (empty), OP_XTargetResponse, OP_Weather, OP_NewZone.
  Not ported (no packet sent): factions, inventory (an empty OP_CharInventory is sent; inventory rows
  are never written), AA (table, points, timers, stats, exp), tribute, guilds (MOTD, members,
  ranks), groups, raids, pets/familiars, buffs (LoadBuffs/SaveBuffs), key ring, bot settings,
  `SendBulkStatsUpdate`/ServerAuthStats stats, HP/mana updates (`SendHPUpdate` and anything that
  needs CalcMaxHP: spawn HP shows 100%), OP_ExpUpdate (exp table), skill caps (`CanHaveSkill`),
  disciplines, alt currency, task state, DZ/adventure, bazaar, parcels, XTargets, GM commands
  (every `#command` answers "not recognized"), quest events, tells/group/guild/raid speech,
  `ZoneWho` (/who in zone, type 0), Emote filters, drunk garbling, profanity filter, language
  skill-ups, every other opcode.
- **zone/client_process.cpp**: `Process` (SendAllPackets, idle position broadcast, linkdead and camp
  timers, autosave in the tic, the ServerAuthStats warnings, kicked/disconnected/error, linkdead on a
  dead stream, packet loop, logout/zoning teardown), `OnDisconnect` (SetIngame(0), OP_LogoutReply).
  The ServerAuthStats move to the Bazaar after 11 tics is logged, not done (MovePC/ZonePC not ported).
- **zone/client.cpp**: constructor timers, `Save` (position unless locked, time played, lastlogin,
  tribute fields, hunger/thirst clamp; writes **character_currency, character_bind and
  character_data only**: the C++ also writes buffs, pets, tribute, timers, tasks and an inventory
  snapshot, which this port neither loads nor writes, so those rows are untouched),
  `~Client` (UpdateWho(2), Save(2), RemoveAuth, OP_DeleteSpawn to others), `SendZoneInPackets`
  (SpawnID appearance, OP_NewSpawn to others, PVP appearance, OP_RaidUpdate name packet; not: AA
  stats, exp, guild), `FillSpawnStruct` (no equipment/light/illusions/HP ratio), `MakeSpawnUpdate`,
  `UpdateWho`, `Message`, `MessageString` (simple and formatted), `ChannelMessageReceived` (say,
  shout, auction, OOC, broadcast, GMSay, tell, UCS relay, emotes; anti-spam; the karma/level and
  revoked checks), `ChannelMessageSend`, `WhoAll`, `Kick`, `WorldKick`, `Disconnect`,
  `SendLogoutPackets`.
- **zone/zoning.cpp**: `Handle_OP_ZoneChange` (all zone modes, zone-point lookup, routing
  middleware, restrictions, expansion check), `SendZoneCancel`, `SendZoneError`, `DoZoneSuccess`,
  `CanEnterZone`, world's ZoneToZone reply (`SetZone` saves character_data). Not ported: instances
  (any instance target is refused), MovePC/ZonePC/ProcessMovePC, zone sharding, EVENT_ZONE.
- **zone/entity.cpp**: id pool (1..1500, then above), AddClient/RemoveClient, by name/lsid/charid/
  account, QueueClients, QueueCloseClients (distance test over all clients instead of the close-mob
  cache), `SendZoneSpawnsBulk`, `ChannelMessage`, `ChannelMessageFromWorld`, `MessageStatus`,
  `UpdateWho`, `Save`, `Clear`.
- **zone/zonedb.cpp, common/database.cpp, common/shareddb.cpp**: `LoadCharacterData` (+ NMS
  GestaltClasses), MemmedSpells, SpellBook, Languages, LeadershipAbilities, Skills, Currency,
  MaterialColor, Bandolier, PotionBelt, BindPoint, `SaveCharacterData`, `SaveCharacterCurrency`
  (ZeroPlayerProfileCurrency), `SaveCharacterBinds`, `SetIngame`, `GetMailKey`, `GetSharedPlatinum`,
  `GetTotalTimeEntitledOnAccount`, `GetInstanceVersion`, `GetServerType`, `GetZoneTimezone`,
  `LoadZoneFlags`, a character-scoped data bucket read (`IsSeasonal`, GestaltClasses).

Kept C++ behavior worth knowing:
- The zone always loads the "default" rule set at startup (`GetVariable("RuleSet")` runs before
  `LoadVariables`), then reloads "default" again in SetExpansionContext.
- LoadZoneCFG fog slots 1..3 read `fog_X2..4` (`fog_X1` is never read); rain/snow ints are narrowed to uint8.
- `GetClosestZonePoint` compares an unsquared distance with `max_distance` squared.
- `SaveCharacterBinds` renumbers the set binds 0, 1, 2...; LFP/LFG are only read when already set.
- RoF2 `OP_ZoneServerReady`, `OP_PreLogoutReply` and `OP_LogoutReply` are 0x0000 in
  patch_RoF2.conf, so they go out with opcode 0, as from the C++.

Fixed vs C++ (crashes/overruns): spell book slot 720 and out-of-range bandolier, potion belt,
material and leadership indexes from the DB are skipped (the C++ writes past the arrays); world
messages the C++ reads without a size check (ChannelMessage, EmoteMessage, KickPlayer, WhoAllReply,
MultiLineMsg, CAuth) are dropped when short; KickPlayer with no name and no account kicks no one
(the C++ reads an uninitialized pointer); a mail key under 8 chars gives an empty short key (the
C++ substr throws); a CRC-only datagram is dropped. Data loss: Save skips character_currency,
character_bind or character_data when that table's query failed at zone-in (the C++ saves the
profile's zeros over the real row); each LoadCharacter* stays independent, as in the C++. At most
4096 client UDP datagrams wait for the main loop; more are dropped and counted (memory bound).

Differences: deflate output is miniz_oxide's, not zlib's (see eq-stream); all client packets go
reliable (the C++ sends a few unreliable); filters (`SetServerFilter`) are not applied; float to
int position conversions saturate where the C++ is UB.

Tests: unit tests pinned to the C++ (conversions, packet bodies, NewZone fill, zone points,
weather, rules, content filter SQL text, Strings::*, EQTime, Timer); `itest.rs` fake world over
TCP (boot/shutdown/incoming client/accept/zone-to-zone/reconnect/shutdown-all, no DB); with
`EQEMU_SERVER_DIR`: zone data from scratch copies, and `itest_client.rs`: fake world + two fake RoF2
clients over compressed UDP through boot -> incoming client -> zone-in (packet order) -> spawns of
each other -> movement -> say/OOC via world -> /who all -> camp/logout, checking the
`zz_rustzone_character_data` row the save wrote.

Least certain with a real client: whether the RoF2 client finishes loading without the packets
not sent yet (inventory, AA table, tribute, HP/stat updates, guild MOTD, ServerAuthStats stats);
the NMS client check (OP_CAuth) math against the real client; the empty OP_CharInventory.
### zone geometry (`crates/eq-map`) - library, not yet used by a zone; oracle-tested 2026-11-29
Ported from NMS-Release `origin/main` (ed00ac1; same logic as upstream EQEmu main, which only
differs in headers/includes and two log lines):
- `zone/map.cpp` + `raycast_mesh.cpp`: `.map` V1 (raw faces) and V2 (zlib: terrain tiles,
  models, placeables, placeable groups), the AABB raycast tree, FindBestZ, FindClosestZ,
  FindCeiling, FindGround, LineIntersectsZone, LineIntersectsZoneNoZLeaps, CheckLoS,
  DoCollisionCheck, and `Mob::CheckLosFN(pos, size, pos, size)` (`check_los_fn`). The zone
  globals Map reads (`newzone_data.underworld`, `max_z`, `RuleI(Map, FindBestZHeightAdjust)`) are
  `Map::limits`. There is no `IsUnderworld` in the public zone source; the underworld rule lives
  in FindBestZ/FindGround.
- `water_map*.cpp` + `oriented_bounding_box.cpp`: `.wtr` V1 (BSP) and V2 (boxes, with glm's mat4
  multiply/inverse evaluation order); ReturnRegionType, InWater, InVWater, InLava, InLiquid (the
  V1/V2 difference kept), InPvP, InZoneLine.
- `pathfinder_*.cpp`: navmesh (`.nav` V2 loader, FindRoute, FindPath with every
  PathfinderOptions field and the smoothing/step loop, GetRandomLocation with the caller's
  random source), null, `IPathfinder::Load` fallback, and the waypoint pathfinder.
- `position.cpp`: every helper (distances, boxes, cylinders, headings, IsWithinCircularArc,
  IsWithinSquare, to_string).
- recastnavigation Detour (zlib licence, the `submodules/recastnavigation` EQEmu builds, 32-bit
  refs): **a Rust port**, not a binding - dtNavMesh (init, addTile with all link building),
  dtNavMeshQuery (findNearestPoly, findPath, findStraightPath, closestPointOnPoly(Boundary),
  getPolyHeight, findRandomPointAroundCircle), dtNodePool/dtNodeQueue, DetourCommon. Node slots
  are reused between queries like the C++, so query order matters as it does there.
- Not ported: USE_MAP_MMFS (`.mmf` cache, off by default, no files exist); `#path` debug commands
  (ShowPath/ShowNodes/NodeInfo spawn NPCs); Detour raycast, sliced pathfinding, tile removal/state,
  crowd, tile cache, the Recast builder.
- **Oracle**: `crates/eq-map/oracle/` (`oracle.cpp`, shim headers, `build.sh`) compiles the public
  sources above with MSVC x64 (`/O2 /fp:precise`, the EQEmu GLM defines) plus Detour and zlib-ng,
  loads 33 zones from the local `maps/` folder and writes the vectors in `tests/vectors/`
  (gzip, 5 MB, reproducible byte for byte). Zones: V1 `warrens2`, `sky`, `frogequip`, `vequip`,
  `firiona_lit` (empty); cities `qeynos2 halas akanon cabeast felwithea poknowledge`; outdoor
  `commons nro lavastorm gfaydark`; dungeons `befallen blackburrow crushbone cazicthule soldungb
  unrest`; water-heavy `kedge cauldron lakerathe timorous oot cobaltscar`; V2 water `anguish arena
  bazaar buriedsea tutorialb`; `legacy/lavastorm` (V1 water). Every third zone sets an underworld
  and max_z. Vectors: mesh hash 33, FindBestZ 13200, FindClosestZ/FindCeiling/FindGround 3300
  each, LineIntersectsZone 5511, CheckLoS 5511, DoCollisionCheck 5478, NoZLeaps 1980, water loads
  33 + region queries 22400 (type + all six In* flags), navmesh loads 28, FindRoute 2800,
  FindPath 8400 (smooth/unsmoothed, step 10/25/100/random, random costs and offsets, flag sets),
  GetRandomLocation 2240, position.cpp 3000 x 28 results.
- **Float tolerance: none.** Every float matches bit for bit (positions, distances, normals, path
  nodes). This relies on the same `cosf`/`sinf`/`atan2f` as the MSVC build (Rust calls the same
  UCRT functions on Windows); on another libm, V2 placeable rotation and water box matrices could
  differ in the last bit. Not checked: the oracle runs on Windows only.
- Kept C++ behaviour: FindBestZ changes the caller's `start.z`; FindClosestZ etc. return the
  C++ values on misses; LineIntersectsZoneNoZLeaps re-tests the whole line (done once here, same
  answer); FindRoute never clears `stuck`; FindPath passes AREA|ALL crossings (AREA wins);
  findRandomPointAroundCircle tests the wrong status after getPolyHeight; the waypoint route reads
  the teleport flag from `p[v + 1]`; IsWithinCircularArc's unsigned negation and 32-bit overflow;
  map V2 terrain dedup treats -0 and +0 as one key (std::map).
- Fixed vs C++ (crashes, hangs, out-of-bounds reads on corrupt input or extreme queries):
  - every loader bounds-checks: truncated/corrupt `.map`, `.wtr`, `.nav`, `.path` give `Err`
    (fuzzed: truncations, byte flips, recompressed payload corruption, real and synthetic files);
    caps: inflated buffer 1 GiB, navmesh tiles 2^22, tile counts 2^24;
  - navmesh tiles are validated (poly/detail/BV/off-mesh indices, poly counts vs maxPolys,
    coordinates finite and under 1e7 - NaN costs make findPath loop forever); a ref layout where
    tile+poly bits exceed 32 is refused (the C++ wraps and builds overlapping refs);
  - FindPath's straight-path arrays really hold 2048 (the C++ declares 256 and passes 2048: a
    stack overrun on long paths; the oracle is built with the same fix);
  - FindPath's step loop ends a segment when the step no longer advances (step_size <= 0 or huge
    coordinates loop forever in the C++); NoZLeaps returns false when a step cannot move (|x| >
    32768 with the 0.001 minimum step, or NaN: endless loop in the C++);
  - water V1 child indices outside the tree, empty trees and cycles give NORMAL;
  - findNearestPoly failing (non-finite input) gives ref 0 (the C++ reads an uninitialised ref);
  - tile loops in queries are limited to where tiles exist (same tiles; a corrupt tile size made
    the C++ loop 2^64 times).
- Waypoint pathfinder: not in the zone build (missing from zone/CMakeLists.txt, and it never
  implements FindPath). Ported with boost's A* (4-ary heap, relax rules) and the rtree nearest as
  a linear scan (ties to the lowest index); not oracle-tested (no boost here, no `.path` files).
  Its FindPath = FindRoute, GetRandomLocation takes a [0,1) float instead of random.Int.
- Not tested live: nothing uses the crate yet.

### shared crates
- `eq-stream`: `Opts::outgoing_data_rate` (KB/s, default 0 = the previous behaviour; world sets it
  from `Network:ClientDataRate`). XOR and compression encode passes (`Opts::encode_passes`, default none: loginserver,
  ucs and world unchanged; zone uses compression). Inflate is pinned to real zlib streams; deflate is
  miniz_oxide level 1, a valid zlib stream that differs from zlib's bytes, so the "compressed is
  smaller" choice can differ by a byte or two from the C++.
  Fixed vs C++ (security, every caller): protocol packets nested deeper than Combined > Packet or
  Fragment > AppCombined (3 levels, counted over every recursive path: Combined, AppCombined,
  reliable Packet headers and reassembled fragments) are dropped; the C++ ProcessDecodedPacket recurses without a
  limit, so a nested payload in one fragmented packet could overflow the stack before login.
  The datagrams themselves are queued by each program: world, zone and ucs bound that queue (4096
  datagrams, the rest dropped and counted); the loginserver's is not bounded yet.
- `eq-servertalk`: framing, handshake and hello only. No keepalives: the C++ world<->loginserver
  link and the C++ queryserv have none; ucs and eqlaunch handle ServerOP_KeepAlive in their own loops. The writer
  task returns its write error, so a caller can drop the peer as the C++ does. Each program keeps its own connection loop, config reader and database setup, because
  they differ.

### eq-formulas (`crates/eq-formulas`) - zone game formulas, oracle-tested (not live: zone is not ported)
Ported from the NMS tree (`Release-NMS-Server`, origin/main ed00ac10), NMS changes included (multiclass
bitmask, Custom: rules, heroic STR/DEX scaling, AA veterancy). Pure functions over a `Mob` snapshot (the values
its getters return), a `Rules` table (`Rules::default()` = ruletypes.h; `Rules::set("Cat:Name", text)`) and an
injected `EqRandom` (`Random::Int`/`Real`; `Roll`, `Roll0` derived as in common/random.h).

**Ported (C++ names)**
- Combat: `Mob::compute_tohit`, `GetTotalToHit`, `compute_defense`, `GetTotalDefense`, `CheckHitChance`,
  `AvoidDamage` (riposte/block/parry/dodge/shield/2HB block), `GetACSoftcap`, `GetSoftcapReturns`,
  `GetClassRaceACBonus`, `ACSum`, `CalcRecommendedLevelBonus`, `GetBestMeleeSkill`, `offense`, `RollD20`,
  `MeleeMitigation`, `GetDamageTable`, `ApplyDamageTable`, `GetMobFixedOffenseSkill`, `GetMobFixedWeaponSkill`,
  `GetBaseCriticalHitChance`, `GetCriticalChanceBonus`, `GetCritDmgMod`, `GetCrippBlowChance`, `TryFinishingBlow`,
  `TryCriticalHit` (slay undead, crit, cleaving blow, deadly strike, crippling blow), `Client::CheckDoubleAttack`,
  `Client::CheckTripleAttack`, `Mob::CheckDoubleAttack`, `Mob::CheckDualWield`, `Client::CheckDualWield`,
  `Mob::GetHaste`, `Client::CalcHaste`, `HeroicSTRScale`, `HeroicDexScale`, `HasClass`, `GetClassesBits`,
  `IsWarriorClass`, `CanThisClass{DoubleAttack,Parry,Dodge,Riposte,Block}`.
- Spells: `CalcSpellEffectValue`, `CalcSpellEffectValue_formula` (all formulas), `CalcBuffDuration_formula`,
  `CalcBuffDuration`, `GetResist`, `ResistSpell` (incl. partial resists), `ResistPhysical`, `CalcResistChanceBonus`,
  `CalcFearResistChance`, `TrySpellEffectResist`, `GetSpecializeSkillValue`, `GetExtraSpellAmt`, `GetActSpellCost`,
  `GetActSpellDuration`, `GetActSpellCasttime`, `GetActSpellRange`; spdat predicates `IsValidSpell`,
  `IsEffectInSpell`, `IsBlankSpellEffect`, `IsInstrumentModifierAppliedToSpellEffect`, `IsPartialResistableSpell`,
  `IsDispelSpell`, `IsFearSpell`, `IsResurrectionSicknessSpell`, `IsHarmTouchSpell`, `IsLifetapSpell`,
  `IsDamageSpell`, `IsHarmonySpell`, `IsDiscipline`, `IsPureNukeSpell`, `IsBardInstrumentSkill`.
- Experience: `Client::GetEXPForLevel`, `CalcEXP`, `GetExperienceForKill`, `CalculateExp`,
  `CalculateNormalizedAAExp`, `CalculateStandardAAExp`, `GetRequiredAAExperience` (= `AA:ExpPerPoint`),
  `GetConLevelModifierPercent`, `ScaleAAXPBasedOnCurrentAATotal`, `Mob::GetLevelCon`,
  `Mob::IsWithinRewardLevelRange`, `Group::SplitExp`, `Raid::SplitExp` (returned as the AddEXP calls they make).
- Faction: `CalculateFaction`, `IsOfEqualRace`, `IsOfIndiffRace`, `ZoneDatabase::GetFactionData` (the mods
  lookup), `Mob::GetSpecialFactionCon`, `Client::GetFactionLevel` / `_GetFactionLevel` (NMS: best of all classes),
  `Client::UpdatePersonalFaction`, `Client::GetModCharacterFactionLevel`.
- Stats: `Client::GetMaxStat`, `GetMaxResist`, `GetMaxSTR`..`GetMaxCHA`, `CalcMaxHP`, `CalcBaseHP`, `_CalcBaseHP`,
  `Mob::GetClassLevelFactor`, `CalcMaxMana`, `CalcBaseMana`, `_CalcBaseMana`, `CalcMaxEndurance`,
  `CalcBaseEndurance`, `_CalcBaseEndurance` (NMS: best of all classes), `CalcAlcoholPhysicalEffect`,
  `CalcSTR`..`CalcCHA`, `Mob::IsIntelligenceCasterClass`, `IsWisdomCasterClass`, `Zone::GetBaseData`.

**Oracle.** `oracle/harness.cpp` is built with MSVC (the compiler the Windows server is built with) by
`oracle/build.sh <Release-NMS-Server tree>` (for example a `git archive origin/main` export of NMS-Release); it
regenerates `tests/vectors`. `oracle/extract.py` copies the 126 functions listed in `oracle/functions.txt` verbatim
out of that tree at build time (4,694 lines), so the C++ that runs is the real code. Approach, for every function:
the verbatim body compiled against stand-in classes (`oracle/standin.h`) whose getters return harness-set
fields; none is reimplemented in the harness. Real headers supply constants and types (skills.h, classes.h, spdat.h,
emu_constants.h, faction.h, features.h, ruletypes.h through its X-macros; the `focusType` enum is copied from
zone/common.h). Collaborators that are not formulas are inputs: `GetFocusEffect`/`CalcFocusEffect` (a value per
`focusType`), `IsDetrimentalSpell`, `BehindMob`, `TryAssassinate`, `CombatRange`, `FindBuff`, `GetCasterLevel`,
faction bonuses, `CheckAggro`, the zone exp and base_data tables, `GroupLeadershipAA*Enhancement`, the AA rank;
messages, skill-ups and database writes are no-ops (`avoid_damage` calls a `skill_up` callback where the C++ calls
`CheckIncreaseSkill`). The harness writes inputs, outputs and every `Random::Int`/`Real` draw to
`tests/vectors/*.txt`; `tests/oracle.rs` replays them and requires identical outputs and the same draw sequence
(ranges included). Vectors: combat 7,644 cases (18 functions), spells 3,920 (10), exp 3,920 (10), faction 3,136 (7),
stats 392 (each checks 17 outputs); 19,012 cases, plus every Rust rule default checked against ruletypes.h
(`rule_defaults.txt`). Rules are randomized per block of 50 cases. Floats compare bit-exact: no tolerance anywhere
(the Rust follows the C++ float/double operation order and conversions, e.g. `float *= 1.05` goes through double,
float to uint32 converts as MSVC does, through int64). `src/rules.rs` is generated by `oracle/gen_rules.py`.

**Kept C++ quirks**
- `Client::CheckDoubleAttack`: the Speed of the Knight table is read at `[i][2]`, the next row's rank id (rank 602
  subtracts 603). The last row reads past the table (undefined); Rust subtracts 0 there (not in the vectors).
- `Client::CheckTripleAttack` with `Combat:ClassicTripleAttack` reads an uninitialized chance unless the client is
  60+ with a Warrior/Ranger/Monk/Berserker primary class; Rust uses 0 (not in the vectors).
- `ResistSpell` with `Spells:EnableResistSoftCap` reads an uninitialized modifier for targets level 60 and below;
  Rust uses 0 (not in the vectors).
- `GetActSpellCost` reads `classes[(class % 17) - 1]`, before the array for class 0 and 17; Rust reads 0 (not in
  the vectors).
- `TryCriticalHit` (cleaving blow) adds `min_damage + scale`, not `min_damage * scale`, to the min damage.
- `TryFinishingBlow` only looks at the item level cap when the spell cap is not higher.
- `GetMobFixedWeaponSkill` (enhanced table) has no case for levels 40-44 (they get `330 + level - 66`).
- `_CalcBaseHP` (pre-SoD formula) uses the primary class's level factor for every class; `_CalcBaseMana` (SoD
  formula) reads the primary class's base_data row for every class.
- `RuleI(Casting, ResistFalloff)` is `Spells:ResistFalloff` (the C++ rule macros ignore the category).
- `GetEXPForLevel` converts float to uint32 like MSVC (wraps above 2^32 at very high levels).

**Fixed vs C++**: `CalcSpellEffectValue_formula` formula 138 divides by `GetMaxHP() / 2`, an integer divide by
zero when max HP is below 2; Rust returns 0 there.

**Not ported yet**
- Combat: the `Mob::Attack` / `DoAttack` / `CommonOutgoingHitSuccess` orchestration, `GetWeaponDamage` (items,
  bane, elemental), `GetWeaponDamageBonus`, `DoDamageCaps`, `ApplyMeleeDamageMods`, `GetMeleeDamageMod_SE`,
  `GetMeleeDmgPositionMod`, `TryPetCriticalHit` (callers must not pass a client/bot pet to `try_critical_hit`),
  `TryAssassinate`, `TryHeadShot`, special attacks (`GetBaseSkillDamage`, `DoSpecialAttackDamage`,
  `MonkSpecialAttack`, backstab `GetWeaponBackstabDamage` / `CalculateWeaponBackstab`, `DoArcheryAttackDmg`,
  `DoThrowingAttackDmg`, `GetRangeDistTargetSizeMod`), procs, NPC stat scaling (`npc_scale_manager`), hate.
- Spells: focus math (`CalcFocusEffect`, `CalcAAFocus`, `GetFocusEffect`), `GetActSpellDamage`, `GetActDoTDamage`,
  `GetActSpellHealing`, `GetActReflectedSpellDamage`, the `GetShared*` crit chances, `GetInstrumentMod`,
  `CheckFizzle`, `CheckStackConflict`, `IsBeneficialSpell` and the rest of spdat.cpp, buff tics.
- Experience: `AddEXP`/`SetEXP` (level-ups, AA points), `CalculateLeadershipExp` (vectors run with leadership exp
  off), `AddLevelBasedExp`, NMS item power (`GetBaseExpValueForKill`, `AddItemExperience`).
- Faction: `SetFactionLevel`/`SetFactionLevel2` (the hit list), `GetReverseFactionCon`, merchant reject messages.
- Stats: regen (`LevelRegen`, `CalcHPRegen`, `CalcManaRegen`, `CalcEnduranceRegen` and their caps), resists
  (`CalcMR`..`CalcCorrup`), `CalcATK`, `CalcItemATKCap`, `CalcCurrentWeight`, NPC/bot/merc stats, and bonuses.cpp
  (`CalcItemBonuses`, `ApplySpellsBonuses`, which fill `StatBonuses`).
- The Lua hooks (`LuaParser::CheckHitChance` and the like) are not called.

## Known test flakes
- world `servertalk_hub::hub_and_loginserver_link` fails about once per full parallel workspace run under heavy load ("no message" from a fake connection after ~0.3 s); it passes alone every time. Not investigated yet.

## Upstream C++ bugs found while porting (worth reporting upstream)
- queryserv: LFGuild name/comment SQL injection.
- queryserv: expired LFGuild entries only removed when the DELETE fails.
- ucs: mail status changes do not check ownership.
- loginserver: password-hash upgrade is undone by a later save; the healthcheck never connects.
- eqlaunch: a dead zone process can call into a deleted zone object.
- common/net: DaybreakConnection::ProcessDecodedPacket recurses into Combined/AppCombined/Packet/
  Fragment payloads without a depth limit (stack overflow from an unauthenticated peer).
- world: hard character delete clears `guilds`/`instance_list_player` rows by the character id (fixed in the port: a delete could remove an unrelated guild);
  ghosted launchers are freed while their connection stays registered; unbounded `strcpy`s of
  names from zone packets; GetAccountIDFromLSID pastes the loginserver name unescaped.
- zone: ServerOP_KickPlayer with no name and no account id reads an uninitialized pointer;
  LoadCharacterSpellBook accepts slot 720 (past spell_book); GetMailKey throws on a short key;
  GetClosestZonePoint mixes squared and unsquared distances; a character load query that fails at
  zone-in (currency, binds, character data) leaves zeros in the profile that the next Save writes.
- zone: PathfinderNavmesh::FindPath passes 2048 as the size of 256-entry stack arrays (overrun on long paths); LineIntersectsZoneNoZLeaps can loop forever (|coord| > 32768); water V1 and Map V2 loaders trust every count/index in the file.
- zone formulas: `CalcSpellEffectValue_formula` 138 divides by zero; `Client::CheckDoubleAttack` reads the Speed of the Knight table out of bounds; `CheckTripleAttack` (classic) and `ResistSpell` (soft cap) read uninitialized locals.
