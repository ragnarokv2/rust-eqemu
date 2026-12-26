# DIFF_SPELLS: spell effects, buff stacking and resists, C++ against Rust

`tests/diff_spells/` (in the `diff_cpp` test binary) runs the same script against the vanilla C++ zone (upstream 1d9cb5c)
and the Rust zone and compares what the bots receive. Three parts: one spell for each spell effect id (`spfx`), pairs of
buffs cast one after the other (`spst`), and the resist rate of each resist type by level gap and resist value (the
statistics of `DIFF_COMBAT.md`).

## How the effect and stacking scenarios work

A level 70 wizard on a GM account (status 250: `#castspell` and `#nukebuffs` answer; the character is not a GM, so the
GM bypasses of `spells.cpp` do not apply) and a second character grouped with it stand in freeportwest near a `Dummy`
NPC (level 1, 100 million hit points, no melee, nothing else in the zone, the zone made a combat zone). For each spell:

1. `#nukebuffs` on the bot, the Dummy and the member, so no earlier buff is in the way;
2. the target is picked by the spell's target type (self, group and area types: the bot; a beneficial single target: the bot;
   the rest: the Dummy);
3. `#castspell <id>`: upstream `command_castspell` calls `SpellFinished(spell_id, target)`, which is everything of a
   cast after the cast time (target checks, the cast action, resists, the effects, buffs, messages, nimbus), but not
   the cast time, mana, skill-ups or recast timers (the activated-AA scenarios and the `spells` scenario have those);
4. the zone packets of the next 2.5 s, of the bot and of the member, are kept ("cast" and "member" windows);
5. `#showstats` on the target: the stats popup (HP, mana, AC, ATK, stats, resists after the effect) is the "stats" window.

Each window is compared per opcode with the masks of `diff_cpp.rs` (`diff::compare`). The spell of each run is made
unresistable in the scratch database (`spells_new.field209` = `no_resist`, `ResistSpell` returns 100): the effects
are the subject here, the resist roll has its own test.

`spfx` takes for every effect id 0..600 the first spell that has it, a player's spell (level 70 or lower) first, the effect in the
first slot first, a spell with one effect first, one with a longer duration than 3 tics first. Pets, Gate, Teleport, Translocate,
Succor and the other effects that leave the zone are left out (others own them). 8 tests (`cpp_and_rust_agree_on_spell_effects_batch_N`) take 45 effects
each; `EQBOT_SPELL_IDS=35,143` runs just those spells (any spell id) in one test, `EQBOT_SPELL_BATCH_SIZE` changes the batch.
`spst` takes 35 pairs of beneficial buffs (the same first effect, the same spell group, unrelated first effects) and casts
each in both orders on the bot: the second cast's packets show which slot it took and what it did to the first.

```
EQBOT_SPELL_IDS=35,143 cargo test -p eq-bot --test diff_cpp cpp_and_rust_agree_on_spell_effects_batch_0 -- --nocapture --test-threads 1
EQBOT_COMBAT=1 EQBOT_RESIST_ONLY=magic,fire cargo test -p eq-bot --test diff_cpp resist_rates_by_resist_type -- --nocapture --test-threads 1
```

with the variables of the other `diff_cpp` scenarios. The log has one `SPRESULT` line per spell (PASS or FAIL with the opcodes
that differ) and `SPDETAIL` lines with the packets of the opcodes that differ (`SPTEXT`: the stats popup as text).

## The sweep

`spell-sweep.py` runs the steps above for every spell a class has up to level 65, every activated AA's spell up to
level 65 and every click and proc spell of an item that drops, is sold, made, on the ground or given at creation:
one spell of every combination of effect ids, target type and good/detrimental first (`--first` stops there), then
the rest. It takes spells by id (`EQBOT_SPELL_IDS`), which also adds to the zone an animal, an undead and a summoned
NPC when a spell of the run wants one, summons a pet before a spell that is cast on the caster's pet, and dismisses a
pet a spell left. Both zones get a flat floor as their map: without a map file the C++ zone crashes on a feared or
blinded mob (`Mob::CalculateNewFearpoint`, `Map::FindCeiling` on a null map). Besides the windows it compares the tics left of every buff (one tic of difference is the phase of
the 6 s timer).

