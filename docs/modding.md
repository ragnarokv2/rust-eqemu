# Changing your server without rebuilding it

This page is for a server owner who does not program the server itself. Everything here is done with text
files, the database and commands typed in the game. Nothing needs a new build unless the last section says so.

The commands below are typed in the game chat by a game master. As shipped, `#reload` needs account status 200,
`#repop` 100 and `#rules` 250 (your `command_settings` table can change this).

## The four things you can change

| What | Where it lives | Good for |
|---|---|---|
| Quest scripts | Lua files in the `quests` folder | What NPCs, players, items, spells and zones do |
| Lua mods | Lua files in the `mods` folder | Server-wide formulas (damage, experience, and so on), new `#commands`, settings of their own |
| Rules | the `rule_values` table | Settings and rates |
| Content | the other database tables | Items, NPCs, spawns, loot, merchants, spells, tasks |

## Quests (Lua)

Scripts are Lua. Perl quests (`.pl` files) never run on this server.

The folder is `quests` next to the server, or what `server.directories.quests` in `eqemu_config.json` says.
The file name decides who uses a script:

| File | Used by |
|---|---|
| `quests/<zone>/<NPC name>.lua` or `<NPC id>.lua` | that NPC in that zone |
| `quests/global/<NPC name or id>.lua` | that NPC in every zone that has no file of its own for it |
| `quests/<zone>/player.lua`, `quests/global/global_player.lua` | players |
| `quests/global/global_npc.lua` | every NPC, as well as its own script |
| `quests/<zone>/items/<name>.lua`, `quests/global/items/` | items (the file is named `script_<scriptfileid>`, else the item's charm file, else its id) |
| `quests/<zone>/spells/<spell id>.lua`, `quests/global/spells/` | spells |
| `quests/<zone>/encounters/<name>.lua` | scripted events, loaded by another script |

Capital letters matter on Linux. A `` ` `` in an NPC name is written `-` in the file name. When a folder holds
both `<id>.lua` and `<name>.lua`, the id file wins.

A small script, `quests/qeynos/Guard_Phaeton.lua`:

```lua
function event_say(e)
    if e.message:lower():find("hail") then
        e.self:Say("Welcome to Qeynos, " .. e.other:GetCleanName() .. ".")
    end
end
```

### Check your scripts before you use them

`quest-check` reads the whole quests folder without starting the server. Whoever builds your server makes it
with `cargo build --release -p rust-zone --bin quest-check`. Run it in the server folder:

```
quest-check
```

It reports, one line each as `file:line: message`: files with a typing mistake that stops them from loading,
`eq.` functions, constants and methods this server does not have, misspelled event names (`event_sya`), and
files that can never be loaded (wrong folder, a name no NPC, item or spell has, or hidden behind another
file). It also reports a function in a mod that looks like a misspelled hook (`GetRespwanTime`), a command or
setting registered twice, a command the server already has, and a setting not named `Mod:<mod>:<setting>`
(only names written out in quotes are checked). It ends with a count. `errors` are things that break; `warnings` are files that do nothing.

It reads NPC, item, spell and zone names from the database in `eqemu_config.json`. `quest-check --no-db`
skips that, and `quest-check some/folder` checks another folder. It cannot tell which kind of object a method
is called on, so `e.self:GiveCash(...)` on something that has no cash is not found. A server built with plugins
that add quest functions is not known to this program either, which then reports those functions as missing;
whoever builds that server can make their own checker by passing the plugin's Lua additions to
`eq_quest_lua::check::check`.

### Put a change live

Type `#reload quest` (or `#rq`). All scripts are read again in your zone; nobody is disconnected and running
timers keep going.

| Command | What it does |
|---|---|
| `#reload quest` | scripts, mods and Lua modules, this zone; timers keep running |
| `#reload quest global` | the same in every zone |
| `#reload quest reset` | also forgets the timers |
| `#reload quest hard` | restarts the script system of this zone, as the old C++ server does |

Scripts load when they are first needed, so a mistake can show up only later. `#questerrors` lists the
errors so far. A scripted event (encounter) that was running is unloaded by a reload, until a script loads it
again.

If you set `server.zones.quest_watch` to `true` in `eqemu_config.json` (and restart), a zone reads a script
again as soon as you save it, and keeps the old version if the new one has a mistake. It only watches files it
has already loaded: a new file, a change in `lua_modules`, or a mod that gains a new hook needs `#reload quest`.

## Lua mods

A mod changes a formula for the whole server. Make a folder `mods` next to the server (next to
`eqemu_config.json`), put your Lua file in it, and list it in `mods/load_order.txt`, one file name per line,
in the order they should run. Do not leave empty lines or comments in that list, and do not use spaces in file names.

The hooks a mod can define are: `MeleeMitigation`, `ApplyDamageTable`, `AvoidDamage`, `CheckHitChance`,
`TryCriticalHit`, `CommonOutgoingHitSuccess`, `CommonDamage`, `HealDamage`, `IsImmuneToSpell`,
`CalcSpellEffectValue_formula`, `GetRequiredAAExperience`, `GetEXPForLevel`, `GetExperienceForKill`,
`SetEXP`, `SetAAEXP`, `UpdatePersonalFaction`, `RegisterBug` and the ones in the next table.

When several mods define the same hook, all of them run, in the order of `load_order.txt`. The last value a mod
returns is the one used, and one mod saying `ignore_default` is enough to use it. A mod that returns nothing
changes nothing.

### More hooks

Each gets the number the server worked out and may put another in its place:

To try this one, save it as `mods/respawn.lua`, add the line `respawn.lua` to `mods/load_order.txt` and type
`#reload quest` in the game. No restart and no build. The other examples of mods, commands and settings go in
the same way.

```lua
-- Monsters come back twice as fast.
function GetRespawnTime(e)
    return { ignore_default = true, return_value = e.time / 2 }
end
```

Both fields are needed: without `ignore_default = true` the server's own number stands. `e.self` is the player
in question and `e.other` the second mob, where there is one.

| Hook | Fields of `e` | `return_value` | Notes |
|---|---|---|---|
| `GetRespawnTime` | `time`, `npc_type_id`, `level`, `spawn_point_id` | seconds, 1 to 4,000,000 | when an NPC of a spawn point dies, not when it despawns |
| `GetMerchantPriceMod` | `self`, `other` (the merchant), `price_mod`, `reverse` | price factor, 0.001 to 1000 | `reverse` is true when the player sells |
| `GetTradeskillChance` | `self`, `chance`, `recipe_id`, `tradeskill`, `trivial` | percent, 0 or more | game masters and trap removal always succeed; the AA that saves a failed combine still applies |
| `GetSkillUpChance` | `self`, `chance`, `skill_id`, `skill_value` | percent, 0 or more | not asked for tradeskill skill-ups |
| `GetDeathExpLoss` | `self`, `other` (the killer), `exp_loss` | experience points, 0 or more | asked even when the server would take nothing |
| `GetMaxHP` | `self`, `max_hp` | 1 or more | runs every time the server works out a player's stats, in combat too: keep it small |
| `GetMaxMana` | `self`, `max_mana` | 0 or more | the same |
| `GetHPRegen` | `self`, `hp_regen` | points per tic, 0 or more | once per player per tic; a drain (negative regeneration) is not asked |
| `GetManaRegen` | `self`, `mana_regen` | points per tic, 0 or more | the same |

A hook that fails, returns something that is no number or a number outside its range changes nothing: the server
uses its own number and notes it in `#questerrors`, once per hook until the next reload. `GetMaxHP` and
`GetMaxMana` differ: see below.

**Nothing stops a script that never finishes.** A loop without an end (`while true do end`) in a hook, a command
or a quest freezes the zone, and you have to stop the server's zone process. There is no protection against this:
try a new script on a test server first.

Prices: the server asks `GetMerchantPriceMod` for both factors when a shop window opens and keeps them until
the player opens a window again. A merchant whose factors your hook leaves alone is priced exactly as without a
mod. Where it changes them, selling a stack never pays more than that merchant charges for the same stack, or
than the price without a mod where buying got no cheaper. So an item that a cheaper merchant gives away for 0
copper also sells for 0 there. The window has one selling factor for all items, so under a changed merchant it can
quote more than is paid. None of this stops buying at a cheap merchant and selling at a dear one, or coming back
when your hook has changed its answer: keep the factors steady if that matters. The factors need the rule
`Merchant:UsePriceMod`, which is on by default.

While `GetMaxHP` or `GetMaxMana` fails or returns a wrong value, or a mod that had the hook does not load, a
player keeps the hook's last answer, also after `#reload quest`: a typo cuts nobody's hit points. A player who
enters the zone meanwhile has no last answer and gets what your other mods or the server give. Taking the hook out
goes back to the server's number. `#reload quest hard` forgets the last answers.

In `GetMaxHP`, `GetMaxMana`, `GetHPRegen` and `GetManaRegen`, `e.self` only knows its hit points, maximum hit
points, level, race, class and gender. A new maximum never heals and never kills: current hit points and mana are
only cut down to it. While a quest script is running your hook cannot be asked: the maximum stays at the hook's last
answer for that player, and regeneration uses the server's own number. The character window and the quest functions that report regeneration or a
price factor also show the server's own number.

### What a hook costs

A hook no mod defines costs about 30 nanoseconds where the server asks for it. Defining one, even an empty one,
costs about 50 microseconds per call, nearly all of it the hand-over to the script thread and back (measured on a
4-core x86 cloud machine; yours will differ), plus whatever the function does. A thousand calls a second is then
5% of a zone's main thread, so define the hooks you use and no others, above all of `GetMaxHP`, `GetMaxMana`,
the regeneration hooks and the combat hooks. To measure on your machine:
`cargo test --release -p rust-zone --lib -- --ignored --nocapture perf_bench_one_mod_hook`.

### Commands of your own

A mod, `global_npc`, `global_player` or `script_init` can add a `#command`:

```lua
-- #heal: a GM with status 100 or more is healed to full.
eq.register_command("heal", "Heals you", 100, function(e)
    e.self:SetHP(e.self:GetMaxHP())
    e.self:Message(15, "Healed.")
end)
```

It is `eq.register_command(name, help, status, handler)`. The name is small letters, digits and `_`. The
handler gets what `event_command` gets: `e.self` is the player, `e.args` the words after the command. The
status is the lowest account status that may use it: 0 lets every player, and if you leave it out it is 80, so a
forgotten status keeps players out. The command is listed by `#help` and logged like the server's own.
Type `#heal` in the game to use this one.

A row in `command_settings` with the command's name replaces the status and can give it aliases
(`#reload commands` reads it). That goes for a row left over from something else too: one with access 0 opens
your command to every player, so look at the table before you reuse a name. You cannot take the name of a
command the server has, or one that another script has; that is an error in `#questerrors`. Taking the script
out and reloading removes the command.

A global script that registers is loaded at once instead of at its first event; the server finds it by the text
`register_command` or `register_setting` in the file, so do not build those names.

### Settings of your own

A number a mod uses can be a setting, so that it changes without editing Lua. With this mod in place,
`#rules set Mod:respawn:scale 0.25` makes monsters come back in a quarter of the usual time:

```lua
eq.register_setting("Mod:respawn:scale", "real", 0.5, "Part of the normal respawn time that monsters take")

function GetRespawnTime(e)
    return { ignore_default = true, return_value = e.time * eq.get_setting("Mod:respawn:scale") }
end
```

The name is `Mod:<your mod>:<setting>` (letters, digits and `_`, at most 64 characters in all). The types are
`int`, `real`, `bool` and `string`. The value is the `rule_values` row of that name, or the default when there
is none. `#rules get`, `set`, `setdb` and `values Mod` work on it as on any rule. A row that is not of the
setting's type (a `bool` reads `true`/`false`, `yes`/`no`, `on`/`off`, `enabled`/`disabled`, `1`/`0`) gives the
default and a note in `#questerrors`.

### Things that need no new hook

**Extra loot and coin.** Put this in `quests/global/global_npc.lua`. If that file already has an `event_spawn`,
put the lines inside it.

```lua
-- Monsters of level 10 and up carry 5 gold, and one in twenty also has item 1001.
function event_spawn(e)
    if e.self:GetLevel() >= 10 and not e.self:IsPet() then
        e.self:AddLootCash(0, 0, 5, 0) -- copper, silver, gold, platinum
        if math.random(20) == 1 then
            e.self:AddItem(1001, 1) -- item number, how many
        end
    end
end
```

`AddLootCash` sets the coin: it replaces what the monster would have carried.

**Faster monsters.** The same file and event:

```lua
-- Monsters run faster (their usual run speed is about 1.25).
function event_spawn(e)
    if not e.self:IsPet() then
        e.self:ModifyNPCStat("runspeed", "1.6")
    end
end
```

**Faster players.** A script cannot set a player's speed, but it can cast a speed spell on them. This is a mod
file, like the command above:

```lua
-- #wolf: any player gets Spirit of Wolf (spell 278).
eq.register_command("wolf", "Run faster for a while", 0, function(e)
    e.self:SpellFinished(278, e.self)
end)
```

**Group experience.** How much a group earns is set by rules, with no script: `Character:GroupExpMultiplier`
(0.5), `Character:GroupMemberEXPModifier` (0.2 for each extra member up to five) and
`Character:FullGroupEXPModifier` (2.16, for six). Bigger numbers give more. A mod can then change what one
player receives with `SetEXP`. That hook is not told whether the player is in a group, so this also counts for
kills made alone:

```lua
-- Players below level 20 get half as much again from kills.
local KILL = 2

function SetEXP(e)
    local gained = e.set_exp - e.current_exp
    if gained > 0 and e.exp_source == KILL and e.self:GetLevel() < 20 then
        return { ignore_default = true, return_value = e.current_exp + math.floor(gained * 1.5) }
    end
end
```

Only one `SetEXP` answer is used: with this mod and the double experience one below, the one listed last in
`load_order.txt` wins.

### Example: double experience

This is [`crates/eq-quest-lua/mod-examples`](https://github.com/ragnarokv2/rust-eqemu/tree/main/crates/eq-quest-lua/mod-examples),
which the server's tests load and run. Copy both files into `mods`.

`mods/load_order.txt`:

```
double_exp.lua
```

`mods/double_exp.lua`:

```lua
-- Experience from kills, quest rewards and tasks counts twice. Deaths and resurrections stay as they are.
-- Alternate advancement (AA) experience is a separate hook (SetAAEXP) and is not changed.
local QUEST, KILL, TASK = 0, 2, 6

function SetEXP(e)
    local gained = e.set_exp - e.current_exp
    local from = e.exp_source
    if gained > 0 and (from == QUEST or from == KILL or from == TASK) then
        return { ignore_default = true, return_value = e.current_exp + gained * 2 }
    end
end
```

Then `#reload quest global`. For a plain experience rate you do not need a mod: the
`Character:ExpMultiplier` rule does that.

## Rules

Rules are settings, stored in the `rule_values` table as `ruleset_id`, `rule_name`, `rule_value`. The sets have
names in the `rule_sets` table. Every zone starts from the set named `default`. A zone whose `ruleset` column in
the `zone` table names another set loads that one on top of `default`, so for such a zone a row in its own set
wins. Stand in the zone and type `#rules current` to see which set it uses.

Edit the rows of that set (or of `default`, for every zone that does not override the rule), then type
`#reload rules global`: each zone reads its own set again. In the game, `#rules get <full name>` shows one rule
(`#rules get Character:ExpMultiplier`), and `#rules values <category>` lists a category (`Character`, capital
letters exactly) or `all`. `#rules setdb <name> <value>` writes one rule to the set your zone uses; follow it
with `#reload rules global`.

Two limits:

- If you delete a row and neither `default` nor the zone's set still has that rule, the old value stays until
  the server restarts.
- A few rules are only read when the server starts (network settings, for example). If a change does nothing,
  restart.

## Database content

Edit the tables with your usual database tool, then tell the server. Add `global` after a command to do it in
every zone (`#reload loot global`). Without it only the zone you stand in changes.

| You changed | Do this | Note |
|---|---|---|
| `items` | `#reload items` | players' items update in place; items already on corpses, merchants, NPC loot or in open trades keep the old data until loaded again |
| `spells_new` | `#reload spells` | the game client has its own spell file for names and icons |
| `npc_types` | `#reload npctypes` | used from the next spawn; standing NPCs keep the old data. `#repop` does it at once, in your zone (`#reload world_repop global` for every zone) |
| spawns (`spawn2`, `spawngroup`, `spawnentry`, `grid`) | `#repop` | `#repop force` also ignores respawn timers. `#repop` has no `global`: use `#reload world_repop global` for every zone |
| loot tables | `#reload loot` | |
| `merchantlist` | `#reload merchants` | for the merchants standing in the zone; a list you emptied completely stays until the zone restarts |
| `npc_emotes` | `#reload npc_emotes` | |
| NPC spell lists | `#reload npc_spells` | |
| doors, objects, ground spawns, traps, zone points | `#reload static_zone_data` | |
| the `zone` table | `#reload zone_data` | the world server (character select, who list) keeps its copy until restarted |
| `level_exp_mods` | `#reload level_exp_mods` | used when the `Zone:LevelBasedEXPMods` rule is on |
| `alternate_currency` | `#reload alternate_currencies` | players see the new list after they zone |
| factions, base data, skill caps | `#reload factions` | |
| AA tables | `#reload aa_data` | |
| tasks | `#reload tasks` | |
| content flags | `#reload content_flags` | also reads the `default` rules and the `zone` table again, as the C++ server does: a zone with its own rule set is on `default` afterwards (`#rules load <set name>` brings its own back). `#reload static_zone_data` does the same |
| `variables` | `#reload variables` | |
| `command_settings`, `bot_command_settings` | `#reload commands` | |
| log settings | `#reload logs` | |
| map files | `#reload maps` | |

`#reload` alone lists the names it shares with the C++ server; `items`, `spells`, `npctypes` and `status` work
too but are not in that list. `titles` and `dz_templates` answer `Nothing to reload for this type in this
port` because the server reads those tables each time it needs them.

Two cases need more:

- `blocked_spells`: `#reload blocked_spells` only loads them in a zone that had none. Otherwise restart the zone:
  `#zoneshutdown zone <zone short name>`, then enter it again.
- A table that is not listed here, or a change that does not show: restart the server; it reads everything
  again.

`#reload status` says whether a background load (spells, items) is still running.

If the server cannot read the database during a reload, it keeps what it had for: rules, spells, items,
`npc_types`, merchant lists, NPC emotes, level experience mods, alternate currencies, the `zone` table, content
flags, command settings, AA data and variables; static zone data is left alone when there is no database
connection. Other tables may be left empty in that zone: reload them again once the database answers.

## What needs a new build

- Changing how the server itself works: a Rust [plugin](https://github.com/ragnarokv2/rust-eqemu/blob/main/docs/plugins.md)
  or a [fork](https://github.com/ragnarokv2/rust-eqemu/blob/main/docs/forking.md).
- New quest functions, new mod hooks, new rules of the server's own, new game packets. (New `#commands` and
  settings for your scripts need no build.)
- A new version of the server.
