# Porting status: EQEmu to Rust

What is ported, what is not, and the limits of what is. Updated as each piece lands.
The crates here are vanilla upstream EQEmu 1d9cb5c ports with no fork behaviour; a fork keeps its own
behaviour in its own crates behind hooks (see "Extension model for forks" in the README).

Live-tested with a real RoF2 client: loginserver, world, ucs, queryserv, eqlaunch and shared_memory
(2026-11-29), and the zone: core, NPCs, inventory and character delete (2026-11-29), then combat, loot,
merchant selling, the AA window, GM commands, a Lua quest hail, zoning, and camp and relog persistence
(2026-11-30). Those runs found failures (merchant buying, spell scribing, `#castspell`, guild promotion and
instance details), which are fixed. A boot sweep starts every zone of the test database (490 of 490).
Everything else marked "not live-tested" below was tested with fake clients (eq-bot) and C++ oracles only.
Ported from upstream 1d9cb5c (EQEmu main, 2026-11-17). The C++ spec is that commit; the oracles and the
live tests compare against a C++ build of it.

Landed since the first status refresh (each has its own section below): spell effects (criticals, procs,
damage shields, runes, focus effects), the third combat slice (feign death, disarm, mend, evade, lay on
hands), AA activation, the player skills, the spell and look client opcodes, augments and alternate
currency, titles and surnames, tribute and guild tribute, shared tasks (world and zone), the bazaar trader
mode and search, parcels (with the bazaar money hardening), LDoN chests and adventures (zone and world),
GM commands (spawn, waypoint, NPC editing, `#set`, `#show`, `#find`), the GM client opcodes and petitions,
cross-zone and world-wide packets, fishing, foraging, mounts, global loot and guildmaster training. The Lua
bindings grew to about 99% of the calls of a large server quest set (weighted by use).

## Not ported yet

| Component | C++ size | State |
|---|---|---|
| world (the rest) | see the world section | Ported: the hub, loginserver link and RoF2 character select. Not ported: the parts listed under world below. |
| zone (the game) | 350k lines | Most of it is ported (`crates/zone`, see the zone sections below): boot, zone-in, movement, camp, zoning, chat; items and inventory; NPCs, spawning, respawn, movement and AI; melee, special attacks and the player skills; client and NPC spells, spell effects, buffs and bard songs; NPC loot and corpses; player death, corpses and resurrection; HP, mana, endurance and levels; NPC merchants, fishing, foraging, mounts; alternate advancement (purchase and activation); groups, raids and XTargets; guilds and tribute; the bazaar and parcels; doors, objects and ground spawns; tradeskills; tasks and shared tasks; instances, dynamic zones and expeditions; LDoN adventures; GM commands, GM opcodes and petitions; the NPC give window; a Lua quest engine and API. |
| Not ported in the zone | - | Player to player trades and a short list of client opcodes (see the gap audit lists in the sections below), the spell and focus effect types the spell sections list as not ported, the GM commands that still print "not ported yet" (the table is complete), guild halls, bots, mercenaries, the Perl quest engine, zone sharding, Discord webhooks, the telnet console. |
| Perl quest engine | 30k lines + 4,106 quest files | Not ported, and not planned: there is no good Rust embedding. Quests are Lua only; Perl quests need converting to Lua. |
| Lua quest engine | 41k lines + 3,997 quest files | `crates/eq-quest-lua` (mlua with vendored LuaJIT) wired into `crates/zone` (`crates/zone/src/quest.rs`, `quest_api.rs`): script discovery and load order, most player and NPC events, encounters, timers, proximities, and the Mob/Client/NPC/EntityList/Group/Raid bindings and `eq.*` functions the scripts use most (see the two Lua sections below). Spell scripts (`<zone>/spells/<id>.lua`, `global/spells/<id>.lua`) are bound (see "Lua spell scripts" below). Bots, mercs, item scripts and the rest of the gap list (`lua_api_missing.md`) are not bound; weighted by use in the server quests dir (name match, the gap audit's method) the bound API covers about 99% of the calls. Live-tested with one hail. |
| Other client versions (Titanium, SoF, SoD, UF, RoF, Larion patches) | rest of the 68k | Not planned: RoF2 only. The loginserver still accepts Titanium and Larion logins. |
| Database tables | 250 upstream headers | All generated (`crates/eq-db-repos`) except `launcher`, which has no integer key (the C++ skips it too). |
| Hand-written repository extensions | 71 files, 235 methods (inventory estimate) | 71 files / 201 upstream methods ported (all 71 candidate headers complete), excluding Rust SQL builders. |
| EQEmu log system (`logsys_categories`, file logs, log reload) | - | Ported as `crates/eq-log` (categories, levels per console/file/gmsay/discord from `logsys_categories`, `logs/<process>_<pid>.log` files, console formatting, reload via `ServerOP_ReloadRequest` Logs). Wired into login, world, zone, ucs, queryserv, eqlaunch, shared_memory, eq-stream. Not ported: Discord webhook delivery (hook only), gmsay handler is a callback the zone chat code can register (`eq_log::instance().set_gmsay_handler`, not registered yet), PlayerEventLogs reload, `eq-map`/`eq-quest-lua` library prints (follow-up), console lines carry no timestamp (as upstream), `func` is the Rust module path, timestamps are UTC off Windows, eqlaunch is silent by default (upstream Detail level). |
| Discord webhooks + player event formatter | 1,374 lines | Not ported (queryserv, ucs). |
| `utils/` (map tools, scripts, combat sim) | 28k lines | Not planned. |
| Spire / web admin integration | - | Not checked. |
| Linux / macOS | - | Not built or tested: developed on Windows x64; `eqlaunch` and `shared_memory` use Windows APIs (process launch, named mutexes, mapped files). CI runs on Windows only. |

## Ported: limits and differences

### loginserver (`crates/loginserver`) - live tested 2026-11-29 (RoF2 login to world)
Ported from upstream EQEmu 1d9cb5c. Its upstream changes since 23.8.1 need nothing here: DES
through OpenSSL EVP gives the same bytes, legacy UsertoWorldResp already uses "local", and
`show_player_count` is already honoured (the SetShowPlayerCount fix, #4971).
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
  "reload logs" reloads eq-log.
- Kept C++ bugs: `setmessagestatus` does not check mail ownership (any client can mark or delete any
  mail id); a password on a temporary channel saves it to `chatchannels`; mail notifications need the
  exact name capitalisation.
- Fixed vs C++: values are bound as SQL parameters; overlong inputs are truncated or ignored; at most
  4096 client UDP datagrams wait for the main loop (more are dropped and counted), so a flood while it
  awaits MySQL cannot exhaust memory.
- Config: `files.mail_opcodes` is empty locally, so it reads `assets/opcodes/mail_opcodes.conf`.
- Not live-tested: mail; item-link conversion for older clients; packet loss; non-ASCII text.

### queryserv (`crates/queryserv`) - live tested 2026-11-29 (GM command, zoning, speech rows)
- Not ported: Discord webhooks, old-protocol world detection
  on the zone port, the database ping timer.
- Kept C++ quirk: a trade/loot event that omits empty augment slots stops parsing there (detail rows
  mostly zero after the first missing field).
- Fixed vs C++: LFGuild name/comment escaped (C++ is injectable); expired LFGuild entries are removed
  (C++ only removes them when the DELETE fails); frames over 16 MiB drop the connection.
- Not live-tested: ETL detail rows (loot, trade, merchant, hand-in), LFGuild replies in zone,
  non-ASCII text (mysql_async is utf8mb4).

### eqlaunch (`crates/tools`) - live tested 2026-11-29 (started the 5 dynamic zones)
- Fixed vs C++: no call into a deleted zone object when a process dies; 16 MB frame cap; the zone log
  is opened with normal buffering.
- Not live-tested: restarting a crashed zone, stop/restart from world.

### shared_memory (`crates/tools`) - upstream 1d9cb5c, items and spells byte-identical to upstream's `shared_memory.exe` (2026-11-29)
- Library `eqemu_tools::shared_memory` plus a 4-line `shared_memory` bin. `SharedLayout` is the extension
  point for a fork: `Item`/`Spell` layout types, `fill_item`/`fill_spell` (the `fill_item!`/`fill_spell!`
  macros assign by field name), `item_after_fill`, `items_finish`, `spell_after_fill`, `items_size`,
  `mutex_name`, `connection_charset`, `extra_rules`. `Vanilla` is upstream.
- Items go through `ItemsRepository::All` (typed columns, `as _` into the field type = the C++ implicit /
  `static_cast` conversion), spells through `SELECT * FROM spells_new` by column position, as upstream.
- Mutex is `EQEmuMutex_<name>` (global on Windows, as upstream), so run it only while no server is loading shared memory.
- The connection is `utf8mb4` like upstream's libmariadb: the bytes of text columns go into the item
  structs unchanged (curly quotes in names are UTF-8, not cp1252).
- Layouts (`src/layout.rs`) are generated from the upstream headers by the WP-L layout harness
  (`tools/genlayout.py --json dump.json`); ItemData is 1324 bytes, SPDat_Spell_Struct 1088, `timer_id` int8.
  Regenerate them when `item_data.h` or `spdat.h` change.
- Acceptance: `tests/shared_memory_compare.rs` runs upstream's exe (`EQEMU_UPSTREAM_SHARED_MEMORY`) and the Rust
  tool into scratch dirs on the same database and compares both files (345,371 items, 40,915 spells).
- Not ported: the UPDATE that blanks `hotfix_name` when it equals `hotfix_` (logged only); content
  flags / expansion loading (only affects a log line); C++ float-parser edge cases (hex floats,
  underflow) that do not occur in the data.
- Out-of-range writes are skipped instead of corrupting memory (a damage shield type for a spell id past the
  array; upstream writes it out of bounds). Kept: a failed item insert stops the load; the bard
  `Type` is read from `bardtype`, not `bardeffecttype`.
- Extra flag: `--shared-dir=PATH`.

### database layer (`crates/eq-db-repos`, generator `crates/eqdb-gen`)
- 249 tables generated from upstream EQEmu 1d9cb5c's `common/repositories/base/base_*_repository.h`
  (`eqdb-gen --from-headers`), with the C++ generator's type rules and full method set
  (FindOne, GetWhere, InsertOne/Many, UpdateOne, DeleteOne/Where, Count, ReplaceOne/Many, ...).
  Regenerate from the workspace root: `cargo run -p eqdb-gen -- --from-headers <EQEmu tree>`.
  `tests/cpp_parity.rs` checks every table against its header (`EQEMU_CPP_DIR` = that tree), except
  `tool_game_objects` (hand-written legacy header, skipped by the test).
- `eqdb-gen` still reads information_schema when given no `--from-headers`; `--extern` writes the
  modules with `eq_db_repos::` paths, for a crate of extra tables (a fork's) that implements the
  public `Entity` and uses `Repo<T>`.
- Differences: methods return `Result`; FindOne/DeleteOne take the key's own type; writes bind values
  (`Stmt::to_cpp_text()` gives the C++ text); InsertMany/ReplaceMany split above 65,535 values;
  reserved-word columns (`from`, `to`, `mod`) are quoted (the C++ SQL for `mail` and
  `faction_list_mod` is a syntax error); 4 extension methods escaped that the C++ pastes raw.
- Kept C++ behavior: the key is the first integer primary-key column (`rule_values` UpdateOne/DeleteOne
  act on the whole ruleset); InsertOne returns 0 for tables without auto-increment; insert id cut to
  32 bits; `decimal` is f32; datetime as UNIX time (NULL = -1).
- The header is the spec. A database at an older schema lacks columns the upstream tables read
  (before 9326-9328: `character_stats_record.heal_amount`, `character_parcels{,_containers}.evolve_amount`;
  `spell_buckets` is older still),
  and repo calls on those tables fail there. `tests/live.rs` tests such tables, and tables the
  database lacks (bots, mercs), on a scratch table made from the entity's columns.
- Hand-edited upstream headers, followed as written: `tool_game_objects` (plain `int` fields:
  `i32`); `bot_heal_rotations` FindOne does not read its 10 float columns (they stay 0);
  `bot_blocked_buffs` reads its unsigned columns with `atoi`. Fixed vs C++: `merc_stats` reads
  three floats with `strtof` and no NULL check (a NULL crashes the C++; the Rust reads 0);
  `adventure_template.graveyard_radius` is a `std::string` written with `std::to_string`, which
  does not compile, so the Rust uses the column's type (`float unsigned`).
- Charset: utf8mb4, upstream's (DBcore sets none; its vcpkg libmariadb 3.4.7 talks utf8mb4; observed by WP-SM: 42 item
  names with curly quotes differ from a latin1 link). One hook, `conn::set_connection_charset` (a fork on libmariadb
  3.1 passes `"latin1"`), applied through mysql_async `setup` so pooled connections keep it, by `conn::opts`
  (world, zone, shared_memory). loginserver, ucs and queryserv build their own mysql_async options, which are
  utf8mb4 already. Text stays raw bytes: a latin1 column's E9 reaches an upstream zone's spawn packet as C3 A9
  (tests `charset_bytes_per_connection_setting`, zone `non_ascii_names_keep_their_bytes[_utf8mb4]`). Uncertain: floats are bound exactly where the C++ writes 6
  decimals; zero bytes and blobs stored exactly (the C++ writes `x00` and does not escape blobs);
  `bit`, `set`, unsigned `double` mappings untested (not in the schema).
- `bugs` and `login_server_admins` cannot be inserted with default values (the C++ fails the same way).
- Header-parity exception: `bugs.date` NewEntity is `e.date = 0` (a null `std::string`, undefined in C++); the
  Rust default is the empty string, and a NULL column reads as an empty string.
- The existing ports (loginserver, ucs, queryserv, tools) still use their own hand-written SQL; switching
  them to this layer is not done.
- The zone repository batch ports 33 methods from 15 hand-written upstream headers:
  `lootdrop_entries`, `merchantlist_temp`, `skill_caps`, `group_id`, `group_leaders`,
  `raid_details`, `raid_members`, `guilds`, `guild_members`, `guild_permissions`,
  `guild_ranks`, `guild_tributes`, `instance_list`, `instance_list_player`, and
  `character_instance_safereturns`. The nine earlier headers have 25 upstream methods in
  `src/ext` when counted without Rust query builders. This supersedes the earlier estimate of 27.
- Fixed vs C++ in these extensions:
  - Leadership AA keeps the in-place byte encoding but binds the resulting bytes, fixing
    unescaped quotes, backslashes, and NUL truncation. Raid notes and names, guild member
    notes, and guild rank titles also use bound values in place of concatenated SQL.
  - Guild rank title changes update the matching guild and rank atomically, avoiding data
    loss if a C++ delete succeeds and its following insert fails.
  - Guild favor, guild member, and leadership AA writes update only the requested columns,
    preventing the C++ read-modify-write from overwriting concurrent changes to other columns.
  - Guild membership statistics return zero counts for an empty guild. The C++ converts
    the resulting NULL aggregate cells through a null string pointer.
- Kept C++ behavior in this batch: safe-return upserts assign the returned insert ID even on
  the duplicate path and write coordinates rounded to six decimals. Guild rank and permission
  loads keep the first row for a repeated key and exclude guild IDs at or above 50,000.
- The second zone repository batch ports 64 methods from 16 hand-written upstream headers:
  `buyer`, `buyer_buy_lines`, `buyer_trade_items`, `trader`, `dynamic_zones`,
  `dynamic_zone_members`, `dynamic_zone_lockouts`, `character_expedition_lockouts`,
  `respawn_times`, `spawn2`, `grid`, `grid_entries`, `zone_state_spawns`, `zone`,
  `npc_types`, and `character_exp_modifiers`. Upstream `dynamic_zone_templates` defines
  no custom extension methods.
- Fixed vs C++ in batch 2:
  - In `TraderRepository::GetTraderItem`: C++ selected non-existent column names `serialnumber`,
    `charges`, and `entity_id` which fail against the schema; fixed to query the actual table
    columns `item_sn`, `item_charges`, and `char_entity_id`.
  - Escaped and parameterized input values across buyer, trader, dynamic zones, and lockouts
    (`welcome_message`, `search_string`, `character_name`, `expedition_name`, `event_name`, `uuid`),
    preventing SQL injection and quote truncation bugs.
  - Guarded against empty input collections in batch methods (`delete_by_many_instances`,
    `get_characters_with_dz`, `get_lockouts_by_characters`, `get_lockouts_by_names`, `insert_lockouts`,
    `add_lockout_duration`), preventing MySQL syntax errors from empty `IN ()` clauses.
  - Safe arithmetic for timer remaining and lockout duration calculations avoiding signed underflows.
- Kept C++ behavior in batch 2:
  - `TraderRepository::update_item` and `CharacterExpModifiers::SetEXPModifier` perform replace writes.
  - Safe-return and zone-in coordinates format with six decimals matching C++ `std::to_string`.
  - `NpcTypesRepository::GetOpenIDInZoneRange` partitions IDs by zone range `[zone_id * 1000, zone_id * 1000 + 999]`
    and returns 0 on overflow.
  - `BuyerBuyLinesRepository::GetWelcomeData` queries distinct buyers and row count from the buyer table.
- The third zone repository batch ports 34 methods from 14 hand-written upstream headers:
  `character_corpses`, `character_evolving_items`, `character_parcels`, `char_recipe_list`,
  `inventory_snapshots`, `account_flags`, `adventure_stats`, `command_subsettings`,
  `merc_stance_entries`, `merc_subtypes`, `mercs`, `bot_inspect_messages`,
  `bot_inventories`, and `bot_spell_settings`.
  With this batch, all 54 hand-written repositories in upstream EQEmu 1d9cb5c `common/repositories/`
  with custom persistence logic are ported. The remaining candidate headers from the original 71-file
  estimate (spells/buffs, permanent merchantlist, loot tables, AA abilities/ranks, tasks/activities,
  factions, pets, data buckets) define only base methods in upstream C++, which are generated
  directly into `crates/eq-db-repos/src/tables` and supported by base `Repo<T>` methods.
- Fixed vs C++ in batch 3:
  - In `BotInventoriesRepository::SaveAllArmorColors`: C++ wrote only 7 format placeholders `{}`
    in `IN (...)` while passing 8 armor slot arguments (`slotHead`, `slotChest`, `slotArms`, `slotWrist1`,
    `slotWrist2`, `slotHands`, `slotLegs`, `slotFeet`). This shifted `slotFeet` (19) into the
    `owner_id = {}` placeholder and dropped the real `owner_id` argument entirely, updating only bots
    owned by id 19 and omitting `slotFeet`. Fixed to format all 8 slots in `IN (...)` and match the
    owner's bots properly.
  - In `MercSubtypesRepository::GetSubtype`: C++ generated `WHERE class_id = {} AND proficiency_id = {}`,
    but column `proficiency_id` does not exist in `merc_subtypes` (which has `tier_id`), causing a MySQL
    error 1054. Fixed to query `tier_id` matching caller `m->GetTierID()`.
  - In `BotInspectMessagesRepository::SaveAllInspectMessages`: C++ generated `INSERT INTO ... VALUES (SELECT ...)`,
    which is invalid MySQL syntax for subqueries in `VALUES`, and failed to escape `inspect_message`.
    Fixed to valid `INSERT INTO ... SELECT ...` with escaped message.
  - Escaped string inputs across `CharacterParcels` (`character_name`), `AccountFlags` (`p_flag`, `p_value`),
    `CommandSubsettings` (`parent_command`, `sub_command`), `CharacterCorpses` (`entity_variables`), and
    `BotInspectMessages` (`inspect_message`), preventing SQL injection and quote truncation.
  - Guarded against empty input slices in `bury_instances` and `insert_update_many`, preventing MySQL
    syntax errors from empty `IN ()` or `VALUES ()`.
- Kept C++ behavior in batch 3:
  - `AdventureStatsRepository::update_adventure_stats_entry` maintains LDoN theme prefix mapping
    (GUK, MIR, MMC, RUJ, TAK) with win/loss counters, inserting row on first win/loss or updating counter.
  - `CharacterParcelsRepository::get_next_free_parcel_slot` searches starting from slot 1 up to `max_slots`,
    returning -1 (`INVALID_INDEX`) when full.
  - `CharRecipeListRepository::insert_update_many` performs `ON DUPLICATE KEY UPDATE char_id = char_id` to
    leave existing recipe records unchanged.
  - `CommandSubsettingsRepository::get_all` synchronizes the database with default static records, inserting
    missing base entries and deleting unlisted commands.
- Next repository work: complete bot subsystem repository integration when porting the bot SDK and zone bots.
- The fourth zone repository batch ports 45 methods across 18 headers:
  `character_buffs`, `character_spells`, `character_memmed_spells`, `merchantlist`,
  `loottable_entries`, `lootdrop_entries`, `aa_ability`, `aa_ranks`,
  `character_alternate_abilities`, `tasks`, `task_activities`, `character_tasks`,
  `faction_list`, `faction_values`, `pets`, `base_data`, `db_str`, and `character_peqzone_flags`.
  With this batch, all 71 repository headers in the original inventory estimate are implemented.
- Fixed vs C++ in batch 4:
  - In `PetsRepository::GetPoweredPetEntry`: C++ interpolated `pet_type` raw into SQL: `WHERE \`type\` = '{}'`,
    vulnerable to SQL injection. Fixed to escape `pet_type`.
  - In `LoottableEntries`, `LootdropEntries`, `TaskActivities`, and `CharacterTasks`: batch `IN ({})` queries
    now guard against empty input collections, returning empty results or 0 affected rows instead of generating
    malformed MySQL syntax `IN ()`.
  - In `CharacterBuffs`, `CharacterSpells`, `CharacterMemmedSpells`, and `CharacterAlternateAbilities`:
    save operations safely guard empty slices when performing batch replacements and insertions,
    preventing empty `VALUES ()` syntax errors.
- Kept C++ behavior in batch 4:
  - `CharacterBuffs::save_character_buffs` deletes existing buffs for a character before replacing active buffs.
  - `Merchantlist::get_merchant_entries_for_zone` preserves the full multi-tier subquery matching `Zone::LoadMerchants`.
  - `FactionValues::set_character_faction` uses `ON DUPLICATE KEY UPDATE` to preserve upsert semantics for temp and permanent values.
  - `BaseData` and `DbStr` preserve exact caret-separated file line formats matching `base_data_repository.h` and `db_str_repository.h`.

### RoF2 packet layer (`crates/eq-rof2`) - live-tested (every real-client session above runs through it)
- Ported from upstream EQEmu 1d9cb5c `common/patches/rof2.cpp` (with `rof2_ops.h`, `rof2_structs.h`,
  `eq_packet_structs.h`, `emu_oplist.h`, `utils/patches/patch_RoF2.conf`). All 113 ENCODEs and 70 DECODEs,
  `SerializeItem`, and the slot converters are ported. Struct layouts come from a header dump (a
  header-only MSVC program that prints `sizeof`/`offsetof` of upstream's headers; `pdbgen --json`): 364
  structs with compile-time size and offset asserts, checked against an MSVC compile of the same headers.
- Upstream changes (newer than the 23.8.1 release) that are in: `OP_MercenarySwitch` (opcode 0x1b37; numbered
  mid-list, so every later emu opcode number moves up by one, which is internal only), the new
  `OP_MercenaryDataUpdate` size and the one trailing `MercUnk05`, and in `SerializeItem` the evolving block:
  `instance_id`/`parcel_item_id` carry the evolve unique id except in parcel and merchant packets, and the
  progress is recomputed (`CalculateEvolveProgression`) from the current amount and the evolving-items
  cache's `required_amount` (`ItemInstance::evolve_current_amount` / `evolve_required_amount`; progress 0
  when the id is not cached or the amount is not positive).
- Tested: 3,646 vectors (2,476 encode, 1,170 decode, 193 opcodes) recorded by a C++ oracle (upstream's real
  rof2.cpp, linked against upstream's `common.lib` from a scratch build) match byte for byte; random and
  truncated input never panics. The vectors cover evolving items in every item packet type, with and without
  a cached `required_amount`, and OP_MercenaryDataUpdate with several mercenaries.
- Item packets carry `EQ::ItemInstance*` pointers, not bytes. The caller passes an `ItemResolver` in
  `Context` that maps those pointer values to `ItemInstance`s. A Rust world or zone has to supply it.
- Evolving items: the C++ sends 4 uninitialised stack bytes in `EvolvingItem_Struct` (`unknown005[4]`), and
  the Rust sends zeros. The oracle compiles rof2.cpp with that one struct zeroed (`harness/patch_rof2.py`).
- `bool` fields of the emu structs are read and copied as `u8`. The vectors only use 0 and 1 (other values
  are undefined behaviour in the C++).
- `Context::now` stands in for `time(nullptr)` (OP_TaskDescription). The caller sets it, and the default is 0.
- An opcode with no `patch_RoF2.conf` line gets wire opcode 0, which is what the C++ stream sends.
- Not ported: `RoF2::Register` / `Reload` (stream identification and opcode-file reload) and the opcode
  bypass. Those belong to the stream layer that world and zone will need.
- Extensions: a server fork registers one or more `Extension`s through `eq_rof2::register` (opcode names
  numbered after the stock ones in registration order, `patch_RoF2.conf` lines, encoders and decoders tried
  in registration order, `item_fixup`, `say_link_body_size`, `placeable`; `Extension::NONE`), and the
  `encode_stock`/`decode_stock`/`decode_emu_stock` entry points skip them. `Context::extra_aa` carries the
  PlayerProfile AA entries beyond the emu struct's 240. Nothing is registered by default; no fork code is in
  this crate. The extension test registers two.
- World reads the vanilla emu layouts (CharacterSelectEntry_Struct 338 bytes).

### world (`crates/world`, `rust-world`) - live-tested 2026-11-29 (RoF2 login, character select, enter world into a C++ zone; with Rust loginserver, eqlaunch, queryserv, ucs and 5 C++ zones). Character creation live-tested too: a RoF2 client created a Human Warrior and entered West Freeport. Character delete live-tested 2026-11-29 (scripted real-client run, 14/14 checks: created a throwaway Human Warrior, deleted it through the client confirmation dialog, gone from character select, pre-existing characters preserved, DB soft delete: renamed to `<name>-deleted-<time>` with `deleted_at` set)
Ported from vanilla upstream EQEmu 1d9cb5c, with no fork behaviour (fork-specific character rules, per-IP policy changes and so on live in a fork's own crate that implements the
hooks below). Struct layouts are generated from a layoutdump of the upstream headers
(`tools/regen_structs.sh`, compile-time size/offset asserts; field names checked against the headers
with `tools/check_structs.py`), `src/ops.rs` from `servertalk.h`, rule defaults (1,003 rules) from
upstream `ruletypes.h` (`tools/gen_rules.py`).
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
  membership, char info (equipment, tints, binds repair, the item's Hero's Forge model when the
  inventory row has no ornament),
  name approval and reservation, random names, char create request, character creation (SoF+
  validation against `char_create_combinations`, start zones, skills/languages, starting items,
  `SaveCharacterCreate` rows), delete (soft/hard), checksums,
  enter world (go home/tutorial checks, instances, group rows, MOTD, mail key, chat server at the
  LocalAddress for local clients),
  zone auto-boot, IncomingClient, AcceptWorldEntrance, ZoneServerInfo/ZoneUnavail; boot cleanup
  (groups, raids, guild online, snapshots, trader/buyer, buckets, corpses, instances, timers).
- Hooks for forks (`src/hooks.rs`; `World::hooks: Arc<dyn WorldHooks>`, every default is upstream;
  `rust_world::run(dir, Hooks { world, rules })`, `Hooks::vanilla()`, `Rules::with_defaults(table)`):
  W1 `client_packet` (before the stock dispatch; `Some(keep_going)`), W2 `client_connected` (a non-zoning
  login reaching character select) / `client_dropped`, W3 `char_select_characters` (the account's
  characters, before the 12-entry cut), W4 `char_select_prefetch` / `char_select_entry_start` (after class
  and deity are set) / `char_select_entry_end` (after the equipment), W5 `before_char_info` (packets sent
  right before OP_SendCharInfo), W6 `allow_create` (false answers OP_ApproveName 0), W7
  `adjust_new_character`, W8 `after_create` / `after_delete`, W9 `who_class`, W10 `ip_exempt` /
  `ip_over_limit` / `enter_world_ip_check`, W11 `fresh_login_group`, W12 `client_checksum`, W13
  `name_char_ok`, W14 `zone_message` (before the stock relay), W15 `extra_character_tables` (hard delete).
  `Client::send_char_info(id)` takes no set: a fork keeps its own per-client state in the hook.
- Not ported: telnet console (world.cpp `console`, so tells to `*name` and console chat echo go
  nowhere), EQW/web interface and the HTTP API, AdventureManager (LDoN; adventure opcodes are
  dropped), SharedTaskManager (ported: see "Zone and world shared tasks"), world's DynamicZone cache (dz messages

  nowhere), EQW/web interface and the HTTP API, SharedTaskManager (shared task opcodes dropped), world's DynamicZone cache (dz messages
  that only route to a character are handled, cache updates are broadcast unchanged, DzCreated /
  member status / bulk status / seconds-remaining are dropped, no expiry), world-side PlayerEventLogs
  (events are dropped unless `Logging:PlayerEventsQSProcess` sends them to queryserv), the world event
  scheduler, WorldContentService zone routing to static global instances, Titanium/SoF..RoF clients,
  the CLI commands, `UpdateOrphanedRules` / `UpdateInjectedRules` / `RestoreRuleNotes` (they would
  delete or rewrite rules this build does not know), auto database updates, the content database,
  `ZoneStateSpawns` purges, legacy (pre-servertalk) peers, log settings.
- Differences from upstream: char select reads every character of the account and cuts to 12 after the
  hook (upstream limits the query: same list); the mail key is written with one UPDATE (upstream:
  FindOne + UpdateOne, which also logs a missing row); items for char select and starting items are read from `items` instead of shared
  memory (no hotfix); the RoF2 opcode table is compiled into eq-rof2 (upstream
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
- Live-tested as listed in the heading. Also tested with fakes: zones/launcher/UCS/loginserver over localhost TCP
  (`tests/servertalk_hub.rs`) and a RoF2 client over UDP through login, char select, create and enter
  world (`tests/client_flow.rs`, needs `EQEMU_SERVER_DIR` and the database; writes only
  `zz_rustworld_*` copies; vanilla expectations: no character-set packet, the class is stored as chosen,
  no buckets).

### zone core (`crates/zone`, `rust-zone`) - live-tested 2026-11-29 and 2026-11-30
- Live-tested 2026-11-29: a RoF2 client went from a C++ zone into rust-zone (static qeynos2) through rust-world, walked, chatted (say, the UCS channel joins) and camped; character_data saved zone 2 and the camp position, and the currency row was unchanged. With rust-login, rust-world, rust-ucs, rust-queryserv and C++ zones alongside.
Ported from **vanilla upstream EQEmu** (github.com/EQEmu/EQEmu main 1d9cb5c, 2026-11-17), with no fork
behaviour: a fork plugs in through `ZoneHooks`, `NpcHooks`, `ItemHooks` and a rule table (below). The
emu structs (`src/structs.rs`) are generated from a layoutdump of the upstream headers
(`pdbgen --json`, names in `tools/structs.txt`), the 1,003 rule defaults from upstream `ruletypes.h`
(`tools/gen_rules.py`). What each C++ function became:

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
  `GetZoneDescription`. Not ported: map/water/pathing, LDoN traps, DZ templates, grids,
  spawn conditions/groups/spawn2, corpses, traps, adventure, ground spawns, objects, doors, blocked
  spells, veteran rewards, alt currencies, NPC emotes, AA, base data, global buffs (merchants ported in merchant.rs),
  mercs, petitions, data bucket cache, instance timers, zone state saving, `ClearExpiredRespawnTimers`
  and `QGlobalPurge` (DELETEs the C++ runs at boot), quest hot reload.
- **common/zone_store.cpp**, **common/content/world_content_service.cpp**,
  **content_filter_criteria.h**, **common/eqtime.cpp**, **common/timer.cpp**, **common/rulesys.cpp**
  (`LoadRules/SetRule`, every ruletypes.h default generated by `tools/gen_rules.py`),
  **common/strings.cpp** (ToInt/ToUnsignedInt/ToFloat/ToBool/IsNumber/MillisecondsToTime),
  **common/eqemu_config.cpp** (the zone's fields).
  The zone rule defaults (`rule_defaults.rs`) are upstream's (1,003 rules, `tools/gen_rules.py` on
  1d9cb5c's `ruletypes.h`): e.g. `Inventory:EnforceAugment*` true, `Character:AllowCrossClassTrainers`
  false, `Character:MaxLevel` 65, `Zone:AutoShutdownDelay` 60000. `Rules::with_defaults(table)` takes a
  fork's table; an unknown rule name panics in the getters (a typo) and `set` ignores it.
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
  `ZoneChange`, `ChannelMessage`, `WhoAllRequest` (/who all), `Jump`.
  `Handle_Connect_OP_ZoneEntry` follows the C++ order: auth/antighost, account, the guild/LFG
  select, SetIngame, shared plat, the character loads below, safe-point fix, LDoN clamps, empty buffs,
  group clear, OP_PlayerProfile, OP_ZoneEntry (hp 1, z+6), OP_ZoneSpawns, OP_TimeOfDay,
  OP_CharInventory (the real inventory, see "zone items" below), OP_XTargetResponse, OP_Weather,
  OP_NewZone.
  Not ported (no packet sent): factions, AA quest APIs (the rest is in "zone alternate advancement" below), tribute, guilds (MOTD, members,
  ranks), groups, raids, familiars and suspended minions (the current pet is in "zone pets"), buffs (LoadBuffs/SaveBuffs), key ring, bot settings,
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
  character_data only**, plus the inventory snapshot (see "zone items") and the current pet (see "zone pets"): the C++ also writes buffs,
  tribute, timers and tasks, which this port neither loads nor writes, so those rows are untouched),
  `~Client` (UpdateWho(2), Save(2), RemoveAuth, OP_DeleteSpawn to others), `SendZoneInPackets`
  (SpawnID appearance, OP_NewSpawn to others, PVP appearance, OP_RaidUpdate name packet; not: AA
  stats, exp, guild), `FillSpawnStruct` (no equipment/light/illusions/HP ratio), `MakeSpawnUpdate`,
  `UpdateWho`, `Message`, `MessageString` (simple and formatted), `ChannelMessageReceived` (say,
  shout, auction, OOC, broadcast, GMSay, tell, UCS relay, emotes; anti-spam; the karma/level and
  revoked checks), `ChannelMessageSend`, `WhoAll`, `Kick`, `WorldKick`, `Disconnect`,
  `SendLogoutPackets`.
- **zone/zoning.cpp**: `Handle_OP_ZoneChange` (all zone modes, zone-point lookup, routing
  middleware, restrictions, expansion check), `SendZoneCancel`, `SendZoneError`, `DoZoneSuccess`,
  `CanEnterZone`, world's ZoneToZone reply (`SetZone` saves character_data). Instances: see "Zone instances and dynamic zones". Not ported: ProcessMovePC's per-mode extras, zone sharding, EVENT_ZONE.
- **zone/entity.cpp**: id pool (1..1500, then above), AddClient/RemoveClient, by name/lsid/charid/
  account, QueueClients, QueueCloseClients (distance test over all clients instead of the close-mob
  cache), `SendZoneSpawnsBulk`, `ChannelMessage`, `ChannelMessageFromWorld`, `MessageStatus`,
  `UpdateWho`, `Save`, `Clear`.
- **zone/zonedb.cpp, common/database.cpp, common/shareddb.cpp**: `LoadCharacterData`, MemmedSpells, SpellBook, Languages, LeadershipAbilities, Skills, Currency,
  MaterialColor, Bandolier, PotionBelt, BindPoint, `SaveCharacterData`, `SaveCharacterCurrency`
  (ZeroPlayerProfileCurrency), `SaveCharacterBinds`, `SetIngame`, `GetMailKey`, `GetSharedPlatinum`,
  `CharacterDataRepository::GetTotalTimePlayed`, `GetInstanceVersion`, `GetServerType`, `GetZoneTimezone`,
  `LoadZoneFlags`, a character-scoped data bucket read.
- Upstream changes (newer than the 23.8.1 release) that the port follows: `Handle_OP_ClientUpdate` (#4975: the
  position broadcast follows `m_Position`/`m_Delta` changes), `GetTotalTimePlayed` (`SUM(time_played)`
  read with `Strings::ToUnsignedInt`: a sum that does not fit 32 bits reads 0), the
  `m_clear_wearchange_cache_timer` (10 minutes, in the 6 s tic), `IsContentFlagEnabled` with
  `enabled == 1` (`is_content_flag_enabled`; the enabled-flag list used by the content filter SQL
  still takes any non-zero value, as upstream does).

Kept C++ behavior worth knowing:
- `Handle_OP_ClientUpdate` reads `prevAnimation` from the packet (`int32 prevAnimation = ppu->animation`
  just before `animation = ppu->animation`), so an animation change alone never counts as a position
  update; a non-zero delta always does.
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
MultiLineMsg) are dropped when short; KickPlayer with no name and no account kicks no one
(the C++ reads an uninitialized pointer); a mail key under 8 chars gives an empty short key (the
C++ substr throws); a CRC-only datagram is dropped. Data loss: Save skips character_currency,
character_bind or character_data when that table's query failed at zone-in (the C++ saves the
profile's zeros over the real row); each LoadCharacter* stays independent, as in the C++. At most
4096 client UDP datagrams wait for the main loop; more are dropped and counted (memory bound).

Differences: deflate output is miniz_oxide's, not zlib's (see eq-stream); all client packets go
reliable (the C++ sends a few unreliable); filters (`SetServerFilter`) are not applied; float to
int position conversions saturate where the C++ is UB.

Zone point list order: `LoadStaticZonePoints` does `LinkedList::Insert` (head), so the list, `OP_SendZonepoints` and the closest-point searches run in reverse load order; matched in `static_zone_point_list`. Empty PP buff slots are `SPELLBOOK_UNKNOWN` (0xFFFFFFFF).

Tests: unit tests pinned to the C++ (conversions, packet bodies, NewZone fill, zone points,
weather, rules, content filter SQL text, Strings::*, EQTime, Timer); `itest.rs` fake world over
TCP (boot/shutdown/incoming client/accept/zone-to-zone/reconnect/shutdown-all, no DB); with
`EQEMU_SERVER_DIR`: zone data from scratch copies, and `itest_client.rs`: fake world + two fake RoF2
clients over compressed UDP through boot -> incoming client -> zone-in (packet order) -> spawns of
each other -> movement -> say/OOC via world -> /who all -> camp/logout, checking the
`zz_rustzone_character_data` row the save wrote.

Least certain with a real client: whether the RoF2 client finishes loading without the packets
not sent yet (tribute, HP/stat updates, guild MOTD; the AA packets are in "zone alternate advancement").

**Hooks for forks** (`src/hooks.rs`, `Server::hooks: Arc<dyn ZoneHooks>`, default `Vanilla`;
`rust_zone::run(args, dir, Hooks { zone, npc, rules })`, `Hooks::vanilla()` for upstream; PLAN §5.6).
Every default is the upstream behaviour:
- Z1 `client_packet(z, client, op, d) -> bool`: a connected client's packet before the stock dispatch.
- Z2 `character_loaded(z, client, char_id, &mut pp)`: after LoadCharacterData.
- Z3 `before_profile_send(z, client, &mut pp, &mut extra_aa)`: OP_PlayerProfile is about to be queued;
  `extra_aa` reaches eq-rof2's `Context::extra_aa` (`Client::extra_aa`).
- Z4 `complete_connect` / `client_tick` (the 6 s tic, after the stock autosave) / `client_dropped`
  (`~Client`, before the save).
- Z5 `camp_delay_ms(z, client) -> Option<u32>` (default `None`): `Some(ms)` starts the camp timer before
  the GM fast-camp rule is read; `None` = upstream (GM rule, else 29000). The plan's `u32` default 29000
  would put the GM rule in front of a fork's instant camp; upstream order is kept for `None`.
- Z6 `zone_version(rules, zone_id, version) -> i32`: the instance version of `ZoneStore::zone` and
  `zone_with_fallback` (`ZoneStore::hooks`, set by `run`). `load_static_zone_points` takes its version
  from `NpcHooks::content_version`.
- Z7 `leave_group_on_disconnect() -> bool` (default true): checked in `on_disconnect`; groups are not
  ported, so it has no effect yet.
- Z8 `shutdown(z)`: Zone::Shutdown, before the stock save and WorldKick of every client (upstream
  already does that).
- Z9 `world_message(z, op, d) -> bool`: a servertalk message before the stock `world_handle_message`.
- `aa_instant_cast(z, client, rank_spell) -> bool` (default false): true casts that AA's spell at once
  (`Server::instant_aa_cast`: DoCastingChecksOnCaster + SpellFinished, no cast bar, cast time 0, even while
  casting); stock does that only for a bard's 0 cast time AA while casting.
- U1 `Hooks::rules`: the rule table `Rules::with_defaults` starts from.
- `NpcHooks` (below) and `ItemHooks` (zone items) stay separate traits.

### zone items and inventory (`crates/zone`) - live-tested 2026-11-29 (with NPCs)
- Live-tested 2026-11-29 (scripted real-client run, 15/15 checks): rust-zone with NPCs and real inventory in qeynos2: 177 NPC spawns, latin1 names, targeting, client currency/equipment/inventory = DB, camp, DB currency and 275 inventory rows unchanged, zone saved, re-entry. No crashes; only unhandled RoF2 opcodes were logged (such as OP_FloatListThing).
Ported from **vanilla upstream EQEmu** (github.com/EQEmu/EQEmu main 1d9cb5c, 2026-11-17). What each
C++ function became:

- **common/item_data.cpp / item_data.h** (`item_data.rs`): `IsEquipable`, `IsClassCommon/Bag/Book`,
  the item/bag/effect constants, `GetPlayerRaceBit`, `GetPlayerClassBit(GetPlayerClassValue)`,
  `Deity::GetBitmask`. Not ported: `IsType1H/2HWeapon`, `IsPetUsable`, `IsQuestItem`,
  `ConvertAugType*` (nothing here calls them).
- **common/shareddb.cpp, items** (`item_data.rs`): the `LoadItems` row fill (every vanilla field and
  the `Items:Disable*` rules; the `disable*` variables never apply, as in the C++, whose content_db
  variable cache is empty) from `ItemsRepository` rows, and `GetItem`. Items come from an
  `ItemSource` trait. The stock `DbItems` reads rows by id on first use and keeps the ones found (unknown ids, which clients choose, are not kept); a failed
  items query at zone-in fails the inventory load (no inventory saves), never reads as a missing item. (Shortcut:
  the C++ maps all ~345k items from shared memory. A shared-memory `ItemSource` over the
  `crates/tools` layout can replace `DbItems` without other changes.)
- **common/item_instance.cpp** (`item_instance.rs`): the instance (charges, price, colour,
  attunement, merchant fields, serial number with the `guids` set, exp/scaling flag, ornaments,
  recast timestamp, evolving details, contents, custom data), the constructors, `Clone`,
  `IsStackable/Charged/Expendable/Weapon/Ammo`, `IsEquipable(race,class)`, `IsEquipable(slot)`,
  `IsAugmentable`, `AvailableWearSlot`, `AvailableAugmentSlot`, `IsAugmentSlotAvailable`,
  contents (`GetItem/PutItem/PopItem/DeleteItem/Clear/ClearByFlags/FirstOpenSlot/
  GetTotalItemCount/IsNoneEmptyContainer`), augments (`GetAugment/GetAugmentItemID/PutAugment/
  RemoveAugment/IsAugmented/GetAugmentIDs/ContainsAugmentByID/GetAugmentEvolveUniqueID`),
  `Get/SetCustomDataString`, `IsSlotAllowed`, `IsDroppable`, `GetOrnamentHeroModel`,
  `SetEvolveEquipped` (the flag, not its timer). `SharedDatabase::CreateBaseItem` is
  `ItemInstance::create_base`. Not ported:
  - `ScaleItem`, the scaled ItemData copy of charm items. Only stats differ, and the RoF2
    serialiser sends the unscaled item.
  - item timers and the evolve timer.
  - `UpdateOrnamentationInfo`/`IsOrnamentationAugment` and `CanTransform`.
  - the `GetItem*` stat totals (stats are not ported), `RemoveTaskDeliveredItems` and
    `TransferOwnership`.
- **common/inventory_profile.cpp** (`inventory_profile.rs`) and the RoF2 inventory lookup of
  **common/eq_limits.cpp** (`DynamicLookup(RoF2, gm)` from World:ExpansionSettings and
  World:UseClientBasedExpansionSettings): `GetItem`, `PutItem`, `PushCursor`, `GetCursorItem`,
  `SwapItem` (with its fail states), `DeleteItem`, `CheckNoDrop`, `PopItem`, `HasSpaceForItem`,
  `HasItem`, `HasItemByUse`, `HasItemByLoreGroup`, `HasEvolvingItem`, `HasItemEquippedByID`,
  `FindFreeSlot`, `FindFreeSlotForTradeItem`, `FindFirstFreeSlotThatFitsItem(WithStacking)`,
  `CalcSlotId` (both), `CalcBagIdx`, `CalcSlotFromMaterial`, `CalcMaterialFromSlot`,
  `CanItemFitInContainer`, `SupportsContainers`, `GetAugmentIDsBySlotID`, `FindBrightestLightType`,
  `SetGMInventory`, `PushItem`. Not ported (no callers here yet): `GetSlotByItemInst`,
  `SupportsClickCasting`, `SupportsPotionBeltCasting`, `CountItemEquippedByID`,
  `(Has|Count)AugmentEquippedByID`, `Set/GetCustomItemData`, `GetItemStatValue`.
- **common/shareddb.cpp, inventory** (`inventory_db.rs`): `GetInventory`, `GetSharedBank`,
  `SaveInventory`, `UpdateInventorySlot`, `UpdateSharedBankSlot`, `DeleteInventorySlot`,
  `DeleteSharedBankSlot`, `SaveCursor`, `VerifyInventory`, `GetItemRecastTimestamps`,
  `ClearOldRecastTimestamps` and `GetAccountIDByChar`; from zonedb.cpp, `NoRentExpired` and
  `SaveCharacterInvSnapshot`. `GetInventory` covers the client-version/expansion checks, charges,
  attunement, colour, ornaments, recast timestamps, augments, cursor bag rows going to the cursor
  queue, and the guid rewrite `ReplaceMany`.
- **zone/inventory.cpp, client_process.cpp, client_packet.cpp** (`inventory.rs`):
  - The zone-in load and send of `Handle_Connect_OP_ZoneEntry`: `ClearOldRecastTimestamps`, the
    `SetGMInventory` switches, `GetInventory`, then `BulkSendInventoryItems` (with the linkdead-trade
    return, `RemoveNoRent`, `RemoveDuplicateLore` and `MoveSlotNotAllowed`), then the queued cursor
    items as limbo `OP_ItemPacket`s. A character with no rows gets no `OP_CharInventory` at all, as
    in the C++.
  - The handlers: `Handle_OP_MoveItem` (inside a transaction, as `TransactionBegin/Commit`),
    `Handle_OP_DeleteItem` and `Handle_OP_ItemLinkResponse`.
  - `SwapItem`: slot validation, the "summon" no-op, destroy from the cursor, the banker distance
    check, the stack count check, the recursive no-source swap, the shared bank `VerifyInventory`,
    the WorldKick for no-drop into the shared bank, trade slots with no partner, stacking,
    splitting, whole-stack moves, attuning on equip, the race/class/deity/level fail messages, and
    the saves of step 7.
  - `SwapItemResync` (the copper coin token, then a resend or OP_DeleteItem) and
    `DeleteItemInInventory` (OP_DeleteItem / OP_DeleteCharge / OP_MoveItem replies, one per
    quantity).
  - `SummonItem`: all the augment checks and messages with RoF2 item links, recast timestamps,
    attune, ornaments, and the equip-slot fallback to the cursor.
  - `PushItemOnCursor`, `PutItemInInventory`, `SendItemPacket` (OP_ItemPacket /
    OP_ItemLinkResponse), `SendCursorBuffer`, `CheckLoreConflict`, `IsValidSlot`, `IsBankSlot`,
    `IsAugmentRestricted`, `CanTradeFVNoDropItem`, `SharedDatabase::CreateItemLink`, and the
    inventory snapshot of `Save` and of the client tic.
  - Item packets carry the instance pointers the RoF2 encoder resolves. Each client keeps the
    `eq_rof2::ItemInstance` views of its queued item packets until they are encoded.
- Not ported in those files (where it is part of a move, the move is still made and only the extra
  step is skipped):
  - quest events (EVENT_EQUIP_ITEM, EVENT_UNEQUIP_ITEM, EVENT_DESTROY_ITEM), player event logs
    (ITEM_DESTROY, ITEM_CREATION, POSSIBLE_HACK) and item discovery.
  - `CalcBonuses`/`ApplyWeaponsStance`, `SetMaterial` and `SendWearChange` (worn appearance), the
    auto-attack timer reset, the AFK timer and the casting kick.
  - the buyer checks (`CheckIfMovedItemIsPartOfBuyLines`) and the trader's satchel re-put for pre-RoF2 clients (a trader moving a satchel or what is in it ends trader mode, ported).
  - world containers (tradeskill objects): a move to or from slots 4000-4009 is refused.
  - trades: a move into a trade slot from the cursor returns the item to the cursor, as with no
    partner.
  - `InterrogateInventory` and `DisenchantSummonedBags` (Inventory:TransformSummonedBags is logged).
  - alcohol: the intoxication and the skill-up of `Handle_OP_DeleteItem`. The drink is still
    consumed.
  - the database rows of evolving items. Existing `character_evolving_items` rows are read for the
    packet; the C++ also inserts missing rows, recomputes progression, soft-deletes on destroy and
    updates the row after a move.
  - `DropItem`, `NukeItem`, bandoliers, dyes, `OP_MoveMultipleItems`, `DecreaseByID`, merchants,
    parcels, and the lazy bank load near a banker. (`MoveItemCharges`, `PutLootInInventory` and
    `AutoPutLootInInventory` are ported with NPC loot, see "NPC loot and corpses".)
- `EntityList::GetClosestBanker`: the nearest class 40 NPC by X/Y distance, from the NPC list; with
  none in range a bank or shared-bank move kicks the client ("Inventory desync"), as in zone.exe.

Hooks for forks: a fork registers `item_data::register_hooks(Box<dyn ItemHooks>)` once at startup. Every
method defaults to the vanilla behaviour:
- `on_item_loaded(&self, row: &Items, item: &mut ItemData)` (default: nothing): adjust an item as it is loaded.
- `is_equipable(&self, item, race, class) -> bool` (default `ItemData::IsEquipable`).
- `equip_slots(&self, inst) -> u32` (default: the item's Slots).
- `on_swap(&self, inv, from, to, number) -> Option<bool>` (default None: the vanilla move).
- `ItemSource` (see above) and `Items::bankers` are the other extension points.

Kept C++ behaviour worth knowing:
- `SaveCursor` stores the cursor front at slot 33 and the queued items at 6011, 6012, ... Those are
  also the slots of the front bag's contents (`CalcSlotId(33, i)` = 6010 + i), so a bag with
  contents on the cursor and a cursor queue overlap in the table. On load, every 6010-6209 row
  becomes a separate cursor item.
- `GetInventory` returns false for a character with no inventory rows: no OP_CharInventory is sent
  and the shared bank is not read. It rewrites every row's `guid` with a new serial number.
- `SetOrnamentHeroModel(item->HerosForgeModel)` at load: the row's `ornament_hero_model` is ignored.
- `RemoveDuplicateLore` tests `(uint64)1 << slot_id` for every slot id up to 11409. The shift wraps
  at 64 on x86, so bag and bank slots whose `slot & 63` is above 33 are never checked.
- `HasItem`/`HasItemByUse`/`HasItemByLoreGroup` on the cursor walk the queue past non-bag items and
  stop at the first bag: the C++ `continue` skips the "only the visible cursor" break.
- `HasItemByLoreGroup` compares the signed lore group with the unsigned argument (lore group -1
  matches 4294967295).
- `IsSlotAllowed(slot)` for a negative slot tests bit `slot & 31` (an x86 shift).
- `InventoryProfile::SwapItem` into a bag slot whose parent is not a bag, or into a slot that can
  hold nothing (world slots, out-of-range ids that pass the checks), returns success and destroys
  the item (`MarkDirty`). `PutItem` does the same. `PutItem(slotCursor)` replaces the front and
  drops the next queued item; no client path reaches it with a queue.
- The default `World:ExpansionSettings` (16383) lacks the HoT bit, so with client-based settings
  off, general slots 9 and 10 are disabled for non-GMs. A GM inventory keeps them.
- `DeleteItemInInventory(slot, 0)` with an item left sends nothing. A stackable or charged item
  that is partly used sends one OP_DeleteItem/OP_DeleteCharge per charge removed.
- `GetSharedBank` deletes a shared bank row it cannot place (via `SaveInventory(char, nullptr,
  slot)`). Rows are placed in the order the database returns them (InnoDB primary key order).

Fixed vs C++ (crashes and data loss):
- `InventoryProfile::SwapItem` between a container and one of its own bag slots (including the
  cursor and 6010-6209) is refused with swapNotAllowed. The C++ destroys the bag or leaves a
  dangling pointer to its content (use-after-free).
- `InventoryProfile::DeleteItem(slotCursor, qty)` that leaves charges puts the item back without
  popping the next queued cursor item, which the C++ loses.
- `Client::SwapItem` from a world-container slot (4000-4009) with no container open is refused. The
  C++ swaps (destroying the destination item) and then dereferences the missing source item.
- A database error while loading the inventory blocks every inventory write for that client, and
  is logged. The C++ sees an empty inventory, and its later saves (`SaveCursor`, moves) overwrite
  the stored rows.
- The serial counter wraps instead of overflowing when it skips known guids near INT32_MAX.

Differences:
- A failed save query stops that save; the C++ logs it and goes on with the next statement.

Tests:
- `tests/inventory_oracle.rs`: 9,103 results from 300 scenarios match byte for byte, including
  every serial number. A C++ oracle recorded them (`harness/items`: the real upstream
  item_instance.cpp, inventory_profile.cpp, item_data.cpp and eq_limits.cpp, with stubs for
  logging, rules and the database). The generator avoids the C++ crash and data-loss cases fixed
  above. Per command: put 2,974, swap 1,483, dump 838, delete 692, cursor 644, pop 399, putaug 327,
  findtrade 187, hasspace 167, findfree 160, hasitem 153, calc 105, firstfit 103, haslore 94,
  nodrop 89, firstfitstack 84, augslot/light/custom 81 each, canfit/calc2 75 each, slotallowed 73,
  hasuse 72, equipable 66.
- Unit tests: the LoadItems row fill, race/class/deity bits, serials, CreateBaseItem charges, custom
  data, ClearByFlags, the RoF2 lookup, the fixed cases, item links, augment restrictions, the
  SwapItem stacking/level/banker/world-slot cases, and that a failed load never writes.
- With `EQEMU_SERVER_DIR` (scratch `zz_rustitems_*` tables, synthetic items):
  - `itest_items.rs` zones a character into rust-zone through a fake world and a fake RoF2 client.
    The character has a bag with contents, a stack, a weapon, a no-rent item, armour of another
    class, two cursor items and a bank item. The test checks OP_CharInventory and the limbo item
    packet, the no-rent deletion and the guid rewrite. It then equips, splits and re-stacks, tries
    the refused equip (fail message, resync packets), takes the bank item out with a banker near,
    destroys the cursor item, camps, zones in again, and compares every `inventory` row and the
    second OP_CharInventory.
  - A second test checks the rows SummonItem writes (the cursor queue at 33/6011, a bag in a
    general slot).

Least certain with a real client:
- whether the RoF2 client accepts the serialised items exactly as it does from zone.exe. The bytes
  come from eq-rof2's SerializeItem (oracle-tested against the C++ rof2.cpp), with serial numbers
  from this zone's counter.
- that no OP_CharInventory is sent for an empty character (the C++ does the same).
- the resync packets.
- bank moves next to a banker NPC (GetClosestBanker reads the NPC list; the itest spawns one).

### zone NPCs and spawning (`crates/zone`: spawn2.rs, spawngroup.rs, npc_types.rs, npc.rs, movement.rs, zone_npcs.rs) - live-tested 2026-11-29
- Live-tested 2026-11-29 (scripted real-client run, 15/15 checks): rust-zone with NPCs and real inventory in qeynos2: 177 NPC spawns, latin1 names, targeting, client currency/equipment/inventory = DB, camp, DB currency and 275 inventory rows unchanged, zone saved, re-entry. No crashes; only unhandled RoF2 opcodes were logged (such as OP_FloatListThing).
Ported from **vanilla upstream EQEmu** (github.com/EQEmu/EQEmu main 1d9cb5c, 2026-11-17); a fork's
differences go through `NpcHooks` (below). Combat and client spell coverage are below. NPC spell AI, loot and quests are pending.
What each C++ function became:

- **zone/zone.cpp**: in `Init`, after the zone cfg: the map, water map and pathfinder for
  `map_name` (`Map::LoadMapFile`, `WaterMap::LoadWaterMapfile`, `IPathfinder::Load`, from
  `server.directories.maps`), `LoadGrids`, `RespawnTimesRepository::ClearExpiredRespawnTimers`,
  `spawn_conditions.LoadSpawnConditions`, `LoadSpawnGroups` (Init fails when it fails, as in the
  C++), `PopulateZoneSpawnList`. In `Process`: `spawn_conditions.Process`, the 1 s `spawn2_timer`
  pass (a point whose Process returns false is removed), the 10 s `initgrids_timer` (then
  `LoadGrid` for every point), and `mMovementManager->Process()` last. `Depop`, `Repop(is_forced)`
  (with `ClearSpawnTimers`), `Despawn`, `SpawnConditionChanged`, `InstantGrids`.
- **zone/spawn2.cpp**: `Spawn2` (constructor with time left / disabled / triggered timer,
  `resetTimer`, `despawnTimer`, `Process` with every early return of the C++, `Reset`, `Depop`,
  `Repop`, `ForceDespawn`, `DeathReset` with `UpdateRespawnTime`, `LoadGrid`,
  `SpawnConditionChanged` for DoNothing/DoDepop/DoRepop/DoRepopIfReady/signals),
  `PopulateZoneSpawnList` (bulk npc_types load, respawn_times for the instance, spawn2 with the
  content filter, spawn2_disabled, the list built with `Insert` = newest first, each point
  processed as it is added), `SpawnConditionManager` (`Process`, `ExecEvent`,
  `UpdateSpawnEvent`, `UpdateSpawnCondition`, `LoadSpawnConditions` with the catch-up of events,
  `FindNearestEvent`, `SetCondition` local/world/remote, `ReloadEvent`, `GetCondition` for this
  zone, `Check`). World's `ServerOP_SpawnCondition` and `ServerOP_SpawnEvent` (worldserver.cpp).
- **zone/spawngroup.cpp**: `SpawnEntry`, `SpawnGroup::GetNPCType` (group and type limits, the
  min/max time window, the condition filter, the chance roll), `SpawnGroupList`,
  `LoadSpawnGroups` and `LoadSpawnGroupsByID` (the same SQL text, `Strings::ToInt/ToFloat` on
  the cells).
- **zone/zonedb.cpp** `LoadNPCTypesData` (single and bulk, the zone's `npctable` cache, the
  aggro/assist radius defaults, the armor tint and npc_types_tint rows, `NPC:DisableLastNames`),
  `UpdateRespawnTime`, `GetSpawnTimeLeft`; **waypoints.cpp** `GetRandomWaypointFromGrid`.
- **zone/npc.cpp** `NPC::NPC` (the fields the spawn packet and movement read: size defaults by
  race/gender incl. the lava dragon and wurm sizes, the Mob speeds, flymode from npc_types or
  Floating for boats, `RemoveNumbers` + `MakeNameUnique`, the AI_Init roambox defaults,
  `AI_Start`'s timers, `SendTo` and the guard spot), `LevelScale`'s level roll (level only),
  `FillSpawnStruct`, `Depop`, `SendPositionToClients`, `HandleRoambox`, `CanPathTo`,
  `GetEquipmentMaterial` (no items). **zone/mob.cpp** `FillSpawnStruct` (every field incl. the
  texture/equipment rules, hero's forge models, the destructible-object block when special
  ability 34 is set, cross-class trainers for the zone-in bulk), both `CreateSpawnPacket`s with
  `SetSpawnLastNameByClass`, `CreateDespawnPacket`, `MakeSpawnUpdate`, `GetAppearanceValue`,
  `SetAppearance` (its packet), `GetHPRatio`, `RandomTimer`, `GetGroundZ`, `FindDestGroundZ`,
  `GetZOffset`, `GetRaceGenderDefaultHeight` (common/races.cpp, generated by
  `tools/gen_race_heights.py`), `IsPlayerRace`, `IsBoat`. **mob_appearance.cpp**
  `GetHerosForgeModel`, `GetEquipmentColor` (no items).
- **zone/entity.cpp**: `AddNPC` (spawn queue, `SendPositionToClients`, spawned-in-water),
  `AddToSpawnQueue`/`CheckSpawnQueue` (50 ms, `OP_NewSpawn` + guard-point appearance +
  `OP_Untargetable` + position), `MobProcess` for NPCs with the idle-zone rule (60 s settle,
  `path_when_zone_idle`), `RemoveNPC`/`RemoveMob` (`OP_DeleteSpawn`, id back to the pool, the
  limit record), `Depop`, `LimitAddNPC`, `LimitCheckType/Group/Name`, `MakeNameUnique`,
  `RemoveNumbers`, `GetFreeID` (NPC ids taken), and `SendZoneSpawnsBulk` now with the NPCs.
- **zone/waypoints.cpp**: `AI_SetRoambox`, `UpdateWaypoint`, `CalculateNewWaypoint` (all ten
  wander types), `GetClosestWaypoint(s)`, `SetWaypointPause`, `AssignWaypoints`, `WalkTo`,
  `RunTo`, `NavigateTo`, `RotateTo`, `StopNavigation`, `SendTo`, `GetFixedZ`, `FixZ`.
- **zone/mob_ai.cpp**: `AI_Process`'s idle branch for an NPC (think and movement timers,
  `time_until_can_move`), `AI_DoMovement` (roambox first, then grids incl. quest-control
  states and GridRandomPath's forced pause, then the guard point), `AI_SetupNextWaypoint`
  (one-way grids depop with or without the spawn timer).
- **zone/mob_movement_manager.cpp**: everything but the stats dump: the Rotate/MoveTo/FlyTo/
  SwimTo/TeleportTo/StopMoving/EvadeCombat commands (the C++ float/double mix kept, so positions
  are bit-identical), `NavigateTo` (0.5 s / cylinder / heading re-path rule), `RotateTo`,
  `Teleport`, `StopNavigation`, `UpdatePath` (no map: move + stop; ground with the navmesh,
  AdjustRoute, the "no valid path" teleport and stuck behaviors; underwater; boats; swim when
  in liquid with line of sight), `SendCommandToClients` (close/medium/long ranges from
  `Pathing:ShortMovementUpdateRange` and `Range:MobCloseScanDistance`, the last-seen-position
  skip), `FillCommandStruct`, both `FixHeading`s. **client.cpp** `CheckSendBulkNpcPositions`
  (60 s or a move of MobCloseScanDistance, from `Handle_OP_ClientUpdate`) and the
  `m_last_seen_mob_position` set at CompleteConnect.

**Hooks for forks** (`src/npc_hooks.rs`, `Server::npc_hooks: Arc<dyn NpcHooks>`, default `Vanilla`):
- `fn content_version(&self, rules: &Rules, version: u16) -> u16` - the instance version spawn
  data is read with (spawn2, spawn groups, the bulk npc_types load). Default: unchanged.
- `fn spawn2_row(&self, rules: &Rules, version: u16, row: &mut Spawn2Row, enabled: &mut bool)` -
  each spawn2 row before its point is built. Default: nothing.
- `fn after_populate<'a>(&'a self, s: &'a mut Server) -> HookFuture<'a>` - after
  PopulateZoneSpawnList's normal load. Default: nothing.

Not ported: quest `AddItem`/`RemoveItem`, factions, merchants, NPC spells and spell
effects, special abilities other than DestructibleObject, emotes, quests (EVENT_SPAWN, waypoint
arrive/depart, signals, spawn condition signals, `ToggleEvent`), **npc_scale_manager
(`ScaleNPC`): an npc_types row with hp 0 spawns with curHp 0 here, the C++ fills its HP from
npc_scale_global_base (100%)**, LevelScale's HP/damage/stat scaling (the level roll is ported),
traps and LDoN traps, pets owned by NPCs (client pets: see "zone pets"), mercs, bots, the zone controller NPC (`Zone:UseZoneController`),
zone state save/restore (`Zone:StateSavingOnShutdown`: no zone_state_spawns read or written),
fear, flee, follow, leash, NPCs opening doors, proximities (`ProcessMove`),
findable/trackable lists, wear changes (`SendArmorAppearance` sends nothing without items or
texture profiles), HP/mana regen and buff ticks, the client idle/AFK state (`IsIdle` is never
true here), `#repop` and every other GM command, the remote branch of `GetCondition`, the
UpdatePath fly-to-target branch (no targets), the `NPC::NPC` removal of an existing mob with
the same name, the `AI_scan_area_timer` roll of npc_aggro NPCs (so the RNG sequence differs
from the C++ for them; there is no NPC aggro here anyway), MovementStats/`DumpStats`.

Kept C++ behavior worth knowing:
- `LoadNPCTypesData`: a type already cached stops a load there (returns nothing), so a bulk
  load after a type was cached loses the rest of the zone's types until they load one by one.
- `Spawn2::Process` reloads a missing group (`LoadSpawnGroupsByID`) only when a *copy* of the
  initgrids timer says it fired: in practice only on the frame the 10 s timer elapses.
- PopulateZoneSpawnList logs "Loaded [n] spawn2 entries" with the respawn timer count.
- `resetTimer` with a variance larger than the respawn time: the uint32 range wraps below 0
  and a negative roll becomes a huge timer (the 100 ms floor does not catch it).
- `SetWaypointPause` pause type 0: `pause - roll / 2` (the `/ 2` binds to the roll).
- `CalculateNewWaypoint` GridRandom/GridCenterPoint with an empty list: `Waypoints.size() - 1`
  wraps (Int(0, -1), then cur_wp 1).
- `LoadSpawnConditions` writes spawn_condition_values at boot when an event resets a condition,
  `spawn_conditions[id]` inserts a default condition for an unknown id, and a Repop appends
  the zone's events again (the list is not cleared).
- spawn_condition_values.value is uint8: `UpdateSpawnCondition` truncates the int16.
- `HandleStuckBehavior` switches on the raw stuck_behavior: an out-of-range value pushes nothing.
- `ForceDespawn` with a despawn value other than 1-4 restarts the timer at 100000 ms.
- `MakeNameUnique` matches names case-insensitively and a suffix like "1.5" counts as 0
  (Strings::ToInt fails, returns 0).
- `SendCommandToClients` skips a client that already saw the mob at that position only when
  the animation is 0.
- `AddNPC` sends the NPC's position (OP_ClientUpdate) before its OP_NewSpawn (queued 50 ms).
- Zone-in: NPCs within 600 units go in OP_ZoneSpawns via FillSpawnStruct (no class last name,
  cross-class trainer class), farther ones as OP_NewSpawn via CreateSpawnPacket (class last
  name, no cross-class) once connected.

Fixed vs C++ (crashes, hangs, out-of-bounds reads):
- `MakeNameUnique` ignores a numeric suffix outside 0..299 (the C++ indexes `used[300]` with it).
- `ForceDespawn` on a point whose spawn group is gone does nothing (the C++ dereferences null).
- `UpdateWaypoint` with a negative index, `GridRandomCenterPoint` with cur_wp out of range and
  `GridRandomPath`'s forced pause read past `Waypoints`; GridRandomPath with no candidate loops
  forever (`while (patrol == cur_wp)` over an empty list): these keep the current target.
- Spawn event `ActionDivide` by 0 keeps the value (integer division by zero in the C++).
- MobProcess casts every mob, clients included, to NPC to read `respawn2` (undefined
  behavior); here only NPCs are read.

Differences: `mob_list`/`npc_list` are std::unordered_map in the C++ (implementation-defined
order); here entities are walked in id order (zone-in spawn order, NPC process order), and
clients are processed before NPCs in a frame (the C++ interleaves them). The movement manager
walks mobs in `std::map<Mob*>` pointer order in the C++, id order here, and sends to clients in
id order (the C++ uses AddClient order). `frame_time` comes from a monotonic clock
(system_clock in the C++). `zone->random` is std::mt19937 in the C++ and rand's StdRng here:
same ranges, different sequences.

Tests: unit tests pinned to the C++ source (spawn group roll, limits and time windows, row
parsing, npc_types fields and tints, spawn struct fields, names, speeds, flymode, condition and
event logic, respawn time math, movement steps, waypoint pauses); **oracles** (`oracle/build.sh`,
MSVC, from the upstream sources, vectors in `oracle/vectors/`): `spawngroup.txt` - the real
`spawngroup.cpp` (4,000 GetNPCType calls with scripted rolls, limits and hours; the
LoadSpawnGroups/ByID SQL and parsed rows); `movement.txt` - the real `mob_movement_manager.cpp`
with `position.cpp` (600 scenarios of NavigateTo/RotateTo/StopNavigation/Teleport/Process with
varied frame times and 0-3 clients: every position bit-identical, 2,285 OP_ClientUpdate packets
byte-identical; 400 FixHeading pairs); `waypoints.txt` - functions extracted verbatim from
waypoints.cpp, entity.cpp, eqtime.cpp, spawn2.cpp and strings.cpp (3,891 CalculateNewWaypoint,
600 SetWaypointPause, 1,363 AssignWaypoints, 1,500 Spawn2 timer, 800 MakeNameUnique, 1,500
EQTime cases; the C++ inputs that hang or read out of bounds are not generated): 14,659
vectors in all. The movement oracle runs without a map (FixZ is then a no-op in the C++). Re-verified against upstream 1d9cb5c7 (2026-11): the NPC oracles (`oracle/build.sh`) and the item oracle (`harness/items`) were rebuilt from the upstream checkout and reproduced the committed vectors byte for byte (no diffs).
Integration (`itest_npcs.rs`, with `EQEMU_SERVER_DIR`): felwitheb (zone 62) from
`zz_rustnpcs_*` copies of its spawn2/spawngroup/spawnentry/npc_types/grid rows, a fake world
and a fake RoF2 client: the client gets the NPCs in OP_ZoneSpawns with MakeNameUnique names; a
point changed to despawn 3 with a 2 s respawn despawns (OP_DeleteSpawn), writes its
respawn_times row and respawns (OP_NewSpawn, new entity id); a roambox NPC walks (OP_ClientUpdate,
animation = walk speed 18) on the navmesh; a grid NPC starts walking after the 10 s delayed grid
load (turn update then walk updates). The DB tests in this crate now use the `zz_rustnpcs_`
prefix and BOOT_TABLES copies the (empty) spawn tables, because Zone::Init reads them.

Least certain with a real client: hp-0 NPCs showing 0% HP (ScaleNPC not ported); whether the
client accepts NPC spawns with no equipment items for player-race NPCs (texture fields only);
the OP_ClientUpdate rate and animation values while walking (pinned to the C++, not watched in a
client); RoF2 OP_ZoneSpawns for many NPCs (one OP_ZoneEntry per spawn via eq-rof2).

### Zone combat, first slice (`crates/zone`)

Ported from upstream EQEmu 1d9cb5c. The slice covers ordinary melee between a connected
RoF2 client and an unowned NPC, and solo kill credit.

| C++ source | Rust coverage |
|---|---|
| `client_packet.cpp` — `Handle_OP_AutoAttack`, `Handle_OP_TargetMouse`, `Handle_OP_TargetCommand`, `Handle_OP_SpawnAppearance` | Four-byte attack toggle, target selection and command echo or rejection, and combat-relevant standing/sitting state. Target buffs, assist roles, XTargets and autofire are deferred (ranged attacks and combat abilities are in the second slice). |
| `client_process.cpp` — `Client::Process` melee and dead-timer branches, `attack.cpp` — `Client::SetAttackTimer`, `DoAttackRounds`, `NPC::SetAttackTimer`, `DoMainHandAttackRounds`, `DoOffHandAttackRounds` | Haste-adjusted main and offhand delays, inventory weapon checks, ordinary double/triple and dual-wield rounds, equipment-triggered delay refresh, and five-second cleanup after client death. The client rechecks dual-wield eligibility each tick. The NPC currently starts its attack timers when it first reaches melee range. Spell/AA bonuses, procs, skill gains and special attack rounds are deferred. |
| `aggro.cpp` — `CombatRange`, `CheckLosFN`, `CheckWillAggro`, `mob.cpp` — `IsFacingMob`, `client.cpp` — `ClientToNpcAggroProcess` | Size-based reach with the vertical LoS check, vanilla no-map LoS fallback, client facing, and timed NPC-to-client faction aggro using loaded faction and character standing rows. Underwater, invisibility, social assists, and NPC-to-NPC scans are deferred. |
| `attack.cpp` — `Mob::Attack`, `NPC::Attack`, `DoAttack`, `DoDamageCaps`, `GetHandToHandDamage`, `GetHandToHandDelay`, `GetWeaponDamageBonus`, `CommonOutgoingHitSuccess`, `CommonDamage` | Ordinary fist and equipped melee attacks, base damage and swing hate, primary weapon bonus, and the existing `eq-formulas::Formulas` avoidance, hit chance, AC, mitigation, damage-table and critical routines. `OP_Animation` and `OP_Damage` use eq-rof2 structs. Animation uses the upstream 100 ms throttle and animation range. Nearby damage recipients are measured from the defender. Spell effects, elemental/bane damage, shields/runes, push, PvP, and full item/AA bonus aggregation are deferred. |
| `hate_list.cpp` — `AddEntToHateList`, `RemoveEntFromHateList`, `GetHateTop`, `GetDamageTopOnHateList`, `attack.cpp` — `AddToHateList` | ID-based entries, initial and per-swing hate, HP-capped damage credit, client-only smart hate modifiers, and stale-target cleanup. Group/raid credit (hate expiry and out-of-range pruning are in the second slice), frenzy, hate modifiers from bonuses, tunnel vision, improved taunt and special target preferences are deferred. |
| `mob_ai.cpp` — `Mob::AI_Process` engaged branch, `npc.cpp` — `NPC::Process`, `mob.cpp` — `SendHPUpdate` | NPC selects a client from hate, stops and turns in reach, or chases through the movement manager. Retaliation reports absolute HP to the client and percentage HP to targeters. The slice sends updates after damage. The full HP timer cadence and recipient list are deferred. Flee, regeneration and spell AI are deferred (summon, leash, tether, enrage, flurry and rampage are in the second slice). |
| `attack.cpp` — `NPC::Death`, `spawn2.cpp` — `Spawn2::DeathReset`, `corpse.cpp` — `Corpse::Corpse`, `FillSpawnStruct` | `OP_Death`, respawn record and timer, and an NPC corpse on the dead spawn's ID with the client rename workaround. The corpse appears to clients zoning in before it decays. Death releases spawn limits and clears per-client position caches through the same cleanup as despawn while retaining the corpse ID. The corpse now holds the NPC's loot and coin (see "NPC loot and corpses"); kill quests and faction changes are deferred. |
| `exp.cpp` — `GetExperienceForKill`, `CalculateExp`, `AddEXP`, `SetEXP` | Solo kill XP uses the top damage dealer, con, zone and character experience rules, then sends `OP_ExpUpdate` and saves `character_data`. Group kill XP split (`Group::SplitExp`) divides experience across in-zone group members proportional to level with group bonuses. AA uses standard or normalized formulas, optional modern scaling, kill and unused-point limits, point conversion and `OP_AAExpUpdate`. XP is banked across level thresholds and applies `SetLevel`. AA advancement and gain messages/events, localized XP gain messages, and level-based and per-character zone modifiers are deferred. |
| `attack.cpp` — `Client::Death`, `zoning.cpp` — `GoToDeath` | Non-hover path with logout, `OP_BecomeCorpse`, `OP_Death`, experience loss, the player corpse, bind transfer, HP/position save and hate removal; the hover window with `Character:RespawnFromHover` (see "Player death, corpses, consent, drag, resurrection"). Signed combat HP survives through -10 and death begins at -11. The dead mob uses the upstream -500 sentinel. The bind packet sends zero coordinates, while the zone saves the bind position immediately. A missing bind ends with timed disconnect. DelayDeath bonuses, player corpse persistence, hover/rez, XP loss, spell handling and item/currency loss are deferred. |

Kept C++ quirks include the strict facing wrap thresholds near 0/512, the reach reduction
for very large hit boxes, the first-entry tie in ordinary hate selection, and the last-entry
tie in solo damage credit. The swing resolver keeps zero-base NPC attacks in the formula path,
as upstream does even when the NPC's configured minimum and maximum match. Rust checks NPC
skill IDs before indexing formula arrays and bounds classic riposte chains. Counters resolve
before the suspended swing's damage notification. Main, double and triple attacks consume
their rolls before the off-hand check, including the same-delay dual-wield animation roll.
Direct NPC swings hit GM-flagged clients normally. Explicit invulnerability produces a
swing with damage code -5. Stale entity IDs are cleared before reuse.

Rear-hit stun, bane immunity exceptions, skill and bonus procs, localized target rejection,
and the full melee push path remain deferred. Combat builds formula snapshots on demand,
including equipment stats for smart aggro, so the per-tick cost at high population is unmeasured.

Unit tests cover reach/facing, swing outcomes, hate and damage ranking, death packet fields,
NPC limit and position-cache cleanup, client HP from 0 through -11, riposte ordering, GM
invulnerability, AA point conversion, and XP crossing a level threshold with the current level held. The database-backed fake RoF2 test in `itest_combat.rs`
uses only `zz_<pid>_` tables for writes. It starts auto-attack on a neutral NPC, asserts positive
`OP_Damage` from that NPC and decreasing client HP, then verifies the kill and corpse packets,
`OP_ExpUpdate`, saved XP, and the respawn timer. Live UAT and a C++ combat oracle are pending.

### Zone combat, second slice (`crates/zone`, `special_attacks.rs`)

Ported from upstream EQEmu 1d9cb5c, written against entity ids (a client, an NPC or a pet: `Server::fighter(id)`
builds the formula snapshot, `combat_body`, `deliver_hit` and `check_increase_skill` work for either), on top of the
first slice's `single_swing`/`resolve` swing resolver.

| C++ source | Rust coverage |
|---|---|
| `special_attacks.cpp` — `Mob::GetBaseSkillDamage`, `DoSpecialAttackDamage`, `Client::OPCombatAbility`, `MonkSpecialAttack`, `TryBackstab`, `RogueBackstab`; `client_packet.cpp` — `Handle_OP_CombatAbility` | `OP_CombatAbility` with the upstream checks (skill cap, target id, range, stun, casting except bards, `pTimerCombatAbility`, RoF2 tiger claw on its own timer) and reuse times. Bash (shield or two-hander, the slam race bypass), frenzy (berserker extra rounds), kick (warrior, ranger, monk, beastlord, berserker, `ExtraAllowedKickClassesBitmask`), the monk special attacks, rogue backstab (behind a target only, piercing primary, double backstab at `DoubleBackstabLevelRequirement`; a frontal stab is an ordinary swing). Damage goes through `resolve` (avoidance, hit chance, mitigation, damage table, crits); a riposted special attack gets the defender's counter first, as `DoAttack -> DoRiposte`. `OP_Damage` types follow `SkillDamageTypes` (the table only covers skills 0..=77, everything else reports hand to hand), `OP_Animation` is throttled by the 100 ms animation timer. |
| `special_attacks.cpp` — `Client::RangedAttack`, `ThrowingAttack`, `DoArcheryAttackDmg`, `DoThrowingAttackDmg`, `GetRangeDistTargetSizeMod`; `NPC::RangedAttack`, `DoRangedAttackDmg` | Archery and throwing through `OP_CombatAbility` with `m_atk = 11`: bow and arrow type checks, range from the items plus the size mod, `MinRangedAttackDist`, the single-ammo restock from a quiver then the personal inventory, ammo consumption (`ArcheryConsumesAmmo`, `ThrowingConsumesAmmo`) through `delete_item_in_inventory`, a shot delay timer from the weapon delay, weapon plus ammo damage (`GetWeaponDamage` with bane, magical and melee-immunity rules). NPCs with the ranged attack special ability shoot from out of melee reach (attack count, min and max range, chance and damage modifier parameters, `ArcheryNPCMultiplier`). Damage lands at once (the `ProjectileDmgOnImpact` off path). |
| `client.cpp` — `Client::CheckIncreaseSkill`; `attack.cpp` skill-up calls | The chance formula (`SkillUpMaximumChancePercentage`, `SkillUpMinimumChancePercentage`, `SkillUpModifier`), the cap check, no skill-up against gray, aggro-immune or client targets. Called for the ability skills, the weapon skill and Offense on every client swing (-15), Defense when a hit lands on a client, Riposte, Block, Parry and Dodge through the `avoid_damage` callback (-10), Hide, Sneak, Taunt, Archery and Throwing. The new value is sent with `OP_SkillUpdate` and written to `character_skills` at the end of the swing (`flush_skill_saves`). |
| `special_attacks.cpp` — `Mob::Taunt`; `client_packet.cpp` — `Handle_OP_Taunt`, `Handle_OP_Hide`, `Handle_OP_Sneak` | Taunt (modern and classic systems, `TauntOverLevel`, taunt immunity, distance and no-combat-zone checks, its reuse timer) for clients and NPC callers. Hide and sneak: the skill roll, reuse timers, appearance packets, the rogue messages, skill-ups; rogue evade, shroud of stealth and breaking stealth from combat are not ported. |
| `mob_ai.cpp` — `Mob::Flurry`, `Rampage`, `AreaRampage`, `AddRampage`, `StartEnrage`, `ProcessEnrage`; `attack.cpp` — `DoMainHandAttackRounds`, `DoOffHandAttackRounds`, `ProcessAttackRounds`, the rampage damage modifier; `hate_list.cpp` — `AreaRampage` | NPC special abilities from `special_abilities`: flurry (chance, hits, damage percent and flat), rampage with its rampage list (filled by every hate add, hits the listed mobs within `NPC_RAMPAGE_RANGE2`, `RampageHitsTarget`, `DefaultRampageTargets`, `MaxRampageTargets`, the damage modifier and flat damage parameters, `OP_Damage` special 2), area rampage (hate list members inside the reach box scaled by `AERampageMaxDistance` or the range percent parameter, the tank only when alone, special 1), one special per round, triple and quadruple attack and the non-live round rules moved to `npc_main_hand_rounds` (pets no longer triple, as upstream), enrage (hp threshold, duration and cooldown parameters, `LiveLikeEnrage`, an enraged NPC ripostes every frontal attack), the flurry, rampage and enrage messages to the clients within 200. |
| `mob.cpp` — `Mob::HateSummon`; `mob_ai.cpp` — the tether and leash block of `AI_Process`, `hate_list_cleanup_timer`; `hate_list.cpp` — `RemoveStaleEntries`; `special_attacks.cpp` — `NPC::DoClassAttacks` | Summon (level 1 moves the client next to the NPC through `move_pc`, level 2 moves the NPC; hp threshold, timer and the NPC's line), tether (back to the spawn point) and leash (spawn point, full HP, buffs faded, hate wiped), the 6 s hate cleanup that drops entries untouched for 10 minutes or out of `npc_aggro_max_dist` on two checks in a row (the NPC leaves combat when the list empties), and the NPC class attacks on `classattack_timer` (rogue backstab, monk specials by level, warrior kick or bash, berserker frenzy, ranger and beastlord kick, cleric, shadow knight and paladin bash, `NPCBashKickLevel`). |

Kept C++ quirks: `OPCombatAbility` computes the haste modifier as `10000 / (100 + GetHaste())` while `GetHaste()` is
100-based, so every combat ability reuse time is halved at no haste. An NPC's `DoClassAttacks` default reuse is `TauntReuseTime * 1000` for classes without an attack.
The ability reuse timers are not persisted (`p_timers` in C++ survive a camp).

Not ported (still deferred): the NPC pet taunt, Master Wu (`DoubleSpecialAttack`),
`SkillReuseTime`, `ConsumeProjectile` (Endless Quiver) and `DoubleRangedAttack` bonuses (the spell/item/AA bonus structs do not carry
them), `ProjectileDmgOnImpact` and the arrow/item animation, ranged and special attack procs and `TryCastOnSkillUse`, elemental weapon
damage, frontal backstab and chaotic stab bonuses, `CanFacestab`, armor penetration and crit options of the NPC special ability
parameters, `AddToHateList` side effects beyond hate and damage (assist calls, XTargets), the EVENT_USE_SKILL/EVENT_SKILL_UP quest
events and PvP special attacks. Feign death, disarm, rogue evade, mend, bind wound, harm touch and lay on hands are in 'Zone combat, third slice'.

Unit tests (`special_attacks.rs`) cover the base damage formulas against the C++ expressions, the size mod and skill-up chance,
each ability (kick, bash, frenzy, monk specials with their own timer, backstab behind and in front, taunt), archery (range, too close,
ammo consumption and the shot timer, the quiver restock, a kill), throwing, the NPC ranged attack, flurry, rampage (list order, one entry
per id, packet marker), area rampage, enrage, hate ageing, leash and tether, summon, the NPC class attacks and the rampage list
scrub on removal. `itest_combat2.rs` runs a fake RoF2 client against a database-backed zone (`zz_` tables only): a kick over
`OP_CombatAbility` (damage type, skill-up saved to `character_skills`, the reuse refusal) and a flurrying NPC.

### Zone spells, first slice (`crates/zone`)

Ported from upstream EQEmu 1d9cb5c. The slice covers ordinary memorized RoF2 spells
cast by clients on themselves, other clients for beneficial spells, and ordinary NPCs for
detrimental spells. Zone startup reads `spells_new`, the source of the shared-memory file.

| C++ source | Rust coverage |
|---|---|
| `client_packet.cpp` — `Handle_OP_CastSpell`; `spells.cpp` — `CastSpell`, `DoCastSpell`, `CheckFizzle`, `SpellProcess`, `CastedSpellFinished`, `InterruptSpell` | Memorized gem and class/level checks, mana and single-stack reagents, fizzle, cast and in-zone recovery/recast timers, channeling checks for movement and incoming melee damage, and `OP_BeginCast` / `OP_InterruptCast`. Uses the existing spell cost, cast time and specialization formulas. Bard songs, item/AA casting, casting skill gains, special reagents, persistent recast timers, and extra gem AA are deferred. |
| `spells.cpp` — `SpellFinished`, `DetermineSpellTargets`, `SpellOnTarget`; `entity.cpp` — `AESpell` | Self, single, PB AE and targeted AE using range and line of sight with ordinary PvE eligibility. Uses formula resistance and partial direct damage. Group, directional and special targets, AE target caps and filtering, PvP, detailed spell hate, immunities outside the supported effects, combat and quest hooks, and full spell messages are deferred. |
| `spell_effects.cpp` — `SpellEffect`; `attack.cpp` — `CommonDamage` | `OP_Action`, direct damage via `OP_Damage`, healing and HP updates, NPC spell hate and damage credit, and the existing spell-aware combat death path. Supports current HP and mana, one-time HP/mana changes, and basic stun. Focus, spell/HoT/DoT criticals, cast restrictions per effect, damage shields, runes, and other effects are deferred. |
| `spells.cpp` — `AddBuff`, `CheckStackConflict`; `bonuses.cpp` — `ApplySpellsBonuses` | Level-based client long slots, RoF2 short slots, NPC long slots, same-spell refresh, same-position effect strength, independent ordinary NPC DoTs, and basic overwrite/block commands. Aggregates HP, mana, AC, ATK, primary stats and mana regen; root and movement speed feed movement. AA/item or spell slot increases, discipline slots and special stacking exceptions are deferred. |
| `spell_effects.cpp` — `BuffProcess`, `DoBuffTic`, `BuffFadeBySlot`; `attack.cpp` — `TryRootFadeByDamage` | Six-second HoT and DoT ticks, basic root-break rolls, suspended durations where supported, death fading for nonpersistent buffs, and RoF2 `OP_Buff` add and fade. Uses the existing duration and effect value formulas. Special fade triggers, focus adjustments, and root-break bonuses are deferred. |
| `client_packet.cpp` — `Handle_OP_BlockedBuffs`, `Handle_OP_ClearBlockedBuffs`, `Handle_OP_RemoveBlockedBuffs`; `spdat.cpp` — `IsBeneficialSpell`, `IsGroupSpell`; `spells.cpp` — `SpellOnTarget` (the blocked-buff check) | `blocked_buffs.rs`: `Spells:EnableBlockedBuffs`; the client's list and its pet's list (`BTreeSet`, at most 20 entries), set with `Initialise`, added to, cleared and removed from; only valid, beneficial (`SpellData::is_beneficial`, the C++ rules for Cancel Magic, Calm/Dispel Sight/Memory Blur and group targets) spells without `no_block` are kept; the answers carry the list and the flags 0x54 / 0x5a. A spell on a client's list does not land on it, nor on its pet when the pet list holds it (`land_spell_with`, silently, as in the C++). The bot lists (`Bots:AllowBotBlockedBuffs`) are not ported. |
| `zonedb.cpp` — `LoadBuffs`, `SaveBuffs`; `client.cpp` — `SetMana`, `SendManaUpdatePacket`; `client_mods.cpp` — `CalcManaRegen` | Character buff rows round-trip on save and fill the RoF2 player profile. The basic mana tick includes meditation, starvation, legacy minimums, level bonuses and spell regen. Sends `OP_ManaChange`. Item/AA mana regeneration, mount meditation and fast regen are deferred. |

Kept the upstream channeling distance calculation that can treat a move across the origin as
zero displacement. A timed buff still takes effect at zero ticks before it fades. Buff saves
use a transaction and are suppressed after a failed load. Entity references are cleared before
IDs can be reused. The current slice does not rebuild saved caster links or manage saved
charm and illusion effects. Client snare applies through the buff packet, while the server
applies speed changes to NPC movement.

Unit tests cover basic stacking, buff bonuses, DoT ticks and expiration, movement effects and
stun. The fake RoF2 test uses a loopback zone and `zz_<pid>_` scratch tables to check direct
damage and retaliation, a self-heal, and a HoT that saves, reloads into the profile, ticks,
and fades.
### NPC loot and corpses (`crates/zone`: `loot.rs`, `corpse.rs`) - ported 2026-11-30
Ported from upstream EQEmu 1d9cb5c:
- `zone/loot.cpp` - `NPC::AddLootTable` (coin from mincash/maxcash/avgcoin, `Zone:GlobalLootMultiplier`,
  the probability gate per `loottable_entries` multiplier), `AddLootDropTable` (the droplimit 0 /
  mindrop 0 scan of every entry, else the weighted picks with the no-loot roll, mindrop, the
  droplimit-10 default over 100 entries and the extra rolls for `multiplier` > 1), `AddLootDrop`
  (equip-on-spawn: NoPet, empty slot first, AC then HP upgrades, the multi-slot last-better rule;
  worn items show in the spawn packet through `NPC::GetEquipmentMaterial`/`Mob::GetEquipmentMaterial`),
  `MeetsLootDropLevelRequirements`, `CheckTrivialMinMaxLevelDrop`. Every roll draws from
  `zone->random` in the C++ order (`ZoneRandom`, so tests script it).
- `zone/zone_loot.cpp` - `Zone::LoadLootTables` into a per-zone cache (`ZoneSpawns::loot`), with the
  content filter of the `loottable` row. The loot is rolled in `Spawn2::Process` after the guard
  point is set, as the C++ does.
- `zone/corpse.cpp` - `Corpse::Corpse(NPC*)` (the NPC's items and coin move to the corpse; decay from
  `NPC:Minor/MajorNPCCorpseDecayTime`, the `variables` `decaytime <min> <max>` rows, or
  `NPC:EmptyNPCCorpseDecayTime + 1000` when empty), `Process` (the `NPC:CorpseUnlockTimer` that
  lifts the looter list, decay, depop), `AllowPlayerLoot`/`CanPlayerLoot` (the killer's character
  only: a solo player), `MakeLootRequestPackets`, `LootCorpseItem`, `EndLoot`, `IsEmpty`.
- `zone/client_packet.cpp` - `OP_LootRequest`, `OP_LootItem`, `OP_EndLootRequest`. Opening a corpse
  takes the coin at once (`AddMoneyToPP`: `OP_MoneyUpdate`, saved to `character_currency`) and
  sends it back in `OP_MoneyOnCorpse` (response 1, 0x42, 0xef), then each item as an
  `ItemPacketLoot` in corpse slots 23.., the request echo and the Loot All reply (response 6). A
  GM (`pp.gm`) sees the items and the "contains" message (peek for status below 100, loot for 100+).
  Taking an item acks the request, puts the item on the cursor (or, with `auto_loot`, tries worn
  slots, stacks, then a free slot, then the cursor) and saves it. An emptied corpse is removed
  when the looter closes it.
- `zone/inventory.cpp` - `PutLootInInventory`, `AutoPutLootInInventory`, `TryStacking`,
  `MoveItemCharges`; `zone/client.cpp` - `AddMoneyToPP`.

Kept C++ quirks: a loottable whose entries name no lootdrop is not cached (no coin either); a
lootdrop holds one entry per item id (the first row wins); a probability of exactly 0 or 100 still
draws its gate roll; a probability above 100 always drops; the 10 ms loot cooldown ends a "Loot All"
sent twice in one frame; the unlock timer starts at death.

Not ported: quest `AddItem`/`RemoveItem`/
`EVENT_LOOT*`, task loot updates, NPC light from worn items, bow/arrow/two-hander/weapon flags and
player states of worn loot (`SetBowEquipped`, `SendAddPlayerState`, facestab), the NPC's own
`InventoryProfile` and `CalcBonuses` from worn loot, wear change packets when a worn item is taken
from a corpse or made trivial, `OP_ItemLinkText` (no RoF2 opcode), group and raid loot permission,
group/raid coin split and "has looted" messages, PVP loot,
bag contents on NPC corpses, `LootCoin`, adventure/dynamic zone loot rules, and player event logs.
`AutoPutLootInInventory`'s equip step skips `SendWearChange` and the equip quest event. The
item link in "You have looted" has no augment ids (`CreateItemLink`).

The killer is the client that dealt the last hit, else the top-damage client (a solo kill is both).

Tests: unit tests script `ZoneRandom` for the coin, the gate, both drop paths, multipliers,
level limits, equip rules and trivial levels (`loot.rs`), plus decay, permission, money text and
corpse slot tests (`corpse.rs`). `itest_loot.rs` is a database-backed fake RoF2 client (scratch
`zz_<pid>_` tables): it kills an NPC with a known table, opens the corpse (coin 1p 2g 3s 4c, the
blade in corpse slot 23), checks `character_currency`, takes the blade (saved on cursor slot 33),
closes the corpse and sees `OP_DeleteSpawn`. Live UAT is pending.

### zone NPC merchants (`crates/zone/src/merchant.rs`) - integration-tested with fake client
Ported from **vanilla upstream EQEmu** (github.com/EQEmu/EQEmu main 1d9cb5c, 2026-11-17) `zone/client_packet.cpp`, `zone/zone.cpp`, and `zone/client.cpp`.
Covers merchant list management, shop sessions, price calculation, buying, selling, and temporary merchant inventory persistence.

| C++ source | Rust coverage |
|---|---|
| `client_packet.cpp` — `Handle_OP_ShopRequest` | Range check (`Range:Shop` rule, default 20.0), class 41 (merchant) check, NPC alive and valid, faction standing / greeting check (`Faction:GreetingProb`, `Merchant:GreetIndifferent`), session tracking on client, and bulk transmission of merchant inventory via `MerchantClick_Struct` and item packets. |
| `client.cpp` — `MerchantRejectMessage` | A merchant that refuses on faction (Dubious or worse) says a random speech by what weighs most: the race modifier (race speeches with the race number, or the non-standard race ones), the class modifier, the deity modifier, or your own standing / no faction (the deeds speeches), as `SayString` (string ids 1154-1171). Every early return of `Handle_OP_ShopRequest` (wrong size, no such NPC, not a merchant, out of range) is logged in the `Merchants` log category. |
| `client_packet.cpp` — `Handle_OP_ShopEnd` | Closes open merchant session, resets active merchant entity ID, and sends `OP_ShopEnd`. |
| `client_packet.cpp` — `Handle_OP_ShopPlayerBuy` | Buy price calculation (`calc_buy_price` using `Merchant:UseClassicPriceMod`, `Merchant:SellCostMod`, `Merchant:UsePriceMod`, charisma and faction bonuses via `eq_formulas::Formulas`), money deduction via `take_money_from_pp` with coin conversion and `OP_MoneyUpdate`, inventory placement via `try_stacking` or free inventory/bag slots, temporary list charge decrement and deletion on exhaustion (`SaveTempItem`), currency DB persistence, and `OP_ShopPlayerBuy` confirmation. |
| `client_packet.cpp` — `Handle_OP_ShopPlayerSell` | Nodrop and slot validation, sell price calculation (`calc_sell_price` with price modifiers), item removal via `DeleteItemInInventory`, money award via `add_money_to_pp` with `OP_MoneyUpdate`, temporary list insertion (`SaveTempItem`) for NPCs with `keeps_sold_items`, currency DB persistence, and `OP_ShopPlayerSell` confirmation. |
| `zone.cpp` — `LoadMerchants`, `LoadTempMerchants`, `SaveTempItem` | Permanent merchant lists loaded from `merchantlist` with content filtering; temporary merchant inventory loaded from `merchantlist_temp` per zone and instance; `SaveTempItem` updates charges or inserts next available slot (skipping permanent items). |
| `client.cpp` — `TakeMoneyFromPP`, `AddMoneyToPP`, `GetCarriedMoney` | Currency math taking largest denominations first and breaking down change into lower denominations; money update packets (`OP_MoneyUpdate`). |

Kept C++ behavior:
- Upstream `Zone::SaveTempItem` (`zone.cpp:400`) explicitly checks `if (ml.item == item) return 0;`: items permanently sold by the merchant are never added to `merchantlist_temp`.
- Stackable items sold to the merchant find an existing temporary slot with matching item ID and add charges up to the item's stack size before allocating a new temporary slot.
- In `calc_buy_price`, charged items (`max_charges > 1`, such as wands/potions) do not multiply single price by quantity, while stackable/common items multiply by quantity.
- Client coin breakdown deducts higher denominations first, returning proper change into smaller coin pools.

Not ported:
- Feign death / invisibility merchant trading restrictions (deferred pending spell invisibility detection).

Tests:
- Unit tests: classic and modern price modifier formulas across charisma and faction boundaries, buy and sell price calculations with sell rates and quantity multipliers, and coin deduction/change math.
- Fake-client integration test (`crates/zone/src/itest_merchants.rs`): boots zone with a merchant NPC, connects a RoF2 client, opens the merchant (`OP_ShopRequest`), buys an item (verifies money decreased and item placed in inventory DB), sells the item back (verifies money refunded, item removed from inventory DB, and item recorded in scratch `zz_<pid>_merchantlist_temp`), and closes shop (`OP_ShopEnd`).

### Zone alternate advancement (`crates/zone`: aa.rs; tests aa_tests.rs, itest_aa.rs) - fake-client tested, not live-tested

Ported from upstream EQEmu 1d9cb5c, RoF2 only.

| C++ source | Rust coverage |
|---|---|
| `aa.cpp` — `Zone::LoadAlternateAdvancement`, `ZoneDatabase::LoadAlternateAdvancementAbilities`; `aa_ability.cpp` | `aa_ability` (enabled), `aa_ranks`, `aa_rank_effects`, `aa_rank_prereqs` are read at `Zone::Init` into `Zone::aa` (`AaData`): rank chains (`prev`/`next`, `current_value`, `total_cost`, prerequisites inherited from the previous rank with the higher requirement kept), the class column shifted one bit, `GetRankByPointsSpent` (clamps past the last rank), `GetMaxLevel`. An empty table anywhere leaves no AA data, as in the C++. |
| `aa.cpp` — `CanUseAlternateAdvancementRank`, `CanPurchaseAlternateAdvancementRank`, `HasAlreadyPurchasedRank`, `GetAA`, `SetAA` | Class, shroud categories, `Expansion:CurrentExpansion` / `UseCurrentExpansionAAOnly`, the character's `expansions` mask, race bit (unknown or past Drakkin counts as Human), deity bit, account status, Drakkin heritage; purchase checks for level, rank order, already owned, expendable charges, prerequisites and price. |
| `client_packet.cpp` — `Handle_Connect_OP_SendAATable`, `Handle_Connect_OP_UpdateAA`, `Handle_OP_AAAction`, `Handle_OP_ResetAA`; `aa.cpp` — `SendAlternateAdvancementTable/Rank/Points/Stats`, `PurchaseAlternateAdvancementRank`, `FinishAlternateAdvancementPurchase`, `AutoGrantAAPoints`, `ResetAA`, `RefundAA`; `client.cpp` — `SaveAA` | `OP_SendAATable` (one packet per usable rank, current and next), `OP_RespondAA`, `OP_AAExpUpdate` (also at zone-in from level 51 and after every kill), buy / set-exp / disable-exp actions, the purchase messages (`AA_GAIN_ABILITY`, `AA_IMPROVE`), `character_alternate_abilities` rows written with REPLACE, `aapoints_spent` recomputed as the ranks' total cost plus `expended_aa`, `OP_ResetAA` for status 50 and up, `AutoGrantAAPoints` after `CompleteConnect`. |
| `zonedb.cpp` — `LoadAlternateAdvancement`; `client_packet.cpp` — `ReloadExpansionProfileSetting` use | At zone-in the purchased ranks the character can still use fill `Client::aa` and the PlayerProfile `aa_array` (slots in database order, the first 240; entries past the emu array are left to the `before_profile_send` hook's `extra_aa`). |
| `aa.cpp` — `ActivateAlternateAdvancementAbility`, `GetAlternateAdvancementCooldownReduction`, `ExpendAlternateAdvancementCharge`, `TogglePassiveAlternativeAdvancement`, `UseTogglePassiveHotkey`, `TogglePurchaseAlternativeAdvancementRank`, `ResetAlternateAdvancementRank`; `spells.cpp` — the AA part of `SpellFinished`, `InterruptSpell`/`StopCasting` | `OP_AAAction` activate: the rank must be usable, owned, have a spell, no effects (a passive only through its toggle hotkey), charges left when expendable, and its timer (`spell_type` + 1000 in the `timers` table) expired, else the "You can use this ability again in ..." message; the recast is the rank's minus `HastenedAASkill` of the owned ranks; non-cast-while-hidden spells end hiding, a `sneak` spell needs 4 s of hiding, a pet spell targets the pet, a spell that needs standing stands the caster up (or says `STAND_TO_CAST`). The spell is cast through the client cast path with slot 0xFF (no gem, no fizzle); when it lands the charge is spent (the row goes with the last one, `expended_aa` grows), the client gets the timer entry (`begin` 0, `end` 0) and the persistent timer starts; a cast that fails or is interrupted says `ABILITY_FAILED` and resets the timer. The toggle hotkeys buy or reset the next/previous rank without price or messages ("You enable/disable an ability."). |
| `aa.cpp` — `GrantAlternateAdvancementAbility`, `GrantAllAAPoints`; `exp.cpp` — `SetEXP` (AA part); `eq-quest-lua` — `Client:GrantAlternateAdvancementAbility(aa_id, points, ignore_cost)`, `Client:GrantAllAAPoints(unlock_level, skip_grant_only)`, `EVENT_AA_BUY` / `EVENT_AA_GAIN` / `EVENT_AA_EXP_GAIN` / `EVENT_AA_LOSS` | A grant buys ranks 1..points of an ability in order (price unless `ignore_cost`; a rank that cannot be bought is skipped) with the messages, packets and saved rows of a purchase; `GrantAllAAPoints` gives every usable rank of every non-charged ability (grant-only ones unless skipped) up to the unlock level (0: the character's level) for free, then clears and resends the client's AA table, points and stats. A script's call is applied after the script returns (`HostAction::GrantAa` / `GrantAllAa`), so the Lua call answers `true` at once instead of the C++'s result. `EVENT_AA_BUY` (cost, rank id, previous and next rank id: `aa_cost`, `aa_id`, `aa_previous_id`, `aa_next_id`) fires for every purchase and grant, `EVENT_AA_GAIN` (`aa_gained`) with the AA point message of a kill or quest experience, `EVENT_AA_EXP_GAIN` (`aa_exp_gained`, the unsigned change of the AA experience bar) there too. `EVENT_AA_LOSS` is dispatched by the event table but nothing in the zone loses points yet. |
| `common/ptimer.cpp` — `PersistentTimer`, `PTimerList`; `client_packet.cpp` — `p_timers.Load`; `client.cpp` — `Save`; `aa.cpp` — `SendAlternateAdvancementTimer(s)`, `ResetAlternateAdvancementTimer(s)`, `ResetOnDeathAlternateAdvancement`; `attack.cpp` — `Client::Death` | `ptimer.rs` (`PTimers`): start, expired (an enabled one that ran out is cleared, or restarted with `reset`), remaining (0xFFFFFFFF disabled), clear, load (unexpired rows only; the expired row stays in the table as in the C++) and store (REPLACE of the unexpired timers at every save; the deletes of `Clear` are queued and go out with the next save). Every running AA timer (1000..2999) is sent as an `OP_AAAction` entry at zone-in after the experience bar; a failed cast sends the reset entry; death clears the timers of `reset_on_death` abilities and the Lay on Hands timer (87) of a paladin. |
| `exp.cpp` — `SetEXP` (AA part), `AddEXP` | The combat worker's `apply_exp` already banks AA XP through `eq-formulas` (standard/normalized, modern scaling, per-kill and unused-point caps, `expAA`/`aapoints` split); it now sends the point gain message (`GAIN_SINGLE_AA_*`, `GAIN_MULTI_AA_MULTI_AA`) and builds `OP_AAExpUpdate` with the shared `stats_packet`. |
| `bonuses.cpp` — `CalcAABonuses`, `ApplyAABonuses` | `ClientAa::bonuses` (an `eq_formulas::StatBonuses`) is rebuilt at load, purchase and reset for AC (1, 416), stats (4-10; CHA 0 skipped), flat max HP (69) and mana pool (97). `combat::client_mob` passes it as `aabonuses`, so the eq-formulas stats, max HP/mana and combat read it; `Client::calc_bonuses` reruns after a purchase, a reset and auto-grant. Every other effect is not applied. |

Instant AA (`ActivateAlternateAdvancementAbility`'s bard path): a bard who is casting and activates an AA whose spell has a 0 cast time gets `DoCastingChecksOnCaster` then `SpellFinished(.., CastingSlot::AltAbility, mana, .., timer, duration, false, rank)` at once (`Server::instant_aa_cast`): no begin-cast packet, the current cast goes on, and the AA's charge and timer are spent when it lands; a failure says nothing and resets nothing (upstream just returns). The fork hook `ZoneHooks::aa_instant_cast(z, client, rank_spell) -> bool` (stock false) takes that path for any AA. Limits: `DoCastingChecksOnCaster` checks only the stun (this port does not track mez, fear, silence, divine aura, caster requirements or the combat flags yet), and the `SpellFinished` part is the port's shared one (target, mana, recast and recovery timers, landing) without its zone and target checks (`DoCastingChecksZoneRestrictions` / `DoCastingChecksOnTarget` are not ported anywhere). In 1d9cb5c this path does not call `DoCastingChecksOnTarget` or `TryTriggerOnCastFocusEffect` itself.

Not ported: `SetAAPoints`/`AddAAPoints`/`RemoveAAPoints` and the other quest APIs (so `EVENT_AA_LOSS` never fires), player event logs and QS AA rate rows, new-title notification, group/raid leadership AA, `SoundForAAEarned`, the entity-wide reload on `ServerOP_ReloadAAData`, Titanium-era filtering; from the activation: the start of a bard song, `BreakInvisibleSpells` (invisibility buffs), the weapon stance of the toggle AAs, the `aaDireCharm`/`aaManaBurn` special cases of the spell effects, the focus recast reduction of ordinary spells. Fixed (memory safety): `SendAlternateAdvancementPoints` wrote one entry per purchased ability past the 240-entry `OP_RespondAA` array and `LoadAlternateAdvancement` filled `aa_array` slots past its end; both stop at 240. A rank chain that loops no longer hangs the zone. Kept: `SaveAA` writes nothing when no rank is owned (a reset still deletes the rows), `AutoGrantAAPoints` always resends the tables, and `Client::ResetAA` leaves a charged ability's row to the delete.

Tests: unit tests (aa_tests.rs, ptimer.rs) cover the chain linking, every purchase rule, expansion/race/deity/status limits, the packet layouts, the 240-entry bound, the purchase state changes and the saved/loaded rows; the fake-client test (itest_aa.rs, `zz_<pid>_` scratch tables, loopback) zones in a character with an AA row and checks the PlayerProfile entry, the AA table, `OP_RespondAA` and `OP_AAExpUpdate`, a refused purchase (missing prerequisite), two purchases and their saved rows, and the points saved on logout; it also seeds two stored AA timers (one running, one expired: only the running one reaches the client, both rows stay), activates a hotkey AA (the timer entry, the refusal while it runs, the stored timer after the save), spends the two charges of an expendable one (the row is deleted with the last) and toggles a passive on and off.

### Zone task system (`crates/zone`: tasks.rs, task_manager.rs; crates/eq-quest-lua; tests itest_tasks.rs) - fake-client tested, not live-tested

Ported from upstream EQEmu 1d9cb5c (`zone/task_manager.cpp`, `task_client_state.cpp`, `tasks.cpp`, and `client_packet.cpp`), RoF2 only.

| C++ source | Rust coverage |
|---|---|
| `task_manager.cpp` — `TaskManager::LoadTasks`, `LoadClientTaskState`, `SaveClientTaskState`, `SendActiveTasksToClient`, `SendCompletedTasksToClient` | Enabled tasks and activities loaded from DB at zone boot via `eq-db-repos` (`Tasks`, `TaskActivities`) with scratch table prefix support (`db.repo::<T>()` and `db.t(...)`). Character task state (`character_tasks`, `character_activities`, `completed_tasks`) loaded at zone-in and saved during client saves and on task acceptance/completion. Active tasks and completed tasks sent to client on connect via `OP_TaskDescription`, `OP_TaskActivity`, and `OP_CompletedTasks`. |
| `task_client_state.cpp` — `ClientTaskState`, `AcceptNewTask`, `CancelTask`, `HasTaskSlot`, `UnlockActivities` | Solo tasks and quests tracked in client state (active task slot, active quest slots up to 19, completed tasks list). Activity progression algorithm `get_active_elements` linear step calculation, activity state tracking (Hidden, Active, Completed), match list helpers (`is_in_match_list`, `is_in_match_list_u32`, `is_in_match_list_partial`). |
| `client_packet.cpp` — `Handle_OP_AcceptNewTask`, `Handle_OP_CancelTask` | Packet dispatch and handling for client accepting offered tasks (`OP_AcceptNewTask`) and canceling active tasks (`OP_CancelTask`). |
| `tasks.cpp` — `TaskInformation`, `ActivityInformation`, `TaskBuffer` | Packets serialized with upstream binary buffer layout (`build_task_description`, `build_task_activity_short`, `build_task_activity_long`, `build_task_activity_complete`, `build_cancel_task`, `build_task_select_window`). |
| Lua bindings (`crates/eq-quest-lua`) — `eq.task_selector`, `eq.assign_task`, `Client:AssignTask`, and task events | Task quest events (`TaskAccepted`, `TaskStageComplete`, `TaskUpdate`, `TaskComplete`, `TaskFail`, `TaskBeforeUpdate`). Player/client methods for task selection window and direct task assignment. |
| Activity updates & completion rewards | Activity updates hooked in zone systems: `Kill` (`death.rs`), `Loot` (`corpse.rs`), `SpeakWith` (`quest.rs`), `Deliver` (quest hand-ins), `Explore` (periodic movement check). Completion rewards: Experience via `client_add_exp`, cash/coin breakdown into client currency, item rewards via `summon_item`. Task failure and expiration handled via periodic task timer. |

Shared tasks are in "Zone and world shared tasks". Not ported: the dynamic zone integration (DZ), DZ task switches, client task leaderboard / active task group sync packets.

Tests:
- Unit tests (`tasks.rs`): match list parsing, client task state slot assignment, step-based active element progression, task buffer binary serialization.
- Fake-client integration test (`itest_tasks.rs`): boots zone with tasks enabled, seeds scratch tables `zz_<pid>_...`, client connects and receives `OP_CompletedTasks`, client assigned task 9999 via Lua `e.self:AssignTask(9999)`, receives `OP_TaskDescription` and `OP_TaskActivity`, engages and kills target NPC, receives `OP_TaskActivityComplete`, exp and coin rewards granted, verifies row written to `completed_tasks`, row deleted from `character_tasks`, and exp persisted in `character_data`.

### zone geometry (`crates/eq-map`) - library, used by rust-zone's NPC movement; oracle-tested 2026-11-29
Ported from upstream EQEmu 1d9cb5c:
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
- recastnavigation Detour (zlib licence, 1.6.0, the version upstream's vcpkg baseline pins; 32-bit
  refs): **a Rust port**, not a binding - dtNavMesh (init, addTile with all link building),
  dtNavMeshQuery (findNearestPoly, findPath, findStraightPath, closestPointOnPoly(Boundary),
  getPolyHeight, findRandomPointAroundCircle), dtNodePool/dtNodeQueue, DetourCommon. Node slots
  are reused between queries like the C++, so query order matters as it does there.
  Upstream used the EQEmu fork of recastnavigation (submodule, 710dabe) until c84df0d moved it to
  vcpkg 1.6.0. Against the fork, 1.6.0 rounds off-mesh-edge link bounds (`roundf`; 37 FindPath
  vectors changed: 32 FindPath + 5 FindRoute across 9 zones), takes the random point's height from closestPointOnPoly, and refuses a tile
  with more polys than maxPolys with a status. The fork's ref checks in the findPath neighbour
  loops (1.6.0: `getTileAndPolyByRefUnsafe`) stay, as a crash guard; valid refs behave the same.
- Not ported: USE_MAP_MMFS (`.mmf` cache, off by default, no files exist); `#path` debug commands
  (ShowPath/ShowNodes/NodeInfo spawn NPCs); Detour raycast, sliced pathfinding, tile removal/state,
  crowd, tile cache, the Recast builder.
- **Oracle**: `crates/eq-map/oracle/` (`oracle.cpp`, shim headers, `build.sh`) compiles the public
  upstream sources above with MSVC x64 (`/O2 /fp:precise`, the EQEmu GLM defines) plus Detour 1.6.0
  and zlib 1.3.1 (the vcpkg versions; `build.sh` names the checkouts),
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
- Kept C++ behaviour: a navmesh tile Detour 1.6.0 refuses (more polys than the ref's poly bits hold, bad magic,
  occupied slot) is skipped by the loader, leaving a partial mesh; the Rust returns the same status and logs
  the dropped tile to stderr. FindBestZ changes the caller's `start.z`; FindClosestZ etc. return the
  C++ values on misses; LineIntersectsZoneNoZLeaps re-tests the whole line (done once here, same
  answer); FindRoute never clears `stuck`; FindPath passes AREA|ALL crossings (AREA wins);
  the waypoint route reads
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
- Not tested live: rust-zone uses it for NPC movement (FindBestZ, water, navmesh paths), which is not live-tested.

### Lua quests in the zone (`crates/zone/src/quest.rs`) - integration-tested with a fake client; one hail live-tested 2026-11-30

- **Lua gaps by use (lua/gaps-2)**: `Mob:SetSpecialAbility` / `SetSpecialAbilityParam` (the AI state and the type's `special_abilities` column stay in step), `ModSkillDmgTaken` (applied to melee damage as `GetSkillDmgTaken`'s script part; item/spell bonuses of that function are not ported), `TempName`, `SetBodyType` (no spawn-packet resend for types 11 / 65+), `ChangeSize`, `NPC:SaveGuardSpot`, `GetSp2`, `GetSpawnPointID`, `GetGuardPointX/Y/Z`, `GetRaceName` / `GetBaseRaceName` / `GetClassName` / `GetBaseRace` (`names.rs`, generated by `tools/gen_names.py`; class names are the level-0 names), `EntityList:MessageClose`, `FindDoor` / `GetDoorsByDoorID` and the `Lua_Door` getters, `SetLockPick`, `SetKeyItem`, `SetOpenType`, `ForceOpen` / `ForceClose` (including the alt modes), data buckets (`Get/Set/DeleteBucket` on a client's character or an NPC's type, `Get/Set/DeleteAccountBucket`, `eq.get_data/set_data/delete_data`, `Zone:Get/Set/DeleteBucket`, nested `a.b` keys as JSON, expiry strings; read and written straight in `data_buckets`, upstream's in-memory cache in front of it is not ported), quest globals (`Mob:GetGlobal/SetGlobal/DelGlobal/TarGlobal` on `quest_globals` with the option bits and `QGVarDuration`; `eq.set_global` / `delete_global` / `get_qglobals` on the same table, see the Lua quest section), `eq.get_zone()` and the `Zone` variables, entity variables (`Set/Get/Delete/ExistsEntityVariable`, dropped with the mob), `Client:IsTaskActive/IsTaskCompleted/IsTaskActivityActive/UpdateTaskActivity`. The door getters read the snapshot taken when the event was sent, like the mob getters.
Port of the call sites of `QuestParserCollection` (`client.cpp`, `client_packet.cpp`, `entity.cpp`, `attack.cpp`,
`QuestManager::Process`). Lua only (Perl is out of scope).
- **Threading**: the engine (a LuaJIT state behind `Rc`, not `Send`) runs on its own thread, one per booted zone
  (`Server::quests_start` in `zone_init_npcs`, dropped in `zone_destroy`). Each event is sent with a snapshot of the
  entities it can touch (name, hp, level, npc type id and name); the thread runs the scripts and answers with the
  event's return value and the list of `Action`s the script did (Say, Shout, Emote, Message, AddEXP, SummonItem), which the
  zone applies after the event (so a script never holds a borrow of the entity list, and a panic only turns quests off
  for that zone). `Server::quest_flush` runs the actions that need the database (items, experience) on the next async
  pass.
- **Paths**: `server.directories.quests` (default `quests/`) and `lua_modules` (default `lua_modules/`) under the server
  directory (`Config::quest_dir`, `lua_module_dir`; an absolute path is used as is). One quest dir (upstream lets
  `quest_directories` list several: only the single value is read).
- **Events wired**: EVENT_SAY (player scripts for any /say, then the targeted NPC when within `Range:Say` (2D) and not
  engaged: `Server::quest_say`, from `ChannelMessageReceived`), EVENT_SPAWN (`add_npc`, after the NPC is in the list),
  EVENT_DEATH (before the NPC dies, a non-zero return keeps it alive at 0 hp) and EVENT_DEATH_COMPLETE (after the corpse;
  `death.rs::npc_death`, `e.corpse`/`e.killed` set, the killer is `e.other`), EVENT_ENTER_ZONE (player scripts, end of
  `CompleteConnect`), EVENT_TIMER (`eq.set_timer`, checked every zone loop pass only while a timer exists; a mob's timers
  are dropped when it is removed or dies).
- **Bindings acting on the zone**: `Say`/`Emote` = `MessageCloseString` (200 units, type 10, GENERIC_SAY/GENERIC_EMOTE with the
  clean name), `Shout` = every client (type 262, GENERIC_SHOUT), `Client:Message(type, text)`, `AddEXP` through the kill
  experience path (`death.rs::apply_exp`, con 0xFF, then the GAIN_XP message and a character save), `SummonItem` through
  `summon_item` to the cursor.
- **Not ported / shortcuts**: `Chat:QuestDialogueUsesDialogueWindow` and `Chat:AutoInjectSaylinksToSay` (no dialogue window, no
  saylink injection: the text goes out as written), the `language` argument of `Say`/`Shout`, proximity say, LDoN/emote hails,
  EVENT_AGGRO_SAY (engaged NPCs ignore /say), the zone-wide script variants (`EVENT_ENTER_ZONE`/`SPAWN_ZONE`/`DEATH_ZONE` for
  `zone_controller`), EVENT_DEATH/DEATH_COMPLETE for players and the death `spell_id` (always 0, melee only; the combat record
  fields `combat_start_time`/`combat_end_time`/`damage_received`/`healing_received` are 0), `AddEXP`'s conlevel/resexp
  arguments and level-ups (as for kills), the `EVENT_TIMER` pause/resume and encounter-owned timers, `#reloadquests`
  (the engine reloads only on zone boot), quest globals, the other `eq.*` and class methods, `Lua_EntityList`.
- **Tests**: `quest::tests` (no database: events, actions, errors, timers, death fields) and `itest_quests` (fake world + fake
  RoF2 client on scratch tables with original scripts in a temp dir: spawn event, repeating timer, enter zone, hail with
  `e.self:Say` + AddEXP + SummonItem, a Lua error, and EVENT_DEATH/DEATH_COMPLETE after a real kill).

### Lua quest engine, first slice (`crates/eq-quest-lua`) - upstream 1d9cb5c, unit-tested against a fake zone, wired into `crates/zone` (below); the second slice below added most of the events and API
`mlua` 0.10 with vendored LuaJIT (builds with MSVC; see "Building" below). The zone is behind the `QuestHost` trait
(entities are ids, `EntRef { id, kind }`), so the crate runs without a zone. Port of `lua_parser.cpp`,
`lua_parser_events.cpp`, parts of `lua_general.cpp`/`lua_mob/client/npc/entity`, and the Lua rules of
`quest_parser_collection.cpp` (Lua is the only interface, so "first interface with a file" is just the Lua file).
- **Discovery** (`GetQIByNPCQuest`, `...PlayerQuest`, `...GlobalNPCQuest`, `...GlobalPlayerQuest`, `...EncounterQuest`),
  per quest dir, exact order: NPC = `<zone>/v<ver>/{id,name,name_id}`, `<zone>/{id,name,name_id}`,
  `global/{id,name,name_id}`, then `<zone>/v<ver>/default`, `<zone>/default`, `global/default`; the name has
  backticks replaced by `-`; npc type 10 is `zone_controller`; no npc_types row means no script. Player =
  `<zone>/v<ver>/player`, `<zone>/player_v<ver>`, `<zone>/player`, `global/player` (only once the zone is loaded).
  `global/global_npc.lua`, `global/global_player.lua`. Encounter = `<zone>/v<ver>/encounters/<name>`,
  `<zone>/encounters/<name>`, `global/encounters/<name>`.
- **Loading**: lazy on first event, cached per NPC type / player / global (a failed lookup is cached for NPCs, global_npc
  and encounters until `reload_quests`; player scripts are searched again until one exists, as upstream). Each script runs
  in its own environment table (`__index = _G`) kept in the Lua registry under `npc_<type>`, `player`, `global_npc`,
  `global_player`, `encounter_<name>`; a script that fails to run is not marked loaded (no subs). Reload makes a fresh
  Lua state (`luaL_openlibs` equivalent, debug included, `math.randomseed(os.time())`), runs `global/script_init.lua`
  then the zone's `script_init_v<ver>.lua` (else `script_init.lua`) for every quest dir, and adds `lua_modules` dirs to
  `package.path`/`cpath`.
- **Dispatch** (`QuestParserCollection::EventNPC`/`EventPlayer`): local script, then global, then handlers registered by
  encounters (`npc_<type>` then `npc_-1`; `player`); all three always run, the first non-zero return wins. A Lua error is
  logged through `QuestHost::log_quest_error` and kept in a list capped at 30 (`World:MaximumQuestErrors`), the event
  returns 0 and the host keeps running.
- **Events** with the numeric `QuestEventID`s and the `Event.<name>` table: say (`self, other, message, language`),
  spawn (`self`), death and death_complete (`self, other, killer_id, damage, spell, skill_id, killed_entity_id,
  combat_start_time, combat_end_time, damage_received, healing_received`, plus `corpse` and `killed` when the host passes
  them), enter_zone (player, `self`), timer (`self, timer`; NPC and player), encounter_load/unload (`name`, `data`).
  The death `data` string is parsed like C++ (space separated, bad/missing fields 0).
- **Timers**: `eq.set_timer(name, ms[, mob])`, `eq.stop_timer(name[, mob])` (owner = the running quest's NPC/client/
  encounter; setting an existing name restarts it); `QuestEngine::process_timers()` is `QuestManager::Process` (list order,
  repeating). **Difference**: each timer fires at most once per `process_timers` call (upstream restarts the scan after
  every fire, which spins forever on a 0 ms timer).
- **Encounters**: `eq.load_encounter[_with_data]`, `eq.unload_encounter[_with_data]`, `eq.register_npc_event`,
  `eq.unregister_npc_event`, `eq.register_player_event`, `eq.unregister_player_event` (both overloads each).
- **Bindings**: Mob/NPC/Client objects (one userdata, `EntKind` decides): `GetName GetID GetHP GetLevel GetNPCTypeID Say
  Shout Emote Message` (any mob), `AddEXP(exp)` and `SummonItem(item[, charges[, aug1..aug5]])` (clients only; on others
  the luabind "nil value" error); a null object (`other` with no initiator) returns defaults. `Spell` (`.valid`, `.null`,
  `ID()`) for `e.spell`.
- **Not ported in this slice** (the second slice below binds many of them): every other event (trade, attack/combat/aggro, signal, hp, item/spell/bot/merc/zone scripts, the
  timer start/stop/pause events, ...), item/spell/bot/merc/zone script discovery, `load_order.txt` Lua mods and the
  mod hooks (`LuaMod`), `luabind` classes other than the six methods above (no `Lua_EntityList`, `Lua_Item`, ...), the other
  `eq.*` functions, `Lua_Encounter` (`e.encounter`, encounter-owned timers via `eq.set_timer(name, ms, encounter)`),
  quest globals/`QuestManager` state (`depop`, signals), `SANITIZE_LUA_LIBS`, `#questerrors` command, and the
  `IsResumedFromZoneSuspend` guard. `Say`/`Shout` with a language skip the channel-message path (the host decides).
- **Building**: LuaJIT builds through `cc`/`msvcbuild.bat`; a shell with `NoDefaultCurrentDirectoryInExePath=1` makes
  that batch file fail ("'minilua' is not recognized"), so unset it for the cargo command
  (`env -u NoDefaultCurrentDirectoryInExePath cargo build`). The test binary links with a harmless LNK4098 (LIBCMT) warning.
- **Tests** (`cargo test -p eq-quest-lua`, original scripts, fake zone): say with `findi`, discovery precedence file by
  file, global and encounter dispatch and return values, spawn/death tables, timers, reload, Lua errors (runtime, syntax,
  script_init) not crashing, error cap, player scripts and client methods, encounters.
### Hot reload (`crates/zone/src/hot_reload.rs`, `quest.rs`, `crates/eq-quest-lua`) - a Rust-only improvement, not in upstream

Nothing reloads unless a GM command, a world reload request or the opt-in script watcher asks; boot and every
other path are unchanged. No new rules. Design: three classes (scripts, content snapshot, spawned-entity data).

| What | How | Needs |
|---|---|---|
| Quest scripts (class B) | `#reload quests` (all scripts and a fresh Lua state in the running script thread; Lua timers, pending work and proximities survive), `#reload quests reset` (also drops the timers), `#reload quests hard` (the C++ way: the thread is stopped and started again, everything is lost), `... global` (every zone: zone -> world `ServerOP_ServerReloadRequest` -> all zones). `ServerOP_HotReloadQuests` is unchanged. | nothing |
| One script file | `eq_quest_lua::QuestEngine::reload_file`: only the packages loaded from that file are loaded again, in a fresh environment; timers, other scripts and the Lua globals stay. A script that fails to load keeps its previous version; the errors come back (GM chat for the commands, the quest log for the watcher). | nothing |
| Script watcher | config only: `server.zones.quest_watch: true` in `eqemu_config.json` (default off). The script thread polls the modification time of every script it has loaded twice a second and reloads the changed ones between events. | nothing |
| Rules (class A) | `#reload rules [global]`: the rule set is read again, then the formulas and the script thread's rule copy follow and the content generation goes up. All of it happens inside one handler, so a tick sees the old or the new rules, never a mix. | nothing (rules read once at boot into other state, e.g. network options, need a restart) |
| Spells (class A) | `#reload spells [global]`: `spells_new` is read off the zone loop in a background task; the finished set replaces `Server.spells` between two ticks (a load that comes back empty is refused, the old set stays). Buff ticks read the set each tick. The script thread gets the new valid-spell list. | nothing; a changed name or icon is not pushed to clients until they see the buff again |
| Items (class A) | `#reload items [global]`: the rows of the items this zone has cached are read off the loop; the ones whose data changed (byte compare) replace the cached copy, every carried, worn, banked or cursor item that uses it is re-pointed, bonuses are recalculated, and the changed worn/carried slots are resent (`OP_ItemPacket`). | nothing; items nobody has loaded yet are read fresh anyway |
| NPC types (class C) | `#reload npctypes [global]`: the zone's `npc_types` rows are read again into the spawn cache; a changed type is used from the next spawn. | standing NPCs keep what they spawned with (depop or `#repop`); doors, objects and spawn2 rows are not reloaded |
| Status | `#reload status`: content generation, background loads running, watcher on/off | |

Reload types above 35 (spells 100, items 101, npctypes 102) are Rust-only `ServerReload::Request` types for `global`; a C++ zone ignores them. A rules, spells or items reload is not diffed against the database: it is a full replace, so a failed read of rules keeps what loaded.

Limits: not reloaded at all: Rust hooks (native code), faction, loot, merchant and zone_point tables, doors/objects/spawn2. The watcher knows only scripts that are already loaded; a new script file, or one that shadows a lower
priority script, needs `#reload quests`. Lua globals of a reloaded script are lost (a new environment). `#reload quests` is the soft reload; the C++ behaviour
is `#reload quests hard`.

Found by the reload soak (25 bots with a reload of every type each 0.7 s for 4 minutes, scripts rewritten and broken
in turn; the findings count matched a run without reloads, no panic, no stuck zone, Lua state flat over 100 reloads):
a buff whose spell a `#reload spells` removed never ticked down or faded (it now fades at the next buff tic).
Known limits: a soft reload unloads encounters like the C++ `ReloadQuests` (a script loads them again with
`eq.load_encounter`); a rule override deleted from `rule_values` keeps its value until restart (rows are applied over
what is loaded, as `LoadRules`); items held by corpses, merchants, NPC loot and open trades keep the old item data until
they are loaded again; `reload_file` loads the script at once, outside an event, so a top-level statement that asks the
zone for entities sees none.

Fixed while wiring this: world's `ServerReload::Request` type numbers (`no_zone_boot_required`, the Opcodes, Rules and
Logs cases) were one too high for Logs and every type after it against upstream's `ServerReload::Type` (Rules was 25,
SkillCaps' number); they now follow the enum. The zone now reads `ServerOP_ServerReloadRequest` (0x4100) for Quests,
QuestsTimerReset and Rules; other types are still ignored.

### Tools: eq-bot (`crates/eq-bot`) - test tooling, not a port of an upstream program
A headless RoF2 bot SDK (`Bot::connect(cfg).login(..).enter_world(..)`, events, model, actions) and the
`eq-bot-run` scenario runner (JSON report), for testing the Rust servers and later the C++ ones. It reuses
`eq-stream` for the client side of the stream and decodes server packets with its own readers over the
`eq-rof2` layouts (eq-rof2 only decodes client to server).
- Tested (2026-11-30): unit tests for the stream (acks, out of order, loss and resend, fragments), the
  readers, the model, the login crypto; `tests/full_flow.rs` (with `EQEMU_SERVER_DIR`) runs rust-login (the
  binary), rust-world and rust-zone on loopback with scratch `zz_rustzone_eqbot<pid>_*` tables: a bot logs
  in, creates a character, zones into a start zone and sees its NPC spawns, says, moves (the zone saves the
  new position), targets and camps; then the scenario runner passes against the same stack.
- Limits: straight-line movement, inventory decoded to a count, the zone-change flow is written but not
  covered by a test, no spells/trade/merchant/loot, see DIFF.md for the C++ comparison. See its README.
- Changed outside the crate: the loginserver reads `RUST_LOGIN_TABLE_PREFIX` (a `zz_` prefix) to use scratch
  `login_*` tables; unset (the default) it uses the real tables as before.
- WP-BOT5 soak harness (`src/soak.rs`, `tests/soak.rs`, ignored tests, need `EQEMU_SERVER_DIR`; `cargo test -p eq-bot --test soak -- --ignored test_soak_5_bots_2_min`): N bots loop zone-in, walk, say, target, combat, loot, merchant, spell, group, neighbour zone, camp and relog. Harness bug fixed 2026-11-30: the zone port range was released and then reused by `bind(:0)` sockets (the world UDP socket), so the second zone could not bind and every relog (and the target step after it) stalled; the range now comes from below the OS ephemeral range. Not a server bug (5 bots x 2 min: 41 loops, 0 findings).
- Soak findings (2026-11-30, `tools/soak-runs`): every loop step checks a real server outcome counted from packets (OP_Death kills, OP_ExpUpdate, loot, buys and sells, buff, pet, combine messages, door move, group packets) and the report lists the counters, zone main-loop timing (`rust_zone::loop_stats`, off unless a test sets `Server::loop_stats`) and process memory; `crates/eq-bot/scripts/soak_scan.py` adds the [Error] / panic / `assert_scrubbed` scan of the server log. Server bug fixed: a depopped NPC that had a target (a pet dismissed in a fight) was never removed, because the process loop took the target branch before the `p_depop` check (test `a_depopped_pet_with_a_target_is_removed`). The loop now handles pending world messages before the tick's client packets (the C++ order). Kept C++ behavior: the same account entering a zone again kicks the old session, and the old session's destruction removes the new admission (`RemoveAuth(name, lskey)`), so a re-entry before the old stream is gone ends in "failed zone auth check"; "Ghosting client" (a zone entry while the old session still exists) is the same upstream line. Kept: experience goes to the top damage dealer, not the killer (`kills_without_xp`). Guild chat: the soak's first runs got "not in a guild" / no-access answers because its seed was wrong, not because guilds are missing (guilds are ported): the loader ignores guild ids from 50000 up, a member needs a rank from 1 to 8 and the guild needs `guild_permissions` rows. The seed now has guild 9001, rank 8 and permissions 19 and 20, and the step expects the echo (`guild_chat_echoed`). A merchant serves one customer at a time (MERCHANT_BUSY), as upstream.
- Coverage group 4 (`tests/coverage.rs`, `group4_*`): parcels (send, world delivery, retrieve), /petition (stored, one per account, GMs told; the RoF2 patch file maps the GM petition opcodes to 0x0000, so GM view/resolve cannot be driven by a RoF2 client), the GM client opcodes refused for a player, the guild bank in the guild hall (deposit, promote, permissions, withdraw) and barter (buy line, refused oversized sale, sale; this scenario is `#[ignore]`d for now: against current main the sale is answered but the buyer ends with no rations). `Stack::new_gm` makes a GM account (world reads the account status at login). World caches the zones that have GMs every 6 s, so a GM-only emote sent right after a GM zoned in is not delivered.
- WP-BOT3 differential harness (`crates/eq-bot/DIFF.md`, `tests/diff_cpp.rs`, needs `EQBOT_CPP_BIN`): the same scenario against vanilla
  1d9cb5c C++ world/zone/loginserver (built in scratch-upstream-build, test-only world UDP port patch) and the Rust servers; packets
  per opcode and DB rows diffed with masks, spawns compared by spawn point, plus inventory (move an item) and combat (kill an NPC) steps.
  After the triage: login, world, profile and inventory packets identical; spawns 168 identical / 4 RNG picks; remaining diffs are
  features not ported yet (max HP/mana/endurance, equipment materials, doors and objects, findable NPCs, zone-in extras), listed in DIFF.md.
  Triage fixed three rust-zone profile bugs (InnateSkills, tributes, expansions: `innates.rs`).
- Not live-tested against a real client.

### zone tradeskills (`crates/zone`: tradeskills.rs) - upstream 1d9cb5c, integration-tested with a fake client, not live-tested
Ported: `OP_TradeSkillCombine` (`Object::HandleCombine`: inventory containers by bag type and world containers through
`tradeskills::State::objects`, the transformation and detransformation molds, the class/race gates of alchemy, tinkering and poison,
`must_learn`, `skillneeded`, lore conflicts), `ZoneDatabase::GetTradeRecipe` (both forms, the same SQL, the augmented-component and
container-type checks), `Client::TradeskillExecute` (success chance formula incl. the trivial 95%+1%/40 rule, `nofail`, GM flag,
`Skills:TradeSkillClamp`, `TrivialTradeskillCombinesNoFail`, success/fail result items, quest recipes), `CheckIncreaseTradeskill` and
`CanIncreaseTradeskill` (two-stage skill-up with the `Character:TradeskillUp*` rules, the tradeskill-over-200 limit),
`Client::SetSkill` (row in `character_skills` and `OP_SkillUpdate`), `UpdateRecipeMadecount`, learned recipes (`char_recipe_list`;
`LearnRecipe` and `ScribeRecipes` exist as server methods, no item-click caller yet), `OP_RecipeAutoCombine`
(`HandleAutoCombine`), `OP_RecipesFavorite`, `OP_RecipesSearch` (same queries, content filter, skill-diff limit), `OP_RecipeDetails`.
The rolls draw in the C++ order from `zone->random` (the `Roll(aa_chance)` draw included); tests script them through
`Server::tradeskills.rng`. Pinned by unit tests for the chance and skill-up math (numbers from the C++ source) and by
`itest_tradeskills.rs` (success with skill-up, failure, unknown combination, search, details, auto-combine; rows in `zz_rusttrade_<pid>_*`).
Not ported (needs systems that are not ported yet): quest events (`EVENT_COMBINE*`, `EVENT_SKILL_UP`), player event logs, group
messages (`has successfully fashioned`), task updates, `CheckItemDiscoverability`, the new-tradeskill-title notice, and the spell/AA/item
bonuses (`ReduceTradeskillFail`, `SalvageChance` (so the salvage roll never happens), `TradeSkillMastery`, item `skillmod`: all 0),
`Object::HandleAugmentation` (belongs to `OP_AugmentItem`), `OP_TradeSkillRecipeInspect`, the world-container objects themselves
(`State::objects` is filled by the objects/doors work).
Kept C++ behaviour: the combine consumes the container contents before the roll; `OP_RecipeAutoCombine` answers the alchemy/tinkering/poison
class gates with an empty `OP_TradeSkillCombine` and does not honour `replace_container`; `(must_learn & 0xf)` is checked as `== 1` in
`OP_TradeSkillCombine` and as non-zero in auto-combine; stage 2 of the skill-up is rolled even when stage 1 failed; the unsigned
`skill - trivial` wrap.
Fixed C++ bugs: the transformation mold reads the instance it just deleted (use-after-free; a copy is used); an empty transformation mold
logs `inst->GetItem()->ID` on a null instance (crash; skipped).

### zone vitals (`crates/zone`: bonuses.rs, vitals.rs, innates.rs) - upstream 1d9cb5c, not live-tested
Client HP, mana and endurance. Ported: `Mob::CalcItemBonuses`/`AddItemBonuses` (item stats, level requirements and recommended-level
scaling, augments, the `Character:Item*Cap` rules; worn and focus spell effects are not: no spell effects from items),
`CalcHeroicBonuses` (data-bucket scaling not ported), `CalcCurrentWeight`, `CalcSTR..CalcCHA` and `CalcMaxHP/Mana/Endurance` through
`eq-formulas` (its `BaseData` gained `hp_regen` and `end_regen`), `CalcHPRegen/ManaRegen/EnduranceRegen` and their caps,
`DoHPRegen/DoManaRegen/DoEnduranceRegen` on the 6 s tic, `CalcRestState`, `Increment/DecrementAggroCount` (computed from the NPC hate lists
once per NPC cycle), `SetHP/SetMana/SetEndurance`, `Mob::SendHPUpdate`, `CheckManaEndUpdate`, the logged-off replenishment and the saved
HP/mana/endurance/RestTimer, and `Client::SetLevel` (level update packet, points, CalcBonuses, HP/mana, who level) with the level-up check of
`SetEXP` used by the kill experience. Not ported: AA bonuses (tribute: see "Zone tribute and guild tribute"), spell bonuses other than what the buffs already provide, hunger
and thirst (never starved), group leadership, the `OP_HPUpdate` copies for groups, raids and XTargets, quest and guild events of SetLevel.
Kept C++ behaviour: the zone-in profile keeps the saved `cur_hp` (only the mob's HP is clamped).
Pinned in `vitals_tests.rs` (numbers from the C++ source) and by the eq-bot diff harness against the vanilla C++ zone.

### zone player groups (`crates/zone`: groups.rs) - upstream 1d9cb5c, integration-tested
Player groups ported from upstream `zone/groups.cpp`, `zone/client_packet.cpp`, `world/zoneserver.cpp`, `zone/worldserver.cpp`, and `zone/exp.cpp`.
- Ported: Group creation, invite/accept/cancel (`OP_GroupInvite`, `OP_GroupInvite2`, `OP_GroupFollow`, `OP_GroupFollow2`, `OP_GroupCancelInvite`), disband and leave (`OP_GroupDisband`, `OP_GroupUpdate`), leader change (`GROUP_ACT_MAKE_LEADER`), leadership assignment, and disbanding when members fall below minimum or leader leaves.
- Persistence: `group_id` and `group_leaders` database tables updated via `eq-db-repos` queries.
- Servertalk / cross-zone: `ServerGroupIDReply_Struct`, `ServerGroupLeave_Struct`, `ServerGroupJoin_Struct`, `ServerForceGroupUpdate_Struct`, `ServerDisbandGroup_Struct`, `ServerGroupInvite_Struct`, `ServerGroupFollow_Struct`, `ServerGroupFollowAck_Struct`, `ServerGroupChannelMessage_Struct`, relayed through world servertalk to keep in-zone and out-of-zone group state synchronized.
- Group chat: `/gsay` (`CHAN_GROUP`) delivered to all local group members and broadcast across zones via world servertalk.
- Group combat and XP: group HP updates (`send_group_hp_update`) dispatched on client HP changes; group XP split on NPC kill (`Group::SplitExp`) calculated using con, group size, and level proportion, awarding split XP to group members in the same zone.
- Not ported: leadership AA abilities / group mentor bonuses, group dynamic zones.
- Tests: `itest_groups.rs` integration test verifying two clients in a zone doing invite, accept, database persistence verification (`group_id`/`group_leaders`), `/gsay` delivery to both clients, NPC kill with split XP awarded and saved, and disband with database cleanup.

### zone small opcodes (`crates/zone/src/ops_ad.rs`) - upstream 1d9cb5c, unit-tested
`OP_Heartbeat`, `ClientTimeStamp`, `CrashDump`, `DumpName`, `OpenInventory`, `ItemViewUnknown`, `WorldUnknown001`, `0x0193`, `GuildPeace` and `GuildWar` are silent arms (upstream returns at once). `OP_ClearSurname` (`ChangeLastName("")`), `OP_SetRunMode` (`Client::runmode`; the endurance regen now uses `runmode && animation != 0 && no horse` as `client_mods.cpp`, not "moving"), `OP_ReloadUI` (guild ranks, members and rank names again), `OP_YellForHelp` (the client id to clients within 100), `OP_PickZone` (size check only), `OP_BookButton` (recipes of the book, one item used up, `OP_FinishWindow`) and `OP_FriendsWho` (`ServerOP_FriendsWho` to world). Not ported (the gap audit listed them as no-ops, but upstream does work): `ChangePetName`, `TaskTimers`, `TradeSkillRecipeInspect`, `AggroMeterLockTarget`, `LDoNInspect` (zone/ldon), `RemoveTrap` and `UpdateAura` (auras).

### zone guild bank (`crates/zone/src/guild_bank.rs`) - upstream 1d9cb5c, unit- and integration-tested (scratch `guild_bank` table), not live-tested
`Handle_OP_GuildBank` (promote, view, deposit, permissions, withdraw, split, merge, the acks), `GuildBankManager` (load per guild from `guild_bank`, the RoF2 `OP_GuildBankItemList` window at zone-in and when a member joins a guild in the hall, `OP_GuildBank` item updates to every guild member in the zone). Only in zone 345 (the guild hall, as `GuildBanks` upstream); anywhere else every action is just acknowledged. 40 deposit and 200 main slots (RoF2).
- Kept C++: deposit rules (no-drop, attuned, non-empty bag, temporary, a lore item the bank holds are refused; the item stays on the cursor), the empty-hands and lore rules of a withdraw, the withdraw permission `GUILD_ACTION_BANK_WITHDRAW_ITEMS`, the item update sent to the guild carries the acting member's usable flag, one bank per guild held in memory (a second zone process of the same guild would not see changes).
- Fixed vs C++: (1) `IsGuildBanker` is true for every RoF2 client upstream (`a || b || RoF ? true : false`), so nothing but the withdraw rank was checked: here deposit, view, promote, split, merge and item permissions need `GUILD_ACTION_BANK_DEPOSIT_ITEMS`, `_VIEW_ITEMS`, `_PROMOTE_ITEMS` and `_CHANGE_ITEM_PERMISSIONS`, and a withdraw also honours the item's own permission (banker only = the leader or a member with the banker flag, single member = `who_for`, public, public if usable); (2) areas and slots are bounds checked (the C++ `operator[]` on a map creates rows); (3) a split must leave both halves positive (the C++ takes any quantity and could make a negative stack, a stack of nothing or more than there was); (4) a withdraw of a stack of 0 gives nothing; a stack withdraw is cut to what the row holds; (5) merge persists the merged row (the C++ skips it when the stack fills exactly, so the merged rows vanished at the next load) and never grows a stack past its size; split and merge run in one SQL transaction; (6) the database is written before memory and before the item moves, a failed write refuses the action and the item stays where it was; a withdraw removes the row before the item reaches the cursor (a crash between loses, never duplicates); (7) a permission value above 3 is ignored.
- Not ported: the player event log (`GUILD_BANK_*`), the pre-RoF `GuildBankClear` and per-item packets (RoF2 only), `OP_GuildBank` for clients before RoF.

### zone guild extras (`crates/zone/src/guild_ops.rs`) - upstream 1d9cb5c, unit- and integration-tested
`OP_GuildLeader` (same zone only; `SetGuildLeader` writes `guilds.leader`, makes the old leader an officer without the banker flag and the new one leader and banker, then the refreshes and a rank update to the guild), `OP_GuildStatus` (the string ids 12256 to 12260), `OP_GuildManageBanker` (only the leader changes banker flags, a member changes his own alt flag, others need `GUILD_ACTION_MEMBERS_CHANGE_ALT_FLAG_FOR_OTHER`; the own-name test is the C++ `strncasecmp(name, member, strlen(name))` prefix match, kept) and `OP_BankerChange` (carried and banked coin converted to the fewest coins at a banker within `USE_NPC_RANGE2`; C++ stores the converted platinum in an int32, here it is capped at `i32::MAX`; `POSSIBLE_HACK` player events are not ported). `ServerOP_GuildRankUpdate` now does what `EntityList::SendGuildMemberRankAltBanker` does: `OP_GuildMemberRankAltBanker` to every guild member in the zone, and the rank and guild-show appearance of the member. Kept C++: GuildLeader does not check that the new leader is in the guild.

### zone guilds (`crates/zone`: guilds.rs, `crates/world`: guilds.rs) - upstream 1d9cb5c, integration-tested
Guilds ported from upstream `common/guild_base.cpp`, `zone/guild.cpp`, `zone/guild_mgr.cpp`, `world/wguild_mgr.cpp`, and `zone/client_packet.cpp`.
- Ported: Guild loading (guilds, ranks, permissions from database repositories), `OP_GuildsList` (cereal binary wire serialization) sent at world/zone entry, PlayerProfile/spawn guild appearance updates (`guild_id`, `guildrank`, `guild_show`), `OP_GuildMemberList`, `OP_GuildMOTD`, and `OP_GuildUpdate` (rank permissions and rank names) at zone-in.
- Management & permissions: GM `#guild` command (`create`, `delete`, `info`, `list`, `set`, `setrank`, `setleader`, `help`) and client packet equivalents (`OP_GuildCreate`, `OP_GuildDelete`, `OP_GuildInvite`, `OP_GuildInviteAccept`, `OP_GuildPromote`, `OP_GuildDemote`, `OP_GuildRemove`, `OP_SetGuildMOTD`, `OP_GuildUpdate`). Upstream rank permission evaluation based on bitmask flags (`GUILD_ACTION_*`).
- Live test 3 fixes: `GuildPromoteStruct` had `target`/`name` and `rank`/`myrank` swapped against upstream (target at 0, name at 64, rank 128, myrank 132), so the client's promote asked for rank 0 and was refused as "no permission" even for the leader; `#guild create` sends `OP_GuildsList` to the new leader before the guild id appearance ("You have joined Unknown Guild"); a zone-in for a guild this zone has not cached reads it from the database before the MOTD (an unknown guild still says `ERROR GETTING MOTD!` as upstream). GM `#instance` (create/destroy/add/remove/list) and `#dz` (cache reload/destroy/list/listdb/lockouts remove/makeleader/unlock) are ported (saylinks are plain text; `#dz makeleader` acts on this zone and the database, no world request). An expiring expedition instance sends its members to the dynamic zone's safe return, else to the bind point, exactly as upstream: the safe return is only what a script set with `SetSafeReturn`.
- Cross-zone servertalk: Guild chat (`/gu`, `CHAN_GUILD`) relayed through world servertalk to members across zones; world member presence updates (`OP_GUILD_MEMBER_UPDATE`, `OP_REQUEST_ONLINE_GUILD_MEMBERS`, `OP_ONLINE_GUILD_MEMBERS_RESPONSE`); rank updates, member add/remove, motd refresh, and guild delete synchronization across zone servers.
- Not ported: guild halls (explicitly out of scope). The guild bank is ported, see "zone guild bank". Guild tributes: see "Zone tribute and guild tribute".
- Tests: Unit tests for rank permission bit calculations and cereal wire serialization in `guilds.rs`. Integration test `itest_guilds.rs` with fake world and two fake RoF2 clients verifying GM guild creation, invite/accept handshake, `/gu` cross-zone chat heard by both, rank promotion, and member removal with database verification against scratch tables (`zz_*`).

### Player death, corpses, consent, drag, resurrection (`crates/zone`: `player_corpse.rs`, `respawn.rs`, `death.rs`, `corpse.rs`) - upstream 1d9cb5c, fake-client and unit tested, not live-tested

- `zone/attack.cpp` - `Client::Death`: the experience loss (`UseDeathExpLossMult` with the 11 percentages and
  `DeathExpLossMultiplier`, else `level * (level / 18.0) * 12000`; `DeathKeepLevel`; none outside
  `DeathExpLossLevel..=DeathExpLossMaxLevel`, for a GM, or when a client or a client's pet kills you) is applied with
  `SetEXP` (a level can drop; `death.rs::set_exp` is the tail of `AddEXP` split out), non-persistent buffs fade
  (`Spells:BuffsFadeOnDeath`), and a non-GM with `LeaveCorpses` at `DeathItemLossLevel` or more (or
  `LeaveNakedCorpses`) leaves a corpse. As in the C++ the corpse takes the dead player's entity id (the other clients
  know the player by it) and the player gets a fresh one at once (the C++ sets 0 and picks one in `ClearHover`);
  `death.rs::client_melee_death` returns the new id and `EntityList::rekey_client` does the move.
- `zone/corpse.cpp` - `Corpse::Corpse(Client*)` (coin unless `RespawnFromHover`, `LeaveCursorMoneyOnCorpse`, every
  possession slot 0..=33 and the 200 sub-slots of every bag, tints, auto-consent of guild and group, decay from
  `Character:CorpseDecayTime`, rez timer from `CorpseResTime`/`DuelCorpseResTime`, the removed slots deleted from
  `inventory` and the cursor saved), `MoveItemToCorpse`, `Save` (a new row and its items, or the row only),
  `Delete`, `Bury`, `Process` (owner-online check through world `ServerOP_IsOwnerOnline`, rez timer pause while the
  owner is offline, `CompleteResurrection`, decay: buried with `Zone:EnableShadowrest` else deleted),
  `LoadCharacterCorpse`/`ZoneDatabase::LoadCharacterCorpses` (at zone boot, unburied rows of this zone and instance, the
  decay time from the row's age), `Summon`, `CastRezz`, `SetRezTimer`, `AddConsentName`/`RemoveConsentName`.
- Looting (`corpse.rs`): a player corpse opens for its owner (`LootRequestType::SelfLoot`) and a GM; the coin goes to
  the player and the row, items leave the rows one by one (`DeleteItemOffCharacterCorpse`), a looted bag brings its
  content (`GetItem`'s bag data), an emptied corpse is deleted at `EndLoot`, the locked flag refuses non-admins.
  Consent does NOT let anyone loot (upstream: `CanPlayerLoot` is the PVP item rule); it lets the consented player
  summon and drag the corpse (`Corpse::Summon`), as in the C++.
- `zone/client_packet.cpp` - `OP_CorpseDrag`, `OP_CorpseDrop`, `Client::DragCorpses` (every Process), `OP_Consent`,
  `OP_ConsentDeny` (`ConsentCorpses`, the 2 s throttle timer starts closed as in the C++, `ServerOP_Consent` and
  `ServerOP_Consent_Response` through world), `OP_RezzAnswer`, `OP_RespawnWindow`; `client_process.cpp`
  `OPRezzAnswer` (marks the corpse rezzed, HP/mana/endurance, resurrection sickness through `land_spell`, the
  experience back with the C++'s `pending / 100 * base` integer math, `MovePC` to the corpse),
  `HandleRespawnFromHover`, `ClearHover`, `SendRespawnBinds` (the two default options, bind and resurrect) and the
  `RespawnFromHoverTimer` in `Process`.
- The rez hook for the spell code: `Server::cast_rezz(caster_id, corpse_entity_id, spell_id)` (`Corpse::CastRezz`) sends
  the offer through world as `ServerOP_RezzPlayer`; `corpse_by_name` finds the corpse entity of a name. The spell
  effect (`SE_Revive` etc.) is the spell worker's to call it from.
- Without a world link (tests) consent, the rez offer and the owner check are applied in this zone directly; the C++
  always goes through world.
- Not ported: PVP loot (`PlayerKillItem`), the graveyard (the zone has none), `SummonAllCharacterCorpses`, `#corpse`
  commands, the corpse depop packets to other zones (`ServerOP_DepopAll*` are dropped), `UpdateCharacterCorpseConsent`
  for buried corpses, Become-NPC corpses, `Zone:LevelBasedEXPMods`, `Character:UnmemSpellsOnDeath`, group/raid
  `MemberZoned` on death, duel handling (`KilledByTypes::Killed_DUEL` is stored but nothing sets it), EVENT_DEATH on
  players, the corpse light, `AddRespawnOption` scripting, `SPELL_DIVINE_REZ` heals only by id (2738), spell
  `effectdescnum` (a rez spell is recognised by having `SE_Revive` 81, the data has no description number), the
  `RezzPlayerAccept` and `SummonToCorpse` paths, corpse appearance beyond worn materials and tints.
- Kept C++ behavior: the exp loss uses the level after `SetEXP` for `DeathItemLossLevel`; `UpdateCharacterCorpse` writes
  only the row, not the items; the first consent inside 2 s of login is refused; a resurrection with the corpse's
  experience under 100 divides before multiplying.
- Tests: `player_corpse.rs` unit tests (the loss rules and numbers, the rez percentage math, consent matching, the rez
  timer), `itest_player_corpse.rs`: with `EQEMU_SERVER_DIR` (scratch `zz_<pid>_` tables, loopback) a fake client dies to
  an NPC (corpse row with exp, coin and every item including a bag's content, the inventory and coin gone, the exp loss
  saved), is sent to the bind point, zones back, sees the corpse under its old id, loots all of it back (coin, items,
  bag content in `inventory`), and the emptied corpse's rows are deleted; a stored corpse loads at boot and decays into a
  buried row; without a database: consent and drag (a stranger is refused, deny takes it back, no loot for the
  consented), the hover window (respawn window packet, rez offer and answer with the experience back, the timer
  running out).

### zone doors, world objects and ground spawns (`crates/zone/src/doors.rs`) - upstream 1d9cb5c, not live-tested
Ported: `Zone::LoadZoneDoors`, `LoadZoneObjects` (static objects also become doors, as upstream), `LoadGroundSpawns` (50 rows, `max_allowed`
objects each, random position inside the box, respawn timers), `EntityList::MakeDoorSpawnPacket` / `SendZoneObjects` at
`OP_ReqClientSpawn`, doors and objects take entity ids like upstream, `Doors::Process` (close timers, `OP_MoveDoor` for type 40 and trigger
doors), `Doors::HandleClick` (open and close, GM, guild doors, key item in the inventory or on the cursor, lock pick on the cursor, trigger
doors, teleport doors through `OP_RequestClientZoneChange` and the existing `OP_ZoneChange` code), `Handle_OP_ClickDoor`,
`Object::HandleClick` (ground spawn pickup to the cursor with the lore check, the click broadcast, the respawn timer, temporary objects and their
decay; tradeskill containers only as objects: `OP_ClickObjectAction` open and close, one user at a time, nothing is combined),
`Handle_OP_ClickObjectAction`, NPCs opening doors (`Mob::HandleDoorOpen`, `EntityList::OpenDoorsNear`).
Not ported: the key ring, lock pick skill-ups and the pick timer, LDoN doors and dynamic zone switches, quest events, player event logs, object
saving, door editing commands, the DROPPED_ITEM / POSSIBLE_HACK player events and EVENT_DROP_ITEM(_CLIENT), `#door`/`#object` dev tools, combining in containers.
Dropping an item on the ground: the RoF2 client sends `OP_GroundSpawn` (upstream registers `Handle_OP_CreateObject` for it) and `Client::DropItem(cursor)` pops the cursor item, runs `SendCursorBuffer` and `SaveCursor` (or clears the slot row), and `Object::Object(Client*, item)` makes a temporary object at the client's x/y/heading (z minus 0.625 of its size for RoF2, then FixZ on the map), named `<idfile>_ACTORDEF` (`IT63_ACTORDEF` without an idfile, the C++ suffix truncation kept), with the 5 minute decay timer; every client gets `OP_GroundSpawn`. A no-drop or attuned item (`CheckNoDrop`, unless `World:FVNoDropFlag` allows) is deleted from the inventory in memory only, as upstream does. Pickup is the existing temporary-object click. A dropped object holds no entity ids, so nothing is added to the removal scrub. Tests: `doors.rs` unit tests and the `itest_items` drop and pick-up rows. Live-tested: not yet.
Kept C++ behaviour: `FindBestZ` replaces a static object's z even when it finds nothing; a ground spawn is sent with object type 0.
Also fixed: the meditate and pick lock skill ids used by the vitals regen.
Pinned in `doors.rs` tests and by the eq-bot diff harness (doors and ground spawns identical to the vanilla C++ zone).

### zone opcodes a real client sends while playing (`crates/zone/src/live_opcodes.rs`, `upstream_opcodes.rs`) - upstream 1d9cb5c, unit-tested, not live-tested
What `Client::HandlePacket` does with each, ported: `OP_SetServerFilter` (`Client::ServerFilter`: the client's filter table; `MessageString` drops a hidden spell damage, melee crit
or spell crit message, the other `FilteredMessage*` calls are not made), `OP_TGB` (`OPTGB`, `Character:EnableTGB`), `OP_WearChange` (relayed to the other clients with the hero forge
model recomputed for the slot), `OP_PlayerStateAdd` / `Remove` (kept in the spawn's `PlayerState` and relayed), `OP_BoardBoat` / `OP_LeaveBoat` (the client's boat id; a client that
controls a boat is not otherwise handled), `OP_AutoAttack2` (nothing, as upstream),
`OP_MercenaryTimerRequest` (nothing without mercenaries), `OP_QueryUCSServerStatus` (`OP_SetChatServer` and `OP_SetChatServer2` with `server.ucs.host` / `port`, `server.world.shortname`
and the mail key, only while the UCS is up),
and, while connecting, `OP_SendTributes` / `OP_RequestGuildTributes` (the `tributes` and `tribute_levels` tables read once, one packet per tribute, the C++ byte order, and the guild
version's cut name and gaps kept; tribute itself is not ported). `OP_FloatListThing` goes to upstream's cheat manager, which is not ported: ignored.
`upstream_opcodes.rs` lists the opcodes upstream has a handler for in each state: an opcode in neither list (OP_CharInventory, OP_Unknown, the connecting-only
OP_WorldObjectsSent and OP_SendExpZonein once connected, ...) is dropped by upstream without a word and is now logged only in the `PacketClientServer` category. A wire opcode the
patch file does not name (the 4-byte `OP_Unknown` sent at zone-in) is logged once with its number, to be identified.

### zone mounts (`crates/zone/src/horse.rs`) - upstream 1d9cb5c, unit-tested, not live-tested
SE_SummonHorse (spell effect 113) on a client: the `horses` row named by the spell's `teleport_zone` becomes a one hit point NPC type ("Unclaimed_Mount", abilities `19,1^20,1^24,1`,
race, gender, texture, mount speed; built once per spell) that spawns at the rider as `<Name>`s_Mount00`; the client mounts it by itself. A rider already on a mount gets "You are already on a
mount" (189); `Client::SetHorseId` removes the old horse; the horse buff fading, or the client leaving the zone, removes the NPC; `BuffFadeBySitModifier` fades the rider's `disallow_sit`
buffs. `Character:NoSkillsOnHorse` stops foraging. Not ported: `Character:PreventMountsFromZoning` and the outdoor check when the mount buff is restored at zone-in,
`Character:DismountWater`, the horse as the rider's pet (it has no owner here), and the no-bind-wound rule.

### zone fishing and foraging (`crates/zone/src/fishing.rs`) - upstream 1d9cb5c, unit-tested, not live-tested
`Handle_OP_Fishing` (an 11 s reuse time; `CanFish`: a pole in the primary hand and bait in the possessions, with `Watermap:CheckForWaterWhenFishing` the rod and line water walk), the
8 s fishing timer of `Client::Process` and `GoFish`: the skill roll (`Int(0,175) < skill`, bait skill added outside the worn slots, halved above 100), the zone's `fishing` table by weight
(`zoneid` or 0, `skill_level`, content filtered; an NPC that rises with `npc_chance`, only where the zone allows combat), the junk list when the table gives nothing
(`Character:UseNoJunkFishing` makes it a fresh fish), the bait used, "You caught ...", the lore check, the item on the cursor and the Fish task activity; a miss can lose the bait,
spill a beer or catch nothing; the pole breaks one time in 50; the Fishing skill-up. `Handle_OP_Forage` (a 50 s reuse time, `Character:NoSkillsOnHorse`) and `ForageItem`: `Int(0,199) <
skill`, `Zone:ForageChance` for the `forage` table (by weight, `level` <= skill) else the eight common foods (`Character:UseForageCommonFood`), the string by item type, the
Forage task activity, the Forage skill-up. Not ported: the player and quest events (EVENT_FISH_*, EVENT_FORAGE_*), `CheckItemDiscoverability`, new tradeskill titles, the second forage of
`ForageAdditionalItems` (bonuses are not computed) and the water gravity of a fished-up NPC.

### zone global loot (`crates/zone/src/loot.rs`) - upstream 1d9cb5c, unit-tested
`ZoneDatabase::LoadGlobalLoot` reads the enabled `global_loot` rows of the zone at boot (content filtered; the `zone` column is a `|` list of zone ids), `GlobalLootEntry::PassesRules`
checks an NPC (minimum and maximum level, race / class / body type lists with any-of, rare, raid and hot zone as must-be or must-not-be), and `NPC::CheckGlobalLootTables` adds every
passing table with `AddLootTable(table, is_global = true)` (no cash rolled, the coin stays) right after the NPC's own table at spawn, unless the type has `skip_global_loot`. The three
spawn paths (spawn2, quest spawns, `#spawn`) share it. Not ported: `#npcloot`-style display (`ShowZoneGlobalLoot`, `ShowNPCGlobalLoot`) and the trap spawns that call it.

### zone guildmaster training (`crates/zone/src/gm_training.rs`) - upstream 1d9cb5c, unit-tested, not live-tested
`Handle_OP_GMTraining` + `Client::OPGMTraining`: for a trainer NPC (class 20..=35) of the client's class (`Character:AllowCrossClassTrainers`) within `USE_NPC_RANGE2`, the
server returns the 448 byte `GMTrainee_Struct` with, for every skill, the cap at `Character:MaxLevel` after the specialization rules (non gnomes get 0 for tinkering), the
upstream ending bytes, and the trainer's welcome speech (strings 1204-1207). `OP_GMTrainSkill` + `OPGMTrainSkill`: needs a training point; a language costs
`(skill - 10)^3 / 100` copper and goes up by one (saved to `character_languages`); a skill must be one the class can have at `MaxLevel` and have a cap at the current
level, a new one starts at the train level, `Skills:MaxTrainTradeskills` / `MaxTrainResearch` / `MaxTrainSpecializations` and the cap stop the training with "more skilled
than I" (12931) from the trainer, the specialization rule (one primary specialization over 50, the others held at 50) applies, the cost is the same cube formula, `OP_SkillUpdate`
and the SoF+ `OP_GMTrainSkillConfirm` go out and a point is spent. `OP_GMEndTraining` always answers `OP_GMEndTrainingResponse`, then the goodbye speech (1208-1211).
Kept C++ behaviour: `SkillCaps::GetSkillTrainLevel` finds the cap row of the maximum level and returns 1 (its loop never changes the key), so a new skill starts at 1.
Not ported: the item, spell and AA bonuses to a cap (`RaiseSkillCap`, `GrantForage`) and a second specialization (`SecondaryForte`), the pre-RoF2 berserker piercing swap.

### zone item use (`crates/zone/src/item_use.rs`) - upstream 1d9cb5c, unit-tested, not live-tested
`Handle_OP_ItemVerifyRequest` (the RoF2 right-click): `OP_ItemVerifyReply` {slot, 0, target} goes out first, as upstream does, so the client never
waits; then the checks (a missing item prints the red error and deletes the slot, an invalid or detrimental-out-of-combat spell, stun or a cast under
way re-enable the spell bar with `OP_ManaChange`, the slot must be equipment, general or a bag), an augment's click effect replacing the item's, the
out-of-charges (182) and level (136) messages, and the cast of the click effect. The click casts as `#castspell` does (the cast time, no mana); a charge
is used when it lands (`GetItemSlotToConsumeCharge`: not for MaxCharges -1 or an augment). `Handle_OP_Consume` + `Client::Consume`: food and drink add
`CastTime_ * 100` (half when force fed) to hunger or thirst, delete one item, tell nearby clients (strings 1091, 1093) and send `OP_Stamina`; the
"already full" answer is the same packet. The alcohol part of `Handle_OP_DeleteItem` is ported (the drinking message, the Alcohol Tolerance skill-up,
intoxication + `(270 - skill) * 0.111111108 + 10`, clamped 0..200). `Handle_OP_ConfirmDelete` does nothing, as upstream. `Handle_OP_ReadBook` +
`Client::ReadBook` (`books` row by name, the book type and `can_scribe` from `tradeskill_recipe.learned_by_item_id` for items in the possessions
and bags, `GarbleMessage` for a language the character does not know fully) then `OP_FinishWindow`.
Item clicks keep the item's (or its augment's) recast timer (`pTimerItemStart` + recast type, `-item id` for unlinked items; `character_item_recast`; `OP_ItemRecastDelay`), cast the item's `CastTime` (instant when 0) and break invisibility. Review fixes: `OP_Consume` checks the slot and that the item is food/drink, a no-drop item dropped on the ground is removed from the client and database, a lore duplicate is left on the ground, object clicks need a live, non-zoning client within 3D reach, GM training needs the money.
Not ported: bard item clicks that replace a song, spell scrolls and tomes read by
a click (`MemorizeSpellFromItem`, `TrainDiscipline`), charm (scaling) items, the pet target of a click, the EVENT_ITEM_CLICK, EVENT_ITEM_CLICK_CAST and
EVENT_READ_ITEM quest events, the cheat manager, hunger and thirst ticking down, and the player event logs.

### zone GM commands (`crates/zone`: gmcmd.rs, gmcmd_cmds.rs, gmcmd_table.rs) - upstream 1d9cb5c, integration-tested with eq-bot
The `#` command dispatcher of `zone/command.cpp`: `Seperator` (quotes, 10 arguments of 100 bytes), the full `command_add` list with its
default status levels (generated into `gmcmd_table.rs`), `command_init` (the `command_settings` status levels and aliases, the
`command_subsettings` aliases such as `#level` -> `#set level`, new commands inserted and orphans deleted in `command_settings` like
upstream), `command_realdispatch` (refusal text for a status below the command or the sub command, `#help`, GM status 150+ commands logged),
`Client::SendGMCommand`, and the `#set`, `#show` and `#find` parents with their alias rewrite. Commands run from the say channel and, with
`Chat:AlwaysCaptureCommandText`, from every channel. Ported commands: `#zone`, `#goto` (position, target, player in this zone),
`#summon` (target, player in this zone), `#kill`, `#damage`, `#depop`, `#depopzone`, `#repop`, `#summonitem` and `#giveitem` (item ids and
item links), `#npctypespawn`, `#spawn`, `#reload rules|quests` (also `#rq`), `#help`; `#set` level, gm, invulnerable, hide_me, hp, hp_full,
mana_full, endurance_full, skill, exp, aa_exp (aa), time, weather; `#find` item, npctype, zone; `#show` stats, npc_stats, who.
More commands (`crates/zone/src/gmcmd_more.rs`, each with the upstream usage and answers): under `#set` gm_speed, flymode, aa_points, skill_all, skill_all_max, mana, endurance, language,
last_name and anon (the character-id form); under `#show` aa_points, distance, hatelist, inventory (the equip, gen, cursor, poss, bank, shbank, allbank, trade and all scopes; limbo,
tribute and world are not ported), buffs and skills (popup windows through `OP_OnLevelMessage`); under `#find` skill, language, spell and body_type; and `#givemoney`, `#takeplatinum`,
`#removeitem`, `#countitem`, `#emptyinventory`, `#save` (a client), `#nukebuffs`, `#npcsay`, `#npcshout`, `#npcemote`, `#stun`, `#attack`, `#killallnpcs`, `#loc` (the location and the best Z;
no LoS benchmark or water region line), `#scribespell`, `#unscribespell`, `#unmemspells`, `#hp`, `#mystats`, `#myskills` and `#movechar`. `#set gm_speed` and `flymode` write the account
row, `#set last_name` and `anon` the character row. Differences: `#killallnpcs` uses the port's `attack_allowed` (no PvP, so players' pets are spared) and the melee damage path with the Dragon Punch skill; `#movechar` refuses a character that is in this zone (upstream writes the row, and the next save overwrites it); `#givemoney` and `#takeplatinum` take each argument as a u32 like `ToUnsignedInt`; `#save` has no player corpse form.
Not ported (the command says so): every other command and sub command, `#goto`/`#summon` of a player in another zone and
`#show zone_status` (they go through the world server), `#worldshutdown` (the Rust world has no shutdown order), `#reload` of anything but
rules and quests (the C++ asks the world server, here this zone reloads at once), `#set time` goes to this zone only (the C++ sets the world
time), the faction argument of `#npctypespawn`, the gender autoselect of `#spawn`, leadership AA, saylinks in answers (plain text),
`EVENT_COMMAND` and `EVENT_GM_COMMAND` quest events and the GM command player event log, `MovePC` details (pets following, dragged corpses,
traders, zone sharding, instance routing), the hide-me respawn packet when un-hiding. `#kill` uses the spell damage path (no killer).
Fixed on the way: `STATIC_COMMAND_SUBSETTINGS` (`eq-db-repos`) now equals the 128 rows of upstream's `command_subsettings_repository.h`
(34 were missing, e.g. `#gm`, `#hideme`, `#invul`, and several aliases differed, e.g. `#heal`).
Tested: unit tests (parser, status refusal, help, alias without a settings row) and the eq-bot full flow with a player account (refused:
`#kill`, `#summonitem`, `#repop`, `#level`; `#help` and unknown commands answer) and a GM account (status 255: about 25 commands).

### Lua quest API, second slice (`crates/eq-quest-lua`: api.rs, `crates/zone`: quest_api.rs, trade.rs) - upstream 1d9cb5c, unit- and integration-tested with original scripts
Chosen by counting calls in a large set of existing quest scripts (counts only, nothing copied). **Events** now bound with
their upstream argument tables: trade (`e.trade.item1..4`, `platinum/gold/silver/copper`, `self`, `other`), attack, combat (`e.joined`), aggro, slay,
npc_slay, waypoint_arrive/depart (`e.wp`), signal, hp (`hp_event`/`inc_hp_event`), enter/exit, click_door (`e.door:GetDoorID()`), loot (`e.item`,
`e.corpse`), zone, level_up, killed_merit, cast_on (`spell`, `caster_id`, `caster_level`, `target_id`), task_* (names and ids only); every id equals
`QuestEventID`. **Raised by the zone**: trade (new minimal NPC give window), combat and aggro (the NPC's first hate: joined only; leaving combat is not
raised), slay (an NPC killed a player), signal (`eq.signal`, `NPC:SignalNPC`), hp (`eq.set_next_hp_event`, checked after damage like
`Mob::SendHPUpdate`), waypoint_arrive (when an NPC reaches a grid point; it also fires for the first point after a spawn), click_door, level_up
(kill experience). Bound but not raised yet: attack, npc_slay, waypoint_depart, enter/exit (proximities), loot, zone, killed_merit, cast_on, task_*.
**Methods** (`Ent` userdata, snapshot reads, queued writes): GetX/Y/Z/Heading, GetCleanName, ID, GetMaxHP, GetHPRatio, GetRace/Class/Gender/BodyType/
Size, GetTarget, GetOwner, GetHateTop/GetHateRandom (rotates with the clock, no RNG), CountHateList, WipeHateList, AddToHateList, CalculateDistance,
IsClient/IsNPC/IsCorpse/IsPet/IsEngaged, CastToClient/NPC/Mob, GetGrid, GetSpawnPoint*, Depop, SetHP, SetLevel, GMMove/MoveTo (teleports), SignalNPC;
CastSpell and Faction are logged, not applied; Client: HasItem, GetGM, CharacterID, AccountID, MovePC, GiveCash, QuestReward (numbers or
table); Ding and GotoBind do nothing. **`eq.*`**: spawn2 and unique_spawn (npc type, place and grid, walked when non-zero / positive for unique_spawn; `guard` is unused upstream too. The NPC is made after the event under an entity id reserved when the script calls (`EntityList::reserve_spawn`, which `get_free_id` skips), so the script gets that NPC back and what it tells it applies once it exists; unique_spawn hands back the NPC of the type that is there or already promised. Deviations: reads on the new NPC before the event ends see an empty mob, and an unknown npc type still hands the script an id (upstream: nil); the zone-suspend skip is not ported),
depop, depop_all, depop_with_timer, signal (`QuestManager::signalwith`: a signal timer, the wait in ms or none,
checked each `QuestManager::Process` pass, which then signals every NPC of the type as `EntityList::SignalMobsByNPCID`; deviation, as for
`NPC:SignalNPC` here: the event runs at once instead of through the NPC's `signal_q`, one per `NPC::Process`), ChooseRandom (clock based), get_entity_list (GetNPCByID, GetMob(id | name) and GetMobID as
`EntityList::GetMob`: NPCs and clients, then corpses, names case-blind; GetMobByNpcTypeID,
IsMobSpawnedByNpcTypeID, GetNPCByNPCTypeID, GetClientByID/Name, GetNPCList, GetClientList, GetRandomClient), say_link and silent_say_link
(`Saylink::Create` / `Silent`: the phrase's `saylink` row, inserted when missing, and the RoF2 link with item 0xFFFFF and the row id in
augment 1, or 2 when silent; an empty link name is the phrase. Shortcut: no `g_cached_saylinks` cache, every call reads the table; with no zone
to ask, as in unit tests, the script gets the link name), set_global/delete_global/get_qglobals and target_global (`quest_globals`: ids from the running quest's owner npc type, initiating client's character or minus the npc type, and zone, widened by the option bits; `QGVarDuration` expiry; get_qglobals merges the npc's, the character's and the zone's rows, later winning a name, as `QGlobalCache::GetQGlobals`. Shortcut: every call reads or writes the table, upstream's per-mob/zone caches and the ServerOP_QGlobalUpdate/Delete broadcasts they need are not ported, so a change made in another zone is seen at once where upstream could serve a stale cache), zone_emote and world_emote (this zone),
set_next_hp_event, set_next_inc_hp_event, get_zone_short_name/id/instance_id/instance_version/long_name, get_rule, debug, seconds, commify, split,
stop_all_timers, has_timer, attack, move_to (teleport), is_npc_spawned. `ItemInst`: GetID, GetCharges, GetName, IsStackable, GetItem, GetAugment (`ItemInstance::GetAugment`: the socket's item for a common item, else null), `valid`, `null`.
**Client:HasSkill** (`Client::HasSkill`: a skill value above 0 and `CanHaveSkill`, a cap above 0 for the class at `Character:MaxLevel`;
the pre-RoF2 berserker piercing swap does not apply to RoF2 clients). **EVENT_TICK, Corpse:Delete** (eq-quest-lua lib.rs / api.rs, zone spell_effects.rs / quest.rs / npc.rs): every NPC has the 6 s `tic_timer` of NPC::Process; when it fires and `HasQuestSub(npc_type, EVENT_TICK)` (asked once per NPC type per quest engine, so a reload asks again) the NPC gets `event_tick` (id 80, no extra fields). `Corpse:Delete()` is `Corpse::Delete`: a player corpse's rows go and the corpse depops on its next Process, an NPC corpse just depops. **Corpses for scripts** (eq-quest-lua api.rs / host.rs, zone quest_api.rs): the event snapshot carries the zone's corpses (name, position, player or NPC, the owner's character id); `EntityList:GetCorpseList` (corpse_list), `GetCorpseByID(id)` (corpse_list only, a null corpse otherwise), `GetMobList` (mob_list: NPCs and clients, ordered by entity id here, unordered upstream), `Entity:IsPlayerCorpse` / `IsNPCCorpse`. **eq.handin** (eq-quest-lua handin.rs / api.rs): `QuestManager::handin(required)` is the running NPC's `CheckHandin(initiator, {}, required, {})` on the bucket FinishTrade started before EVENT_TRADE (so a second call cannot take the same item again; outside a trade nothing was handed in and it is false); false without an owner NPC or an initiator; a non-table argument is false here (upstream's luabind iteration of it is undefined). **Buried player corpses** (eq-quest-lua api.rs, zone data_bucket.rs / player_corpse.rs): `eq.get_player_corpse_count(char_id)` / `get_player_buried_corpse_count(char_id)` count the rows (0 for char id 0); `eq.bury_player_corpse(char_id)` is `QuestManager::buryplayercorpse`: GetFirstCorpseID (the oldest unburied by time of death) and BuryCharacterCorpse on the quest thread, true when there was one, then after the event the corpse in this zone is saved and depopped, or, when it is elsewhere and the character's client is here, ServerOP_DepopPlayerCorpse goes to world (upstream dereferences a null client when the character is not in the zone either; nothing is sent then here; this zone ignores that packet from world, as it did before); `eq.summon_buried_player_corpse(char_id, x, y, z, h)` is `SummonBuriedCharacterCorpses`: the oldest buried row is loaded at the position with a fresh `Character:CorpseDecayTime` decay, sent as OP_NewSpawn and unburied into this zone (returns nothing, as the Lua wrapper drops the result). The summon is covered by the engine test only (no database-backed test). **LDoN and raid lookups** (eq-quest-lua api.rs, zone quest.rs / quest_api.rs): `Client:GetLDoNWins` / `GetLDoNLosses` (the five themes summed as uint32, read back as int), `GetLDoNWinsTheme` / `GetLDoNLossesTheme` / `GetLDoNPointsTheme(theme)` (0 outside GUK..TAK) read the live profile on the zone thread; `Client:UpdateLDoNPoints(theme, points)` and `eq.add_ldon_points(theme, points)` run the ported `Client::UpdateLDoNPoints`, `eq.add_ldon_win` / `add_ldon_loss` / `remove_ldon_win` / `remove_ldon_loss(theme)` the ported `UpdateLDoNWinLoss`, the eq.* forms on the initiator only, all after the event (a read later in the same event sees the old values); `EntityList:GetRaidByClient(client)` is the client's raid or a null raid. **Mob:CheckLoS / CheckLoSToLoc** (eq-quest-lua api.rs, zone quest_prox.rs): `Mob::CheckLosFN` on the zone thread, the watcher's eyes at z + size/2 * 0.9 and the target's at z + size/2 * 0.5 (a size of 0 counts as 6), `CheckLoSToLoc(x, y, z[, mob_size = 6])`; false without a zone map (LOS_DEFAULT_CAN_SEE is not defined upstream) or with a null/missing mob; `SetLastLosState` is not ported. `RandomRoam` and `get_inventory_slot_id` are not upstream Lua. **eq.popup, NPC:ClearItemList** (eq-quest-lua api.rs, zone quest_api.rs / gmcmd_more.rs): `eq.popup(title, text[, popup_id[, buttons[, duration]]])` is `QuestManager::popup` → `Client::SendPopupToClient` to the initiator only (no initiator, or one that is not a client: nothing), "Yes"/"No" buttons, NegativeID 0, a duration in seconds turned to ms (uint32, wrapping as the C++) or 0xFFFFFFFF for none, a title over 127 or text over 4095 bytes dropped; `NPC:ClearItemList` is the upstream Lua name of `ClearLootItems`. `IsDoorOpen` is not an upstream Lua call. **Client:SetSkill / AddMoneyToPP / TakeMoneyFromPP, Mob:FaceTarget** (eq-quest-lua api.rs, zone quest_api.rs / quest_mob_ops.rs / quest.rs): `SetSkill(skill, value)` is `Client::SetSkill` (value cast to uint16, a skill above HIGHEST_SKILL = 77 dropped; a negative id, which indexes before the skill array in the C++, is dropped too); `AddMoneyToPP(c, s, g, p[, update_client = false])` adds each denomination only while it grows and stays positive (as the C++), with OP_MoneyUpdate only when asked; `TakeMoneyFromPP(copper[, update_client = false])` answers from the live purse on the zone thread, less any take this event already queued, and the take (the C++ breakdown, then SaveCurrency) runs after the event, so an `AddMoneyToPP` earlier in the same event is not yet counted; `FaceTarget([mob])` turns an NPC (not a boat) toward the mob or its target by RotateTo, running when engaged or running, else walking; a client turning itself is not ported. RecalcWeight is not ported. **Client inventory, faction and corpses** (eq-quest-lua api.rs, zone quest.rs / faction.rs / data_bucket.rs): `Inventory:GetItem(slot[, bag])` reads the
live inventory on the zone thread (`CalcSlotId(slot, bag)` for the bag form) with the item's augments; `Client:GetFactionLevel(char_id, npc_id, race,
class, deity, faction, npc)` is `Client::GetFactionLevel` with the script's char id, race, class and deity (as upstream; `npc_id` unused there too), the
client's faction values and the NPC (may be nil; a pet of a client cons amiably to the character id given); `Client:HasItemOnCorpse(item_id)` is
`Client::HasItemOnCorpse`'s query (the character's corpses, the item or any of `aug_1..aug_6`). Deviation: none of these answer outside an event
(GetItem null, GetFactionLevel indifferent). Not ported: `Client:SummonFixedItem` (not in upstream C++, Perl or Lua: a Bfoothold server-fork
extension whose semantics are unknown here; belongs in `ZoneHooks::lua_extension` once that fork's source is available).
**NPC give window** (trade.rs): OP_TradeRequest to an NPC (not fighting, body type not 11) is acked; items put in trade slots 3000-3003 and same-type coin from
the inventory (OP_MoveCoin) wait; OP_TradeAcceptClick pops them, sends OP_FinishTrade and raises EVENT_TRADE; OP_CancelTrade returns items and coin.
`e.trade` has item1-item4 by trade slot (an empty slot is a null `ItemInst`, `.valid` false) and the filled ones again as item5+, as upstream.
**Hand-ins** (eq-quest-lua handin.rs, zone trade.rs; upstream npc.cpp CheckHandin / ReturnHandinItems, trading.cpp FinishTrade): the NPC's hand-in bucket
starts with the trade, `NPC:CheckHandin(client, handin, required, items)` takes what a quest requires (items by id and count, stacks by charges; coin must
match exactly), `NPC:ReturnHandinItems(client)` gives back the rest onto the cursor and the coin into the purse with "I have no need for this <name>, you
can have it back.", and FinishTrade returns whatever no script returned when `Items:AlwaysReturnHandins` is on (default; also for an NPC with no
EVENT_TRADE and with no quest engine). An item summoned (`SummonItem`) or coin given (`GiveCash`, `QuestReward`) during the event counts as returned by
the script, as upstream, and suppresses that half of the return. The popped item instances wait in `Server::handin_items` until the flush.
Deviations: a required item id is not checked against the item table (upstream drops unknown ids; here the hand-in fails); items QuestReward gives are not
recorded as returned (upstream only records SummonItem's fallback); the external-return record is taken when the script calls, not when the item lands.
Kept C++ bugs: a hand-in whose items match but whose coin does not keeps the item counts used (later checks see them as taken); ReturnHandinItems
called twice gives the coin back twice. Not ported: `eq.handin`/`quest::handin` and multiquest items, guildmaster discipline tomes, the NPC_HANDIN player
event, player to player trades, pets taking items, task hand-ins, coin conversion between types.
**Not bound** (top of the usage list): data buckets (`GetBucket/SetBucket/get_data/set_data`, 600+ call sites: they need the database from a synchronous
script call), proximities (`set_proximity`), task calls, `ModifyNPCStat`, `SetSpecialAbility`, `ModSkillDmgTaken`, `CastedSpellFinished`, `FindDoor`,
`MovePCInstance`, timer pause/resume, `eq.get_zone`, `get_initiator`, `get_owner`, `spawn_condition`, Perl.
(Bound since: `eq.spawn_condition`, `eq.get_spawn_condition` (the saved `spawn_condition_values` value, else the condition's default, else 0, read from the database for the zone itself too) and `eq.toggle_spawn_event` (`SpawnConditionManager::ToggleEvent`: an event of this zone changes in memory and is saved, another zone's through its row and ServerOP_SpawnEvent).)
Coverage of the converted quests' most used names (bound by name / share of call sites): events top 20 17/20 (99%), top 40 26/40 (98%); `eq.*` top 20 18/20
(97%), top 40 25/40 (92%); methods top 20 17/20 (94%), top 40 32/40 (92%). Lua string helpers like `findi` are excluded: scripts define them.

### Lua spell scripts (`crates/eq-quest-lua`: lib.rs, api.rs, bindings.rs; `crates/zone`: quest.rs, spell_effects.rs, buffs.rs) - upstream 1d9cb5c, unit-tested, not live-tested
- **Discovery** (`GetQIBySpellQuest`, per quest dir, exact order): `<zone>/v<ver>/spells/<id>`, `<zone>/spells/<id>`, `global/spells/<id>`, `<zone>/spells/default`, `global/spells/default`. Loaded on first use as package `spell_<id>`; a spell with no script is cached as failed until the quests reload (`_spell_quest_status`).
- **`SpellHasQuestSub`**: an encounter registration for `spell_<id>` or `spell_-1` with the raw event id (kept: `HasEncounterSub` does not convert the event, so a registration of `Event.spell_effect` does not count for the NPC event), else the script has the Lua function. **`EventSpell`**: the encounter-registered handlers (`spell_<id>`, then `spell_-1`), then the script; the script's non-zero return wins. `eq.register_spell_event` / `unregister_spell_event` (both overloads) are bound.
- **Events**: EVENT_SPELL_EFFECT_CLIENT / _NPC (`event_spell_effect`) in `Mob::SpellEffect` (the zone's `land_spell_with`, after the buff is added and the action packet sent, before the spell's effects); a non-zero return recalculates the bonuses and skips the effects, as upstream. EVENT_SPELL_EFFECT_BUFF_TIC_CLIENT / _NPC (`event_spell_buff_tic`) in `Mob::DoBuffTic` (`process_spell_ticks`): a non-zero return skips that tic's effects, the buff still counts down. EVENT_SPELL_FADE (`event_spell_fade`) in `Mob::BuffFadeBySlot` (`fade_spell_buff`) after the client's fade packet; a non-zero return ends the fade there, so the buff stays in its slot (kept from the C++). The `Event` table names only the client ids (`spell_effect`, `spell_buff_tic`, `spell_fade`), the NPC ids run the same Lua function (`ConvertLuaEvent`).
- **Event table** (`handle_spell_event`): `self` (the spell), `target` (the client or NPC; a null mob when neither), `spell_id`, `caster_id` (0 when the caster is gone), `tics_remaining` (0 for a non-buff), `caster_level`, `buff_slot` (-2 for a non-buff), `spell`. A client target is the running quest's owner and initiator. Upstream sets no `e.caster`; neither does the port.
- **Live zone reads**: a script call that must read the live zone now asks the zone thread while it waits for the event (`ThreadHost::ask`, answered in `Quests::call_on`) instead of reading the snapshot: `Client:GetInventory():HasItem(item[, quantity[, where]])` (InventoryProfile::HasItem), `GetBindX/Y/Z/Heading/ZoneID([index])`, `eq.get_zone_safe_x/y/z/heading(zone[, version])`, `eq.get_zone_id_by_name`, `eq.get_zone_long_name_by_id` ("UNKNOWN" for an unknown zone, `ZoneLongName(id, true)`).
- **Also bound for the spell scripts in use**: `Client:Popup(title, text[, popup_id[, negative_id[, buttons[, duration[, button0, button1[, sound]]]]]])` (SendFullPopup; the 5-argument form is popup id, negative id and the button type, as upstream, so a script passing a duration fifth gets it as the button type), `Client:SendMarqueeMessage` / `Marquee` (both forms; the short one is priority 510, fade in 0, fade out 3000, duration 3000), the `valid` / `null` properties of Mob/Client/NPC objects, groups and inventories, and `Client:GetGroup()` of an ungrouped client returns a null group (it returned nil before, so `group.valid` raised an error).
- **Not ported**: EVENT_SPELL_EFFECT_TRANSLOCATE_COMPLETE (`Handle_OP_Translocate`), the bot events, `EVENT_SPELL_BLOCKED`, item scripts. Each landing of a spell, buff tic and fade asks the script thread whether the spell has a handler (one channel round trip; the snapshot is only built when it has one).
- **Fixed vs C++**: `GetBindX(index)` and friends with an index past the 5 binds answer 0 (upstream reads past `m_pp.binds`).
- **Tests**: `eq-quest-lua` `spell_scripts_discovery_fields_returns_and_encounters` (zone over global, `default.lua`, every field, NPC/client conversion, return values, an encounter's `register_spell_event` for spell -1) and `inventory_binds_popup_marquee_zone_store_and_null_group`; `rust-zone` `a_global_spell_script_runs_on_landing_and_moves_the_client` (a spell landing on a client runs `global/spells/<id>.lua`, which reads the inventory and the zone store through the zone thread, sends `MovePC` and skips the heal by returning 1; a fade stopped by its script keeps the buff).

### Lua constant tables, `DoAnim`, `create_ground_object` (`crates/eq-quest-lua`: constants.rs, api.rs; `crates/zone`: quest_api.rs)
The constant tables of `lua_general.cpp` exist as globals, generated from the upstream headers (1d9cb5c): `MT` (message types), `Class`, `Faction`, `Slot`,
`Appearance`, `Material`, `ClientVersion`, `Skill`, `BT` (body types), `Filter`, `Zone` and `Language` (the C++ `enum_("constants")` blocks; the slot values are the
emu inventory layout). `Mob:DoAnim(anim[, speed[, ackreq[, filter]]])` and `eq.do_anim` send `OP_Animation` to the clients near the mob (speed 0 is 10, the
100 ms animation throttle of `Mob::DoAnim` applies; the ack request and the filter are ignored). `eq.create_ground_object(item, x, y, z, heading[, decay_ms])` makes a
temporary object with the item (its max charges, decay 5 minutes by default, none for 0, FixZ on the map) and sends it to every client; it returns 0 instead of the
entity id (the zone makes the object after the script returns). Not ported: `eq.create_ground_object_from_model`, `eq.create_door`.

### zone pets (`crates/zone`: pets.rs; tests pets.rs unit tests, itest_pets.rs) - upstream 1d9cb5c, fake-client tested, not live-tested
Client-owned pets ported from `zone/pets.cpp`, the SummonPet / Familiar / SummonBSTPet part of `zone/spell_effects.cpp`, `Handle_OP_PetCommands` and the pet rows of `Client::Save` / `Handle_Connect_OP_ZoneEntry`, and the pet branches of `mob_ai.cpp` and `attack.cpp`. A pet is an `Npc` with `Npc::pet` set (the owner link, order and command flags); `Server::pet_of(owner)` is `Mob::GetPet()`.
- Ported: `MakePoweredPet` (pets-table lookup `GetPoweredPetEntry`, the NPC type copy, petpower -1 stat scaling with `Pets:PetPowerLevelCap`, the six naming modes and `GetRandPetName`, a vanity name from `character_pet_name`, Beastlord pet appearance from `pets_beastlord_data`, monster-summoning appearance, the base pet items from nested `pets_equipmentset`s, owner +2/+2 spawn position, a `PetType::TargetLock` pet locked to the owner's target or unsummoned, the immediate spawn packet); SE_SummonPet / SE_SummonBSTPet / SE_Familiar (one pet only: `ONLY_ONE_PET`; the UF-and-later pet button reset; `SpellData::teleport_zone` added); every `OP_PetCommands` command as a state machine in `PetState::command` (attack, qattack with the `Aggro:PetAttackRange` / `Pets:AttackCommandRange` checks, back off, health report, get lost, guard, follow, taunt on/off/toggle, guard me, sit / sit down / stand up with the previous-order rule, stop, hold, greater hold, spell hold, focus, feign, regroup, leader, the familiar and target-lock and animation-pet restrictions) with the owner's `OP_PetCommandState` buttons and the eqstr replies; `OP_PetBuffWindow` (on summon, restore, `/pet health` and zone-in); the pet AI (follows the owner: walk at 20+ units, run at 35+; guard order returns to the guard spot; sit and feign appearances; stopped / regrouping pets do not fight); a pet fights NPCs: NPC-vs-NPC melee (`single_swing` / `npc_melee_tick` / hate lists now take NPC ids), the target hates the pet's owner too (`AddToHateList` "if other is a pet"), a pet never aggros on clients by itself, a hit on the owner sends an idle pet into battle (`Mob::Damage`, not for held / ghold / stopped pets, with `PET_ATTACKING`), `Aggro:InitialAggroBonus` on first hate; pet kills and damage credit the owning client (`GetUltimateOwner`: XP, group XP split, corpse loot rights); a dead pet leaves no corpse and awards nothing; a pet depops when its owner dies, camps or leaves the zone (a charmed one is an NPC again: see "Charmed pets" below); pet persistence: `Client::Save` writes the current pet (`character_pet_info` pet 0: name, power, spell, HP, size, taunting; `character_pet_buffs`; `character_pet_inventory`), zone-in restores it (`NPC:PetZoneWithOwner`: `MakePoweredPet` from the saved row, `SetPetState` buffs without duplicates / charm / rune / illusion / negate and equipment honouring `Pets:CanTakeNoDrop`, saved HP, taunting).
- Differences kept on purpose: only the Current pet row (`pet = 0`) is written and read; suspended-minion rows (`pet = 1`) are left untouched instead of being rewritten from memory. `/pet` commands that need an AA (hold, ghold, spell hold, focus, feign, regroup, and any command for an animation pet) never apply, because AA bonus totals (`aabonuses.PetCommands`) are not computed. A pet's NPC `Mana` is not tracked (saved as 0). The saved taunting flag is applied on every zone-in (the C++ skips it when `ingame` was already set). `IsAttackAllowed` is simplified to: a living, targetable NPC that is not the owner or one of the owner's pets (no PVP pets). A client pet never rolls `TryCriticalHit` (its `TryPetCriticalHit` is not ported).
- Not ported: NPC / bot / merc owners, swarm and temp pets, suspended minions (`/pet suspend`, `m_suspendedminion`), `focusPetPower` pet power from foci (power -1 reads as 0), Elemental Durability / `PetMaxHP` and the other pet AA bonuses (`PetFlurry`, `PC_Pet_Rampage`, `PetCommands`, `FeignedMinionChance`), pet spell casting (`AI_IdleCastCheck` for pets, `nocast` has no effect), pet assist caps and rampage / flurry specials, `OP_PetHoTT`, the XTarget "my pet" slot, `Pets:PetsRequireLoS` uses the melee LoS (no `DoLosChecks`), pet regen / hp ticks, pet-on-owner-buffs (`SendPetBuffsToClient` only shows buffs the NPC already has: nothing in this port casts buffs on a pet), `Pet::CheckSpellLevelRestriction`, vanity-name rename commands and `Pets:AlwaysAllowPetRename`.
- Tests: `PetState::command` state machine (sit toggling and previous-order memory, guard / follow, taunt toggle and button, back off, stop / regroup / hold / ghold / spellhold / focus / feign with and without the AA, familiar / target-lock / animation / feared restrictions, attack wake-up), naming (all six modes, truncation lengths, random-name exclusions), stat scaling; `itest_pets.rs` fake RoF2 client against scratch `zz_<pid>_` copies of the pet tables: casts a pet spell (pet spawns as `<owner>`s_pet` next to the owner, button reset, buff window), `/pet leader` names the owner, `/pet taunt` button, `/pet attack` makes the pet damage an NPC, back off, camp saves `character_pet_info`, zone-in restores the pet, `/pet get lost` depops it and the next save clears the row; a second test has the pet kill a level 5 NPC and checks the death packet source, the owner's `OP_ExpUpdate` and the corpse.

### Zone spells, slice 2: NPC spellcasting (`crates/zone`: npc_spells.rs) - upstream 1d9cb5c, unit-tested
NPCs with an `npc_spells_id` load their list (npc_spells, one parent list deep, npc_spells_entries filtered by level and content, the
resist adjustment defaulting to the spell's `resist_difficulty`, priority-0 fix-up, sorted by priority) when they spawn
(`AI_AddNPCSpells`, with the `Spells:AI_*` rule defaults for the casting variables). Each loop pass the AI runs `AI_EngagedCastCheck` /
`AI_PursueCastCheck` / `AI_IdleCastCheck` on its autocast timer: `AICastSpell` with upstream's chances and gates per spell type (heal, root,
buff, in-combat buff, escape, slow/debuff, nuke, dispel, mez, charm, pet, lifetap, snare, DoT; the `min_hp`/`max_hp` window, the 0-2 s random
delay, `recast_delay` and the spell's own recast, "don't heal/buff/dot/root/snare me before" gates, `CanBuffStack` as a dry run of the buff
comparison, line of sight for detrimental casts). A cast sends `OP_BeginCast`, takes the cast time and lands through `land_spell` with the
list entry's resist adjustment (`ResistSpell` of eq-formulas); a stun or a target that left cancels it. `QueueCloseClients` now takes an NPC
sender. Not ported: NPC mana (never runs out), `AICheckCloseBeneficialSpells` (NPCs help only themselves), cure/resurrect types, spell-list
procs, `npc_spells_effects`, interrupts of an NPC cast other than a stun, and the "pursue" test is a 35 unit distance rather than combat range.

### Zone spells, slice 2b: target selection (`crates/zone`: spell_targets.rs) - upstream 1d9cb5c, unit-tested
One `spell_aim` + `spell_target_list` for client and NPC casters (`DetermineSpellTargets`, `AESpell`, `BeamDirectional`, `ConeDirectional`):
single-target types (self, target, optional, tap, pet, pet master, targets target, group client and pet), area around the caster or the target
(`aoe_range`, `min_range`, `aemaxtargets`, nearest first, `pcnpc_only_flag`, line of sight unless `npc_no_los`), the caster NPC's hate list
(and the hate list type with an area), groups (members and their pets, `GroupNoPets`, range limited by `aoe_range`; the caster alone when
ungrouped), cones (`ConeStartAngle`..`ConeStopAngle` relative to the caster's heading, wrapped) and beams (in front, `range` long, `aoe_range`
wide). Clients and their pets are one side, other NPCs the other: detrimental spells hit the other side, beneficial ones the own side.
`finish_client_spell` and the NPC cast use it. A client's cast at one kind of creature (target types animal, undead, summoned, plant, giant, dragon) needs a
target of that body type (`body_type_fits`, else `CANNOT_AFFECT_NPC`, "That spell can not affect this target NPC."). Not ported: raid spell targets
(see zone raids), TGB, Project Illusion, the body-type check for an NPC caster, faction checks for NPC-against-NPC areas, aura/trap exclusions, `CalcSpellPowerDistanceMod`.

### Zone spells, slice 2c: bard songs (`crates/zone`: bard.rs) - upstream 1d9cb5c, unit-tested
A bard can sing songs (instrument and singing skill spells) from a gem: no concentration loss or movement interrupt, "you miss a note" (string
180) instead of the fizzle, `IsPulsingBardSong` songs (no mana cost, no recast, not 0xFFFF duration, no summon) pulse every 6 s through
`land_spell` on the target they were started on, a new song ends the pulse of the one before it (twisting; the earlier buff fades by itself),
and a vanished target (scrubbed in `clear_combat_target`), an interrupt, or a failed pulse ends it ("Your song ends abruptly.").
`Mob::GetInstrumentMod` for the worn instruments: item `BardType`/`BardValue` (singing, brass, stringed, percussion, wind or all) per
`ItemBonuses::bard`, needing the skill except for singing, capped by the spell's `songcap` (`Character:UseSpellFileSongCap`) or
`Character:BaseInstrumentSoftCap`; it scales effect values, the buff's `instrument_mod` and the action packet. Not ported: spell and AA
instrument mods (SPA 179, 260, 118 Amplification, 261 song cap, 413 base effects focus), song skill ups, the divine aura/fear/charm cases of a
pulse, bard songs cast from items.

### Zone spells, slice 2d: runes, damage shields, item focus effects (`crates/zone`: spell_mods.rs) - upstream 1d9cb5c, unit-tested
SE_Rune (55) and SE_AbsorbMagicAtt (78) buffs start with their value in `melee_rune` / `magic_rune` and soak melee / spell damage in slot order
(`RuneAbsorb`, in `apply_damage` before the damage is applied); an emptied buff fades. SE_DamageShield (59) buffs and the worn items' damage shield
hurt the melee attacker after a hit that did not kill (`Mob::DamageShield`; the damage goes through the spell damage path, no packet). Item focus
effects: the worn items' `Focus.Effect` spells give SE_ImprovedDamage (124, 461) and SE_ImprovedHeal (125) to direct casts, SE_IncreaseSpellHaste
(127), SE_IncreaseSpellDuration (128), SE_IncreaseRange (129) and SE_ReduceManaCost (132) through the `focus` inputs of the caster's formula `Mob`
(`spell_mob_for`), with the limit effects 134-144 (include-lists any-of, exclude-lists none-of), the best item winning, base/limit ranges random.
Not ported: spell and AA focus effects, focus of augments, critical spells (eq-formulas has no spell critical computation, only the melee one),
rune and damage shield messages and packets, `dot_rune` and `numhits`, and the 0 percent focus for NPC casters.

### Zone spells, slice 3: spell effects (`crates/zone`: spell_mods.rs, procs.rs, spell_crit.rs) - upstream 1d9cb5c, unit-tested
Focus effects (`Mob::GetFocusEffect` / `CalcFocusEffect` / `CalcAAFocus`): the worn items' focus spells and those of their augments, the caster's buff
spells and the AA ranks' focus effects add up (item + spell + AA, each the best of its kind); `Spells:LiveLikeFocusEffects` picks the best of the damage /
heal / mana cost foci without rolling and rolls the winner once; the limit effects 134-144 and 348 / 385 / 391 / 411 / 412 / 414 (maximum level with its
per-level reduction `lvlModifier`, resist, target, effect, spell type, spell, minimum duration, instant, minimum level, cast time, mana, spell group, class,
race, casting skill), `not_focusable` spells (unless SE 460), bard songs take only the duration focus, the "your item feels alive with power" messages.
`SpellData` now carries `limit_value` (base2), `not_focusable`, `feedbackable`, `no_heal_damage_item_mod`.
Damage shields (`Mob::DamageShield`): run before the hit applies (a killing hit too, not for archery / throwing), spell DS from buffs, AA DS added, a worn
DS only counted with a DS spell, the attacker's mitigation (amount, percent, SE 467 / 468 and `ItemBonuses::ds_mitigation`), a positive shield heals the
attacker, reverse DS (SE 121 on the attacker), spell damage shield feedback of `feedbackable` spells (SE 157), the `OP_Damage` shield packet (type from the
spell's resist type) and the "was hit by non-melee" message.
Runes (`ReduceDamage`, `AffectMagicalDamage`): SE_NegateAttacks (hits from the effect value), the melee / spell threshold guards (451 / 452), the
mitigation runes (162 / 161 / 450: percent, per-hit cap = limit value, pool = max value), the plain runes (55, 78: one rune per hit at the lowest buff
slot, spells meet 55 then 78, DoTs only the DoT rune), item and AA spell / DoT shielding, `DMG_RUNE` (-6) for a melee hit taken whole, the
"Spellshield absorbed" message. DoT ticks and damage shield hits are told apart now (`apply_shield_damage`).
Procs (procs.rs): weapon and augment combat procs with the dex-based chance (`Combat:AdjustProcPerMinute`...), `Combat:OneProcPerWeapon`, the level
check ("Your will is not sufficient to command this weapon."), buff procs (SE 85 / 419 melee, 201 ranged), defensive procs (SE 323, agility chance and the
level gap penalty), a beneficial proc spell lands on the one who procs; a client tries them on every attack tick of a hand, an NPC after a landed hit.
Criticals (spell_crit.rs): direct damage (`GetActSpellDamage`: SE 294 / 155 and the largest limit value as ratio, the Wizard innate critical, item spell
damage by cast time), DoT ticks (`GetActDoTDamage`: SE 273 / 375, double), heals and HoTs (`GetActSpellHealing`: SE 274 / 319, Cleric innate focus, item
heal amount, SE 120 heal rate), with "You deliver a critical blast!" / "You perform an exceptional heal!" and the bystanders' lines.
Not ported: spell / AA focus effects other than the six kinds above (reagent, `focusFc*` flat and percent focuses; hate, twincast and the hit counters came later), focus limit
timers, the `damageshieldtypes` table, off-hand DS mitigation, `ProcChanceSPA`,
twinproc, skill damage amounts (`Spells:AllowExtraDmgSkill`), vulnerability, Frenzied Devastation, harm touch criticals, the critical decay effects, the
crit message filters, item worn spell effects (`itembonuses.SpellDamageShield`, `CriticalSpellChance` from items). NegateAttacks counts its hits on the
buff row (`numhits`); the offensive and defensive proc numhits are counted in the combat slice 3 (the other kinds came later: "The hit counters of buffs"). Entity ids: none of this holds an entity id (procs are read from buffs when tried), so
nothing is added to the removal scrub / `assert_scrubbed`.

### Zone tribute and guild tribute (`crates/zone`: tribute.rs, guild_tribute.rs; world side in `crates/world/src/guilds.rs`) - upstream 1d9cb5c, unit-tested

| Upstream | Port |
|---|---|
| `tribute.cpp` - `ToggleTribute`, `DoTributeUpdate`, `SendTributeTimer`, `ChangeTributeSettings`, `SendTributeDetails`, `TributeItem`, `TributeMoney`, `AddTributePoints`; `client_packet.cpp` - `Handle_OP_OpenTributeMaster`, `OP_TributeItem`, `OP_TributeMoney`, `OP_SelectTribute`, `OP_TributeToggle`, `OP_TributeUpdate`, `OP_TributeNPC`; `client_process.cpp` tribute timer; `bonuses.cpp` tribute items | The tribute master window (a `Class::TributeMaster` NPC within `USE_NPC_RANGE2`), donations (an item's `Favor` per piece, platinum one point each), the choice of up to five tributes with their tiers (`OP_TributeUpdate`, validated against the tables), activation (level check, the cost in points, a full ten minute timer, the items summoned into the tribute slots 400-404 with `ItemPacketTributeItem`), the timer paying again when it runs out, the saved timer rest (`0xFFFFFFFF` when off), `character_tribute` saved with the character, and the tribute items counted by `ItemBonuses::calc` without the equip check. Kept: the level check switches the tribute off and the activation goes on without charging that tier. |
| `tribute.cpp` - `SendGuildTributeDetails`, `DoGuildTributeUpdate`, `SendGuildActiveTributes`, `SendGuildFavorAndTimer`, the opt in and donation replies; `client_packet.cpp` - `Handle_OP_OpenGuildTributeMaster`, `OP_GuildTributeSelect`, `ModifyBenefits`, `OptInOut`, `SaveActiveTributes`, `Toggle`, `DonateItem`, `DonatePlat`; `worldserver.cpp` - the `ServerOP_GuildTribute*` cases; `guild_base.cpp` favor and tribute rows | The guild's tribute settings (`Guild::tribute`, with `guilds.favor` and `guild_tributes` loaded at boot and on refresh), the seven client packets, the donations (guild favor by item or by platinum at `Guild:TributePlatConversionRate`, the member's total and last donation time), every world message (update, activate, opt in toggle, favor and timer, active tributes, donations) answered to the guild's clients, the two guild tribute items in the slots 450 and 451 for opted in members (level rule `Guild:UseCharacterMaxLevelForGuildTributes`), counted by the bonus path. World keeps the timers and the favor payments (already ported). |

Not ported: the player event log lines of the donations.

### Zone and world shared tasks (`crates/world`: shared_tasks.rs; `crates/zone`: shared_tasks.rs, tasks.rs, task_manager.rs) - upstream 1d9cb5c, unit-tested and tested with two bots through the whole stack

| Upstream | Port |
|---|---|
| `shared_task_manager.cpp`, `shared_tasks.cpp` (world) | `SharedTaskManager`: the state restored from `shared_tasks`, `shared_task_members`, `shared_task_activity_state` and `shared_task_dynamic_zones` at boot, the request (group, raid or solo members; level, level spread, player count, GM bypass, replay and request timers), creation with its rows, the accept to every member (only the requester gets the NPC), the member list to everybody, absolute activity updates (clamped, saved, sent to every member), `HandleCompletedActivities` (lock at the lock activity) and `HandleCompletedTask` (completion row and replay timers for every past member), invites (`CanAddPlayer` with its messages), adding, removing, leader changes and the new leader after a leader leaves, the two minute terminate timer under the minimum, `Terminate`, `RemoveEveryoneFromSharedTask`, expiry, purge, lock, end by task and by dynamic zone. The messages to the players go through the cross zone messages (`CZMessage`, `CZClientMessageString`), which the zone did not handle before. |
| `shared_task_world_messaging.cpp`, `shared_task_zone_messaging.cpp`, `task_client_state.cpp`, `task_manager.cpp`, `client_packet.cpp` (zone) | The shared task slot of `ClientTaskState`, `AcceptNewTask` asking world and taking the task when world answers (with world's accept time), `IncrementDoneCount` sending the new count to world first and applying world's absolute count, completion lingering in the task window, `CancelTask` and `/taskquit` through world, the member list, member change and invite packets, `OP_SharedTaskAddPlayer`, `RemovePlayer`, `MakeLeader`, `InviteResponse`, `AcceptNew`, `Quit`, `PlayerList`, the shared task selector (`OP_SharedTaskSelectWindow`), the failure banner, the purge, and the state rebuilt from world's rows at zone-in. |

Not ported: the dynamic zone of a shared task (world's `DynamicZoneManager` cache is not ported: `ServerOP_SharedTaskCreateDynamicZone` is logged and dropped, a task with a `dz_template_id` is created without one, the dynamic zone members are not kept in step with the task members); the shared task is not written to `character_tasks` (the zone rebuilds it from world's rows at every zone-in, which is what upstream's sync does); the selector checks the requester's own level (world checks the whole group or raid at the request); `/kickplayers task` has no command wired (`kick_players_shared_task` is there); the task timers list (`OP_TaskTimers`) and the completed shared task history (`LoadClientSharedCompletedTasks`).

Tests: unit tests in tribute.rs, guild_tribute.rs and the zone and world shared_tasks.rs; the eq-bot full flow runs a shared task with two bots (the script assigns it to the first, the first invites the second, the second accepts, a walk completes the explore activity for both, world records the completion, the second quits).

### Zone spell and look client opcodes (`crates/zone`: spell_client_ops.rs, bandolier.rs, appearance_ops.rs) - upstream 1d9cb5c, unit-tested

| Upstream | Port |
|---|---|
| `Handle_OP_Buff`, `OP_BuffRemoveRequest`, `OP_SwapSpell`, `OP_DeleteSpell`, `OP_LoadSpellSet`, `OP_TestBuff` | Clicking a beneficial buff off (a detrimental one is only echoed), removing a buff of the player or the pet by slot (a GM any; only beneficial buffs and bind sight come off), swapping and deleting spell book slots (the book is saved), clearing the gems a spell set names, and `EVENT_TEST_BUFF` when `Character:EnableTestBuff` is on. |
| `Handle_OP_Bandolier`, `CreateBandolier`, `RemoveBandolier`, `SetBandolier`, `MoveItemToInventory`, `Handle_OP_PotionBelt` | Create takes the weapon slots, remove clears, set swaps the weapons in (one charge of ammo, the old weapons back to the first free slot the way the client does, the cursor when full) and holds the next change for `Character:BandolierSwapDelay`; the potion belt takes and empties slots 0-3 (the emptied row is deleted too: the C++ leaves it). `character_bandolier` and `character_potionbelt` are written. |
| `Handle_OP_ApplyPoison` | Rogues only; a poison above the level is refused, a roll of three in four keeps the proc on `Client::poison_proc`; the poison is always used up. |
| `Handle_OP_Dye`, `DyeArmor`, `Handle_OP_FaceChange`, `SetFaceAppearance`, `Handle_OP_Illusion`, `SendWearChange` | Dyeing worn armor costs a Vial of Prismatic Dye per changed tint, saves the color and shows the new wear change to everybody; a face change updates and saves the profile and goes to the others as `OP_SetFace`; an illusion changes a Game Master's race for everybody. |

Not ported: the poison proc is only remembered (`procs.rs` of the spell effects branch has to try it), the wear change duplicate filter, the illusion texture, face and size fields (upstream ignores them too).

### Zone combat, third slice (`crates/zone`: feign.rs, disarm.rs, mend.rs, special_attacks.rs, spells.rs, procs.rs) - upstream 1d9cb5c, unit-tested

| Upstream | Port |
|---|---|
| `client_packet.cpp` `Handle_OP_FeignDeath`, `Mob::SetFeigned`, `ClientFeignAggro` / `ClearFeignAggro`, `NPC::CheckSignal` feign memory, `Client::feign_memory_list` | Skill roll with its fail message and timer, the aggro wipe (immunity special 27 keeps the hate, level 35+ NPCs remember at `FeignDeathMemoryChance`-style 60 percent, else the XTarget slot goes), the 2 minute zone forget, standing up on any appearance change, no melee or hate while feigned, hostile spells break it, SE 74. The NPC memory ids are scrubbed in `MobState::detach_entity` and checked in `assert_scrubbed`. |
| `Handle_OP_Disarm`, `NPC::Disarm`, `Object` from an item | The 8 s shared timer, the checks, the chance by skill and level, the weapon leaving the NPC (loot list and `OP_WearChange`) and landing on the ground unless magic or no-drop, skill-ups. |
| `Mob::RogueEvade`, `Handle_OP_Hide` | The hide key while an NPC hates the rogue keeps 40-70 percent of the hate. |
| `Handle_OP_Mend`, `Handle_OP_Bind_Wound`, `Client::BindWound` | Mend: the quarter heal, critical mend, worsening at a low skill, 6 minute timer. Bind wound: the bandage, 10 s timer, both heal formulas (`UseOldBindWound`), range and movement checks, the target scrub (`bindwound_target`). |
| `Handle_OP_CastSpell` ability slot, `Client::DoClassAttacks`, `NPC::DoClassAttacks` | Lay on Hands and Harm Touch as spell casts with their 4300 s timers (a Paladin's death clears the Lay on Hands one), the Harm Touch level pick, `HarmTouchCritRatio`, Unholy Aura disease resist, the Improved Lay on Hands AA, and the NPC Shadow Knight / Paladin knight attacks. |
| `Mob::TrySpellProc`, `GetSpellProcLimitTimer`, `PassLimitToSkill`, `NPC::AI_AddNPCSpells` procs, `CheckNumHitsRemaining` | Proc limit timers (SE 512, per origin and kind), the skill limiter (SE 428), AA procs (melee, ranged, defensive), an NPC spell list's attack / ranged / defensive procs (the parent list's when it has none), and the offensive / defensive proc numhits (`numhits` copied to the buff at cast). |

Review fixes: a disarm needs the Disarm skill; `ReduceAllDamage` (mana and endurance absorb) and the incoming hit and incoming damage hit counters (`NumHit` 6 and 8) run for melee hits; a NegateAttacks buff without a hit count never fades; Frenzied Devastation counts for the spell critical chance; an NPC Cleric gets the innate heal focus. Damage shield mitigation from items (amount, percent, off-hand) and the item spell critical chance need the item worn effects, which are not ported; the damage shield type is the guess from the resist type because this schema has no `damageshieldtype` column (the same result as upstream with that column empty). `TryTriggerThreshHold` after a melee hit is not ported.

Not ported: twinproc, `ProcChanceSPA`, the NPC ranged attack's innate proc (the ranged list proc fires from a client's or NPC's ranged slot only through `try_spell_proc`), the aura scrub (the other `numhits` kinds came later: "The hit counters of buffs").

### Zone NPC AI, slice 2 (`crates/zone`: ai.rs, aggro.rs, faction.rs; tests in those files and itest_npc_ai.rs) - upstream 1d9cb5c, unit- and fake-client tested, not live-tested

Ported from `aggro.cpp`, `mob_ai.cpp` (non-casting parts), `fearpath.cpp`, `faction.cpp`, `client.cpp` (`Handle_OP_Consider`, `SetFactionLevel`, `RewardFaction`), `hate_list.cpp` (`DoFactionHits`).
- Faction aggro: `faction_list` / `npc_faction` / `npc_faction_entries` / `faction_base_data` / `faction_association` loaded into `CombatData`; `faction::client_reverse_faction_con` (`GetReverseFactionCon`), `check_npc_faction_ally`, `aggro::WillAggro` (`Mob::CheckWillAggro`: radius, level and con rules, `Aggro:*` rules, heroic CHA, line of sight). Client scan keeps the upstream cadence (`Aggro:ClientAggroCheckIdleInterval`).
- NPC-vs-NPC aggro (`DoNpcToNpcAggroScan`, `NPCAggroImmunity`/`ClientAggroImmunity`), assist by faction and assist radius (`AIYellForHelp`, `NPCAssistCap` rules, 3 s assist timer), social aggro on first hate.
- AI pass (`ai.rs`): engaged / no-longer-engaged edge, `AI_Event_Engaged` quest events, target check timer, `CheckFlee` on damage, flee percent / `FleePercent` / `AlwaysFlee` / `FleeIfNotAlone` ally count, fear speed, `CalculateNewFearpoint` (random points through the navmesh), 6 s flee tic, z-clip, rooted facing, pursuit with `navigate_to` (navmesh `FindPath`, straight line without a nav file) once the NPC is engaged.
- Faction hits on kill: `HateList::DoFactionHits` (`faction_id` + `faction_amount` through `RewardFaction` with `faction_association`, else the npc_faction list), merit rule (`NPC:EnableMeritBasedFaction`, killer only), `character_faction_values`/`faction_values` row saved, personal faction clamp (+/-2000 or `faction_base_data`).
- `/consider` (`OP_Consider`): faction and con colour, the remaps (Apprehensively/Scowls, Dubiously/Threateningly), hate-list override, own pet / PvP bytes, LDoN treasure name.
- Tether and leash were ported in combat slice 2 (`special_attacks.rs`); this slice does not repeat them.
- Kept upstream quirks: vanilla 1d9cb5c sends no `OP_FactionUpdate` (the hit is a `MessageString` FACTION_BETTER/WORSE/BEST/WORST, or the "adjusted by" text with `Client:UseLiveFactionMessage`); `Aggro:ExcludedFleeAllyFactionIDs` is split on ',' while its default uses '|', so only faction 0 is excluded; `CalculateNewFearpoint` passes `GetZOffset()` as z to the pathfinder. Not a quirk: the no-map fear fallback (C++ dereferences a null map).
- Difference: the engaged events fire on the AI pass edge instead of inside `AddToHateList`; the "frustrated" NPC-target check is approximated.
- Not ported: blind-fear branch, sneak pull, underwater-only NPC rule, (spell fear and the invisibility check in aggro came later: "Utility spell effects" below) raid/group merit faction, `EVENT_CONSIDER`, raid-target consider text, NPC regeneration, `AI_EngagedCastCheck` (spells worker).
- Zone entity removal: `AiState` stores no entity ids (the fear point is a position); hate entries are already scrubbed by `clear_combat_target`.

### Live-test fixes, round 2 (2026-11-30)

- **Buy with a full inventory** (`merchant.rs`, OP_ShopPlayerBuy, upstream client_packet.cpp:14126): upstream takes the coin first and
  refunds nothing when the item has no room ("shouldn't we be reimbursing" in its comments). Deliberate fix (data loss): the coin check
  and a dry run of the stacking / free slot lookup (`buy_has_room`) come before `TakeMoneyFromPP`; a refusal prints upstream's red
  "You do not have room for any more items." and moves no coin. Test `merchant_buy_with_full_inventory_keeps_the_coin`.
- **Sell "Tried to sell possessions that were NULL"**: the sale called DeleteItemInInventory with `client_update = true`; upstream passes
  the default `false` (the client removes the item itself from the OP_ShopPlayerSell reply). Test asserts no OP_DeleteItem/DeleteCharge.
- **Loot with a full inventory**: no code change. The 8 copper stayed because the test character is a GM: upstream
  (MakeLootRequestPackets) only *shows* the coin to a GM (GMPeek / GMAllowed) and gives it to a player; item looting puts the item on the
  cursor (Loot All with one free slot works the same way as upstream: auto-loot, else cursor).
- **`#scribespells`, `#unscribespells`** (`gmcmd_cmds.rs`, `spell_data.rs` gets `name`/`spell_group`/`rank`): Client::ScribeSpells with
  GetScribeableSpells (group cache from `spells_new`), the OP_MemorizeSpell (scribing) / OP_DeleteSpell packets and SaveSpells.
  `Spells:EnableSpellGlobals` / `EnableSpellBuckets` checks are not ported (both default off). `#castspell` is HELD (spell code
  refactor); `#memspell` / `#unmemspell` / `#scribespell` / `#unscribespell` still print "not ported yet".
- **`#level` exp bar**: no change. Upstream SetLevel(command) sets `exp` to the level's base and sends `LevelUpdate.exp = 0`, no
  OP_ExpUpdate, so a bar at 0 is upstream's behaviour (the real value only shows after the next exp change/relog). Missing and HELD
  (vitals.rs): the "Welcome to level N!" message, AutoGrantAAPoints and the final Client::Save of SetLevel.
- **Unhandled client opcodes** (`client_packet.rs`): each unhandled opcode is logged once by name at Info (upstream's
  PacketClientServer category is off by default, and upstream itself logs nothing here, it only raises EVENT_UNHANDLED_OPCODE);
  a count per opcode is logged at shutdown.
- **Lua**: the class tables `Entity Mob Client NPC Corpse Spell ItemInst Item EntityList Group Raid Doors Object Database` are globals
  and a missing method on an object falls back to them (Client -> Mob -> Entity), so `lua_modules/client_ext.lua` etc. load.
  New: `eq.set_proximity / clear_proximity / enable_proximity_say / disable_proximity_say` with EVENT_ENTER, EVENT_EXIT
  (EntityList::ProcessMove, 150 ms client timer as in Handle_OP_ClientUpdate) and EVENT_PROXIMITY_SAY (`quest_prox.rs`);
  `eq.set_anim`, `NPC:SetRunning`, `eq.pause_timer / resume_timer / is_paused_timer` (EVENT_TIMER_PAUSE/RESUME not raised),
  `NPC:ModifyNPCStat` / `eq.modify_npc_stat` (records only the `modify_stat_<name>` entity variable; applying the stats is HELD until
  the MobState refactor). Not ported: area events (ENTER_AREA/LEAVE_AREA), task proximities, `eq.set_proximity_range`.
  The ranked list of what is still unbound is kept outside the repository.

### Zone spell book, live-test fixes (`crates/zone`: spell_book.rs, npc_stats.rs) - upstream 1d9cb5c, unit-tested
`OP_MemorizeSpell` from the client (`OPMemorizeSpell`): scribe the scroll on the cursor into a book slot (and delete it), memorize a book spell, forget a gem;
`Client::MemSpell/UnmemSpell/ScribeSpell` with their saves. `#memspell`, `#unmemspell`, `#castspell` (instant, or with the cast time as an item-slot cast).
`NPC::ModifyNPCStat` applies ac, str, agi, dex, int, resists, max_hp, runspeed, attack speed/delay, atk, accuracy, avoidance, min/max hit, attack count, level,
aggro/assist, special abilities, trackable, loottable, keeps_sold_items and heroic strikethrough to that NPC only (sta, wis, cha, regen, scale, charm_*, default_*,
spell list ids and max_mana are not applied). `#set level` and the quest `SetLevel` send "Welcome to level N!", the exp bar, AA auto grant, the level-up quest event, the who
update and the save (EVENT_LEVEL_DOWN, the guild level update and PVP/tribute updates are not ported). The bard song interrupt of the live run is not reproducible on current
main (eq-bot sings one real song per target type, plus Magical Monologue, under movement updates).

### Zone extended targets (`crates/zone`: xtargets.rs) - upstream 1d9cb5c, unit-tested
`OP_XTargetRequest` (empty, auto, a player by name, an NPC by name, the target's target, my pet, my pet's target), `OP_XTargetAutoAddHaters`,
`OP_XTargetOpen`, the slots (5 shown of 20), the zone-in response, and the auto haters: once a second per client the auto slots drop mobs that
stopped hating the client or its group, close the gaps and take new haters (`ProcessXTargetAutoHaters`; the slot changes go out as one bulk
`OP_XTargetResponse`). A mob's health (`OP_MobHealth`) goes to everyone who targets it or holds it in a slot (`queue_mob_health`, used by melee and spell
damage and healing); a mob that leaves the zone leaves every slot; a player slot follows the name when the player zones in (`RefreshClientXTargets`).
Reviewed against `Handle_OP_XTargetRequest`, `AddAutoXTarget`, `ProcessXTargetAutoHaters`: empty and auto requests send no packet, an unknown NPC name falls through into TargetsTarget (the C++ case has no break),
auto slots take haters in the order they first got hate (the hate list entry's creation order stands in for the hater manager's list). Not ported: the feign-death memory (`IsOnFeignMemory`) in the hater list.
Group types (`group_roles.rs`): GroupTank / GroupTankTarget / GroupAssist / GroupAssistTarget / Puller / PullerTarget / GroupMarkTarget1-3 slots follow the group's roles and
marks (`UpdateXTargetType`), `TargetsTarget` follows the target's target on every target change.
Raid assist, assist target and mark slots: see raids. Not ported: mercenary targets, a max other than 5, the auto hater
manager shared by a group or raid (here: the hate lists of the group's members are read each second, which shows the same slots), `#show xtargets`.

### Zone group roles and marks (`crates/zone`: group_roles.rs) - upstream 1d9cb5c, unit-tested
`Group::DelegateMainTank / DelegateMainAssist / DelegatePuller` and the `UnDelegate*` calls (`OP_GroupRoles`, `OP_DelegateAbility`; RoF2 gets `OP_GroupRoles` and, for the
assist, `OP_SetGroupTarget` with the assist's target), the NPC marker (`DelegateMarkNPC`, `OP_DelegateAbility` ability 1), `MarkNPC` (`OP_DoGroupLeadershipAbility`, `OP_MarkNPC` to
every member in the zone, the three marked NPCs), `ClearAllNPCMarks` (`OP_ClearNPCMarks`), `SendMarkedNPCsToMember` (a member joining or leaving), the role targets
(the tank, assist and puller carry their target to the group on every target change), and the roles and the marker persisted in `group_leaders` (`maintank`, `assist`,
`puller`, `marknpc`; a leader change updates the row instead of replacing it). A group with fewer than three members loses the marker and the marks; a member that
leaves loses the role it held; a mob that leaves the zone is unmarked and is nobody's target (`Group::UnMarkNPC`, called from `detach_entity`; `assert_scrubbed` checks it).
Kept C++ quirk: clearing the marks updates the GroupMarkTarget3 slots (the type is picked from the number just sent, 0). Not ported: group mentor, the leadership AA
checks around marking, the pre-SoD message variants (RoF2 only), `IsTargeted` counters, `Group::SendLeadershipAAUpdate`.

### Zone raids (`crates/zone`: raids.rs) - upstream 1d9cb5c, unit-tested, eq-bot multi-bot scenario
`OP_RaidInvite` (`Handle_OP_RaidCommand`): invite (an ungrouped player or a group leader), accept (a new raid with the inviter and their group, or the
existing raid; a group joins as one raid group and the group is disbanded), disband/remove (leader and group-leader hand-over, the last member ends
the raid), move between raid groups and the ungrouped bank, lock/unlock, loot type and looters, make leader, MOTD; `OP_RaidJoin`/`OP_RaidUpdate`
sends (create, add, remove, disband, leader, lock, MOTD, `OP_GroupUpdate` for the raid group); `/rs` and `/gsay` while in a raid (`ServerOP_RaidSay`/
`RaidGroupSay` through world, delivered by every zone); raid XP (`Raid::SplitExp`, the EnableRaid*EXPModifier rules); the corpse permission follows the
raid loot type (leader only / leader and group leaders / selected looters / the entire raid, `allowed_looters`); HP of every member to the others
(`OP_HPUpdate`); the raid's haters fill every member's extended targets. The raid is written through to `raid_members`/`raid_details`; a zone that
hears `ServerOP_RaidAdd/Remove/Disband/LockFlag/ChangeGroup/UpdateGroup/Leader/GroupLeader/DetailsChange/MOTD` reloads it from the database
(`Raid::LearnMembers`), and a client that zones in finds its raid there (`client_connect_raid`).
Corpse loot rights follow `NPC::Death`: the killer in slot 0, then a grouped killer's members in the zone by their place in the group, or a raided killer's members that the loot type names from slot 0 (which overwrites the killer's slot, as in the C++); before this the group members had no rights.
Main assists and markers (`raid_roles.rs`): `OP_RaidDelegateAbility` toggles a member as one of three main assisters or three markers (`raid_members.is_assister` / `is_marker` hold
the slot), `OP_DoGroupLeadershipAbility` 16 marks the target with 1-3 (leader or marker only; `OP_MarkRaidNPC` to the raid, `raid_details.marked_npc_N_*`), `OP_RaidClearNPCMarks`
(markers only, "is no longer marked" to the raid), the raid XTarget types RaidAssist1-3 / RaidAssist1-3Target / RaidMarkTarget1-3 (`UpdateRaidXTargets` on every raid member's
target change and on delegation, `OP_XTargetRequest` fills one slot), `OP_SetGroupTarget` with the assist's target and number, the delegates and the marks sent to a member that joins or zones in, and
a leaving member's roles and raid slots removed (`RemoveRaidDelegates`, `SendRemoveAllRaidXTargets`). A mob that leaves the zone is unmarked here at once (the C++ keeps the stale id until the
next update; the id could be reused). Tested in `raid_roles.rs` and the eq-bot multi-bot scenario (four bots, two groups in a raid: `/rs`, a main assist and its target in an XTarget slot, a raid mark,
the hater in the XTargets, the kill's XP split over the raid).
Not ported: raid leadership AAs and group AAs, raid notes (`OP_RaidUpdate` set-note), the raid-wide money split, group mentor, bots, `ServerOP_RaidGroupAdd/
Remove` senders (the handlers exist), raid-wide spell targets (group spells in a raid, `CastGroupSpell`, heal/balance), raid "engaged" checks for
lockouts. The cross-zone messages are covered by reading the shared database; a two-zone eq-bot scenario is not part of the test suite.

### Zone loop: write-behind saves (`crates/zone/src/writer.rs`) - not a port, a performance change

The soak showed the zone loop waiting on MySQL (wall minus CPU): every handler awaited its saves inline. Now the saves nobody reads
back are queued on a `DbWriter` (4 background tasks; a character's jobs always go to the same one, so the database sees them in the
C++ order). Queued: inventory saves (`inv_save`; the saves of one OP_MoveItem are written as one transaction on commit), currency
(merchant, loot), the character row / currency / binds of `client_save` and `client_save_character_data`, `set_ingame`, the temp
merchant list, tradeskill writes (skills, recipe made counts, learned recipes, world containers). `flush(character_id)` waits for one
character's jobs and runs before the zone-in loads, before the zone change asks world to route the client, before the tradeskill reads
of `char_recipe_list`, before the shared-bank verify read, and `flush_all` at shutdown. The zone-in reads (account, entry row, inventory,
character data, buffs, factions, mail key, played time, shared platinum) run together with `tokio::join!`. Tests set the writer to sync
mode (`itest::server`), so a handler's rows are in the database when it returns. Differences from the C++: `inv_save` returns true once
queued (a failed write is only logged), and a crash can lose the last few ms of saves. Still inline (measured under 25 ms): the task
state save, buffs save, pet save, loot-table and recipe reads, `OP_ZoneEntry` reads that depend on each other.
Soak, 25 bots x 4 min, release build, zone 1: tick wall p95 23.5 -> 12.5 ms, max 272 -> 98 ms; udp reader queue max 2066 -> 1388 (cap 4096,
never reached); OP_ZoneEntry max 72 -> 42 ms, OP_TradeSkillCombine max 96 -> 9 ms; 0 disconnects, 0 findings, same outcome counters.

**Round 3 (fix/zone-loop3).** What the 50-bot profile showed and what changed. `process_clients` is timed in parts (`pc: client_process`,
`pc: client_destroy`, `pc: client_melee_tick`, `pc: pump_all`, `cp: timers and state`, `cp: packets`); the per-client work itself is small
(client_process p95 about 50 us); the stalls were awaits: (1) `flush` calls that waited for a character's own queued writes (under 50 bots
a write takes 50-900 ms, MySQL fsync bound): `on_disconnect` (58 waits, 12 s in 3 minutes, removed: OP_Logout already waits), the zone-change
hand-off (now sent to world from a background task once the save is written, event `zone_request`), the tradeskill reads of
`char_recipe_list` (an in-memory overlay of the queued made counts replaces the flush), the group queue at zone-in (kept, correctness), the
zone-in flush (only after a drop that saved without waiting, `saves_unflushed`); (2) `client_destroy` saving again after a logout (skipped,
`logout_saved`). `flush` now waits only for the jobs submitted before it; 16 shards. The logout reply is sent by an event that carries the
character id: an entity id reused while the saves were written is ignored (test). Slow waits (>= 100 ms) and slow queued jobs (>= 300 ms)
are logged with the flush site. Futures: the combat/death await chains are boxed; the combat, spell, merchant and loot fake-client flows
pass on a 1 MB stack in a debug build (tests `*_flow_fits_a_1mb_stack`). Not done: the clean 10-minute 25-bot and release 50-bot numbers (the
machine was shared); the last measured 50-bot x 3 min release run (50 bots, shared machine): tick wall p95 51 ms, max 1.3 s, 0 findings,
`zone_entry` waits 9 (max 920 ms) before the `saves_unflushed` change. The zone-in itself (about 15 database reads) still runs inline.

### Quest events: the entities a script reads, on demand (`crates/zone/src/quest.rs`, `quest_api.rs`; `eq-quest-lua` host.rs / api.rs) - not a port, a performance change

Every quest event used to be sent to the script thread with a copy of every NPC, client and corpse of the zone (about 30 allocations per
NPC, freed on the other thread), and while any quest timer was set the zone built that copy on every pass of its loop to ask whether a
timer was due. Now an event carries only the entities it names (the NPC, the initiator, the extra pointers; a player event its client;
a spell event its target; the timer pass none). The first time a script looks further (an entity list call, another mob's id) the script
thread asks the zone thread for the rest (`ThreadHost::fill` -> `Server::snap_all`), once per event; the zone does not change while it
waits for the event, so a script reads what it read before. An NPC type's script name is asked for directly. The script API reads an
entity through `QuestHost::mob` (an `Rc<MobInfo>`; the default wraps `mob_info`, so another host needs no change): a call such as
`e.self:GetName()` no longer copies the whole record. `MobInfo::npc_stats` has `&'static str` keys. The zone runs the timer pass only when
the engine's next timer is due (`QuestEngine::next_timer_ms`, the engine's own `next <= now` test on the same clock).
One behaviour change: an `event_spawn` script now sees the other mobs of the zone (it was sent the spawned NPC alone, a shortcut for the
burst of spawn events at zone boot; upstream scripts see the entity list there).
Measured (`cargo test --release -p rust-zone quest_bench -- --ignored --nocapture`, 400 NPCs and 24 clients, 4 cores, us per call, before
-> after): an event on a scripted NPC that reads `e.self` and `e.other` 989 -> 40; an event on an NPC without a script 1218 -> 35; a player
event without a script 1060 -> 36; the timer pass with one timer that is not due 1651 -> 0.1; an event whose script walks the NPC list
1977 -> 1113 (the whole zone is still copied once for it). Tests: `quest_snap_tests.rs` (a script reads a mob its event did not name and
the entity lists, from a say and from a spawn event; an NPC that already left the lists stays as sent; the timer pass waits for a due
timer and stops when the script stops it).

### Zone loop: small futures for the passes that usually do nothing (`crates/zone/src`: spells.rs, bard.rs, npc_spells.rs, spell_effects.rs, combat.rs) - not a port, a performance change

The zone loop boxes a future for each of its passes on every pass, and one per client for the melee tick; `Box::pin(fut)` copies the whole
future, and a future is as large as everything it can hold across an await, used or not. Three passes carried the full spell landing chain
and two formula `Mob`s (about 9 KB each) inline. The rare inner calls are boxed where they happen now (a cast that ends, a song pulse, a
buff tick's damage) and the `Mob`s that live across an await are boxed: `process_client_spells` 26552 -> 64 bytes, `process_bard_songs`
26208 -> 128, `process_npc_spells` 26208 -> 64, `process_spell_ticks` 18912 -> 336, `client_melee_tick` 9312 -> 80 (per client).
`npc_process_all` keeps its 9.3 KB (the NPC melee tick's `Mob`, made in place for an engaged NPC). No behaviour change.
Measured (`tick_bench_idle_zone`, release, 400 idle NPCs and 24 clients, median of 15 runs): 53.2 -> 46.5 us per pass.
`tick_bench_future_sizes` prints the sizes.

### Combat pass: the food and drink of a client, found without a walk over every bag slot (`crates/zone/src`: inventory_profile.rs, bonuses.rs) - not a port, a performance change

`ItemBonuses::calc` runs for every formula `Mob` made for a client (`client_mob`: several per swing against it, one per engaged NPC per
pass for the hate target). Its `CalcEdibleBonuses` part asked `InventoryProfile::get` for the 10 general slots and then for each of the
2,000 general bag slots until it had a food and a drink - all of them for a client that carries neither. `InventoryProfile::general_items`
yields the same items in the same order from the general slots and the contents of the bags in them; a test compares it with the slot
walk (bags, a plain item with stray contents, slots the expansion does not have, indexes past a bag's range). No behaviour change.
Profile before (callgrind, `tick_bench_fighting_zone`): 85% of the pass in `ItemBonuses::calc` and what it calls.
Measured (same benchmark, release, 400 NPCs, 24 clients without food, 96 NPCs fighting): 2.4 ms -> 0.61 ms per pass.
Tried and not kept: thin LTO with one codegen unit (idle pass 51 -> 36 us, fighting pass 2.5 -> 2.73 ms before this change).

### Combat pass: the formulas' `Mob` only where it is read (`crates/zone/src`: combat.rs, special_attacks.rs, spell_mods.rs, procs.rs) - not a port, a performance change

`client_mob` and `npc_mob` make the formulas' `Mob` (about 9 KB, with every skill cap looked up). Three places made one and mostly did
not read it. `start_enrage` (every pass of an NPC in melee reach) made the NPC's for its ENRAGE ability: it now leaves first when the NPC
is enraged, then reads the ability from the type's column as `npc_mob` does. `mitigation_buff`, `buff_effect_max` and `buff_effect_sum`
(several a swing) made the mob's for the value of a buff effect: they ask `has_buff_effect` first. The hate target of the aggro scan
(every engaged NPC, every pass) made the `Mob` of each client it hates for the health ratio (Aggro:CriticallyWoundedAggroMod): a scan now
makes it once per client. No behaviour change; `npcs_turn_to_the_client_that_is_nearly_dead` covers the aggro bonus, which had no test.
Measured (`tick_bench_fighting_zone`, release, five runs each): 0.62 ms -> 0.47 ms per pass.

### Combat pass: one special ability without the two tables (`crates/zone/src`: combat_data.rs, combat.rs, special_attacks.rs, npc.rs, ldon.rs, spell_effects.rs) - not a port, a performance change

`combat_data::abilities` parses an NPC type's `special_abilities` column into a table of 58 values and one of 58 x 9 parameters (2.3 KB,
zeroed and returned by value). The code that asks about one ability every pass of an engaged NPC (ENRAGE in `start_enrage`, TETHER and
LEASH in `npc_engaged_upkeep`, RAMPAGE when hate is added) and the two one-off checks now use `combat_data::ability(column, id)`, which
reads the column for that id alone; `npc_mob` parses into its `Mob` in place (`abilities_into`). One parser (`ability_entries`) behind
all three; a test compares them over repeated ids, ids out of range and fields that are not numbers. No behaviour change.
Measured (`tick_bench_fighting_zone`, release, 15 alternating runs): median 448 -> 428 us per pass.
The benchmark's streams are replaced every 8 passes now: nobody acknowledges its packets, and the growing backlog had the allocator
ask the kernel for memory three times a pass.

### Combat pass: the skill cap table has its own hasher (`crates/zone/src`: combat_data.rs, tradeskills.rs) - not a port, a performance change

`client_mob` and `npc_mob` ask `CombatData::caps` for every skill (78 lookups a `Mob`); the table has a row per class, level and skill
(about 125,000 on a stock database) and used the standard library's hasher, which is built to resist chosen keys. `CapTable` is the same
`HashMap` with `CapHasher`: the three key bytes side by side, one multiplication and a fold. A test checks that every key hashes apart
and that the bits the table indexes and tags with are spread like a random hash's. `tradeskills::max_skill` takes a table with any
hasher. No behaviour change.
The benchmark had an empty cap table (no database), where a lookup costs nothing; it fills one now.
Measured (`tick_bench_fighting_zone`, release, cap table filled, 9 alternating runs): median 676 -> 523 us per pass; the `npc_mob` of
the 96 NPCs' melee pass 143 -> 52 us.
The four combat pass changes together, the code before them against the code after on this benchmark (9 alternating runs): median
2.67 ms -> 0.45 ms per pass. What is left, by wall clock: the NPCs' melee pass about 180 us (its `npc_mob` 50, the swings 55), the
per-NPC AI events 65, the aggro scan 45, movement after the loop 70, the clients 25.

### Zone instances and dynamic zones (`crates/zone`: instances.rs, instance_zone.rs, dz_db.rs, dz.rs, quest_instances.rs; `eq-quest-lua`: instance_api.rs, expedition_api.rs) - upstream 1d9cb5c
Instances (`database_instances.cpp`): `instance_list`/`instance_list_player` create, unused id, assign (client, group, raid), verify alive and zone, ids and version
by character, time remaining, set duration, delete; zoning (`zoning.cpp`) now verifies membership and expiry instead of refusing every instance; the instance zone has
its expiry timer (at least 150 s at boot), at the end its player corpses go to the non-instanced zone, everybody goes to the dynamic zone's safe return or the bind
point (`MovePC` with `GateToBindPoint`), `DeleteInstance` runs and the zone sleeps after 20 s; 1/5/15 minute warnings; the zone-in "will expire in" notice;
`ServerOP_InstanceUpdateTime`. World already booted instance zones and purged expired ones. Lua: `eq.create_instance`, `destroy_instance`, `update_instance_timer`
(also tells the zone), `get_instance_id`/`_by_char_id`, `get_instance_timer`/`_by_id`, `get_instance_version_by_id`, `get_instance_zone_id_by_id`, `assign_to_instance`
(`_by_char_id`, group, raid), `remove_from_instance` (`_by_char_id`), `remove_all_from_instance`, `check_instance_by_char_id`, `Client:MovePCInstance`; the
database calls block the quest thread on its own runtime and pool (the zone's runtime waits for the event).
Dynamic zones and expeditions (`dynamic_zone*.cpp`, `expedition_request.cpp`, `lua_expedition.cpp`): the rows, members, lockouts (expedition and per character),
the request (solo, group or raid: members, existing expeditions, replay timers and event lockouts, player counts, GM bypass), creation with its instance, the zone's
cache, the client windows (`OP_DzExpeditionInfo`, member list and leader, compass, lockout timers, invites), `/dzadd` `/dzremove` `/dzquit` `/dzmakeleader`
`/dzswap` `/dzplayerlist` `/dztimers` and the invite response, lock, replay-on-join, compass, safe return, zone-in point, duration, lockouts, expiry
(members removed, everybody sent to the safe return). Lua: `eq.create_expedition`, `Client:CreateExpedition`/`GetExpedition`/`MovePCDynamicZone`,
`eq.get_expedition` (`_by_char_id`, `_by_dz_id`, `_by_zone_instance`) and the Expedition object (getters, `AddLockout`, `AddReplayLockout`, `SetLocked`, `SetCompass`,
`SetSafeReturn`, `SetZoneInLocation`, `RemoveAllMembers`, `SetSecondsRemaining`, `SetReplayLockoutOnMemberJoin`). Sync between zones: every change is written to the
database and announced with the fitting `ServerOP_Dz*` code (a fixed header: dz id, sender zone and instance); the receiving zones reload that dynamic zone.
Entity ids: none are held (members are character ids), so nothing is added to the removal path or `assert_scrubbed`.
Not ported: world's own cache of dynamic zones (member statuses by zone, expiry warnings and the leader-change check of an expedition run by world, the
`ServerOP_DzCreated`/`GetMemberStatuses` family), other dynamic zone types (tutorials, tasks, missions, quests: `shared_task_dynamic_zones`, DZ switches and
`#`dz commands, `OP_DzChooseZone`), `Expedition:AddLockoutDuration`/`UpdateLockoutDuration`/`RemoveLockout`, loot events, the offline-member kick timers,
`SendWorldMakeLeaderRequest` (the zone that gets the command changes the leader), `SendWorldPendingInvite`. The eq-bot full flow runs the whole thing: two grouped
bots, a player script creates the expedition, both zone into the instance on a second zone process, a lockout is set, the instance expires and both leave.

### Zone economy and items misc (`crates/zone`: titles.rs, items_small.rs, alt_currency.rs, augments.rs) - upstream 1d9cb5c, unit-tested (gap audit WP-8)
`OP_RequestTitles`, `OP_SetTitle`, `OP_Surname` (name rules, level 20, 7 day timer, `OP_GMLastName`) and `OP_Split` (group and raid; the splitter pays first and every coin goes somewhere: remainders stay with the splitter or move down a denomination); `OP_TradeBusy`, `OP_TradeRequestAck`, `OP_OpenContainer`, `OP_ItemPreviewRequest`, `OP_KeyRing`, duels (`OP_RequestDuel`, `OP_DuelAccept`, `OP_DuelDecline`), `OP_MoveMultipleItems` (the whole move is checked first; a bad move puts back what it took, so no item is lost or doubled); the alt currency set (`OP_AltCurrency` populate and balances, `OP_AltCurrencyMerchantRequest`/`Purchase`/`Sell`/`SellSelection`/`Reclaim`; list price on purchase, sell back price on sale, reclaim moves value without making or losing any); `OP_AugmentInfo`, `OP_AugmentItem` (insert, swap, safe remove with the right or a perfected distiller, destroy; done on a copy of the item that replaces the original only when every check passed; a stack of augments puts in one piece), `OP_CrystalCreate`/`OP_CrystalReclaim` (never more than the count or one stack).
Not ported: the augment and alt currency quest events, the merchant buy/sell player event logs, the wear change after augmenting a worn item (ornamentation), trader/buyer mode ending on reclaim, the keyring is not added to by door clicks, the titles table is read per request (no reload hook), a duel has no PvP effect yet, an invalid `OP_MoveMultipleItems` is dropped (C++ link-deads the client).

### LDoN and adventures (`crates/zone`: ldon.rs, adventure.rs; `crates/world`: adventure.rs) - upstream 1d9cb5c, unit-tested (gap audit WP-10)
Zone: the treasure chests (the trap rolled from `npc_types.trap_template` through `ldon_trap_entries`/`ldon_trap_templates`, `OP_LDoNOpen`, `OP_LDoNPickLock`, `OP_LDoNSenseTraps`, `OP_LDoNDisarmTraps`, a chest that is hit or opened, the chest's opening animation and experience), the LDoN points (`UpdateLDoNPoints` with the even split and its carry-over, `SetLDoNPoints`, `OP_AdventurePointsUpdate`), the win/loss counters and stats rows (`UpdateLDoNWinLoss`), `ServerOP_CZLDoNUpdate` (character, group, raid, guild, expedition, name; the expedition id is the dynamic zone's id) and `ServerOP_WWLDoNUpdate`; the adventure client ops (`OP_AdventureInfoRequest`, `OP_AdventureRequest`, `OP_LDoNButton`, `OP_LeaveAdventure`, `OP_AdventureStatsRequest`, `OP_AdventureLeaderboardRequest`), the adventure merchants (`OP_AdventureMerchantRequest/Purchase/Sell` for LDoN points, Discord PVP points and the two crystal merchants), the zone's reply to every `ServerOP_Adventure*` (offer, deny, data, clear, door reply and error, leave reply and deny, count, finish, leaderboard, zone data), the adventure door (`ItemIDToEnablePorts`, one pending click), the zone-in data request, kill counts (kill, assassinate and its boss), loot counts (collect) and `DoAdventureActions` (a collect adventure's items spread over the NPCs, the assassination boss spawn).
World: the `AdventureManager` and `Adventure` (templates and entries, the request check by theme, risk, type, group levels and the adventures the group has finished, create with an instance, the door click that starts the clock, the zone-in, primary and secondary end times, kill counts, win / second place / loss with the points and the `adventure_stats` rows, leave, the data and finish events kept for a player who is offline, zone data, the 12 leaderboards, corpses of a dead adventure to the graveyard, the 500 ms process loop).
Differences: the leaderboards are sorted per request from the rows loaded every 180 s; the win percentage comparator upstream overwrites its first operand (the order depends on the list order), here it compares both percentages. `AdventureManager::Save` is disabled upstream and is not ported (adventures live in memory). A player who is online is known to the manager by the id world's list holds, without asking the database. Fixed against upstream, which charges nothing or the wrong price: a purchase that cannot be afforded stops after the message (upstream carries on and gives the item, and for the crystal merchants underflows the count), and a "yes" to an adventure nobody offered is not sent to world.
Not ported: the rescue NPC's hail (`CheckLDoNHail`) and its completion (a rescue adventure cannot be finished), EVENT_LDON_POINTS_GAIN/LOSS and EVENT_INSPECT, the group and raid split of a chest's experience (the opener gets it), the Discord merchant's PVP stat window update, the key ring entry of the adventure door item, the quest API calls for LDoN points, win and loss. Not tested against a database: the instance rows an adventure creates (the world tests have no database; the create path is tested up to the refusal).

### Client opcodes of the second audit's first packages (`crates/zone`: env_emote.rs, ops_b.rs, lfg.rs) - upstream 1d9cb5c, unit-tested
`OP_EnvDamage` (lava, drowning, falling, trap: the 31-byte size, a type the client really sends, a wrapped damage becomes 31337, no falling damage in water, the GM and invulnerability protections with their one-point acknowledgement, no damage in the tutorial and loading zones, `Character:EnvironmentDamageMulipliter`, the `event_environmental_damage` quest event, death at 0 HP; beyond upstream one report of a kind per 250 ms); `OP_Emote` (name plus the text cut at 512, to the clients within `Range:Emote`); `OP_InspectRequest` (the answer is built from the inspected player's equipment and `character_inspect_messages`, never from the packet; the inspected player is told), `OP_InspectMessageUpdate` (saved, cut at 255), `OP_InspectAnswer` (pre-SoF clients: the sender's own equipment to the client named); `OP_ItemLinkClick` (the item with its augments, unknown augments left out; the `saylink` table's phrase said for `SAYLINK_ITEM_ID`); `OP_PopupResponse` (a dialogue window button says the response the zone stored for that player, the `event_popup_response` events for the player and the target NPC); `OP_LDoNInspect` (`event_inspect` for a treasure chest); `OP_LFGCommand` (flag, filter and comment into the who list, the others told by `OP_LFGAppearance`), `OP_LFGGetMatchesRequest`, `OP_LFPCommand` (the group leader's list to world, or the player alone), `OP_LFPGetMatchesRequest`, the replies of world (`ServerOP_LFGMatches`, `ServerOP_LFPMatches`) as the windows' lists, `OP_LFGuild` (its four requests through `ServerOP_QueryServGeneric` to queryserv and the answers back); quest events `environmental_damage`, `popup_response` and `inspect` added to eq-quest-lua.
Not ported: the fall damage reduction bonuses, the character environment damage modifiers, the emote's social filter, `MemorizeSpellFromItem` and the stats window of the engine's popup ids, the zone event of a popup, the ornament augment's icon in the inspect window, the chest name an inspect event prints upstream, the LFGuild status at zone-in, the LFG appearance of a client that logs in already looking.
Fixed against upstream: the LFGuild comment length check could never fire (a comment with no end is refused); counts in a queryserv answer are bounded by the packet.



Review fixes and known limits (Codex, two rounds): LDoN point counters are loaded normalized (no negative, unsigned import clamped), every update is widened and saturating, `i32::MIN` is refused, and an unthemed loss takes an even share of each theme, then what is left from the first themes that still hold points, and the rest from the unthemed balance (upstream `UpdateLDoNPoints` recurses with the leftover and never ends when no theme holds points). Sell-back checks the whole price fits the currency (balance clamped at zero) before the item is removed. A finish result is queued when the zone is unknown, its connection is gone or its writer is closed (`conn_send` reports the enqueue). Known limits, as upstream: the item removal and the currency/points save are two writes (a crash between them loses the item; upstream deletes then saves the same way), the world's pending-finish list is in memory (a world restart loses it; upstream's `AdventureManager` is also in memory and rebuilt only from the adventure tables) and the zone does not acknowledge that it applied a result (an event leaves the queue when it was enqueued to the zone's writer).

### Barter / buyer mode (`crates/zone`: barter.rs; world routing already in `zones.rs`) - upstream 1d9cb5c, unit-tested, stacked on zone/bazaar
`OP_Barter` for the RoF2 client (the cereal windows and the translation are eq-rof2): buyer mode on and off (only in a barter stall: the stall door arcs and `DoorType::BuyerStall`; never together with trader mode), the buy lines (`OP_Barter` start, update, remove; kept in the `Client` and mirrored to `buyer`, `buyer_buy_lines`, `buyer_trade_items`), the item search for a new line, the seller's search (`SendBuyerResults` from the tables, any zone or local), the buyer inspect with its greeting and "seller browsing" notice, the welcome message, the bulk buyer list and the world window messages (`ServerOP_BuyerMessaging` add and remove), buyer mode ending on camp, zone, moving coin and moving a compensation item.
Sales: the price, the item, the quantity left and the compensation items come from the buyer's own line, never from what the seller's client sends (upstream pays the price in the seller's packet); the quantity must be 1 up to what the line wants; the buyer cannot be the seller; the seller's search must be newer than the buyer's last change; both sides' conditions are checked first (the buyer's coin, lore, compensation items held, the seller's items not augmented or attuned and tradeable); then the items come out of both, the room for what comes in is checked on both for all the items together, a bag with anything in it is neither sold nor offered, the items go in, and only then the coin moves; a failure after the items came out puts them back where they were. A sale with the seller in another zone (`BarterOutsideBazaar`) puts the seller's items in escrow and asks the buyer's zone, which prices the sale from its own line, refuses it when the lines changed after the seller's search (the search time rides in the packet) and commits it once: what it decides about a transaction is kept for an hour, so a repeated request gets the same answer and a late one (after the zone was asked about it) is refused. A transaction is the seller's zone, instance, the zone's boot nonce and a counter, and the answer is checked against the escrow's seller, item, quantity and entity before it is acted on; world sends the answers to the zone and instance that asked, not to where the seller is by now. An escrow that is not answered is not given back on the clock: the seller's zone asks every 20 s and acts on the answer (committed: paid; refused or cancelled: returned); only after 10 minutes of silence (the buyer's zone gone) it goes back by parcel. The seller is paid up to what the purse holds and the rest is owed by parcel. A seller who has left is owed by parcel. Known limit: the escrow and the buyer zone's decisions are in memory, so a zone that stops between the commit and the answer can lose the sale's item or coin. Buy lines are validated whole: coin for all of them, at most 40 lines, quantity and price under the transaction limit, only tradeable items, names and icons from the item table, no item bought twice or bought and offered, at most ten compensation items each held and not augmented, lore.
Not ported: `PlayerEvent::BARTER_TRANSACTION`, a seller sale from another zone of a line with compensation items (refused: visit the buyer), pre-RoF clients. Not tested against a database: the seller search and the `buyer*` table writes (the zone tests have no database; the packets the search builds are checked against the RoF2 reader and encoder).
Tests: 24 in barter.rs and one in world (the answers' route) (line validation with every hostile shape, sales at the buyer's price with a lying seller, hostile sales, stale data / empty purse / attuned ore, no room, compensation items, the stall arc and buyer mode, a sale across two zones with escrow, refusals and the timeout, the seller who left, every packet through the RoF2 encoder).

Cross-zone sales (second review): one decision record per transaction in `data_buckets` (`barter:<zone>:<instance>:<nonce>:<txn>`, insert-if-absent on its unique key): the buyer zone commits only after claiming `commit:<price>`, the seller zone gives the items back only after claiming `cancelled` (so a buyer who moved zones, a restarted zone or a lost answer cannot turn a committed sale into a refund, and a late request after the cancel is refused); the seller zone reads the record itself after the first wait instead of waiting for an answer. The record is the only authority when the database is reachable; with no database the in-memory outcomes and the timed parcel give-up remain. Rollback restores every slot a failed sale wrote from a snapshot (not by item id); an escrow refund goes into its own slot only if empty, else onto a stack or a free slot, else by parcel; the seller is paid in every denomination (overflow carries into the smaller ones), what no denomination takes is parcelled and a parcel that cannot be written stays owed in memory and is retried. The freshness check is `>=` (a same-second edit is out of date). Limits: the escrow itself (the seller's items while waiting) is memory only, so a seller-zone crash during the wait loses it from memory (the database still has the pre-sale inventory unless saved); the owed list is memory only.

Cross-zone sales, known limits (second Codex round; upstream has none of this machinery: `BarterOutsideBazaar`/`SellToBuyer` run in one zone process and the seller-side escrow is new in this port). The decision record has three states: the buyer zone claims `pending:<price>` (insert-if-absent; from then on the seller zone can neither cancel nor settle), moves the items and coin, saves, and then writes `commit:<price>`; a failure writes `failed:<reason>`; the seller zone claims `cancelled` only when nothing was claimed. With the store out of reach nothing is committed and nothing is given back on a clock (fail closed). What remains, and would need a cross-process transaction or a durable queue: (1) a buyer-zone crash between the `pending` claim and the `commit` write leaves the record pending for ever: the items and coin are already saved on the buyer, the seller's escrow stays held in the seller zone's memory until an operator resolves the `barter:...` row in `data_buckets` (set it to `commit:<price>` or `failed:1`); (2) the buyer's item/coin writes and the record are separate writes (no transaction spans the character tables and `data_buckets`); (3) the seller-side escrow, the owed-parcel list and the local sale's two inventories are memory only, and an inventory rollback is in memory with the saves following (no shared persistence boundary): a zone crash during a sale can lose the escrowed items from memory while the database still holds the pre-sale inventory; (4) a refund whose original slot is empty or whose bag is gone goes into a free slot or a parcel as the item id and quantity only (augments and charges of an instance that cannot be placed are not carried by a parcel); (5) the freshness check compares the seller's search with the buyer's last change by second and then by the millisecond inside that second (the milliseconds ride in the unused cost field of the request), so a search a moment after a line was listed is fresh and an edit at or after the search is stale; the database keeps whole seconds, so the seller zone's own pre-check only refuses a later second and the buyer zone decides the rest; a per-line revision with the quoted price needs a protocol field the RoF2 client does not carry; (6) delivery never writes the cursor (a barter delivery that finds no general or bag slot is refused instead), so the cursor queue is never part of a rollback.

### Gap audit C (zone/ops-c) - upstream 1d9cb5c, unit-tested
`gap_audit_20261201c.md` (uat/results) ranks what is left (opcodes 305/331, 107 of 157 GM command files, the Lua API weighted by the quest scripts). Ported: Lua `Client:Admin`, `GetFeigned`, `Mob:SetRace`, `SetTexture`, `GetHateListCount`, `NPC:AssignWaypoints`, `StopWandering` (new `MobOp::SetRace`/`SetTexture`, `MobInfo.admin`/`feigned`); client opcodes `OP_GroupMakeLeader` (/makeleader: the group window's make-leader), `OP_ItemName`, `OP_LeadershipExpToggle` (`misc_ops.rs`); `ServerOP_HotReloadQuests` (the named zone, or every zone with `HotReload:QuestsAutoReloadGlobalScripts`, reloads its quest scripts now instead of at the next loop; upstream's offer of a `#reload quest` link to the GMs for "all" without the rule is not sent); GM commands `#fish`, `#forage`, `#nukeitem`, `#camerashake`. Not ported: see the audit (GroupMentor, HideCorpse, ConsiderCorpse, RemoveTrap, UpdateAura, PurchaseLeadershipAA, the other 103 GM commands, the remaining Lua methods).

### /who in the zone (zone/who) - upstream 1d9cb5c, unit-tested
`EntityList::ZoneWho` (the RoF2 client sends /who with type 0 and the zone answers; /who all with type 3 still goes to world): `OP_WhoAllResponse` in the packed emu layout (header with the player count and the "There are %1 players" string ids 5029/5028/5036, per player the format id 5025, or 5024/5023 for anonymous and roleplay players, the name, the rank id (trader 12315, buyer 6056, GM 12312), the `<guild>`, link dead 12313, class, level, race), built for every client of the zone in entity order. Filters as upstream: race, class, level range, guild id (0xFFFFFFFC = traders, 0xFFFFFFFB = buyers), the name or guild name prefix (case blind); a GM who hides is left out for anyone of lower status; an anonymous player shows no class, level or race. The RoF2 encoder widens the answer for the client. Test: a hidden GM, an anonymous player, every filter, the empty answer and the encoder.

Gap audit C, second round: `OP_ConsiderCorpse` (an NPC corpse says how long it has to decay; a player corpse says its resurrection time, whether it already accepted one, and its decay time in days/hours/minutes: string ids 231, 491-495, 1227; `EVENT_CONSIDER_CORPSE` is not raised), GM commands `#appearance` (the type list and `SendAppearancePacket` on the target) and `#sendzonespawns`.

### Hostile-input fuzz (tests/fuzz)
`crates/zone/src/fuzz.rs` sends every client opcode to an in-process zone (two clients, one still connecting, an NPC; on even seeds also a merchant and a corpse with loot) as random bytes, as the recorded RoF2 client packets of `eq-rof2/tests/vectors` mutated or cut and run through the RoF2 decoder, as the decoded structs with fields set to extreme values (slots -1/0xFFFF, counts 0/u32::MAX, the ids of the other client, the NPC and the sender) and as structs of the usual sizes full of such values, in random order with death and camping between, and fails on a panic, on a hang (30 s watchdog) and, on the seeds without a merchant, when coin or an item id grows. `FUZZ_ITERS` (default 3000) and `FUZZ_SEEDS` (default 8) size it; 4 million packets over 40 seeds were clean after the fixes below. Found and fixed: the adventure leaderboard request overflowed (uint32 arithmetic, now wrapping like the C++); `OP_AltCurrency` populate and the buyer search results encoder allocated what a count in the packet claimed (100 GB) before checking the entries are there. `eq-rof2/tests/robust.rs` got the same extreme-value mutation for the decoders and the encoders. Not covered: handlers that need the database (it is absent in the fixture), cross-process messages from world, and the Lua quest engine.

### Charmed pets (`crates/zone/src/charm.rs`; hooks in pets.rs, spell_effects.rs, spells.rs, buffs.rs, death.rs, combat.rs, bard.rs) - upstream 57a09d4, unit-tested, not live-tested
A client's charm spell (`SpellEffect::Charm`, 22) on an NPC, from `spell_effects.cpp` (the effect, `BuffFadeByEffect`'s charm part, the tic check, `PassCharmTargetRestriction`), `spells.cpp` (the immunity, `ApplyBardPulse`, the charisma check of the first resist, the body-type target cases), `aggro.cpp` `PassCharismaCheck`, `attack.cpp` (deaths) and `mob.cpp` (`~Mob`, `SetOwnerID`). A charmed NPC is the same `Npc` with `Npc::pet` set to a `PetState` of type `CHARMED` for as long as the charm buff is on it, so everything a pet does applies to it: the side it is on for spells, follow and guard, the `/pet` commands, the owner joining the hate of whoever it fights, kill credit, the owner link of the spawn packet.
- Ported: who cannot be charmed (a client: `CANNOT_AFFECT_PC`; a caster who has a pet: `ONLY_ONE_PET`; a pet: `CANNOT_CHARM`; special ability 14; an NPC above the spell's level limit: `CANNOT_CHARM_YET`, or a resist line and hate with `Spells:CharmAggroOverLevel`), checked before the cast begins and again when it lands; the charm itself (the NPC's own detrimental buffs fade from everybody, it leaves every hate list, forgets its cast, hate and target, stops, stands, keeps its guard spot for later, `OP_Charm`, the pet buttons and buff window); the duration shortened by the resist roll and the target's charisma (`min(resist + cha / 25, 100)` percent) unless the spell cannot be resisted; the break roll of every tic (`Spells:CharmBreakCheckChance`, then a resist check with `charm_tick` and, with `Spells:CharismaCharmDuration`, the charisma bonus; spells of fixed duration with `resist_difficulty <= -600` or `no_resist` never break); the fade (the NPC is itself again at its own guard spot, whoever hated it hates the owner instead, it hates the owner alone, `OP_Charm` release; with the owner gone both sides forget); the owner dying, camping, zoning or going linkdead releases it instead of depopping it; `/pet get lost` does nothing; a charmed NPC that dies leaves no corpse and gives no experience or faction, and its spawn point starts its timer; a charmed pet is never saved with the character; a bard's charm song keeps pulsing without landing while its charm holds and takes the NPC again when it is gone.
- Not ported: NPC casters and charm on clients (a charmed client needs the client AI, which is not ported); `ModifyStatsOnCharm` (the `charm_*` columns) and `Spells:CharmDisablesSpecialAbilities`; `EVENT_CHARM_START` / `EVENT_CHARM_END`; Total Domination and the other `SE_CharmBreakChance` bonuses; `Spells:PreventFactionWarOnCharmBreak`; the target-window buff refresh; `InitialPetAggroBonus` for a charmed pet. (Mesmerise, spell fear, the owner's invisibility breaking the charm and `Spells:EvacClearCharmPet` came with the utility spell effects below.)
- Tests (`charm.rs`, 14): the charm and its packets, each refusal with its line, the run-out and the break of a tic, a fixed-duration charm, owner death and owner leaving, a buff stripped by other means, death without a corpse, `/pet get lost`, a real cast through `OP_CastSpell`, the bard song, body-type spells, and one that sends the pet into a fight through the real NPC pass and then lets the charm fade mid-fight. `fight_soak.rs` now has clients charm NPCs (three-tic charms with a 60% break check), about 230 charms per 3,000 passes among the deaths.

### Utility spell effects (`crates/zone/src`: spell_travel.rs, spell_items.rs, crowd_control.rs, invisibility.rs, dispels.rs; hooks in spell_effects.rs, buffs.rs, combat.rs, ai.rs, aggro.rs, faction.rs, pets.rs, death.rs) - upstream 57a09d4, unit-tested, not live-tested
The spell effects that are not damage, healing or a stat: travel, summoned items, crowd control, invisibility and dispels. From `spell_effects.cpp` (`SpellEffect`, `DoBuffTic`, `BuffFadeBySlot`, `BreakInvisibleSpells`, `DispelMagic`, `TryDispel`, `HarmonySpellLevelCheck`, `GetMemoryBlurChance`), `spells.cpp` (`SpellOnTarget`, `IsImmuneToSpell`, `Mesmerize`), `bonuses.cpp`, `mob.cpp` (`IsInvisible`, `CalcInvisibleLevel`, `SetInvisible`, `GetSeeInvisibleLevelFromNPCStat`), `aggro.cpp` (`PassCharismaCheck`), `attack.cpp` and `zoning.cpp`. All of it was tested in process only, with made-up spells; none of it has been cast by a real client yet.
- Travel (spell_travel.rs, 9 tests): Gate (26; a client to its bind point with the "%1 Gates." line and the fail chance of the base value, an NPC to its spawn point with `NPC:NPCHealOnGate`), GateCastersBindpoint (309; the target goes to one of the caster's bind points), GateToHomeCity (322), BindAffinity (25; a GM or anybody with `Character:BindAnywhere` anywhere, otherwise the zone must allow binding, and outside a city only the caster itself or anybody at one of the special bind spots; the bind is saved), Teleport and Teleport2 (83, 145; the spell's `teleport_zone` and coordinates, in the zone or to another zone; an NPC moves inside the zone only), Succor (88; the evacuations: the safe point in the same zone or the spell's place in another, `Spells:SuccorFailChance`, `Spells:EvacClearCharmPet`, `Spells:EvacClearAggroInSameZone`). An anti-gate buff (105) stops a gate.
- Summoned items (spell_items.rs, 4 tests): SummonItem (32) and SummonItemIntoBag (109): the item with the charges the formula gives goes to the cursor (the first of a spell is held until the next so that a bag gets its contents), a lore item the target already has is refused with its line.
- Mesmerise (crowd_control.rs, 13 tests for this and the next three): a mob with a mez buff is held like a stunned one (no melee, no cast, no movement; a cast or song under way is lost) until the buff ends or anything damages it ("%1 has been awakened by %2."); special ability 13 and a level over the spell's limit refuse it with their lines; a pet does not attack a mesmerised target and says so, when it is sent and when its target is mesmerised mid-fight.
- Spell fear: a frightened NPC runs with the fear pathing the low-health flee uses (`Combat:EnableFearPathing`) and does not swing (a rooted one fights where it stands); special ability 17, a level over the limit and client on client refuse it; every tic may break it (`Spells:FearBreakCheckChance`, then a resist check); it stops running when the last fear ends.
- Memory blur (WipeHateList, 63): with `GetMemoryBlurChance` (the spell's value, a tenth of the caster's charisma up to 15, a part for the level) the NPC forgets everybody; the blur of a mesmerise is not tried on a target that was mesmerised already; a lasting blur is tried every tic.
- The lull line (Lull 18, ChangeFrenzyRad 30, Harmony 86): the smallest aggro and assist reach a buff gives is the NPC's reach while it lasts; a client's lull "looks unaffected" on an NPC over its level limit or with special ability 31; a lull that lands earns no hate, a resisted one only when a second, charisma check is resisted as well.
- Invisibility (invisibility.rs, 11 tests): the levels a buff gives (Invisibility 12 and 314, against the undead 28 and 315, against animals 29 and 316, SeeInvis 13), the sight of an NPC type (`see_invis`, `see_invis_undead`, `see_hide`, `see_improved_hide`, a level or a chance of one, rolled when the NPC joins the zone), `IsInvisible` between any two mobs (hiding and sneaking from behind count, which the aggro scan did not check before). An NPC that cannot see a client does not aggro on it, and has no opinion of it in the faction check; a consider tells "You suspect that this being can see you."; the tracking list leaves the unseen out. The change is shown to everybody (appearance 3) and is in the spawn packet. A swing, a ranged or thrown attack, a cast (`OP_CastSpell`), an item click, an AA, a trade request, looting, a trap and any detrimental spell that touches the mob end it; the plain kinds may give way early (two in a hundred a tic, less with the caster's divination skill and level) and every kind warns in its last tics, a bard's song excepted; `Spells:AllowDoubleInvis` off refuses a second one; a charmed pet leaves an owner that goes unseen (`Pets:LivelikeBreakCharmOnInvis`).
- Dispels (dispels.rs, 7 tests): CancelMagic (27; the first buff with `nodispell` 0 that is not a discipline and that `TryDispel` overcomes: 32 in a hundred at the buff's caster level, seven more a level above, two less below, the spell's value as extra levels), DispelDetrimental and DispelBeneficial (154, 209; the first such buff that a roll of the base value in a thousand takes), Purify (291; every harmful buff in the first slots but a charm, a fear and the resurrection sicknesses); special ability 18 makes an NPC immune. A dispelled buff ends like any other (a mesmerised NPC wakes, a charm breaks).
- Not ported: fear on a client (the server would have to walk the client, which needs the client AI), so a client is never frightened; blindness; the stun that stands in for fear with `Combat:EnableFearPathing` off; `SpellEffect::IncreaseChanceMemwipe`; the War Cry immunity; see invisible from AAs (items: see the worn item spell effects); `nobuff_invisible` (the invisibility a script or Fading Memories sets without a buff) and Fading Memories itself; improved hide (Shroud of Stealth); `Spells:InvisRequiresGroup`; an NPC that is invisible to a client stays targetable; `GetCasterLevel`'s bonuses in a dispel; translocate and the group-wide confirmation boxes (`OP_Translocate`), Shadow Step, Call of the Hero and summoning a player or a corpse; the instance of a bind point. NPC casters use these effects only as far as the NPC spell AI already casts them.

### Spell and AA bonuses, client resists (`crates/zone/src/spell_bonuses.rs`, `crates/eq-formulas/src/stats.rs`; hooks in spell_effects.rs, aa.rs, combat.rs, bonuses.rs, crowd_control.rs) - upstream 57a09d4, unit-tested, not live-tested
Before this a buff changed only AC, attack, the seven stats, max HP, the mana pool, run speed and mana regeneration, and an AA rank only AC, the stats, the mana pool and max HP; a client had no resists at all (every resist check saw 0). From `bonuses.cpp` (`ApplySpellsBonuses`, `ApplyAABonuses`, the heroic resist caps of `AddItemBonuses`), `client_mods.cpp` (`CalcMR`, `CalcFR`, `CalcCR`, `CalcPR`, `CalcDR`, `CalcCorrup`, `GetMaxResist`), `attack.cpp` (`NPC::SetAttackTimer`) and `spells.cpp` (the slow part of `IsImmuneToSpell`).
- Buffs (`spell_bonuses::apply`, called for every effect of every buff by `recalculate_buffs`): melee haste and slows (AttackSpeed 11, AttackSpeed2 98, AttackSpeed3 119, the inhibit melee slow 371: the best haste of a kind, a slow wins over a haste, an NPC's `npc_types.slow_mitigation` takes its percentage of a slow), the resists (46-50, ResistAll 111, corruption 370) and the stat and resist caps (RaiseStatCap 262), AllStats (159), percent max HP (214), the endurance pool (190), archery (110), the melee chances (critical hit 169 and crippling blow 171, avoid 172, riposte 173, dodge 174, parry 175, dual wield 176, double attack 177, triple attack 364, hit chance 184, accuracy 216, strikethrough 196 / 292, block 188, shield block 320, block behind 222, two hand blunt block 405, critical damage 330 / 496), the resist chances (spells 180, fear 181, Fearless 102, by effect 378), the HP, mana and endurance percentage caps (408-410), slay undead (219), finishing blow (278, 440), the berserk state (43), Frenzied Devastation (212), and the few others `StatBonuses` has a field for. The value is `CalcSpellEffectValue` with the buff's instrument mod now (a bard's song scales), not the bare formula.
- AA ranks (`spell_bonuses::apply_aa`, used by `AaData::calc_bonuses`): the same effects, summed over the ranks where a buff keeps the best.
- Attack timers: a client's swing delay is worked out again whenever its buffs change (`Mob::CalcBonuses` ends with `SetAttackTimer`), an NPC's on every pass of its fight; the new delay counts from the next swing.
- An NPC with special ability 12 takes no spell with AttackSpeed in it ("Your target is immune to changes in its attack speed.", hate for the try).
- Client resists (`Formulas::client_resists`): the race base, the class and level part, the Drakkin heritage, plus the item, buff and AA bonuses, at least 1 (corruption has no floor), at most `GetMaxResist` (500, five more a level over 65) plus the cap bonuses; items add their resists (they were collected and never read) and their heroic resists to the caps. An NPC's resists are its own plus what its buffs add or take.
- Not ported: the bonuses nothing reads yet (heal rate from buffs, XP rate; the melee and hate bonuses, and death save, divine save, spell on death and reflect came later, see below), the `npc_spells_effects` table (`ApplyAISpellEffects`), `NegateSpellEffect`, the HP and endurance regeneration bonuses (a regeneration buff heals on its tic instead, as before), the resists shown by GM commands.
- Tests (`spell_bonuses.rs`, 11): each rule of the table (haste kinds, slow over haste, mitigation, immunity, caps, pairs), AA ranks adding up, and on a zone: a haste buff shortening a client's swing delay and fading, a slow lengthening a fighting NPC's delay by what it does not mitigate, the immune NPC, resist buffs and debuffs on a client (floor and cap) and an NPC.

### Spell aggro and the effects that act as a spell lands (`crates/zone/src/spell_aggro.rs`, `crates/zone/src/spell_instant.rs`; hooks in spell_effects.rs, death.rs, spell_data.rs) - upstream 57a09d4, unit-tested, not live-tested
Before this a detrimental spell earned `bonushate + 1` as it landed and its damage as hate, a heal or a buff earned nothing, and the effects below did nothing. From `aggro.cpp` (`CheckAggroAmount`, `CheckHealAggroAmount`), `entity.cpp` (`AddHealAggro`), `spells.cpp` (`SpellOnTarget`), `attack.cpp` (`CommonDamage`) and `spell_effects.cpp` (`SpellEffect`, `DoBuffTic`).
- Hate of a detrimental spell on an NPC, landed or resisted (`spell_aggro::aggro_amount`): the damage of its formula at the caster's level; a "default" amount (25, a fifteenth of the target's max health from 390 hit points, 1200 from 18000) for a snare, a slow, an AC debuff, stun, blind, mez, charm, fear, spin, amnesia, silence and destroy; 10 for root, ATK, stat and resist debuffs and the bard area DoT; 50 for resist all, 70 for all stats; twice the caster's level for the melee chance, mitigation and damage shield effects and Harmony; twice the mana or endurance drained; 50 for a dispel while the target hates the caster by less than 100. `Aggro:BardAggroCap` for songs, `HateAdded` replaces the sum (may be negative), `Aggro:PetSpellAggroMod` for a pet, `Aggro:SpellAggroMod` for the first hate, then `bonushate` and InstantHate / ReduceHate as they are. `field198` (no detrimental aggro) earns 0. An amount of 0 or less puts nobody on the hate list: it moves the hate the NPC already has for the caster, never under 1.
- Damage counts on the hate list as damage only (`AddToHateList(attacker, 0, damage)`), a tick of a DoT adds its base amount as hate; neither while the caster feigns death.
- Heal aggro (`spell_aggro::heal_aggro_amount`, `add_heal_aggro`): a beneficial spell of a player or a player's pet earns hate from each NPC that hates the one it lands on (not frightened NPCs, not pets), on a 50% witness roll; a stunned or mesmerised NPC by a quarter. Two thirds of what a heal can heal (no more than the target lacks; at most 1500 on a target over level 50, 800 otherwise; 1 on a full target), twice a rune's strength, 10 for a heal over time, 9 for any other beneficial buff (2 for a song).
- Lifetaps (`lifetap_heal`, in `apply_damage`): a spell of target type Tap or TargetAETap (and Ancient Lifebane) heals its caster by the damage done, direct or by tick, through the healing focus and criticals when `Spells:CompoundLifetapHeals`; those near see "<caster> beams a smile at <target>".
- PercentalHeal 147 (a part of the target's max health, the spell's max as cap, harm when negative), CompleteHeal 101 (7500 a point), CurrentEndurance 189 and CurrentEnduranceOnce 198 (clients).
- Mana: a bard gets none from an effect, good or bad; a mana tap (CurrentMana on a Tap target) gives the caster what it takes, and takes nothing from a pure melee class.
- Counters and cures (35 disease, 36 poison, 116 curse, 369 corruption): a buff starts with the counters of its spell (`CalculateCounters`; they were loaded, saved and sent but never set), a cure takes its amount from the target's buffs of that kind in slot order: a buff with no more counters than are left fades and the caster reads "You have cured your target of <spell>!", a larger one keeps the rest.
- Hate 192 (as it lands when it is no buff, on every tick when it is one), AddHatePct 455, InterruptCasting 343 (a roll of its base as it lands, and on each tick of a buff unless the spell being cast can be cast sitting), Taunt 199 (`Mob::Taunt` from a spell: base as the chance, limit as bonus hate).
- Not ported: the proc cap of `CheckAggroAmount` (no caller says that a spell is a proc), `ResourceTap` on DoT ticks, the interrupt packets for an NPC whose cast is stopped by 343, rest timer sharing between healer and healed. (The hate focus, `CastOnCurer` / `CastOnCure`, BalanceHP / BalanceMana / Health_Transfer and the percent mana and endurance effects came later: "Pools" below.)
- Behaviour change to know: a detrimental spell with no effect of the list above and no `HateAdded` / `bonushate` no longer puts its caster on the hate list (it earned 1 before), as upstream.
- Tests (`spell_aggro.rs` 6, `spell_instant.rs` 12): the tables of both amounts (defaults by health, overrides, dispels, songs, pets, caps), and on a zone: hate of a snare, a nuke, `HateAdded` up and down, a resisted nuke, DoT ticks with and without a feigned caster, heal aggro with a scripted witness roll and a mesmerised NPC, percent and complete heals, endurance, the bard rule, the mana tap, the lifetap and its emote, cures by kind, the hate effects and their tick, the interrupt roll, the spell taunt.

### Spell states and summons (`crates/zone/src/spell_states.rs`; hooks in spell_effects.rs, buffs.rs, death.rs, combat.rs, special_attacks.rs, spells.rs, item_use.rs, npc_spells.rs) - upstream 57a09d4, unit-tested, not live-tested
Before this Divine Aura, Silence, Amnesia, Blind, Levitate, Shadow Step, Call of the Hero and Summon Corpse were buffs (or spells) that did nothing. From `spell_effects.cpp` (`SpellEffect`, `BuffFadeBySlot`), `spells.cpp` (`CastSpell`, `SpellOnTarget`), `attack.cpp` (`CommonDamage`, `Client::Attack`, `NPC::Attack`), `hate_list.cpp` (`GetMobWithMostHateOnList`), `corpse.cpp` (`Corpse::Summon`).
- Divine Aura 40 (`Buffs::divine_aura`): takes no damage, melee or spell or tick (but Cazic Touch and the spells that can be cast sitting); no spell of another lands ("Your spell <name> has failed to land on <target> because they are invulnerable."), of their own only those that can be cast sitting; a player cannot attack ("You can't attack while invulnerable!", a GM can), use a combat ability or a ranged attack, or cast (gem, AA, item click) anything but a spell that can be cast sitting; an NPC under it neither swings nor casts. With `Aggro:SmartAggroList` an NPC turns to somebody else on its hate list when its target is under Divine Aura, mesmerised or frightened, and keeps them only when nobody else is there.
- Silence 96 and Amnesia 191 (`Buffs::silenced`, `amnesia`): a silenced player's cast is refused with "You *CANNOT* cast spells, you have been silenced!" (not a discipline), one with amnesia cannot use a discipline (the message is there; disciplines themselves are not ported); a silenced NPC does not cast.
- Levitate 57: the fly mode goes to everybody else as the spell lands (levitating, or levitating while running with limit 1), and back to the ground for everybody when the last levitation buff fades; a gem cast of a levitation spell is refused in a zone that forbids it ("You have entered an area where levitation effects do not function.").
- Blind 20: `Buffs::blind`, and the cure (an instant beneficial spell with the effect takes the first blinding buff it can dispel).
- Shadow Step 42 sends an NPC home (`Gate`); a player's own is the client's business.
- Call of the Hero (SummonPC 82): a player of the caster's group is moved to the caster ("You have been summoned!"), and leaves its aggro behind from `Spells:CallOfTheHeroAggroClearDist` away (0 = always); not in the group: "You must first target a group member."; on an NPC: "This spell can only be cast on players.". An NPC's summon in melee range does nothing without `Combat:SummonMeleeRange`.
- Summon Corpse 91: the corpse of the player the one it lands on targets (their own without a target) comes to them, when the owner is in a group or is the one asking and is no higher in level than the spell's value ("Summoning your corpse.", "Summoning <name>'s corpse.", "You cannot sense any corpses for this PC in this zone.", "This spell only works on people who are level N and under.").
- Not ported: a blind NPC's wandering (`CalculateNewFearpoint`'s blind branch, the blind checks of the AI), a song pulsing under Divine Aura, no procs under Divine Aura, the Touch of the Divine duration reset, raids in the group checks, levitation stripped on entering a zone that forbids it and re-sent on zoning in, SummonCorpseZone, WaterBreathing (nothing to do on the server). A GM's invulnerability flag keeps what it did (damage and detrimental spells; upstream refuses every spell).
- Tests (`spell_states.rs`, 8): Divine Aura against nukes, debuffs, ticks, Cazic Touch, own and friendly heals, attack and cast refusal, the GM exception and the fade; an NPC under it; silence and amnesia with a spell and a discipline; the fly mode packets; Call of the Hero in and out of the group, near and far, on an NPC; Summon Corpse (none, own, ungrouped target, grouped target, level); blind and its cure; Shadow Step on an NPC; the hate target choice.

### Melee and hate bonuses of buffs and AA ranks (`crates/zone/src/melee_bonuses.rs`; hooks in combat.rs, special_attacks.rs, death.rs, procs.rs, aggro.rs, spell_effects.rs, aa.rs, buffs.rs) - upstream 57a09d4, unit-tested, not live-tested

- The bonuses `StatBonuses` has no field for are kept per mob in `MeleeBonuses` (`Buffs::melee` for the buffs, `ClientAa::melee` for the AA ranks): a buff keeps the best where upstream does, the ranks of an AA add up. The per-skill ones hold only the skills that have a bonus, so the structure the formulas copy for every swing did not grow.
- Damage modifiers 185 / 459 / 482 (`GetMeleeDamageMod_SE`, at least -100) and the minimum damage modifier 186 (`GetMeleeMinDamageMod_SE`, buffs only), applied where `CommonOutgoingHitSuccess` does: after the damage table and before the critical hit. `ApplyMeleeDamageMods` came with it: a player who is a warrior takes 5% less melee damage, and the melee mitigation 168 of a player's buffs and AAs counts. The shielding of a player's items is taken off the minimum damage of a hit.
- Skill damage taken 197 joins the script's modifier (`GetSkillDmgTaken`, the sum at least -100) and is now applied to special attacks and NPC archery as well (it was read for plain swings only).
- Hundred hands 182 in the attack timers of clients and NPCs (`Spells:Jun182014HundredHandsRevamp` picks the reading).
- Stun resist 195 (and the items' stun resist, which had no reader): a spell's stun can be shaken off ("You shake off the stun effect!"). New with it, the stun of `CommonDamage`: a bash, or the kick of a warrior of `Combat:PCKickStunLevel` / `NPCKickStunLevel`, that does damage stuns for `Combat:StunDuration` unless the save roll, the frontal stun resist 293, the stun resist, a stun immunity or the frontal stun immunity of the race or class (`Combat:FrontalStunImmunityRaces` / `Classes`, the two NPC rules) stops it; a bash that cannot stun can still stop a cast (not the spells 859 to 1023).
- Proc chance 200 in `TryWeaponProc`; the extra attacks 266 / 498 / 499 after a double attack and the flurry 279 after a triple attack in the client's rounds ("You unleash a flurry of attacks."); melee lifetap 178 and vampirism 45 after each swing (`MeleeLifeTap`); the hate modifier 114 in the three places hate is added (melee, spells, the aggro list), only for one who is on the list already, as upstream.
- Not ported: `StunBashChance`, the positional damage modifiers, `DoubleMeleeRound`, the backstab and frenzy minimum caps of `CommonOutgoingHitSuccess`, the archery halving and bonuses there, the heroic strength and dexterity damage, the stun of an NPC that hits a moving player from behind (`Combat:StunChance`), the "is stunned after being bashed" messages of `Combat:ClientStunMessage`, the pet flurry and pet rampage bonuses.

### Worn item spell effects (`crates/zone/src/worn_effects.rs`; hooks in bonuses.rs, vitals.rs, combat.rs, combat_data.rs, melee_bonuses.rs, invisibility.rs) - upstream 57a09d4, unit-tested, not live-tested

- The latent spell of a worn item (`Worn.Effect` with the worn type 2, the item's and its augments', tribute items included) counts as item bonuses, as `AddItemBonuses` does with `ApplySpellsBonuses`: the effect values are worked out with the item's worn level as the caster level. `ItemBonuses` collects the spells behind the same checks as the item's stats (class, race, required level); `Client::calc_bonuses` resolves them against the spell table, which the combat data now shares with the server (`CombatData::spells`, set at boot and on a spell reload).
- What reads them: every effect the buff bonuses have a case for goes into the item bonuses of the formulas' mob (haste, the stats and their caps, resists, AC and attack, the melee chances, max HP, mana and endurance); the melee and hate bonuses of the batch above (`Server::melee_bonus` adds the items' part); HP, mana and endurance regeneration (a positive `CurrentHP`, `CurrentMana`, `CurrentEndurance`) in the regeneration formulas; see invisible in a client's sight.
- Not ported: `Spells:AdditiveBonusWornType` (the additive reading and `AdditiveWornBonuses` for other worn types), the worn focus rules (`UseAdditiveFocusFromWornSlot`), a worn damage shield or spell damage shield, worn mitigation runes, weapon stances, an NPC's worn effects (`NPC::CalcItemBonuses`), the caps upstream puts on the item regeneration (`CalcHPRegenCap` and the others are not applied to item regeneration here), ultravision, water breathing and the other effects the client works out for itself.

### Saves and reflection (`crates/zone/src/spell_saves.rs`; hooks in death.rs, spell_effects.rs, spell_crit.rs, worn_effects.rs) - upstream 57a09d4, unit-tested, not live-tested

- `TryDeathSave` (DeathSave 150: Death Pact, Divine Intervention): a hit that takes a mob's hit points from 16 percent or more to under it rolls `((CHA * Spells:DeathSaveCharismaMod) + 1) / 10` (95 at most) for a heal of 300 or `Spells:DivineInterventionHeal`, plus the effect's own heal from its level limit, no more than the missing hit points; the gods' line to the client and the Death Pact / Divine Intervention line to those within 200. When the roll fails, a second one gives the Unfailing Divinity percent of the heal (effect 277 of the buff's caster, from AA ranks, worn items and buffs, kept in the buff's `ExtraDIChance` when it lands). The buff fades either way.
- `TryDivineSave` (DivineSave 232): a hit that would kill rolls the summed chance of AA ranks, worn items and buffs; the mob stays at 1 hit point, the buffs with the effect fade, and the spells the effect names and Touch of the Divine (4789) land on it. For clients and NPCs.
- `TrySpellOnDeath` (SpellOnDeath 361): before a mob dies, each spell of its AA ranks, worn items and buffs is cast on its chance (12 of the AA ranks, 6 of the buffs and of the items, as the upstream loops). Here they are cast while the mob still stands, then it dies whatever the spells did. A mob whose own spell on death hurts it does not start the saves again.
- Reflect (158) in `SpellOnTarget`, before the resist check: a detrimental spell with the `reflectable` field, on a target with a reflect chance from buffs (the best chance, with its resist modifier and damage percent), AA ranks or worn items, under `Spells:ReflectType`; the sources roll in that order. The message goes to those within `Range:SpellMessages` of the caster (`Spells:ReflectMessagesClose`), the spell lands on its caster with the target as caster, a resist adjustment loses the reflect's modifier, and a reflected spell is not reflected again. Its direct damage is the damage percent of the spell's base damage, less the reflecting player's item spell damage, without their focus (`GetActReflectedSpellDamage`).
- Kept from the C++: the counted hits of a reflect (`NumHit::ReflectSpell`) are taken from the caster's buffs, not from the buffs of who reflects.
- Not ported: `Spells:AdditiveBonusWornType` for the worn effects, an NPC's spell focus and spell scale in the damage of a spell it reflects, `Spells:AllowExtraDmgSkill`.

### Pools: balance, burn, drain and transfer effects, cast on cure, the hate focus (`crates/zone/src/spell_pools.rs`; hooks in spell_effects.rs, spells.rs, npc_spells.rs, spell_instant.rs, spell_mods.rs, spell_aggro.rs, spell_crit.rs) - upstream 57a09d4, unit-tested, not live-tested

- BalanceHP 153 and BalanceMana 187 (`Group::BalanceHP` / `BalanceMana`, and the raid group when the caster is in one): what the members within the spell's range (200 without one) lack, each no more than the limit, is raised by the penalty and split evenly; nobody is left under 1. Members without mana do not count in the mana split.
- ManaBurn 350 (the caster's mana, up to the base, at the limit's tenths a point: damage for a detrimental spell, else a heal), HealGroupFromMana 400 (`Group::HealGroup`: an even share for the group in range, all of it for a caster without a group), ManaDrainWithDmg 401 and EndDrainWithDmg 402 (the target loses the pool and is hurt by what it lost), Instant_Mana_Pct 522 and Instant_Endurance_Pct 523.
- Health_Transfer 509 (Lifeburn, Act of Valor): the limit's tenths of a percent of the caster's most hit points as damage or a heal on each target; `ApplyHealthTransferDamage` when the cast is done (a client's cast, `spell_finished`, an NPC's cast) leaves the caster with its full hit points less the base's part, or dead.
- `CastOnCurer` 386 / `CastOnCure` 387: when a cure takes the last counters of a buff, the buff's spells land on who cured it and on the cured.
- The hate focus (`focusSpellHateMod`, effect 130) of items, buffs and AA ranks is added to `Aggro:SpellAggroMod` in `CheckAggroAmount` (the first hate only, as upstream) and `CheckHealAggroAmount`; the heal rate (120) of worn items counts next to the buffs' and the AA ranks'.
- Not ported: an NPC's mana is not tracked, so ManaBurn from an NPC caster and a mana drain or mana percent on an NPC do nothing; Health_Transfer's part for a bard pulse.

### Spells that cast other spells: on landing, on fade, on a kill (`crates/zone/src/spell_triggers.rs`; hooks in spell_effects.rs, spell_mods.rs, death.rs, spell_saves.rs, spells.rs) - upstream 57a09d4, unit-tested, not live-tested

- On landing (`SpellEffect`): ApplyEffect 374 and Trigger_Spell_Non_Item 475 (not from an item's click) roll the base as a chance and cast the limit's spell on the target; SpellTrigger 340 and Chance_Best_in_Spell_Grp 469 go through `TrySpellTrigger` (chances that add up to 100 share one roll and one of them is cast, else each rolls for itself, and after the first cast the spell's other 340 / 469 effects are skipped); Trigger_Best_in_Spell_Grp 470 and 469 cast the caster's scribed spell of the highest rank in the spell group (`GetHighestScribedSpellinSpellGroup`), nothing for a caster that is not a client or has none scribed.
- On fade: a buff that runs out (not one that is dispelled, clicked off or overwritten) casts the spells of its CastOnFadeEffect 289, CastOnFadeEffectAlways 373 and CastOnFadeEffectNPC 377 on its mob (`BuffFadeBySlot` at 0 tics); a buff whose rune or counted hits are used up casts the first of its 373 / CastonRuneFadeEffect 333 (`TryFadeEffect`), and one whose counted hits are used up its CastOnNumHitFade 406 first (`CastOnNumHitFade`). These are cast when the hit or the landing that used them up is done.
- On a kill (`TrySpellOnKill`): Proc_On_Spell_Kill_Shot 365 of the killing spell (the kill at least of the level in max), and ProcOnKillShot 360 of AA ranks (the kill no more than 15 levels under the killer), worn items and buffs, cast on the killer. Called as `NPC::Death` does: where the experience is given when the killer or its owner shares it (the raid, the group, or alone on a kill that is not gray), again at the end, and once more for an NPC or an NPC's pet; and for an NPC that kills a player.
- Deviation: a spell triggered while a triggered spell is landing is cast when that one is done, not in its middle (upstream recurses; a chain here cannot grow the stack), and a chain stops after 16 spells (upstream has no end for a spell that triggers itself).
- Not ported: Trigger_Spell_Non_Item's "not from a proc" side (no caller says that a spell is a proc). The requirement triggers (442 / 443) are with the spell restrictions below.

### What a finished cast sets off: sympathetic procs, twincast, trigger on cast (`crates/zone/src/spell_cast_procs.rs`; focus kinds in spell_mods.rs, hooks in spells.rs and npc_spells.rs) - upstream 57a09d4, unit-tested, not live-tested

- After a cast has landed (`CastedSpellFinished`; not an instant AA's `SpellFinished`, not a bard pulse), in upstream's order: `TrySympatheticProc` (clients), `TryTwincast`, `TryTriggerOnCastFocusEffect`. As upstream, what they cast lands on the caster's current target, not on the target the cast began on.
- SympatheticProc 383: every focus of the worn items, their augments and the buffs that allows the spell rolls `GetSympatheticProcChances` (`Spells:AvgSpellProcsPerMinute`, the focus's rate, the item's proc rate, more for a longer cast), one of those that passed is picked, and its proc lands on the target when it is of the cast's kind (beneficial or detrimental), else on the caster. The focus buff counts a hit.
- FcTwincast 399: a client's focus (the best item, the best buff and the best AA rank, added up) is the chance that the spell is cast again ("You twincast ..."); an NPC rolls each of its twincast buffs. Never for a spell with TwinCastBlocker 39. The buff that gave the focus counts a hit.
- TriggerOnCast 339: each focus of the worn items, the buffs (which count a hit) and the AA ranks that allows the spell rolls its base and casts its limit's spell on the caster's target, or on the caster when there is none and the spell needs none; not for a cast of the focus or of the proc itself, not for a bard song.
- `Server::focus_sources` gives the worn focus spells, the buffs and the AA ranks of a caster to `focus_effect` and to these three.
- Not ported: a sympathetic proc from an AA rank (upstream reads the proc spell where it wants the focus, so it never fires), bots and mercs. (The hits of the other focus buffs came later: see "The hit counters of buffs".)

### Spell restrictions and the requirement triggers (`crates/zone/src/cast_restriction.rs`, tables in `cast_restriction/data.rs`; hooks in spells.rs, npc_spells.rs, spell_effects.rs, death.rs) - upstream 57a09d4, unit-tested, not live-tested

- `Mob::PassCastRestriction`: the ids of `enum SpellRestriction` (body types, races, classes, level bands, hit point, mana and endurance bands, pets on the hate list, buffs of a spell group, in or out of combat, raid target, on a horse ...). The switch, the enum and the lines of `Mob::SendCastRestrictionMessage` are transcribed from the C++ by a script (151 cases, 242 lines); the nine cases it does not transcribe and the ranges after the switch (pets 221-240, hit points 501-519, body types from 600, races from 10000) are written by hand. As upstream, an id it does not know fails, the ids upstream does not check (stances, expansions, achievements) pass, and "level above 34" passes under 34.
- A spell's `caster_requirement_id` (spells_new `field220`): a client's cast does not begin and the client is told why (`DoCastingChecksOnCaster`); an NPC does not pick the spell.
- A spell's `cast_restriction` (spells_new `CastRestriction`): checked on the target when a client begins a cast (not for the spells around the caster, on a ring or in a beam) and on every mob the spell is about to land on (`DoCastingChecksOnTarget` in `SpellOnTarget`), with the line for the caster.
- The limit of a CurrentHP 0 / CurrentHPOnce 79 effect is a restriction on the mob it lands on: the effect is skipped without a word when the mob does not meet it, as it lands and on each tick of a lasting one.
- TriggerOnReqTarget 442 / TriggerOnReqCaster 443 (`TryTriggerOnCastRequirement`): a buff with one fades and casts the base's spell on its mob once the mob meets the limit's restriction. Looked at when the mob takes damage, when a spell that takes mana or endurance has landed on it (and on the caster of a mana burn or mana tap), and when a client's own cast has spent its mana.
- Deviation: the buff fades before its spell is cast (upstream casts first, so a spell that hurts its own mob would set the same buff off again).
- Not ported: the look at the requirement triggers when a pet joins the hate list, after a fizzle, after the mana a melee hit takes with ManaAbsorbPercentDamage (the look at the end of the same hit covers it) and after a discipline's endurance upkeep; an NPC's shield for IS_OFF_HAND_EQUIPPED (only its dual wield skill is read); a swarm pet counts as a pet on the hate list only when it is a pet here; the discipline wording of the caster's line (no caller casts a discipline through these checks).

### The hit counters of buffs (`Mob::CheckNumHitsRemaining`; `crates/zone/src/spell_mods.rs`, hooks in death.rs, combat.rs, spell_effects.rs, spells.rs, spell_crit.rs, procs.rs, client_packet.rs) - upstream 57a09d4, unit-tested, not live-tested

- A buff of a spell with `numhits` counts down hits of the kind in its `numhitstype`; at none left it fades and casts the spells of its fade (CastOnNumHitFade 406, then the first fade effect), and until then a client is shown the new count (`Client::SendBuffNumHitPacket`, OP_BuffCreate for the one buff). All eleven kinds are counted now:
  - 1 IncomingHitAttempts / 2 OutgoingHitAttempts: every melee swing that reaches `CommonDamage`, hit or miss, on the defender and on the attacker (also a swing that Divine Aura takes).
  - 5 OutgoingHitSuccess: on the attacker, for a swing that does damage after mitigation (`CommonOutgoingHitSuccess`). 6 IncomingHitSuccess: on the defender, for melee damage above 0.
  - 3 IncomingSpells / 4 OutgoingSpells: a detrimental spell that landed or was resisted, on its target and on its caster.
  - 7 MatchingSpells: the buff that gave a focus, each time the focus is used and not on a buff tick: damage and heal as the spell lands on each target, hate when the spell's aggro is worked out, cast time when a cast begins, range and mana cost when it ends, duration for each buff it lands (and the twincast, trigger-on-cast and sympathetic buffs as before).
  - 8 IncomingDamage, 9 ReflectSpell, 10 and 11 the procs: as before; all of them now go through one function, so a proc buff's fade casts its fade spells too.
- Fix: a missed swing no longer counts as an incoming hit success.
- Deviation: the buff behind a cast time, range, mana cost or duration focus is picked again at the point of use, as the largest value without a roll (upstream counts the buff it picked while it worked out the value; with `Spells:LiveLikeFocusEffects` off that can be another buff of the same kind).
- Not ported: the count shown to a bot's owner. (An NPC's focus from its buffs came with the next section.)

### The focus effects in spell damage and healing (`crates/zone/src/spell_crit.rs`, focus kinds in spell_mods.rs; `npc_types.rs`, `npc_stats.rs`) - upstream 57a09d4, unit-tested, not live-tested

- `GetActSpellDamage`, `GetActDoTDamage` and `GetActSpellHealing` read the focus kinds they read upstream, from worn items, buffs and AA ranks:
  - the caster's: ImprovedDamage 124 and ImprovedDamage2 461 (two kinds now, added up; they were one kind that took the better of the two), FcDamagePctCrit 302 and Fc_Amplify_Mod 507 (percents a critical multiplies), FcDamageAmt 286, FcDamageAmt2 462, Fc_Amplify_Amt 508 (flat), FcDamageAmtCrit 303 (flat, multiplied by a critical); for heals ImprovedHeal 125 and 507, FcHealAmtCrit 396 before the critical, FcHealAmt 392 and 508 after it.
  - those of the mob the spell lands on (`target->GetFocusEffect(type, spell, caster)`): its vulnerability, FcSpellVulnerability 296 and Fc_Spell_Damage_Pct_IncomingPC 483 (`GetVulnerability`, not under -99 percent), the flat FcDamageAmtIncoming 297 and Fc_Spell_Damage_Amt_IncomingPC 484, and for a direct heal FcHealPctIncoming 393, FcHealPctCritIncoming 395 and FcHealAmtIncoming 394. So a debuff that makes an NPC take more spell damage works.
  - A DoT tick takes the same percents, and its flat amounts are split over the spell's ticks (`Spells:DOTBonusDamageSplitOverDuration`, on by default); a HoT's item heal amount likewise (`Spells:HOTBonusHealingSplitOverDuration`). On a tick no focus buff counts a hit.
- `NPC::GetFocusEffect`: an NPC reads focus from its buffs (`Spells:NPC_UseFocusFromSpells`), as caster and as target.
- An NPC's `npc_types.spellscale` and `healscale` scale the damage and the healing of what it casts; `ModifyNPCStat` sets them.
- The focus sources of a mob are gathered once for the kinds of one hit (`focus_sources_of`, `focus_from`).
- Not ported: the innate vulnerability of an NPC (`Vulnerability_Mod`: quest calls and `npc_spells_effects`), an NPC's `SpellFocusDMG` / `SpellFocusHeal` (set by quests), an NPC's focus from its items (`Spells:NPC_UseFocusFromItems`, off by default), `Spells:AllowExtraDmgSkill`, `Spells:DOTsScaleWithSpellDmg`, `override_crit_chance`, the decay effects (433-435), the limits Ff_Same_Caster and Ff_CasterClass that read the caster of an incoming spell (and the other limits listed in the focus section above). (The focus kinds of casting itself came next.)

### The focus effects of casting (`crates/zone/src/spell_mods.rs`; hooks in spells.rs, spell_effects.rs) - upstream 57a09d4, unit-tested, not live-tested

- The caster's `Mob` for a cast (`spell_mob_for`) carries every focus input the formulas already read, for clients and for NPCs with buffs: with the cast time percent, duration percent, range and mana cost of before, now Fc_CastTimeMod2 500 (a percent beyond the 50 percent cap of the haste focus) and Fc_CastTimeAmt 501 (milliseconds off), SpellDurationIncByTic 287 (ticks added to a buff), SpellResistReduction 126 (`focusResistRate`: twice its value off the resist check) and FcBaseEffects 413 (a percent more of the instant effects, not for a bard).
- Fc_ResistIncoming 510: the focus of the mob a spell lands on, taken off the resist check against it.
- ReduceReagentCost 131: a client's cast that passes the focus's roll needs and uses no reagents.
- The buffs behind these count a hit where upstream asks for the focus: cast time when the cast begins, the duration ones for each buff landed, the resist ones for each resist check, the reagent one for a cast of a spell with reagents.
- Deviations: the base effects buff counts one hit for each mob the spell lands on (upstream: one for each effect value worked out); the reagent focus rolls only when there is a focus (upstream rolls a chance of 0 too, so the sequence of random numbers differs).
- Not ported: ReduceReuseTimer 310 (`focusReduceRecastTime`: the client is told through the spell gem packet a cast ends with, which is not sent here), FcMute 357, FcStunTimeMod 133, FcLimitUse 420 / FcIncreaseNumHits 421, BlockNextSpellFocus, Fc_Cast_Spell_On_Land 481, PetPowerIncrease 167 and SwarmPetDuration 398, FcTimerRefresh / FcTimerLockout; the focus limits that are still missing (LimitCombatSkills, LimitUseMin / LimitUseType, LimitSpellClass / Subclass, the Ff_ limits, FFItemClass, CastonFocusEffect).

### Bug hunt: GM commands, a fight to the death, review of world messages and scripts
Each fix has a test that fails without it, except where noted.
- `fuzz.rs` `the_gm_commands_survive_hostile_arguments`: a status 255 GM runs every command of the table with hostile arguments (the words of the command's own description, extreme numbers, bytes over 0x7f, item links) with itself, another client, an NPC, a corpse or nothing targeted. 2 million commands over 40 seeds were clean after one fix: `#summonitem`/`#giveitem` cut the link body as text, and a byte over 0x7f in it stopped the zone.
- `fight_soak.rs` `a_fight_to_the_death` (`SOAK_TICKS`, `SOAK_SEEDS`): 12 clients, their casting pets and 200 NPCs with nukes and defensive procs kill each other through the real loop. A dead client's id goes to its corpse and a dead NPC leaves the list at once; code that went on with the old id stopped the zone in two places: the attack tick after a defensive proc killed the attacker (`combat.rs`), and the NPC spell pass after a pet's nuke killed an NPC later in the same pass (`npc_spells.rs`). Hardened without a test: `process_client_spells`, the two LDoN chest handlers after a trap.
- Messages from world (a zone has no check on what world sends, and a panic in a handler ends the process): the shared-task update named an activity the task does not have (index past the definition); a voice macro from a name with a letter over 0x7f was cut past its end; a guild permission update with a rank that is none of the eight shifted by a negative count (debug) or set another rank's bit (release), and the same in the client's `OP_GuildUpdate`; a group follow from another zone into a full group was written to the database and told to world although the group took nobody; a bazaar purchase with a count over 31 bits passed the stock check (no test: the handler needs the database). Overflow only in debug builds: the cereal member list length, a task count of i32::MAX, the adventure loot count, the group id counter.
- Lua: every `GetClientList`/`GetNPCList`/`GetCorpseList`/`GetMobList`/`GetHateList` leaked its table (the iterator held a handle to the table it sits on); mlua has about 8000 handles on LuaJIT, so after that many calls every quest call panicked and the scripts were off until the zone restarted. `eq.seconds` overflowed on a long number. Debug only: the sum of `TakeMoneyFromPP` amounts, `TakeMoneyFromPP` of i64::MIN, `PauseWandering` on grid i32::MIN.
- world: a shared-task invitation was never withdrawn when the invited player left the zone, so the player could not be invited again while the task lived. Fixed vs C++: `OP_CharacterCreate` checks that the reserved name's row belongs to the account and uses the reservation once (a second create on the same connection replaced the character of that name, whoever owned it); the assertion in `tests/client_flow.rs` needs a database and has not run.
- ucs: `join :password` makes a channel without a name, and leaving skipped it, so the member and the channel stayed for good.
- loginserver: the health check logged in at 127.0.0.1 whatever `general.bind_address` says; bound to one interface nothing answered there and the probe ended the process.
- Read and clean: `eq-stream`, the merchant buy and sell handlers, the quest timer bookkeeping, the rest of the world-message handlers of the zone, the zone side of the Lua API (fuzzed against a mock host: every `eq.*` function and the methods of 25 object kinds).
- Open: `account_roster` does not filter deleted characters, no cap on name reservations per account, `handle_random_name` loops on an empty `name_filter` row (all as upstream). The loginserver's world-facing messages (`OP_USER_TO_WORLD_RESP` and the world account check) were not reviewed to the end.

### Zone review fixes (fix/review-1)
Fixed after the independent zone review, each with a test that sends the hostile input: `OP_RezzAnswer` answers only the server-side pending rez (spell, place and corpse from the offer, the rez-complete is built by the server and finds the corpse by database id); `OP_AcceptNewTask` only for an offered task, from that NPC, within 60 units, with the level, one-time and duplicate-quest checks; `OP_GuildCreate` follows `Guild:PlayerCreationAllowed/RequiredStatus/Level/Time/Limit` and the letters-only name rule; a ground spawn gives one item per respawn and `OP_ClickObject` needs the client within `Range:MaxDistanceToClickDoors`; `OP_GroupFollow` needs an open invite (and a leaderless invite is refused); guild invite/promote/remove only act downwards from the actor's rank (`may_set_rank`); a removed client's id leaves `Object::user` and the queued script actions; `OP_ClickDoor` scripts and teleport doors need the client in range and a handling script ends the click; coin and items of an open NPC trade return on disconnect, zone change and death; a panicking write-behind job is caught and logged (shard and `flush` survive); players cannot attack a player's pet; the corpse rows are written after the owner's queued character saves (`flush`); loot slot 0xFFFF and non-Merchant-class NPCs are refused.
Left open (low): a hand-in works from any distance (`trade.rs`, as upstream); a lore duplicate in the bank is not swapped for the ground spawn's item; guild delete still lets a GM-admin delete a guild they belong to and does not check the guild bank; the write-behind queue is unbounded and in memory only (a crash drops queued saves; cross-character changes are not ordered against each other); the tradeskill container a client names is not checked against the one it opened; a subcommand status row replaces its parent's check (as upstream); NPC AI slice 2 was not compared line by line.

**Round 2 (fix/zone-loop2).** Deviation from the C++ (synchronous saves), and why: a handler that awaits MySQL stalls every client
(each commit is an fsync, 30-60 ms under load). **Crash window:** a crash or kill of the zone process loses the jobs still queued
(normally a few ms of saves, more while MySQL is slow); a clean shutdown (`flush_all`), a camp/logout (the reply waits for the
character's jobs, signalled back to the loop by an event), a client drop, a zone change and the zone-in loads wait for the character's
jobs. Other characters' rows (guild info, `#summon` by name, `#show who`, guild member list) are read after `flush_all`. **Retry:** a
job that fails a query (db::ok counts them per job) runs again after 200, 400, 800, 1600 ms and is then logged at error level with the
character id and dropped; in the 10-minute soak two `SavePetInfo` deadlocks (error 1213) were retried and succeeded, none lost. The
saves are idempotent (replace, delete + insert). Now queued too: task state (`client_state_sql`), buffs (`take_save_rows`), the pet
rows, task deletes, group table writes (one queue, so they keep the C++ order), respawn times. Recipe/component reads are memoised for
the life of the zone (`content_raw_ok`; the C++ asks every time). Loot tables: already cached per zone on first use, as upstream.
The UDP reader no longer drops datagrams when its queue (16384) is full: it stops reading, so they wait in the socket buffer (the
kernel drops there, as for the C++ while it is busy; the EQ stream resends). The logout reply waits for the saves without blocking the
loop. Stack: the zone binary runs the loop on a 32 MB thread; the packet dispatcher and per-client/tick futures are boxed
(handle_packet 45 KB -> 1.7 KB, loop tick 37 KB -> 1.8 KB, debug); combat/spell phase futures (26-37 KB) are boxed at the phase call
but not split inside; the merchant and loot fake-client flows run on a 1 MB stack, the combat flow needs 2 MB (open).
Soak (release, quiet machine, zone 1): 25 bots x 10 min: tick wall p95 23.7 ms, max 2243 ms (one `OP_ClientReady` of 2.2 s),
reader queue max 2819, 1 finding (a combat step, npc not killed in 20 s), 0 disconnects. 50 bots x 5 min: p95 35.4 ms, max 1258 ms,
queue max 7490 (no drops), tick cpu max 422 ms, 0 findings, 0 disconnects. The single stalls of 1-2 s are not explained yet.

### shared crates
Ported from upstream EQEmu 1d9cb5c: `eq-stream` from `common/net/reliable_stream_connection.cpp`
(the former daybreak_connection; doc names are upstream's ReliableStream* ones), `eq-servertalk`
from `common/net/servertalk_*` and `common/servertalk.h` (framing unchanged upstream).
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

### eq-formulas (`crates/eq-formulas`) - zone game formulas, oracle-tested, used by the zone through `Hooks::formulas`
Ported from upstream EQEmu 1d9cb5c. The `Formulas` trait exposes 117 default methods over
`AsRef<Mob>` and `AsRef<Rules>` inputs. `Vanilla` uses the stock snapshots. Composed formulas
dispatch through the trait so a caller's overrides reach nested calls. Randomized formulas take
an injected `EqRandom` with the upstream `Int`, `Real`, `Roll` and `Roll0` behavior.

**Ported (C++ names)**
- Combat: `Mob::compute_tohit`, `GetTotalToHit`, `compute_defense`, `GetTotalDefense`, `CheckHitChance`,
  `AvoidDamage` (riposte/block/parry/dodge/shield/2HB block), `GetACSoftcap`, `GetSoftcapReturns`,
  `GetClassRaceACBonus`, `ACSum`, `CalcRecommendedLevelBonus`, `GetBestMeleeSkill`, `offense`, `RollD20`,
  `MeleeMitigation`, `GetDamageTable`, `ApplyDamageTable`, `GetMobFixedOffenseSkill`, `GetMobFixedWeaponSkill`,
  `GetCriticalChanceBonus`, `GetCritDmgMod`, `GetCrippBlowChance`, `TryFinishingBlow`,
  `TryCriticalHit` (slay undead, crit, deadly strike, crippling blow), `Client::CheckDoubleAttack`,
  `Client::CheckTripleAttack`, `Mob::CheckDoubleAttack`, `Mob::CheckDualWield`, `Client::CheckDualWield`,
  `Mob::GetHaste`, `Client::CalcHaste`, `IsPlayerClass`, `GetPlayerClassBit`,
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
  `Group::SplitExp`, `Raid::SplitExp` (returned as the AddEXP calls they make).
- Faction: `CalculateFaction`, `IsOfEqualRace`, `IsOfIndiffRace`, `ZoneDatabase::GetFactionData` (the mods
  lookup), `Mob::GetSpecialFactionCon`, `Client::GetFactionLevel`,
  `Client::UpdatePersonalFaction`, `Client::GetModCharacterFactionLevel`.
- Stats: `Client::GetMaxStat`, `GetMaxResist`, `GetMaxSTR`..`GetMaxCHA`, `CalcMaxHP`, `CalcBaseHP`,
  `Mob::GetClassLevelFactor`, `CalcMaxMana`, `CalcBaseMana`, `CalcMaxEndurance`,
  `CalcBaseEndurance`, `CalcAlcoholPhysicalEffect`,
  `CalcSTR`..`CalcCHA`, `Mob::IsIntelligenceCasterClass`, `IsWisdomCasterClass`, `Zone::GetBaseData`.

**Oracle.** `oracle/build.sh <upstream EQEmu 1d9cb5c tree>` builds `oracle/harness.cpp` with MSVC
and regenerates `tests/vectors`. The harness compiles all 117 bodies extracted verbatim from the
upstream tree against stand-ins for the zone state. Upstream headers supply constants, types and
rule defaults. Collaborators such as focus effects, combat range, faction bonuses and the base
data table are harness inputs. The harness records critical-hit string IDs, faction writes and
stuns where the formulas produce them. `avoid_damage` takes a skill-up callback.

`tests/oracle.rs` replays 18,620 cases through `Vanilla` with exact output bits and RNG draw order
and bounds. That includes 7,252 combat, 3,920 spell, 3,920 experience, 3,136 faction and 392 stat
cases. `oracle/gen_rules.py` generates the 84 typed rule fields used by the extracted bodies.
The tests check their defaults against the C++ fixture, which contains all 1,003 upstream rule
names. With `EQEMU_CPP_DIR` set, `rule_names` also compares the fixture directly with
`common/ruletypes.h`.

**Kept C++ quirks**
- `Client::CheckTripleAttack` with `Combat:ClassicTripleAttack` reads an uninitialized chance unless the client is
  60+ with a Warrior/Ranger/Monk/Berserker primary class; Rust uses 0 (not in the vectors).
- `ResistSpell` with `Spells:EnableResistSoftCap` reads an uninitialized modifier for targets level 60 and below;
  Rust uses 0 (not in the vectors).
- `GetActSpellCost` reads `classes[(class % 17) - 1]`, before the array for class 0 and 17; Rust reads 0 (not in
  the vectors).
- `TryFinishingBlow` only looks at the item level cap when the spell cap is not higher.
- `GetMobFixedWeaponSkill` (enhanced table) has no case for levels 40-44 (they get `330 + level - 66`).
- `RuleI(Casting, ResistFalloff)` is `Spells:ResistFalloff` (the C++ rule macros ignore the category).
- `GetEXPForLevel` converts float to uint32 like MSVC (wraps above 2^32 at very high levels).

**Fixed vs C++**: `CalcSpellEffectValue_formula` formula 138 divides by `GetMaxHP() / 2`, an integer divide by
zero when max HP is below 2; Rust returns 0 there. AC softcap lookup uses the level 1 entry
for a level-zero mob, avoiding an out-of-bounds access.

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
  off), and `AddLevelBasedExp`.
- Faction: `SetFactionLevel`/`SetFactionLevel2` (the hit list), `GetReverseFactionCon`, merchant reject messages.
- Stats: regen (`LevelRegen`, `CalcHPRegen`, `CalcManaRegen`, `CalcEnduranceRegen` and their caps), resists
  (`CalcMR`..`CalcCorrup`), `CalcATK`, `CalcItemATKCap`, `CalcCurrentWeight`, NPC/bot/merc stats, and bonuses.cpp
  (`CalcItemBonuses`, `ApplySpellsBonuses`, which fill `StatBonuses`).
- The Lua hooks (`LuaParser::CheckHitChance` and the like) are not called.

## Zone entity removal: systems that must hook into `clear_combat_target`

Upstream scrubs a removed mob from everyone else (`Mob::~Mob` -> `EntityList::RemoveFromTargets`,
zone/mob.cpp:533 at 1d9cb5c); the port does the same in `clear_combat_target` (combat.rs), which every live
removal path calls (client leave, `take_npc`, combat death). Ids are plain u16 with no generation check, so a
system that keeps entity ids and is not scrubbed here will point at whatever reuses the id. When porting:
- [x] rampage lists (`RemoveFromRampageList`): `clear_combat_target` drops the id from every `NpcCombat::rampage` and `assert_scrubbed` checks it (tested in `special_attacks.rs`); hate ageing (`HateList::remove_stale`) keeps no ids beyond the hate entries `clear_combat_target` already removes
- [x] corpse state: a client's dragged corpses (`Client::dragged_corpses`) and a corpse's looter (`CorpseLoot::being_looted_by`) are scrubbed by `clear_combat_target` and checked by `assert_scrubbed`
- [x] group roles and marks (`Group::UnMarkNPC`): `groups_unmark_npc` from `detach_entity` zeroes the tank, assist and puller targets and the marked NPCs that named the id (and the group XTarget mark slots); `assert_scrubbed` checks both (tested in `group_roles`)
- [x] raid marks (`raid_details.marked_npc_N_*`): `raids_unmark_npc` from `detach_entity` clears the marks that name the id in this zone (the C++ keeps the stale id until the next update; ids are reused here); `assert_scrubbed` checks it (tested in `raid_roles`)
- [x] XTargets (`Client::RemoveXTarget`, auto XTargets): `xtarget_mob_removed` from `detach_entity` empties every slot that held the id (a manual NPC slot becomes an auto slot) and tells the client
- [x] pets: a removed pet is scrubbed from hate lists, targets and other pets' target locks (`take_npc` + `clear_combat_target`, id freed once); a removed owner depops its pet (`clear_combat_target` clears `Npc::pet` and sets `p_depop`, as `SetPet(0)`); a removed owner's charmed pet is released first (`release_charmed_pets_of`, an NPC again); temp pets / `DestroyTempPets` stay unticked (not ported)
- [x] trade (`FinishTrade` and reset for the other side): `trade_npc_removed` from `clear_combat_target` closes the window, refunds the coin and returns the items at the next `quest_flush`
- [x] spell-holding ids: buff caster ids (`Buffs::detach_caster`: a DoT of a removed caster keeps ticking without credit), a client's active cast target and bard song target (`CastingState::detach_target`), an NPC's cast target and its "don't heal/dot/root/snare me before" gates (`NpcAi::detach_target`); `assert_scrubbed` checks the NPC cast and the bard song. A charm's owner id is the pet link (`PetState::owner`), released with its owner; root caster ids are not kept anywhere yet
- [x] feign death memory (`Combat::feign_memory`) and the bind wound target: scrubbed in `MobState::detach_entity`, checked in `assert_scrubbed`

- [x] bazaar (`Client::trader_id`, `customer_id`): `bazaar_forget` from `detach_entity` clears the customer and browsed-trader ids that name a removed client in every other client (the C++ keeps them and `WithCustomer` re-checks the customer); `assert_scrubbed` checks it (tested in `trader.rs`)
- [ ] auras (`RemoveAuraFromMobs`)
- [x] NPC AI state (`ai.rs` `AiState`): keeps no entity ids (fear point and flags only), nothing to scrub

## Open items
- Tried and reverted: prefetching the OP_ZoneEntry reads when world admits the client (soak 25 bots, 3 min: no gain in the handler or the tick max).
- ServerOP_CZ*/WW* (`czww.rs`): message, marquee, signal, entity variable, move, spell (cast/remove, and the pet under Zone:AllowCrossZoneSpellsOnPets), dialogue window (`dialogue_window.rs`) and task update (assign, activity update/reset, enable, disable, fail, remove). Targets: character id, group, raid, guild, expedition (= the dynamic zone id), character name, NPC type; world wide by status range. Senders: every `eq.cross_zone_*` / `eq.world_wide_*` of lua_general.cpp except the LDoN ones (`eq-quest-lua/cz_api.rs`), sent to world as the packet the C++ builds. Not ported: LDoN updates (logged and dropped), bots and mercenaries. Entity variables are kept in `quest_prox.npc_vars` (no Lua getter yet).
- Dialogue window (`dialogue_window.rs`, from dialogue_window.cpp and its color and animation tables): saylinks are plain `[text]` (like `eq.say_link`), a `]` before a `[` ends the bracket search (the C++ loops forever), and OP_PopupResponse is not ported, so the response buttons only close the popup (the response entity variables are set as upstream). `Client:DialogueWindow` Lua is not bound.
- Task enable/disable (`ClientTaskState::enabled_tasks`, loaded from character_enabledtasks): kept and saved; no zone code reads the list yet (`IsTaskEnabled`/`EnabledTaskCount` Lua are not bound; the quest selector treats every task as enabled). Shared tasks are not ported: `fail_task` handles task and quest slots only.
- ServerOP_CZMove: the C++ copies `std::string` members into the packet as raw bytes (undefined behavior across processes). Here the packet has a fixed layout (`czww::CZ_MOVE_SIZE`); a numeric client or zone name is ignored, but an empty one is not (the C++ drops every packet with an empty name, which would make the character kinds unusable).
- `worldops.rs`: ServerOP_ZonePlayer (was a no-op), GMGoto, KillPlayer (sends OP_GMKill), Revoke, FlagUpdate (reloads the account status), CameraShake, VoiceMacro, SpawnStatusChange, UpdateSpawn. Still not ported: QGlobalUpdate/Delete (not needed: quest globals are read from the table, not cached), HotReloadQuests, SpawnPlayerCorpse, RefreshCensorship, RaidNote, Petition, LFG/LFP matches, parcels, bazaar/trader messaging, guild tribute, shared tasks, adventures (LDoN).
- Entity refactor, step 2 done: the NPC map lives in `EntityList` (`entity.npcs`; `NpcList` keeps the spawn limits and queue), clients, NPCs, corpses, doors and objects draw ids from the one `EntityList::get_free_id` (`get_free_id_with` and `add_client_with` are gone), and `Server::remove_entity(id, decay)` is the one removal path for a client, NPC or NPC corpse: out of the maps, `clear_combat_target` (targets, hate, casts, buffs, pets, trades), quest timers, spawn limit, the delete packet, and the id back to the pool once. Two-phase callers use `take_npc`/`detach_entity` then `release_entity_id` (was `delete_combat_spawn`) when a corpse takes the id over. Step 3 as a debug check: `assert_scrubbed` (debug builds) fails if a client or NPC still targets, hates or trades with a removed id; ids stay plain u16. World objects (ground spawns, temporary objects) go through `remove_entity` too; doors are never removed.
- Entity refactor, step 1 done: `MobState` (`mob.rs`) is the C++ `Mob` base class and is owned by `Client` and `Npc` (`c.mob`, with `Deref` so `c.position` still works): identity, position, HP/mana/endurance (current and max), `buffs`, the `casting` state (an NPC's spell-list cast is a `spells::Cast` too) and one `Combat` struct (target, hate list, attack/ability timers, stun, dead flag; a client uses no hate list, an NPC no faction cache). `EntityList::mob_ref/mob_mut` (and `Server::mob_mut`) reach it for either kind; `pp` is the wire/DB profile only: HP, mana and endurance are copied from the mob at save and the mob is set from `pp` at zone-in (no mirrored HP field). Collapsed: buffs access, heal HP, stun timer, the `clear_combat_target` scrub (`MobState::detach_entity`), the formula `Mob` snapshot's shared part, NPC spell casts.
- Entity refactor (steps 1 and 2, see "Entity refactor" above) is done: shared `MobState`, NPCs in `EntityList`, one id allocator, one
  `Server::remove_entity` path (clients, NPCs, corpses, world objects), debug-only `assert_scrubbed`. HP, mana, endurance, buffs, casting and combat
  state now live in `MobState` too (step 1 finished). What remains: client-only and NPC-only branches that mirror different upstream
  classes (melee tick, death, loot, pets, `spell_affects`) stay split; ids are plain u16 (no generation: the debug check is the only guard); doors are never removed; the `assert_scrubbed` list covers targets,
  hate and trades only (a new entity-holding subsystem must add itself to `clear_combat_target` and to that check). Kept: one zone per process;
  new handlers that need the database use the `deferred`/`quest_pending` pattern instead of awaiting mid-handler.
- The public `shared_memory` writes the UPSTREAM layout. A server built from a different layout must use its own shared_memory (see `SharedLayout` in the README).

## Done
- Connection charset follows upstream (utf8mb4) through one hook in `eq-db-repos`; a fork can override it with `set_connection_charset` (see README, Extension model).

## Known test flakes
- world `servertalk_hub::hub_and_loginserver_link` fails often ("no message" from a fake connection after ~0.3 s); it also fails in about 3 of 8 runs alone (checked on pre-merge main babdfe8 as well), so it is a timing race in the test, not load. Rerun it. Not investigated yet.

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
- zone AA: `SendAlternateAdvancementPoints` writes one `aa_list` entry per purchased ability with no bound (240 in the emu struct); `LoadAlternateAdvancement` does the same into `m_pp.aa_array`; a looping `next_id` chain hangs `Zone::LoadAlternateAdvancement`.
- zone tradeskills: `Object::HandleCombine` for a transformation mold reads the instance it just deleted and logs a null instance for an empty mold.
- zone items: `InventoryProfile::SwapItem` between a container and one of its own bag slots frees
  the bag while its content is still mapped (use-after-free) or destroys it; `DeleteItem`/`PutItem`
  on `slotCursor` pop and leak the next queued cursor item; `Client::SwapItem` from a world slot
  with no tradeskill container dereferences a null source after destroying the destination item;
  `SaveCursor` stores queued cursor items in the slots of the cursor bag's contents;
  `RemoveDuplicateLore` and `IsAugmentSlotAvailable` shift by more than the type width (UB); a
  failed inventory query at zone-in looks like an empty inventory, and later saves overwrite the
  stored rows.

- Tests bind loopback only: every test and helper uses 127.0.0.1; every program has one optional, Rust-only bind address (default 0.0.0.0 like C++): loginserver `general.bind_address`, world `server.world.bind_address` (servertalk TCP and client UDP), zone `server.zones.bind_address`, ucs `server.ucs.bind_address`, queryserv `server.queryserver.bind_address`. Tests and harness configs set 127.0.0.1.

## Zone player skills, group 1 (`player_skills.rs`)

Upstream: `client_packet.cpp` `Handle_OP_Assist`, `AssistGroup`, `SenseHeading`, `SenseTraps`, `SafeFallSuccess`, `SafePoint`,
`UnderWorld`, `RandomReq`, `Track`, `TrackTarget`, `TrackUnknown`, `Begging`; `client_process.cpp` `DoTracking`; `entity.cpp`
`MakeTrackPacket`; `client.cpp` `SetTrackingID`, `GetClassTrackingDistanceMultiplier`.
- Assist answers the assistee's target (0 out of the 200 range unless GM, `Combat:AssistNoTargetSelf`); AssistGroup names a
  mob in range. SenseHeading and SafeFall only train (`Skills:TrainSenseHeading`). `/random` (swapped bounds, 0..0 is 0..100) is
  heard by clients within 400. SafePoint, UnderWorld and TrackUnknown do nothing (the C++ only feeds its movement cheat check).
- Track: a class with a tracking multiplier gets the skill at 1 on first use, a skill-up chance after, and the list of trackable
  mobs within max(skill x multiplier, 300) (none the tracker cannot see: invisibility.rs; newest first by entity
  id instead of the spawn time stamp). TrackTarget sets the target, the two second timer tells the direction, "You have found",
  or the loss; a removed mob is scrubbed from `Client::tracking` (and tells the loss at once) and `assert_scrubbed` checks it.
- Begging: the persistent timer (8 s), the attack chance, copper under skill 50 and silver above; a begging target that
  attacks is put on the beggar's hate list (`Mob::Attack` is not called).
- SenseTraps: the timer and the skill-up are ported, traps are not (there is no `Trap`), so it always finds none.
- Not ported: `EVENT_USE_SKILL`, `GetSkillReuseTime` bonuses.
- Tests: unit tests in `player_skills.rs`.

## Zone player skills, group 2 (`player_skills.rs`)

Upstream: `client_packet.cpp` `Handle_OP_PickPocket`, `InstillDoubt`, `Rewind`, `Shielding`, `Translocate`, `Sacrifice`;
`npc.cpp` `NPC::PickPocket`; `special_attacks.cpp` `Mob::InstillDoubt`; `mob.cpp` `ShieldAbility`, `ShieldAbilityFinish`,
`ShieldAbilityClearVariables`; `attack.cpp` `DoShieldDamageOnShielder`; `client.cpp` `SendOPTranslocateConfirm`, `SacrificeConfirm`,
`Sacrifice`; `spell_effects.cpp` SE_Translocate (104) and SE_Sacrifice (95).
- PickPocket: the shared 8 s timer with begging, refusals for yourself, pets, clients, out of reach (20), a body that is not
  humanoid, monster, giant or lycanthrope, too high a level (+5); noticed 5% (hate 50, "Stop thief!"), an item (not magic,
  no-drop, a bag, lore conflict or worn; stacks as one; `Character:UseStackablePickPocketing`) or coin (platinum from skill 125,
  gold from 60), the NPC's loot and coin shrink; every attempt past the guards is answered (the client locks up otherwise).
- InstillDoubt: the 9 s persistent timer, an NPC target in combat range, the skill-up, `skill + CHA/4 - (level*4 + WIS/4)` as
  a percent, a fear (spell 229, unresistable) or "You're not scaring anyone." An NPC's WIS is not kept in this port (0), Divine Aura
  is not checked.
- Rewind: the rewind point `Client::rewind` (kept by the movement code) with `ZoneMode::Rewind` and the 30 s timer.
- /shield (warriors, level 30, `Combat:EnableWarriorShielding`, 3 minute recast): the target takes 50% less of a melee hit, the
  shielder the hit less 25% (up to 50% with a shield: AC/2 percent) from the shielded mob's hit, for 12 s within 15 units; ends on
  distance, time, death or leaving (state in `Combat::shield`, scrubbed in `detach_entity`, hooked into `apply_damage`). The AA
  bonuses to range and duration, the SPA 463 shield spell effect and pet shielding are not ported.
- Translocate: SE_Translocate asks the client (`OP_Translocate`, the spell's zone and place, or the bind point for the three bind
  translocates), the answer moves it (`move_pc_mode`; `GoToBind` when already in the zone; `Spells:TranslocateTimeLimit`);
  aggro on the client is cleared. An answer with nothing pending does nothing. `EVENT_SPELL_EFFECT_TRANSLOCATE_COMPLETE` is not raised.
- Sacrifice: SE_Sacrifice asks the victim (level between `Spells:SacrificeMinLevel` and `MaxLevel`), the yes makes the client lose
  `level * level/18 * 12000` experience, die (a corpse takes the id, buffs fade, spells unmemorised), go to its bind point, and
  the caster gets `Spells:SacrificeItemID`. Group and raid `MemberZoned`, proximities and the player events are not ported.
- Tests: unit tests in `player_skills.rs` (guards, outcomes, hostile packets).

## Zone bazaar trader mode (`trader.rs`)

Upstream: `zone/trading.cpp` (`TraderStartTrader`, `TraderEndTrader`, `TraderPriceUpdate`, `TraderShowItems`,
`BulkSendTraderInventory`, `BuyTraderItem`, `FindAndNukeTraderItem`, `NukeTraderItem`, `SendTraderItem`,
`UpdateTraderCustomer*`), `client_packet.cpp` `Handle_OP_Trader`, `Handle_OP_TraderShop`, `Handle_OP_TraderBuy`,
`worldserver.cpp` `ServerOP_TraderMessaging`, `inventory.cpp` the trader check of `SwapItem`. RoF2 only.
- Begin trader (`OP_Trader` BeginTraderMode): the items of the Trader's Satchels (bag type 51) with the prices the client
  sent are checked (no-drop refused, an item without a price refused: trader mode ends with the C++ messages), the
  `trader` rows are replaced, the client gets `TraderAck2`, "Trader Mode ON", `OP_Trader` TraderOn and the world
  gets `ServerOP_TraderMessaging`, which every zone relays to its clients' bazaar windows (`AddTraderToBazaarWindow`,
  the 600 trader limit; in the bazaar zone `OP_BecomeTrader` shows the stall).
- End trader (`OP_Trader` TraderOff, leaving, being moved by a GM command, moving a satchel, selling out): rows deleted,
  the customer gets `OP_ShopEnd`, world and client are told.
- Price update / item move: all copies of the item get the price (stacks together, other items by charges), a price of 0
  takes the item off sale, an item back in the satchels can be put up again, a raise under a browsing customer ends
  trader mode, the customer's window is updated (item packets, withdrawn/changed messages).
- Customer: `OP_TraderShop` ClickTrader (one customer at a time, `TRADER_BUSY`), the items as merchant item packets,
  EndTransaction; `OP_TraderBuy` by vendor: price x quantity (single transaction limit 2,000,000,000 copper, zero price
  refused), coin from the customer to the trader, the item (or the bought part of a stack) to the customer's
  inventory (stacking first) and saved, taken from the trader's satchel and the `trader` table, the customer's window
  updated, the trader told what sold; the trader ends trader mode when nothing is left. `Bazaar:AuditTrail` writes
  `trader_audit`. `ReturnTraderReq` sends item id 0 to RoF+ clients as the C++ does (its local `item_id` is never set).
- Kept: `TakeMoneyFromPP` for the customer does not update the client (default `update_client=false`).
- A purchase by parcel (`BuyTraderItemOutsideBazaar`, `ServerOP_BazaarPurchase`) is ported with the parcels below;
  direct-to-inventory answers as upstream.
- Not ported: player event logs (`TRADER_PURCHASE`, `TRADER_SELL`, possible hack),
  `Bazaar:UseAlternateBazaarSearch` shards, pre-RoF2 clients.
- Tests: `trader.rs` (scrub), `itest_trader.rs` (two fake clients: begin, world relay, browse, price change under a
  customer, partial stack and whole item purchases with coin, inventory and table checks, sell-out ends trader mode;
  a refused raise ends it). Live-tested: not yet.

## Zone bazaar search (`bazaar.rs`)

Upstream: `common/bazaar.cpp` `Bazaar::GetSearchResults`, `zone/trading.cpp` `DoBazaarSearch`, `DoBazaarInspect`,
`SendBazaarWelcome`, `SendBulkBazaarTraders`, `SendBazaarDone`, `SendBazaarDeliveryCosts`, `client_packet.cpp`
`Handle_OP_BazaarSearch`, `Handle_OP_BazaarInspect`. RoF2 only.
- `OP_TraderShop` BazaarSearch (decoded to `OP_BazaarSearch`): the criteria (scope: this zone instance or any trader or one
  trader, cost in platinum, slot, item type, race, class, stat, augment type, level range, name) become the `trader` and
  `items` queries (`Repo<Trader>::get_bazaar_trader_details`, `Repo<Items>::get_items_for_bazaar_search`, name escaped); the
  results (at most `max_results`, `item_id` left 0 as upstream never sets it) are the cereal archive the RoF2 encoder turns
  into the list (`eq_rof2::cereal::bazaar_results_write`), then `BazaarSearchDone` and the delivery costs
  (`Bazaar:VoucherDeliveryCost`, `Bazaar:ParcelDeliveryCostMod`); no result is just the done packet.
- Welcome (counts of traders and items), the first open (`OP_TraderBulkSend`: the traders of this instance, up to 600; the
  client's trader count is set), inspect (the item of a `trader` row with its augments as a link) and the old
  `OP_BazaarInspect` (an item by id).
- Not ported: `Bazaar:UseAlternateBazaarSearch` (the shard trader ids).
- Tests: `itest_trader.rs` (a fake customer searches all, by name, by minimum price, with no match, and asks for the welcome,
  the trader list and an inspect link; the list is read back by the RoF2 encoder), `eq_rof2::cereal` round trip.
  Live-tested: not yet.

## Zone parcels (`parcels.rs`)

Upstream: `zone/parcels.cpp`, `client_packet.cpp` `Handle_OP_ShopSendParcel`, `Handle_OP_ShopRetrieveParcel`, the parcel
parts of `Handle_OP_ShopRequest`, `Handle_OP_Camp`, `Handle_OP_CancelTrade`, `SendMerchantEnd`, `~Client`, `OPMoveCoin`,
`worldserver.cpp` `ServerOP_ParcelDelivery`, `ServerOP_ParcelPrune`, `ServerOP_BazaarPurchase`, `trading.cpp`
`BuyTraderItemOutsideBazaar`. RoF2 only, with `Parcel:EnableParcelMerchants`. The world half (relaying the delivery and
purchase messages, the prune) was already ported.
- A parcel merchant (`npc_types.is_parcel_merchant`) opens with the sell, buy and parcel tabs; the window gets one
  `OP_ItemPacket` per parcel of `character_parcels` (the cereal archive of `ParcelMessaging_Struct`, serialized by
  `eq-rof2`'s item packet encoder; a bag's contents are in `character_parcels_containers`), the client is "engaged" until
  the shop ends, the trade is cancelled or the client leaves (the coin put into the window goes back), and a client
  cannot camp while engaged (`TRADER_BUSY_TWO`).
- Send (`OP_ShopSendParcel`): item or coin (not both), refused for a full mailbox (yours or theirs, `Parcel:ParcelMaxItems`),
  an unknown name (the item stays), a NO-DROP item (or bag holding one), inside the delivery delay
  (`Parcel:ParcelDeliveryDelay`); the row (and container rows) are inserted at the receiver's next free slot, the item or
  the sent quantity leaves the sender (`RemoveItemBySerialNumber`), `ServerOP_ParcelDelivery` goes to world; the coin
  moves into the window with `OP_MoveCoin` (inventory to the trade slot with no trade partner, only while a parcel window is open;
  upstream also takes it with no window and refunds it at the next cancel) and `OPMoveCoin` now saves
  the currency as upstream does.
- Delivery: the receiver is told ("You have received a new parcel delivery!"), the mailbox status and the icon
  (`OP_ShopParcelIcon`) update, and an open parcel window gets the new parcel. `ServerOP_ParcelPrune` closes open windows.
- Retrieve (`OP_ShopRetrieveParcel`): money, or the item (a bag with its contents, lore conflicts as `Parcel:DeleteOnDuplicate`
  says, the inventory must have room) put into the inventory, the row deleted, `OP_ShopDeleteParcel`, the icon.
- Bazaar by parcel (`TraderBuy_Struct.method` 1): refused for stale search data (`transaction_date` older than the listing),
  an item in a transaction, a full mailbox, no money (price plus `Bazaar:ParcelDeliveryCostMod` of it); the parcel is added to
  the buyer's mailbox, the trader row deleted or shrunk, `ServerOP_BazaarPurchase` goes to world and the trader's zone takes
  the item and pays the trader (`world_bazaar_purchase`).
- Not ported: the player event logs (`PARCEL_SEND`, `PARCEL_RETRIEVE`, `TRADER_PURCHASE`), `Stand()` of the camp refusal,
  `Parcel:EnableDirectToInventoryDelivery` (upstream does not either), `Parcel:EnablePruning` itself (world does it); the
  parcel timer starts at its first use, not at the client's creation.
- Tests: `itest_parcels.rs` (two fake clients and a parcel merchant: a parcel to nobody, an item parcel sent, delivered,
  listed and retrieved, a coin parcel moved with `OP_MoveCoin`, sent and retrieved; the DB rows, inventories and coin are
  checked), `itest_trader.rs` (a purchase by parcel from the search window). Live-tested: not yet.

### Bazaar money hardening (review of zone/bazaar; deviations from upstream on purpose)

Upstream trusts the client's price and quantity and does the sale in separate, non-atomic steps. Here:
- The price of a purchase is the `trader` row's `item_cost`; a client that sends another price (0, 1, a stale one) is
  refused (`OP_TraderBuy` answered with `already_sold` 0xFFFFFFFF) and nothing moves, for the vendor and the parcel
  purchase alike. A plain item is always quantity 1, a stack is clamped to what the row holds, a zero total is refused.
  A trader cannot buy from themselves.
- A parcel purchase claims the row with one statement (`UPDATE trader SET active_transaction = 1 WHERE id = ? AND
  active_transaction = 0`, one affected row wins), so two buyers in any two zone processes cannot both hold it; every
  refusal gives the row back (`listing_date` is not touched by a claim or its release).
- A parcel purchase is two-phase over `ServerOP_BazaarPurchase` (`already_sold` 0 request, 1 done, 2 refused): the buyer's
  zone takes the coin (and saves it) and holds the row; the trader's zone checks the row (still claimed, same serial, enough
  charges, the row's price, not the message's), removes the item, settles the row (delete, or shrink by the quantity),
  pays the trader and answers; only that answer makes the parcel (so the buyer never has a parcel for an item the trader
  still holds). When the trader cannot be served (camped, in no zone) world bounces the request to the buyer's zone as
  refused and the coin is given back and the row freed. The answers need a pending purchase in the buyer's zone
  (`Server::bazaar_pending`), so a forged answer does nothing. A crash of the buyer's zone between the coin and the
  answer loses that sale's coin (never an item or coin twice).
- The vendor purchase moves the item first (trader's satchel, the `trader` row, then the buyer's inventory) and writes
  the coin last; a sale whose row is no longer listed removes nothing; a stack shrinks with a relative `UPDATE`.
- The audit trail escapes with the shared helper.
- Tests: `itest_trader` (a vendor purchase with price 0, 1, 99 and 101 for an item at 100; a parcel purchase with price 0, 1,
  99, quantity 0, as the trader, a second buyer while the first is pending, a refusing trader's zone and the full
  two-phase sale).

## Zone GM client opcodes (`gm_opcodes.rs`)

Upstream: `client_packet.cpp` `Handle_OP_GMToggle`, `GMHideMe`, `GMLastName`, `GMEmoteZone`, `GMKick`, `GMKill`, `GMGoto`,
`GMSummon` (`client_process.cpp` `OPGMSummon`), `GMFind`, `GMServers`, `GMBecomeNPC`, `GMDelCorpse`, `GMSearchCorpse`,
`GMNameChange`, `GMZoneRequest`, `GMZoneRequest2`; `worldserver.cpp` `ServerOP_ZonePlayer`, `ServerOP_KillPlayer`,
`ServerOP_GMGoto`.
- Every opcode that changes anything first checks `GetGM()`: a player is told "Your account has been reported for hacking."
  and nothing happens (the POSSIBLE_HACK player event is not written). A wrong packet size is ignored even from a GM.
  `OP_GMSummon` needs status 80 for a mob or player (a corpse may be summoned by anyone, the corpse decides) and
  `OP_GMServers` is world's to refuse, as upstream. Deviations: `OP_GMSearchCorpse` also needs a GM (upstream lists any
  corpse for anyone who sends it), and the name change token form of `OP_GMNameChange` (`AltChangeName_Struct`) answers
  "ineligible" (`ChangeFirstName` and the `name_change_allowed` bucket are not ported).
- /toggle (tells), /hideme (`set_hide_me`: the `hideme` account column, the spawn removed or shown to players of a lower
  status), /lastname (`change_last_name` to everyone), /emote (the zone, `^` splits lines), /kick and /kill of a player here
  (the packet goes to them), of an NPC (killed), or by world (`ServerOP_KickPlayer`, `ServerOP_KillPlayer`), /goto a mob here
  or by world (`ServerOP_GMGoto`), /find, /servers (`ServerOP_ZoneStatus`), /becomenpc (the flag and level are kept in
  `Client::become_npc`; the upstream rules it turns on are not ported), /delcorpse, /searchcorpse (a popup, up to ten
  corpses), /name (`character_data`, `name_filter`), /zone (`GMZoneRequest`: the safe point; `GMZoneRequest2`: zones to it).
- World to zone: `ServerOP_ZonePlayer` (a summon or goto of a player here, instance assignment not ported), `ServerOP_KillPlayer`
  (a rank under the victim's does not kill) and `ServerOP_GMGoto` (answered with a ZonePlayer).
- Tests: unit tests in `gm_opcodes.rs`: a player is refused every opcode, wrong sizes, and what a GM can do.

## Zone petitions (`petitions.rs`)

Upstream: `client_packet.cpp` `Handle_OP_Petition*`, `zone/petitions.cpp`, `EntityList::SendPetitionToAdmins`,
`worldserver.cpp` `ServerOP_Petition`.
- /petition (needs the world link; one per account; the row is keyed by the character id; the "has made a petition" emote goes
  to status 80 and up), PetitionBug (declined), PetitionQue and PetitionRefresh (no-ops, as upstream).
- CheckIn (urgency 0-2, last GM, GM text), Checkout (the `Petition_Struct` goes to the GM), UnCheckout and Resolve need a GM;
  Delete is for the petition's owner or a GM. Upstream checks nothing; a player gets "Your account has been reported for hacking."
  Unknown petition numbers and wrong sizes are ignored (upstream dereferences a null on CheckIn).
- The `petitions` table is the list: no per-zone copy, so there is nothing to re-read on `ServerOP_Petition` (the zone logs it);
  after every change the GMs here get `OP_PetitionUpdate` and world gets a `ServerOP_Petition`.
- Structs are laid out for an 8 byte `time_t` (`Petition_Struct` 2232, `PetitionUpdate_Struct` 192).
- Tests: unit tests in `petitions.rs` (a player refused every GM op, sizes, unknown petitions, the admin update).

## Zone opcodes, gap audit B packages WP-E, WP-F, WP-G (`ops_skills.rs`, `ops_items.rs`, `ops_misc.rs`) - upstream 1d9cb5c, unit-tested

**WP-E skills** (`ops_skills.rs`): `OP_AutoFire` (one byte; the flag, the ranged timer and the C++ `Client::Process` auto fire tick: bow or thrown item at the target when the timer ran out, `MobAngle` < 56, line of sight, the water match; a second shot of `CheckDoubleRangedAttack` is not ported; turning on auto attack clears it; `Character:EnableRangerAutoFire`), `OP_DisarmTraps` (skill 37, timer 13, 9 s; no trap exists so it always says "You have not detected any traps."), `OP_ManaChange` (empty = stop the song; a body is ignored as upstream), `OP_ControlBoat` (size 8, boat race 72/73 only, one steerer at a time, echo and signal 0; the possible-hack player event is a log line), `OP_SetStartCity` (the `start_zones` rows of the class/deity/race with the content filter; the list of cities when the number is not one; `SetStartZone` with the safe point; the instance id kept for a persistent instance is not ported). The text of `/setstartcity` is parsed as `strtol` over the packet up to a NUL (upstream reads past the buffer).

**WP-F items and rewards** (`ops_items.rs`): `OP_ItemPreview` (the 898 byte hand made packet), `OP_VetClaimRequest` (+ `SendRewards`, `TryReward`, `LoadVeteranRewards` read on first use; a lore conflict still uses the reward up, as upstream; a ninth template row of a claim is dropped where the C++ writes past its array), `OP_KickPlayers` (expedition: leader removes all members; shared task: world), `OP_EvolveItem` UPDATE_ITEMS (toggle) and FINAL_RESULT (the item link at 100%). **Not ported: EvolveItem TRANSFER_XP and TRANSFER_WINDOW_DETAILS** (need the evolving items manager: `DetermineTransferResults`, the cereal reply), and `ProcessEvolvingItem`.

**WP-G misc** (`ops_misc.rs`): `OP_PVPLeaderBoardRequest` / `DetailsRequest` (empty structs, 8024 and 168 bytes, as upstream with no statistics), `OP_DzChooseZoneReply`, `OP_Report` (once per zone-in; the texts are escaped before the repository as `AddReport` does), `OP_Bug` (`bug_reports` row, the staff notice at status 80; the Lua `RegisterBug` hook and the saylink are not ported), `OP_PDeletePetition` (over the `petitions` table; the queue update to the GMs belongs to the petition opcodes of `zone/gm-opcodes`).

- Review hardening (deviations): the GM opcodes and the GM petition operations need the character's GM flag **and** account
  status 80 (upstream trusts the flag alone); the flag is cleared at zone-in and by a world status update when the status is under
  80. `OP_GMSummon` of a corpse needs it within 100 units (upstream `Corpse::Summon(c, false, true)`). `ServerOP_GMGoto` is the 130
  byte C++ struct. A remote or local GM `/kill` of a player sends `OP_GMKill` and the victim's client kills itself, as upstream: a
  modified client can ignore a GM kill.

- Guild bank, review hardening (deviations): every bank change runs in one transaction that first locks the guild's bank rows
  (`FOR UPDATE`) and writes with a guard on the row as this zone cached it (id, item, quantity, permission, named member), so a
  zone with a stale copy changes nothing, gets a refusal, and its copy is replaced from the table; a promote or a new row also
  needs its slot free in the table. A withdrawal and the saved cursor row, and a deposit and the removal of the saved cursor row,
  commit together (the client is answered after the commit). A merge only joins stacks with the same permission, named member and
  augments. Guild leadership goes only from the guild's own leader to another member of that guild (one transaction, scoped to the
  guild); an alt flag is changed by its owner or with the permission (by character, not a name prefix); the banker coin conversion
  keeps the whole value (an unfittable platinum count leaves the purse alone). Not done: a unique index on the bank slots (the
  upstream schema has none), so two zones racing for one free slot are separated by the guarded insert, not by the database.
- Guild bank, second round (deviations): the saved cursor is written whole by the bank's transaction (a withdrawal leaves the withdrawn
  item alone in it, a deposit leaves the rest of the cursor queue) and memory and the client change without a second save; a
  permission change must match the policy the zone saw; at load the table's slot numbers are rewritten to the compacted numbers the
  window shows (a row only moves down), so a new row is never offered a slot the table already uses; a guild rank update from world
  applies only to a character that is in that guild now.
  Known limitations (beyond one zone process): the other hall zones' open bank windows are not refreshed when one zone changes the
  bank (a stale zone finds out when it next writes: the write is refused and its copy and window are replaced); there is no unique
  index on (guild, area, slot) in the upstream schema, so a race for one slot is settled by the guarded insert and the transaction
  lock, not by the database; the guild bank is only reachable in the guild hall zone. A crash between the commit and the client's
  update is safe: the item is in the saved cursor and arrives with the next login.

### Zone hooks for forks: class mask and group, loot and corpse (`crates/zone`: hooks.rs, combat_data.rs, groups.rs, corpse.rs, death.rs, inventory.rs)

- `CombatData::client_cap` and `Client::has_class` read `Client::class_mask` (`ZoneHooks::class_mask`; 0 or `1 << class` is the stock one class, so vanilla is unchanged): skill caps are the highest over the classes of the mask, and the poison, rogue skill, Lay on Hands, Harm Touch, tradeskill class gate, wizard and cleric crit, `/shield` and title class checks accept any class of the mask.
- `ZoneHooks::can_group_with` (group and raid invites), `can_loot_corpse` (OP_LootRequest) and `npc_corpse_created` (after the NPC corpse and its loot list exist) default to allowing everything and doing nothing.
- `ZoneHooks::lua_extension` (default none) is a `eq_quest_lua::LuaExtension` called on the quest thread with every fresh Lua state (after the stock bindings, before the init scripts, again after each reload): it may add `eq` functions and methods on the class tables (`Client`, `Mob`, ...); `eq_quest_lua::entity_ref(&AnyUserData)` gives the entity of a `self`. A function reaches the zone with `QuestHost::act(HostAction::Custom { name, id, args })`, which the zone hands to `ZoneHooks::quest_custom_action` with the other actions of the event (default nothing). `eq_quest_lua` re-exports `mlua`.
- `item_link` takes the width of the id and augment fields from `eq_rof2::say_link_body_size()` (5 digits for the stock 56 char body).

### GM moves keep the NPC where it was put; the bard-song scenario's GM account
`#summon` and a script's `GMMove`/`MoveTo` on an NPC save the guard spot as upstream's `Mob::GMMove(save_guard_spot = true)` does (`Npc::save_guard_spot`: a heading of 0 is stored as 0.0001), so a moved NPC no longer walks back to its old spawn point. The live-test-5 report of an unlootable corpse after a summon is not reproduced by the tests (a summoned NPC's corpse is lootable in a zone test and in the eq-bot stack); this change is the one difference from upstream found there. eq-bot's bard-song scenario gives its bard's account GM status (a GM flag without it is cleared at zone-in, and the unskilled bard then missed notes at random).

## Beyond the C++: metrics (`crates/eq-metrics`; `crates/zone/src/metrics.rs`, `crates/world/src/metrics.rs`) - Rust-only, no upstream counterpart

Not a port: an addition for operators (README "Metrics" has how to enable it and the series). Off by default.
- Enabled by the config key `server.metrics.port` (not a rule: the rule table mirrors upstream's). 0 or absent
  = off: no registry, no listener, no timing, no extra packets, and `#perf` does not exist (it is only added to
  the command list when metrics are on, so `command_settings` of a server without metrics is upstream's list).
  Every existing parity, oracle and itest suite runs with it off and is unchanged.
- world serves on the port itself, each zone on port + 1 + (its UDP port - `server.zones.ports.low`), 127.0.0.1
  only, GET /metrics, Prometheus text 0.0.4, no authentication. axum 0.8 (already used by the loginserver), no
  other new dependency.
- Counters, gauges and histograms are atomics with fixed buckets (100 us to 1 s), no per-sample storage. The Lua
  hook is a default no-op `QuestHost::timing_on` / `quest_timing` (a fork's host does not need to change).
- Cost: a 25 bot, 3 minute soak (`SOAK_BOTS=25 SOAK_MINS=3`, `SOAK_METRICS=1` for the run with metrics on),
  zone tick wall time p50 2218 us off / 1784 us on (start zone) and 346 / 367 us (neighbour zone); the
  differences are small and not in one direction; one run each, not a repeated A/B, and p95 and max are
  dominated by spikes (44 to 54 ms and 0.8 to 1.9 s in these runs).
  The 10 minute, 25 bot run (13 to 17 thousand ticks per zone): tick wall p50 2022 us off / 2000 us on (start zone),
  350 / 388 us (neighbour zone); p95 57.3 / 53.0 ms and 3.8 / 2.2 ms; the maxima are multi-second stalls in both
  modes (2.6 / 2.2 s and 3.3 / 4.4 s), so the tail is not attributable to metrics. The tick CPU
  series cannot resolve 1% (the OS thread timer ticks at 15.6 ms), so the cost was bounded by the work: per
  tick about nine phase observations plus nine gauge stores and a lock for the last-minute window, per packet one
  map lookup and three atomic adds, per Lua handler two map lookups; microseconds against a 32 ms tick.
- Not in v1: loginserver's own page (its link state is `world_login_link_up`), world aggregating the zones,
  a Grafana dashboard, alerts, per-player network statistics. `#perf` shows the last minute for the tick and
  totals since boot for opcodes and Lua scripts.
- Tests: unit tests for the format, buckets, label escaping and the localhost-only server; zone tests for the
  tick phases, gauges, opcode and Lua series, `#perf`, and that nothing listens with metrics off; the eq-bot
  full-flow scenario scrapes the zone pages with a bot logged in.

- Lua: `Mob:SetAppearance` (NPC appearance / a client sitting flag + the animation packet, values 0..4), `Mob:GetDefaultRaceSize([race[, gender]])`, `Client:CountItem` (live inventory, stack counts charges), `eq.get_owner()`, `Client:GetGMStatus` (= Admin).

- Client::SendToGuildHall as `Server::send_to_guild_hall(client)` (guild hall instance kept in bucket `guild-hall-instance-<guild>`, expiry `Instances:GuildHallExpirationDays`, arrival (-1,-1,3.34) in zone 345); upstream does not check that the client is in a guild.
- Lua: `Mob:SendSpellEffect` (OP_SpellEffect to the client, zone wide or close by; `perm_effect` / nimbus not kept).
- Lua: `eq.get_initiator`, `eq.check_title` / `eq.enable_title` (the initiator's `player_titlesets`), `Client:NotifyNewTitlesAvailable`.

- Extension points (default = stock behaviour): `ZoneHooks::transfer_check` (called from ground drop and pickup, the alt currency merchant handlers, parcel send/retrieve, trader on / trader shop click / bazaar-by-parcel buy, barter, guild bank and guild tribute donations), `corpse_loot_check` (OP_LootRequest, async), `tradeskill_supply` / `tradeskill_take_supply` (Object::HandleAutoCombine can take missing components from somewhere else, all or nothing); `CorpseLoot::kill_looters` remembers who had loot rights before the corpse unlocked.
- Lua: `eq.get_class_name(class[, level])` (GetClassIDName titles by level), `eq.item_link(id | ItemInst)` (no charges/augments in the link), `Mob:FindGroundZ(x, y[, z_offset])`.

- `NpcHooks` for forks (defaults = stock): `before_populate` (start of PopulateZoneSpawnList), `npc_type` (a spawn2 NPC is created from a replacement NpcType, e.g. scaled stats), `extra_spell_lists` (npc_spells lists whose entries for the NPC level are added to its own list, optionally only the best entry of a spell type).

- `NpcHooks::loot_item` / `loot_item_candidates` (defaults = stock): a drop may become another known item when an NPC is given its loot (the candidates are loaded before the roll).
- Lua (W4c): `eq.is_task_active`, `eq.is_task_activity_active` (the initiator), `eq.self_cast` (SpellFinished on the initiator), `Client:AddLevelBasedExp([pct[, max_level[, ignore_mods]]])` (shortcut: through the kill-experience path, `LevelBasedEXPMods` not applied), `Client:GetPVP` / `SetPVP` (flag, PVP_ON / order message, appearance, save), `Client:LearnRecipe` (REPLACE into `char_recipe_list`, learn message), `Client:GetCharacterFactionLevel`, `Client:GetModCharacterFactionLevel` (shortcut: the alliance-spell and item faction bonuses are 0).
