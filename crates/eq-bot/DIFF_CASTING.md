# DIFF_CASTING: casting mechanics and focus effects, C++ against Rust

`tests/diff_casting/` (in the `diff_cpp` test binary) compares what the vanilla C++ zone (upstream 1d9cb5c) and the Rust
zone do when a character memorizes, scribes, casts, clicks an item, sings or wears a focus. A scenario is a script of
named **windows** run by the same bot on the C++ stack and on the Rust stack (the method of `DIFF_DEATH.md`): a window
is the zone packets the bot received while one thing happened, plus the database rows it left (`notes`), and
`WINRESULT` lines say SAME or DIFF per window. The three statistical scenarios count rolls over many casts instead
(`DIFF_COMBAT.md` method: two-proportion z-test, p < 0.001).

## How to run

```
EQBOT_CASTING=1 cargo test -p eq-bot --test diff_cpp diff_casting_ -- --nocapture --test-threads 1
```

with the variables of the other `diff_cpp` scenarios (`EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN`, `EQBOT_CPP_SRC`). Without
`EQBOT_CASTING=1` the tests return at once. Knobs of the statistical ones: `EQBOT_CASTING_SECS` (casting time, default
240) and `EQBOT_CASTING_BOTS` (characters per stack, default 4). The character is a level 30 cleric (class 2) or bard
(8) with every casting skill seeded (200: a spell never fizzles for want of skill, except in the rate scenarios); the
spells and items are **picked from the database by their properties** (`prepare`), so both stacks get the same rows. The
zone holds only the scenario's own NPCs (`Cdummy` 15 units off with 100 million hit points and no melee (special ability 39),
`Cfar` 215 units off (out of a 200 unit spell's range, in range with a 20 % range focus), and for `cchannel` a hitter
standing on the bot whose faction the seeded characters scowl at, so it fights them).

## Scenarios

| test | kind | what the windows are |
|---|---|---|
| `diff_casting_memorize_and_scribe` | `cmem` | memorize into a free gem, the same spell into a second gem, over a taken gem, forget, forget an empty gem, a spell the book does not hold, above the level, gem 12 and 20, an id that does not exist, a scroll of another spell on the cursor, the scroll, scribe with an empty cursor, then a cast from the gem just memorized and one from the gem just forgotten |
| `diff_casting_refusals_and_interruptions` | `crefuse` | a nuke, a heal on an NPC, no target, a nuke on oneself, out of range, an empty gem, a gem that holds another spell, a self spell aimed at the dummy, a spell with a recast time and again at once, a cast while casting, moving during a cast, sitting down, a cast while sitting, sitting down in the middle of a cast, the gem right after |
| `diff_casting_mana_cost` | `cmana` | a character with 10 mana: a spell that costs more, a cheap nuke, one for the rest, one with none left |
| `diff_casting_item_clicks` | `cclick` | four clickies picked by click type (a charged one, one with an item recast timer, an expendable, an equip click) clicked until the charges or the recast stop them (`OP_ItemVerifyRequest` like the RoF2 client) |
| `diff_casting_bard_songs` | `cbard` | a song and its pulses, a second song over it (twisting), a song on a target, a song while walking |
| `diff_casting_focus_effects` | `cfocus` | seven foci worn through the cursor like a player: spell damage, healing, spell haste (two items), duration, range, mana cost (a detrimental and a beneficial one); each cast before, with and after |
| `diff_casting_fizzle_rate` | `cfizzle` | statistical: bards at singing skill 10 sing two songs in turn; fizzles per cast |
| `diff_casting_skill_up_rate` | `cskill` | statistical: the same bards; `OP_SkillUpdate` per finished cast |
| `diff_casting_channeling_rate` | `cchannel` | statistical: a cleric at Channeling 60 casts a cheap spell with a hitter on it (the regain-concentration roll of `CastedSpellFinished`); interrupts per cast |

## Masks (windows)

- the **mana timer's report**, `OP_ManaChange` with `keepcasting` 1: upstream's `mana_timer` (2 s) sends it when the mana or
  endurance moved, so which window it falls in is the timer's phase (the ones that end a cast, `keepcasting` 0, are
  compared, and the unit test `a_casts_mana_is_reported_by_the_mana_timer` pins the report itself);
- `OP_Buff` with `bufffade` 2 is the duration update of the 6 s buff tic;
- `OP_ItemRecastDelay` seconds left, when one second apart (the moment the packet was made);
- the recast timestamp inside an `OP_ItemPacket` (the two stacks run one after the other, so the wall clock differs);
- the damage of a focus of damage or healing is a roll between its two values: `OP_Damage` and the damage line of
  the `cfocus` windows are counted, their numbers not compared;
