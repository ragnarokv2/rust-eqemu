//! `Mob::ApplySpellsBonuses` (bonuses.cpp) for the `StatBonuses` fields the ported formulas read: one effect of
//! one buff (or of an `npc_spells_effects` row) folded into the mob's spell bonuses. `AdditiveWornBonus` is the
//! worn-item path and never set for a buff. Kept C++ quirks: the Dodge / Parry / DualWield / DoubleAttack /
//! TripleAttack / ProcChance rules run the "bigger wins" test after the "most negative wins" one (an `if`, not
//! an `else if`), and Accuracy always writes the all-skills slot.

use eq_formulas::{
    StatBonuses,
    mob::{ALL_SKILLS, HIGHEST_SKILL},
};

/// `HIGHEST_SKILL + 2`: the skill arrays of the bonuses
const SK: usize = HIGHEST_SKILL + 2;

/// `MAX_INVISIBILTY_LEVEL`
pub(crate) const MAX_INVISIBILITY_LEVEL: i32 = 254;

/// One spell effect slot with its resolved value (`CalcSpellEffectValue`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Fx {
    pub id: i32,
    pub value: i32,
    pub limit: i32,
    pub base: i32,
    pub max: i32,
    /// the spell (or NPC spell effect row, 0) the slot belongs to
    pub spell: u16,
    /// the buff slot (0 for a worn effect or an NPC spell effect row)
    pub slot: i32,
    /// `AdditiveWornBonus`: a worn effect of `Spells:AdditiveBonusWornType` stacks instead of the best one winning
    pub additive: bool,
}

/// What `ApplySpellsBonuses` reads from the mob itself.
#[derive(Default)]
pub(crate) struct BonusMob {
    /// `GetLevel()`
    pub level: i32,
    /// `GetSlowMitigation()` (NPC type column, percent)
    pub slow_mitigation: i32,
    /// the mob has `SpecialAbility::SlowImmunity`
    pub slow_immune: bool,
}

/// Effect ids `apply_spell_bonus` folds in (the caller computes a value only for these).
pub(crate) fn handles(effect: i32) -> bool {
    matches!(
        effect,
        0 | 1 | 2
            | 4..=11
            | 12
            | 13
            | 24
            | 28
            | 29
            | 30
            | 86
            | 94
            | 382
            | 441
            | 444
            | 249
            | 118
            | 179
            | 250
            | 261
            | 266
            | 324
            | 498
            | 499
            | 503..=506
            | 463
            | 337
            | 352
            | 232
            | 360
            | 361
            | 150
            | 328
            | 446
            | 447
            | 448
            | 449
            | 353
            | 158
            | 314
            | 315
            | 316
            | 427
            | 429
            | 46..=50
            | 69
            | 97
            | 98
            | 102
            | 110
            | 111
            | 119
            | 159
            | 169
            | 171..=177
            | 180
            | 181
            | 114
            | 168
            | 45
            | 178
            | 182
            | 200
            | 279
            | 184
            | 185
            | 186
            | 197
            | 188
            | 189
            | 190
            | 195
            | 196
            | 212
            | 214
            | 216
            | 220
            | 418
            | 459
            | 482
            | 219
            | 222
            | 225
            | 238
            | 262
            | 278
            | 217
            | 439
            | 346
            | 345
            | 301
            | 349
            | 271
            | 317
            | 318
            | 489
            | 341
            | 471
            | 244
            | 290
            | 253
            | 221
            | 312
            | 342
            | 231
            | 293
            | 292
            | 320
            | 330
            | 364
            | 370
            | 371
            | 378
            | 405
            | 408..=410
            | 416
            | 440
            | 496
            | 115
            | 233
            | 112
            | 117
            | 123
            | 229
            | 270
            | 237
    )
}

/// `limit_value > HIGHEST_SKILL` is bad data (the C++ skips it); -1 is `ALL_SKILLS`. Any other negative
/// would index before the arrays in the C++, it is skipped here (memory safety).
fn skill_slot(limit: i32) -> Option<usize> {
    if limit > HIGHEST_SKILL as i32 {
        None
    } else if limit == -1 {
        Some(ALL_SKILLS)
    } else {
        usize::try_from(limit).ok()
    }
}

/// `else if (v < 0 && cur > v) cur = v; else if (cur < v) cur = v;`
fn worst_else_best(cur: &mut i32, v: i32) {
    if (v < 0 && *cur > v) || *cur < v {
        *cur = v;
    }
}

/// `else if (v < 0 && cur > v) cur = v;  if (cur < v) cur = v;`
fn worst_then_best(cur: &mut i32, v: i32) {
    if v < 0 && *cur > v {
        *cur = v;
    }
    if *cur < v {
        *cur = v;
    }
}

/// The HitChance / Accuracy slot rule.
fn hit_slot(cur: &mut i32, v: i32) {
    if (v < 0 && *cur > v) || *cur == 0 || (*cur > 0 && *cur < v) {
        *cur = v;
    }
}

fn slow(v: i32, mitigation: i32) -> i32 {
    v - v * mitigation / 100
}

fn resource_cap(cap: &mut [i32; 2], v: i32, limit: i32) {
    if cap[0] == 0 || cap[0] > v {
        cap[0] = v;
        cap[1] = limit;
    }
}

/// `Mob::NegateSpellEffectBonuses` for the spell bonuses: the bonus of effect `spa` is cleared (to 0, also the
/// two ranges: a kept C++ quirk, -1 is "none" everywhere else). `type` is the SE_NegateSpellEffect base value
/// (0 all, 1 spell, 3 spell and item, 5 spell and AA clear the spell bonuses).
pub(crate) fn negates_spell_bonuses(negate_type: i32) -> bool {
    matches!(negate_type, 0 | 1 | 3 | 5)
}

