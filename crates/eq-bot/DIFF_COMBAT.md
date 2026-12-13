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
- a number with no dice in it (experience and faction per kill) must be equal within 2 %.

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
| 2 NPC melee | the same numbers the other way round | **pass except the level 60 monk**: hit rate 47.2 % (C++) against 41.2 % (Rust), mean damage 22.2 against 20.3 (open, below); the special attack NPC (enrage, rampage, flurry) never used them on either stack |
| 3 NPC spells | casts per second, which spell, landed per cast, damage of a landed nuke | **pass** |
| 4 hate and aggro | whom the NPC swings at, in phases of 30 s | **pass in 5 of 6 phases**; in the phase where the second player's hate passes the first's the shares are 5.4 % (C++) against 12.0 % (Rust) (open); flee threshold and leash not measured (below) |
| 5 per kill | item rates, coin, respawn delay, experience, faction | **loot, coin and respawn delay pass; experience (-6 % on Rust) and faction differ** (open) |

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
   Tests: `an_npc_without_a_run_speed_is_rooted_for_good` (quest_snap_tests.rs). Several tests that had meant a mobile NPC
   but built one from a default NPC type (run speed 0) now say `runspeed: 1.25` or `perma_rooted = false`.
2. **The first swing after /autoattack came one attack delay late** (`Client::Handle_OP_AutoAttack` ->
   `Client::SetAttackTimer`, attack.cpp:6625; `Timer::SetAtTrigger`, timer.cpp:147). `SetAtTrigger` enables a timer
   without restarting its clock and the attack timers are made enabled with 2000 ms (mob.cpp:105), so the C++ player swings
   at once (0.05 s after the packet in the differential run, also a monk with a 3.5 s fist delay) and a toggle of
   /autoattack leaves the time of the last swing standing. The Rust port restarted the timer, so a fight began a delay
   late: a monk that auto attacked for 2 s never hit and never pulled an NPC (the NPC melee area showed no swing at a
   monk at all). New `Timer::set_trigger` (exactly `SetAtTrigger`) and a faithful `refresh_client_attack_timers`. Test:
   `the_first_swing_after_auto_attack_comes_at_once`.

Reviewed by the `parity-reviewer` agent (not the session that wrote them): no blocking finding in either; its notes became
the extra `IsRooted()` sites above, and the residual list below.

### Differences that were the harness, not the zone (fixed in `diff_cpp.rs`)

The Rust side of the scratch database is a copy of listed tables. Three tables the zone reads were missing, and the C++
zone read the real ones: `npc_scale_global_base` (the ATK, Accuracy and Avoidance a level gives an NPC whose row has 0: the
level 60 NPC hit differently), `level_exp_mods` (the experience of a kill by level, `Zone:LevelBasedEXPMods` is on in the PEQ
rule set) and the `npc_spells` tables (copied for these tests). They are in the copy list now, which also makes the other
`diff_cpp` scenarios' NPCs closer to the C++ ones. Also found by running it: a character name the name filter refuses
(three equal letters in a row), a spell id that is 0xFFFF in `OP_Damage` when there is none, and that the bot's own model
keeps a dead NPC's entry (deaths and respawns are read from `OP_Death` and `OP_ZoneEntry`).

### Open, not explained