- skill rows of `character_skills` (a cast can raise a skill: a roll).

## Rust bugs found and fixed (each with a unit test in `crates/zone`)

1. **The mana a cast costs was reported at once, with the spell id** (also found by `diff_cast`; main's test `the_mana_a_cast_costs_is_reported_by_the_timer_after_stop_casting` is the one kept) (`Mob::SpellFinished`, spells.cpp:2765, takes mana with
   `SetMana`, which is `Mob::SetMana`: mob.h:671 is not virtual, no packet; only `Client::SetMana` calls
   `CheckManaEndUpdate`). The client's 2 s `mana_timer` (client_process.cpp:119) reports it later, when the cast is over
   (spell id 0). The Rust zone called `Client::set_mana` and sent the `OP_ManaChange` (keepcasting 1) inside the cast with
   the spell id. Endurance goes the other way (`SetEndurance` is virtual: immediate report), unchanged. Test:
   `a_casts_mana_is_reported_by_the_mana_timer`.
2. **A beneficial single-target spell on an NPC ended in silence** (a player's heal or buff aimed at a hostile NPC).
   `Mob::SpellFinished` hands a single target to `SpellOnTarget` whoever it is (spells.cpp:2574), which sends the cast
   animation, says "Your spell did not take hold." (`SPELL_NO_HOLD`, spells.cpp:4166-4170) and the mana is spent; the
   Rust target list dropped the target and the cast ended with only a spell bar enable. `diff_cast` (main) fixed the
   script path (`spell_finished`); this branch fixes the player's own cast (`finish_client_spell_inner` keeps the
   target). Test: `a_heal_cast_at_an_enemy_does_not_take_hold_and_costs_mana`.
3. **The target's range and the spell's reuse timer were read when the cast began; upstream reads them when it finishes.**
   Out of range, the C++ player sees the cast begin (`OP_BeginCast`), waits the cast time and gets "Your target is out of
   range, get closer!" with no `OP_InterruptCast` (SpellFinished, spells.cpp:2518); a gem that still recasts begins and says
   `SPELL_RECAST` at the end (`CastedSpellFinished`, spells.cpp:1417). Rust refused both at once with an
   interrupt. Tests: `a_target_out_of_range_is_told_when_the_cast_finishes`,
   `a_spell_that_still_recasts_says_so_when_its_cast_finishes`.
4. **A cast with no target at all, or a gem that holds another spell, were answered with `OP_InterruptCast`**; upstream says
   nothing (`DoCastingChecksOnTarget`, spells.cpp:741, returns false for a null target and `StopCastSpell` frees the spell
   bar; `Handle_OP_CastSpell`, client_packet.cpp:4396, ignores a gem of another spell). Test:
   `a_cast_that_cannot_begin_is_answered_with_the_spell_bar_only`.
