# Porting status: EQEmu to Rust

What is ported, what is not, and the limits of what is. Updated as each piece lands.
Upstream reference: EQEmu main (2026-11-17). The local server is built from
`C:\eqdev\NMS-Release\Release-NMS-Server`, which differs from upstream (items, spells, servertalk).

## Not ported yet

| Component | C++ size | State |
|---|---|---|
| world | 23k lines | Next. The RoF2 packet layer and the database layer it needs are ported. |
| zone (the game) | 350k lines | Core started (`crates/zone`, see below): boot, zone-in, movement, camp, zoning, chat. No NPCs, items, spells, combat, quests. Includes the Perl (30k) and Lua (41k) quest engines. |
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

### zone core (`crates/zone`, `rust-zone`) - not live-tested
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
C++ substr throws); a CRC-only datagram is dropped.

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

### shared crates
- `eq-stream`: XOR and compression encode passes (`Opts::encode_passes`, default none: loginserver
  and ucs unchanged; zone uses compression). Inflate is pinned to real zlib streams; deflate is
  miniz_oxide level 1, a valid zlib stream that differs from zlib's bytes, so the "compressed is
  smaller" choice can differ by a byte or two from the C++.
- `eq-servertalk`: framing, handshake and hello only. No keepalives (none of the ported programs
  sent them). Each program keeps its own connection loop, config reader and database setup, because
  they differ.

## Upstream C++ bugs found while porting (worth reporting upstream)
- queryserv: LFGuild name/comment SQL injection.
- queryserv: expired LFGuild entries only removed when the DELETE fails.
- ucs: mail status changes do not check ownership.
- loginserver: password-hash upgrade is undone by a later save; the healthcheck never connects.
- eqlaunch: a dead zone process can call into a deleted zone object.
- zone: ServerOP_KickPlayer with no name and no account id reads an uninitialized pointer;
  LoadCharacterSpellBook accepts slot 720 (past spell_book); GetMailKey throws on a short key;
  GetClosestZonePoint mixes squared and unsquared distances.