```
cargo build -p eq-bot --tests
crates/eq-bot/spell-sweep.py --jobs 6             # short windows; run it again and it goes on where it stopped
crates/eq-bot/spell-sweep.py --jobs 4 --confirm   # the FAILs again with the long windows
```

`target/spell-sweep/results.tsv` has one line per run spell (id, PASS / FAIL / CRASH, fast or slow, what differs);
delete a spell's lines to run it again. A FAIL counts when it repeats with the long windows and the C++ explains it.
CRASH means the C++ zone stopped answering on that spell (its logs are beside the chunk's log); the rows after it run
in a fresh process.

`--cast` casts from a spell gem instead of `#castspell` (into `target/spell-sweep-cast/`): the bot memorizes the
spell, carries its components, has its mana and endurance filled, casts again after a fizzle and presses the gem a
second time when the recast is 6 s or more. That compares cast time, mana, reagents, recast and the refusals. A spell
alone in its run (`--chunk 1`) rules out what an earlier one left behind.

Not in the sweep: the effects that move the character (Gate, Teleport, Translocate, Succor) and corpse, plant, giant and
dragon targets.

## Masks of this module (each is timing or a rounding, not behaviour)

- the wizard's base hit point regen is 0 (`base_data.hp_regen`): its 6 s tic would fill the headroom of a max HP buff inside one stack's window and not the other's;
- DoT tic lines (`YOUR_HIT_DOT` 9072, `OTHER_HIT_DOT` 13327): the buff timer of a mob runs on its own 6 s clock, so whether a first tic falls in a 2.5 s window is a roll of the phase;
- `PHASE_OPS`: one op of one spell. 16490's `OP_Buff` is the refresh an earlier buff of the slot (8032, a buff with hits) asked for: `UpdateClient` stays on the slot when the buff goes, and the first 6 s tic that finds a buff there sends it, usually in the row of 16490 on C++ and some rows earlier on Rust;
- in the stats window `OP_HPUpdate`, `OP_Damage`, `OP_ManaUpdate`, `OP_EnduranceUpdate` (regen and DoT tics) and the current HP, mana and endurance in the popup (`blank_vitals`: `cur / max` becomes `V / max`);
- `[CombatRecord] [Stop]` (the combat record's timer runs out);
- the `tics` of each entry of `OP_BuffCreate` and `OP_TargetBuffs` (`blank_buff_tics`; the buff timer takes one off at a phase of its own);
- bytes 18..22 of `OP_Action` (`hit_heading`: the caster's heading decoded with another float rounding, 456.5667 and 456.5632);
- the start and end of `OP_LinkedReuse` (seconds since the zone started): their difference, the timer's length, compares;
- the entity id of a summoned pet (any id that is not one of the run's mobs) in `OP_Action`, `OP_Damage`, `OP_PetBuffWindow`, `OP_BuffCreate` and `OP_TargetBuffs`: each stack hands ids out its own way;
- the comparison of damage packets is by count only (`diff_aamelee::COUNT_ONLY`).

## Rust bugs found and fixed (each with a unit test in `crates/zone`)

1. **`#castspell` (and every `SpellFinished` called directly) skipped the zone restrictions and the checks on the target** (`spells.cpp:2453-2462`
   when `from_casted_spell` is false). A detrimental spell cast in a no combat zone (freeportwest) landed on the Dummy; upstream says "You cannot
   cast detrimental spells here." The checks run on the target `DetermineSpellTargets` settles on (`spells.cpp:753-768`: a self spell on the caster, point
   blank areas and rings on none). `gmcmd_cmds.rs` `cmd_castspell`; tests `castspell_asks_the_zone_restrictions_like_spell_finished`, `castspell_checks_the_resolved_target_not_the_selected_one`.
2. **`DetermineSpellTargets` told the caster nothing when it found no target** (`spells.cpp:1936-2262`): NO_PET, "this spell only works on corpses", CANNOT_AFFECT_NPC for an undead spell on a humanoid, NO_CAST_ON_PET,
   an LDoN object spell (appraise, disarm, unlock) on anything but a chest (SPELL_NEED_TAR), a single target group spell on one who is no group member (TARGET_GROUP_MEMBER). `spell_targets.rs` `aim_refusal`, `spells.rs`;
   tests `spell_finished_tells_the_caster_the_body_is_wrong`, `aim_refusals_of_ldon_object_and_group_member_spells`.
3. **A player's detrimental targeted area spell did not hit its own caster** (`EntityList::AESpell` asks `IsAttackAllowed(current_mob)`, which is true for oneself, `aggro.cpp:737`; `effects.cpp:1190`): Sunbeam, Mind Wipe and the like
   hit the caster when it stands inside the area. `spell_targets.rs`; test `a_detrimental_target_area_spell_hits_its_own_caster`.
4. **A heal that lands with a cast used the heal-over-time lines**: `HealDamage(amount, caster)` is called without the spell (`spell_effects.cpp:294`), so a buff that heals once says "You have healed X for N points of damage." (`YOU_HEAL`), not `HOT_HEAL_SELF`; only the HealOverTime tic passes the spell (`:3973`).
   `spell_effects.rs`; test `a_heal_of_a_cast_uses_the_plain_heal_line`.
5. **`SpellFinished` did not end with the spell's nimbus** (`spells.cpp:2745`) when it was not a cast: Crown of Feathers and the like. `spells.rs`; test `a_direct_spell_finished_shows_the_nimbus`.
6. **An effect with no `case` in `Mob::SpellEffect` was silent**; upstream's `default` tells the target "Unknown spell effect N in spell X (id Y)" (`spell_effects.cpp:3422-3429`; 40 PEQ spells, effects 307, 308, 317, 318, 341, 352-355, 359, 376, 404 and others).
   The ids that have a case are `SPELL_EFFECT_CASES` (taken from the 1d9cb5c source). `spell_effects.rs`; test `an_effect_without_a_case_is_announced_to_the_target`.
7. **The aura window and its expiry line named the aura by its raw NPC name** ("Champion's_Aura12"); upstream `aura->GetCleanName()` (`aura.cpp:992`) is "Champions Aura". `aura.rs`; test `the_aura_window_names_it_by_its_clean_name`.
8. **A beneficial single target spell cast at an enemy** sent nothing; upstream sends the cast action ("we do this first", `spells.cpp:3957`) and then SPELL_NO_HOLD (`:4165-4262`), and goes on to its tail unless it is a buff (`:2590`).
   `spells.rs` `spell_finished_body`; test `a_beneficial_spell_on_an_enemy_does_not_take_hold`.
9. **A Drakkin illusion put the spell's heritage into the illusion packet**; upstream sends the illusion with the heritage the mob has and then `OP_SetFace` (`SetFaceAppearance`, `spell_effects.cpp:10532-10548`). `spell_illusion.rs`; test `a_drakkin_illusion_sets_the_heritage_with_a_face_packet`.
10. **A stun and its end were not announced** (`PlayerState::Stunned`, `OP_PlayerStateAdd` / `Remove`, `Mob::Stun` / `UnStun`, `spells.cpp:5788-5796`). `bash_stun.rs` `sync_stun_state`; test `a_stun_is_announced_as_a_player_state_and_so_is_its_end`.
11. **A spell's detrimental flag was `goodEffect == 0`**; upstream asks `IsDetrimentalSpell`, which is `!IsBeneficialSpell` (`spdat.cpp:351-431`): a targeted spell with a magic resist and
    SAI_Calm, SAI_Memory_Blur or SAI_Dispell_Sight (Mind Wipe, Pacify, Placate) or a targeted Cancel Magic is detrimental with `goodEffect` 1, a group spell with `goodEffect` 0 is beneficial.
    Mind Wipe's area went to the caster's group member (a beneficial area spares the attackable) where upstream hits the Dummy and the caster. The two places that read `goodEffect`
    itself keep it (the DoT critical, `effects.cpp:268`; `CountDispellableBuffs`, `mob.cpp:5607`). `spell_data.rs`; test `detrimental_follows_is_detrimental_spell_not_good_effect`.
12. **`#castspell` took no endurance**; upstream `SpellFinished` takes the spell's endurance cost (`spells.cpp:2772-2777`). Unflinching Will (1785) emptied the bot upstream, and the
    disciplines after it (Hundred Fists, Aggressive, Innerflame) faded at the next upkeep (`Client::DoEnduranceUpkeep`, `client_process.cpp:2023`): "Your hands slow down." in the window.
    They were listed as timing. `gmcmd_cmds.rs` `cmd_castspell`; test `castspell_takes_the_endurance_cost`.

13. **A NegateAttacks buff (Blessing of Tarew Marr) showed its hit count at once**: `AddBuff` sends the buff window before
    the effect's case sets `hit_number` (spell_effects.cpp:1951). Test `a_negate_attacks_buff_is_announced_before_its_hit_count`.

## Results of the last full pass

| part | runs | same | differ |
|---|---:|---:|---:|
| `spfx`: one spell per effect id (346 effect ids, 8 batches) | 346 | 310 | 36 |
| `spst`: 35 pairs of buffs, both orders | 70 | 67 | 3 |
| resists by type, level gap and resist value (6 types x 5 configs) | 30 | 25 | 5 (chromatic) |

The stacking pairs that agree are the pairs of the same effect (the higher one overwrites, the lower is refused or coexists
by slot), the pairs of one spell group and unrelated buffs: the slot each buff takes, the `OP_BuffCreate` list after each
cast and the messages are equal. The 3 that differ are in "Left open".

### Left open (each one is a difference the scenario shows; not yet traced to a cause unless it says so)

Run again since and now the same (struck from this list): Whirl till you hurl, Serpent Sight, Phantasmal Shift,
Aegolism, Focus of Spirit, Wunshi's Focusing, Flare, Feign Death, Test1, Illusion: Iksar Skeleton (the table above is
the older pass).

Still different:
- **Beguile Animals (22, charm)**: C++ puts the NPC on the caster's extended targets and takes it off again within the
  cast (two `OP_XTargetResponse`, `OP_RestState` in and out with a 30 s rest timer); Rust counts aggro once a pass and never
  sees it. For the player: after a charm on an NPC that was not fighting, C++ waits 30 s before rest regeneration.
- **Doppelganger (300)**: `OP_PlayerStateAdd` (aggressive) C++ 1, Rust 0: a temporary pet's state when it engages; not traced.
- **Champion's Aura (351)**: the order of the cast actions on the aura's targets differs (the entity walk, not behaviour), and
  Rust sends one `OP_PetBuffWindow` for a mob the aura buffs that C++ does not; not traced.
- **The Drakkin pair (stacking)**: a byte of the illusion differs; not traced. (Visage of the Daft Trickster, 340, casts one
  of three spells at random: its two runs differ by the roll.)
- **Fire of Solusek Ro (430)**: "Your spell is too powerful for your intended target." in the stats window in Rust only;
  not traced.
- **Unflinching Will Discipline then Sanctification Discipline (stacking)**: an extra `OP_Buff` in C++ (a buff fading inside the window: see timing).

Timing (a buff or DoT tic, a fade, or a regen tic falling in or out of the 2.5 s window; the masks above take the common ones out):
Rapid Kick (a discipline that fades in the window in C++: "You lose the rapport with your weapons."; perhaps the endurance of fix 12, not checked again),
Gravity Flux, Ensnaring Roots, Vampiric Embrace, Divine Arbitration, Pure Spirit, Rampage, Bestial Empathy, Mana Burn and SPA 400 (the count of damage or health packets of a tic),
Complete Heal (the amount depends on the hit points the bot has at that moment), Mind Wipe (the memory blur roll, `spell_effects.cpp:1547`, takes the Dummy out of combat and fogs the caster's mind or not), Ice (whether the Dummy still fights carries over from the Feign Death roll two spells before), Assassin's Taint, Puratus, Mana Flare, Surge of Bonebriars and Wave Shield (an `OP_Buff` of a fade or a refresh that is in one window or the next).
A second run of the same spell can pass; they are listed because they do not pass every time, not because they are understood.

### What is known not to be covered

- The packets are compared, not the server state after the cast; stats are the `#showstats` popup of the target at one time.
- A beneficial spell cast on a group member, a pet, a corpse or a bot is not in the scenario (self, the Dummy).
- Resurrect, summon-item and pet effects (others own them) and the effects that leave the zone.
- Cast time, interrupts, fizzle, mana and skill-ups: the `spells` scenario and the activated-AA scenarios.
- The real cast path's refusals come at the start of the cast in Rust (`cast_center_why`) and at the end upstream.

## Resists

`resist_rates_by_resist_type_level_gap_and_resist_value` (opt-in, `EQBOT_COMBAT=1`, the method and the tests of `DIFF_COMBAT.md`: two-proportion z test and
Welch / chi-square on the damage, p < 0.001). A level 60 wizard on a GM account casts one nuke of each resist type at an NPC (`#castspell <id>` every 500 ms, 150 s,
about 300 casts a config on each stack, 100 million hit points, no spells, `Mode::Cast` of `combatstats`) and the bot counts the casts that did damage (not fully resisted) and
the damage of those that did (a partial resist scales it). Nukes: magic 1639 Voltaic Draught, fire 1637 Draught of Fire, cold 1641 Draught of Ice, poison 7995 Call for Blood,
disease 5334 Spear of Muram, chromatic 8006 Chromastrike (prismatic has no player nuke). NPCs: level 50, 60 and 70 with resist 0 (a gap of -10, 0 and +10 levels) and level 60 with
resist 100 and 200 (all six resists set to it). Three runs of ten bots (`EQBOT_RESIST_ONLY=magic,fire` / `cold,poison` / `disease,chromatic`): in a first run of all thirty at once nine Rust bots (the first four magic and the five chromatic) stopped landing at about 37 s; the cause is not traced (the debug build of the Rust zone handles about 7000 packets a second there), and with ten bots only the chromatic ones still do (below).

| type | configs | landed rate | damage mean and histogram | result |
|---|---:|---|---|---|
| magic | 5 | 100 / 93 / 88 / 84 / 69 % on C++, 100 / 89 / 91 / 87 / 65 % on Rust | equal | **pass** every row |
| fire | 5 | 100 / 93 / 87 / 79 / 63 % on C++, 100 / 92 / 89 / 83 / 67 % | equal | **pass** |
| cold | 5 | 100 / 92 / 89 / 82 / 67 %, 100 / 96 / 89 / 82 / 68 % | equal | **pass** |
| poison | 5 | 100 / 94 / 87 / 88 / 61 %, 100 / 93 / 92 / 83 / 62 % | equal | **pass** |
| disease | 5 | 100 / 96 / 91 / 84 / 64 %, 100 / 91 / 85 / 83 / 69 % | equal | **pass** |
| chromatic | 5 | 100 / 93 / 85 / 83 / 64 % on C++ | 73 to 74 casts of 300 land on Rust in every config | **DIFFERS** (below) |

The rate falls with the level gap and with the resist value the same way on both stacks (full resists, partial resists and the level 60 falloff included); the five types that pass are
the formula of `ResistSpell` (`spells.cpp:5282`, `eq_formulas::spells::resist_spell`) as a whole.

**Chromatic (fixed).** The Rust bots landed about 74 casts and none after that: Chromastrike has a pushback, the zone pushed
the test NPC (run speed 0, so perma-rooted upstream and never pushed, spells.cpp:4656) about a unit a nuke, and a
stationary NPC does not walk back. Without the pushback every cast landed. Test
`a_pushing_spell_leaves_a_rooted_npc_where_it_stands`. Why the casts stop at that distance in particular is not traced.
