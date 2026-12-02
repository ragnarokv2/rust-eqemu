//! What a buff adds to the `StatBonuses` the formulas read (zone/bonuses.cpp `Mob::ApplySpellsBonuses`,
//! the buff part: no worn or AI spell effects): melee haste and slows, the resists and their caps, the
//! stats, the melee chances (critical, avoid, riposte, dodge, parry, dual wield, double and triple
//! attack, hit chance, accuracy, strikethrough, block), the pools and their caps, and the few others the
//! structure has a field for.
//!
//! Not here: the effects other modules read from the buffs themselves (runes, damage shields, procs,
//! spell criticals, focus effects: spell_mods.rs, procs.rs, spell_crit.rs), root, mesmerise, fear, the
//! lull line and invisibility (spell_effects.rs `recalculate_buffs`), the melee and hate bonuses the
//! structure has no field for (damage modifiers, melee mitigation, extra attacks, proc chance, skill
//! damage taken, flurry, melee lifetap, stun resist, hundred hands, hate modifier: melee_bonuses.rs),
//! and the bonuses nothing reads yet (death and divine save, reflect).

use eq_formulas::StatBonuses;
use eq_formulas::mob::{ALL_SKILLS, HIGHEST_SKILL};

/// What the bonuses of a buff depend on besides the spell.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BonusTarget {
    /// `GetSlowMitigation()` (npc_types.slow_mitigation, a percentage; 0 for a client)
    pub slow_mitigation: f32,
    /// special ability 12 (SlowImmunity)
    pub slow_immune: bool,
}

/// One effect of a buff: the value the formula gave, and the spell's base, limit and max values.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BuffEffect {
    pub id: i32,
    pub value: i32,
    pub base: i32,
    pub limit: i32,
}

/// Whether [`apply`] has a case for the effect.
pub(crate) fn is_bonus_effect(effect: i32) -> bool {
    matches!(
        effect,
        1 | 2
            | 4..=11
            | 43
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
            | 184
            | 188
            | 190
            | 196
            | 212
            | 214
            | 216
            | 219
            | 222
            | 225
            | 238
            | 259
            | 262
            | 276
            | 278
            | 292
            | 304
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
            | 474
            | 496
            | 515
            | 516
            | 518
    )
}

/// A penalty below what is there replaces it, and so does anything above it (upstream's
/// `if (v < 0 && have > v) have = v; else if (have < v) have = v;`, so a smaller penalty that comes
/// after a larger one wins as well).
fn best(have: &mut i32, value: i32) {
    if (value < 0 && *have > value) || *have < value {
        *have = value;
    }
}

/// The skill slot of a limit value: `ALL_SKILLS` for -1, None for a skill this version does not know.
fn skill_slot(limit: i32) -> Option<usize> {
    match limit {
        -1 => Some(ALL_SKILLS),
        l if (0..=HIGHEST_SKILL as i32).contains(&l) => Some(l as usize),
        _ => None,
    }
}

/// `value - value * mitigation / 100` in float, back to an integer as the C++ assignment does.
fn mitigate(value: i32, mitigation: f32) -> i32 {
    (value as f32 - value as f32 * mitigation / 100.0) as i32
}

