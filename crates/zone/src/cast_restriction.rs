//! Spell restrictions (`Mob::PassCastRestriction`, zone/spell_effects.cpp): the ids of
//! `enum SpellRestriction` that a spell names for its caster (`caster_requirement_id`), for its
//! target (`cast_restriction`), in the limit of a hit point effect (CurrentHP 0, CurrentHPOnce
//! 79) and in the limit of TriggerOnReqTarget 442 / TriggerOnReqCaster 443, with the line a
//! client is told when a cast fails one (`Mob::SendCastRestrictionMessage`).
//!
//! `Mob::TryTriggerOnCastRequirement`: a buff with 442 / 443 casts its spell on its mob and fades
//! once the mob meets the restriction. It is looked at when the mob is hurt, when a spell that
//! takes mana or endurance has landed on it, and when its own cast is done.
//!
//! Deviations: the buff fades before its spell is cast (upstream casts first; a spell that hurts
//! its own mob would trigger the same buff again there). The restrictions that upstream lets pass
//! without a check (stances, expansions, achievements ...) pass here too.
//!
//! Not ported: the look at the requirement triggers when a pet joins the hate list, after a
//! fizzle and after a discipline's endurance upkeep; an NPC's shield (IS_OFF_HAND_EQUIPPED reads
//! only its dual wield skill).

mod data;

use crate::Server;
pub(crate) use data::r;

pub(crate) const SE_TRIGGER_ON_REQ_TARGET: i32 = 442;
pub(crate) const SE_TRIGGER_ON_REQ_CASTER: i32 = 443;
const SE_MANA_BURN: i32 = 350;
const CHAT_RED: u32 = 13;

/// What the restrictions read about a mob.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RestrictionMob {
    pub is_client: bool,
    pub body: i32,
    pub race: i32,
    pub class: i32,
    /// 0 male, 1 female
    pub gender: i32,
    pub level: i32,
    /// `GetHPRatio` and `GetManaRatio`, in percent
    pub hp_ratio: f32,
    pub mana_ratio: f32,
    /// `Client::GetEndurancePercent` (0 for an NPC)
    pub endurance_pct: i32,
    pub on_horse: bool,
    pub raid_target: bool,
    /// `IsEngaged`: something is on its hate list
    pub engaged: bool,
    /// `GetSummonedPetCountOnHateList`
    pub pets_on_hate_list: i32,
    /// the spell groups and the spells of its buffs
    pub spell_groups: Vec<i32>,
    pub buff_spells: Vec<i32>,
    /// one of its buffs has a ManaBurn effect
    pub has_mana_burn: bool,
    /// `HasShieldEquipped` and `CanThisClassDualWield`
    pub shield: bool,
    pub can_dual_wield: bool,
}

/// The cases of the switch that the script does not transcribe.
fn special(value: i32, m: &RestrictionMob) -> bool {
    let pets = m.pets_on_hate_list;
    let melee = data::is_non_spell_fighter_class(m.class);
    let hybrid = data::is_hybrid_class(m.class);
    let (end, mana) = (m.endurance_pct, m.mana_ratio);
    match value {
        r::HAS_BETWEEN_1_TO_2_PETS_ON_HATELIST => (1..=2).contains(&pets),
        r::HAS_BETWEEN_3_TO_5_PETS_ON_HATELIST => (3..=5).contains(&pets),
        r::HAS_BETWEEN_6_TO_9_PETS_ON_HATELIST => (6..=9).contains(&pets),
        r::HAS_BETWEEN_10_TO_14_PETS_ON_HATELIST => (10..=14).contains(&pets),
        r::HAS_MORE_THAN_14_PETS_ON_HATELIST => pets > 14,
        r::HAS_NO_MANA_BURN_BUFF => !m.has_mana_burn,
        // "pure melee class check end, other check mana"
        r::IS_END_OR_MANA_ABOVE_20_PCT => (melee && end >= 20) || (!melee && mana >= 20.0),
        // "hybrid check both"
        r::IS_END_OR_MANA_BELOW_10_PCT => {
            (melee && end <= 10) || (!melee && mana <= 10.0) || (hybrid && end <= 10)
        }
        r::IS_END_OR_MANA_BELOW_30_PCT | r::IS_END_OR_MANA_BELOW_30_PCT2 => {
            (melee && end <= 30) || (!melee && mana <= 30.0)
        }
        _ => false,
    }
}

