# Replacement ledger

Written by `cargo run -p eq-ledger -- write`; do not edit. One row per upstream unit, in one
file per inventory. Upstream is EQEmu 1d9cb5c7cc56febe2134bb25bc0a29d09072556d; its inventories are the files of `upstream/`,
taken from the C++ tree by `eq-ledger extract`. The plan this belongs to is
`docs/replacement-plan.md` (section 3).

| Inventory | File | Upstream units | Excluded | In scope | Present | Missing | Unknown | In scope and not named by eq-bot |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Zone client opcodes | `zone-client-opcodes.tsv` | 331 | 8 | 323 | 323 | 0 | 0 | 228 |
| World client opcodes | `world-client-opcodes.tsv` | 20 | 0 | 20 | 20 | 0 | 0 | 5 |
| Server-to-server opcodes a program handles | `server-opcodes.tsv` | 385 | 0 | 385 | 385 | 0 | 0 | not counted |
| GM commands | `gm-commands.tsv` | 164 | 1 | 163 | 163 | 0 | 0 | 113 |
| `#set`, `#show` and `#find` sub commands | `gm-sub-commands.tsv` | 134 | 1 | 133 | 133 | 0 | 0 | 131 |
| Quest events | `quest-events.tsv` | 150 | 8 | 142 | 142 | 0 | 0 | 113 |
| Lua API | `lua-api.tsv` | 4680 | 112 | 4568 | 4536 | 32 | 0 | 4508 |
| Spell effect ids | `spell-effects.tsv` | 527 | 65 | 462 | 462 | 0 | 0 | not counted |
| Rules | `rules.tsv` | 1003 | 198 | 805 | 805 | 0 | 0 | not counted |
| Upstream functions | `functions.tsv` | 14760 | 8264 | 6496 | 4475 | 0 | 2021 | not counted |
| Database tables | `db-tables.tsv` | 250 | 40 | 210 | 210 | 0 | 0 | not counted |
| Database update entries | `db-updates.tsv` | 299 | 0 | 299 | 299 | 0 | 0 | not counted |
| Developer tools | `dev-tools.tsv` | 32 | 15 | 17 | 12 | 5 | 0 | not counted |

## States

- `present`: the Rust source has the unit by the test written under the inventory below. It is a
  test of names and numbers. It does not say that the Rust code behaves like the C++. In the
  function inventory it means only that a Rust file cites the function's name.
- `missing`: that test found nothing.
- `unknown`: only in the function inventory: no Rust file cites the function.
- `excluded`: out by a scope decision of `docs/replacement-plan.md` section 2 (`S1` .. `S6b`), or for
  the reason written in the row.

The states above `present` in the plan (`tested`, `oracle`, `differential`, `live`) are not assigned
by this tool yet. The last column of the table is the count for gate G7: rows in scope that no file
of `crates/eq-bot` names.

## The check

`cargo run -p eq-ledger -- check` runs in CI. It fails when a file here is not what `write` produces
from the current source (run `write` and commit the result), and when a count of `missing`,
`unknown` or "not named by eq-bot" is higher than its line in `ratchet.tsv`. `write` lowers the
numbers of `ratchet.tsv` and never raises them: a count may only get worse by editing that file by
hand, in the same commit.

`evidence.tsv` is the one file here that is written by hand: `inventory`, `unit`, `present` or
`excluded`, a path, a text. For `present` the path must exist and contain the text; for `excluded`
the text is the reason. An entry applies only to a row the scan left `missing` or `unknown`.

## How each inventory is counted

### Zone client opcodes (`zone-client-opcodes.tsv`)

Unit: an opcode of `ConnectedOpcodes` / `ConnectingOpcodes` in `zone/client_packet.cpp`. Present: `OP_x` is in the pattern of a `match` arm in `crates/zone/src`. Bot: an eq-bot file names `OP_x`. The note says which table has the opcode and what upstream gives for sending it: its number in `utils/patches/patch_RoF2.conf` (without one a RoF2 client cannot send it), whether the RoF2 patch decodes it (`common/patches/rof2_ops.h`: the client's layout differs from the server's), and the first test of the packet's size in upstream's handler, or that the handler reads nothing from the packet.

