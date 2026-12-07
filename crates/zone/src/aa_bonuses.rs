//! `Mob::ApplyAABonuses` (bonuses.cpp): one effect of an AA rank folded into the client's `aabonuses` for the
//! `StatBonuses` fields the ported formulas read. Almost every case is `field += base_value`; the exceptions
//! (strongest wins, skill indexed, limit value used) follow the C++. Effects without a field here are read
//! straight from the ranks by `Server::aa_effect_sum`.

use eq_formulas::{
    StatBonuses,
    mob::{ALL_SKILLS, HIGHEST_SKILL},
};

/// `limit_value > HIGHEST_SKILL` ends the case; -1 is "all skills".
fn skill_slot(limit: i32) -> Option<usize> {
    if limit > HIGHEST_SKILL as i32 {
        None
    } else if limit == -1 {
        Some(ALL_SKILLS)
    } else {
        usize::try_from(limit).ok()
    }
}

/// `if (v < 0 && cur > v) cur = v; else if (v > 0 && cur < v) cur = v;`
fn strongest(cur: &mut i32, v: i32) {
    if (v < 0 && *cur > v) || (v > 0 && *cur < v) {
        *cur = v;
    }
}

/// `if (v < 0 && cur > v) cur = v; else if (cur < v) cur = v;`
fn strongest_either(cur: &mut i32, v: i32) {
    if (v < 0 && *cur > v) || *cur < v {
        *cur = v;
    }
}