/// `Mob::ApplySpellsBonuses` for one effect of a buff.
pub(crate) fn apply(nb: &mut StatBonuses, who: &BonusTarget, e: BuffEffect) {
    let ev = e.value;
    let lv = e.limit;
    match e.id {
        1 | 416 => nb.ac = nb.ac.saturating_add(ev),
        2 => nb.atk = nb.atk.saturating_add(ev),
        4 => nb.str = nb.str.saturating_add(ev),
        5 => nb.dex = nb.dex.saturating_add(ev),
        6 => nb.agi = nb.agi.saturating_add(ev),
        7 => nb.sta = nb.sta.saturating_add(ev),
        8 => nb.int = nb.int.saturating_add(ev),
        9 => nb.wis = nb.wis.saturating_add(ev),
        // a CHA effect with no base value is the blank that pads a spell
        10 if e.base != 0 => nb.cha = nb.cha.saturating_add(ev),
        159 => {
            for stat in [
                &mut nb.str,
                &mut nb.dex,
                &mut nb.agi,
                &mut nb.sta,
                &mut nb.int,
                &mut nb.wis,
                &mut nb.cha,
            ] {
                *stat = stat.saturating_add(ev);
            }
        }
        // AttackSpeed: 100 is no change; a slow wins over any haste
        11 => {
            if ev - 100 > 0 {
                if nb.haste >= 0 && ev - 100 > nb.haste {
                    nb.haste = ev - 100;
                }
            } else if ev - 100 < 0 {
                let slow = mitigate(-(100 - ev), who.slow_mitigation);
                if slow < nb.haste {
                    nb.haste = slow;
                }
            }
        }
        // AttackSpeed2: stacks with the first kind, does not overcap
        98 => {
            if ev - 100 > 0 {
                if nb.hastetype2 >= 0 && ev - 100 > nb.hastetype2 {
                    nb.hastetype2 = ev - 100;
                }
            } else if ev - 100 < 0 {
                let slow = mitigate(-(100 - ev), who.slow_mitigation);
                if slow < nb.hastetype2 {
                    nb.hastetype2 = slow;
                }
            }
        }
        // AttackSpeed3: the overhaste, a plain percentage
        119 => {
            if ev < 0 {
                let slow = mitigate(ev, who.slow_mitigation);
                if slow < nb.hastetype3 {
                    nb.hastetype3 = slow;
                }
            } else if ev > 0 && ev > nb.hastetype3 {
                nb.hastetype3 = ev;
            }
        }
        // AttackSpeed4: the inhibit melee slows (some spells carry it negative)
        371 => {
            if who.slow_immune {
                return;
            }
            let ev = ev.saturating_abs();
            if ev > 0 && ev > nb.inhibitmelee {
                let slow = mitigate(ev, who.slow_mitigation);
                if slow > nb.inhibitmelee {
                    nb.inhibitmelee = slow;
                }
            }
        }
        110 => nb.increase_archery = nb.increase_archery.saturating_add(ev),
        69 => nb.flat_max_hp_change = nb.flat_max_hp_change.saturating_add(i64::from(ev)),
        214 => nb.percent_max_hp_change = nb.percent_max_hp_change.saturating_add(i64::from(ev)),
        97 => nb.mana = nb.mana.saturating_add(i64::from(ev)),
        190 => nb.endurance = nb.endurance.saturating_add(i64::from(ev)),
        46 => nb.fr = nb.fr.saturating_add(ev),
        47 => nb.cr = nb.cr.saturating_add(ev),
        48 => nb.pr = nb.pr.saturating_add(ev),
        49 => nb.dr = nb.dr.saturating_add(ev),
        50 => nb.mr = nb.mr.saturating_add(ev),
        111 => {
            for resist in [&mut nb.mr, &mut nb.dr, &mut nb.pr, &mut nb.cr, &mut nb.fr] {
                *resist = resist.saturating_add(ev);
            }
        }
        370 => nb.corrup = nb.corrup.saturating_add(ev),
        // RaiseStatCap: the limit value names the stat or resist
        262 => {
            let cap = match e.limit {
                0 => &mut nb.str_cap_mod,
                1 => &mut nb.sta_cap_mod,
                2 => &mut nb.agi_cap_mod,
                3 => &mut nb.dex_cap_mod,
                4 => &mut nb.wis_cap_mod,
                5 => &mut nb.int_cap_mod,
                6 => &mut nb.cha_cap_mod,
                7 => &mut nb.mr_cap_mod,
                8 => &mut nb.cr_cap_mod,
                9 => &mut nb.fr_cap_mod,
                10 => &mut nb.pr_cap_mod,
                11 => &mut nb.dr_cap_mod,
                12 => &mut nb.corrup_cap_mod,
                _ => return,
            };
            *cap = cap.saturating_add(ev);
        }
        169 => {
            if let Some(skill) = skill_slot(lv) {
                let have = &mut nb.critical_hit_chance[skill];
                if ev < 0 {
                    if *have > ev {
                        *have = ev;
                    }
                } else if *have < ev {
                    *have = ev;
                }
            }
        }
        171 => best(&mut nb.cripp_blow_chance, ev),
        172 => best(&mut nb.avoid_melee_chance_effect, ev),
        173 => best(&mut nb.riposte_chance, ev),
        174 => best(&mut nb.dodge_chance, ev),
        175 => best(&mut nb.parry_chance, ev),
        176 => best(&mut nb.dual_wield_chance, ev),
        177 => best(&mut nb.double_attack_chance, ev),
        364 => best(&mut nb.triple_attack_chance, ev),
        180 => nb.resist_spell_chance = nb.resist_spell_chance.saturating_add(ev),
        181 => nb.resist_fear_chance = nb.resist_fear_chance.saturating_add(ev),
        102 => nb.fearless = true,
        // HitChance: a penalty wins, a bonus only over nothing or a smaller bonus
        184 => {
            if let Some(skill) = skill_slot(lv) {
                let have = &mut nb.hit_chance_effect[skill];
                if (ev < 0 && *have > ev) || *have == 0 || (*have > 0 && *have < ev) {
                    *have = ev;
                }
            }
        }
        // Accuracy: always the slot of every skill
        216 => {
            if skill_slot(lv).is_some() {
                let have = &mut nb.accuracy[ALL_SKILLS];
                if (ev < 0 && *have > ev) || *have == 0 || (*have > 0 && *have < ev) {
                    *have = ev;
                }
            }
        }
        330 => {
            if let Some(skill) = skill_slot(lv) {
                nb.crit_dmg_mod[skill] = nb.crit_dmg_mod[skill].saturating_add(ev);
            }
        }
        496 => {
            if let Some(skill) = skill_slot(lv) {
                let have = &mut nb.crit_dmg_mod_no_stack[skill];
                if (ev < 0 && *have > ev) || (ev > 0 && *have < ev) {
                    *have = ev;
                }
            }
        }
        188 => best(&mut nb.increase_block_chance, ev),
        // LimitHPPercent, LimitManaPercent, LimitEndPercent: the lowest percentage, with its amount
        408..=410 => {
            let cap = match e.id {
                408 => &mut nb.hp_perc_cap,
                409 => &mut nb.mana_perc_cap,
                _ => &mut nb.end_perc_cap,
            };
            if cap[0] == 0 || cap[0] > ev {
                *cap = [ev, lv];
            }
        }
        320 => nb.shield_block = nb.shield_block.saturating_add(ev),
        222 => nb.block_behind = nb.block_behind.saturating_add(ev),
        196 | 292 => nb.strike_through = nb.strike_through.saturating_add(ev),
        225 => nb.give_double_attack = nb.give_double_attack.wrapping_add(ev as u32),
        259 => nb.combat_stability = nb.combat_stability.saturating_add(ev),
        276 => nb.ambidexterity = nb.ambidexterity.saturating_add(ev),
        304 => nb.offhand_riposte_fail = nb.offhand_riposte_fail.saturating_add(ev),
        405 => nb.two_hand_blunt_block = nb.two_hand_blunt_block.saturating_add(ev),
        // SpellEffectResistChance: pairs of (effect id, chance); the first free pair, or the pair of
        // the same effect when this chance is higher
        378 => {
            for pair in nb.se_resist.as_chunks_mut::<2>().0 {
                if pair[1] == 0 || (pair[0] == lv && pair[1] < ev) {
                    *pair = [lv, ev];
                    break;
                }
            }
        }
        // SlayUndead: [damage modifier, rate]
        219 => {
            if nb.slay_undead[0] < ev {
                nb.slay_undead = [ev, lv];
            }
        }
        212 => nb.frenzied_devastation = nb.frenzied_devastation.saturating_add(lv),
        43 => nb.berserk_spa = true,
        // FinishingBlow: [chance, damage], the hardest hit wins
        278 => {
            if nb.finishing_blow[1] < lv {
                nb.finishing_blow = [ev, lv];
            }
        }
        // FinishingBlowLvl: [level, hp ratio]
        440 => {
            if ev > 0 && nb.finishing_blow_lvl[0] < ev as u32 {
                nb.finishing_blow_lvl = [ev as u32, lv as u32];
            }
        }
        238 => nb.illusion_persistence = ev,
        518 => {
            nb.attack_accuracy_max_percent = nb.attack_accuracy_max_percent.saturating_add(ev);
        }
        516 => nb.ac_mitigation_max_percent = nb.ac_mitigation_max_percent.saturating_add(ev),
        515 => nb.ac_avoidance_max_percent = nb.ac_avoidance_max_percent.saturating_add(ev),
        474 => {
            nb.pet_crit_melee_damage_pct_owner =
                nb.pet_crit_melee_damage_pct_owner.saturating_add(ev);
        }
        _ => {}
    }
}

