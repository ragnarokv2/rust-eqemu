//! Consumers of AA and spell bonuses that the zone parsed but nothing read (the `aabonuses.*` /
//! `spellbonuses.*` of upstream 1d9cb5c that this port keeps as the AA ranks and the buffs themselves).
//!
//! Every effect is read straight from the AA ranks of a client (`aa_effects`) and from the buffs of a mob
//! (`buff_effects`); `bonus_sum` and `bonus_max` give what `aabonuses + spellbonuses` hold for the effect
//! (the item bonuses are not computed in this port).

use crate::Server;
use crate::pets::PetOwnerBonus;

/// `PetAvoidance` 215, `PetCriticalHit` 218, `PetMeleeMitigation` 397
const SE_PET_AVOIDANCE: i32 = 215;
const SE_PET_CRITICAL_HIT: i32 = 218;
const SE_PET_MELEE_MITIGATION: i32 = 397;
const SE_MITIGATE_DAMAGE_SHIELD: i32 = 305;
/// how often a pet re-reads its owner's bonuses (ms)
const PET_BONUS_REFRESH_MS: u32 = 3000;

impl Server {
    /// The (base value, limit value) of effect `effect` on every AA rank of a client.
    pub(crate) fn aa_effects(&self, id: u16, effect: i32) -> Vec<(i32, i32)> {
        let (Some(c), Some(z)) = (self.entity.clients.get(&id), self.zone.as_ref()) else {
            return vec![];
        };
        c.aa.ranks
            .iter()
            .filter_map(|(&aa, &(points, _))| z.aa.ability_and_rank(aa, points as i32))
            .flat_map(|(_, r)| r.effects.iter())
            .filter(|e| e.effect_id == effect)
            .map(|e| (e.base_value, e.limit_value))
            .collect()
    }

