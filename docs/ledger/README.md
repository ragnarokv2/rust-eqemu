# Replacement ledger

Written by `cargo run -p eq-ledger -- write`; do not edit. One row per upstream unit, in one
file per inventory. Upstream is EQEmu 1d9cb5c7cc56febe2134bb25bc0a29d09072556d; its inventories are the files of `upstream/`,
taken from the C++ tree by `eq-ledger extract`. The plan this belongs to is
`docs/replacement-plan.md` (section 3).

| Inventory | File | Upstream units | Excluded | In scope | Present | Missing | Unknown | In scope and not named by eq-bot |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Zone client opcodes | `zone-client-opcodes.tsv` | 331 | 8 | 323 | 323 | 0 | 0 | 236 |
| World client opcodes | `world-client-opcodes.tsv` | 20 | 0 | 20 | 13 | 7 | 0 | 15 |
| Server-to-server opcodes a program handles | `server-opcodes.tsv` | 385 | 0 | 385 | 376 | 9 | 0 | not counted |
| GM commands | `gm-commands.tsv` | 164 | 1 | 163 | 162 | 1 | 0 | 152 |
| `#set`, `#show` and `#find` sub commands | `gm-sub-commands.tsv` | 134 | 1 | 133 | 132 | 1 | 0 | 133 |
| Quest events | `quest-events.tsv` | 150 | 6 | 144 | 107 | 37 | 0 | 138 |
| Lua API | `lua-api.tsv` | 4680 | 103 | 4577 | 3570 | 1007 | 0 | 4551 |
| Spell effect ids | `spell-effects.tsv` | 527 | 43 | 484 | 347 | 137 | 0 | not counted |
| Rules | `rules.tsv` | 1003 | 157 | 846 | 629 | 217 | 0 | not counted |
| Upstream functions | `functions.tsv` | 14760 | 7727 | 7033 | 1781 | 0 | 5252 | not counted |
| Database tables | `db-tables.tsv` | 250 | 40 | 210 | 209 | 1 | 0 | not counted |
| Database update entries | `db-updates.tsv` | 299 | 0 | 299 | 0 | 299 | 0 | not counted |
| Developer tools | `dev-tools.tsv` | 32 | 5 | 27 | 1 | 26 | 0 | not counted |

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

Of the 236 rows in scope that no eq-bot file names, 208 have a RoF2 number and 28 have none. Of the 208 with a number: 41 are decoded by the RoF2 patch, the upstream handler of 144 tests the packet's size and that of 46 reads nothing from the packet.

Excluded: S2 mercenaries: 8.

### World client opcodes (`world-client-opcodes.tsv`)

Unit: a `case OP_x` label of `world/client.cpp`. Present: `OP_x` is in the pattern of a `match` arm in `crates/world/src`. Bot: an eq-bot file names `OP_x`.

Missing (7): `OP_ApproveWorld`, `OP_CrashDump`, `OP_LoginComplete`, `OP_LoginUnknown1`, `OP_LoginUnknown2`, `OP_WearChange`, `OP_WorldClientReady`.

### Server-to-server opcodes a program handles (`server-opcodes.tsv`)

Unit: a program and a `ServerOP_x` it has a `case` label or an `OnMessage` registration for. Present: the crate that replaces the program has a `match` on `op` or `opcode` with an arm whose pattern holds the opcode's number, as a literal, inside a range, or as a constant of that crate with that value. What a program sends is not counted.

Missing (9): `world ServerOP_WebInterfaceCall`, `zone ServerOP_ChangeSharedMem`, `zone ServerOP_LFGuildUpdate`, `zone ServerOP_Petition`, `zone ServerOP_QGlobalDelete`, `zone ServerOP_QGlobalUpdate`, `zone ServerOP_RaidNote`, `zone ServerOP_RefreshCensorship`, `zone ServerOP_SpawnPlayerCorpse`.

### GM commands (`gm-commands.tsv`)

Unit: a `command_add` call of `zone/command.cpp`. Present: the name of its C++ function (`"command_x"`) is the pattern of a `match` arm in `crates/zone/src`. Bot: a string in an eq-bot file holds `#name`.

Excluded: S1 bots: 1.

Missing (1): `#gearup`.

### `#set`, `#show` and `#find` sub commands (`gm-sub-commands.tsv`)

Unit: a `Cmd{.cmd, .fn}` entry of `zone/gm_commands/set.cpp`, `show.cpp` or `find.cpp`. Present: the name of its C++ function (`"SetHaste"`) is the pattern of a `match` arm in `crates/zone/src`. Bot: a string in an eq-bot file holds `#set name`.