/// Clears what the carried effect `spa` put into `b`. The state the buff walk keeps apart
/// (movement, mana regen, flags) is cleared by the caller.
pub(crate) fn negate_spell_bonus(b: &mut StatBonuses, spa: i32) {
    match spa {
        0 => b.hp_regen = 0,
        189 => b.endurance_regen = 0,
        30 => b.aggro_range = 0.0,
        86 => b.assist_range = 0.0,
        11 => b.haste = 0,
        98 => b.hastetype2 = 0,
        119 => b.hastetype3 = 0,
        371 => b.inhibitmelee = 0,
        110 => b.increase_archery = 0,
        69 => b.flat_max_hp_change = 0,
        97 => b.mana = 0,
        24 => b.endurance_reduction = 0,
        1 | 416 => b.ac = 0,
        2 => b.atk = 0,
        4 => b.str = 0,
        5 => b.dex = 0,
        6 => b.agi = 0,
        7 => b.sta = 0,
        8 => b.int = 0,
        9 => b.wis = 0,
        10 => b.cha = 0,
        159 => b.str = 0,
        46 => b.fr = 0,
        47 => b.cr = 0,
        48 => b.pr = 0,
        49 => b.dr = 0,
        50 => b.mr = 0,
        370 => b.corrup = 0,
        158 => b.reflect[0] = 0,
        114 => b.hatemod = 0,
        168 => b.melee_mitigation_effect = 0,
        169 => b.critical_hit_chance = [0; SK],
        171 => b.cripp_blow_chance = 0,
        172 => b.avoid_melee_chance_effect = 0,
        173 => b.riposte_chance = 0,
        174 => b.dodge_chance = 0,
        175 => b.parry_chance = 0,
        176 => b.dual_wield_chance = 0,
        177 => b.double_attack_chance = 0,
        364 => b.triple_attack_chance = 0,
        178 => b.melee_lifetap = 0,
        180 => b.resist_spell_chance = 0,
        181 => b.resist_fear_chance = 0,
        102 => b.fearless = false,
        441 => b.distance_removal = false,
        337 => b.xp_rate_mod = 0,
        328 => b.delay_death = 0,
        182 => b.hundred_hands = 0,
        184 => b.hit_chance_effect = [0; SK],
        185 => b.damage_modifier = [0; SK],
        459 => b.damage_modifier2 = [0; SK],
        482 => b.damage_modifier3 = [0; SK],
        186 => b.min_damage_modifier = [0; SK],
        200 => b.proc_chance_spa = 0,
        250 => b.spell_proc_chance = 0,
        279 => b.flurry_chance = 0,
        324 => b.more.hp_to_mana_convert = 0,
        233 => b.more.metabolism = 0,
        115 => b.hunger = false,
        266 => b.extra_attack_chance = [0; 2],
        498 => b.extra_attack_chance_primary = [0; 2],
        499 => b.extra_attack_chance_secondary = [0; 2],
        216 => b.accuracy[ALL_SKILLS] = 0,
        214 => b.percent_max_hp_change = 0,
        190 => b.endurance = 0,
        197 => b.skill_dmg_taken = [0; SK],
        188 => b.increase_block_chance = 0,
        196 | 292 => b.strike_through = 0,
        225 => b.give_double_attack = 0,
        259 => b.combat_stability = 0,
        276 => b.ambidexterity = 0,
        304 => b.offhand_riposte_fail = 0,
        320 => b.shield_block = 0,
        222 => b.block_behind = 0,
        330 => b.crit_dmg_mod = [0; SK],
        45 => b.vampirism = 0,
        220 => b.skill_damage_amount = [0; SK],
        418 => b.skill_damage_amount2 = [0; SK],
        212 => b.frenzied_devastation = 0,
        238 => b.illusion_persistence = 0,
        217 => b.more.head_shot = [0; 2],
        439 => b.more.assassinate = [0; 2],
        346 => b.more.hs_level = [0; 2],
        345 => b.more.assassinate_level = [0; 2],
        301 => b.more.archery_damage_modifier = 0,
        349 => b.more.shield_equip_dmg_mod = 0,
        271 => b.more.base_movement_speed = 0,
        317 => b.more.item_hp_regen_cap = 0,
        318 => b.more.item_mana_regen_cap = 0,
        489 => b.more.item_endurance_regen_cap = 0,
        341 => b.more.item_atk_cap = 0,
        244 => b.more.root_break_chance = 0,
        290 => b.more.increase_run_speed_cap = 0,
        253 => b.more.frontal_backstab_min_dmg = false,
        221 => b.more.packrat = 0,
        312 => b.more.sanctuary = false,
        342 => b.more.immune_to_flee = false,
        112 => b.more.adjusted_casting_skill = 0,
        229 => b.more.persistant_casting = 0,
        270 => b.more.song_range = 0,
        237 => b.more.give_pet_group_target = false,
        195 => b.more.stun_resist = 0,
        231 => b.more.stun_bash_chance = 0,
        293 => b.more.frontal_stun_resist = 0,
        427 => b.skill_proc = [0; 4],
        429 => b.skill_proc_success = [0; 4],
        _ => {}
    }
    // AllStats and ResistAll clear all of theirs
    match spa {
        159 => {
            for s in [
                &mut b.dex, &mut b.agi, &mut b.sta, &mut b.int, &mut b.wis, &mut b.cha,
            ] {
                *s = 0;
            }
        }
        111 => {
            for s in [&mut b.mr, &mut b.dr, &mut b.pr, &mut b.cr, &mut b.fr] {
                *s = 0;
            }
        }
        _ => {}
    }
}

/// The strongest extra attack chance wins and brings its number of attacks (a limit of 0 is one).
pub(crate) fn best_extra_attack(slot: &mut [i32; 2], chance: i32, limit: i32) {
    if slot[0] < chance {
        *slot = [chance, if limit != 0 { limit } else { 1 }];
    }
}

/// SE_AddSingingMod: the limit value is the item type of the instrument (23 wind, 24 stringed, 25 brass,
/// 26 percussion, 50 singing).
pub(crate) fn add_singing_mod(b: &mut StatBonuses, limit: i32, v: i32) {
    match limit {
        23 => b.wind_mod += v,
        24 => b.stringed_mod += v,
        25 => b.brass_mod += v,
        26 => b.percussion_mod += v,
        50 => b.singing_mod += v,
        _ => {}
    }
}

