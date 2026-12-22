# DIFF_COMBAT: combat statistics, C++ against Rust

`tests/combatstats/` (in the `diff_cpp` test binary) compares the numbers of combat between the vanilla C++ zone
(upstream 1d9cb5c) and the Rust zone. Combat is random, so nothing is compared packet by packet: a number of bots
(warrior and monk at levels 20 and 60, and for some areas two players on one NPC) fight an NPC row of the scenario's own
(inserted into the scratch copy of the PEQ database, so both stacks fight the same thing), first on the C++ stack and then
on the Rust stack, and what the bots receive is counted: `OP_Damage` (RoF2 `CombatDamage_Struct`: target, source, damage
with -1 block, -2 parry, -3 riposte, -4 dodge, 0 miss, the hand, the rampage flag), the combat messages
(`OP_FormattedMessage`, matched on the name of whoever they are about), `OP_BeginCast`, `OP_Death`, `OP_ExpUpdate`,
`OP_MoneyOnCorpse`, `OP_ItemPacket` (the loot), and the database rows after the character camps. Nothing is seeded and the
zones have no test hooks.

## How to run

```
EQBOT_COMBAT=1 cargo test -p eq-bot --test diff_cpp combatstats:: -- --nocapture --test-threads 1
```

with the variables of the other `diff_cpp` scenarios (`EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN`, `EQBOT_CPP_SRC`). One test per
area: `player_melee_against_a_fixed_npc` (area 1), `npc_melee_against_the_player` (2), `npc_spell_casting` (3),
`hate_and_aggro_of_two_players` (4), `what_a_kill_gives` (5). Without `EQBOT_COMBAT=1` they return at once (the statistics
helpers' own unit tests, `combatstats::stats::tests`, always run). Knobs: `EQBOT_COMBAT_SECS` (the fight, default 240),
`EQBOT_COMBAT_BOTS` (bots per class and level, default 3; monks get four times as many because their fists swing about
once in 2 s), `EQBOT_COMBAT_ONLY=rust|cpp` (one stack), `EQBOT_COMBAT_DEBUG=1` (what the bots saw, per bot),
`EQBOT_COMBAT_OUT=<dir>` (each test writes its table to `<dir>/area-N.md`), `EQBOT_COMBAT_CPP_LOG=<dir>` (the C++
zone's hate and aggro log, copied out). The C++ build and the PEQ database are those of the "differential, C++ vs Rust"
job (`crates/eq-bot/diff/build-linux.sh`, `.github/workflows/acceptance.yml`).

## Tests, tolerance and power

Every row compares one number of the C++ stack with the same number of the Rust stack:

- a **rate** (hit, miss, block, parry, riposte, dodge, critical hit, double and triple attack, landed spell, an item on the
  corpse) with a two-proportion z-test (pooled);
- a **mean** with Welch's test, and a **histogram** (ten equal buckets over the range of both stacks, small buckets pooled
  to at least 10 samples) with a chi-square test of homogeneity;
- a **count per second** (casts) with the conditional binomial test of two Poisson rates (casts cluster a little, so a
  failing row is looked at and not believed);
- a number with no dice in it (experience and faction per kill) must be equal within 2 %;
- a **share decided once per fight** (area 4, 30-90 s: whom the NPC swings at turns when it turns, about 3 s of spread
  between pairs) with an exact permutation test on the mean of one number per pair. Its swings are not independent
  samples: the two-proportion test on them failed both ways round between runs (B passes A: 5.1 % against 17.5 % in one,
  10.1 % against 7.0 % in another) while the pairs' swings and switch times matched. Below 7 pairs it is not judged.

Each test is at p < 0.001 (`stats::ALPHA`), because a dozen tests with a dozen rows each would otherwise fail by chance. A
row with fewer than 200 samples on a stack (100 casts) is shown and not judged. The column "smallest difference seen 4
times in 5" is the power of that row: the difference of two rates around the pooled rate that the z-test at p < 0.001 finds
80 % of the time (`4.13 * sqrt(p (1-p) (1/n1 + 1/n2))`). With the default run a rate of about 50 % is resolved to about 6
points for the warriors (2000-3000 swings per stack), 7-9 points for the monks, and about 10-13 points for rates measured
on a few hundred corpses or casts; smaller differences than that are **not excluded**. For a mean it is stated as the
distance in the mean units. Everything below is a run of the defaults (240 s fights, 3 bots per config) on the 4-core
machine of the session, both stacks on the same database, C++ first.

## Result

| area | stat compared | verdict |
|---|---|---|
| 1 player melee | hit, miss, block, parry, riposte, dodge, damage (mean and histogram), crits, double, triple | **pass**, every row (the four configs) |
| 2 NPC melee | the same numbers the other way round, and the special attacks' messages | **pass**, every row (the five configs; run again with one NPC name per slot) |
| 3 NPC spells | casts per second, which spell, landed per cast, damage of a landed nuke | **pass** |
| 4 hate and aggro | whom the NPC swings at, in phases of 30 s | **pass**, every phase (the phase where the second player's hate passes the first's: 6.8 % against 6.9 %, mean of 9 pairs); flee threshold and leash not measured (below) |
| 5 per kill | item rates, coin, respawn delay, experience, faction, kills | **pass**: 225,736 experience and -5 faction per kill on both stacks, equal loot, coin and respawn delay |

### Rust bugs found and fixed (each with a unit test in `crates/zone`)

1. **A run speed of 0 roots an NPC for good** (`Mob::permarooted`, mob.cpp:439: `permarooted = (runspeed > 0) ? false :
   true`; `IsRooted()` is `rooted || permarooted`, mob.h:1227). The Rust zone had no such flag. Two players on one
   stationary NPC (area 4): the C++ NPC takes the closest entity of its hate list whatever the hate (`Mob::AI_Process`,
   mob_ai.cpp:1062, `HateList::GetClosestEntOnHateList`), the Rust NPC stayed on the player with the most hate. Fixed with
   `MobState::perma_rooted` and `is_rooted()` at the sites that mirror upstream `IsRooted()`: the retarget, frustrated
   aggro (aggro.cpp:449), the engaged and fear code (mob_ai.cpp:732-766, 993, 1344), melee push (attack.cpp:4527), the
   archery bonus on a stationary target (attack.cpp:6377), the NPC spell AI's root, snare and cast-only checks
   (mob_ai.cpp:68, 158, 321), bots and mercs reading a target's rooted state (bot.cpp:12099, botspellsai.cpp:96,
   merc.cpp:1139, 3798), `Mob:IsRooted()` for Lua and the API, and the idle follow and pet walk (mob_ai.cpp:1394).
   Tests: `an_npc_without_a_run_speed_is_rooted_for_good` (quest_snap_tests.rs). Seven tests that had meant a mobile NPC
   but built one from a default NPC type (run speed 0) now say `runspeed: 1.25` or `perma_rooted = false`.
