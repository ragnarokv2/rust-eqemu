//! `Mob::ApplySpellsBonuses` (bonuses.cpp) for the `StatBonuses` fields the ported formulas read: one effect of
//! one buff (or of an `npc_spells_effects` row) folded into the mob's spell bonuses. `AdditiveWornBonus` is the
//! worn-item path and never set for a buff. Kept C++ quirks: the Dodge / Parry / DualWield / DoubleAttack /
//! TripleAttack / ProcChance rules run the "bigger wins" test after the "most negative wins" one (an `if`, not
//! an `else if`), and Accuracy always writes the all-skills slot.

use eq_formulas::{
    StatBonuses,
    mob::{ALL_SKILLS, HIGHEST_SKILL},
};

/// One spell effect slot with its resolved value (`CalcSpellEffectValue`).
pub(crate) struct Fx {
    pub id: i32,
    pub value: i32,
    pub limit: i32,
    pub base: i32,
}

/// What `ApplySpellsBonuses` reads from the mob itself.
pub(crate) struct BonusMob {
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
            | 24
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

pub(crate) fn apply_spell_bonus(b: &mut StatBonuses, m: &BonusMob, fx: &Fx) {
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
            // RaiseStatCap: the limit value names the stat (the resist caps are not carried)
            let cap = match limit {
                0 => &mut b.str_cap_mod,
                1 => &mut b.sta_cap_mod,
                2 => &mut b.agi_cap_mod,
                3 => &mut b.dex_cap_mod,
                4 => &mut b.wis_cap_mod,
                5 => &mut b.int_cap_mod,
                6 => &mut b.cha_cap_mod,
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
        279 => b.flurry_chance = b.flurry_chance.saturating_add(v),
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
        // StunResist (195) and the skill-damage family have no field here yet
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(id: i32, value: i32, limit: i32) -> Fx {
        Fx {
            id,
            value,
            limit,
            base: value,
        }
    }
    fn mob() -> BonusMob {
        BonusMob {
            slow_mitigation: 0,
            slow_immune: false,
        }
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
            slow_immune: false,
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
            slow_mitigation: 0,
            slow_immune: true,
        };
        apply_spell_bonus(&mut b, &m, &fx(371, 20, 0));
        assert_eq!(b.inhibitmelee, 0);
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
}
