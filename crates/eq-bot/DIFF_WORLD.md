# DIFF_WORLD: the zone's world state and the non-combat skills, C++ against Rust

`tests/diff_world/` (in the `diff_cpp` test binary) runs scripted bot sessions on the vanilla C++ zone (upstream 1d9cb5c,
Lua on, Perl off, no map files) and then on the Rust zone, on the same scratch copy of the PEQ database, and compares
what the bots see. Spawn and skill dice are random, so nothing is compared packet by packet where a roll decides: rates are
counted over many attempts and compared between the stacks (two-proportion test, p < 0.001) and, where the C++ formula is
known, with it (a z-score over the attempts, using the skill the roll had).

## How to run

```
EQBOT_WORLD=1 cargo test -p eq-bot --test diff_cpp diff_world_ -- --nocapture --test-threads 1
```

with the variables of the other `diff_cpp` scenarios (`EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN`, `EQBOT_CPP_SRC`). Without
`EQBOT_WORLD=1` the tests return at once. One test at a time (`--test-threads 1`): timers matter. Knobs:

| variable | what | default |
|---|---|---|
| `EQBOT_WORLD_BOTS` | bots per (skill, skill value) group | 2 |
| `EQBOT_WORLD_SECS` | seconds of attempts / observation (skills, grids, conditions, respawn) | by test |
| `EQBOT_WORLD_SKILLS` | only the skills whose name starts with one of these, e.g. `hide,sneak` | all |
| `EQBOT_WORLD_BOOTS` | boots per zone of the spawn test | 6 |
| `EQBOT_WORLD_ZONES` | the zones of the spawn test | `qeynos,commons,crushbone,southkarana` |
| `EQBOT_WORLD_KILLS` | percent of the kills the respawn test wants | 100 |
| `EQBOT_WORLD_WEATHER_SECS` | how long the weather test watches | 330 |
| `EQBOT_WORLD_ATTEMPTS` | feign deaths of the audience test | 25 |
| `EQBOT_WORLD_CPP_LOG` | copy the C++ zone and world logs here | off |

`mod.rs` has the driver (`play`): one scratch database, both stacks one after the other, a zone process that stays up for
the next zone (`Zone:KillProcessOnDynamicShutdown` false), a zone that goes two seconds after its last player
(`zone.shutdowndelay` and `Zone:AutoShutdownDelay` set to 2000, `Zone:ClientLinkdeadMS` 2000: the PEQ zone rows say an hour),
and `enter`, which logs a bot in, makes its character, seeds its rows (`character_data`, `character_skills`, `inventory`,
`timers`) and enters the world. A test's arena is the start zone with its own NPC rows and no other spawn point
(`arena_head`, `npc_rows`).

Harness facts worth knowing:

- The C++ zone crashes in `Mob::CalculateNewFearpoint` when a fleeing NPC finds no map (`zonemap` is null). No maps are
  installed here, so `Combat:FleeHPRatio` is 0 for both stacks.
- A character's timers (`timers` table) are loaded at zone-in: between logins they are deleted, which is how a skill
  with a 49 s or 360 s reuse timer is tried over and over.
- The Rust zone copy of the scratch database needs `timers`, `forage`, `fishing` and `zone_state_spawns`: `start_rust`
  copies them for the kind `world`.
- C++ saves the state of a zone when it shuts down (`Zone:StateSavingOnShutdown`, `zone_state_spawns`) and brings the same
  NPCs back at the next boot. The spawn test clears the table before each boot so every boot rolls the spawn groups again.

## Tests

| test | what it plays |
|---|---|
| `diff_world_spawns_at_boot` | a city (qeynos), an outdoor zone (commons), a dungeon (crushbone) and a zone with spawn conditions (southkarana): a bot enters each zone six times after a fresh boot; the NPCs it sees are compared |
| `diff_world_respawn_timers` | a GM bot `#kill`s five NPCs of its own spawn points (respawn 14 s, 20 s, 8 s with variance 6, 10 s with variance 16, 0 s) as they come back and times each respawn |
| `diff_world_respawn_across_a_zone_restart` | the NPC with a 20 s timer is killed, the bot camps, the zone shuts down and boots again: is it there at zone-in, and when does it come back |
| `diff_world_day_and_night_spawn_conditions` | southkarana with the clock set to 20:50 and its day/night events pulled to 21:00 and 21:06: which NPCs leave and arrive and when |
| `diff_world_grids_and_wander_types` | six roamers on grids of five waypoints (circular, patrol, random 10, random, centre point, circular with a random pause); the waypoints they stop at, in order, and how long they stand there |
| `diff_world_zone_time_and_weather` | `eqtime` set to 17:30, rain forced on the zone row: `OP_TimeOfDay` at zone-in, the two `OP_Weather` packets of zone-in, the rain that starts after the 60 s weather timer and ends three minutes later |
| `diff_world_non_combat_skills` | hide, sneak, begging, pick pockets (NPC levels 10, 40, 66), feign death, mend, forage, fishing, bind wound, sense heading, alcohol tolerance and tracking, each at a quarter and three quarters of the skill cap at level 60, with the real client opcodes; bots of the class that has the skill |
| `diff_world_who_hears_a_failed_feign_death` | a poor monk fails over and over; six listeners stand at 100 to 400 units (in the plane and above) |