2. **The first swing after /autoattack came one attack delay late** (`Client::Handle_OP_AutoAttack` ->
   `Client::SetAttackTimer`, attack.cpp:6625; `Timer::SetAtTrigger`, timer.cpp:147). `SetAtTrigger` enables a timer
   without restarting its clock and the attack timers are made enabled with 2000 ms (mob.cpp:105), so the C++ player swings
   at once (0.05 s after the packet in the differential run, also a monk with a 3.5 s fist delay) and a toggle of
   /autoattack leaves the time of the last swing standing. The Rust port restarted the timer, so a fight began a delay
   late: a monk that auto attacked for 2 s never hit and never pulled an NPC (the NPC melee area showed no swing at a
   monk at all). New `Timer::set_trigger` (exactly `SetAtTrigger`) and a faithful `refresh_client_attack_timers`. Test:
   `the_first_swing_after_auto_attack_comes_at_once`.

3. **A new NPC swung at once** (`NPC::SetAttackTimer`, attack.cpp:6727: `SetAtTrigger(speed, true, true)`, timer.cpp:147,
   on the `attack_timer(2000)` made with the NPC, mob.cpp:105). The clock of that timer runs from the NPC's making, so a
   freshly spawned NPC swings once its attack delay has run since it appeared and an older one at its first tick. The Rust
   zone started and triggered the timer at the first fight, so every NPC swung at its first tick. Area 5 showed it: a bot
   killing a 5 HP NPC (the NPC lives under a second after it appears) was hit 75-176 a swing by a level 40 NPC whose row
   has min 0, max 1 (the `npc_scale_global_base` damage replaces both when either is 0), and every Rust bot died once
   (799,999 experience lost to the death penalty each, and the time dead), while no C++ bot was hit more than a few times in
   28 kills. This was the whole of the "6 % less experience" and the "fewer kills in the same time" of the first report.
   Fixed for the primary and the off hand timer of an NPC that is no bot or merc (`npc_melee_tick`). Test:
   `a_new_npcs_first_swing_waits_for_its_delay`. Left as it was: a merc (`merc_combat.rs`) and a bot swing at once on a fresh
   spawn (merc.cpp:1199 / bot.cpp read the same timer).
4. **The NPCs of the first spawn pass were not scaled** (`Zone::Init`, zone.cpp:1164: `npc_scale_manager->LoadScaleData()`
   comes before `LoadGrids` and `PopulateZoneSpawnList`, zone.cpp:1192). The Rust zone loaded the `npc_scale_global_base`
   rows after the spawn list, so the NPCs a zone starts with kept 0 for the ATK, accuracy and stats of their type row until
   they respawned (a level 60 NPC: offense 296 against 392 and to-hit 597 against 713 in the C++ `DoAttack` log, the 96 ATK
   and 96 accuracy of the level 60 row). That was the level 60 monk and warrior of area 2 (an NPC that hit less often and
   for less on Rust). Test: `the_scale_data_is_loaded_with_the_spawn_list` (a weak test: it checks that the load is part of
   `zone_init_npcs`; the scaling itself is `spawning_scales_the_stats_a_type_leaves_at_zero`).

Reviewed by the `parity-reviewer` agent (not the session that wrote them): no blocking finding in either; its notes became
the extra `IsRooted()` sites above, and the residual list below.

### Differences that were the harness, not the zone (fixed in `diff_cpp.rs`)