/// `Mob::PassCastRestriction`: does the mob meet restriction `value`? 0 and less is none.
pub(crate) fn pass_cast_restriction(value: i32, m: &RestrictionMob) -> bool {
    if value <= 0 {
        return true;
    }
    if let Some(passes) = data::switch(value, m) {
        return passes;
    }
    // at least 1 to 20 pets on the hate list
    if (r::HAS_AT_LEAST_1_PET_ON_HATELIST..=r::HAS_AT_LEAST_20_PETS_ON_HATELIST).contains(&value) {
        return m.pets_on_hate_list >= 1 + value - r::HAS_AT_LEAST_1_PET_ON_HATELIST;
    }
    // hit points at or under 5 to 95 percent, in steps of 5
    if (r::IS_HP_BELOW_5_PCT..=r::IS_HP_BELOW_95_PCT).contains(&value) {
        return m.hp_ratio <= (5 * (1 + value - r::IS_HP_BELOW_5_PCT)) as f32;
    }
    if (r::IS_BODY_TYPE_UNDEFINED..=r::IS_BODY_TYPE_MURAMITE).contains(&value) {
        return m.body == value - r::IS_BODY_TYPE_UNDEFINED;
    }
    // "Limit to Race. *Not implemented on live, too much potential not to give an option here."
    if (r::IS_RACE_FIRST_CUSTOM..=r::IS_RACE_LAST_CUSTOM).contains(&value) {
        return m.race == value - r::IS_RACE_FIRST_CUSTOM;
    }
    false
}

/// `Mob::SendCastRestrictionMessage`: the line for a cast that failed restriction `id` on its
/// target (`target_requirement`) or on its caster.
pub(crate) fn restriction_message(
    id: i32,
    target_requirement: bool,
    is_discipline: bool,
) -> String {
    let Some((target, caster)) = data::text(id) else {
        return if target_requirement {
            "Your target does not meet the spell requirements."
        } else {
            "Your spell would not take hold on your target."
        }
        .to_string();
    };
    // (each of upstream's openings ends with a space, and the format adds one)
    if target_requirement {
        format!("Your target does not meet the spell requirements.  {target}")
    } else if is_discipline {
        format!("Your combat ability is interrupted.  {caster}")
    } else {
        format!("Your spell is interrupted.  {caster}")
    }
}

