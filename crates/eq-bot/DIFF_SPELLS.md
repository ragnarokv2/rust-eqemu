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

## Masks of this module (each is timing or a rounding, not behaviour)

- DoT tic lines (`YOUR_HIT_DOT` 9072, `OTHER_HIT_DOT` 13327): the buff timer of a mob runs on its own 6 s clock, so whether a first tic falls in a 2.5 s window is a roll of the phase;
- in the stats window `OP_HPUpdate`, `OP_Damage`, `OP_ManaUpdate`, `OP_EnduranceUpdate` (regen and DoT tics) and the current HP, mana and endurance in the popup (`blank_vitals`: `cur / max` becomes `V / max`);
- `[CombatRecord] [Stop]` (the combat record's timer runs out);
- the `tics` of each entry of `OP_BuffCreate` and `OP_TargetBuffs` (`blank_buff_tics`; the buff timer takes one off at a phase of its own);
- bytes 18..22 of `OP_Action` (`hit_heading`: the caster's heading decoded with another float rounding, 456.5667 and 456.5632);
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

RESULTS_PLACEHOLDER