Excluded: S1 bots: 1.

Missing (1): `#set zone`.

### Quest events (`quest-events.tsv`)

Unit: an event code of `zone/event_codes.h`. Present: `crates/eq-quest-lua` maps a variant of its `Event` enum to the event's Lua function name (`Event::Say => "event_say"`), and a file of `crates/zone/src` or `crates/eq-quest-lua/src` uses that variant as a value, that is outside the pattern of a `match` arm and outside an array (which is how an event is fired). Bot: a string in an eq-bot file holds `function event_x`.

Excluded: S1 bots: 6.

Missing (37): `EVENT_ATTACK`, `EVENT_AGGRO_SAY`, `EVENT_CAST_BEGIN`, `EVENT_HATE_LIST`, `EVENT_SPELL_EFFECT_BUFF_TIC_CLIENT`, `EVENT_SPELL_EFFECT_BUFF_TIC_NPC`, `EVENT_GROUP_CHANGE`, `EVENT_ITEM_TICK`, `EVENT_DESTROY_ITEM`, `EVENT_FEIGN_DEATH`, `EVENT_WEAPON_PROC`, `EVENT_AUGMENT_ITEM`, `EVENT_UNAUGMENT_ITEM`, `EVENT_AUGMENT_INSERT`, `EVENT_AUGMENT_REMOVE`, `EVENT_ENTER_AREA`, `EVENT_LEAVE_AREA`, `EVENT_USE_SKILL`, `EVENT_CONSIDER_CORPSE`, `EVENT_ALT_CURRENCY_MERCHANT_BUY`, `EVENT_ALT_CURRENCY_MERCHANT_SELL`, `EVENT_MERCHANT_OPEN`, `EVENT_MERCHANT_BUY`, `EVENT_MERCHANT_SELL`, `EVENT_MERCHANT_PRESELL`, `EVENT_AUGMENT_INSERT_CLIENT`, `EVENT_AUGMENT_REMOVE_CLIENT`, `EVENT_ITEM_CLICK_CLIENT`, `EVENT_ITEM_CLICK_CAST_CLIENT`, `EVENT_DESTROY_ITEM_CLIENT`, `EVENT_LOOT_ADDED`, `EVENT_ENTITY_VARIABLE_DELETE`, `EVENT_ENTITY_VARIABLE_SET`, `EVENT_ENTITY_VARIABLE_UPDATE`, `EVENT_AA_LOSS`, `EVENT_SPELL_BLOCKED`, `EVENT_PET_COMMAND`.

### Lua API (`lua-api.tsv`)