impl Server {
    /// What the restrictions read about mob `id`.
    pub(crate) fn restriction_mob(&self, id: u16) -> Option<RestrictionMob> {
        let m = self.entity.mob_ref(id)?;
        let (hp, max_hp) = self.mob_hp(id)?;
        let client = self.entity.clients.get(&id);
        let npc = self.entity.npcs.get(&id);
        let buffs: Vec<&crate::spell_data::SpellData> = m
            .buffs
            .slots
            .iter()
            .flatten()
            .filter_map(|b| self.spells.get(b.row.spell_id).map(|s| &**s))
            .collect();
        // an NPC that is a pet (a swarm pet is a pet here)
        let pets = m
            .combat
            .hate
            .ids()
            .filter(|on| self.entity.npcs.get(on).is_some_and(|n| n.pet.is_some()))
            .count();
        let ratio = |cur: i64, max: i64, none: f32| {
            if max == 0 {
                none
            } else {
                cur as f32 / max as f32 * 100.0
            }
        };
        let (shield, can_dual_wield) = match client {
            Some(c) => (
                crate::combat::weapon(c, eq_formulas::combat::SLOT_SECONDARY)
                    .is_some_and(|i| i.item.ItemType == 8),
                crate::combat::can_dual_wield(c, &self.combat_data),
            ),
            None => (
                false,
                self.spell_mob(id)
                    .is_some_and(|m| m.get_skill(eq_formulas::mob::skill::DUAL_WIELD) > 0),
            ),
        };
        Some(RestrictionMob {
            is_client: client.is_some(),
            body: i32::from(m.bodytype),
            race: i32::from(m.race),
            class: i32::from(m.class_),
            gender: i32::from(m.gender),
            level: i32::from(m.level),
            hp_ratio: ratio(hp, max_hp, 0.0),
            mana_ratio: ratio(m.mana, m.max_mana, 100.0),
            // "(uint8)((float)current_endurance / (float)max_end * 100.0f)"
            endurance_pct: match client {
                Some(c) if c.max_end != 0 => {
                    i32::from((c.endurance as f32 / c.max_end as f32 * 100.0) as u8)
                }
                _ => 0,
            },
            on_horse: client.is_some_and(|c| c.horse_id != 0),
            raid_target: npc.is_some_and(|n| n.npc_type.raid_target),
            engaged: !m.combat.hate.is_empty(),
            pets_on_hate_list: pets as i32,
            spell_groups: buffs.iter().map(|s| s.spell_group).collect(),
            buff_spells: buffs.iter().map(|s| i32::from(s.id)).collect(),
            has_mana_burn: buffs
                .iter()
                .any(|s| s.formula.effect_id.contains(&SE_MANA_BURN)),
            shield,
            can_dual_wield,
        })
    }

    /// `mob->PassCastRestriction(value)`; a mob that is gone passes nothing but "none".
    pub(crate) fn pass_cast_restriction(&self, id: u16, value: i32) -> bool {
        if value <= 0 {
            return true;
        }
        self.restriction_mob(id)
            .is_some_and(|m| pass_cast_restriction(value, &m))
    }