5. **A refused item click (the item's recast timer) did not resend the item**: `Client::SetItemCooldown(item, true)` sets the
   saved timestamp on every copy and sends each as a charm update (`OP_ItemPacket` 0x6E) before `SendItemRecastTimer`
   (client.cpp:11029). Test: `an_item_click_starts_its_recast_timer_and_breaks_hiding` (extended).
6. **`OP_ItemRecastDelay` was 12 bytes; the struct is packed: 9** (`ItemRecastDelay_Struct`). Same test.
7. **The landing animation (`OP_Action`, effect flag 4) of an item click carried the item's click level**; upstream's action
   packet always carries `GetCasterLevel` (spells.cpp:3952, 3995): the click level only scales the effect
   (`Mob::SpellEffect`, spell_effects.cpp:68). Test: `an_item_click_casts_at_the_click_level` (extended).
8. **A bard song's own pulse stripped the buff it refreshed** and the client read "Your surge of strength fades." every 6 s
   (`Mob::AddBuff`: "do not fade buff if from bard pulse, live does not give a fades message", spells.cpp:3694-3706).
   Test: `a_songs_own_pulse_refreshes_its_buff_without_a_fade`.
9. **`Mob::SendWearChange` filters repeats** (mob_appearance.cpp:386-428: the look key per recipient and slot, cache emptied
   every 10 minutes and on a race change; an absent entry reads 0); the Rust zone sent every call to everybody (a
   documented shortcut). Equipping a piece whose material and color equal what the slot shows now sends nothing. Test:
   `a_wear_change_is_not_sent_twice_to_the_same_client`; two zone-in fixtures got a race (a key of 0 reads "already
   sent", exactly as upstream).
10. **Each focus said "Your X feels alive with power." twice**: `spell_mob_for` reads every focus when the cast begins and
    again when it finishes. Upstream asks for the cast time's focus in `DoCastSpell` and for the others where their
    number is used (range and mana in `SpellFinished`, duration in `AddBuff`). The first read now speaks only for the
    cast time foci (`with_focus_messages`). Test: `a_focus_message_goes_out_when_its_number_is_used`.

11. **A player's detrimental spell landed on their own bot and on a mount.** `SpellOnTarget` asks all of `IsAttackAllowed`
    (spells.cpp:3915-3924) and says "Your spell did not take hold." for a target the caster may not attack; the Rust zone asked
    only the PVP matrix, the damage immunities and the own pet. Test:
    `a_detrimental_spell_on_an_own_bot_or_a_mount_does_not_take_hold`.

12. **A refused cast still named a cast-time focus**: the focus was read when the cast began, before the refusals (stun,
    silence, level, the target's restriction); upstream asks in `DoCastSpell`, after them and the fizzle and before the mana check. Test:
    `a_refused_cast_names_no_focus`.
    Each focus is read once: the cast time's as a timed cast begins (an instant spell reads none, spells.cpp:377-382),
    the others as it finishes, so a hit-limited focus buff loses one hit a cast. A refused cast costs none, but a timed one
    refused for mana has read the cast time's by then (`a_cast_takes_one_hit_of_each_focus_buff`).

## Result (linux x86_64 build of 1d9cb5c, PEQ dump of 2026-12-14, 4 core container)

| test | windows or rates | verdict |
|---|---|---|
| `cmem` | 16 SAME, 0 DIFF | pass |
| `crefuse` | 18 SAME, 0 DIFF | pass (after fixes 1-4; the short-step window was dropped: the regain-concentration roll is random, `cchannel` counts it) |
| `cmana` | 4 SAME, 0 DIFF | pass |
| `cclick` | 14 SAME, 0 DIFF | pass (after fixes 5-7) |
| `cbard` | 4 SAME, 0 DIFF | pass (after fix 8) |
| `cfocus` | 27 SAME, 1 known DIFF (order only, see Open) | pass (after fixes 9, 10); foci 124, 125, 128, 129, 132 applied on both stacks and said the same line, 127 (two items) applied on neither: their limits exclude every spell the cleric has |
| `cfizzle` | 4 bards, 150 s: fizzled 41.6 % (47/113) against 42.9 % (48/112), p = 0.85; 6 bots, 300 s (`cskill` run): 32.4 % against 28.5 % | pass; resolution about 16 points at n = 112 |
| `cskill` | 6 bots, 300 s: skill-up per finished cast 31.4 % (76/242) against 26.1 % (69/264), p = 0.19 | pass; one earlier 4-bot run read 17.9 % against 33.1 % (p = 0.0036) and the one before it the other way round: noise |
| `cchannel` | 4 clerics, 150 s: interrupted 11.8 % (19/161) against 11.7 % (19/162), p = 0.98 | pass; power is low (a hitter fights one or two of the bots), a difference under about 15 points is not excluded |

The formulas behind the rates were also read against the C++ (`CheckIncreaseSkill`, `CheckSpecializeIncrease`,
`CheckSongSkillIncrease` with its two rolls per song, `GetMaxSkillAfterSpecializationRules`, the regain-concentration
roll with `attacked_count` clamped to 15 and the difference-of-absolute-coordinates movement term): the Rust
`skill_up_chance`, `check_increase_skill`, `check_specialize_increase`, `song_skill_increase` and `interrupt_chance` match
line by line, so the rates agree by construction and the statistics only guard the plumbing around them.

## Open

- **`cfocus`, order only**: upstream sends the mana focus line after the damage message (`SpellFinished` spends the mana
  after `SpellOnTarget`); Rust sends it before. Both arrive with the same text. Listed in `KNOWN`. The fuzzer shows it as
  `det cast OP_FormattedMessage @4`.
- **Area spells, order only**: upstream walks the mobs around the caster in the order of an `std::unordered_map`
  (`EntityList::AESpell`, effects.cpp:1125), ours by spawn id, so the hits go out in another order. The fuzzer can show it
  as `det cast OP_Action @0` (the target id of the first packet). Which mobs are hit is the same while no target cap cuts
  the list short.
- A bot or NPC bard's pulse still fades the buff it refreshes (`from_bard_song_pulse` is looked up on clients only).
- `SetItemCooldown(item, true)` takes the saved ready time from the character's recast rows upstream and from the
  persistent timers here (the same value unless a row was edited).
- Not looked at: line of sight (the harness has no map on either stack), silenced/stunned/feared/mezzed casters (an NPC would
  have to cast the debuff), AA foci (`cfocus` wears items), reagents, the interruption by sitting, casting while stunned.