- **Level 60 monk against the NPC** (area 2): the NPC's hit rate on the monk is 41.2 % on Rust against 47.2 % on C++, its
  mean damage 20.3 against 22.2 (the block, riposte and dodge rates are equal; the level 20 monk and both warriors are
  equal). So the Rust monk is harder to hit and takes less damage per hit. `Mob::GetClassRaceACBonus` (attack.cpp:768,
  the monk's table by level and the weight carried) and the monk's avoidance are the first places to look; the Rust function
  has the same table. Not traced.
- **Hate: the phase in which the second warrior's hate passes the first's** (area 4): both stacks switch the NPC to the
  second player 30 s into its fight (the C++ hate log shows 23 hate per warrior swing, `hate + 100` on the first), the C++
  NPC has switched 2 s earlier than the Rust one on average (5.4 % of the swings at the first player against 12.0 % in the 30 s
  after). All other phases are equal. Not traced.
- **NPC special attacks** (area 2): the NPC with enrage, rampage and flurry never used them on either stack in 240 s (no
  `OP_Damage` with the rampage flag, no message of the NPC special strings), so nothing about them is compared.
- **Fewer kills on the Rust stack in the same time** (area 5): 434 against 500 kills of 28 per bot in 240 s. The NPC's
  respawn is equal (3.52 s against 3.53 s from the death to the next spawn), so the time goes into the fight (the bot waits
  for the NPC's death with a swing every 0.4 s and a miss in some of them) or the loot round trip; not traced.
- **Experience per kill** (area 5): 222.5 k on C++ against 209.1 k on Rust (6 % less). A kill by a level 40 warrior of a level
  40 NPC is `40*40*75*35/10 = 420000`, times `Character:ExpMultiplier` 0.65 of the PEQ rule set, 1.05 for a warrior, the
  `level_exp_mods` row and the con scaling; the Rust zone has the same formula (`calculate_exp`), so a rounding or a
  modifier that differs is the suspect. Not traced.
- **Faction per kill** (area 5): the faction values of the character after 28 kills sum to -8.95 a kill on C++ and -5.52 on
  Rust, more than the -5 of the NPC's faction entry on both: the hit goes to every client on a dying NPC's hate list
  (`HateList::DoFactionHits`, hate_list.cpp:288) and the 18 NPCs stand 7 units from each other, so a neighbour's bot is on
  some lists, which C++ does more than Rust (the NPC reverse aggro scan of `Client::ClientToNpcAggroProcess`, client.cpp:12903,
  with `aggroradius` 0; with one bot only, the debug run, both are exactly -5 a kill). The difference is probably the
  aggro range of an NPC with `aggroradius` 0, which is also how a C++ NPC came to fight a monk that had not hit it yet.
  Not traced.

### Not done

- **Flee threshold**: the C++ zone of the harness has no map and `Mob::CalculateNewFearpoint` dereferences the null map
  (`zone->zonemap->FindCeiling`, fearpath.cpp:380; the same is in the AA scenarios' note), so a fleeing NPC takes the
  oracle down. The maps repository is not reachable from the session. A run needs a map file in both zones.
- **Leash and return home** (a mobile NPC chasing a player away from its spawn point) are not scripted.
- A tolerance of 6 points cannot see a bug of 2 points; a bigger run (`EQBOT_COMBAT_SECS`, `EQBOT_COMBAT_BOTS`) narrows it
  with the square root of the samples.
- The NPC's own attack timer (`NPC::SetAttackTimer`: haste and slow applied after the first fight, the off hand timer
  disabled on a lost target) and the off hand timer of a dual wielding client in its first 2 s are known differences of the
  Rust port that this run does not show (see the review notes in the zone commit).

## Cost

The five areas took, in one run on the 4-core machine of the session (both stacks, stack start and fights):
player_melee: 588 s
npc_melee: 545 s
npc_spell_casting: 565 s
hate_and_aggro: 416 s
what_a_kill_gives: 632 s
about 47 minutes in all, with 33 bots on the stack at once for the melee areas. That is too much for every push: the tests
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
| warrior20 | swings per second per bot | 3.03 | 2.84 | - | - | - | info |
| warrior20 | hit rate (damage > 0 of all swings) | 1341/2182 = 61.46 % | 1238/2042 = 60.63 % | z (2 proportions) | 0.580 | 6.2 points | pass |
| warrior20 | miss (damage 0) | 643/2182 = 29.47 % | 614/2042 = 30.07 % | z (2 proportions) | 0.670 | 5.8 points | pass |
| warrior20 | blocked by the NPC | 0/2182 = 0.00 % | 0/2042 = 0.00 % | z (2 proportions) | 1.000 | 1.3 points | pass |
| warrior20 | parried by the NPC | 83/2182 = 3.80 % | 86/2042 = 4.21 % | z (2 proportions) | 0.499 | 2.5 points | pass |
| warrior20 | riposted by the NPC | 39/2182 = 1.79 % | 35/2042 = 1.71 % | z (2 proportions) | 0.856 | 1.7 points | pass |
| warrior20 | dodged by the NPC | 76/2182 = 3.48 % | 69/2042 = 3.38 % | z (2 proportions) | 0.853 | 2.3 points | pass |
| warrior20 | damage of a hit: mean | n 1341 min 1 max 52 mean 13.36 | n 1238 min 1 max 51 mean 13.51 | Welch | 0.669 | 1.41 of the mean | pass |
| warrior20 | damage of a hit: histogram of 10 buckets over 1..52 | 351 230 229 228 279 11 0 2 3 8 | 317 181 253 215 256 5 3 3 1 4 | chi-square, 7 df | 0.191 | - | pass |
| warrior20 | critical hits (messages per hit) | 24/1341 = 1.79 % | 16/1238 = 1.29 % | z (2 proportions) | 0.307 | 2.0 points | pass |
| warrior20 | double attack (a tick of 2 or more swings per tick) | 457/1725 = 26.49 % | 397/1644 = 24.15 % | z (2 proportions) | 0.118 | 6.2 points | pass |
| warrior20 | triple attack (a tick of 3 or more swings per tick) | 0/1725 = 0.00 % | 1/1644 = 0.06 % | z (2 proportions) | 0.306 | 1.4 points | pass |
| warrior20 | swings per tick: 1 / 2 / 3 / 4+ | [1268, 457, 0, 0] | [1247, 396, 1, 0] | - | - | - | info |
| warrior20 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| warrior60 | swings per second per bot | 4.05 | 4.11 | - | - | - | info |
| warrior60 | hit rate (damage > 0 of all swings) | 1474/2917 = 50.53 % | 1436/2961 = 48.50 % | z (2 proportions) | 0.119 | 5.4 points | pass |
| warrior60 | miss (damage 0) | 835/2917 = 28.63 % | 895/2961 = 30.23 % | z (2 proportions) | 0.178 | 4.9 points | pass |
| warrior60 | blocked by the NPC | 0/2917 = 0.00 % | 0/2961 = 0.00 % | z (2 proportions) | 1.000 | 1.1 points | pass |
| warrior60 | parried by the NPC | 247/2917 = 8.47 % | 233/2961 = 7.87 % | z (2 proportions) | 0.402 | 3.0 points | pass |
| warrior60 | riposted by the NPC | 167/2917 = 5.73 % | 187/2961 = 6.32 % | z (2 proportions) | 0.341 | 2.6 points | pass |
| warrior60 | dodged by the NPC | 194/2917 = 6.65 % | 210/2961 = 7.09 % | z (2 proportions) | 0.504 | 2.7 points | pass |
| warrior60 | damage of a hit: mean | n 1474 min 12 max 87 mean 26.08 | n 1436 min 12 max 90 mean 26.44 | Welch | 0.449 | 1.95 of the mean | pass |
| warrior60 | damage of a hit: histogram of 10 buckets over 12..90 | 547 339 279 154 85 52 13 3 1 1 | 538 304 273 146 91 63 19 0 0 2 | chi-square, 6 df | 0.777 | - | pass |
| warrior60 | critical hits (messages per hit) | 17/1474 = 1.15 % | 23/1436 = 1.60 % | z (2 proportions) | 0.299 | 1.8 points | pass |
| warrior60 | double attack (a tick of 2 or more swings per tick) | 1018/1686 = 60.38 % | 1031/1698 = 60.72 % | z (2 proportions) | 0.840 | 6.9 points | pass |
| warrior60 | triple attack (a tick of 3 or more swings per tick) | 211/1686 = 12.51 % | 225/1698 = 13.25 % | z (2 proportions) | 0.523 | 4.8 points | pass |
| warrior60 | swings per tick: 1 / 2 / 3 / 4+ | [668, 807, 209, 2] | [667, 806, 219, 6] | - | - | - | info |
| warrior60 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| monk20 | swings per second per bot | 0.42 | 0.41 | - | - | - | info |
| monk20 | hit rate (damage > 0 of all swings) | 742/1196 = 62.04 % | 730/1183 = 61.71 % | z (2 proportions) | 0.867 | 8.2 points | pass |
| monk20 | miss (damage 0) | 343/1196 = 28.68 % | 349/1183 = 29.50 % | z (2 proportions) | 0.659 | 7.7 points | pass |
| monk20 | blocked by the NPC | 0/1196 = 0.00 % | 0/1183 = 0.00 % | z (2 proportions) | 1.000 | 1.7 points | pass |
| monk20 | parried by the NPC | 44/1196 = 3.68 % | 43/1183 = 3.63 % | z (2 proportions) | 0.954 | 3.2 points | pass |
| monk20 | riposted by the NPC | 22/1196 = 1.84 % | 26/1183 = 2.20 % | z (2 proportions) | 0.534 | 2.4 points | pass |
| monk20 | dodged by the NPC | 45/1196 = 3.76 % | 35/1183 = 2.96 % | z (2 proportions) | 0.277 | 3.1 points | pass |
| monk20 | damage of a hit: mean | n 742 min 1 max 10 mean 4.89 | n 730 min 1 max 10 mean 4.94 | Welch | 0.713 | 0.57 of the mean | pass |
| monk20 | damage of a hit: histogram of 10 buckets over 1..10 | 118 78 56 87 62 95 65 132 42 7 | 98 80 58 92 66 95 61 143 34 3 | chi-square, 9 df | 0.827 | - | pass |
| monk20 | critical hits (messages per hit) | 0/742 = 0.00 % | 0/730 = 0.00 % | z (2 proportions) | 1.000 | 2.1 points | pass |
| monk20 | double attack (a tick of 2 or more swings per tick) | 237/959 = 24.71 % | 221/958 = 23.07 % | z (2 proportions) | 0.399 | 8.0 points | pass |
| monk20 | triple attack (a tick of 3 or more swings per tick) | 0/959 = 0.00 % | 4/958 = 0.42 % | z (2 proportions) | 0.045 | 1.9 points | pass |
| monk20 | swings per tick: 1 / 2 / 3 / 4+ | [722, 237, 0, 0] | [737, 217, 4, 0] | - | - | - | info |
| monk20 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| monk60 | swings per second per bot | 0.61 | 0.63 | - | - | - | info |
| monk60 | hit rate (damage > 0 of all swings) | 1010/1756 = 57.52 % | 1029/1809 = 56.88 % | z (2 proportions) | 0.702 | 6.8 points | pass |
| monk60 | miss (damage 0) | 435/1756 = 24.77 % | 461/1809 = 25.48 % | z (2 proportions) | 0.624 | 6.0 points | pass |
| monk60 | blocked by the NPC | 0/1756 = 0.00 % | 0/1809 = 0.00 % | z (2 proportions) | 1.000 | 1.4 points | pass |
| monk60 | parried by the NPC | 126/1756 = 7.18 % | 121/1809 = 6.69 % | z (2 proportions) | 0.567 | 3.5 points | pass |
| monk60 | riposted by the NPC | 75/1756 = 4.27 % | 96/1809 = 5.31 % | z (2 proportions) | 0.148 | 3.0 points | pass |
| monk60 | dodged by the NPC | 110/1756 = 6.26 % | 102/1809 = 5.64 % | z (2 proportions) | 0.430 | 3.3 points | pass |
| monk60 | damage of a hit: mean | n 1010 min 12 max 29 mean 18.27 | n 1029 min 12 max 29 mean 18.36 | Welch | 0.663 | 0.86 of the mean | pass |
| monk60 | damage of a hit: histogram of 10 buckets over 12..29 | 186 143 138 61 182 109 36 72 41 42 | 198 139 132 73 177 100 38 75 52 45 | chi-square, 9 df | 0.944 | - | pass |
| monk60 | critical hits (messages per hit) | 0/1010 = 0.00 % | 0/1029 = 0.00 % | z (2 proportions) | 1.000 | 1.8 points | pass |
| monk60 | double attack (a tick of 2 or more swings per tick) | 609/1003 = 60.72 % | 619/1009 = 61.35 % | z (2 proportions) | 0.772 | 9.0 points | pass |
| monk60 | triple attack (a tick of 3 or more swings per tick) | 133/1003 = 13.26 % | 169/1009 = 16.75 % | z (2 proportions) | 0.028 | 6.6 points | pass |
| monk60 | swings per tick: 1 / 2 / 3 / 4+ | [394, 476, 122, 11] | [390, 450, 157, 12] | - | - | - | info |
| monk60 | swings with the rampage flag | 0 | 0 | - | - | - | info |

Wall clock: C++ 260 s, Rust 288 s (stack start, 240 s fights).

### Area 2: NPC melee against the player

The NPC (class warrior, damage 1-30, attack delay 0.4 s, AC 5 x level; the last config has delay 1 s and enrage, rampage and
flurry) is started by two seconds of the player's auto attack, which then stops. The player wears an item with 20000 HP so
that nothing dies.

| config | statistic | C++ | Rust | test | p | smallest difference seen 4 times in 5 | verdict |
|---|---|---|---|---|---|---|---|
| warrior20 | swings per second per bot | 2.01 | 2.03 | - | - | - | info |
| warrior20 | hit rate (damage > 0 of all swings) | 775/1450 = 53.45 % | 755/1459 = 51.75 % | z (2 proportions) | 0.358 | 7.7 points | pass |
| warrior20 | miss (damage 0) | 530/1450 = 36.55 % | 553/1459 = 37.90 % | z (2 proportions) | 0.451 | 7.4 points | pass |
| warrior20 | blocked by the player | 0/1450 = 0.00 % | 0/1459 = 0.00 % | z (2 proportions) | 1.000 | 1.5 points | pass |
| warrior20 | parried by the player | 55/1450 = 3.79 % | 68/1459 = 4.66 % | z (2 proportions) | 0.245 | 3.1 points | pass |
| warrior20 | riposted by the player | 29/1450 = 2.00 % | 30/1459 = 2.06 % | z (2 proportions) | 0.914 | 2.2 points | pass |
| warrior20 | dodged by the player | 61/1450 = 4.21 % | 53/1459 = 3.63 % | z (2 proportions) | 0.425 | 3.0 points | pass |
| warrior20 | damage of a hit: mean | n 775 min 2 max 28 mean 23.41 | n 755 min 1 max 28 mean 23.10 | Welch | 0.353 | 1.38 of the mean | pass |
| warrior20 | damage of a hit: histogram of 10 buckets over 1..28 | 3 10 22 35 38 50 47 65 47 458 | 1 9 23 26 54 67 47 61 37 430 | chi-square, 8 df | 0.348 | - | pass |
| warrior20 | double attack (a tick of 2 or more swings per tick) | 271/1172 = 23.12 % | 265/1184 = 22.38 % | z (2 proportions) | 0.668 | 7.1 points | pass |
| warrior20 | triple attack (a tick of 3 or more swings per tick) | 7/1172 = 0.60 % | 10/1184 = 0.84 % | z (2 proportions) | 0.478 | 1.7 points | pass |
| warrior20 | swings per tick: 1 / 2 / 3 / 4+ | [901, 264, 7, 0] | [919, 255, 10, 0] | - | - | - | info |
| warrior20 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| warrior60 | swings per second per bot | 1.37 | 1.33 | - | - | - | info |
| warrior60 | hit rate (damage > 0 of all swings) | 498/983 = 50.66 % | 445/961 = 46.31 % | z (2 proportions) | 0.055 | 9.4 points | pass |
| warrior60 | miss (damage 0) | 292/983 = 29.70 % | 319/961 = 33.19 % | z (2 proportions) | 0.098 | 8.7 points | pass |
| warrior60 | blocked by the player | 0/983 = 0.00 % | 0/961 = 0.00 % | z (2 proportions) | 1.000 | 1.9 points | pass |
| warrior60 | parried by the player | 54/983 = 5.49 % | 66/961 = 6.87 % | z (2 proportions) | 0.208 | 4.5 points | pass |
| warrior60 | riposted by the player | 71/983 = 7.22 % | 60/961 = 6.24 % | z (2 proportions) | 0.389 | 4.7 points | pass |
| warrior60 | dodged by the player | 68/983 = 6.92 % | 71/961 = 7.39 % | z (2 proportions) | 0.687 | 4.8 points | pass |
| warrior60 | damage of a hit: mean | n 498 min 4 max 60 mean 23.74 | n 445 min 2 max 60 mean 23.24 | Welch | 0.333 | 2.16 of the mean | pass |
| warrior60 | damage of a hit: histogram of 10 buckets over 2..60 | 15 41 74 72 289 2 1 1 0 3 | 13 45 88 57 230 2 0 2 0 8 | chi-square, 5 df | 0.138 | - | pass |
| warrior60 | double attack (a tick of 2 or more swings per tick) | 384/586 = 65.53 % | 357/592 = 60.30 % | z (2 proportions) | 0.063 | 11.6 points | pass |
| warrior60 | triple attack (a tick of 3 or more swings per tick) | 12/586 = 2.05 % | 12/592 = 2.03 % | z (2 proportions) | 0.980 | 3.4 points | pass |
| warrior60 | swings per tick: 1 / 2 / 3 / 4+ | [202, 372, 11, 1] | [235, 345, 12, 0] | - | - | - | info |
| warrior60 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| monk20 | swings per second per bot | 2.76 | 2.77 | - | - | - | info |
| monk20 | hit rate (damage > 0 of all swings) | 4165/7963 = 52.30 % | 4136/7969 = 51.90 % | z (2 proportions) | 0.610 | 3.3 points | pass |
| monk20 | miss (damage 0) | 2865/7963 = 35.98 % | 2877/7969 = 36.10 % | z (2 proportions) | 0.871 | 3.1 points | pass |
| monk20 | blocked by the player | 464/7963 = 5.83 % | 471/7969 = 5.91 % | z (2 proportions) | 0.823 | 1.5 points | pass |
| monk20 | parried by the player | 0/7963 = 0.00 % | 0/7969 = 0.00 % | z (2 proportions) | 1.000 | 0.7 points | pass |
| monk20 | riposted by the player | 167/7963 = 2.10 % | 172/7969 = 2.16 % | z (2 proportions) | 0.789 | 0.9 points | pass |
| monk20 | dodged by the player | 302/7963 = 3.79 % | 313/7969 = 3.93 % | z (2 proportions) | 0.658 | 1.3 points | pass |
| monk20 | damage of a hit: mean | n 4165 min 1 max 29 mean 20.90 | n 4136 min 1 max 29 mean 21.32 | Welch | 0.028 | 0.80 of the mean | pass |
| monk20 | damage of a hit: histogram of 10 buckets over 1..29 | 195 156 213 250 281 341 323 354 308 1744 | 174 139 206 248 281 305 300 348 299 1836 | chi-square, 9 df | 0.575 | - | pass |
| monk20 | double attack (a tick of 2 or more swings per tick) | 1474/6449 = 22.86 % | 1418/6512 = 21.78 % | z (2 proportions) | 0.139 | 3.0 points | pass |
| monk20 | triple attack (a tick of 3 or more swings per tick) | 40/6449 = 0.62 % | 38/6512 = 0.58 % | z (2 proportions) | 0.787 | 0.7 points | pass |
| monk20 | swings per tick: 1 / 2 / 3 / 4+ | [4975, 1434, 40, 0] | [5094, 1380, 37, 1] | - | - | - | info |
| monk20 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| monk60 | swings per second per bot | 2.91 | 2.93 | - | - | - | info |
| monk60 | hit rate (damage > 0 of all swings) | 3953/8375 = 47.20 % | 3471/8432 = 41.16 % | z (2 proportions) | 0.000 | 3.2 points | **DIFFERS** |
| monk60 | miss (damage 0) | 2235/8375 = 26.69 % | 2793/8432 = 33.12 % | z (2 proportions) | 0.000 | 2.9 points | **DIFFERS** |
| monk60 | blocked by the player | 1098/8375 = 13.11 % | 1116/8432 = 13.24 % | z (2 proportions) | 0.811 | 2.2 points | pass |
| monk60 | parried by the player | 0/8375 = 0.00 % | 0/8432 = 0.00 % | z (2 proportions) | 1.000 | 0.6 points | pass |
| monk60 | riposted by the player | 491/8375 = 5.86 % | 466/8432 = 5.53 % | z (2 proportions) | 0.347 | 1.5 points | pass |
| monk60 | dodged by the player | 598/8375 = 7.14 % | 586/8432 = 6.95 % | z (2 proportions) | 0.629 | 1.6 points | pass |
| monk60 | damage of a hit: mean | n 3953 min 1 max 63 mean 22.20 | n 3471 min 1 max 63 mean 20.34 | Welch | 0.000 | 0.98 of the mean | **DIFFERS** |
| monk60 | damage of a hit: histogram of 10 buckets over 1..63 | 367 448 570 590 1905 4 8 7 3 51 | 497 443 542 509 1422 9 6 4 3 36 | chi-square, 8 df | 0.000 | - | **DIFFERS** |
| monk60 | double attack (a tick of 2 or more swings per tick) | 2982/5279 = 56.49 % | 3020/5328 = 56.68 % | z (2 proportions) | 0.840 | 4.0 points | pass |
| monk60 | triple attack (a tick of 3 or more swings per tick) | 111/5279 = 2.10 % | 82/5328 = 1.54 % | z (2 proportions) | 0.030 | 1.1 points | pass |
| monk60 | swings per tick: 1 / 2 / 3 / 4+ | [2297, 2871, 108, 3] | [2308, 2938, 80, 2] | - | - | - | info |
| monk60 | swings with the rampage flag | 0 | 0 | - | - | - | info |
| warrior60special | swings per second per bot | 3.64 | 3.73 | - | - | - | info |
| warrior60special | hit rate (damage > 0 of all swings) | 1108/2622 = 42.26 % | 1062/2686 = 39.54 % | z (2 proportions) | 0.044 | 5.6 points | pass |
| warrior60special | miss (damage 0) | 989/2622 = 37.72 % | 1054/2686 = 39.24 % | z (2 proportions) | 0.255 | 5.5 points | pass |
| warrior60special | blocked by the player | 0/2622 = 0.00 % | 0/2686 = 0.00 % | z (2 proportions) | 1.000 | 1.1 points | pass |
| warrior60special | parried by the player | 203/2622 = 7.74 % | 223/2686 = 8.30 % | z (2 proportions) | 0.453 | 3.1 points | pass |
| warrior60special | riposted by the player | 153/2622 = 5.84 % | 153/2686 = 5.70 % | z (2 proportions) | 0.828 | 2.6 points | pass |
| warrior60special | dodged by the player | 169/2622 = 6.45 % | 194/2686 = 7.22 % | z (2 proportions) | 0.262 | 2.9 points | pass |
| warrior60special | damage of a hit: mean | n 1108 min 1 max 60 mean 24.10 | n 1062 min 1 max 60 mean 23.29 | Welch | 0.030 | 1.55 of the mean | pass |
| warrior60special | damage of a hit: histogram of 10 buckets over 1..60 | 31 80 156 141 671 0 3 1 2 23 | 32 87 186 119 616 1 1 1 1 18 | chi-square, 6 df | 0.304 | - | pass |
| warrior60special | double attack (a tick of 2 or more swings per tick) | 839/1759 = 47.70 % | 883/1776 = 49.72 % | z (2 proportions) | 0.229 | 6.9 points | pass |
| warrior60special | triple attack (a tick of 3 or more swings per tick) | 24/1759 = 1.36 % | 26/1776 = 1.46 % | z (2 proportions) | 0.802 | 1.6 points | pass |
| warrior60special | swings per tick: 1 / 2 / 3 / 4+ | [920, 815, 24, 0] | [893, 857, 25, 1] | - | - | - | info |
| warrior60special | swings with the rampage flag | 0 | 0 | - | - | - | info |
| warrior60special | message 'enrage start' (1042) per NPC round | 0/1759 = 0.00 % | 0/1776 = 0.00 % | z (2 proportions) | 1.000 | 1.4 points | pass |
| warrior60special | message 'enrage end' (1043) per NPC round | 0/1759 = 0.00 % | 0/1776 = 0.00 % | z (2 proportions) | 1.000 | 1.4 points | pass |
| warrior60special | message 'rampage' (1044) per NPC round | 0/1759 = 0.00 % | 0/1776 = 0.00 % | z (2 proportions) | 1.000 | 1.4 points | pass |
| warrior60special | message 'flurry' (1045) per NPC round | 0/1759 = 0.00 % | 0/1776 = 0.00 % | z (2 proportions) | 1.000 | 1.4 points | pass |

Wall clock: C++ 261 s, Rust 264 s (stack start, 240 s fights).

### Area 3: NPC spell casting

A level 60 wizard NPC with a list of three nukes (1639 magic, 1637 fire, 464 cold), 10 million mana, against a level 60
warrior with 20000 extra HP; the list's timers are 0.5-1 s.

| config | statistic | C++ | Rust | test | p | smallest difference seen 4 times in 5 | verdict |
|---|---|---|---|---|---|---|---|
| caster60 | nuke casts (OP_BeginCast of the NPC) | 217 in 2160 s = 0.100 per s | 288 in 2160 s = 0.133 per s | z (2 Poisson rates) | 0.002 | - | pass |
| caster60 | which spell: casts of 1639 / 1637 / 464 | [136, 62, 19] | [178, 84, 26] | chi-square, 2 df | 0.980 | - | pass |
| caster60 | spell 1639 landed (damage packets per cast) | 126/136 = 92.65 % | 159/178 = 89.33 % | z (2 proportions) | - | - | not judged (too few) |
| caster60 | spell 1637 landed (damage packets per cast) | 60/62 = 96.77 % | 81/84 = 96.43 % | z (2 proportions) | - | - | not judged (too few) |
| caster60 | spell 464 landed (damage packets per cast) | 18/19 = 94.74 % | 26/26 = 100.00 % | z (2 proportions) | - | - | not judged (too few) |
| caster60 | any nuke landed | 204/217 = 94.01 % | 266/288 = 92.36 % | z (2 proportions) | 0.470 | 9.4 points | pass |
| caster60 | damage of a landed nuke: mean | n 204 min 55 max 688 mean 583.97 | n 266 min 50 max 688 mean 575.11 | Welch | 0.569 | 64.35 of the mean | pass |
| caster60 | damage of a landed nuke: histogram of 10 buckets over 50..688 | 2 6 6 1 21 2 3 2 58 103 | 7 8 4 4 26 4 4 4 81 124 | chi-square, 5 df | 0.766 | - | pass |

Wall clock: C++ 256 s, Rust 287 s (stack start, 240 s fights).

### Area 4: hate and aggro

Two level 60 warriors on one mobile level 60 NPC; the first swings for 30 s, the second from then on. Six phases of 30 s,
the share of the NPC's swings that go to the first player.

| config | statistic | C++ | Rust | test | p | smallest difference seen 4 times in 5 | verdict |
|---|---|---|---|---|---|---|---|
| pair | phase A alone (0-30 s): NPC swings at A | 1176/1176 = 100.00 % | 1155/1155 = 100.00 % | z (2 proportions) | 1.000 | 1.7 points | pass |
| pair | phase B starts (30-60 s): NPC swings at A | 1064/1162 = 91.57 % | 1080/1165 = 92.70 % | z (2 proportions) | 0.308 | 4.6 points | pass |
| pair | phase B passes A (60-90 s): NPC swings at A | 62/1155 = 5.37 % | 135/1129 = 11.96 % | z (2 proportions) | 0.000 | 4.9 points | **DIFFERS** |
| pair | phase B (90-120 s): NPC swings at A | 0/1160 = 0.00 % | 0/1162 = 0.00 % | z (2 proportions) | 1.000 | 1.7 points | pass |
| pair | phase B (120-150 s): NPC swings at A | 0/1144 = 0.00 % | 0/1136 = 0.00 % | z (2 proportions) | 1.000 | 1.7 points | pass |
| pair | phase B (150-180 s): NPC swings at A | 0/1166 = 0.00 % | 0/1172 = 0.00 % | z (2 proportions) | 1.000 | 1.7 points | pass |

Wall clock: C++ 197 s, Rust 200 s (stack start, 240 s fights).

### Area 5: what a kill gives

A level 40 warrior with the experience of level 40 kills a level 40 NPC of 5 HP, 28 times, looking into the corpse each time
(coin 100-2000 copper around 500; items at 100, 50, 25 and 10 %; a faction hit of -5; the NPC respawns after 3 s).

| config | statistic | C++ | Rust | test | p | smallest difference seen 4 times in 5 | verdict |
|---|---|---|---|---|---|---|---|
| warrior40 | kills (corpses looked into) | 500 | 434 | - | - | - | info |
| warrior40 | kills (OP_Death with the player as the killer) | 500 | 434 | - | - | - | info |
| warrior40 | TestLootAlpha held (100 % in the table) | 500/500 = 100.00 % | 434/434 = 100.00 % | z (2 proportions) | 1.000 | 2.7 points | pass |
| warrior40 | TestLootBeta held (50 % in the table) | 244/500 = 48.80 % | 199/434 = 45.85 % | z (2 proportions) | 0.368 | 13.5 points | pass |
| warrior40 | TestLootGamma held (25 % in the table) | 135/500 = 27.00 % | 116/434 = 26.73 % | z (2 proportions) | 0.926 | 12.0 points | pass |
| warrior40 | TestLootDelta held (10 % in the table) | 52/500 = 10.40 % | 48/434 = 11.06 % | z (2 proportions) | 0.745 | 8.4 points | pass |
| warrior40 | seconds from a kill to the NPC's next spawn: mean | n 500 min 3.087430196 max 3.851556979 mean 3.52 | n 434 min 3.119047001 max 4.032245691 mean 3.53 | Welch | 0.499 | 0.05 of the mean | pass |
| warrior40 | seconds from a kill to the NPC's next spawn: histogram of 10 buckets over 3.087430196..4.032245691 | 56 46 4 5 53 266 47 22 1 0 | 42 48 1 3 43 255 21 17 0 4 | chi-square, 6 df | 0.099 | - | pass |
| warrior40 | coin per corpse, copper: mean | n 500 min 101 max 1996 mean 502.20 | n 434 min 102 max 1976 mean 461.52 | Welch | 0.154 | 117.91 of the mean | pass |
| warrior40 | coin per corpse, copper: histogram of 10 buckets over 101..1996 | 197 175 25 23 13 16 13 10 14 14 | 184 159 23 11 6 9 12 13 7 10 | chi-square, 9 df | 0.448 | - | pass |
| warrior40 | experience per kill (character_data.exp after camping) | 222536.004 | 209146.159 | equal within 2.0 % | 0.000 | - | **DIFFERS** |
| warrior40 | faction change per kill (all faction values summed) | -8.950 | -5.518 | equal within 2.0 % | 0.000 | - | **DIFFERS** |

Wall clock: C++ 298 s, Rust 316 s (stack start, 240 s fights).