    /// `Mob::SendCastRestrictionMessage` to client `id`.
    pub(crate) fn send_cast_restriction_message(
        &mut self,
        id: u16,
        requirement: i32,
        target_requirement: bool,
    ) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message(
                CHAT_RED,
                &restriction_message(requirement, target_requirement, false),
            );
        }
    }

    /// `Mob::TryTriggerOnCastRequirement`: each buff of the mob with a requirement trigger whose
    /// restriction the mob now meets fades, and its spell is cast on the mob.
    pub(crate) async fn try_trigger_on_cast_requirement(&mut self, id: u16) {
        let is_trigger = |e: i32| matches!(e, SE_TRIGGER_ON_REQ_TARGET | SE_TRIGGER_ON_REQ_CASTER);
        // (slot, the spells of its triggers with their restrictions)
        let buffs: Vec<(usize, Vec<(i32, i32)>)> = match self.entity.mob_ref(id) {
            Some(m) => m
                .buffs
                .slots
                .iter()
                .enumerate()
                .filter_map(|(slot, b)| {
                    let s = self.spells.get(b.as_ref()?.row.spell_id)?;
                    let f = &s.formula;
                    let triggers: Vec<(i32, i32)> = (0..f.effect_id.len())
                        .filter(|&i| is_trigger(f.effect_id[i]))
                        .map(|i| (f.base_value[i], s.limit_value[i]))
                        .collect();
                    (!triggers.is_empty()).then_some((slot, triggers))
                })
                .collect(),
            None => return,
        };
        if buffs.is_empty() {
            return;
        }
        let Some(mob) = self.restriction_mob(id) else {
            return;
        };
        for (slot, triggers) in buffs {
            let spells: Vec<i32> = triggers
                .into_iter()
                .filter(|&(_, restriction)| pass_cast_restriction(restriction, &mob))
                .map(|(spell, _)| spell)
                .collect();
            if spells.is_empty() {
                continue;
            }
            // "if (!TryFadeEffect(e)) BuffFadeBySlot(e)"
            self.fade_depleted_buff(id, slot, false);
            for spell in spells {
                self.cast_triggered(id, id, spell).await;
            }
        }
        if !self.fade_casts.is_empty() {
            Box::pin(self.run_fade_casts()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_rof2::ops::OP_SpecialMesg;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::spell_data::SpellData;

    fn mob() -> RestrictionMob {
        RestrictionMob {
            body: 21,
            race: 42,
            class: 1,
            level: 30,
            hp_ratio: 100.0,
            mana_ratio: 100.0,
            ..Default::default()
        }
    }

    #[test]
    fn the_restrictions_read_the_mob() {
        let m = mob();
        let pass = |id: i32, m: &RestrictionMob| pass_cast_restriction(id, m);
        // none, and the one that always passes
        assert!(pass(0, &m) && pass(-5, &m) && pass(1, &m));
        // an id that upstream does not know fails
        assert!(!pass(9, &m));
        // body, race and class
        assert!(pass(r::IS_ANIMAL_OR_HUMANOID, &m) && !pass(r::IS_UNDEAD, &m));
        assert!(pass(r::IS_NOT_UNDEAD_OR_SUMMONED, &m));
        assert!(pass(r::IS_CLASS_WARRIOR, &m) && !pass(r::IS_CLASS_CLERIC, &m));
        assert!(pass(r::IS_CLASS_PURE_MELEE, &m) && !pass(r::IS_CLASS_PURE_CASTER, &m));
        let wisp = RestrictionMob {
            race: 69,
            hp_ratio: 9.0,
            ..mob()
        };
        assert!(pass(r::IS_WISP_AND_HP_LESS_THAN_10_PCT, &wisp));
        assert!(!pass(r::IS_WISP_AND_HP_LESS_THAN_10_PCT, &m));
        // the ranges after the switch: body types from 600, races from 10000
        assert!(
            pass(r::IS_BODY_TYPE_UNDEFINED + 21, &m) && !pass(r::IS_BODY_TYPE_UNDEFINED + 3, &m)
        );
        assert!(pass(r::IS_RACE_FIRST_CUSTOM + 42, &m) && !pass(r::IS_RACE_FIRST_CUSTOM + 1, &m));
        // hit points
        let hurt = |pct: f32| RestrictionMob {
            hp_ratio: pct,
            ..mob()
        };
        assert!(pass(r::IS_HP_LESS_THAN_20_PCT, &hurt(20.0)));
        assert!(!pass(r::IS_HP_LESS_THAN_20_PCT, &hurt(20.5)));
        assert!(pass(r::IS_HP_ABOVE_75_PCT, &m) && !pass(r::IS_HP_ABOVE_75_PCT, &hurt(75.0)));
        assert!(pass(r::IS_HP_BETWEEN_25_AND_35_PCT, &hurt(30.0)));
        assert!(!pass(r::IS_HP_BETWEEN_25_AND_35_PCT, &hurt(25.0)));
        // at or under 5 to 95 percent, in steps of 5
        assert!(pass(r::IS_HP_BELOW_5_PCT, &hurt(5.0)) && !pass(r::IS_HP_BELOW_5_PCT, &hurt(6.0)));
        assert!(pass(r::IS_HP_BELOW_5_PCT + 9, &hurt(50.0)));
        assert!(!pass(r::IS_HP_BELOW_5_PCT + 9, &hurt(51.0)));
        assert!(pass(r::IS_HP_BELOW_95_PCT, &hurt(95.0)) && !pass(r::IS_HP_BELOW_95_PCT, &m));
        // pets on the hate list
        let pets = |n: i32| RestrictionMob {
            pets_on_hate_list: n,
            ..mob()
        };
        assert!(pass(r::HAS_BETWEEN_3_TO_5_PETS_ON_HATELIST, &pets(4)));
        assert!(!pass(r::HAS_BETWEEN_3_TO_5_PETS_ON_HATELIST, &pets(6)));
        assert!(pass(r::HAS_MORE_THAN_14_PETS_ON_HATELIST, &pets(15)));
        assert!(pass(r::HAS_AT_LEAST_1_PET_ON_HATELIST + 6, &pets(7)));
        assert!(!pass(r::HAS_AT_LEAST_1_PET_ON_HATELIST + 6, &pets(6)));
        // the pools: endurance for a class without spells, mana for the others
        let pools = |class: i32, end: i32, mana: f32| RestrictionMob {
            class,
            endurance_pct: end,
            mana_ratio: mana,
            is_client: true,
            ..mob()
        };
        assert!(pass(r::IS_END_OR_MANA_ABOVE_20_PCT, &pools(1, 20, 0.0)));
        assert!(!pass(r::IS_END_OR_MANA_ABOVE_20_PCT, &pools(1, 19, 100.0)));
        assert!(pass(r::IS_END_OR_MANA_ABOVE_20_PCT, &pools(2, 0, 20.0)));
        // a paladin (a hybrid) under 10 percent endurance passes with full mana
        assert!(pass(r::IS_END_OR_MANA_BELOW_10_PCT, &pools(3, 10, 100.0)));
        assert!(!pass(r::IS_END_OR_MANA_BELOW_10_PCT, &pools(2, 10, 100.0)));
        assert!(pass(r::IS_MANA_BELOW_40_PCT, &pools(2, 0, 40.0)));
        assert!(pass(r::IS_ENDURANCE_BELOW_40_PCT, &pools(1, 40, 0.0)));
        // the state of the mob
        let riding = RestrictionMob {
            is_client: true,
            on_horse: true,
            ..mob()
        };
        assert!(!pass(r::IS_NOT_ON_HORSE, &riding) && !pass(r::IS_NOT_ON_HORSE, &m));
        assert!(pass(
            r::IS_NOT_ON_HORSE,
            &RestrictionMob {
                is_client: true,
                ..mob()
            }
        ));
        assert!(pass(r::IS_NOT_IN_COMBAT, &m));
        let fighting = RestrictionMob {
            engaged: true,
            raid_target: true,
            ..mob()
        };
        assert!(!pass(r::IS_NOT_IN_COMBAT, &fighting));
        assert!(pass(r::IS_RAID_BOSS, &fighting) && !pass(r::IS_NOT_RAID_BOSS, &fighting));
        let buffed = RestrictionMob {
            spell_groups: vec![2754],
            has_mana_burn: true,
            ..mob()
        };
        assert!(pass(r::FRENZIED_BURNOUT_ACTIVE, &buffed) && !pass(r::FRENZIED_BURNOUT_ACTIVE, &m));
        assert!(!pass(r::HAS_NO_MANA_BURN_BUFF, &buffed) && pass(r::HAS_NO_MANA_BURN_BUFF, &m));
        // as upstream: "above 34" passes under 34, and what it does not check passes
        assert!(pass(r::IS_LEVEL_ABOVE_34, &m));
        assert!(pass(r::IN_SHIELD_STANCE, &m) && pass(r::DISABLED_UNTIL_EXPANSION_POP, &m));
        assert!(pass(r::IS_REGULAR_SERVER, &m) && !pass(r::IS_PROGRESSION_SERVER, &m));
    }

    #[test]
    fn a_failed_restriction_is_told() {
        assert_eq!(
            restriction_message(r::IS_UNDEAD, true, false),
            "Your target does not meet the spell requirements.  This spell will only work on undead."
        );
        assert_eq!(
            restriction_message(r::IS_NOT_IN_COMBAT, false, false),
            "Your spell is interrupted.  This spell will only affect creatures that are not in combat."
        );
        assert!(
            restriction_message(r::IS_NOT_IN_COMBAT, false, true)
                .starts_with("Your combat ability is interrupted.  ")
        );
        // an id without a line
        assert_eq!(
            restriction_message(9, true, false),
            "Your target does not meet the spell requirements."
        );
        assert_eq!(
            restriction_message(9, false, false),
            "Your spell would not take hold on your target."
        );
    }

    /// a made-up spell with no resist check: (effect, base value, limit value) of each effect; a
    /// buff of `duration` tics, or instant at 0
    fn spell(id: u16, effects: &[(i32, i32, i32)], detrimental: bool, duration: u32) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.name = format!("Spell {id}");
        s.formula.effect_id = [254; 12];
        for (i, &(effect, value, limit)) in effects.iter().enumerate() {
            s.formula.effect_id[i] = effect;
            s.formula.formula[i] = 100;
            s.formula.base_value[i] = value;
            s.limit_value[i] = limit;
        }
        s.formula.buff_duration_formula = if duration > 0 { 3 } else { 0 };
        s.formula.buff_duration = duration;
        s.formula.detrimental = detrimental;
        s.formula.good_effect = if detrimental { 0 } else { 1 };
        s.formula.resist_type = 0;
        s.formula.target_type = 5;
        s.formula.classes = [10; 16];
        s.formula.classes[7] = 255;
        s.formula.mana = 10;
        s.range = 200.0;
        s
    }

    /// a druid of 1000 hit points and an animal of 3000 next to it
    fn fixture() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut zone = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        zone.can_combat = true;
        zone.spawns.random = Box::new(crate::random::Scripted::new(&[]));
        s.zone = Some(zone);
        s.rules.set("Spells:BaseCritChance", "0");
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 6;
        c.level = 50;
        c.pp.race = 1;
        c.name = b"Aaa".to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.pp.STA = 255;
        c.current_hp = 1000;
        c.max_hp = 1000;
        c.mana = 500;
        c.max_mana = 500;
        let me = s.entity.add_client(c);
        let foe = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 30,
                max_hp: 3000,
                current_hp: 3000,
                bodytype: 21,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ));
        s.spells
            .insert_for_test(spell(702, &[(0, -20, 0)], true, 0));
        (s, me, foe)
    }

    async fn land(s: &mut Server, caster: u16, target: u16, spell: SpellData) {
        let id = spell.id;
        s.spells.insert_for_test(spell);
        let spell = s.spells.get(id).unwrap().clone();
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, target, &mob, &spell).await;
    }

    fn hp(s: &Server, id: u16) -> i64 {
        s.mob_hp(id).unwrap().0
    }

    fn has_buff(s: &Server, id: u16, spell: u16) -> bool {
        s.entity
            .mob_ref(id)
            .unwrap()
            .buffs
            .slots
            .iter()
            .flatten()
            .any(|b| b.row.spell_id == spell)
    }

    /// was the client sent a line with `text`? (the lines are then forgotten)
    fn told(s: &mut Server, id: u16, text: &str) -> bool {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let found = c.outbox.iter().any(|(op, b)| {
            *op == OP_SpecialMesg && b.windows(text.len()).any(|w| w == text.as_bytes())
        });
        c.outbox.clear();
        found
    }

    #[tokio::test]
    async fn a_spell_lands_only_on_a_target_that_meets_its_restriction() {
        let (mut s, me, foe) = fixture();
        let m = s.restriction_mob(foe).unwrap();
        assert_eq!((m.body, m.class, m.level, m.is_client), (21, 1, 30, false));
        assert_eq!((m.hp_ratio, m.mana_ratio, m.engaged), (100.0, 100.0, false));
        // a nuke for the undead
        let mut bane = spell(900, &[(0, -50, 0)], true, 0);
        bane.cast_restriction = r::IS_UNDEAD;
        land(&mut s, me, foe, bane.clone()).await;
        assert_eq!(hp(&s, foe), 3000);
        assert!(told(&mut s, me, "This spell will only work on undead."));
        s.entity.npcs.get_mut(&foe).unwrap().bodytype = 3;
        land(&mut s, me, foe, bane).await;
        assert_eq!(hp(&s, foe), 2950);
        assert!(!told(&mut s, me, "This spell will only work on undead."));
        // a hit point effect with a restriction in its limit: the finisher under 20 percent, next
        // to a part that always hurts
        let finisher = spell(
            901,
            &[(0, -10, 0), (0, -500, r::IS_HP_LESS_THAN_20_PCT)],
            true,
            0,
        );
        land(&mut s, me, foe, finisher.clone()).await;
        assert_eq!(hp(&s, foe), 2940);
        s.set_mob_hp(foe, 600);
        land(&mut s, me, foe, finisher).await;
        assert_eq!(hp(&s, foe), 90);
    }

    #[tokio::test]
    async fn a_requirement_trigger_waits_for_its_restriction() {
        let (mut s, me, foe) = fixture();
        // on the NPC: once it is at or under half its hit points, 702 hurts it by 20
        land(
            &mut s,
            me,
            foe,
            spell(910, &[(442, 702, r::IS_HP_LESS_THAN_50_PCT)], true, 100),
        )
        .await;
        assert!(has_buff(&s, foe, 910));
        s.apply_spell_damage(me, foe, 1000, 702, false).await;
        assert_eq!(hp(&s, foe), 2000);
        assert!(has_buff(&s, foe, 910));
        s.apply_spell_damage(me, foe, 600, 702, false).await;
        assert_eq!(hp(&s, foe), 1400 - 20);
        assert!(!has_buff(&s, foe, 910));
        // nothing is left to trigger
        s.apply_spell_damage(me, foe, 100, 702, false).await;
        assert_eq!(hp(&s, foe), 1280);
        // on the caster: mana at or under 40 percent, looked at when a spell has taken mana
        s.spells
            .insert_for_test(spell(703, &[(0, -40, 0)], true, 0));
        land(
            &mut s,
            me,
            me,
            spell(911, &[(443, 703, r::IS_MANA_BELOW_40_PCT)], false, 100),
        )
        .await;
        let drain = spell(912, &[(15, -350, 0)], true, 0);
        s.try_trigger_on_cast_requirement(me).await;
        assert!(has_buff(&s, me, 911));
        land(&mut s, foe, me, drain).await;
        assert_eq!(s.entity.clients[&me].mana, 150);
        assert!(!has_buff(&s, me, 911));
        assert_eq!(hp(&s, me), 960);
    }

    #[tokio::test]
    async fn a_cast_begins_only_when_caster_and_target_meet_the_restrictions() {
        let (mut s, me, foe) = fixture();
        let casting = |s: &Server| s.entity.clients[&me].casting.is_casting();
        let begin = |s: &mut Server, spell: SpellData| {
            // (no fizzle)
            s.zone.as_mut().unwrap().spawns.random =
                Box::new(crate::random::Scripted::new(&[1000.0; 8]));
            let c = s.entity.clients.get_mut(&me).unwrap();
            c.casting.active = None;
            c.pp.mem_spells[0] = u32::from(spell.id);
            let mut r: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
            r.spell_id = u32::from(spell.id);
            r.inventoryslot = 0xFFFF;
            r.target_id = u32::from(foe);
            s.spells.insert_for_test(spell);
            eq_rof2::pod::to_vec(&r)
        };
        // the caster may not ride
        let mut afoot = spell(920, &[(0, -5, 0)], true, 0);
        afoot.formula.cast_time = 3000;
        afoot.caster_requirement = r::IS_NOT_ON_HORSE;
        let packet = begin(&mut s, afoot.clone());
        s.handle_cast_spell(me, &packet).await;
        assert!(casting(&s));
        s.entity.clients.get_mut(&me).unwrap().horse_id = 9;
        let packet = begin(&mut s, afoot);
        s.handle_cast_spell(me, &packet).await;
        assert!(!casting(&s));
        assert!(told(
            &mut s,
            me,
            "Your spell would not take hold on your target."
        ));
        // the target has to be a plant
        s.entity.clients.get_mut(&me).unwrap().horse_id = 0;
        let mut weed = spell(921, &[(0, -5, 0)], true, 0);
        weed.formula.cast_time = 3000;
        weed.cast_restriction = r::IS_PLANT;
        let packet = begin(&mut s, weed.clone());
        s.handle_cast_spell(me, &packet).await;
        assert!(!casting(&s));
        assert!(told(&mut s, me, "This spell will only work on plants."));
        s.entity.npcs.get_mut(&foe).unwrap().bodytype = 25;
        let packet = begin(&mut s, weed);
        s.handle_cast_spell(me, &packet).await;
        assert!(casting(&s));
    }
}