## Skills: what each attempt is checked against

Every attempt is classified from the zone's answer (string id of the message, response packet, item packet) and carries the
probability the C++ formula gives for the skill at the roll (`skills.rs`). The skill-up chance is
`CheckIncreaseSkill`: `((25 - 2 + modi) * 0.99^skill + 2) / 99`, with `modi` 5 for hide, sneak, feign death, bind wound,
forage, fishing and pick pockets, -10 for begging, 10 for mend, 15 for tracking, 25 for alcohol, 0 for sense heading
(`Skills:TrainSenseHeading` on). The zone sends no text for a skill-up, only `OP_SkillUpdate`; the "You have become better
at X!" line is the client's, so the bytes of that packet are compared.

| skill | classified from | formula the rows are checked against |
|---|---|---|
| hide | rogue message 346/345 (the bot steps first: a step clears `hidden`, or a failed try after a good one still says "hidden") | `(skill/250 + .25)`, skill read before the skill-up |
| sneak | rogue message 347/348 (every second use stops it) | `(skill/300 + .25)`, skill read after the skill-up |
| feign death | message 1456 ("has fallen to the ground") naming the bot | `min(160, min(s,100) + (s>100 ? (s-100)/2 : 0))/160` |
| mend | messages 349/350 (worked), 351/352 | `min(skill,200)/200` |
| forage | messages 150-154 / 155, the item on the cursor | `min(skill,200)/200`; the item is one of the eight common foods or a zone row |
| fishing | messages 170/421 (caught) / 168, 171, 172, the item on the cursor, 169 (pole broke) | catch `min(fs,176)/176`, `fs = skill` or `100 + (skill-100)/2` above 100 |
| begging | `OP_Begging` result 3/4 and amount | enumerates the C++ roll: one `Int(0,100)` against `Int(0,15)` (aggro) and `(skill/700 + .15) * 100` |
| pick pockets | `OP_PickPocket` type 1-4 and coin | `0.95 * min(100, skill*100/(5*level+5))/100`; 0 for an NPC more than 5 levels above the thief |
| bind wound | `OP_Bind_Wound` type 1, the hit points the next `OP_HPUpdate` shows | heals `skill/4` (skill read after the skill-up) |
| sense heading | skill-up only | the skill-up chance |
| tracking | the `OP_Track` list (NPCs: name, level) | the two lists are equal |
| alcohol tolerance | `OP_DeleteItem` of a bottle; `character_data.intoxication` read after the bot camps | `inc = (270 - tolerance) * 0.111111108 + 10` |

Not covered: swimming (the skill-up needs a water map, there are none), the item route of pick pockets (one steal per item).

## Results (2026-12-14, 4 cores, the C++ at 1d9cb5c, the Rust debug build; every test above passes)

