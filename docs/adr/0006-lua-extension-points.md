# ADR 0006: what Lua scripts may add without a build

Status: Accepted
Date: 2026-12-25

## Context

A server owner can change what the zone does with scripts in the places the C++ offers (quest events,
`mods/*.lua`: `zone/lua_parser.cpp`, `zone/lua_mod.cpp`), and `EVENT_COMMAND` lets a global script answer an
unknown `#command`. Such a command is in no list, has no status check of its own and no help. A script has no
settings of its own, and most numbers a server wants to tune have no hook. None of this is upstream behaviour:
it must change nothing on a server whose scripts do not use it (same values, order, random draws, packets).
Crates: `eq-quest-lua` (registration, hooks), `zone` (call sites, `#help`, `#rules`), `eq-formulas` (formula
call sites).

## Decision

Add, ordered by use to a modder against what it costs when unused:

| # | addition | why a modder wants it | cost when unused |
|---|---|---|---|
| 1 | `eq.register_command(name, help, [status,] handler)` | a new `#command` with help and a status | nothing: looked up only for a command the server does not have |
| 2 | `eq.register_setting("Mod:<mod>:<setting>", type, default, note)`, `eq.get_setting(name)` | a mod's numbers change with `#rules`, not by editing Lua | nothing |
| 3 | hook `GetRespawnTime` | faster or slower respawns by zone, NPC or time of day | one lookup when a spawn point's timer is set |
| 4 | hook `GetMerchantPriceMod` | sales, faction or class discounts | one lookup per merchant price |
| 5 | hook `GetTradeskillChance` | easier or harder combines, recipe by recipe | one lookup per combine |
| 6 | hook `GetSkillUpChance` | faster skills for some classes or skills | one lookup per skill-up roll |
| 7 | hook `GetDeathExpLoss` | softer or harsher deaths | one lookup per death |
| 8 | hooks `GetMaxHP`, `GetMaxMana` | class tuning | one lookup per stat recalculation |
| 9 | hooks `GetHPRegen`, `GetManaRegen` | regeneration tuning | one lookup per client per tic |

A hook follows the convention of the 17 that exist (`ignore_default`, `return_value`) and the same order rule:
the mods of `load_order.txt` run one after another, any of them sets `ignore_default`, the last one that returns
a value wins. The new hooks check the value: missing, not a number, not finite, negative or beyond the range of
the field means the stock result and one log line per hook until the next reload. Maximum hit points and mana
keep the hook's last answer instead while it fails or a mod that had it does not load, because the stock number would cut a
player's current points for good. A price factor the hook changed also caps what selling pays at that merchant;
one it leaves alone is priced as stock.

Commands and settings are registered while a file loads (a mod, `global_npc`, `global_player`, `script_init`)
and belong to that file, so a reload that loses the file or the line loses them. A command defaults to GM only
(status 80): a missing status fails closed. A row of `command_settings` for the name overrides it, also a
leftover one with a lower status. Rejected: taking the stricter of the two, because the row is how an owner opens
a command to players without editing the script. A name the server has, or that another script has taken, is a
script error.

## Consequences

A server owner tries these ideas with `#reload quest`. The registration calls are part of the script interface:
removing one breaks scripts. A new hook costs a call site, a test with and without a mod, and a row in
`docs/modding.md`. There is no instruction limit: a hook that loops for ever stops the zone, as any quest script
does today.

## Rejected

- Loot and coin hooks: `event_spawn` in a global script already adds and removes items and cash.
- Pet strength hook: `event_spawn` can change the pet (`ModifyNPCStat`).
- Group experience split hook: `SetEXP` sees each member's share, and rules set the group bonus.
- Haste cap hook: the rules set the caps.
- Spell resist chance and fall damage hooks: not done. Nobody asked for them yet.
- Movement speed hook: computed in the movement loop, too often for a lookup that crosses to the script thread.
- New methods on the plugin hook traits: the script interface does not need them, and each is an `API_VERSION` step.
- Making a registered setting a rule: rule names are a fixed table read with `&'static str`; a mod's settings are
  kept beside it.