Of the 228 rows in scope that no eq-bot file names, 200 have a RoF2 number and 28 have none. Of the 200 with a number: 38 are decoded by the RoF2 patch, the upstream handler of 137 tests the packet's size and that of 46 reads nothing from the packet.

Excluded: S2 mercenaries: 8.

### World client opcodes (`world-client-opcodes.tsv`)

Unit: a `case OP_x` label of `world/client.cpp`. Present: `OP_x` is in the pattern of a `match` arm in `crates/world/src`. Bot: an eq-bot file names `OP_x`. The note is the opcode's number in `utils/patches/patch_RoF2.conf`; without one a RoF2 client cannot send it.

Of the 5 rows in scope that no eq-bot file names, 0 have a RoF2 number and 5 have none.

### Server-to-server opcodes a program handles (`server-opcodes.tsv`)

Unit: a program and a `ServerOP_x` it has a `case` label or an `OnMessage` registration for. Present: the crate that replaces the program has a `match` on `op` or `opcode` with an arm whose pattern holds the opcode's number, as a literal, inside a range, or as a constant of that crate with that value. What a program sends is not counted.

### GM commands (`gm-commands.tsv`)

Unit: a `command_add` call of `zone/command.cpp`. Present: the name of its C++ function (`"command_x"`) is the pattern of a `match` arm in `crates/zone/src`. Bot: a string in an eq-bot file holds `#name`.

Excluded: S1 bots: 1.

### `#set`, `#show` and `#find` sub commands (`gm-sub-commands.tsv`)

Unit: a `Cmd{.cmd, .fn}` entry of `zone/gm_commands/set.cpp`, `show.cpp` or `find.cpp`. Present: the name of its C++ function (`"SetHaste"`) is the pattern of a `match` arm in `crates/zone/src`. Bot: a string in an eq-bot file holds `#set name`.

Excluded: S1 bots: 1.

### Quest events (`quest-events.tsv`)

Unit: an event code of `zone/event_codes.h`. Present: `crates/eq-quest-lua` maps a variant of its `Event` enum to the event's Lua function name (`Event::Say => "event_say"`), and a file of `crates/zone/src` or `crates/eq-quest-lua/src` uses that variant as a value, that is outside the pattern of a `match` arm and outside an array (which is how an event is fired). Bot: a string in an eq-bot file holds `function event_x`.

Excluded: S1 bots: 6; upstream 1d9cb5c has the Lua handler but no call site raises it: 1; upstream 1d9cb5c never raises it (event_codes.h: "Unused, keeping so event IDs don't get out of wack"): 1.

### Lua API (`lua-api.tsv`)

