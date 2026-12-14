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

## Results

(filled in by the runs, below)