/// The `AdditiveWornBonus` branches of `ApplySpellsBonuses`: true when the effect is done, false when the
/// ordinary "best wins" code runs after (HundredHands and the extra attack effects add and then also compare).
fn additive_worn(b: &mut StatBonuses, fx: &Fx) -> bool {
    let (v, limit) = (fx.value, fx.limit);
    let extra = |slot: &mut [i32; 2]| {
        slot[0] = slot[0].saturating_add(v);
        slot[1] = if limit != 0 { limit } else { 1 };
    };
    match fx.id {
        158 => b.reflect[0] = b.reflect[0].saturating_add(v),
        169 => {
            if let Some(s) = skill_slot(limit) {
                b.critical_hit_chance[s] = b.critical_hit_chance[s].saturating_add(v);
            }
        }
        171 => b.cripp_blow_chance = b.cripp_blow_chance.saturating_add(v),
        172 => b.avoid_melee_chance_effect = b.avoid_melee_chance_effect.saturating_add(v),
        173 => b.riposte_chance = b.riposte_chance.saturating_add(v),
        174 => b.dodge_chance = b.dodge_chance.saturating_add(v),
        175 => b.parry_chance = b.parry_chance.saturating_add(v),
        176 => b.dual_wield_chance = b.dual_wield_chance.saturating_add(v),
        177 => b.double_attack_chance = b.double_attack_chance.saturating_add(v),
        364 => b.triple_attack_chance = b.triple_attack_chance.saturating_add(v),
        // kept: MeleeLifetap adds the spell's base value, not the calculated one
        178 => b.melee_lifetap = b.melee_lifetap.saturating_add(fx.base),
        184 => {
            if let Some(s) = skill_slot(limit) {
                b.hit_chance_effect[s] = b.hit_chance_effect[s].saturating_add(v);
            }
        }
        200 => b.proc_chance_spa = b.proc_chance_spa.saturating_add(v),
        188 => b.increase_block_chance = b.increase_block_chance.saturating_add(v),
        232 => {
            b.divine_save_chance = [b.divine_save_chance[0].saturating_add(v), 0];
        }
        182 => {
            b.hundred_hands = b.hundred_hands.saturating_add(v);
            return false;
        }
        471 => {
            b.more.double_melee_round[0] = b.more.double_melee_round[0].saturating_add(v);
            b.more.double_melee_round[1] = b.more.double_melee_round[1].saturating_add(limit);
            return false;
        }
        266 => {
            extra(&mut b.extra_attack_chance);
            return false;
        }
        498 => {
            extra(&mut b.extra_attack_chance_primary);
            return false;
        }
        499 => {
            extra(&mut b.extra_attack_chance_secondary);
            return false;
        }
        _ => return false,
    }
    true
}