Unit: a name a quest script can use, from the luabind registrations of `zone/lua_*.cpp`: a method or property of a class, a function of a namespace (`eq.x`), a constant (`Slot.x`). Overloads of one name are one unit. Present: the Rust bindings register that name: for a method or property, `eq_quest_lua::api_list` lists it for the class (it records what each binding's own registration code adds; `Entity`, `Mob`, `Client`, `NPC` and `Corpse` share one Rust type, so a name registered there counts for all five); for a function or constant, a fresh Lua state has it in the global table of that name. Bot: a string in an eq-bot file holds `:Name`, `.name` or `Table.name`.

Excluded: S1 bots: 74; S1 bots: a call about the bots of a hate list or an area: 9; S2 mercenaries: 29.

Missing (32): `Client:CampAllBots`, `Client:GetBotCreationLimit`, `Client:GetBotRequiredLevel`, `Client:GetBotSpawnLimit`, `Client:SetBotCreationLimit`, `Client:SetBotRequiredLevel`, `Client:SetBotSpawnLimit`, `Client:UseDiscipline`, `Entity:CastToBot`, `Entity:CastToMerc`, `EntityList:GetBotByID`, `EntityList:GetBotByName`, `EntityList:GetBotList`, `EntityList:GetBotListByCharacterID`, `EntityList:GetBotListByClientName`, `EntityList:GetBotOwnerByBotEntityID`, `EntityList:GetBotOwnerByBotID`, `EntityList:GetRandomBot`, `EntityList:SignalAllBotsByOwnerCharacterID`, `EntityList:SignalAllBotsByOwnerName`, `EntityList:SignalBotByBotID`, `EntityList:SignalBotByBotName`, `Event.bot_create`, `Event.equip_item_bot`, `Event.unequip_item_bot`, `NPCLootList.entries (property)`, `eq.get_bot_class_by_id`, `eq.get_bot_gender_by_id`, `eq.get_bot_ids_by_character_id`, `eq.get_bot_level_by_id`, `eq.get_bot_name_by_id`, `eq.get_bot_race_by_id`.

### Spell effect ids (`spell-effects.tsv`)

Unit: an id of `namespace SpellEffect` in `common/spdat.h`. Excluded: no file of `zone/`, `world/` or `common/` names the id (nothing to port), or only bot and mercenary files do. Present: a file of `crates/zone/src` uses the id's number (a literal, or a constant of the crate with that value) in one of these forms: the pattern of a `match` arm or a `matches!`, `== N` / `!= N`, `[..].contains(..)`, each on an expression that names `effect`, `effect_id`, `effectid` or `spa` (or is `fx.id`, `e.id` or `e` in a file whose name starts with `spell`, or in `aa_bonuses.rs`); an argument passed to a function parameter with one of those four names (`buff_effect_sum(id, 59)`); or any use, outside its definition, of a constant named `SE_x` or of a constant that carries the id's upstream name (`DAMAGE_SHIELD` for `DamageShield`, case and underscores ignored). An id handled in a form the scan does not know reads as missing until `evidence.tsv` names the place. The note of a missing row lists the upstream files that name the id.

Excluded: BandolierSlots (the effect) is stored and nothing reads it: 1; Display: only the spdat tables name it: 1; FactionModPct is stored and nothing reads it (the switch only breaks): 1; NimbleEvasion is stored and nothing reads it: 1; PetDiscipline is stored and nothing reads it: 1; PotionBeltSlots (the effect) is stored and nothing reads it: 1; ReduceApplyPoisonTime is stored and nothing reads it: 1; SetBreathLevel is stored and nothing reads it: 1; SpellSlotIncrease is stored and nothing reads it: 1; SympatheticProc: the C++ cannot fire it (kept as upstream, see PORTING_STATUS): 1; TwoHandBash is stored by bonuses.cpp and nothing reads it: 1; a dead bonus: ReduceSkill is stored and nothing reads it: 1; handled by the client (the SpellEffect switch only breaks): 2; no upstream code names it: 43; only a bot reads it (spells.cpp keeps a break): 1; the SpellEffect switch only breaks (handled by the client): 1; the SpellEffect switch only breaks (the client does it): 6.

### Rules (`rules.tsv`)

Unit: a rule of `common/ruletypes.h`. Present: its name (`"Category:Name"`) is a string literal in a Rust file that is not a test and not the generated list `rule_defaults.rs`. A rule that is not present is loaded and can be set, and nothing reads it.

Excluded: S1 bots: 142; S1 bots: read only by Client::SendBotCommandHelpWindow: 1; S1 bots: read only for bot pets: 1; S1 bots: the cross zone spell packets that name a bot: 1; S2 mercenaries: 15; S2 mercenaries: the cross zone spell packets that name a merc: 1; S4 client versions other than RoF2: the Titanium projectile item id: 1; S4 client versions other than RoF2: where a Titanium client starts: 1; developer visual debug: an appearance effect on every z correction: 1; developer visual debug: appearance effects on every position update: 1; developer visual debug: marker NPCs along a path: 1; no upstream reader at 1d9cb5c (declared in ruletypes.h, never read): 24; read by Client::SendSpellAnim, which no client code calls (only Bot::SendSpellAnim does: S1 bots): 1; read only by the Titanium and UF decoders of upstream (S4 client versions other than RoF2): 1; the MQGhost detector is deliberately not armed (see cheat_manager.rs: Fixed vs C++): 1; the MQGhost detector is deliberately not armed (see cheat_manager.rs: Fixed vs C++, the RoF2 client has no OP_MovementHistoryList): 1; uploads the crash dumps of the C++ programs to the EQEmu analytics server; the Rust programs have no such reporter: 1; upstream reads Casting:AvgSpellProcsPerMinute (spell_effects.cpp) instead; this name is never read at 1d9cb5c: 1; upstream reads TasksSystem:KeepOneRecordPerCompletedTask (task_client_state.cpp) instead; this name is never read at 1d9cb5c: 1; upstream reads it only inside commented-out code of Client::SummonItem (inventory.cpp): 1.

### Upstream functions (`functions.tsv`)

Unit: a function name with a body in a `.cpp` file of `zone/`, `world/`, `loginserver/`, `ucs/`, `queryserv/`, `eqlaunch/`, `shared_memory/`, `client_files/` or `common/` (overloads in one file are one unit). Excluded: the files of a scope decision, the Lua and GM command files that have their own inventory, and third-party code. Present means cited, not ported: the text of a non-test Rust file contains the qualified name (`Mob::CalcMaxHP`), or, for a function without a class, the name as a word of 8 or more characters. Unknown: no Rust file cites it; the function may be ported under another name, folded into another function, or absent. A row leaves `unknown` when a Rust file cites the name or `evidence.tsv` names the Rust code or the reason it is not needed.

Excluded: #lootsim counts the loot of a throwaway NPC; no record flag is needed: 2; BeamDirectional's end point; the Rust beam measures the angle off the caster's heading: 1; Client, NPC (npc_init_mana), Bot and Merc override it; the base version serves no live mob: 1; S1 bots: 871; S1 bots: the heal rotations of bots: 42; S1 bots: the spell type helpers of bots: 20; S2 mercenaries: 278; S3 Perl: 3034; S3 Perl: only QuestManager::toggledoorstate calls it, which only embparser_api.cpp (Perl) binds: 1; S3 Perl: only perl_object.cpp (and the zone's web API, api_service.cpp) call it: 8; S3 Perl: the registry of quest interfaces (Perl and Lua); the port has Lua only: 2; S4 client versions other than RoF2: 135; S6b telnet console: 58; a debug check nothing upstream calls: 1; a destructor: 14; a destructor: the Door is dropped with the entity list: 1; a destructor: the SwarmInfo is dropped with its NPC: 1; a destructor: the corpse is dropped with the entity list: 1; a destructor: the entity list is dropped with the server: 1; a destructor: the link task ends with the zone: 1; a destructor: the list is dropped with its mob: 1; a destructor: the object is dropped with the entity list: 1; a destructor: the spawn point is dropped with the zone's list: 1; an index accessor; the ability timers are named fields here (combat.summon, combat.enrage): 1; bot code and a pet exp path where it is always false; clients use EntityList::IsInSameGroupOrRaidGroup: 1; bot heal rotations only: 6; bots only: 1; called only from Zone::~Zone: the auth list is dropped with the Zone value: 1; constructor reset of the AI timers; a Rust NPC is built with its timers set: 1; counted in gm-commands and gm-sub-commands: 306; counted in lua-api: 2915; disables the timers before teardown; the zone drops its entities: 1; forwards to the zone's id, which the Rust code reads directly: 1; forwards to the zone's version, which the Rust code reads directly: 1; frees the buff array; a Vec is freed on drop: 2; never called upstream: 2; never called upstream (declared and defined in corpse.h/.cpp only): 1; never called upstream (declared in worldserver.h only): 1; never called upstream (no caller of worldserver.GetIP): 1; never called upstream (no caller of worldserver.GetPort): 1; never called upstream (no caller of zone->ClearEXPModifierByCharacterID): 1; never called upstream (only declared in hate_list.h and defined): 1; never called upstream (only itself, for the augments): 39; no caller: declared in task_client_state.h, called nowhere (grep zone/ world/ common/, Lua and Perl included): 1; no caller: empty (nyi) body, and grep over zone/ world/ common/ finds only the definition and the declaration in zone/raids.h: 3; no caller: grep of AmIPuller over zone/ world/ common/ finds only the declaration in zone/groups.h: 1; no caller: grep of ClearGroupAAs over zone/ world/ common/ finds only the declaration in zone/client.h and the definition: 1; no caller: grep of GetRaidMainAssistOne over zone/ world/ common/ finds only the definition and the declaration in zone/raids.h: 1; no caller: grep of GetSharedTasks( over zone/ world/ common/ finds only the definition: 1; no caller: grep of IsSharedTaskLeader( over zone/ world/ common/ finds only the definition: 1; no caller: grep of RefreshAllGuildInfo( over zone/ world/ common/ finds only the definition: 1; no caller: grep of SendAllRankNames( over zone/ world/ common/ finds only the definition: 1; no caller: grep of SendGuildMemberDelete( over zone/ world/ common/ finds only the definition: 1; no caller: grep of SendGuildMemberDetails( over zone/ world/ common/ finds only the Client and EntityList definitions: 2; no caller: grep of SendGuildMemberRename( over zone/ world/ common/ finds only the Client and EntityList definitions: 2; no caller: grep of SendGuildRenameGuild( over zone/ world/ common/ finds only the Client and EntityList definitions: 2; no caller: grep of SendMembersMessage( over zone/ world/ common/ finds only the definition (SendMembersMessageID is the one used): 1; no caller: grep of SendRaidMove( over zone/ world/ common/ finds only the definition and the declaration in zone/raids.h (callers use SendRaidMoveAll): 1; no caller: grep of SendToWorldSendGuildMembersList( over zone/ world/ common/ finds only the definition: 1; no caller: grep of world/ zone/ common/ finds no call of EQLConfig::StartZone (the StartZone calls are LauncherLink's own): 1; no caller: grep of world/ zone/ common/ finds no call of LauncherLink::Shutdown (the Shutdown() calls are EventLoop's, WorldBoot's and zone's): 1; no caller: grep of world/ zone/ common/ finds no call of the world Client method (the only other definition is zone/tribute.cpp's own Client): 1; no caller: grep of world/ zone/ common/ finds no call of the world Client method (world sends through WorldGuildManager::SendGuildTributeFavorAndTimer; zone has its own Client): 1; no caller: grep of world/ zone/ common/ for BootZone( finds only the definition: 1; no caller: grep of world/ zone/ common/ for ClientList Get(ip, port) finds only the definition: 1; no caller: grep of world/ zone/ common/ for ContainsZone( finds only the definition: 1; no caller: grep of world/ zone/ common/ for GetZoneDetails( finds only the definition: 1; no caller: grep of world/ zone/ common/ for GetZoneIDList finds only the definition: 1; no caller: grep of world/ zone/ common/ for GetZoneList( finds only the definition (callGetZoneList is a different function): 1; no caller: grep of world/ zone/ common/ for RebootZone( finds only the definition: 1; no caller: grep of world/ zone/ common/ for SendKeepAlive finds only the declaration and definition: 1; no caller: grep of world/ zone/ common/ for get_file_size finds only the definition: 1; no caller: only BaseGuildManager's DeleteGuild/RenameGuild/SetGuildLeader/SetGuildMOTD/SetGuildURL/SetGuildChannel (common/guild_base.cpp) call it, and world never calls those (grep of world/*.cpp for guild_mgr calls): 1; no caller: only BaseGuildManager::DeleteGuild (common/guild_base.cpp) calls it, and world never calls that (grep of world/*.cpp for guild_mgr calls): 1; no caller: only BaseGuildManager::SetGuildLeader (common/guild_base.cpp) calls it, and world never calls that (grep of world/*.cpp for guild_mgr calls): 1; no caller: only EntityList::SendTraders calls it, and nothing calls SendTraders (grep zone/ world/ common/): 2; no caller: only entity_list.SendGuildMemberLevel is called (guild_mgr.cpp); grep finds no call of the Client method: 1; no caller: only entity_list.SendGuildMemberPublicNote is called (guild_mgr.cpp); grep finds no call of the Client method: 1; no caller: only entity_list.SendGuildMemberRankAltBanker is called (guild_mgr.cpp); grep finds no call of the Client method: 1; no caller: only its own log line names it (grep zone/ world/ common/): 1; no caller: only named in comments of the packet struct headers (grep zone/ world/ common/): 1; no caller: only the Client::GetActiveTaskID wrapper in client.h, which nothing calls (grep zone/ world/ common/, Lua and Perl included): 1; no caller: only the Client::GetTaskStartTime wrapper in client.h, which nothing calls (grep zone/ world/ common/, Lua and Perl included): 1; no caller: only the Client::IsTaskActivityCompleted wrapper in client.h, which nothing calls (grep zone/ world/ common/, Lua and Perl included): 1; no caller: only the declaration in zone/entity.h; grep of UpdateGuildTributes( over zone/ world/ common/ finds no call: 1; no caller: the body is compiled out under #if 0 and its only call (MakeItemLink) is commented out (grep zone/ world/ common/): 1; no caller: the only call is inside the commented-out EntityList::SendGuildJoin block of zone/guild.cpp (grep zone/ world/ common/): 1; no caller: the whole function is compiled out under #if 0 in tasks.cpp: 1; no data bucket cache: the buckets are read from the table on each call: 1; nothing upstream calls it: 6; nothing upstream calls it (a bot healing leftover): 1; only Perl and bots call it: 1; only Perl calls it: 4; only Perl calls it (Lua's get_spell_stat is GetSpellStatValue): 1; only Perl calls it (the port runs Lua quests only): 68; only Perl calls it; the faction check is CheckNPCFactionAlly (faction.rs): 1; only Perl reads the value; the Lua binding is void: 2; only bots call it (bots are not ported): 1; only bots call it; NPC stops go through MobMovementManager::StopNavigation: 1; only log messages use it: 1; only mercenaries call it: 1; only mercenaries call it (mercenaries are not ported): 1; only sets a fighting delay the client fear run never reads: 1; only the HTTP debug api uses it: 1; only the NPC destructor calls it; Drop does the same: 1; only the sidecar API and the zone's CLI tests call it (no such programs in the port): 1; only the zone's web API (api_service.cpp) calls it: 2; pathing debug markers behind Map:MobPathingVisualDebug: 1; procs are read off the live buffs; no list to clear: 2; registry plumbing; each NPC carries its own command queue: 1; registry plumbing; the queue leaves with the NPC: 1; registry plumbing; updates go out by iterating the clients: 2; resets modify_stat_ entity variables the Rust scale manager never sets: 1; singleton constructor; the state is on each NPC and the server: 1; singleton destructor: 1; sizes the C++ npc_spellseffects cache; the rows are loaded per NPC here: 1; the 4 s default under Client::SetAttackTimer and NPC::SetAttackTimer; no other mob attacks: 1; the cast state is one Option<Cast>; setting it to None is the reset: 1; the close mob list is built fresh on each call; there is no scan timer: 1; the item faction bonuses are worked out per request; no map to clear: 1; the port keeps no petition list in memory: petitions.rs reads and writes the petitions table on each request: 3; the port keeps no quest global cache: the globals are read from the quest_globals table on each call (data_bucket.rs): 4; the quest state is held by the Lua host and the zone Server, not a QuestManager singleton: 2; the zone shutdown drops the NPCs with their AI state: 1; third-party library: 273; triggered spells run without a cast or item slot here; nothing to tell apart: 1; trivial: accessor of the owner pointer; the Rust TradeState is a field of its owning client: 1; trivial: accessor returning the world database global; Rust uses World::db: 1; trivial: builds a ServerOP_RaidGroupAdd packet and frees it without sending it, so the call has no effect: 1; trivial: builds a ServerOP_RaidGroupRemove packet and frees it without sending it, so the call has no effect: 1; trivial: constructor only sets the stale/cache timers, NextCLEID = 1, reserves cache vectors and starts the EQW OnTick timer; the Rust World keeps these as fields set in World::new: 1; trivial: constructor that only sets the app pointer and ack flag of the held-packet record; Rust holds (opcode, bytes) pairs in Client::pending: 1; trivial: destructor only deletes the pending and active LauncherLink objects (Rust drops them with the maps): 1; trivial: destructor that only calls ClearGuilds (frees the guild map); Rust drops the HashMap: 1; trivial: destructor that only frees current_timer; Rust keeps an Instant: 1; trivial: destructor that only frees the held packet; the Rust (opcode, bytes) pairs in Client::pending drop themselves: 1; trivial: destructor that only frees the three timers and the template pointers: 1; trivial: destructor that only resets the state fields; the Rust TradeState is a plain value dropped with its client: 1; trivial: empty constructor: 3; trivial: empty destructor: 9; trivial: empty destructor; the Rust ClientTaskState is a plain value dropped with its client: 1; trivial: empty function body: 1; trivial: only caches the mentoree Client pointer of a raid group; Rust keeps the mentoree by name (Raid::group_mentor) and resolves it when exp is paid: 1; trivial: only erases the id from the client's dz id list (m_dynamic_zone_ids); Rust keeps no per-client list, a client's dynamic zones are the cached dzs that have it as a member: 1; trivial: only pushes the id onto the client's dz id list (m_dynamic_zone_ids); Rust keeps no per-client list, a client's dynamic zones are the cached dzs that have it as a member: 1; trivial: only reads and resets the disbandcheck flag, and EntityList::GroupProcess ignores its result; Rust keeps no disbandcheck flag: 1; trivial: only reads the forceDisband/disbandCheck flags and the member names, and EntityList::RaidProcess ignores its result: 1; trivial: setter of the m_content_database pointer; Rust uses World::db: 1; trivial: setter of the m_database pointer; Rust uses World::db: 1; upstream CLI test commands of the zone binary; the port has its own tests: 25.

### Database tables (`db-tables.tsv`)

Unit: a table with a generated repository in `common/repositories/base/`. Present: `crates/eq-db-repos/src/tables/<table>.rs` exists.

Excluded: S1 bots: 23; S2 mercenaries: 17.

### Database update entries (`db-updates.tsv`)

Unit: a `ManifestEntry` of `common/database/database_update_manifest.h` or `database_update_manifest_custom.h` (the bot manifest is out with S1). Present: the entry's description is a string literal in a non-test Rust file, which is how a Rust copy of the manifest would carry it.

### Developer tools (`dev-tools.tsv`)

Unit: a program folder of `utils/` or a program file of `utils/scripts`. Present: only by an entry in `evidence.tsv` that names the Rust program; nothing is detected.

Excluded: S5 acts on the C++ source tree: 11; S5 cannot work with the reference: PerlPacket::SetOpcode leaves OP_Unknown, so nothing is sent: 1; S5 cannot work with the reference: it needs item_fieldlist.h, which upstream does not have: 1; S5 cannot work with the reference: it reads 55 mod_ columns of faction_list, which has none: 1; S5 cannot work with the reference: its first query has an unclosed backtick: 1.

Missing (5): `utils/EQExtractor2`, `utils/TaskMaster`, `utils/scripts/Examples/ListIteration.pl`, `utils/scripts/convert_maps_to_mmfs.pl`, `utils/scripts/linux_installer/install.sh`.

## Counts that are not part of the check

Lines of `PORTING_STATUS.md` that contain "not ported": 81; "not live-tested": 21. These are
written here by `write` and are not compared by `check`, so an edit of that file does not make the
ledger stale.