| test | compared | SAME / DIFF |
|---|---|---|
| `spawns_at_boot` | 4 zones x 6 boots x 2 stacks: NPCs per boot (qeynos 174.3 / 174.5, commons 142 / 142, crushbone 105 / 105, southkarana 212 / 212), every NPC name's count, no NPC outside the candidates of the spawn points near it, and for the 1,200 multi-candidate spawn-point boots the share where the likeliest candidate stood (p 0.4 to 0.98) | 4 / 0 zones |
| `zone_state_is_restored_at_boot` | a zone booted again without clearing `zone_state_spawns`: neither stack saved a row at shutdown (0 rows) and both bring back about the same NPCs as a fresh roll (5 / 6 names differ in qeynos, 56 / 42 in southkarana) | 2 / 0 |
| `respawn_timers` | five spawn points, 5 to 36 kills each: fixed 14 s (14.76 / 14.88 s mean), 20 s (20.17 / 20.65), 0 s = 100 s (100.4 / 101.0), variance 6 around 8 s (8.54 / 8.93), variance 16 around 10 s (9.0 / 11.7 in this run, 11.2 / 9.1 in another: a tie within 2 sigma); every gap inside `respawn +- variance/2` plus the one second tick; the `respawn_times` rows hold the same ids and a duration inside the range | 5 / 0 |
| `respawn_across_a_zone_restart` | kill, camp, zone down and up: not there at zone-in on either, back 19.7 s (C++) / 18.9 s (Rust) after the kill with a 20 s timer; the row is (start, 20) on both | 1 / 0 |
| `day_and_night_spawn_conditions` | clock 20:50, events at 21:00 and 21:06: the day NPC leaves, the night one arrives, the five druids arrive together (the same five names), at 24 / 20 s and 43 / 39 s after zone-in (the Rust zone started its clock a few seconds earlier) | 3 / 0 changes |
| `grids_and_wander_types` | circular and patrol: identical visit order (35 visits each) and 3.31 / 3.30 s at each waypoint; random, centre point: where it goes next (chi-square p 0.5 and 0.6) and 1.4 / 1.3 s at a waypoint; random pause 10: 7.8 / 8.5 s; random 10 (type 1): the NPC never walks on either stack | 6 / 0 |
| `zone_time_and_weather` | `OP_TimeOfDay` at zone-in (3 / 4 EQ minutes after the table's time for 2.5 s of real time more or less), the two `OP_Weather` packets of zone-in identical, rain at 59 s, rain stops at 239 s; the intensity byte is a roll (3 / 10) | 4 / 0 packets |
| `who_hears_a_failed_feign_death` | six listeners at 100, 195, 205, 400 units and 150 / 190 above: those inside 200 (3D) hear every failure, the others none | 6 / 0 listeners |
| `non_combat_skills` | 28 groups (skill x skill value), 40 to 560 attempts each per stack | 28 / 0 groups |

The skills table of the last run (attempts per stack, success C++ / Rust, skill-ups C++ / Rust; the p between the stacks was
at least 0.027 in every row, and every row is inside 2.7 sigma of the C++ formula on both stacks):

| skill (skill value) | attempts | success | skill-ups |
|---|---|---|---|
| hide (50 / 150) | 75 / 75 | 29 / 41, 60 / 62 | 14 / 17, 9 / 5 |
| sneak (50 / 150) | 60 / 48 | 29 / 25, 41 / 39 | 9 / 15, 3 / 6 |
| begging (75 / 225) | 69 | 11 / 13, 34 / 28 | 6 / 5, 1 / 2 |
| pick pockets, level 10 NPC (130 / 191) | 69 | 65 / 67, 62 / 65 | 5 / 8, 5 / 6 |
| pick pockets, level 40 NPC | 60 | 37 / 33, 53 / 56 | 8 / 7, 2 / 1 |
| pick pockets, level 66 NPC (too high a level) | 69 | 0 / 0 | 10 / 5, 5 / 6 |
| feign death (50 / 150) | 72 | 22 / 20, 62 / 55 | 19 / 13, 7 / 6 |
| mend (50 / 150) | 90 | 17 / 25, 73 / 67 | 20 / 17, 13 / 8 |
| forage (50 / 150) | 90 | 25 / 25, 68 / 66 | 23 / 11, 9 / 11 |
| fishing (50 / 150) | 40 | 9 / 13, 24 / 29 | 6 / 6, 4 / 2 |
| bind wound (81 / 243) | 42 | healed `skill/4` hit points on both | 5 / 9, 3 / 2 |
| alcohol tolerance (81 / 243) | 100 | intoxication equal to the formula | 27 / 20, 17 / 6 |
| sense heading (50 / 150) | 570 | skill-ups only | 74 / 93, 44 / 42 |
| tracking (50 / 150) | 215 | the list of 24 NPCs, the same ones | 51 / 46, 18 / 22 |

Also equal on both stacks: the second use of a skill at once is refused in every case ("Ability recovery time not yet met."
for hide, sneak, feign death, mend, forage, begging and pick pockets), the bytes of `OP_SkillUpdate` (`01 50 88 36` after
the value), the items a forage or a fishing cast produced (the eight common foods, the zone's own `forage` and `fishing` rows
weighted by their chance and held back by their level, the five fishing junk items; chi-square p 0.04 to 0.8), the coin of
a pick pocket and a beggar's silver, and the message ids of every outcome.

## Divergences found

### Fixed (each with a unit test in `crates/zone`)

1. **A step did not break hide.** `Client::Handle_OP_ClientUpdate` (client_packet.cpp:4988-5002): when x or y changes and the
   client is not sneaking, `hidden` and `improved_hidden` are cleared and the others get `OP_SpawnAppearance` AT_Invis 0
   unless the client is invisible besides. The Rust zone never cleared them on a step, so a rogue who hid once stayed hidden
   while walking and every later failed `/hide` still said "You have hidden yourself from view" (the hide scenario read
   94 % success on Rust against the formula's 50 %). Fix in `client_process.rs::handle_client_update`; test
   `a_step_breaks_hide_unless_sneaking`.
2. **A step did not end trader mode or start the /rewind lockout** (the same C++ block, 4980 and 5003, found by the
   review of the fix above): `trader_end_trader_now` and `tracking.rewind_timer.start_change(30000, true)` on a step. Test
   `a_step_ends_trader_mode_and_starts_the_rewind_lockout`.
3. **An offended NPC fought a beggar to the end.** `Handle_OP_Begging`'s `GetTarget()->Attack(this)` (client_packet.cpp,
   `NPC::Attack`, attack.cpp:2200-2400) is one swing; the beggar does not go on the NPC's hate list. The Rust zone put the
   beggar on it, so the NPC kept fighting the beggar. Fix in
   `player_skills.rs::handle_begging` (one `melee_swing`); test `an_offended_npc_swings_once_and_does_not_hate_the_beggar`.
   The NPC's `SetTarget(beggar)` is left out (a Rust NPC with a target pursues it, a C++ one needs a hate list).

### Left open

- **A buyer's mode does not end on a step** (client_packet.cpp:4984 `ToggleBuyerMode(false)`): the Rust buyer toggle is
  `async` and `handle_client_update` is not; making it async touches twenty call sites and tests of other workers. Not
  compared by the differential run.
- The swim and dismount block of `handle_client_update` runs before the position broadcast in Rust and after it in C++ (a
  swimming rider sees the horse and buff-fade packets before the position update). Not observable by the scenarios here.
- Not compared: swimming skill-ups (the C++ needs a water map and the test servers have none), the item route of pick pockets
  (one steal per item: the scenarios give the NPCs coin only), spawn point `despawn` types 1 to 4, `OneWayRepop` /
  `OneWayDepop` grids, `Zone:StateSavingOnShutdown` (neither stack saves a row at shutdown in this harness, 0 rows: the rule
  is probably off in the PEQ rule set, not looked at), the C++ `initgrids_timer` 10 s delay is seen on both stacks (first
  move 16 s after zone-in on both).

## Harness findings (not divergences)

- A loot table without a loot drop is not loaded by the C++ zone (`Zone::LoadLootTables` returns before it keeps the cash):
  an NPC with only coin has none. The Rust zone does the same.
- `eqtime` has no key: both worlds read its first row (`LIMIT 1`), so the scenario deletes the table's rows before it writes
  its own.
- A scenario that writes tables the zone also writes (`spawn_events`, `spawn_condition_values`) must reset them before
  each stack: the C++ run moved the events on and the Rust run started from the result (looked like Rust ignoring the events).
- The Rust copy of the scratch database needs the NPC type, spell, pet and NPC spell tables for the pets NPCs summon when
  idle (the casters of southkarana); without them Rust looked as if it never summoned.
- With a few dozen bots the debug-build Rust zone sometimes answers late: three attempts in a row without any answer
  make the bot log in again, and a group with a fifth of its attempts silent on one stack only is a finding.

## Skills outside combat, read against the C++ (2026-12-22)

Fixed, each with a unit test in `crates/zone`: an untrained Hide / Sneak did something; item skill modifiers
(`GetSkill`) did not count for pick lock, hide, sneak, traps, tracking, bind wound, meditate, begging or alcohol
tolerance; a GM under `#hideme` was tracked.

Left open (read, not run):

- With `Skills:TrainSenseHeading` false (the default) the C++ still raises `EVENT_USE_SKILL` for sense heading
  (client_packet.cpp:13799); Rust raises nothing.
- The C++ keeps the hide, sneak and fishing reuse timers in `p_timers` (saved with the character); Rust holds them
  in memory, so a zone change probably resets them (at most some seconds).
