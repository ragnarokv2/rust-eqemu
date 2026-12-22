# Bots and mercenaries: the port plan

Decided 2026-12-10: S1 (bots) and S2 (mercenaries) of `docs/replacement-plan.md` come into scope. Bots and
mercenaries are upstream features (C++ commit 1d9cb5c), so they belong on public main. The Rust server
must behave as the C++ server does, quirks included.

With `Bots:Enabled` and `Mercs:AllowMercs` false (the upstream defaults), nothing changes. Every phase
below keeps that true; the bot scenarios that exist today prove it.

## Size (ledger units now `excluded`)

| Ledger file | S1 bots | S2 mercs |
|---|---|---|
| functions (C++ functions) | 968 | 281 |
| rules | 144 | 16 |
| Lua API | 83 | 29 |
| db tables | 23 | 17 |
| zone client opcodes | 0 | 8 |
| quest events | 6 | 0 |
| GM commands / sub commands | 1 / 1 | 0 |
| **total** | **1,226** | **351** |

C++ lines: bots 36k (`zone/bot.cpp` 13.5k, `botspellsai.cpp` 2.9k, `bot_database.cpp` 2.8k,
`bot_command.cpp` plus 61 files of `zone/bot_commands/`, `bot_raid.cpp`, `lua_bot.cpp`); mercs 6k
(`zone/merc.cpp`, `lua_merc.cpp`, the merc parts of `client_packet.cpp`, `zonedb.cpp`, `world`).

## Phase 0: the ledger (first commit of each track)

- `crates/eq-ledger`: S1 and S2 stop being `excluded`. Their rows become `missing` (`bot_or_merc`,
  `file_excluded` and the rule and table classifiers in `ledger.rs`).
- Raise `docs/ledger/ratchet.tsv` by hand in the same commit (CLAUDE.md allows it when the worse count is
  intended). From then on the ratchet only goes down.
- `docs/replacement-plan.md` section 2: S1 and S2 rows say "in scope (decided 2026-12-10)", and the
  paragraph on what "out of scope" means is removed. The bot manifest of S7 comes in with B1.

## Mercenaries (track M, smaller, first to finish)

| Phase | What | C++ |
|---|---|---|
| M1 | `eq-db-repos` tables: the 17 `merc_*` tables, plus `character_data` merc columns | `common/repositories/merc_*` |
| M2 | Merchant window: `OP_MercenaryDataRequest`, `OP_MercenaryDataUpdateRequest`, `OP_MercenaryHire`, the merc list and cost packets, `Mercs:*` rules | `client_packet.cpp` Handle_OP_Mercenary*, `client.cpp` merc parts |
| M3 | The `Merc` mob: load the template and stats, spawn next to its owner, join the group, follow, zone with the owner | `merc.cpp` load and spawn, `Merc::Process` |
| M4 | Merc combat and spell AI for the four stances (tank, healer, melee DPS, caster DPS) | `merc.cpp` AI_* and spell casting |
| M5 | Suspend, unsuspend, dismiss, switch, the upkeep timer, `merc_buffs` and `merc_inventory` saving | `Handle_OP_MercenarySuspendRequest` and the rest |
| M6 | Lua: the 29 `Merc` bindings, `IsMerc`, `CastToMerc` | `lua_merc.cpp` |

## Bots (track B)

| Phase | What | C++ |
|---|---|---|
| B1 | `eq-db-repos`: the 23 `bot_*` tables; the bot database update manifest (S7) | `bot_database.cpp`, `common/database/database_update_manifest_bots.h` |
| B2 | The `Bot` mob: create (race/class/gender checks, `bot_create_combinations`), spawn, camp, the owner's bot list, zone with the owner, save and load | `bot.cpp` Bot::Bot, Spawn, Depop, Save, LoadBot |
| B3 | Bot commands: the `^` command parser and the 61 files of `bot_commands/`. Start with `^create`, `^spawn`, `^camp`, `^list`, `^follow`, `^guard`, `^attack`, `^inventory` | `bot_command.cpp`, `bot_commands/*.cpp` |
| B4 | Bot inventory, equipment and stats (bonuses, AC, HP, mana); trade to equip | `bot.cpp` inventory and Calc* |
| B5 | Bot combat: melee, ranged, procs, taunt, the owner's target | `bot.cpp` AI_Process, attack |
| B6 | Bot spell AI: spell lists, heal/buff/nuke/debuff/rez choices, the casting chances, stances, heal rotations | `botspellsai.cpp`, `bot_spell_*` tables |
| B7 | Groups and raids with bots, bot pets | `bot_raid.cpp`, bot pet code |
| B8 | Lua: 83 bindings, 6 quest events, `#find bot` and the GM bot sub command | `lua_bot.cpp`, `quest_parser_collection`, `gm_commands` |
| B9 | The 144 `Bots:*` rules not reached above | grep `RuleB(Bots` / `RuleI(Bots` |