    /// The (value, limit value, max value) of effect `effect` on every buff of a mob.
    pub(crate) fn buff_effects(&mut self, id: u16, effect: i32) -> Vec<(i32, i32, i32)> {
        if !self.has_buff_effect(id, effect) {
            return vec![];
        }
        let Some(mob) = self.spell_mob(id) else {
            return vec![];
        };
        let mut out = vec![];
        let Some(z) = self.zone.as_mut() else {
            return out;
        };
        let Some(m) = self.entity.mob_ref(id) else {
            return out;
        };
        let mut rng = crate::combat::FormulaRandom(z.spawns.random.as_mut());
        for b in m.buffs.slots.iter().flatten() {
            let Some(sd) = self.spells.get(b.row.spell_id) else {
                continue;
            };
            for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                if e == effect {
                    let v = crate::buffs::value(self.rules.f(), &mob, &sd.formula, i, b, &mut rng);
                    out.push((
                        v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                        sd.limit_value[i],
                        sd.formula.max_value[i],
                    ));
                }
            }
        }
        out
    }

    /// `DSMitigationOffHand` (SE MitigateDamageShield 305): the AA's value made positive, plus the buffs'
    /// (a negative value takes the spell's max value when that is positive; a bard song's).
    pub(crate) fn ds_mitigation_off_hand(&mut self, id: u16) -> i32 {
        let aa: i32 = self
            .aa_effects(id, SE_MITIGATE_DAMAGE_SHIELD)
            .iter()
            .fold(0i32, |a, e| a.wrapping_add(e.0.wrapping_abs()));
        let sp: i32 = self
            .buff_effects(id, SE_MITIGATE_DAMAGE_SHIELD)
            .iter()
            .fold(0i32, |a, e| {
                a.wrapping_add(if e.2 > 0 && e.0 < 0 { e.2 } else { e.0 })
            });
        aa.wrapping_add(sp)
    }

    /// `GiveDoubleRiposte[DOUBLE_RIPOSTE_CHANCE]` (SE 224, limit value 0): the best chance of the AAs plus the
    /// best of the buffs (the skill attack riposte, limit value above 0, is not ported).
    pub(crate) fn give_double_riposte_chance(&mut self, id: u16) -> i32 {
        let best = |v: Vec<(i32, i32)>| v.into_iter().filter(|e| e.1 == 0).map(|e| e.0).max();
        let aa = best(self.aa_effects(id, 224));
        let sp = best(
            self.buff_effects(id, 224)
                .into_iter()
                .map(|e| (e.0, e.1))
                .collect(),
        );
        aa.unwrap_or(0).max(0).wrapping_add(sp.unwrap_or(0).max(0))
    }

    /// `aabonuses.X + spellbonuses.X` of an additive effect; with `limit`, only the entries of that limit
    /// value (the per-skill and per-stat arrays).
    pub(crate) fn bonus_sum_limit(&mut self, id: u16, effect: i32, limit: Option<i32>) -> i32 {
        let mut all = self.aa_effects(id, effect);
        all.extend(self.buff_effects(id, effect).iter().map(|e| (e.0, e.1)));
        all.iter()
            .filter(|(_, l)| limit.is_none_or(|x| x == *l))
            .fold(0i32, |a, (v, _)| a.wrapping_add(*v))
    }

    /// The owner-side bonuses of a client's pet: `GetPetACBonusFromOwner`, `GetPetAvoidanceBonusFromOwner`
    /// and what `TryPetCriticalHit` reads (the item bonuses are not computed).
    fn pet_owner_bonus(&mut self, owner: u16, now: u32) -> PetOwnerBonus {
        let mut b = PetOwnerBonus {
            at: Some(now),
            ..Default::default()
        };
        if !self.entity.clients.contains_key(&owner) {
            return b;
        }
        b.ac = self.bonus_sum_limit(owner, SE_PET_MELEE_MITIGATION, None);
        b.avoidance = self.bonus_sum_limit(owner, SE_PET_AVOIDANCE, None);
        b.crit_chance = self
            .rules
            .i("Combat:PetBaseCritChance")
            .wrapping_add(self.bonus_sum_limit(owner, SE_PET_CRITICAL_HIT, None));
        if b.crit_chance > 0
            && let Some(c) = self.entity.clients.get(&owner)
        {
            let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
            b.crit_dmg_mod = (0..79)
                .map(|s| i32::from(self.rules.f().crit_dmg_mod(&m, s)))
                .collect();
        }
        b
    }

    /// The pets re-read their owner's bonuses every 3 s (and when they appear).
    pub(crate) fn refresh_pet_owner_bonuses(&mut self) {
        let now = crate::timer::current_time();
        let due: Vec<(u16, u16)> = self
            .entity
            .npcs
            .iter()
            .filter_map(|(&id, n)| {
                let p = n.pet.as_ref()?;
                p.owner_bonus
                    .at
                    .is_none_or(|t| now.wrapping_sub(t) >= PET_BONUS_REFRESH_MS)
                    .then_some((id, p.owner))
            })
            .collect();
        for (id, owner) in due {
            let b = self.pet_owner_bonus(owner, now);
            if let Some(p) = self.entity.npcs.get_mut(&id).and_then(|n| n.pet.as_mut()) {
                p.owner_bonus = b;
            }
        }
    }

    /// `Client::BreakSneakWhenCastOn`: a hostile spell cast on a hidden player makes the client drop the hide,
    /// unless the spell is aimed at the caster's target or `NoBreakAESneak` (SE 325) rolls (the chance
    /// grows by `Spells:BreakSneakWhenCastOn` when the spell was resisted).
    pub(crate) fn break_sneak_when_cast_on(&mut self, id: u16, caster: u16, resisted: bool) {
        if !self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.combat.hidden)
        {
            return;
        }
        let casters_target = self
            .entity
            .clients
            .get(&caster)
            .and_then(|c| c.combat.target)
            .or_else(|| self.entity.npcs.get(&caster).and_then(|n| n.combat.target))
            == Some(id);
        if !casters_target {
            let mut chance = f64::from(self.bonus_max(id, 325));
            if resisted {
                chance *= f64::from(self.rules.r("Spells:BreakSneakWhenCastOn"));
            }
            if chance != 0.0 && self.roll_percent(chance as i64) {
                return;
            }
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(eq_rof2::ops::OP_CancelSneakHide, vec![]);
        }
    }

    /// `RaiseSkillCap[skill]`-style arrays: the best entry of that limit value among the AAs plus the best
    /// among the buffs (a limit value above `HIGHEST_SKILL` is ignored, a negative value never wins).
    pub(crate) fn bonus_max_limit(&mut self, id: u16, effect: i32, limit: i32) -> i32 {
        let best = |v: Vec<(i32, i32)>| {
            v.into_iter()
                .filter(|e| e.1 == limit)
                .map(|e| e.0)
                .max()
                .unwrap_or(0)
                .max(0)
        };
        let aa = best(self.aa_effects(id, effect));
        let sp = best(
            self.buff_effects(id, effect)
                .into_iter()
                .map(|e| (e.0, e.1))
                .collect(),
        );
        aa.wrapping_add(sp)
    }

    /// `aabonuses.X + spellbonuses.X` of a "highest value wins" effect: the AA's best and the buffs' best.
    pub(crate) fn bonus_max(&mut self, id: u16, effect: i32) -> i32 {
        let aa = self.aa_effects(id, effect).iter().map(|e| e.0).max();
        let sp = self.buff_effects(id, effect).iter().map(|e| e.0).max();
        aa.unwrap_or(0).max(0).wrapping_add(sp.unwrap_or(0).max(0))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::buffs::Buff;
    use crate::spell_effects::tests::{spell, zone_fixture};
    use eq_db_repos::tables::character_buffs::CharacterBuffs;

    pub(crate) fn put(s: &mut crate::Server, id: u16, slot: usize, spell: u16) {
        let row = CharacterBuffs {
            spell_id: spell,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        let b = s.buffs_mut(id).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[slot] = Some(Buff { row, caster: 0 });
    }

    /// The tradeskill effects of a buff: the sum per limit value (the skill), the sum of all, the best.
    #[test]
    fn buff_effects_sum_per_limit_and_pick_the_best() {
        let (mut s, c, _) = zone_fixture();
        // ReduceTradeskillFail 10 for baking (60) and 5 for brewing (65), TradeSkillMastery 2 and 4
        let mut a = spell(900, 268, 10, 100, false);
        a.limit_value[0] = 60;
        let mut b = spell(901, 268, 5, 100, false);
        b.limit_value[0] = 65;
        let m1 = spell(902, 263, 2, 100, false);
        let m2 = spell(903, 263, 4, 100, false);
        for (i, sp) in [a, b, m1, m2].into_iter().enumerate() {
            let id = sp.id;
            s.spells.insert_for_test(sp);
            put(&mut s, c, i, id);
        }
        assert_eq!(s.bonus_sum_limit(c, 268, Some(60)), 10);
        assert_eq!(s.bonus_sum_limit(c, 268, Some(65)), 5);
        assert_eq!(s.bonus_sum_limit(c, 268, Some(59)), 0);
        assert_eq!(s.bonus_sum_limit(c, 268, None), 15);
        assert_eq!(s.bonus_max(c, 263), 4);
        // nothing there: 0
        assert_eq!(s.bonus_sum_limit(c, 331, None), 0);
        assert_eq!(s.bonus_max(c, 331), 0);
    }

    /// `TryPetCriticalHit`: a pet crits only with the owner's chance, for (damage + 5) * (170 + the owner's
    /// crit damage mod) / 100.
    #[test]
    fn a_pet_crits_with_its_owners_chance() {
        use crate::combat::FormulaRandom;
        use crate::random::Scripted;
        use eq_formulas::combat::{CRITICAL_HIT_MSG, DamageHitInfo};
        let (s, _, _) = zone_fixture();
        let defender = eq_formulas::Mob::default();
        let mut pet = eq_formulas::Mob {
            is_pet: true,
            pet_owner_client: true,
            ..Default::default()
        };
        let swing = |pet: &eq_formulas::Mob, roll: f64| {
            let mut hit = DamageHitInfo {
                damage_done: 100,
                ..Default::default()
            };
            let mut sc = Scripted::new(&[roll]);
            s.rules.f().try_critical_hit(
                pet,
                &s.rules.formula,
                &defender,
                &mut hit,
                &mut FormulaRandom(&mut sc),
            );
            hit
        };
        // no owner bonus: no crit, whatever the roll
        assert_eq!(swing(&pet, 0.0).damage_done, 100);
        pet.pet_crit_chance = 30;
        pet.owner_crit_dmg_mod[hit_skill()] = 30;
        let hit = swing(&pet, 29.0);
        assert_eq!(hit.damage_done, 105 * 200 / 100);
        assert_eq!(hit.critical_type, CRITICAL_HIT_MSG);
        // a roll of 30 or more misses the chance
        assert_eq!(swing(&pet, 30.0).damage_done, 100);
    }

    fn hit_skill() -> usize {
        eq_formulas::combat::DamageHitInfo::default().skill
    }

    /// A pet reads PetMeleeMitigation, PetAvoidance and PetCriticalHit from its owner's buffs.
    #[test]
    fn a_pet_takes_its_owners_pet_bonuses() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        let (mut s, c, _) = zone_fixture();
        for (i, (id, se, v)) in [(910u16, 397, 20), (911, 215, 7), (912, 218, 15)]
            .into_iter()
            .enumerate()
        {
            s.spells.insert_for_test(spell(id, se, v, 100, false));
            put(&mut s, c, i, id);
        }
        let mut n = Npc::new(
            std::sync::Arc::new(NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [1.0; 4],
            None,
        );
        n.pet = Some(crate::pets::PetState::new(c, b"Owner".to_vec(), 0, 0, 0));
        let pet = s.add_npc(n);
        s.refresh_pet_owner_bonuses();
        let b = s.entity.npcs[&pet]
            .pet
            .as_ref()
            .unwrap()
            .owner_bonus
            .clone();
        assert_eq!((b.ac, b.avoidance, b.crit_chance), (20, 7, 15));
        assert_eq!(b.crit_dmg_mod.len(), 79);
        // the combat view of the pet carries them
        let m = crate::combat::npc_mob(&s.entity.npcs[&pet], &s.combat_data, &s.rules);
        assert_eq!(
            (m.pet_ac_bonus, m.pet_avoidance_bonus, m.pet_crit_chance),
            (20, 7, 15)
        );
    }

    /// RaiseSkillCap (247) reads the entry of the asked skill, the best of the buffs; SecondaryForte is
    /// an AA bonus only; ReduceFallDamage and TrapCircumvention add up.
    #[tokio::test]
    async fn skill_cap_fall_damage_and_trap_bonuses_are_read() {
        let (mut s, c, _) = zone_fixture();
        let mut a = spell(920, 247, 5, 100, false);
        a.limit_value[0] = 10;
        let mut b = spell(921, 247, 8, 100, false);
        b.limit_value[0] = 10;
        let mut o = spell(922, 247, 50, 100, false);
        o.limit_value[0] = 11;
        for (i, sp) in [a, b, o].into_iter().enumerate() {
            let id = sp.id;
            s.spells.insert_for_test(sp);
            put(&mut s, c, i, id);
        }
        // skill 10 is no specialization: the cap is only raised by the best buff
        assert_eq!(s.max_skill_after_specialization(c, 10, 200).await, 208);
        assert_eq!(s.max_skill_after_specialization(c, 12, 200).await, 200);
        s.spells.insert_for_test(spell(923, 228, 40, 100, false));
        s.spells.insert_for_test(spell(924, 245, 20, 100, false));
        put(&mut s, c, 3, 923);
        assert_eq!(s.bonus_sum_limit(c, 228, None), 40);
        put(&mut s, c, 3, 924);
        assert_eq!(s.bonus_sum_limit(c, 245, None), 20);
    }

    /// BreakSneakWhenCastOn: an AE spell at a hidden player drops the hide; NoBreakAESneak (SE 325) at
    /// 100 % keeps it, and a spell aimed at the caster's target always drops it.
    #[test]
    fn an_ae_spell_breaks_hide_unless_no_break_ae_sneak_rolls() {
        let (mut s, c, npc) = zone_fixture();
        let dropped = |s: &mut crate::Server| {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            let n = cl
                .outbox
                .iter()
                .filter(|(o, _)| *o == eq_rof2::ops::OP_CancelSneakHide)
                .count();
            cl.outbox.clear();
            n == 1
        };
        s.entity.clients.get_mut(&c).unwrap().combat.hidden = true;
        s.break_sneak_when_cast_on(c, npc, false);
        assert!(dropped(&mut s));
        s.spells.insert_for_test(spell(940, 325, 100, 100, false));
        put(&mut s, c, 0, 940);
        s.break_sneak_when_cast_on(c, npc, false);
        assert!(!dropped(&mut s));
        // the NPC's target is the hidden player: no chance to avoid it
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(c);
        s.break_sneak_when_cast_on(c, npc, false);
        assert!(dropped(&mut s));
        // a player that is not hidden gets nothing
        s.entity.clients.get_mut(&c).unwrap().combat.hidden = false;
        s.break_sneak_when_cast_on(c, npc, false);
        assert!(!dropped(&mut s));
    }
}