pub(crate) fn apply_aa_bonus(b: &mut StatBonuses, effect: i32, v: i32, limit: i32) {
    let add = |f: &mut i32| *f = f.wrapping_add(v);
    match effect {
        1 | 416 => add(&mut b.ac),
        // SE_SecondaryDmgInc (Sinister Strikes)
        // SPA 503 to 506: slot 0 behind, 1 front (the limit value); the modifier keeps the strongest, the amount adds
        503 | 505 => {
            if (0..2).contains(&limit) {
                let cur = if effect == 503 {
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
                let cur = if effect == 504 {
                    &mut b.more.melee_damage_position_amt[limit as usize]
                } else {
                    &mut b.more.damage_taken_position_amt[limit as usize]
                };
                *cur = cur.wrapping_add(v);
            }
        }
        249 => b.more.secondary_dmg_inc = true,
        112 => b.more.adjusted_casting_skill = b.more.adjusted_casting_skill.wrapping_add(v),
        229 => b.more.persistant_casting = b.more.persistant_casting.wrapping_add(v as u32),
        270 => b.more.song_range = b.more.song_range.wrapping_add(v),
        237 => b.more.give_pet_group_target = true,
        2 => add(&mut b.atk),
        15 => b.more.mana_regen = b.more.mana_regen.wrapping_add(i64::from(v)),
        0 => b.hp_regen = b.hp_regen.wrapping_add(i64::from(v)),
        189 => b.endurance_regen = b.endurance_regen.wrapping_add(i64::from(v)),
        4 => add(&mut b.str),
        5 => add(&mut b.dex),
        6 => add(&mut b.agi),
        7 => add(&mut b.sta),
        8 => add(&mut b.int),
        9 => add(&mut b.wis),
        // IsBlankSpellEffect: CHA with no base value is skipped
        10 if v != 0 => add(&mut b.cha),
        46 => add(&mut b.fr),
        47 => add(&mut b.cr),
        48 => add(&mut b.pr),
        49 => add(&mut b.dr),
        50 => add(&mut b.mr),
        370 => add(&mut b.corrup),
        69 => b.flat_max_hp_change += i64::from(v),
        97 => b.mana += i64::from(v),
        190 => b.endurance += i64::from(v),
        214 => b.percent_max_hp_change += i64::from(v),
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
            *cap += v;
        }
        // SeeInvis: the best level; Reflect: the best chance with its resist modifier
        13 => {
            b.see_invis = b
                .see_invis
                .max(v.min(crate::spell_bonuses::MAX_INVISIBILITY_LEVEL))
        }
        158 => {
            if b.reflect[0] < v {
                b.reflect[0] = v;
            }
            if b.reflect[1] < limit {
                b.reflect[1] = limit;
            }
        }
        // ProcOnKillShot: the minimum level (-1: the owner's level - 15, "non-trivial", taken by the user)
        360 => {
            if let Some(i) = (0..36).step_by(3).find(|&i| {
                b.spell_on_kill[i] == 0
                    || (b.spell_on_kill[i] == limit && b.spell_on_kill[i + 1] < v)
            }) {
                b.spell_on_kill[i..i + 3].copy_from_slice(&[limit, v, -1]);
            }
        }
        361 => {
            if let Some(i) = (0..24).step_by(2).find(|&i| b.spell_on_death[i] == 0) {
                b.spell_on_death[i..i + 2].copy_from_slice(&[v, limit]);
            }
        }
        // DivineSave: the best chance with its trigger spell
        232 => {
            if b.divine_save_chance[0] < v {
                b.divine_save_chance = [v, limit];
            }
        }
        328 => b.delay_death = b.delay_death.wrapping_add(v),
        102 => b.fearless = true,
        43 => b.berserk_spa = true,
        180 => add(&mut b.resist_spell_chance),
        181 => add(&mut b.resist_fear_chance),
        172 => add(&mut b.avoid_melee_chance_effect),
        259 => add(&mut b.combat_stability),
        320 => add(&mut b.shield_block),
        114 => add(&mut b.hatemod),
        222 => add(&mut b.block_behind),
        196 | 292 => add(&mut b.strike_through),
        272 => add(&mut b.more.effective_casting_level),
        177 => add(&mut b.double_attack_chance),
        225 => b.give_double_attack = b.give_double_attack.wrapping_add(v as u32),
        200 => add(&mut b.proc_chance_spa),
        250 => add(&mut b.spell_proc_chance),
        233 => add(&mut b.more.metabolism),
        173 => add(&mut b.riposte_chance),
        174 => add(&mut b.dodge_chance),
        175 => add(&mut b.parry_chance),
        188 => add(&mut b.increase_block_chance),
        279 => add(&mut b.flurry_chance),
        260 => crate::spell_bonuses::add_singing_mod(b, limit, v),
        118 => add(&mut b.amplification),
        261 => add(&mut b.song_mod_cap),
        266 => crate::spell_bonuses::best_extra_attack(&mut b.extra_attack_chance, v, limit),
        498 => {
            crate::spell_bonuses::best_extra_attack(&mut b.extra_attack_chance_primary, v, limit)
        }
        499 => {
            crate::spell_bonuses::best_extra_attack(&mut b.extra_attack_chance_secondary, v, limit)
        }
        171 => add(&mut b.cripp_blow_chance),
        304 => add(&mut b.offhand_riposte_fail),
        276 => add(&mut b.ambidexterity),
        168 => add(&mut b.melee_mitigation_effect),
        45 => add(&mut b.vampirism),
        178 => strongest_either(&mut b.melee_lifetap, v),
        110 => add(&mut b.increase_archery),
        518 => add(&mut b.attack_accuracy_max_percent),
        516 => add(&mut b.ac_mitigation_max_percent),
        515 => add(&mut b.ac_avoidance_max_percent),
        474 => add(&mut b.pet_crit_melee_damage_pct_owner),
        238 => b.illusion_persistence = v,
        212 => b.frenzied_devastation += limit,
        184 => {
            if let Some(s) = skill_slot(limit) {
                b.hit_chance_effect[s] += v;
            }
        }
        216 => {
            // Accuracy: the all-skills slot only grows; any other limit adds into its own slot
            if limit == -1 {
                if b.accuracy[ALL_SKILLS] < v {
                    b.accuracy[ALL_SKILLS] = v;
                }
            } else if let Some(s) = skill_slot(limit)
                && b.accuracy[s] < v
            {
                b.accuracy[s] += v;
            }
        }
        169 | 330 | 220 | 185 | 459 | 482 => {
            let Some(s) = skill_slot(limit) else { return };
            match effect {
                169 => b.critical_hit_chance[s] += v,
                330 => b.crit_dmg_mod[s] += v,
                220 => b.skill_damage_amount[s] += v,
                185 => b.damage_modifier[s] += v,
                459 => b.damage_modifier2[s] += v,
                _ => b.damage_modifier3[s] += v,
            }
        }
        496 => {
            if let Some(s) = skill_slot(limit) {
                strongest(&mut b.crit_dmg_mod_no_stack[s], v);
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
        327 => b.more.buff_slot_increase = b.more.buff_slot_increase.wrapping_add(v as u8),
        244 => b.more.root_break_chance = b.more.root_break_chance.wrapping_add(v),
        3 => b.more.movementspeed = b.more.movementspeed.wrapping_add(v),
        253 => b.more.frontal_backstab_min_dmg = true,
        221 => b.more.packrat = b.more.packrat.wrapping_add(v as i8),
        195 => b.more.stun_resist = b.more.stun_resist.wrapping_add(v),
        231 => b.more.stun_bash_chance = b.more.stun_bash_chance.wrapping_add(v as i8),
        293 => b.more.frontal_stun_resist = b.more.frontal_stun_resist.wrapping_add(v as u8),
        278 => {
            if b.finishing_blow[1] < limit {
                b.finishing_blow = [v, limit];
            }
        }
        440 => {
            if (b.finishing_blow_lvl[0] as i64) < i64::from(v) {
                b.finishing_blow_lvl = [v as u32, limit as u32];
            }
        }
        378 => {
            for e in (0..b.se_resist.len()).step_by(2) {
                if b.se_resist[e + 1] == 0 || (b.se_resist[e] == limit && b.se_resist[e + 1] < v) {
                    b.se_resist[e] = limit;
                    b.se_resist[e + 1] = v;
                    break;
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_finishing_aa_effects_fold_into_the_bonuses() {
        let mut b = StatBonuses::default();
        for (e, v, l) in [
            (217, 5, 1000),
            (346, 55, 20),
            (439, 7, 32000),
            (345, 60, 10),
            (301, 10, 0),
            (349, 20, 0),
            (271, 10, 0),
            (290, 5, 0),
            (3, 7, 0),
            (327, 2, 0),
            (244, 30, 0),
            (253, 1, 0),
        ] {
            apply_aa_bonus(&mut b, e, v, l);
        }
        assert_eq!(b.more.head_shot, [5, 1000]);
        assert_eq!(b.more.hs_level, [55, 20]);
        assert_eq!(b.more.assassinate, [7, 32000]);
        assert_eq!(b.more.assassinate_level, [60, 10]);
        assert_eq!(
            (b.more.archery_damage_modifier, b.more.shield_equip_dmg_mod),
            (10, 20)
        );
        assert_eq!(
            (
                b.more.base_movement_speed,
                b.more.increase_run_speed_cap,
                b.more.movementspeed
            ),
            (10, 5, 7)
        );
        assert_eq!(
            (b.more.buff_slot_increase, b.more.root_break_chance),
            (2, 30)
        );
        assert!(b.more.frontal_backstab_min_dmg);
    }

    #[test]
    fn aa_effects_fold_into_the_bonuses() {
        let mut b = StatBonuses::default();
        for (e, v, l) in [
            (1, 5, 0),
            (1, 7, 0),
            (46, 3, 0),
            (214, 2, 0),
            (279, 4, 0),
            (185, 10, 3),
            (185, 6, 3),
            (169, 8, -1),
            (169, 9, 999),
            (10, 0, 0),
            (212, 99, 7),
            (102, 0, 0),
        ] {
            apply_aa_bonus(&mut b, e, v, l);
        }
        assert_eq!(b.ac, 12);
        assert_eq!(b.fr, 3);
        assert_eq!(b.percent_max_hp_change, 2);
        assert_eq!(b.flurry_chance, 4);
        assert_eq!(b.damage_modifier[3], 16);
        assert_eq!(b.critical_hit_chance[ALL_SKILLS], 8);
        // a limit past the last skill ends the case; CHA with no base is skipped
        assert_eq!(b.cha, 0);
        assert_eq!(b.frenzied_devastation, 7);
        assert!(b.fearless);
        // the strongest crit damage cap per direction
        apply_aa_bonus(&mut b, 496, 20, 1);
        apply_aa_bonus(&mut b, 496, 10, 1);
        assert_eq!(b.crit_dmg_mod_no_stack[1], 20);
    }
}