The Rust side of the scratch database is a copy of listed tables. Three tables the zone reads were missing, and the C++
zone read the real ones: `npc_scale_global_base` (the ATK, Accuracy and Avoidance a level gives an NPC whose row has 0: the
level 60 NPC hit differently), `level_exp_mods` (the experience of a kill by level, `Zone:LevelBasedEXPMods` is on in the PEQ
rule set) and the `npc_spells` tables (copied for these tests). They are in the copy list now, which also makes the other
`diff_cpp` scenarios' NPCs closer to the C++ ones. Area 5's NPCs have `aggroradius` 1: with 0 an NPC aggroes at 70 (zonedb.cpp:1783, the same in the Rust zone), the 18 NPCs stand
7 units apart, and every bot near a dying NPC is on its hate list and takes its faction hit and shares its experience (the
first run's -8.95 against -5.52 faction a kill was that, `HateList::DoFactionHits`, hate_list.cpp:288). Also found by running
it: a character name the name filter refuses
(three equal letters in a row), a spell id that is 0xFFFF in `OP_Damage` when there is none, and that the bot's own model
keeps a dead NPC's entry (deaths and respawns are read from `OP_Death` and `OP_ZoneEntry`).

The Rust zone runs as a library of the debug test binary. Unoptimized zlib-rs could not keep up with the melee areas'
bots, datagrams were lost, and the rounds that arrived in one burst were counted as double and triple attacks
(monk 20 triple attack, p 5e-5). The root `Cargo.toml` optimizes it in the dev profile.

### Open, not explained

- **NPC name clash, found later**: `npc_name` took the slot modulo 26 and area 2 has 33 slots, so seven bots picked
  another bot's NPC. Until it was fixed, NPC enrage, rampage and flurry had no comparison (the special NPC was not fought,
  or fought by the wrong bot), and the "swings per second" of the warrior rows and the run to run spread reported for the
  level 60 melee rows came from that run. The area 2 table below is from the run with one name per slot.
- **Enrage** never started on either stack: the special NPC has 100 million hit points and never gets low enough, so
  enrage still has no comparison. Rampage and flurry do.

### Not done

