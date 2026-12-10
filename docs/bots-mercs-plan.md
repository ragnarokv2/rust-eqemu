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