/// `Mob::ApplyAABonuses` for one effect of an AA rank (`base` and `limit` are the rank's values): the
/// ranks add up where a buff keeps the best, and the paired bonuses work as they do for a buff.
pub(crate) fn apply_aa(nb: &mut StatBonuses, effect: i32, base: i32, limit: i32) {
    let add = |have: &mut i32| *have = have.wrapping_add(base);
    match effect {
        // the blanks that pad a rank
        254 | 148 | 149 => {}
        10 if base == 0 => {}
        1 | 416 => add(&mut nb.ac),
        2 => add(&mut nb.atk),
        4 => add(&mut nb.str),
        5 => add(&mut nb.dex),
        6 => add(&mut nb.agi),
        7 => add(&mut nb.sta),
        8 => add(&mut nb.int),
        9 => add(&mut nb.wis),
        10 => add(&mut nb.cha),
        69 => nb.flat_max_hp_change += i64::from(base),
        214 => nb.percent_max_hp_change += i64::from(base),
        97 => nb.mana += i64::from(base),
        190 => nb.endurance += i64::from(base),
        46 => add(&mut nb.fr),
        47 => add(&mut nb.cr),
        48 => add(&mut nb.pr),
        49 => add(&mut nb.dr),
        50 => add(&mut nb.mr),
        370 => add(&mut nb.corrup),
        // an AA's accuracy is by skill: the best for every skill, a sum for one
        216 => match skill_slot(limit) {
            Some(ALL_SKILLS) => nb.accuracy[ALL_SKILLS] = nb.accuracy[ALL_SKILLS].max(base),
            Some(skill) if nb.accuracy[skill] < base => add(&mut nb.accuracy[skill]),
            _ => {}
        },
        169 => {
            if let Some(skill) = skill_slot(limit) {
                add(&mut nb.critical_hit_chance[skill]);
            }
        }
        184 => {
            if let Some(skill) = skill_slot(limit) {
                add(&mut nb.hit_chance_effect[skill]);
            }
        }
        171 => add(&mut nb.cripp_blow_chance),
        172 => add(&mut nb.avoid_melee_chance_effect),
        173 => add(&mut nb.riposte_chance),
        174 => add(&mut nb.dodge_chance),
        175 => add(&mut nb.parry_chance),
        177 => add(&mut nb.double_attack_chance),
        188 => add(&mut nb.increase_block_chance),
        // the rest is the same for a rank and a buff
        43 | 102 | 180 | 181 | 196 | 212 | 219 | 222 | 225 | 238 | 259 | 262 | 276 | 278 | 292
        | 304 | 320 | 330 | 378 | 440 | 474 | 496 | 515 | 516 | 518 => apply(
            nb,
            &BonusTarget::default(),
            BuffEffect {
                id: effect,
                value: base,
                base,
                limit,
            },
        ),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_rof2::ops::{OP_FormattedMessage, OP_SimpleMessage};

    use super::*;
    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::spell_data::SpellData;

    /// A buff of 20 tics with the `effects` (id, base, limit); it cannot be resisted.
    fn buff(id: u16, detrimental: bool, effects: &[(i32, i32, i32)]) -> SpellData {
        let mut spell = SpellData::from_row(SpellsNew::default(), id);
        spell.formula.effect_id = [254; 12];
        for (i, &(effect, base, limit)) in effects.iter().enumerate() {
            spell.formula.effect_id[i] = effect;
            spell.formula.formula[i] = 100;
            spell.formula.base_value[i] = base;
            spell.limit_value[i] = limit;
        }
        spell.formula.buff_duration_formula = 3;
        spell.formula.buff_duration = 20;
        spell.formula.detrimental = detrimental;
        spell.formula.target_type = 5;
        spell.formula.resist_type = 0;
        spell
    }

    /// A zone, a level 30 human warrior at the origin and a level 10 NPC of the `special` abilities
    /// with 40 percent slow mitigation beside them.
    fn world(special: &str) -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.zone.as_mut().unwrap().can_combat = true;
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 30;
        c.race = 1;
        c.pp.race = 1;
        c.name = b"Fighter".to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 100;
        let client = s.entity.add_client(c);
        let mut t = NpcType {
            class_: 1,
            level: 10,
            max_hp: 100_000,
            current_hp: 100_000,
            special_abilities: special.into(),
            ..Default::default()
        };
        t.combat.attack_delay = 3000;
        t.combat.slow_mitigation = 40;
        t.combat.resists = [50, 60, 70, 80, 90, 10, 0];
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [5.0, 5.0, 0.0, 0.0], None));
        (s, client, npc)
    }

    async fn cast(s: &mut Server, caster: u16, target: u16, spell: &SpellData) {
        s.spells.insert_for_test(spell.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, target, &mob, spell).await;
    }

    fn lines(s: &mut Server, id: u16) -> Vec<u32> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let out = c
            .outbox
            .iter()
            .filter_map(|(op, b)| {
                let at = if *op == OP_SimpleMessage {
                    0
                } else if *op == OP_FormattedMessage {
                    4
                } else {
                    return None;
                };
                Some(u32::from_le_bytes(b[at..at + 4].try_into().unwrap()))
            })
            .collect();
        c.outbox.clear();
        out
    }

    fn npc_haste(s: &Server, id: u16) -> i32 {
        let m = s.spell_mob(id).unwrap();
        s.rules.f().haste(&m, &s.rules.formula, None)
    }

    fn client_haste(s: &Server, id: u16) -> i32 {
        let m = s.spell_mob(id).unwrap();
        s.rules.f().client_calc_haste(&m, &s.rules.formula)
    }

    #[tokio::test]
    async fn a_haste_buff_quickens_a_client_and_fades_with_the_buff() {
        let (mut s, client, _) = world("");
        assert_eq!(client_haste(&s, client), 100);
        cast(&mut s, client, client, &buff(400, false, &[(11, 140, 0)])).await;
        assert_eq!(s.entity.clients[&client].buffs.stats.haste, 40);
        assert_eq!(client_haste(&s, client), 140);
        // an auto attacking client swings on the shorter delay from its next swing
        s.cl(client).unwrap().combat.auto_attack = true;
        s.refresh_client_attack_timers(client);
        let hasted = s.cl(client).unwrap().combat.timers.primary.duration();
        s.fade_buffs_with_effect(client, 11);
        assert_eq!(client_haste(&s, client), 100);
        // the timer in flight keeps its time; the next swing takes the plain delay
        crate::timer::set_for_test(60_000);
        assert!(s.cl(client).unwrap().combat.timers.primary.check());
        let plain = s.cl(client).unwrap().combat.timers.primary.duration();
        assert!(hasted < plain, "{hasted} < {plain}");
        assert_eq!((f64::from(plain) / 1.4) as u32, hasted);
    }

    #[tokio::test]
    async fn a_slow_holds_an_npc_back_less_what_it_mitigates() {
        let (mut s, client, npc) = world("");
        assert_eq!(npc_haste(&s, npc), 100);
        // the NPC is in a fight: it swings every three seconds
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.add(client, 100, 0);
            n.combat.target = Some(client);
        }
        s.npc_melee_tick(npc).await;
        assert_eq!(s.entity.npcs[&npc].combat.timers.primary.duration(), 3000);
        // a 50 percent slow, 40 percent of it mitigated: 30 percent
        cast(&mut s, client, npc, &buff(401, true, &[(11, 50, 0)])).await;
        assert_eq!(s.entity.npcs[&npc].buffs.stats.haste, -30);
        assert_eq!(npc_haste(&s, npc), 70);
        // the swing after the next one waits the slowed delay
        crate::timer::set_for_test(3001);
        s.npc_melee_tick(npc).await;
        assert_eq!(
            s.entity.npcs[&npc].combat.timers.primary.duration(),
            (3000.0f32 / 0.7) as u32
        );
        // the slow ends: back to three seconds after the next swing
        s.fade_buffs_with_effect(npc, 11);
        assert_eq!(npc_haste(&s, npc), 100);
        crate::timer::set_for_test(20_000);
        s.npc_melee_tick(npc).await;
        assert_eq!(s.entity.npcs[&npc].combat.timers.primary.duration(), 3000);
    }

    #[tokio::test]
    async fn an_npc_immune_to_slow_takes_neither_slow_nor_haste() {
        let (mut s, client, npc) = world("12,1");
        cast(&mut s, client, npc, &buff(401, true, &[(11, 50, 0)])).await;
        assert_eq!(lines(&mut s, client), vec![242]);
        assert!(
            s.entity.npcs[&npc]
                .buffs
                .slots
                .iter()
                .flatten()
                .next()
                .is_none()
        );
        assert_eq!(npc_haste(&s, npc), 100);
        // it hates the caster for trying
        assert!(s.entity.npcs[&npc].combat.hate.contains(client));
    }

    #[tokio::test]
    async fn resist_buffs_and_debuffs_change_the_resists() {
        let (mut s, client, npc) = world("");
        // a level 30 human warrior: 25 magic and 15 more for its level, 25 fire, 15 poison
        let m = s.spell_mob(client).unwrap();
        assert_eq!(
            (m.mr, m.fr, m.cr, m.pr, m.dr, m.corrup),
            (40, 25, 25, 15, 15, 15)
        );
        cast(
            &mut s,
            client,
            client,
            &buff(402, false, &[(50, 40, 0), (46, 30, 0), (111, 5, 0)]),
        )
        .await;
        let m = s.spell_mob(client).unwrap();
        assert_eq!((m.mr, m.fr, m.cr, m.pr, m.dr), (85, 60, 30, 20, 20));
        // a debuff takes it under the floor of one
        cast(&mut s, client, client, &buff(403, false, &[(48, -200, 0)])).await;
        assert_eq!(s.spell_mob(client).unwrap().pr, 1);
        // and no buff lifts it over the cap of 500 (a cap buff does)
        cast(&mut s, client, client, &buff(404, false, &[(47, 900, 0)])).await;
        assert_eq!(s.spell_mob(client).unwrap().cr, 500);
        cast(&mut s, client, client, &buff(405, false, &[(262, 50, 8)])).await;
        assert_eq!(s.spell_mob(client).unwrap().cr, 550);
        // an NPC: its own resists and what a debuff takes
        let m = s.spell_mob(npc).unwrap();
        assert_eq!((m.mr, m.fr), (50, 60));
        cast(
            &mut s,
            client,
            npc,
            &buff(406, true, &[(50, -45, 0), (111, -10, 0)]),
        )
        .await;
        let m = s.spell_mob(npc).unwrap();
        assert_eq!(
            (m.mr, m.fr, m.cr, m.pr, m.dr, m.corrup),
            (-5, 50, 60, 70, 80, 10)
        );
    }

    #[test]
    fn aa_ranks_add_up() {
        let mut nb = StatBonuses::default();
        for (effect, base, limit) in [
            (169, 3, -1),
            (169, 4, -1),
            (174, 5, 0),
            (174, 6, 0),
            (50, 10, 0),
            (50, 15, 0),
            (262, 25, 7),
            (216, 20, -1),
            (216, 10, -1),
            (216, 6, 3),
            (10, 0, 0),
            (254, 9, 0),
            (278, 50, 1000),
            (440, 60, 200),
            (69, 100, 0),
        ] {
            apply_aa(&mut nb, effect, base, limit);
        }
        assert_eq!(nb.critical_hit_chance[ALL_SKILLS], 7);
        assert_eq!((nb.dodge_chance, nb.mr, nb.mr_cap_mod), (11, 25, 25));
        assert_eq!((nb.accuracy[ALL_SKILLS], nb.accuracy[3]), (20, 6));
        assert_eq!(
            (nb.finishing_blow, nb.finishing_blow_lvl),
            ([50, 1000], [60, 200])
        );
        assert_eq!((nb.cha, nb.flat_max_hp_change), (0, 100));
    }

    #[tokio::test]
    async fn the_melee_chances_of_a_buff_reach_the_formulas() {
        let (mut s, client, _) = world("");
        cast(
            &mut s,
            client,
            client,
            &buff(
                407,
                false,
                &[(169, 25, -1), (174, 30, 0), (2, 50, 0), (214, 10, 0)],
            ),
        )
        .await;
        let m = s.spell_mob(client).unwrap();
        assert_eq!(m.spellbonuses.critical_hit_chance[ALL_SKILLS], 25);
        assert_eq!(m.spellbonuses.dodge_chance, 30);
        assert_eq!(m.spellbonuses.atk, 50);
        assert_eq!(m.spellbonuses.percent_max_hp_change, 10);
    }

    fn one(id: i32, value: i32, limit: i32) -> BuffEffect {
        BuffEffect {
            id,
            value,
            base: value,
            limit,
        }
    }

    fn sum(effects: &[BuffEffect]) -> StatBonuses {
        sum_on(&BonusTarget::default(), effects)
    }

    fn sum_on(who: &BonusTarget, effects: &[BuffEffect]) -> StatBonuses {
        let mut nb = StatBonuses::default();
        for &e in effects {
            assert!(is_bonus_effect(e.id), "effect {} has no case", e.id);
            apply(&mut nb, who, e);
        }
        nb
    }

    #[test]
    fn the_best_haste_counts_and_a_slow_wins_over_it() {
        // two hastes: the larger; 100 is no change
        let nb = sum(&[one(11, 130, 0), one(11, 150, 0), one(11, 100, 0)]);
        assert_eq!(nb.haste, 50);
        // a slow replaces the haste, whichever came first, and the worst slow stays
        for order in [
            [one(11, 150, 0), one(11, 70, 0)],
            [one(11, 70, 0), one(11, 150, 0)],
        ] {
            assert_eq!(sum(&order).haste, -30);
        }
        assert_eq!(sum(&[one(11, 70, 0), one(11, 40, 0)]).haste, -60);
        // the second kind and the overhaste are kept apart
        let nb = sum(&[one(11, 140, 0), one(98, 110, 0), one(119, 25, 0)]);
        assert_eq!((nb.haste, nb.hastetype2, nb.hastetype3), (40, 10, 25));
        assert_eq!(sum(&[one(119, 25, 0), one(119, -20, 0)]).hastetype3, -20);
    }

    #[test]
    fn slow_mitigation_takes_its_share_of_a_slow() {
        let half = BonusTarget {
            slow_mitigation: 50.0,
            slow_immune: false,
        };
        assert_eq!(sum_on(&half, &[one(11, 30, 0)]).haste, -35);
        assert_eq!(sum_on(&half, &[one(119, -40, 0)]).hastetype3, -20);
        // the inhibit melee slow: a negative value means the same, and an immune NPC ignores it
        assert_eq!(sum_on(&half, &[one(371, -40, 0)]).inhibitmelee, 20);
        let immune = BonusTarget {
            slow_mitigation: 0.0,
            slow_immune: true,
        };
        assert_eq!(sum_on(&immune, &[one(371, 40, 0)]).inhibitmelee, 0);
        // the strongest one stays
        assert_eq!(sum(&[one(371, 40, 0), one(371, 25, 0)]).inhibitmelee, 40);
    }

    #[test]
    fn resists_stats_and_caps_add_up() {
        let nb = sum(&[
            one(46, 10, 0),
            one(47, 20, 0),
            one(48, 30, 0),
            one(49, 40, 0),
            one(50, 50, 0),
            one(111, 5, 0),
            one(370, 7, 0),
            one(50, -25, 0),
        ]);
        assert_eq!(
            (nb.fr, nb.cr, nb.pr, nb.dr, nb.mr, nb.corrup),
            (15, 25, 35, 45, 30, 7)
        );
        let nb = sum(&[one(159, 10, 0), one(4, 5, 0), one(10, 3, 0)]);
        assert_eq!((nb.str, nb.dex, nb.cha), (15, 10, 13));
        // a CHA effect without a base value is padding
        let mut blank = one(10, 9, 0);
        blank.base = 0;
        assert_eq!(sum(&[blank]).cha, 0);
        let nb = sum(&[one(262, 20, 0), one(262, 30, 7), one(262, 9, 12)]);
        assert_eq!(
            (nb.str_cap_mod, nb.mr_cap_mod, nb.corrup_cap_mod),
            (20, 30, 9)
        );
        let nb = sum(&[
            one(69, 100, 0),
            one(214, 10, 0),
            one(97, 50, 0),
            one(190, 60, 0),
        ]);
        assert_eq!(
            (
                nb.flat_max_hp_change,
                nb.percent_max_hp_change,
                nb.mana,
                nb.endurance
            ),
            (100, 10, 50, 60)
        );
    }

    #[test]
    fn melee_chances_keep_the_best_buff() {
        // critical hits by skill and for every skill; an unknown skill is ignored
        let nb = sum(&[
            one(169, 10, -1),
            one(169, 25, -1),
            one(169, 15, 1),
            one(169, 99, 500),
        ]);
        assert_eq!(nb.critical_hit_chance[ALL_SKILLS], 25);
        assert_eq!(nb.critical_hit_chance[1], 15);
        // a larger penalty replaces a smaller one; a smaller one after it wins too (as upstream)
        assert_eq!(
            sum(&[one(173, -10, 0), one(173, -20, 0)]).riposte_chance,
            -20
        );
        assert_eq!(
            sum(&[one(173, -20, 0), one(173, -10, 0)]).riposte_chance,
            -10
        );
        assert_eq!(sum(&[one(174, 10, 0), one(174, 30, 0)]).dodge_chance, 30);
        assert_eq!(sum(&[one(175, -10, 0)]).parry_chance, -10);
        let nb = sum(&[
            one(177, 20, 0),
            one(364, 5, 0),
            one(176, 8, 0),
            one(172, 12, 0),
        ]);
        assert_eq!(
            (
                nb.double_attack_chance,
                nb.triple_attack_chance,
                nb.dual_wield_chance,
                nb.avoid_melee_chance_effect
            ),
            (20, 5, 8, 12)
        );
        // hit chance: a penalty beats a bonus that came first, a bonus does not lift a penalty
        assert_eq!(
            sum(&[one(184, 20, -1), one(184, -15, -1), one(184, 40, -1)]).hit_chance_effect
                [ALL_SKILLS],
            -15
        );
        // accuracy goes to the slot of every skill whatever skill it names
        assert_eq!(sum(&[one(216, 30, 3)]).accuracy[ALL_SKILLS], 30);
        let nb = sum(&[
            one(196, 5, 0),
            one(292, 6, 0),
            one(320, 4, 0),
            one(188, 9, 0),
        ]);
        assert_eq!(
            (nb.strike_through, nb.shield_block, nb.increase_block_chance),
            (11, 4, 9)
        );
    }

    #[test]
    fn the_paired_bonuses() {
        // resource caps: the lowest percentage with its amount
        let nb = sum(&[one(408, 80, 5000), one(408, 60, 3000), one(408, 90, 1)]);
        assert_eq!(nb.hp_perc_cap, [60, 3000]);
        // effect resists: one pair an effect, the higher chance
        let nb = sum(&[one(378, 10, 23), one(378, 30, 31), one(378, 25, 23)]);
        assert_eq!(&nb.se_resist[..4], &[23, 25, 31, 30]);
        let nb = sum(&[one(219, 200, 50), one(219, 150, 90)]);
        assert_eq!(nb.slay_undead, [200, 50]);
        let nb = sum(&[one(278, 50, 1000), one(278, 80, 500), one(440, 60, 10)]);
        assert_eq!(nb.finishing_blow, [50, 1000]);
        assert_eq!(nb.finishing_blow_lvl, [60, 10]);
        let nb = sum(&[one(102, 1, 0), one(43, 1, 0), one(212, 0, 3)]);
        assert!(nb.fearless && nb.berserk_spa);
        assert_eq!(nb.frenzied_devastation, 3);
    }
}
