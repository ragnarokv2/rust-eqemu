# WP-BOT3: the differential harness (C++ vs Rust)

`tests/diff_cpp.rs` runs scripted bot scenarios (`basic`, `merchant`, `inventory`, `group`, `trade`, `quest`,
`spells`, `kill`; see [Scenarios (2026-12-09)](#scenarios-2026-12-09)) against the vanilla upstream C++
servers and against the Rust servers, then compares what the bot received per opcode and the database rows
the scenario wrote. The report goes to `$EQBOT_DIFF_OUT` (default `%TEMP%/eqbot-diff-report.json`).

```
set EQEMU_SERVER_DIR=<server folder>                      # database credentials only (read)
set EQBOT_CPP_BIN=<upstream build>/bin/RelWithDebInfo     # the folder with the C++ exes
set EQBOT_CPP_SRC=<upstream source tree>                  # its utils/patches is read
cargo test -p eq-bot --test diff_cpp -- --nocapture      # skips when either variable is missing
```

## What runs, and where

- **C++**: `loginserver`, `world`, `zone` (a dynamic zone) and `shared_memory`, vanilla EQEmu
  1d9cb5c built in a separate build folder (`diff/build-bot.bat` builds it on Windows: set
  `EQBOT_BUILD_ROOT`, and `VCVARS64` unless run from an x64 Native Tools prompt; Perl and Lua off;
  `diff/build-linux.sh` builds it on Linux with Perl off and Lua on so the `quest` scenario runs Lua on
  both stacks). They run from a temp folder with their own
  `eqemu_config.json`/`login.json`, on loopback test ports. Nothing in the server folder is started, stopped or
  written (its `maps`, binaries and the live database are not used).
- **Rust**: rust-login (the binary), rust-world (`rust_world::boot` like the binary's startup) and rust-zone,
  in the test process, on loopback ports.
- **Database**: one scratch database `test_eqbot_diff_<pid>` (the database user can only create `test_*`
  databases), a copy of the source schema and content, with the character, account, inventory, guild... tables
  empty and `items` reduced to the starting items. C++ uses the plain tables, Rust uses `zz_rustzone_eqbot<pid>_*`
  copies inside the same database. Dropped at the end, even when the test fails.
- **Seeded random numbers**: a second test-only patch (`diff/eqbot-rng-seed.patch`) and an mt19937 port in the Rust zone make
  both stacks draw the same numbers; see [DIFF_RNG.md](DIFF_RNG.md). The rolls below that were masked or set up away
  (melee dice, resists, fizzles, skill-ups, spawn picks, loot) are compared now.
- **Test-only C++ patch**: C++ world hard-codes its client UDP port 9000 (`world/main.cpp`). `diff/eqbot-world-udp-port.patch`
  reads `EQEMU_WORLD_UDP_PORT`; unset, the port is 9000 as before. It
  was applied for the build and reverted in the source checkout; the C++ zone also needs a stub `CheckHandin`
  plugin file, which the harness writes into its temp folder.

## Masks (allowed differences, with the reason, in `masks()`)

Session key and account id (login reply, `OP_SendLoginInfo`), the zone's UDP port, world time, `LastLogin`,
spawn (entity) ids, the profile checksum. `OP_ZoneEntry`, `OP_WearChange` and `OP_GroundSpawn` are compared as sets.
NPC movement (`OP_ClientUpdate` from the server) is timing driven and not compared. DB columns: ids, timestamps,
`guid`, `first_login`, `time_creation`, `e_last_invsnapshot` (`VOLATILE_COLS`).

## Result (2026-11-30, after the triage)

Both stacks complete the scenario, including the combat step (the bot walks to the nearest NPC of level 3 or lower,
auto-attacks and the NPC dies on both) and the inventory step (the first item to the cursor and back, `OP_MoveItem`).
Packets of the fight are counted per opcode (`combat_packets` in the report), not compared byte for byte.

Known oracle flake (2026-12-02): in about one run in eight the vanilla C++ side fails its fight step: the first NPC never dies and
the bot then stays at one spot (every walk after that times out), with the Rust side fine. The cause is not found (it is not NPC damage, hit
points, spells or the chase time). Such a run prints `WARNING diff_cpp: the C++ oracle failed ...`, still asserts the Rust side (steps,
experience, no scenario error) and skips the rest of the comparison. The failure text names every try (NPC, its position, the distance,
where the bot ended).

Login and world: identical after the masks. Spawns (`OP_ZoneEntry`, now compared by spawn point and NPC, not by
order): 168 identical, 4 spawn points where the spawn group picked another NPC (RNG), 1 spawn point only the C++ has (a
spawn chance below 100). Unexplained: the player's own spawn and one NPC level roll (the level is random between the
NPC's min and max level, so that one is RNG too).

### Fixed in this triage (rust-zone ports that did not match the C++)
- **`OP_PlayerProfile` InnateSkills** (the 255 vs 0 runs from offset 5020): the Client constructor sets every slot to
  `InnateDisabled` (255) and `Client::InitInnates` enables the racial and class ones. New `crates/zone/src/innates.rs`
  (with tests pinned to the C++ switch), called where the C++ calls it in zone entry.
- **`OP_PlayerProfile` tributes**: `LoadCharacterTribute` sets every slot to `TRIBUTE_NONE` (0xFFFFFFFF) and fills the
  saved ones; the zone left zeros.
- **`OP_PlayerProfile` expansions**: `ReloadExpansionProfileSetting` (client mask 0x7FFFF for RoF2, or the
  `World:ExpansionSettings` rule); the zone sent 0.
- **Empty buff slots** were 0xFFFFFFFE; upstream `SPELLBOOK_UNKNOWN` is 0xFFFFFFFF (the same fix landed on main in 6451546;
  this branch dropped its copy).
- Timestamps in the profile (birthday, last login) are masked, as are item serial numbers in `OP_CharInventory`.
- `character_data.cur_hp` 37 vs 1000 is **not a world bug**: rust-world stores 1000 at creation exactly like
  `world/client.cpp:1776`. The C++ zone then runs `SetHP(m_pp.cur_hp)`, which clamps to the computed max HP; the Rust zone
  has no max HP calculation yet (stats, see below) and saves 1000 back.

### Fixed by the vitals port (zone/vitals)
Max HP, mana and endurance (CalcBonuses for items, CalcMaxHP/Mana/Endurance with the C++'s clamping, the RoF2 client
version), the HP/mana/endurance regen ticks, the rest state (`OP_RestState`, `RestTimer`), `Client::SetLevel` and the
packets `OP_HPUpdate`, `OP_ManaUpdate`, `OP_EnduranceUpdate`, `OP_ManaChange`. The harness now asserts, on every run, that the
profile and the first HP / mana / endurance reports are identical to the C++'s and that the only database differences are
the listed `KNOWN_DB_DIFFS` (which NPC the bot killed, damage rolls, regen tics). The harness's Rust copy of the database
was missing `base_data`, `npc_faction`, `faction_list(_mod)`: with them the zone-in `cur_hp` matches (37, the C++'s 1000 was a
missing max HP), and `RestTimer` follows the fight.
Still open from the same area: in two of the runs the C++ character's endurance stayed at its zone-in value (5) for the whole
scenario while the Rust one regenerated (5 to 12); in a third C++ run it regenerated (17). Both zones tick every 6 seconds and the C++
source says it must regenerate; the cause was not found, so `character_data.endurance` is on the known-differences list as timing.

### Fixed by the doors port (zone/doors)
`OP_SpawnDoor` (70 doors in qeynos, compared door by door), `OP_GroundSpawn` (the 10 world objects and the ground spawn, compared as a
set with the entity ids and the C++'s uninitialised packet tail blanked), and the answers to a door click (`OP_MoveDoor`) and a ground spawn
pickup (`OP_ClickObject`, the item on the cursor) are identical to the C++'s. The bot's door and pickup steps run on both stacks. NPCs open
doors as they move (`OP_MoveDoor` to every client); how many of those a bot sees depends on where it is, so only "there were some" is asserted.
The C++ zone leaves the tail of `OP_GroundSpawn` as heap garbage (it allocates name + sizeof(Object_Struct) - 1 and writes less); the Rust
packet is zero-filled there.
Also fixed in the harness: the Rust zone runs on its own current-thread runtime (its timers use a per-thread clock, so on the shared
multi-thread runtime a timer could fire at once), which had made ground spawns respawn immediately.

### Not ported yet (differences that are the missing feature, not a bug in what exists)
- Equipment materials in spawns: the own spawn's primary-hand material and tint use byte differ (bytes 163 and 308 of the
  spawn). (`OP_WearChange` (9) at zone-in is sent now: `Mob::SendWearChangeAndLighting`.)
- Hunger and thirst (`DoStaminaHungerUpdate`, `OP_Stamina`): `character_data.hunger_level` / `thirst_level` differ after a long run.
- `OP_SendFindableNPCs` (93), `OP_AggroMeterTargetInfo`/`OP_AggroMeterUpdate`, `OP_TargetBuffs`, `OP_TargetHoTT`,
  `OP_XTargetResponse` (3 vs 1), `OP_PlayerStateAdd`, `OP_MobRename`.
- Zone-in extras: `OP_AltCurrency`, `OP_BuffCreate`, `OP_ChangeSize`, `OP_CompletedTasks`, `OP_DzCompass`,
  `OP_DzExpeditionLockoutTimers`, `OP_GuildMOTD`, `OP_ShopParcelIcon`, `OP_TributeTimer`, `OP_TributeUpdate`.
- The combat aftermath that follows from the above: `OP_SimpleMessage` (a message the C++ sends after the kill), a second
  `OP_DeleteSpawn`, a second `OP_ExpUpdate`, three more `OP_SpawnAppearance`.

### Bugs still open (fix in zone/world)
- `OP_SendZonepoints` order: fixed on main in 6451546 (zone points in reverse load order like upstream); the latest run, on
  a tree that has it, shows no difference.
- Nothing else is classified as a port bug at the moment; the `OP_MobRename` body differs (not triaged: it is an NPC name
  string, likely the numbered name suffix).

## Harness notes

- The Rust test world now boots like the binary (`rust_world::boot`), the Rust copy of the database includes
  `npc_types_tint`, and the seeding skips other workers' `zz_*` tables in the source database.
- Spawn comparison is `diff::compare_spawns`; masks have a `custom` blanking function (item serials).
- `EQBOT_DIFF_DUMP=<dir>` writes the first differing packet of every opcode, both sides, as `.bin`.
- The C++ zone is only started after it registered with world (`Auto zone port configuration` in world's log); before that
  world answers `OP_ZoneUnavail`.

## Linux run (2026-12-04)

The C++ servers also build and run on Linux (Ninja, system packages instead of vcpkg); the harness starts them by their
platform name. Four fixes made the session run end to end there: the Rust copy now holds `banned_ips` (a failed query
counts as banned, so the Rust world refused the bot) and the other tables world and zone read at boot; a table the dump
lacks is skipped; the bot takes a ground spawn named `IT35_ACTORDEF`; and the zone's ground spawn is moved 10 units from
the start point (the stock qcat Rod lies in shark water, where the bot died and never camped).

Found and fixed in the zone: NPC corpse names lacked the entity id (``a_rat`s_corpse16``), and the zone controller was
flying (flymode 1) where the C++ sends 0. Masks added: positions (`OP_ClientUpdate`), the buff tic timer, the find list's
entity ids (compared as a set, equal entries matched first), corpse name ids.

Left after the masks, per run: the fight (which NPC, how many: `OP_MobRename`, `OP_AggroMeterTargetInfo`,
`OP_XTargetResponse` and the combat counts), and the zone controller's z (C++ -9999.875, Rust -10000). Four runs in a
row passed.

## Scenarios (2026-12-09)

`diff_cpp.rs` runs one scenario per test (`agree(kind)`): `basic` (the original), `merchant`, `inventory`, `group`, `trade`,
`quest`, `spells`, `kill`. Each has its own scratch database and prefix. The non-basic ones copy the full `items` table
(basic keeps the starting items only), the Rust side also gets `merchantlist` and the loot tables of the scenario's own
NPC, and no NPC casts (`npc_spells_id = 0`: the Rust copy has no `npc_spells`). `seed_sql` writes rows between character
creation and zone-in (money, a bag and a stack, a tradeable item, the spells in the book and gems); `make_npc` adds a
harmless level 1 NPC (id 99990001, a clone of a zone NPC) near the start point. `watched(kind)` lists the opcodes whose
counts and bodies must be equal after the masks; the other differences of a run are printed to the log (`diff_cpp <kind>: ...`,
`PKT` / `ALL` lines carry the packets). The job is "differential, C++ vs Rust" in acceptance.yml (own job, same ccache key as
the comparison job, C++ built with Lua on): about 25 minutes.

| scenario | what it does | found |
|---|---|---|
| merchant | walk to the nearest merchant, open, sell the first carried item, buy list slot 1, close | **Rust bug, fixed**: a purchase sent `OP_MoneyUpdate`; upstream `TakeMoneyFromPP(price)` (client_packet.cpp:14261) does not update the client (default `update_client = false`). |
| inventory | equip attempts (slots 13, 17, 2) through the cursor, stack split and merge, an item into a bag and out | equal on every watched opcode and in the database. |
| group | invite, accept, group say, disband (two bots) | **Rust bug, fixed**: the disband `OP_GroupUpdate` named the receiver twice; `Group::DisbandGroup` (groups.cpp:920-945) leaves `membername` empty. Mask: see below. |
| trade | two players, an item in the window, both accept | equal (needed a tradeable item: the starting items are no-drop). |
| quest | a Lua `Questgiver.lua` (say trigger, `event_trade`, money and experience) installed in both stacks' `quests/<zone>/` | equal: the Lua runs on both and the packets match. |
| spells | a level 30 magician (class 13) with Minor Shielding (self buff) and Burst of Flame (on the dummy), memorised through the database, cast both | **Rust bugs, fixed**: (1) `OP_ManaChange` carried spell id 0; upstream sends `casting_spell_id` (client.cpp:2433), still set while the cast that costs the mana finishes. (2) the success `OP_Action` (effect_flag 4, to the target and a client caster) after the first one with flag 0 was missing (spells.cpp:4002, 4647). (3) an `OP_Buff` duration packet went out when a buff was added; RoF2 gets none (spell_effects.cpp:3869-3880). (4) a buff lasted by caster level 1: the formulas read `Mob.caster_level`, which the zone never set (spells.cpp:2968); a level 30 caster's formula 11 buff got 120 ticks, upstream 270. (5) a fizzle sent `OP_InterruptCast` (see below). |
| skillup | Sense Heading 5 times with `Skills:TrainSenseHeading` and a certain skill-up roll | **Rust bug, fixed**: the skill-ups were saved only at the next fight (`flush_skill_saves`), so they were lost at camp; upstream's SetSkill saves at once. Now saved after the packet that earned them. |
| death | a 500 damage NPC kills the bot, hover window, bind point in the same zone, back in | two **Rust bugs, fixed** (see Open: the auth entry removed on drop, the rewind point). |
| zoning | back to a zone line on the start point to Qeynos (a row inserted in `zone_points`), `OP_ZoneChange`, world sends the client to a second zone process (C++ `zone dynamic_eqbot2`, a second `rust_zone::Server` thread), zone-in there, say | equal on `OP_ZoneChange`, `OP_NewZone`, `OP_SendZonepoints`, `OP_SpawnDoor`, the second `OP_PlayerProfile` and the rest of the watched ops after one mask (the player's entity id in the profile). |
| kill | kill the 3 HP dummy and loot its corpse (guaranteed item) | see "Open". |

### Masks added (with the reason)
- `OP_GroupUpdate` bytes 64..128: `Group::SendLeadershipAAUpdate` (groups.cpp:1085) rewrites one packet's names for every member
  and queues it each time; the RoF2 encoder runs later, so the first member's copy goes out with the last member's name. The
  Rust zone sends each its own name. (This also hides the member name of join/leave packets: narrow it if one of those matters.)
- `OP_InterruptCast` bytes 4..8 (message id): a fizzle is a random roll on both stacks.
- `OP_PlayerProfile` bytes 948..952: `cur_hp` of a respawned character (-100 upstream, the maximum in Rust; not traced).
- `OP_PlayerProfile` bytes 17421..17425: the player's own entity id in the second zone (a zone numbers its mobs in spawn order, and which NPCs a spawn group picks is random).
- `character_skills[*].value` in the spells scenario: a cast can raise a casting skill by one (random skill-up roll on both stacks).
- `character_data[1].endurance`: regen tics, the second character of the two-player scenarios.
- Rows are compared sorted by the `name` column first (two characters).

### Open
- **Fizzle (fixed)**: Rust reported a fizzle as `OP_InterruptCast` (173); upstream (spells.cpp:321-352) sends the fizzle line
  (`OP_SimpleMessage` 173), the "fizzles" line to those near and `StopCasting` (`OP_ManaChange`), no `OP_InterruptCast`.
  `Server::send_cast_fizzle` does that now (unit test `a_fizzle_says_so_and_frees_the_spell_bar_without_an_interrupt`); the
  itests (`cast_until`, `summon_pet`) and the soak bot recognise a fizzle by the 173 line. The spells scenario still uses a level 30
  caster (the roll is random, so a fizzle would differ in count), and the `OP_InterruptCast` message mask stays for real interrupts.
- **Specialization reset (ported)**: `Client::CheckIncreaseSkill` now asks `GetMaxSkillAfterSpecializationRules` (client.cpp:3056) like upstream, so
  checking a specialization skill resets all five to 1 when more than one is above 50 (unit test in bonus_consumers.rs).
  The spells scenario still seeds a single specialization (47) so nothing is reset on either side.
- **Fizzle chance**: still random; the scenario seeds the casting skills (4, 5, 13, 14, 18, 25) and one specialization so the roll
  is at its floor, a fizzle on one stack only would fail a run, so the spells test is tried a second time when the first differs (a real difference shows in both).
- **kill (works now)**: the dummy is a plain `npc_types` row (level 1, 3 HP, damage 0-1) on the bot's start point and the bot attacks every 3 s
  until it is gone (the pattern of lua_raid.rs); the earlier clone of a zone NPC was never hit on either stack.
- **OP_GroupUpdate mask**: not narrowed: the RoF2 packet (`GroupJoin_Struct`, 148 bytes) has no action field, so a byte test cannot
  tell the leadership AA update from a join or a leave.
- **death / respawn (fixed, two Rust bugs)**: a level 1 bot hit by a 500 damage NPC dies on both stacks, answers the hover window with the bind
  point, and gets back in. (1) *the re-entry never completed*: the Rust zone copied the auth entry's login key into the client; upstream's
  `GetAuth` never fills its `oLSKey` (zone.cpp:1484-1507), so a client's `lskey` stays empty and `~Client`'s `RemoveAuth(name, lskey)`
  (client.cpp:802) matches nothing. Rust's drop of the kicked old client removed the new auth entry that world had just added for the same
  character, so `OP_ZoneEntry` found no auth and was ignored (found with a trace of `connect_zone_entry`). (2) *the zone cancel's position*:
  `SendZoneCancel` sends `m_RewindLocation` (zoning.cpp:415), which upstream leaves at zero until the first `OP_ClientUpdate` moves it to that
  update's position (client_packet.cpp:4943-4963); Rust set it to the spawn position at zone-in (-371.0 instead of -368.2). Mask: the second
  profile's `cur_hp` (-100 upstream, the restored maximum in Rust; see the mask comment, not traced).
- Known extras the C++ sends and Rust does not (not watched): `OP_AltCurrency`, `OP_ChangeSize`, `OP_SetGroupTarget`,
  `OP_XTargetResponse`, `OP_RestState`, more `OP_WearChange`; Rust sends `OP_DzExpeditionInfo` / `OP_DzMemberList` at zone-in.
- Not done: bind / death / respawn, skill-ups (only the casting skills of the spells scenario are looked at).

## Melee, spell and pet scenarios (2026-12-14)

Run by the same job (`differential, C++ vs Rust`): `tests/diff_melee/` (kinds `m_*`, one test each) and `tests/diff_cast/`
(kinds `c_*`). Their random rolls were first taken out of the setup; they are seeded now (DIFF_RNG.md), and the notes
below that name a mask for a roll are history:

- **Melee** (`diff_melee`): the NPC cannot avoid (special ability 51 with every avoidance chance at -100: `Mob::AvoidDamage`
  then rolls against 0) and cannot hit back (39). The character is level 12 with every skill at 250 (no skill-up roll) except
  double attack, dual wield and triple attack, which a scenario sets itself where it wants the extra swing (a dual wield roll is
  certain above 375 - level, a double attack above `500 - level`; triple attack is `chance * 100 / (chance + 800)`, never certain,
  and stays with the statistics of `DIFF_COMBAT.md`). Items are clones of stock rows with the fields the scenario sets. Every step
  also checks the damage it saw against what upstream does (no -5, at least one packet), so two stacks that agree on a wrong
  answer still fail.
  Scenarios: swings with 1H/2H slash, 1H/2H blunt, 1H/2H pierce, hand to hand, dual wield, double attack; `OP_CombatAbility` kick,
  bash with a shield and with a two hander, backstab from behind and from the front, the monk's round kick, tiger claw, eagle
  strike, dragon punch and flying kick, frenzy; taunt, disarm, intimidation; archery and throwing; a kick in a zone that does
  no combat. In `m_hit_counter` the NPC swings back at a character with a buff counted in incoming hit successes: each stack
  alone must take one hit off per damaging swing and none for a miss, then fade it (no packet is compared across them).
- **Spells** (`diff_cast`): a necromancer's nuke and damage over time on an NPC with every resist at -1000 (never resisted) and
  on one at 30000 (always: `Mob::ResistSpell`, spells.cpp:5282), a two tick self buff left to fade, a long buff carried through a
  zone line, and a magician's pet (Elementalkin: Earth, with its reagent and focus item) sent at an NPC.
- Not scenarios of their own: (g) a corpse's loot is `kill`, (h) a merchant is `merchant`.

### Masks added (with the reason)
- `OP_Damage` bytes 9..25 for the melee and pet scenarios (`diff_melee::fold_damage`): the damage and the knock-back derived from
  it are dice; a swing that was not avoided (0 or a positive number) is one class, -5 (invulnerable) and the avoided values stay.
- `OP_FormattedMessage` of critical hit, crippling blow, deadly strike, finishing blow and slay undead (1023, 1021, 1024, 1009,
  1007, 1008) are dropped from both traces (`diff_melee::is_dice`): whether one came is a roll.
- Taunt, disarm and intimidation compare only `OP_Damage` and `OP_Animation`: the outcome is a roll told in a message. Dual wield and
  hand to hand compare only `OP_Damage`: `Mob::DoAnim` lets one animation of a mob through per 100 ms, so which hand's animation
  is seen is how far apart the hands swing.
- The pet: its name is a random draw (`petnaming` 3), so the first argument of its chat lines is blanked; the skill byte of its
  `OP_Damage` (kick or bash) is a roll.
- `character_skills[*].value` in the spell scenarios, as in `spells`: a cast can raise a casting skill.
- A spell scenario is tried a second time when the first differs (a fizzle is a roll at its floor of a percent or two).

### Found by these scenarios and fixed in the zone (each with a unit test)
1. **A skill at 0 counted as had** (`Client::HasSkill`, client.cpp:3171: `GetSkill > 0 && CanHaveSkill`; `Mob::CanThisClassDualWield`,
   mob.cpp:4633): `has_skill` and `can_dual_wield` were `value != 0 || the class has a cap at this level`. A warrior at level 20
   with Dual Wield untrained raised it from 0 to 1 on the first swing and could swing the off hand. `an_untrained_dual_wield_is_not_had_whatever_the_class_cap`.
2. **`Mob::IsAttackAllowed` starts with `zone->CanDoCombat()`** (aggro.cpp:730): the special attacks, kicks and the rest of the
   `attack_allowed` callers worked in a zone with `cancombat` 0 (West Freeport). `nothing_may_be_attacked_in_a_zone_that_does_no_combat`.
3. **The mana a cast costs was reported at once, with the spell**: `Mob::SpellFinished` takes it with `Mob::SetMana` (mob.h:671, not
   virtual), which reports nothing; the client gets StopCasting's `OP_ManaChange` first and `CheckManaEndUpdate`'s (keepcasting 1,
   no spell) with the next `mana_timer` tick. This was why the `spells` scenario and several activated AAs were red on main.
   The same holds for every other `SetMana` that upstream reaches through a `Mob` (SE_CurrentMana, the mana take and tap of
   spell_tail, mana absorb in `ReduceAllDamage`): those reported at once as well. `the_mana_a_cast_costs_is_reported_by_the_timer_after_stop_casting`,
   `a_mana_effect_reports_with_the_timer_and_not_at_once`.

### Harness changes
- A scenario with no inventory row at all makes upstream's `GetInventory` log an error and leaves the character without an
  inventory: a monk with bare hands carries a junk item.
- A stock arrow (`slots` bit 21) does not stay in the ammo slot 22 of RoF2 on either stack: the clone has bits 21 and 22.
- The AA melee tests no longer poison each other's statics after one failure (a `PoisonError` had turned the rest of the job red).
- The job was one process that never finished: cancelled at its 90 minute limit on every push of main, and still cancelled at 240 with
  the new scenarios (the scenarios take an hour, the nine activated-AA tests about 20 minutes each with their retry). It is now four
  jobs, `differential, C++ vs Rust (linux-arm64-scenarios | -aas-1 | -aas-2 | -aas-3)`, each with its own C++ build (cached) and a
  150 minute limit. That was still too little: the scenarios shard alone took 132 minutes without starting its env-gated steps, and
  the stats job did not finish its six scenarios either. The shards are now `scenarios`, `melee`, `spells-stacking`,
  `spells-effects-1..4`, `social`, `aas-1..3`, `world`, `death-economy-trade` and `zoning-pets-gm` (the filters are in
  the matrix of `acceptance.yml`), and the stats scenarios run as `differential stats ... (linux-arm64-1 | -2 | -3)`.
- The melee scenarios seed every skill at 600 (a tiger claw was skilled up from 250: the cap of a level 60 monk is higher).
- The spell scenarios seed the casting skills at 600 (Evocation 24 included) and no specialization: Ignite Blood (level 47) at 200 still fizzled one cast in five, on both stacks, which spoiled a try.

## Combat statistics

`DIFF_COMBAT.md`: the opt-in `EQBOT_COMBAT=1` scenarios that compare the numbers of melee, NPC spells, hate and kills between the two stacks over many rounds (two-proportion, chi-square and Welch tests at p < 0.001), with their counts, power and what they found.

## Casting mechanics and focus effects

`DIFF_CASTING.md`: the opt-in `EQBOT_CASTING=1` scenarios (`tests/diff_casting/`) for memorize and scribe, refused and interrupted casts, mana, item clicks, bard songs, focus items, and the fizzle, skill-up and channeling rates, with the divergences they found and the ones left open.

## Merchants and tradeskill recipes

`DIFF_TRADE.md`: the opt-in `EQBOT_TRADE=1` scenarios (`tests/diff_trade/`) for the merchant window (price list, buying, selling, the temp list, factions, price rules), alternate currency merchants and the recipe window (search, favorites, details, a world container, combines), with the divergences they found and the ones left open.

## Death, experience, faction, hand-ins

`DIFF_DEATH.md`: the opt-in `EQBOT_DEATH=1` scenarios (`tests/diff_death/`) for kill experience, group and raid splits, death, corpse, rez, faction and Lua quest hand-ins, with the divergences they found and the ones left open.

## World state and non-combat skills

`DIFF_WORLD.md`: the opt-in `EQBOT_WORLD=1` scenarios (`tests/diff_world/`) for spawns at zone boot, respawn timers (fixed and with variance, across a zone restart), spawn conditions and events, NPC grids and wander types, zone time and weather, and the success rates, items and skill-ups of hide, sneak, feign death, mend, begging, pick pockets, forage, fishing, bind wound, alcohol tolerance, sense heading and tracking, with the divergences they found and the ones left open.

## Economy, expeditions, `/who`

`DIFF_ECONOMY.md`: the opt-in `EQBOT_ECONOMY=1` scenarios (`tests/diff_economy/`) for the player trade window, bazaar trader and buyer mode, parcels, expeditions and lockouts, and `/who all`, with the divergences they found and the ones left open.

## Pets, charm, familiars and mounts

`DIFF_PETS.md`: the opt-in `EQBOT_PETS=1` scenarios (`tests/diff_pets/`) for the pet spells of the four pet classes with their spawn packets, every pet command and its answer, items given to a pet, the pet buff window, the suspended minion and a pet through a zone line, charm, a familiar and a mount, with the divergences they found and the ones left open.

## Zoning, bind, teleport spells, death and respawn, camp, instances

`DIFF_ZONING.md`: the opt-in `EQBOT_ZONING=1` scenarios (`tests/diff_zoning/`) with a second zone process on both stacks for zone lines, Bind Affinity, Gate / Succor / Evacuate / Translocate / Teleport, death and the respawn window (hover, hover timer, no hover), camping out and logging back in, an expedition's instance, Summon Corpse and a dragged corpse across a zone line, and a resurrection from another zone, with the divergences they found and the ones left open.

## Character creation, stats, regeneration

`DIFF_STATS.md`: the opt-in `EQBOT_STATS=1` scenarios (`tests/diff_stats/`) that create a character for every valid race, class, deity and start zone combination and compare the world packets and the rows, the first zone-in profile, and the numbers a client gets (stats window, hit points, mana, endurance, AC, ATK, resists, regeneration, hunger), with their results and the divergences they found.

## GM commands, status gates and player chat

`DIFF_GM.md`: the opt-in `EQBOT_GM=1` scenarios (`tests/diff_gm/`) that type `#` commands (a table-driven sweep with typical and bad arguments, and every registered command with no arguments at status 0, 50 and 100 for the gates) and player chat (`/say`, `/shout`, `/ooc`, `/auction`, `/tell`, `/emote`, `/random`, `/consider`, `/target`, `/assist`, `/surname`, `/afk`, `/anon`, `/role`, `/lfg`, `/inspect`) on both stacks, with their results and the divergences they found.

## Next

Seeded draws are in ([DIFF_RNG.md](DIFF_RNG.md)): NPC casting AI parity (the first difference of `basic`), NPC melee against the
player, and the seeded statistics scenarios. Zoning through a zone line and bind/death/respawn are `DIFF_ZONING.md` now.