pub(crate) fn apply_spell_bonus(b: &mut StatBonuses, m: &BonusMob, fx: &Fx) {
    if fx.additive && additive_worn(b, fx) {
        return;
    }
    let (v, limit) = (fx.value, fx.limit);
    match fx.id {
        0 => {
            // a positive CurrentHP in a buff is a regeneration
            if v > 0 {
                b.hp_regen = b.hp_regen.saturating_add(i64::from(v));
            }
        }
        189 => b.endurance_regen = b.endurance_regen.saturating_add(i64::from(v)),
        1 | 416 => b.ac = b.ac.saturating_add(v),
        2 => b.atk = b.atk.saturating_add(v),
        4 => b.str = b.str.saturating_add(v),
        5 => b.dex = b.dex.saturating_add(v),
        6 => b.agi = b.agi.saturating_add(v),
        7 => b.sta = b.sta.saturating_add(v),
        8 => b.int = b.int.saturating_add(v),
        9 => b.wis = b.wis.saturating_add(v),
        10 => {
            if fx.base != 0 {
                b.cha = b.cha.saturating_add(v);
            }
        }
        159 => {
            for s in [
                &mut b.str, &mut b.dex, &mut b.agi, &mut b.sta, &mut b.int, &mut b.wis, &mut b.cha,
            ] {
                *s = s.saturating_add(v);
            }
        }
        46 => b.fr = b.fr.saturating_add(v),
        47 => b.cr = b.cr.saturating_add(v),
        48 => b.pr = b.pr.saturating_add(v),
        49 => b.dr = b.dr.saturating_add(v),
        50 => b.mr = b.mr.saturating_add(v),
        370 => b.corrup = b.corrup.saturating_add(v),
        111 => {
            for s in [&mut b.mr, &mut b.dr, &mut b.pr, &mut b.cr, &mut b.fr] {
                *s = s.saturating_add(v);
            }
        }
        69 => b.flat_max_hp_change = b.flat_max_hp_change.saturating_add(i64::from(v)),
        97 => b.mana = b.mana.saturating_add(i64::from(v)),
        190 => b.endurance = b.endurance.saturating_add(i64::from(v)),
        214 => b.percent_max_hp_change = b.percent_max_hp_change.saturating_add(i64::from(v)),
        262 => {
            // RaiseStatCap: the limit value names the stat or the resist
            let cap = match limit {
                0 => &mut b.str_cap_mod,
                1 => &mut b.sta_cap_mod,
                2 => &mut b.agi_cap_mod,
                3 => &mut b.dex_cap_mod,
                4 => &mut b.wis_cap_mod,
                5 => &mut b.int_cap_mod,
                6 => &mut b.cha_cap_mod,
                7 => &mut b.mr_cap_mod,
                8 => &mut b.cr_cap_mod,
                9 => &mut b.fr_cap_mod,
                10 => &mut b.pr_cap_mod,
                11 => &mut b.dr_cap_mod,
                12 => &mut b.corrup_cap_mod,
                _ => return,
            };
            *cap = cap.saturating_add(v);
        }
        11 => {
            if v - 100 > 0 {
                // haste; a slowed mob takes none
                if b.haste >= 0 && v - 100 > b.haste {
                    b.haste = v - 100;
                }
            } else if v - 100 < 0 {
                let real = slow(-(100 - v), m.slow_mitigation);
                if real < b.haste {
                    b.haste = real;
                }
            }
        }
        98 => {
            if v - 100 > 0 {
                if b.hastetype2 >= 0 && v - 100 > b.hastetype2 {
                    b.hastetype2 = v - 100;
                }
            } else if v - 100 < 0 {
                let real = slow(-(100 - v), m.slow_mitigation);
                if real < b.hastetype2 {
                    b.hastetype2 = real;
                }
            }
        }
        119 => {
            if v < 0 {
                let v = slow(v, m.slow_mitigation);
                if v < b.hastetype3 {
                    b.hastetype3 = v;
                }
            } else if v > b.hastetype3 {
                b.hastetype3 = v;
            }
        }
        371 => {
            // an immune mob keeps the icon but not the effect
            if m.slow_immune {
                return;
            }
            let v = v.saturating_abs();
            if v > 0 && v > b.inhibitmelee {
                let v = slow(v, m.slow_mitigation);
                if v > b.inhibitmelee {
                    b.inhibitmelee = v;
                }
            }
        }
        // Invisibility, Invisibility2: the level is capped, the best wins
        12 | 314 => b.invisibility = b.invisibility.max(v.min(MAX_INVISIBILITY_LEVEL)),
        28 | 315 => b.invisibility_verse_undead = b.invisibility_verse_undead.max(v),
        29 | 316 => {
            b.invisibility_verse_animal = b
                .invisibility_verse_animal
                .max(v.min(MAX_INVISIBILITY_LEVEL))
        }
        94 => b.negate_if_combat = true,
        382 => b.negate_effects = true,
        441 => b.distance_removal = true,
        337 => b.xp_rate_mod = b.xp_rate_mod.max(v),
        353 => b.aura_slots = b.aura_slots.max(v),
        // Base2 = spell to fire, base1 = chance, max = minimum level of the kill
        360 => {
            if let Some(e) = (0..36).step_by(3).find(|&e| b.spell_on_kill[e] == 0) {
                b.spell_on_kill[e..e + 3].copy_from_slice(&[limit, v, fx.max]);
            }
        }
        // kept: a buff stores (limit, base); the AA and item forms store (base, limit)
        361 => {
            if let Some(e) = (0..24).step_by(2).find(|&e| b.spell_on_death[e] == 0) {
                b.spell_on_death[e..e + 2].copy_from_slice(&[limit, v]);
            }
        }
        232 => {
            if b.divine_save_chance[0] < v {
                b.divine_save_chance = [v, limit];
            }
        }
        150 => {
            if b.death_save[0] < v {
                b.death_save = [v, fx.slot, limit, fx.max];
            }
        }
        328 => b.delay_death = b.delay_death.saturating_add(v),
        446 => b.a_stacker = [1, v],
        447 => b.b_stacker = [1, v],
        448 => b.c_stacker = [1, v],
        449 => b.d_stacker = [1, v],
        352 => b.trap_slots = b.trap_slots.max(v),
        13 => b.see_invis = b.see_invis.max(v.min(MAX_INVISIBILITY_LEVEL)),
        24 => b.endurance_reduction = b.endurance_reduction.saturating_add(i64::from(v)),
        // ChangeFrenzyRad and Harmony: the smallest range wins, a target above the level limit takes none
        30 | 86 if fx.max != 0 && m.level > fx.max => {}
        30 => {
            if b.aggro_range == -1.0 || (v as f32) < b.aggro_range {
                b.aggro_range = v as f32;
            }
        }
        86 => {
            if b.assist_range == -1.0 || (v as f32) < b.assist_range {
                b.assist_range = v as f32;
            }
        }
        // Reflect: chance, resistance modifier (limit) and damage effectiveness (max) of the best chance
        158 => {
            if b.reflect[0] < v {
                b.reflect = [v, limit, fx.max];
            }
        }
        // SkillProcAttempt / SkillProcSuccess: each spell takes one of MAX_SKILL_PROCS slots once
        427 | 429 if fx.spell != 0 => {
            let slots = if fx.id == 427 {
                &mut b.skill_proc
            } else {
                &mut b.skill_proc_success
            };
            let id = u32::from(fx.spell);
            for slot in slots.iter_mut() {
                if *slot == id {
                    break;
                }
                if *slot == 0 {
                    *slot = id;
                    break;
                }
            }
        }
        110 => b.increase_archery = b.increase_archery.saturating_add(v),
        102 => b.fearless = true,
        181 => b.resist_fear_chance = b.resist_fear_chance.saturating_add(v),
        180 => b.resist_spell_chance = b.resist_spell_chance.saturating_add(v),
        169 => {
            if let Some(s) = skill_slot(limit) {
                worst_else_best(&mut b.critical_hit_chance[s], v);
            }
        }
        171 => worst_else_best(&mut b.cripp_blow_chance, v),
        172 => worst_else_best(&mut b.avoid_melee_chance_effect, v),
        173 => worst_else_best(&mut b.riposte_chance, v),
        174 => worst_then_best(&mut b.dodge_chance, v),
        175 => worst_then_best(&mut b.parry_chance, v),
        176 => worst_then_best(&mut b.dual_wield_chance, v),
        177 => worst_then_best(&mut b.double_attack_chance, v),
        364 => worst_then_best(&mut b.triple_attack_chance, v),
        184 => {
            if let Some(s) = skill_slot(limit) {
                hit_slot(&mut b.hit_chance_effect[s], v);
            }
        }
        216 => {
            if limit <= HIGHEST_SKILL as i32 {
                hit_slot(&mut b.accuracy[ALL_SKILLS], v);
            }
        }
        45 => b.vampirism = b.vampirism.saturating_add(v),
        178 => worst_else_best(&mut b.melee_lifetap, v),
        200 => worst_then_best(&mut b.proc_chance_spa, v),
        250 => b.spell_proc_chance = b.spell_proc_chance.saturating_add(v),
        279 => b.flurry_chance = b.flurry_chance.saturating_add(v),
        // AllInstrumentMod: the best of the five; AddSingingMod: one of them
        179 => {
            for m in [
                &mut b.singing_mod,
                &mut b.brass_mod,
                &mut b.percussion_mod,
                &mut b.wind_mod,
                &mut b.stringed_mod,
            ] {
                *m = (*m).max(v);
            }
        }
        260 => add_singing_mod(b, limit, v),
        118 => b.amplification += v,
        261 => b.song_mod_cap += v,
        // HPToMana: the lowest ratio wins (a lower one is more favorable)
        324 => {
            if b.more.hp_to_mana_convert == 0
                || i64::from(b.more.hp_to_mana_convert) >= i64::from(v)
            {
                b.more.hp_to_mana_convert = fx.base as u32;
            }
        }
        // Metabolism adds up; Hunger (Song of Sustenance) is a flag
        233 => b.more.metabolism = b.more.metabolism.saturating_add(v),
        115 => b.hunger = true,
        266 => best_extra_attack(&mut b.extra_attack_chance, v, limit),
        498 => best_extra_attack(&mut b.extra_attack_chance_primary, v, limit),
        499 => best_extra_attack(&mut b.extra_attack_chance_secondary, v, limit),
        182 => {
            // Hundred Hands: the strongest increase or decrease of the weapon delay
            if (v > 0 && v > b.hundred_hands) || (v < 0 && v < b.hundred_hands) {
                b.hundred_hands = v;
            }
        }
        114 => b.hatemod = b.hatemod.saturating_add(v),
        168 => b.melee_mitigation_effect = b.melee_mitigation_effect.saturating_add(v),
        185 | 459 | 482 | 186 => {
            // the strongest per direction: a negative value only replaces a lower one, a positive a higher
            let arr = match fx.id {
                185 => &mut b.damage_modifier,
                459 => &mut b.damage_modifier2,
                482 => &mut b.damage_modifier3,
                _ => &mut b.min_damage_modifier,
            };
            if let Some(s) = skill_slot(limit)
                && ((v < 0 && arr[s] > v) || (v > 0 && arr[s] < v))
            {
                arr[s] = v;
            }
        }
        220 | 418 | 197 => {
            let arr = match fx.id {
                220 => &mut b.skill_damage_amount,
                418 => &mut b.skill_damage_amount2,
                _ => &mut b.skill_dmg_taken,
            };
            if let Some(s) = skill_slot(limit) {
                arr[s] = arr[s].saturating_add(v);
            }
        }
        188 => worst_else_best(&mut b.increase_block_chance, v),
        320 => b.shield_block = b.shield_block.saturating_add(v),
        222 => b.block_behind = b.block_behind.saturating_add(v),
        405 => b.two_hand_blunt_block = b.two_hand_blunt_block.saturating_add(v),
        196 | 292 => b.strike_through = b.strike_through.saturating_add(v),
        225 => b.give_double_attack = b.give_double_attack.saturating_add(v as u32),
        330 => {
            if let Some(s) = skill_slot(limit) {
                b.crit_dmg_mod[s] = b.crit_dmg_mod[s].saturating_add(v);
            }
        }
        496 => {
            if let Some(s) = skill_slot(limit) {
                let cur = &mut b.crit_dmg_mod_no_stack[s];
                if (v < 0 && *cur > v) || (v > 0 && *cur < v) {
                    *cur = v;
                }
            }
        }
        219 => {
            if b.slay_undead[0] < v {
                b.slay_undead = [v, limit];
            }
        }
        // HeadShot / Assassinate: base = chance, limit = damage; their levels: base = max level, limit = chance bonus
        217 => {
            if (b.more.head_shot[1] as i64) < i64::from(limit) {
                b.more.head_shot = [v as u32, limit as u32];
            }
        }
        439 => {
            if (b.more.assassinate[1] as i64) < i64::from(limit) {
                b.more.assassinate = [v as u32, limit as u32];
            }
        }
        346 => {
            if i32::from(b.more.hs_level[0]) < v {
                b.more.hs_level = [v as u8, limit as u8];
            }
        }
        345 => {
            if i32::from(b.more.assassinate_level[0]) < v {
                b.more.assassinate_level = [v as u8, limit as u8];
            }
        }
        301 => {
            b.more.archery_damage_modifier = b.more.archery_damage_modifier.wrapping_add(v as u32)
        }
        349 => b.more.shield_equip_dmg_mod = b.more.shield_equip_dmg_mod.wrapping_add(v),
        317 => b.more.item_hp_regen_cap = b.more.item_hp_regen_cap.wrapping_add(v),
        318 => b.more.item_mana_regen_cap = b.more.item_mana_regen_cap.wrapping_add(v as u32),
        489 => b.more.item_endurance_regen_cap = b.more.item_endurance_regen_cap.wrapping_add(v),
        341 => b.more.item_atk_cap = b.more.item_atk_cap.wrapping_add(v),
        471 => {
            if b.more.double_melee_round[0] < v {
                b.more.double_melee_round = [v, limit];
            }
        }
        271 => b.more.base_movement_speed = b.more.base_movement_speed.wrapping_add(v as i8),
        290 => b.more.increase_run_speed_cap = b.more.increase_run_speed_cap.wrapping_add(v as u8),
        // SE_MovementSpeed as an item or AA bonus (the buff walk keeps its own slow/fast pair)
        244 => b.more.root_break_chance = b.more.root_break_chance.wrapping_add(v),
        3 => b.more.movementspeed = b.more.movementspeed.wrapping_add(v),
        // SE_ImprovedTaunt: [max level, aggro modifier (limit value), buff slot]; the highest max level wins
        444 => {
            if b.more.improved_taunt[0] < v {
                b.more.improved_taunt = [v, limit, fx.slot];
            }
        }
        253 => b.more.frontal_backstab_min_dmg = true,
        221 => b.more.packrat = b.more.packrat.wrapping_add(v as i8),
        // SPA 503 to 506: slot 0 behind, 1 front (the limit value); the modifier keeps the strongest, the amount adds
        503 | 505 => {
            if (0..2).contains(&limit) {
                let cur = if fx.id == 503 {
                    &mut b.more.melee_damage_position_mod[limit as usize]
                } else {
                    &mut b.more.damage_taken_position_mod[limit as usize]
                };
                if (v < 0 && *cur > v) || (v > 0 && *cur < v) {
                    *cur = v;
                }
            }
        }
        504 | 506 => {
            if (0..2).contains(&limit) {
                let cur = if fx.id == 504 {
                    &mut b.more.melee_damage_position_amt[limit as usize]
                } else {
                    &mut b.more.damage_taken_position_amt[limit as usize]
                };
                *cur = cur.wrapping_add(v);
            }
        }
        // SE_Shield_Target: [mitigation percent, buff slot]
        463 => {
            if b.more.shield_target_spa[0] < v {
                b.more.shield_target_spa = [v, fx.slot];
            }
        }
        312 => b.more.sanctuary = true,
        249 => b.more.secondary_dmg_inc = true,
        342 => b.more.immune_to_flee = true,
        112 => b.more.adjusted_casting_skill = b.more.adjusted_casting_skill.wrapping_add(v),
        117 => b.more.magic_weapon = true,
        123 => b.more.screech = v as i8,
        229 => b.more.persistant_casting = b.more.persistant_casting.wrapping_add(v as u32),
        270 => b.more.song_range = b.more.song_range.wrapping_add(v),
        237 => b.more.give_pet_group_target = true,
        195 => {
            if b.more.stun_resist < v {
                b.more.stun_resist = v;
            }
        }
        231 => b.more.stun_bash_chance = b.more.stun_bash_chance.wrapping_add(v as i8),
        293 => b.more.frontal_stun_resist = b.more.frontal_stun_resist.wrapping_add(v as u8),
        278 => {
            // base1 = chance, base2 = damage
            if b.finishing_blow[1] < limit {
                b.finishing_blow = [v, limit];
            }
        }
        440 => {
            if (b.finishing_blow_lvl[0] as i64) < i64::from(v) {
                b.finishing_blow_lvl = [v as u32, limit as u32];
            }
        }
        238 => b.illusion_persistence = v,
        212 => b.frenzied_devastation = b.frenzied_devastation.saturating_add(limit),
        378 => {
            // SEResist: pairs of (effect id, chance), at most 12 pairs
            for e in (0..b.se_resist.len()).step_by(2) {
                if b.se_resist[e + 1] == 0 || (b.se_resist[e] == limit && b.se_resist[e + 1] < v) {
                    b.se_resist[e] = limit;
                    b.se_resist[e + 1] = v;
                    break;
                }
            }
        }
        408 => resource_cap(&mut b.hp_perc_cap, v, limit),
        409 => resource_cap(&mut b.mana_perc_cap, v, limit),
        410 => resource_cap(&mut b.end_perc_cap, v, limit),
        // the skill-damage family has no field here yet
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    /// The buff walk computes a value only for the ids `handles` names: every id `apply_spell_bonus` changes the
    /// bonuses for has to be one of them, or its buffs would never reach it (the audit of the dispatch lists).
    #[test]
    fn every_effect_the_bonus_table_applies_is_walked() {
        let mut missing = vec![];
        for id in 0..600 {
            let mut b = StatBonuses::default();
            let fx = Fx {
                id,
                value: 7,
                limit: 1,
                base: 7,
                max: 7,
                spell: 1,
                slot: 1,
                additive: false,
            };
            apply_spell_bonus(&mut b, &BonusMob::default(), &fx);
            // SE 3 is summed by the buff walk itself (`speed`), its table arm is for AA and item bonuses
            if id != 3
                && format!("{b:?}") != format!("{:?}", StatBonuses::default())
                && !handles(id)
            {
                missing.push(id);
            }
        }
        assert_eq!(missing, Vec::<i32>::new());
    }

    use super::*;

    fn fx(id: i32, value: i32, limit: i32) -> Fx {
        Fx {
            id,
            value,
            limit,
            base: value,
            ..Default::default()
        }
    }
    fn mob() -> BonusMob {
        BonusMob::default()
    }

    #[test]
    fn the_finishing_and_archery_effects_fold_into_the_bonuses() {
        let mut b = StatBonuses::default();
        // HeadShot: the bigger damage wins with its chance; its level keeps the chance bonus
        apply_spell_bonus(&mut b, &mob(), &fx(217, 5, 1000));
        apply_spell_bonus(&mut b, &mob(), &fx(217, 9, 500));
        apply_spell_bonus(&mut b, &mob(), &fx(346, 55, 20));
        apply_spell_bonus(&mut b, &mob(), &fx(439, 7, 32000));
        apply_spell_bonus(&mut b, &mob(), &fx(345, 60, 10));
        apply_spell_bonus(&mut b, &mob(), &fx(301, 10, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(301, 15, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(349, 20, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(271, 10, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(290, 5, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(290, 7, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(317, 4, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(471, 30, 12));
        assert_eq!(
            (b.more.item_hp_regen_cap, b.more.double_melee_round),
            (4, [30, 12])
        );
        apply_spell_bonus(&mut b, &mob(), &fx(253, 1, 0));
        assert_eq!(b.more.head_shot, [5, 1000]);
        assert_eq!(b.more.hs_level, [55, 20]);
        assert_eq!(b.more.assassinate, [7, 32000]);
        assert_eq!(b.more.assassinate_level, [60, 10]);
        assert_eq!(b.more.archery_damage_modifier, 25);
        assert_eq!(b.more.shield_equip_dmg_mod, 20);
        assert_eq!(
            (b.more.base_movement_speed, b.more.increase_run_speed_cap),
            (10, 12)
        );
        assert!(b.more.frontal_backstab_min_dmg);
        negate_spell_bonus(&mut b, 217);
        negate_spell_bonus(&mut b, 253);
        assert_eq!(b.more.head_shot, [0, 0]);
        assert!(!b.more.frontal_backstab_min_dmg);
        assert!(handles(439) && handles(349));
    }

    #[test]
    fn the_casting_song_and_pet_effects_fold_into_the_bonuses() {
        let mut b = StatBonuses::default();
        for (id, v) in [
            (112, 3),
            (112, 2),
            (117, 1),
            (123, 1),
            (229, 20),
            (270, 10),
            (237, 1),
        ] {
            apply_spell_bonus(&mut b, &mob(), &fx(id, v, 0));
            assert!(handles(id));
        }
        assert_eq!(b.more.adjusted_casting_skill, 5);
        assert!(b.more.magic_weapon && b.more.give_pet_group_target);
        assert_eq!(
            (b.more.screech, b.more.persistant_casting, b.more.song_range),
            (1, 20, 10)
        );
        for id in [112, 229, 270, 237] {
            negate_spell_bonus(&mut b, id);
        }
        assert_eq!(b.more.adjusted_casting_skill, 0);
        assert_eq!((b.more.persistant_casting, b.more.song_range), (0, 0));
        assert!(!b.more.give_pet_group_target);
    }

    #[test]
    fn haste_best_wins_and_a_slow_blocks_it() {
        let mut b = StatBonuses::default();
        apply_spell_bonus(&mut b, &mob(), &fx(11, 130, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(11, 150, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(11, 120, 0));
        assert_eq!(b.haste, 50);
        // a 60% slow (value 40) with 50% mitigation: -60 + 30
        let m = BonusMob {
            slow_mitigation: 50,
            ..Default::default()
        };
        let mut b = StatBonuses::default();
        apply_spell_bonus(&mut b, &m, &fx(11, 40, 0));
        assert_eq!(b.haste, -30);
        apply_spell_bonus(&mut b, &m, &fx(11, 200, 0));
        assert_eq!(b.haste, -30, "no haste while slowed");
    }

    #[test]
    fn inhibit_melee_ignores_slow_immune_and_flips_negative() {
        let mut b = StatBonuses::default();
        apply_spell_bonus(&mut b, &mob(), &fx(371, -20, 0));
        assert_eq!(b.inhibitmelee, 20);
        let mut b = StatBonuses::default();
        let m = BonusMob {
            slow_immune: true,
            ..Default::default()
        };
        apply_spell_bonus(&mut b, &m, &fx(371, 20, 0));
        assert_eq!(b.inhibitmelee, 0);
    }

    #[test]
    fn additive_worn_effects_stack_instead_of_the_best_winning() {
        let mut b = StatBonuses::default();
        for _ in 0..3 {
            let mut f = fx(158, 40, 0);
            f.additive = true;
            apply_spell_bonus(&mut b, &mob(), &f);
        }
        assert_eq!(b.reflect[0], 120);
        // not additive: the best wins
        let mut b2 = StatBonuses::default();
        for _ in 0..3 {
            apply_spell_bonus(&mut b2, &mob(), &fx(158, 40, 0));
        }
        assert_eq!(b2.reflect[0], 40);
        // the extra attack effects add and then also take the best-wins test
        let mut b3 = StatBonuses::default();
        for _ in 0..2 {
            let mut f = fx(266, 10, 2);
            f.additive = true;
            apply_spell_bonus(&mut b3, &mob(), &f);
        }
        assert_eq!(b3.extra_attack_chance, [20, 2]);
        // Double_Melee_Round adds chance and damage mod, then also the best-wins test
        let mut b5 = StatBonuses::default();
        for _ in 0..2 {
            let mut f = fx(471, 10, 20);
            f.additive = true;
            apply_spell_bonus(&mut b5, &mob(), &f);
        }
        assert_eq!(b5.more.double_melee_round, [20, 40]);
        // MeleeLifetap adds the base value
        let mut b4 = StatBonuses::default();
        let mut f = fx(178, 5, 0);
        f.additive = true;
        f.base = 7;
        apply_spell_bonus(&mut b4, &mob(), &f);
        assert_eq!(b4.melee_lifetap, 7);
    }

    #[test]
    fn dodge_runs_the_best_test_after_the_worst_one() {
        let mut b = StatBonuses::default();
        apply_spell_bonus(&mut b, &mob(), &fx(174, -10, 0));
        assert_eq!(b.dodge_chance, -10);
        apply_spell_bonus(&mut b, &mob(), &fx(174, 15, 0));
        assert_eq!(b.dodge_chance, 15);
        // riposte: the else-if chain, a negative then a positive
        apply_spell_bonus(&mut b, &mob(), &fx(173, -5, 0));
        assert_eq!(b.riposte_chance, -5);
        apply_spell_bonus(&mut b, &mob(), &fx(173, 7, 0));
        assert_eq!(b.riposte_chance, 7);
    }

    #[test]
    fn skill_arrays_and_bad_limits() {
        let mut b = StatBonuses::default();
        apply_spell_bonus(&mut b, &mob(), &fx(169, 30, -1));
        apply_spell_bonus(&mut b, &mob(), &fx(169, 20, 7));
        apply_spell_bonus(&mut b, &mob(), &fx(169, 99, 200));
        apply_spell_bonus(&mut b, &mob(), &fx(169, 99, -5));
        assert_eq!(b.critical_hit_chance[ALL_SKILLS], 30);
        assert_eq!(b.critical_hit_chance[7], 20);
        assert_eq!(b.critical_hit_chance.iter().sum::<i32>(), 50);
        apply_spell_bonus(&mut b, &mob(), &fx(330, 10, -1));
        apply_spell_bonus(&mut b, &mob(), &fx(330, 5, -1));
        assert_eq!(b.crit_dmg_mod[ALL_SKILLS], 15);
    }

    #[test]
    fn stats_resists_caps() {
        let mut b = StatBonuses::default();
        apply_spell_bonus(&mut b, &mob(), &fx(159, 5, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(111, 10, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(46, 3, 0));
        assert_eq!((b.str, b.cha, b.mr, b.fr), (5, 5, 10, 13));
        let mut c = fx(10, 4, 0);
        c.base = 0; // a CHA slot with a zero base adds nothing
        apply_spell_bonus(&mut b, &mob(), &c);
        assert_eq!(b.cha, 5);
        apply_spell_bonus(&mut b, &mob(), &fx(408, 50, 100));
        apply_spell_bonus(&mut b, &mob(), &fx(408, 70, 200));
        apply_spell_bonus(&mut b, &mob(), &fx(408, 30, 300));
        assert_eq!(b.hp_perc_cap, [30, 300]);
        apply_spell_bonus(&mut b, &mob(), &fx(262, 7, 3));
        assert_eq!(b.dex_cap_mod, 7);
    }

    #[test]
    fn regen_effects() {
        let mut b = StatBonuses::default();
        apply_spell_bonus(&mut b, &mob(), &fx(0, 5, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(0, -9, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(189, 3, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(189, -1, 0));
        assert_eq!((b.hp_regen, b.endurance_regen), (5, 2));
    }

    #[test]
    fn se_resist_pairs_fill_in_order() {
        let mut b = StatBonuses::default();
        apply_spell_bonus(&mut b, &mob(), &fx(378, 20, 22));
        apply_spell_bonus(&mut b, &mob(), &fx(378, 30, 23));
        apply_spell_bonus(&mut b, &mob(), &fx(378, 40, 22));
        assert_eq!(&b.se_resist[..4], &[22, 40, 23, 30]);
    }

    #[test]
    fn range_reflect_invisibility_stamina_and_skill_procs() {
        let mut b = StatBonuses::default();
        // Harmony and Change Frenzy Radius: the smallest range wins, a target above the max level takes none
        let m = BonusMob {
            level: 30,
            ..Default::default()
        };
        let mut f = fx(86, 60, 0);
        apply_spell_bonus(&mut b, &m, &f);
        f.value = 40;
        apply_spell_bonus(&mut b, &m, &f);
        f.value = 50;
        apply_spell_bonus(&mut b, &m, &f);
        assert_eq!(b.assist_range, 40.0);
        f.value = 5;
        f.max = 20;
        apply_spell_bonus(&mut b, &m, &f);
        assert_eq!(b.assist_range, 40.0);
        f.id = 30;
        f.max = 0;
        apply_spell_bonus(&mut b, &m, &f);
        assert_eq!((b.aggro_range, b.assist_range), (5.0, 40.0));
        // Reflect: the best chance brings its resist modifier and effectiveness
        let mut r = fx(158, 20, 5);
        r.max = 50;
        apply_spell_bonus(&mut b, &mob(), &r);
        let mut weaker = fx(158, 10, 9);
        weaker.max = 99;
        apply_spell_bonus(&mut b, &mob(), &weaker);
        assert_eq!(b.reflect, [20, 5, 50]);
        // invisibility levels are capped at 254, undead invisibility is not
        apply_spell_bonus(&mut b, &mob(), &fx(12, 300, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(314, 3, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(28, 300, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(316, 7, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(13, 2, 0));
        assert_eq!(
            (
                b.invisibility,
                b.invisibility_verse_undead,
                b.invisibility_verse_animal,
                b.see_invis
            ),
            (254, 300, 7, 2)
        );
        apply_spell_bonus(&mut b, &mob(), &fx(24, 5, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(24, 3, 0));
        assert_eq!(b.endurance_reduction, 8);
        // a spell takes one skill proc slot once, each kind apart
        let mut p = fx(427, 1, 0);
        p.spell = 100;
        apply_spell_bonus(&mut b, &mob(), &p);
        apply_spell_bonus(&mut b, &mob(), &p);
        p.spell = 101;
        apply_spell_bonus(&mut b, &mob(), &p);
        p.id = 429;
        apply_spell_bonus(&mut b, &mob(), &p);
        assert_eq!(b.skill_proc, [100, 101, 0, 0]);
        assert_eq!(b.skill_proc_success, [101, 0, 0, 0]);
    }

    /// The extra attack effects keep the strongest chance with its number of attacks (a limit of 0 is one).
    #[test]
    fn extra_attack_chances_keep_the_strongest() {
        let mut b = StatBonuses::default();
        apply_spell_bonus(&mut b, &mob(), &fx(266, 10, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(266, 5, 3));
        assert_eq!(b.extra_attack_chance, [10, 1]);
        apply_spell_bonus(&mut b, &mob(), &fx(266, 20, 2));
        assert_eq!(b.extra_attack_chance, [20, 2]);
        apply_spell_bonus(&mut b, &mob(), &fx(498, 7, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(499, 9, 4));
        assert_eq!(b.extra_attack_chance_primary, [7, 1]);
        assert_eq!(b.extra_attack_chance_secondary, [9, 4]);
    }

    /// The instrument effects: AllInstrumentMod raises every instrument to its best value, AddSingingMod adds to
    /// the instrument of its item type, Amplification and the song cap add up.
    #[test]
    fn instrument_mod_effects() {
        let mut b = StatBonuses::default();
        apply_spell_bonus(&mut b, &mob(), &fx(179, 20, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(179, 15, 0));
        assert_eq!(
            [
                b.singing_mod,
                b.brass_mod,
                b.percussion_mod,
                b.wind_mod,
                b.stringed_mod
            ],
            [20; 5]
        );
        apply_spell_bonus(&mut b, &mob(), &fx(260, 4, 26));
        apply_spell_bonus(&mut b, &mob(), &fx(260, 4, 99));
        assert_eq!((b.percussion_mod, b.wind_mod), (24, 20));
        apply_spell_bonus(&mut b, &mob(), &fx(118, 5, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(118, 5, 0));
        apply_spell_bonus(&mut b, &mob(), &fx(261, 30, 0));
        assert_eq!((b.amplification, b.song_mod_cap), (10, 30));
    }
}