## Tests

- Each change: a unit test that names the C++ function and line it matches (the repo's usual style).
- Each phase: an `eq-bot` scenario with the rule turned on in its scratch copy (hire a merc, create and
  spawn a bot, a bot heals the owner). The scenario lists the tables it copies (CLAUDE.md, Bot scenarios).
- When a phase reaches combat or spells: a differential flow in `diff_cpp.rs` (the same commands against
  C++ and Rust, packets and database rows compared).
- The rules-off case keeps passing: every existing scenario, unchanged.

## How the work runs

- Two workers: one on track M, one on track B, on their own branches, each landed by the coordinator as
  the other workers' are (merge onto main and dev, ledger checked, private sync).
- With the Superpowers plugin enabled, each worker starts a phase with `writing-plans` (the phase plan in
  `docs/plans/`), works by `test-driven-development`, and ends with `verification-before-completion`
  (the four CI commands of CLAUDE.md). Without it, the repo's `port-fix` skill does the same job.
- C++ questions go to `/home/user/eqemu/eqemu` at 1d9cb5c, never to a newer upstream.

## State, 2026-12-22: the player's path end to end

"Works" means an `eq-bot` scenario or a unit test drives it against this server. None of it was tried with a real
RoF2 client, and no C++/Rust differential flow turns bots or mercenaries on. The ledger has 803 bot and mercenary
functions `present`, none `missing` or `unknown`, and 114 `excluded` with a reason.

### Works

| Bots (`Bots:Enabled`) | Mercenaries (`Mercs:AllowMercs`) |
|---|---|
| create and spawn all 16 classes, list, camp, delete | hire, the price and the upkeep |
| invite into the group, zone with the owner (grouped bots come, the others camp) | suspend, unsuspend, dismiss; suspended stays suspended across zoning |
| the owner is dropped without a camp, or dies (grouped bots then leave until the next zone-in, as in C++) | the merc zones with its owner; saved and removed when the owner leaves, suspended when the owner dies |
| equip by trade window or `^inventorygive`, `^inventorylist`, `^inventoryremove` | stances, melee and caster fighting, heals, buffs |
| attack, follow, guard, hold, pull; heals, heal rotations, buffs, cures, mez, root, stun, fear, charm, rez | appearance from its gear tables |
| pets, raids, Lua bindings and events | Lua bindings and events; an item traded to it comes back |

### Works differently from the C++

| What | Here | C++ |
|---|---|---|
| give, return and `^inventoryremove` | one transaction per item: a failed write or a crash leaves that item where it was; what the same trade moved before it stays moved | writes one table after the other: a failed save loses the item, a failed delete doubles it |
| a stack that comes back to the owner | goes to an empty slot | put over the owner's part stack of the same item, which is destroyed |
| a bot's slot rewritten (item click charges) | delete and insert in one transaction | a failed insert loses the item |
| coin left in a bot's trade window | comes back | dropped |
| merc spell casting | starts like an NPC's cast (`shortcut:` in `merc_cast.rs`) | `Mob::CastSpell` |
| merc weapon procs | one innate proc slot (`merc_mob.rs`) | several |
| merc run animation speed | not modelled | `SetRunAnimSpeed` |
| bot buff applied by a script with a `level` | the level is not passed on (`bot/apply_spell.rs`) | used |
| bot heroic data buckets | read on the next tic | at every `CalcBonuses` |

Same as the C++, though a player may not expect it: `^delete` removes the bot and its gear with it (kept in the
database with `Bots:BotSoftDeletes`, but not given back), so take the gear off first; the GM command `^botclone`
copies the gear; a partial stack rule is unimplemented on both.

### Missing or not checked

| What | Why it matters |
|---|---|
| a real RoF2 client | window layouts and client-side behaviour are only checked through the test client |
| a differential run against C++ with bots or mercs on | numbers (stats, damage, spell choice) are checked against the C++ source, not against a running C++ server |
| a restart of the zone process in a scenario | covered only as far as a new login: state is read from the same rows |
| a process killed in the middle of a write | the guarantee is the database transaction; only a failing statement is tested |
| a COMMIT whose reply is lost, the rows unreadable through every retry | nobody knows where the item is: the zone keeps it with the owner, closes the bot's slot until the bot is loaded again and logs character, bot, slot and item. If the write was applied, the owner's next save puts a second copy in the database; for an item taken off the bot it is the other way round: the zone does not know that the owner has it, and the next save of that slot or of the cursor removes it. An operator has to look |