- **Flee threshold**: the C++ zone of the harness has no map and `Mob::CalculateNewFearpoint` dereferences the null map
  (`zone->zonemap->FindCeiling`, fearpath.cpp:380; the same is in the AA scenarios' note), so a fleeing NPC takes the
  oracle down. The maps repository is not reachable from the session. A run needs a map file in both zones.
- **Leash and return home** (a mobile NPC chasing a player away from its spawn point) are not scripted.
- A tolerance of 6 points cannot see a bug of 2 points; a bigger run (`EQBOT_COMBAT_SECS`, `EQBOT_COMBAT_BOTS`) narrows it
  with the square root of the samples.
- A dual wielding client's off hand timer in its first 2 s differs (a client swings its off hand at once, benign); the
  reviews noted it. (The NPC's swing timers are retimed as `NPC::SetAttackTimer` does: on a buff change, new target,
  charm, item or `ModifyNPCStat`.)

## Cost

The five areas took, in one run on the 4-core machine of the session (both stacks, stack start and fights):
player_melee: 543 s
npc_melee: 570 s
npc_spell_casting: 532 s
hate_and_aggro: 419 s
what_a_kill_gives: 362 s
about 40 minutes in all, with 33 bots on the stack at once for the melee areas. That is too much for every push: the tests
are opt-in (`EQBOT_COMBAT=1`) and are meant for a scheduled or manual run (a job of their own next to "differential, C++ vs
Rust", which takes the same 25 minutes for its 25 scenarios). A smoke run (`EQBOT_COMBAT_SECS=60 EQBOT_COMBAT_BOTS=1`, about
4 minutes an area) checks that the harness works but judges almost nothing.

## Tables

The tables are what the tests print (`EQBOT_COMBAT_OUT`). "C++" and "Rust" are the counts of the two stacks.

### Area 1: player melee against a fixed NPC

A level 20 or 60 warrior-class NPC with 100 million HP and AC 5 x level, damage 1-2, attack delay 3 s; a warrior with a
1H sword of damage 12 and delay 0.4 s (Test Sword, an item of the scenario), or a monk with fists, at level 20 or 60, each
skill at the cap of the level, auto attacking for 240 s.

| config | statistic | C++ | Rust | test | p | smallest difference seen 4 times in 5 | verdict |
|---|---|---|---|---|---|---|---|
| warrior20 | swings per second per bot | 2.94 | 3.00 | - | - | - | info |
| warrior20 | hit rate (damage > 0 of all swings) | 1332/2120 = 62.83 % | 1282/2163 = 59.27 % | z (2 proportions) | 0.017 | 6.2 points | pass |
| warrior20 | miss (damage 0) | 625/2120 = 29.48 % | 661/2163 = 30.56 % | z (2 proportions) | 0.441 | 5.8 points | pass |
| warrior20 | blocked by the NPC | 0/2120 = 0.00 % | 0/2163 = 0.00 % | z (2 proportions) | 1.000 | 1.3 points | pass |
| warrior20 | parried by the NPC | 72/2120 = 3.40 % | 96/2163 = 4.44 % | z (2 proportions) | 0.079 | 2.5 points | pass |
| warrior20 | riposted by the NPC | 35/2120 = 1.65 % | 49/2163 = 2.27 % | z (2 proportions) | 0.147 | 1.8 points | pass |
| warrior20 | dodged by the NPC | 56/2120 = 2.64 % | 75/2163 = 3.47 % | z (2 proportions) | 0.117 | 2.2 points | pass |
| warrior20 | damage of a hit: mean | n 1332 min 1 max 52 mean 13.44 | n 1282 min 1 max 52 mean 13.11 | Welch | 0.324 | 1.41 of the mean | pass |
| warrior20 | damage of a hit: histogram of 10 buckets over 1..52 | 358 179 265 229 283 6 2 2 1 7 | 368 187 234 196 278 11 0 2 1 5 | chi-square, 6 df | 0.405 | - | pass |
| warrior20 | critical hits (messages per hit) | 18/1332 = 1.35 % | 19/1282 = 1.48 % | z (2 proportions) | 0.777 | 1.9 points | pass |
| warrior20 | double attack (a tick of 2 or more swings per tick) | 421/1698 = 24.79 % | 431/1731 = 24.90 % | z (2 proportions) | 0.943 | 6.1 points | pass |
| warrior20 | triple attack (a tick of 3 or more swings per tick) | 1/1698 = 0.06 % | 1/1731 = 0.06 % | z (2 proportions) | 0.989 | 1.4 points | pass |
| warrior20 | swings per tick: 1 / 2 / 3 / 4+ | [1277, 420, 1, 0] | [1300, 430, 1, 0] | - | - | - | info |
| warrior20 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| warrior60 | swings per second per bot | 4.05 | 4.10 | - | - | - | info |
| warrior60 | hit rate (damage > 0 of all swings) | 1440/2913 = 49.43 % | 1426/2953 = 48.29 % | z (2 proportions) | 0.381 | 5.4 points | pass |
| warrior60 | miss (damage 0) | 859/2913 = 29.49 % | 909/2953 = 30.78 % | z (2 proportions) | 0.280 | 5.0 points | pass |
| warrior60 | blocked by the NPC | 0/2913 = 0.00 % | 0/2953 = 0.00 % | z (2 proportions) | 1.000 | 1.1 points | pass |
| warrior60 | parried by the NPC | 203/2913 = 6.97 % | 237/2953 = 8.03 % | z (2 proportions) | 0.124 | 2.8 points | pass |
| warrior60 | riposted by the NPC | 181/2913 = 6.21 % | 179/2953 = 6.06 % | z (2 proportions) | 0.809 | 2.6 points | pass |
| warrior60 | dodged by the NPC | 230/2913 = 7.90 % | 202/2953 = 6.84 % | z (2 proportions) | 0.122 | 2.8 points | pass |
| warrior60 | damage of a hit: mean | n 1440 min 12 max 72 mean 25.96 | n 1426 min 12 max 75 mean 26.27 | Welch | 0.500 | 1.91 of the mean | pass |
| warrior60 | damage of a hit: histogram of 10 buckets over 12..75 | 492 244 223 236 94 82 41 25 1 2 | 482 239 206 230 119 71 52 24 2 1 | chi-square, 7 df | 0.554 | - | pass |
| warrior60 | critical hits (messages per hit) | 15/1440 = 1.04 % | 17/1426 = 1.19 % | z (2 proportions) | 0.701 | 1.6 points | pass |
| warrior60 | double attack (a tick of 2 or more swings per tick) | 1025/1678 = 61.08 % | 1035/1697 = 60.99 % | z (2 proportions) | 0.955 | 6.9 points | pass |
| warrior60 | triple attack (a tick of 3 or more swings per tick) | 208/1678 = 12.40 % | 216/1697 = 12.73 % | z (2 proportions) | 0.771 | 4.7 points | pass |
| warrior60 | swings per tick: 1 / 2 / 3 / 4+ | [653, 817, 206, 2] | [662, 819, 211, 5] | - | - | - | info |
| warrior60 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| monk20 | swings per second per bot | 0.42 | 0.42 | - | - | - | info |
| monk20 | hit rate (damage > 0 of all swings) | 760/1220 = 62.30 % | 777/1215 = 63.95 % | z (2 proportions) | 0.397 | 8.1 points | pass |
| monk20 | miss (damage 0) | 334/1220 = 27.38 % | 330/1215 = 27.16 % | z (2 proportions) | 0.905 | 7.5 points | pass |
| monk20 | blocked by the NPC | 0/1220 = 0.00 % | 0/1215 = 0.00 % | z (2 proportions) | 1.000 | 1.7 points | pass |
| monk20 | parried by the NPC | 52/1220 = 4.26 % | 39/1215 = 3.21 % | z (2 proportions) | 0.171 | 3.2 points | pass |
| monk20 | riposted by the NPC | 26/1220 = 2.13 % | 21/1215 = 1.73 % | z (2 proportions) | 0.470 | 2.3 points | pass |
| monk20 | dodged by the NPC | 48/1220 = 3.93 % | 48/1215 = 3.95 % | z (2 proportions) | 0.984 | 3.3 points | pass |
| monk20 | damage of a hit: mean | n 760 min 1 max 10 mean 5.03 | n 777 min 1 max 10 mean 4.81 | Welch | 0.107 | 0.56 of the mean | pass |
| monk20 | damage of a hit: histogram of 10 buckets over 1..10 | 100 70 71 113 59 72 64 157 52 2 | 130 70 60 115 62 94 69 124 48 5 | chi-square, 8 df | 0.164 | - | pass |
| monk20 | critical hits (messages per hit) | 0/760 = 0.00 % | 0/777 = 0.00 % | z (2 proportions) | 1.000 | 2.1 points | pass |
| monk20 | double attack (a tick of 2 or more swings per tick) | 257/959 = 26.80 % | 247/967 = 25.54 % | z (2 proportions) | 0.531 | 8.3 points | pass |
| monk20 | triple attack (a tick of 3 or more swings per tick) | 4/959 = 0.42 % | 1/967 = 0.10 % | z (2 proportions) | 0.176 | 1.9 points | pass |
| monk20 | swings per tick: 1 / 2 / 3 / 4+ | [702, 253, 4, 0] | [720, 246, 1, 0] | - | - | - | info |
| monk20 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| monk60 | swings per second per bot | 0.61 | 0.62 | - | - | - | info |
| monk60 | hit rate (damage > 0 of all swings) | 1030/1750 = 58.86 % | 1031/1793 = 57.50 % | z (2 proportions) | 0.413 | 6.8 points | pass |
| monk60 | miss (damage 0) | 409/1750 = 23.37 % | 440/1793 = 24.54 % | z (2 proportions) | 0.415 | 5.9 points | pass |
| monk60 | blocked by the NPC | 0/1750 = 0.00 % | 0/1793 = 0.00 % | z (2 proportions) | 1.000 | 1.4 points | pass |
| monk60 | parried by the NPC | 114/1750 = 6.51 % | 129/1793 = 7.19 % | z (2 proportions) | 0.423 | 3.5 points | pass |
| monk60 | riposted by the NPC | 85/1750 = 4.86 % | 84/1793 = 4.68 % | z (2 proportions) | 0.810 | 3.0 points | pass |
| monk60 | dodged by the NPC | 112/1750 = 6.40 % | 109/1793 = 6.08 % | z (2 proportions) | 0.693 | 3.4 points | pass |
| monk60 | damage of a hit: mean | n 1030 min 12 max 29 mean 17.92 | n 1031 min 12 max 29 mean 17.98 | Welch | 0.783 | 0.84 of the mean | pass |
| monk60 | damage of a hit: histogram of 10 buckets over 12..29 | 229 134 137 87 161 91 38 76 46 31 | 225 130 154 69 160 99 43 68 52 31 | chi-square, 9 df | 0.866 | - | pass |
| monk60 | critical hits (messages per hit) | 0/1030 = 0.00 % | 0/1031 = 0.00 % | z (2 proportions) | 1.000 | 1.8 points | pass |
| monk60 | double attack (a tick of 2 or more swings per tick) | 608/1003 = 60.62 % | 610/994 = 61.37 % | z (2 proportions) | 0.731 | 9.0 points | pass |
| monk60 | triple attack (a tick of 3 or more swings per tick) | 130/1003 = 12.96 % | 175/994 = 17.61 % | z (2 proportions) | 0.004 | 6.7 points | pass |
| monk60 | swings per tick: 1 / 2 / 3 / 4+ | [395, 478, 121, 9] | [384, 435, 162, 13] | - | - | - | info |
| monk60 | swings with the rampage flag | 0 | 0 | - | - | - | info |

Wall clock: C++ 260 s, Rust 264 s (stack start, 240 s fights).

### Area 2: NPC melee against the player

The NPC (class warrior, damage 1-30, attack delay 0.4 s, AC 5 x level; the last config has delay 1 s and enrage, rampage and
flurry) is started by two seconds of the player's auto attack, which then stops. The player wears an item with 20000 HP so
that nothing dies.

| config | statistic | C++ | Rust | test | p | smallest difference seen 4 times in 5 | verdict |
|---|---|---|---|---|---|---|---|
| warrior20 | swings per second per bot | 2.96 | 3.06 | - | - | - | info |
| warrior20 | hit rate (damage > 0 of all swings) | 1134/2129 = 53.26 % | 1190/2205 = 53.97 % | z (2 proportions) | 0.642 | 6.3 points | pass |
| warrior20 | miss (damage 0) | 779/2129 = 36.59 % | 794/2205 = 36.01 % | z (2 proportions) | 0.691 | 6.0 points | pass |
| warrior20 | blocked by the player | 0/2129 = 0.00 % | 0/2205 = 0.00 % | z (2 proportions) | 1.000 | 1.2 points | pass |
| warrior20 | parried by the player | 84/2129 = 3.95 % | 81/2205 = 3.67 % | z (2 proportions) | 0.640 | 2.4 points | pass |
| warrior20 | riposted by the player | 37/2129 = 1.74 % | 56/2205 = 2.54 % | z (2 proportions) | 0.069 | 1.8 points | pass |
| warrior20 | dodged by the player | 95/2129 = 4.46 % | 84/2205 = 3.81 % | z (2 proportions) | 0.280 | 2.5 points | pass |
| warrior20 | damage of a hit: mean | n 1134 min 2 max 28 mean 23.21 | n 1190 min 2 max 28 mean 23.16 | Welch | 0.866 | 1.15 of the mean | pass |
| warrior20 | damage of a hit: histogram of 10 buckets over 2..28 | 11 21 19 52 72 88 57 78 73 663 | 10 29 23 59 62 79 69 104 70 685 | chi-square, 9 df | 0.604 | - | pass |
| warrior20 | double attack (a tick of 2 or more swings per tick) | 362/1758 = 20.59 % | 421/1773 = 23.75 % | z (2 proportions) | 0.024 | 5.8 points | pass |
| warrior20 | triple attack (a tick of 3 or more swings per tick) | 9/1758 = 0.51 % | 11/1773 = 0.62 % | z (2 proportions) | 0.668 | 1.4 points | pass |
| warrior20 | swings per tick: 1 / 2 / 3 / 4+ | [1396, 353, 9, 0] | [1352, 410, 11, 0] | - | - | - | info |
| warrior20 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| warrior60 | swings per second per bot | 3.98 | 4.04 | - | - | - | info |
| warrior60 | hit rate (damage > 0 of all swings) | 1461/2867 = 50.96 % | 1506/2912 = 51.72 % | z (2 proportions) | 0.564 | 5.4 points | pass |
| warrior60 | miss (damage 0) | 808/2867 = 28.18 % | 828/2912 = 28.43 % | z (2 proportions) | 0.832 | 4.9 points | pass |
| warrior60 | blocked by the player | 0/2867 = 0.00 % | 0/2912 = 0.00 % | z (2 proportions) | 1.000 | 1.1 points | pass |
| warrior60 | parried by the player | 219/2867 = 7.64 % | 196/2912 = 6.73 % | z (2 proportions) | 0.181 | 2.8 points | pass |
| warrior60 | riposted by the player | 184/2867 = 6.42 % | 175/2912 = 6.01 % | z (2 proportions) | 0.520 | 2.6 points | pass |
| warrior60 | dodged by the player | 195/2867 = 6.80 % | 207/2912 = 7.11 % | z (2 proportions) | 0.646 | 2.8 points | pass |
| warrior60 | damage of a hit: mean | n 1461 min 4 max 60 mean 24.73 | n 1506 min 4 max 60 mean 24.73 | Welch | 0.985 | 1.21 of the mean | pass |
| warrior60 | damage of a hit: histogram of 10 buckets over 4..60 | 49 135 173 172 894 1 2 3 1 31 | 50 130 175 183 934 2 2 2 2 26 | chi-square, 6 df | 0.989 | - | pass |
| warrior60 | double attack (a tick of 2 or more swings per tick) | 1066/1759 = 60.60 % | 1096/1773 = 61.82 % | z (2 proportions) | 0.459 | 6.8 points | pass |
| warrior60 | triple attack (a tick of 3 or more swings per tick) | 42/1759 = 2.39 % | 43/1773 = 2.43 % | z (2 proportions) | 0.942 | 2.1 points | pass |
| warrior60 | swings per tick: 1 / 2 / 3 / 4+ | [693, 1024, 42, 0] | [677, 1053, 43, 0] | - | - | - | info |
| warrior60 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| monk20 | swings per second per bot | 3.01 | 3.02 | - | - | - | info |
| monk20 | hit rate (damage > 0 of all swings) | 4490/8665 = 51.82 % | 4580/8693 = 52.69 % | z (2 proportions) | 0.252 | 3.1 points | pass |
| monk20 | miss (damage 0) | 3199/8665 = 36.92 % | 3129/8693 = 35.99 % | z (2 proportions) | 0.206 | 3.0 points | pass |
| monk20 | blocked by the player | 503/8665 = 5.80 % | 479/8693 = 5.51 % | z (2 proportions) | 0.401 | 1.4 points | pass |
| monk20 | parried by the player | 0/8665 = 0.00 % | 0/8693 = 0.00 % | z (2 proportions) | 1.000 | 0.6 points | pass |
| monk20 | riposted by the player | 169/8665 = 1.95 % | 170/8693 = 1.96 % | z (2 proportions) | 0.980 | 0.9 points | pass |
| monk20 | dodged by the player | 304/8665 = 3.51 % | 335/8693 = 3.85 % | z (2 proportions) | 0.227 | 1.2 points | pass |
| monk20 | damage of a hit: mean | n 4490 min 1 max 29 mean 21.34 | n 4580 min 1 max 29 mean 21.14 | Welch | 0.275 | 0.76 of the mean | pass |
| monk20 | damage of a hit: histogram of 10 buckets over 1..29 | 188 157 195 254 313 386 329 354 329 1985 | 183 185 235 264 322 351 338 383 324 1995 | chi-square, 9 df | 0.485 | - | pass |
| monk20 | double attack (a tick of 2 or more swings per tick) | 1587/7033 = 22.57 % | 1564/7090 = 22.06 % | z (2 proportions) | 0.470 | 2.9 points | pass |
| monk20 | triple attack (a tick of 3 or more swings per tick) | 45/7033 = 0.64 % | 38/7090 = 0.54 % | z (2 proportions) | 0.419 | 0.7 points | pass |
| monk20 | swings per tick: 1 / 2 / 3 / 4+ | [5446, 1542, 45, 0] | [5526, 1526, 37, 1] | - | - | - | info |
| monk20 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| monk60 | swings per second per bot | 4.03 | 4.03 | - | - | - | info |
| monk60 | hit rate (damage > 0 of all swings) | 5602/11605 = 48.27 % | 5664/11610 = 48.79 % | z (2 proportions) | 0.434 | 2.7 points | pass |
| monk60 | miss (damage 0) | 2983/11605 = 25.70 % | 2970/11610 = 25.58 % | z (2 proportions) | 0.830 | 2.4 points | pass |
| monk60 | blocked by the player | 1584/11605 = 13.65 % | 1562/11610 = 13.45 % | z (2 proportions) | 0.664 | 1.9 points | pass |
| monk60 | parried by the player | 0/11605 = 0.00 % | 0/11610 = 0.00 % | z (2 proportions) | 1.000 | 0.5 points | pass |
| monk60 | riposted by the player | 655/11605 = 5.64 % | 679/11610 = 5.85 % | z (2 proportions) | 0.504 | 1.3 points | pass |
| monk60 | dodged by the player | 781/11605 = 6.73 % | 735/11610 = 6.33 % | z (2 proportions) | 0.218 | 1.3 points | pass |
| monk60 | damage of a hit: mean | n 5602 min 1 max 63 mean 22.77 | n 5664 min 1 max 63 mean 22.56 | Welch | 0.238 | 0.75 of the mean | pass |
| monk60 | damage of a hit: histogram of 10 buckets over 1..63 | 464 588 754 880 2796 11 10 11 6 82 | 450 610 826 847 2831 15 12 8 2 63 | chi-square, 8 df | 0.331 | - | pass |
| monk60 | double attack (a tick of 2 or more swings per tick) | 4404/7033 = 62.62 % | 4357/7093 = 61.43 % | z (2 proportions) | 0.144 | 3.4 points | pass |
| monk60 | triple attack (a tick of 3 or more swings per tick) | 167/7033 = 2.37 % | 159/7093 = 2.24 % | z (2 proportions) | 0.599 | 1.0 points | pass |
| monk60 | swings per tick: 1 / 2 / 3 / 4+ | [2629, 4237, 166, 1] | [2736, 4198, 158, 1] | - | - | - | info |
| monk60 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| warrior60special | swings per second per bot | 2.09 | 2.14 | - | - | - | info |
| warrior60special | hit rate (damage > 0 of all swings) | 772/1504 = 51.33 % | 803/1542 = 52.08 % | z (2 proportions) | 0.681 | 7.5 points | pass |
| warrior60special | miss (damage 0) | 420/1504 = 27.93 % | 441/1542 = 28.60 % | z (2 proportions) | 0.680 | 6.7 points | pass |
| warrior60special | blocked by the player | 0/1504 = 0.00 % | 0/1542 = 0.00 % | z (2 proportions) | 1.000 | 1.5 points | pass |
| warrior60special | parried by the player | 119/1504 = 7.91 % | 115/1542 = 7.46 % | z (2 proportions) | 0.638 | 4.0 points | pass |
| warrior60special | riposted by the player | 83/1504 = 5.52 % | 79/1542 = 5.12 % | z (2 proportions) | 0.627 | 3.4 points | pass |
| warrior60special | dodged by the player | 110/1504 = 7.31 % | 104/1542 = 6.74 % | z (2 proportions) | 0.539 | 3.8 points | pass |
| warrior60special | damage of a hit: mean | n 772 min 4 max 60 mean 25.49 | n 803 min 4 max 60 mean 25.42 | Welch | 0.870 | 1.83 of the mean | pass |
| warrior60special | damage of a hit: histogram of 10 buckets over 4..60 | 25 66 84 98 466 1 1 2 2 27 | 30 56 88 90 504 2 6 5 1 21 | chi-square, 7 df | 0.394 | - | pass |
| warrior60special | double attack (a tick of 2 or more swings per tick) | 495/769 = 64.37 % | 497/773 = 64.29 % | z (2 proportions) | 0.976 | 10.1 points | pass |
| warrior60special | triple attack (a tick of 3 or more swings per tick) | 150/769 = 19.51 % | 163/773 = 21.09 % | z (2 proportions) | 0.440 | 8.5 points | pass |
| warrior60special | swings per tick: 1 / 2 / 3 / 4+ | [274, 345, 62, 88] | [276, 334, 57, 106] | - | - | - | info |
| warrior60special | swings with the rampage flag | 0 | 0 | - | - | - | info |
| warrior60special | message 'enrage start' (1042) per NPC round | 0/769 = 0.00 % | 0/773 = 0.00 % | z (2 proportions) | 1.000 | 2.1 points | pass |
| warrior60special | message 'enrage end' (1043) per NPC round | 0/769 = 0.00 % | 0/773 = 0.00 % | z (2 proportions) | 1.000 | 2.1 points | pass |
| warrior60special | message 'rampage' (1044) per NPC round | 122/769 = 15.86 % | 117/773 = 15.14 % | z (2 proportions) | 0.693 | 7.6 points | pass |
| warrior60special | message 'flurry' (1045) per NPC round | 133/769 = 17.30 % | 155/773 = 20.05 % | z (2 proportions) | 0.165 | 8.2 points | pass |

Wall clock: C++ 261 s, Rust 288 s (stack start, 240 s fights).

### Area 3: NPC spell casting

A level 60 wizard NPC with a list of three nukes (1639 magic, 1637 fire, 464 cold), 10 million mana, against a level 60
warrior with 20000 extra HP; the list's timers are 0.5-1 s.

| config | statistic | C++ | Rust | test | p | smallest difference seen 4 times in 5 | verdict |
|---|---|---|---|---|---|---|---|
| caster60 | nuke casts (OP_BeginCast of the NPC) | 230 in 2160 s = 0.106 per s | 221 in 2160 s = 0.102 per s | z (2 Poisson rates) | 0.672 | - | pass |
| caster60 | which spell: casts of 1639 / 1637 / 464 | [141, 72, 17] | [129, 61, 31] | chi-square, 2 df | 0.069 | - | pass |
| caster60 | spell 1639 landed (damage packets per cast) | 125/141 = 88.65 % | 116/129 = 89.92 % | z (2 proportions) | - | - | not judged (too few) |
| caster60 | spell 1637 landed (damage packets per cast) | 69/72 = 95.83 % | 57/61 = 93.44 % | z (2 proportions) | - | - | not judged (too few) |
| caster60 | spell 464 landed (damage packets per cast) | 16/17 = 94.12 % | 28/31 = 90.32 % | z (2 proportions) | - | - | not judged (too few) |
| caster60 | any nuke landed | 210/230 = 91.30 % | 201/221 = 90.95 % | z (2 proportions) | 0.895 | 11.1 points | pass |
| caster60 | damage of a landed nuke: mean | n 210 min 31 max 688 mean 596.80 | n 201 min 13 max 688 mean 556.72 | Welch | 0.018 | 69.77 of the mean | pass |
| caster60 | damage of a landed nuke: histogram of 10 buckets over 13..688 | 3 3 2 2 17 4 3 6 0 170 | 8 3 4 4 27 4 3 1 0 147 | chi-square, 4 df | 0.103 | - | pass |

Wall clock: C++ 255 s, Rust 258 s (stack start, 240 s fights).

### Area 4: hate and aggro

Two level 60 warriors on one mobile level 60 NPC; the first swings for 30 s, the second from then on. Six phases of 30 s,
the share of the NPC's swings that go to the first player. With 9 pairs the permutation rows see a difference of about
7 s in when the NPC turns (an estimate from the 3 s spread), not a smaller one.

| config | statistic | C++ | Rust | test | p | smallest difference seen 4 times in 5 | verdict |
|---|---|---|---|---|---|---|---|
| pair | phase A alone (0-30 s): NPC swings at A | 1144/1144 = 100.00 % | 1143/1143 = 100.00 % | z (2 proportions) | 1.000 | 1.7 points | pass |
| pair | phase B starts (30-60 s): NPC swings at A | 9 pairs, mean 93.06 % | 9 pairs, mean 94.33 % | permutation (pairs) | 0.527 | - | pass |
| pair | phase B passes A (60-90 s): NPC swings at A | 9 pairs, mean 6.78 % | 9 pairs, mean 6.86 % | permutation (pairs) | 0.978 | - | pass |
| pair | phase B (90-120 s): NPC swings at A | 0/1169 = 0.00 % | 0/1174 = 0.00 % | z (2 proportions) | 1.000 | 1.7 points | pass |
| pair | phase B (120-150 s): NPC swings at A | 0/1147 = 0.00 % | 0/1145 = 0.00 % | z (2 proportions) | 1.000 | 1.7 points | pass |
| pair | phase B (150-180 s): NPC swings at A | 0/1157 = 0.00 % | 0/1133 = 0.00 % | z (2 proportions) | 1.000 | 1.7 points | pass |

Wall clock: C++ 197 s, Rust 204 s (stack start, 240 s fights).

### Area 5: what a kill gives

A level 40 warrior with the experience of level 40 kills a level 40 NPC of 5 HP, 28 times, looking into the corpse each time
(coin 100-2000 copper around 500; items at 100, 50, 25 and 10 %; a faction hit of -5; aggro radius 1; the NPC respawns
after 3 s).

| config | statistic | C++ | Rust | test | p | smallest difference seen 4 times in 5 | verdict |
|---|---|---|---|---|---|---|---|
| warrior40 | kills (corpses looked into) | 504 | 504 | - | - | - | info |
| warrior40 | kills (OP_Death with the player as the killer) | 504 | 504 | - | - | - | info |
| warrior40 | TestLootAlpha held (100 % in the table) | 504/504 = 100.00 % | 504/504 = 100.00 % | z (2 proportions) | 1.000 | 2.6 points | pass |
| warrior40 | TestLootBeta held (50 % in the table) | 263/504 = 52.18 % | 255/504 = 50.60 % | z (2 proportions) | 0.614 | 13.0 points | pass |
| warrior40 | TestLootGamma held (25 % in the table) | 141/504 = 27.98 % | 104/504 = 20.63 % | z (2 proportions) | 0.007 | 11.2 points | pass |
| warrior40 | TestLootDelta held (10 % in the table) | 44/504 = 8.73 % | 57/504 = 11.31 % | z (2 proportions) | 0.173 | 7.8 points | pass |
| warrior40 | seconds from a kill to the NPC's next spawn: mean | n 504 min 3.100536207 max 4.061354145 mean 3.51 | n 504 min 3.129494764 max 4.054707945 mean 3.53 | Welch | 0.298 | 0.05 of the mean | pass |
| warrior40 | seconds from a kill to the NPC's next spawn: histogram of 10 buckets over 3.100536207..4.061354145 | 74 24 8 16 137 219 12 9 0 5 | 53 43 16 4 119 234 12 18 0 5 | chi-square, 8 df | 0.003 | - | pass |
| warrior40 | seconds from the NPC's spawn to its death: mean | n 504 min 0.448108892 max 5.633651046 mean 0.82 | n 504 min 0.416882681 max 7.065808013 mean 0.85 | Welch | 0.620 | 0.22 of the mean | pass |
| warrior40 | seconds from the NPC's spawn to its death: histogram of 10 buckets over 0.416882681..7.065808013 | 443 20 6 12 20 2 0 1 0 0 | 439 28 6 10 7 5 3 2 1 3 | chi-square, 5 df | 0.011 | - | pass |
| warrior40 | coin per corpse, copper: mean | n 504 min 100 max 2000 mean 506.71 | n 504 min 100 max 1999 mean 485.89 | Welch | 0.461 | 116.66 of the mean | pass |
| warrior40 | coin per corpse, copper: histogram of 10 buckets over 100..2000 | 180 191 38 15 14 14 9 15 10 18 | 202 181 31 9 11 21 15 9 12 13 | chi-square, 9 df | 0.393 | - | pass |
| warrior40 | experience per kill (character_data.exp after camping) | 225736.000 | 225736.000 | equal within 2.0 % | 1.000 | - | pass |
| warrior40 | faction change per kill (all faction values summed) | -5.000 | -5.000 | equal within 2.0 % | 1.000 | - | pass |

Wall clock: C++ 172 s, Rust 171 s (stack start, 240 s fights).