Unit: a name a quest script can use, from the luabind registrations of `zone/lua_*.cpp`: a method or property of a class, a function of a namespace (`eq.x`), a constant (`Slot.x`). Overloads of one name are one unit. Present: the Rust bindings register that name: for a method or property, `eq_quest_lua::api_list` lists it for the class (it records what each binding's own registration code adds; `Entity`, `Mob`, `Client`, `NPC` and `Corpse` share one Rust type, so a name registered there counts for all five); for a function or constant, a fresh Lua state has it in the global table of that name. Bot: a string in an eq-bot file holds `:Name`, `.name` or `Table.name`.

Excluded: S1 bots: 74; S2 mercenaries: 29.

Missing (1007), by the first word of the unit: eq 394, Client 232, Mob 154, Zones 40, NPC 32, EntityList 29, ItemInst 16, Inventory 13, MySQLPreparedStmt 10, ExpSource 8, Spawn 8, Raid 7, Entity 6, Event 6, Group 6, Object 6, Expedition 5, InventoryWhere 5, Random 5, Database 4, Door 4, Corpse 3, ExpeditionLockMessage 3, HateEntry 2, Spell 2, Item 1, NPCLootList 1, RuleB 1, RuleI 1, RuleR 1, RuleS 1, Skill 1.

### Spell effect ids (`spell-effects.tsv`)

Unit: an id of `namespace SpellEffect` in `common/spdat.h`. Excluded: no file of `zone/`, `world/` or `common/` names the id (nothing to port), or only bot and mercenary files do. Present: a file of `crates/zone/src` uses the id's number (a literal, or a constant of the crate with that value) in one of these forms: the pattern of a `match` arm or a `matches!`, `== N` / `!= N`, `[..].contains(..)`, each on an expression that names `effect`, `effect_id`, `effectid` or `spa` (or is `fx.id`, `e.id` or `e` in a file whose name starts with `spell`, or in `aa_bonuses.rs`); an argument passed to a function parameter with one of those four names (`buff_effect_sum(id, 59)`); or any use, outside its definition, of a constant named `SE_x` or of a constant that carries the id's upstream name (`DAMAGE_SHIELD` for `DamageShield`, case and underscores ignored). An id handled in a form the scan does not know reads as missing until `evidence.tsv` names the place. The note of a missing row lists the upstream files that name the id.

Excluded: no upstream code names it: 43.

Missing: 137 rows, listed in the file.

### Rules (`rules.tsv`)

Unit: a rule of `common/ruletypes.h`. Present: its name (`"Category:Name"`) is a string literal in a Rust file that is not a test and not the generated list `rule_defaults.rs`. A rule that is not present is loaded and can be set, and nothing reads it.

Excluded: S1 bots: 142; S2 mercenaries: 15.

Missing (217), by the first word of the unit: Spells 52, Character 46, Combat 32, QueryServ 19, Zone 8, NPC 7, TaskSystem 7, Map 6, Aggro 5, Skills 4, DynamicZone 3, HotReload 3, Pets 3, Bazaar 2, Chat 2, Cheat 2, EventLog 2, Range 2, AA 1, Analytics 1, Client 1, Command 1, Console 1, Expedition 1, GM 1, Guild 1, Items 1, Logging 1, Pathing 1, World 1.

### Upstream functions (`functions.tsv`)

Unit: a function name with a body in a `.cpp` file of `zone/`, `world/`, `loginserver/`, `ucs/`, `queryserv/`, `eqlaunch/`, `shared_memory/`, `client_files/` or `common/` (overloads in one file are one unit). Excluded: the files of a scope decision, the Lua and GM command files that have their own inventory, and third-party code. Present means cited, not ported: the text of a non-test Rust file contains the qualified name (`Mob::CalcMaxHP`), or, for a function without a class, the name as a word of 8 or more characters. Unknown: no Rust file cites it; the function may be ported under another name, folded into another function, or absent. A row leaves `unknown` when a Rust file cites the name or `evidence.tsv` names the Rust code or the reason it is not needed.

Excluded: S1 bots: 785; S2 mercenaries: 232; S3 Perl: 3029; S4 client versions other than RoF2: 131; S6b telnet console: 56; counted in gm-commands and gm-sub-commands: 306; counted in lua-api: 2915; third-party library: 273.

### Database tables (`db-tables.tsv`)

Unit: a table with a generated repository in `common/repositories/base/`. Present: `crates/eq-db-repos/src/tables/<table>.rs` exists.

Excluded: S1 bots: 23; S2 mercenaries: 17.

Missing (1): `launcher`.

### Database update entries (`db-updates.tsv`)

Unit: a `ManifestEntry` of `common/database/database_update_manifest.h` or `database_update_manifest_custom.h` (the bot manifest is out with S1). Present: the entry's description is a string literal in a non-test Rust file, which is how a Rust copy of the manifest would carry it.

Missing (299), by the first word of the unit: main 298, custom 1.

### Developer tools (`dev-tools.tsv`)

Unit: a program folder of `utils/` or a program file of `utils/scripts`. Present: only by an entry in `evidence.tsv` that names the Rust program; nothing is detected.

Excluded: S5 acts on the C++ source tree: 5.

Missing (26): `utils/EQExtractor2`, `utils/TaskMaster`, `utils/doc_scripts`, `utils/raceconstantrename`, `utils/combat-sim`, `utils/xmltojson`, `utils/scripts/Examples/ListIteration.pl`, `utils/scripts/Examples/SpawnManipulation.pl`, `utils/scripts/build/should-release/main.go`, `utils/scripts/build/windows-build.ps1`, `utils/scripts/convert_maps_to_mmfs.pl`, `utils/scripts/export_spells.pl`, `utils/scripts/factionmod.pl`, `utils/scripts/generate_salvage.py`, `utils/scripts/generators/log-alias-generator.pl`, `utils/scripts/import_13th_floor.pl`, `utils/scripts/import_showeq`, `utils/scripts/import_spells.pl`, `utils/scripts/linux_installer/install.sh`, `utils/scripts/opcode_scripts/conf_to_oplist.pl`, `utils/scripts/opcode_scripts/oplist_to_conf.pl`, `utils/scripts/parse_crashes.pl`, `utils/scripts/ppreader.pl`, `utils/scripts/serialize_items.pl`, `utils/scripts/struct_fields.sh`, `utils/scripts/throwpackets.pl`.

## Counts that are not part of the check

Lines of `PORTING_STATUS.md` that contain "not ported": 74; "not live-tested": 22. These are
written here by `write` and are not compared by `check`, so an edit of that file does not make the
ledger stale.
