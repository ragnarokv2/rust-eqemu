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
    /// The (base value, limit value) of effect `effect` on every AA rank of a client (or of an NPC a script
    /// gave ranks).
    pub(crate) fn aa_effects(&self, id: u16, effect: i32) -> Vec<(i32, i32)> {
        let ranks = self
            .entity
            .clients
            .get(&id)
            .map(|c| &c.aa.ranks)
            .or_else(|| {
                self.entity
                    .npcs
                    .get(&id)
                    .and_then(|n| n.aa.as_ref())
                    .map(|a| &a.ranks)
            });
        let (Some(ranks), Some(z)) = (ranks, self.zone.as_ref()) else {
            return vec![];
        };
        ranks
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
        let casters = self.buff_casters(id);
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
                    let v = crate::buffs::bonus_value(
                        self.rules.f(),
                        &self.rules.formula,
                        &mob,
                        b.row.spell_id,
                        &sd.formula,
                        i,
                        b,
                        None,
                        &casters,
                        &mut rng,
                    );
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

    /// `GiveDoubleRiposte[DOUBLE_RIPOSTE_SKILL_ATK_CHANCE]` and `[DOUBLE_RIPOSTE_SKILL]` (SE 224 with a limit
    /// value above 0, AAs only): the chance and the skill of the skill attack a riposte adds; the first of the
    /// best chances, as `Mob::ApplyAABonuses` keeps it.
    pub(crate) fn skill_riposte(&self, id: u16) -> Option<(i32, usize)> {
        let mut best: Option<(i32, usize)> = None;
        for (chance, skill) in self.aa_effects(id, 224) {
            if skill > 0 && best.map_or(0, |b| b.0) < chance {
                best = Some((chance, skill as usize));
            }
        }
        best
    }

    /// `GiveDoubleRiposte[DOUBLE_RIPOSTE_CHANCE]` (SE 224, limit value 0): the best chance of the AAs plus the
    /// best of the buffs (the skill attack riposte, limit value above 0, is `skill_riposte`).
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

    /// The (value, limit value) of `effect` in the worn effects and the focus items of a client
    /// (`itembonuses`).
    pub(crate) fn item_effects(&self, id: u16, effect: i32) -> Vec<(i32, i32)> {
        self.entity.clients.get(&id).map_or(vec![], |c| {
            c.vitals
                .worn_all
                .iter()
                .filter(|f| f.id == effect)
                .map(|f| (f.value, f.limit))
                .collect()
        })
    }

    /// `aabonuses.X + spellbonuses.X + itembonuses.X` of an additive effect; with `limit`, only the entries of
    /// that limit value (the per-skill and per-stat arrays).
    pub(crate) fn bonus_sum_limit(&mut self, id: u16, effect: i32, limit: Option<i32>) -> i32 {
        let mut all = self.aa_effects(id, effect);
        all.extend(self.item_effects(id, effect));
        all.extend(self.buff_effects(id, effect).iter().map(|e| (e.0, e.1)));
        all.iter()
            .filter(|(_, l)| limit.is_none_or(|x| x == *l))
            .fold(0i32, |a, (v, _)| a.wrapping_add(*v))
    }

    /// The owner-side bonuses of a client's pet: `Mob::GetPetACBonusFromOwner`,
    /// `Mob::GetPetAvoidanceBonusFromOwner`, `Mob::GetPetATKBonusFromOwner` and what `TryPetCriticalHit` reads (the item bonuses are not computed).
    fn pet_owner_bonus(&mut self, owner: u16, now: u32) -> PetOwnerBonus {
        let mut b = PetOwnerBonus {
            at: Some(now),
            ..Default::default()
        };
        // the owner of a client's or a bot's pet (the item bonuses of a bot are not computed here)
        if !self.entity.clients.contains_key(&owner)
            && !self
                .entity
                .npcs
                .get(&owner)
                .is_some_and(|n| n.bot.is_some())
        {
            return b;
        }
        b.ac = self.bonus_sum_limit(owner, SE_PET_MELEE_MITIGATION, None);
        b.avoidance = self.bonus_sum_limit(owner, SE_PET_AVOIDANCE, None);
        b.atk = self.bonus_sum_limit(owner, 494, None);
        b.crit_chance = self
            .rules
            .i("Combat:PetBaseCritChance")
            .wrapping_add(self.bonus_sum_limit(owner, SE_PET_CRITICAL_HIT, None));
        // Pet_Crit_Melee_Damage_Pct_Owner (474): the owner's AAs, worn effects and buffs
        b.crit_dmg_pct = self.bonus_sum_limit(owner, 474, None);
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
                let (b, owner) = match (&n.pet, &n.swarm) {
                    (Some(p), _) => (&p.owner_bonus, p.owner),
                    // a swarm pet crits with its owner's pet bonuses too
                    (None, Some(s)) => (&s.owner_bonus, s.owner),
                    _ => return None,
                };
                b.at.is_none_or(|t| now.wrapping_sub(t) >= PET_BONUS_REFRESH_MS)
                    .then_some((id, owner))
            })
            .collect();
        for (id, owner) in due {
            let b = self.pet_owner_bonus(owner, now);
            if let Some(n) = self.entity.npcs.get_mut(&id) {
                if let Some(p) = n.pet.as_mut() {
                    p.owner_bonus = b;
                } else if let Some(s) = n.swarm.as_mut() {
                    s.owner_bonus = b;
                }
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

    /// `CalcBonuses`: `if (GetMaxXTargets() != 5 + aabonuses.extra_xtargets) SetMaxXTargets(...)`. The AA
    /// IncreaseExtTargetWindow (SE 426) adds extra rows to the extended target window.
    pub(crate) fn wanted_max_xtargets(&self, id: u16) -> u8 {
        let extra = self
            .aa_effects(id, 426)
            .iter()
            .fold(0i32, |a, e| a.wrapping_add(e.0));
        (i32::from(crate::xtargets::DEFAULT_MAX) + extra).clamp(0, 255) as u8
    }

    pub(crate) fn sync_max_xtargets(&mut self, id: u16) {
        let want = self.wanted_max_xtargets(id);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.xt.max == want {
            return;
        }
        // Client::SetMaxXTargets: the slots above the new maximum go back to Auto, the client is told
        c.xt.max = want;
        for s in c.xt.slots.iter_mut().skip(usize::from(want)) {
            *s = Default::default();
        }
        let mut p = u32::from(want).to_le_bytes().to_vec();
        p.extend(0u32.to_le_bytes());
        c.queue(eq_rof2::ops::OP_XTargetResponse, p);
    }

    /// `Mob::GetMemoryBlurChance`: the caster's charisma and level add to the base chance, then the
    /// IncreaseChanceMemwipe bonus (SE 242) scales the result.
    pub(crate) fn memory_blur_chance(&mut self, caster: u16, base: i64) -> i64 {
        let Some(m) = self.spell_mob(caster) else {
            return base;
        };
        let cha_mod = (m.cha / 10).min(15);
        let lvl_mod = match m.level {
            0..=16 => 100,
            54.. => 25,
            l => 100 - (i32::from(l) - 16) * 2,
        };
        let chance = i64::from(cha_mod + lvl_mod) + base;
        let bonus = i64::from(self.bonus_sum_limit(caster, 242, None));
        chance + chance * bonus / 100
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
        let item = best(self.item_effects(id, effect));
        let sp = best(
            self.buff_effects(id, effect)
                .into_iter()
                .map(|e| (e.0, e.1))
                .collect(),
        );
        aa.wrapping_add(item).wrapping_add(sp)
    }

    /// `aabonuses.X + spellbonuses.X` of a "highest value wins" effect: the AA's best and the buffs' best.
    pub(crate) fn bonus_max(&mut self, id: u16, effect: i32) -> i32 {
        let aa = self.aa_effects(id, effect).iter().map(|e| e.0).max();
        let item = self.item_effects(id, effect).iter().map(|e| e.0).max();
        let sp = self.buff_effects(id, effect).iter().map(|e| e.0).max();
        aa.unwrap_or(0)
            .max(0)
            .wrapping_add(item.unwrap_or(0).max(0))
            .wrapping_add(sp.unwrap_or(0).max(0))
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

    /// Mob::BuffFadeNonPersistDeath of Client::Death: the client is already marked dead, and its buffs still fade.
    /// Before, a dead client had no formula mob and kept every buff.
    #[test]
    fn a_dead_clients_buffs_fade_at_death() {
        let (mut s, c, _) = zone_fixture();
        s.spells.insert_for_test(spell(905, 4, 20, 100, false));
        put(&mut s, c, 0, 905);
        s.cl(c).unwrap().combat.dead = true;
        s.fade_non_persist_buffs(c);
        assert!(s.entity.clients[&c].buffs.slots.iter().all(Option::is_none));
    }

    /// `Mob::BuffFadeDetrimental` (a GM's `Client::Death`): the detrimental buffs fade, the beneficial stay. Before,
    /// there was no such fade.
    #[test]
    fn fading_the_detrimental_buffs_keeps_the_beneficial() {
        let (mut s, c, _) = zone_fixture();
        let mut good = spell(905, 4, 20, 100, false);
        good.formula.good_effect = 1;
        s.spells.insert_for_test(good);
        s.spells.insert_for_test(spell(906, 4, 20, 100, true));
        put(&mut s, c, 0, 905);
        put(&mut s, c, 1, 906);
        s.fade_detrimental_buffs(c);
        let slots = &s.entity.clients[&c].buffs.slots;
        assert!(slots[0].is_some() && slots[1].is_none());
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

    /// `TryPetCriticalHit`: a pet crits only with the owner's chance, for (damage + 5) * (170 + the pet's own
    /// `GetCritDmgMod` + the owner's Pet_Crit_Melee_Damage_Pct_Owner) / 100.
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
        pet.pet_crit_dmg_pct_owner = 30;
        pet.aabonuses.crit_dmg_mod[hit_skill()] = 10;
        let hit = swing(&pet, 29.0);
        assert_eq!(hit.damage_done, 105 * 210 / 100);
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
        for (i, (id, se, v)) in [
            (910u16, 397, 20),
            (911, 215, 7),
            (912, 218, 15),
            (913, 494, 9),
        ]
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
        assert_eq!((b.ac, b.avoidance, b.crit_chance, b.atk), (20, 7, 15, 9));
        assert_eq!(b.crit_dmg_pct, 0);
        // the combat view of the pet carries them
        let m = crate::combat::npc_mob(&s.entity.npcs[&pet], &s.combat_data, &s.rules);
        assert_eq!(
            (m.pet_ac_bonus, m.pet_avoidance_bonus, m.pet_crit_chance),
            (20, 7, 15)
        ); // a swarm pet of the same owner crits as a pet with the owner's chance (TryPetCriticalHit)
        let mut w = Npc::new(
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
        w.swarm = Some(crate::pet_kinds::SwarmInfo {
            owner: c,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        let swarm = s.add_npc(w);
        s.refresh_pet_owner_bonuses();
        let m = crate::combat::npc_mob(&s.entity.npcs[&swarm], &s.combat_data, &s.rules);
        assert_eq!((m.swarm_owner, m.pet_crit_chance), (c, 15));
        // Mob::GetPetACBonusFromOwner / GetPetAvoidanceBonusFromOwner / GetPetATKBonusFromOwner read the swarm
        // owner too. Before, a swarm pet got none of the owner's pet AC, avoidance and attack.
        assert_eq!(
            (m.pet_ac_bonus, m.pet_avoidance_bonus, m.pet_atk_bonus),
            (20, 7, 9)
        );
    }

    /// A skill-up is saved when the packet that earned it has been handled (upstream's SetSkill saves at once), not at
    /// the next fight.
    #[tokio::test]
    async fn a_skill_up_is_saved_after_the_packet_that_earned_it() {
        let (mut s, c, _) = zone_fixture();
        s.skill_saves.push((1, 40, 11));
        s.handle_packet(c, eq_rof2::ops::OP_SenseHeading, &[]).await;
        assert!(s.skill_saves.is_empty());
    }

    /// Client::CheckIncreaseSkill asks GetMaxSkillAfterSpecializationRules (client.cpp:3056), which resets the five
    /// specialization skills to 1 when more than one is above 50 (client.cpp:3215-3295), and leaves one alone.
    #[tokio::test]
    async fn a_skill_check_resets_too_many_specializations() {
        let (mut s, c, _) = zone_fixture();
        for k in 43..=47 {
            s.cl(c).unwrap().pp.skills[k] = 200;
        }
        s.check_increase_skill(c, 47, None, 0);
        let skills = s.cl(c).unwrap().pp.skills; // (a copy: the profile is packed)
        assert_eq!(&skills[43..=47], &[1, 1, 1, 1, 1]);
        // a single specialization stays, the others are held to 50
        s.cl(c).unwrap().pp.skills[47] = 200;
        s.check_increase_skill(c, 47, None, 0);
        let skills = s.cl(c).unwrap().pp.skills;
        assert_eq!(skills[47], 200);
        assert_eq!(s.max_skill_after_specialization(c, 43, 200), 50);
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
        assert_eq!(s.max_skill_after_specialization(c, 10, 200), 208);
        assert_eq!(s.max_skill_after_specialization(c, 12, 200), 200);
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

    /// IncreaseExtTargetWindow (SE 426, an AA) widens the extended target window; the base is 5.
    #[test]
    fn the_extended_target_window_grows_with_the_aa() {
        use crate::aa::AaData;
        use eq_db_repos::tables::{
            aa_ability::AaAbility, aa_rank_effects::AaRankEffects, aa_ranks::AaRanks,
        };
        let (mut s, c, _) = zone_fixture();
        s.zone.as_mut().unwrap().aa = std::sync::Arc::new(AaData::from_rows(
            vec![AaAbility {
                id: 70,
                first_rank_id: 700,
                classes: 65535,
                ..Default::default()
            }],
            vec![AaRanks {
                id: 700,
                cost: 1,
                level_req: 1,
                next_id: -1,
                ..Default::default()
            }],
            vec![AaRankEffects {
                rank_id: 700,
                slot: 1,
                effect_id: 426,
                base1: 3,
                base2: 0,
            }],
            vec![],
        ));
        s.sync_max_xtargets(c);
        assert_eq!(s.entity.clients[&c].xt.max, 5);
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .aa
            .ranks
            .insert(70, (1, 0));
        s.sync_max_xtargets(c);
        assert_eq!(s.entity.clients[&c].xt.max, 8);
    }

    /// GetMemoryBlurChance: charisma / 10 (at most 15) plus the level modifier (100 under level 17) plus
    /// the base chance, scaled by IncreaseChanceMemwipe.
    #[test]
    fn memory_blur_chance_uses_charisma_level_and_the_bonus() {
        let (mut s, c, _) = zone_fixture();
        let m = s.spell_mob(c).unwrap();
        let base = i64::from((m.cha / 10).min(15)) + 100 + 20;
        assert_eq!(s.memory_blur_chance(c, 20), base);
        s.spells.insert_for_test(spell(970, 242, 50, 100, false));
        put(&mut s, c, 0, 970);
        assert_eq!(s.memory_blur_chance(c, 20), base + base * 50 / 100);
    }

    /// UnfailingDivinity (SE 277) of the caster is the extra chance of the death save buff it casts.
    #[test]
    fn unfailing_divinity_sets_the_extra_death_save_chance() {
        let (mut s, c, _) = zone_fixture();
        s.spells.insert_for_test(spell(990, 277, 50, 100, false));
        put(&mut s, c, 0, 990);
        let save = spell(991, 150, 1, 100, false);
        s.spells.insert_for_test(save.clone());
        let row = CharacterBuffs {
            spell_id: 991,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        let slot = s.add_spell_buff(c, &save, Buff { row, caster: c }).unwrap();
        assert_eq!(
            s.buffs_mut(c).unwrap().slots[slot]
                .as_ref()
                .unwrap()
                .row
                .ExtraDIChance,
            50
        );
    }

    /// ReclaimPet (SE 68) gives back 75 % of the pet spell's mana, ImprovedReclaimEnergy (SE 241) replaces the
    /// 75, and the pet goes.
    #[test]
    fn reclaim_pet_returns_mana_and_releases_the_pet() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        let (mut s, c, _) = zone_fixture();
        let mut pet_spell = spell(995, 254, 0, 0, false);
        pet_spell.formula.mana = 100;
        s.spells.insert_for_test(pet_spell);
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
        n.pet = Some(crate::pets::PetState::new(c, b"Owner".to_vec(), 0, 995, 0));
        let pet = s.add_npc(n);
        {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.max_mana = 1000;
            cl.mana = 0;
        }
        s.reclaim_pet_effect(c, pet);
        assert_eq!(s.entity.clients[&c].mana, 75);
        assert!(s.entity.npcs[&pet].p_depop);
    }

    /// The percent mana effects: 522 is in ten thousandths (100 = 1 %), 525 in percent; the max value caps the
    /// amount, a negative base takes mana away.
    #[test]
    fn percent_mana_and_endurance_effects() {
        let (mut s, c, _) = zone_fixture();
        {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.max_mana = 1000;
            cl.mana = 0;
        }
        // 1 % of 1000 in ten thousandths
        s.pct_resource_effect(c, 522, 100, 0);
        assert_eq!(s.entity.clients[&c].mana, 10);
        s.pct_resource_effect(c, 522, 100, 4);
        assert_eq!(s.entity.clients[&c].mana, 14);
        s.pct_resource_effect(c, 525, -1, 0);
        assert_eq!(s.entity.clients[&c].mana, 4);
    }

    /// Shroud of Stealth (SE 256): a hide that only an NPC that sees improved hide sees through.
    #[test]
    fn improved_hide_needs_see_improved_hide() {
        let (mut s, c, npc) = zone_fixture();
        s.entity.clients.get_mut(&c).unwrap().combat.hidden = true;
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        std::sync::Arc::make_mut(&mut n.npc_type).see_hide = 1;
        // plain hide: see_hide is enough
        assert!(!s.is_invisible_to(c, npc));
        s.entity.clients.get_mut(&c).unwrap().combat.improved_hidden = true;
        assert!(s.is_invisible_to(c, npc));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        std::sync::Arc::make_mut(&mut n.npc_type).see_improved_hide = 1;
        assert!(!s.is_invisible_to(c, npc));
    }

    /// SPA 503 to 506: the slot (behind 0, front 1) follows where the attacker stands; the percent is in tenths.
    #[test]
    fn positional_damage_bonuses_pick_the_arc() {
        use eq_formulas::combat::{
            melee_dmg_position_mod, positional_dmg_amt, positional_dmg_taken,
            positional_dmg_taken_amt,
        };
        let mut m = eq_formulas::Mob::default();
        m.spellbonuses.more.melee_damage_position_mod = [250, 100];
        m.aabonuses.more.melee_damage_position_mod = [50, 0];
        m.spellbonuses.more.melee_damage_position_amt = [7, 3];
        m.behind = true;
        // (250 + 50) * 0.1
        assert_eq!(melee_dmg_position_mod(&m), 30);
        assert_eq!(positional_dmg_amt(&m), 7);
        m.behind = false;
        assert_eq!(melee_dmg_position_mod(&m), 10);
        assert_eq!(positional_dmg_amt(&m), 3);
        // the defender's side: -2000 behind caps at -100 percent
        let mut d = eq_formulas::Mob::default();
        d.spellbonuses.more.damage_taken_position_mod = [-2000, -50];
        d.spellbonuses.more.damage_taken_position_amt = [-4, 0];
        assert_eq!(positional_dmg_taken(&d, true), -100);
        assert_eq!(positional_dmg_taken(&d, false), -5);
        assert_eq!(positional_dmg_taken_amt(&d, true), -4);
        assert_eq!(positional_dmg_taken_amt(&d, false), 0);
        // the effect folds in from a buff
        let mut b = eq_formulas::StatBonuses::default();
        let fx = |id: i32, value: i32, limit: i32| crate::spell_bonuses::Fx {
            id,
            value,
            limit,
            ..Default::default()
        };
        let bm = crate::spell_bonuses::BonusMob::default();
        crate::spell_bonuses::apply_spell_bonus(&mut b, &bm, &fx(503, 100, 0));
        crate::spell_bonuses::apply_spell_bonus(&mut b, &bm, &fx(503, 300, 0));
        crate::spell_bonuses::apply_spell_bonus(&mut b, &bm, &fx(504, 2, 1));
        crate::spell_bonuses::apply_spell_bonus(&mut b, &bm, &fx(504, 2, 1));
        assert_eq!(b.more.melee_damage_position_mod, [300, 0]);
        assert_eq!(b.more.melee_damage_position_amt, [0, 4]);
    }

    /// SE 463 Shield_Target: the caster of the buff takes `percent` of each hit (the C++ keeps the odd
    /// `100 - percent` share for the shielder), the target the rest; a caster out of range loses the buff.
    #[test]
    fn shield_target_splits_a_hit_with_the_buff_caster() {
        use eq_formulas::combat::DamageHitInfo;
        let (mut s, c, npc) = zone_fixture();
        let mut shield = spell(996, 463, 70, 100, false);
        // a single target spell: the area types around the caster have no target to check as a cast begins
        shield.formula.target_type = 5;
        s.spells.insert_for_test(shield);
        // the shielded client carries the buff of the npc
        let row = CharacterBuffs {
            spell_id: 996,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        let b = s.buffs_mut(c).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[2] = Some(Buff { row, caster: npc });
        s.recalculate_buffs(c);
        assert_eq!(
            s.entity.clients[&c].buffs.stats.more.shield_target_spa,
            [70, 2]
        );
        let hit = DamageHitInfo {
            damage_done: 100,
            ..Default::default()
        };
        let (shielder, taken, rest) = s.shield_plan(c, &hit).unwrap();
        assert_eq!(
            (shielder, taken.damage_done, rest.damage_done),
            (npc, 70, 30)
        );
        // it cannot be cast on oneself
        let sp = s.spells.get(996).unwrap().clone();
        assert!(s.target_restriction_fails(c, c, &sp));
        assert!(!s.target_restriction_fails(c, npc, &sp));
        // too far (a range of 0 plus 5)
        s.entity.npcs.get_mut(&npc).unwrap().position = [500.0, 0.0, 0.0, 0.0];
        assert!(s.shield_plan(c, &hit).is_none());
        assert!(s.entity.clients[&c].buffs.slots[2].is_none());
    }

    /// SE 477 / 478: the caster goes to the front or the back of the rampage list of an NPC that hates it.
    #[test]
    fn the_rampage_list_moves_the_caster() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        let (mut s, c, _) = zone_fixture();
        let mut n = Npc::new(
            std::sync::Arc::new(NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                special_abilities: "3,1".into(),
                ..Default::default()
            }),
            0,
            [1.0; 4],
            None,
        );
        n.combat.rampage = vec![7, c, 9];
        n.combat.hate.add(c, 10, 0);
        let npc = s.add_npc(n);
        s.set_rampage_list(c, true);
        assert_eq!(s.entity.npcs[&npc].combat.rampage, vec![c, 7, 9]);
        s.set_rampage_list(c, false);
        assert_eq!(s.entity.npcs[&npc].combat.rampage, vec![7, 9, c]);
        // an NPC that does not hate the caster is left alone
        s.entity.npcs.get_mut(&npc).unwrap().combat.hate = Default::default();
        s.set_rampage_list(c, true);
        assert_eq!(s.entity.npcs[&npc].combat.rampage, vec![7, 9, c]);
    }

    /// SE 509 Health_Transfer: the target loses the caster's max hit points per mille of the limit value, the
    /// caster pays its base value per mille when the cast ends.
    #[tokio::test]
    async fn health_transfer_hurts_the_target_and_the_caster_pays() {
        let (mut s, c, npc) = zone_fixture();
        let mut sp = spell(997, 509, 100, 0, true);
        sp.limit_value[0] = -50;
        let sp = std::sync::Arc::new(sp);
        s.spells.insert_for_test((*sp).clone());
        s.entity.clients.get_mut(&c).unwrap().max_hp = 10_000;
        s.set_hp_and_send(c, 10_000);
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.max_hp = 10_000;
            n.current_hp = 10_000;
        }
        let (_, max) = s.mob_hp(c).unwrap();
        let (npc_before, _) = s.mob_hp(npc).unwrap();
        s.health_transfer_effect(c, npc, -50, 997).await;
        let amt = (max * 50 / 1000).abs();
        assert_eq!(s.mob_hp(npc).unwrap().0, npc_before - amt);
        s.apply_health_transfer_damage(c, &sp).await;
        // base 100 per mille of the maximum
        assert_eq!(s.mob_hp(c).unwrap().0, max - max * 100 / 1000);
    }

    /// SE 107 AlterNPCLevel: an NPC's level is its own plus the value (1 to 255) while the buff lasts.
    #[test]
    fn alter_npc_level_raises_the_level_until_the_buff_fades() {
        let (mut s, _, npc) = zone_fixture();
        s.spells.insert_for_test(spell(998, 107, 5, 100, true));
        put(&mut s, npc, 0, 998);
        s.recalculate_buffs(npc);
        assert_eq!(s.entity.npcs[&npc].level, 15);
        s.fade_spell_buff(npc, 0);
        assert_eq!(s.entity.npcs[&npc].level, 10);
    }

    /// SE 202 IllusionOther (Project Illusion): the effect sets the flag; an illusion spell aimed at a player of
    /// a group then becomes a group spell with a range of 100; a single target cast uses the flag up.
    #[tokio::test]
    async fn project_illusion_turns_an_illusion_into_a_group_cast() {
        use crate::groups::{Group, GroupMember};
        let (mut s, c, npc) = zone_fixture();
        let mut illusion = spell(990, 58, 1, 100, false);
        illusion.formula.target_type = 6;
        illusion.range = 5.0;
        s.spells.insert_for_test(illusion);
        let illusion = s.spells.get(990).unwrap().clone();
        // the effect sets the flag
        let proj = spell(991, 202, 1, 0, false);
        s.spells.insert_for_test(proj.clone());
        s.land_spell(c, c, &s.spell_mob(c).unwrap(), &proj).await;
        assert!(s.entity.clients[&c].combat.project_illusion);
        // not grouped: unchanged
        let e = s.project_illusion_spell(c, c, illusion.clone());
        assert_eq!(e.formula.target_type, 6);
        // grouped: a group cast of range 100, but an NPC target keeps it
        let name = String::from_utf8_lossy(&s.entity.clients[&c].name).to_string();
        let member = GroupMember {
            name: name.clone(),
            character_id: s.entity.clients[&c].character_id,
            is_merc: false,
            roles: 0,
        };
        let mut g = Group::new(7, name);
        g.members = vec![member];
        s.groups.groups.insert(7, g);
        let e = s.project_illusion_spell(c, c, illusion.clone());
        assert_eq!((e.formula.target_type, e.range), (43, 100.0));
        assert_eq!(
            s.project_illusion_spell(c, npc, illusion)
                .formula
                .target_type,
            6
        );
        // a single target illusion cast ends it
        let single = s.spells.get(990).unwrap().clone();
        s.spell_finished(c, c, &single).await;
        assert!(!s.entity.clients[&c].combat.project_illusion);
    }

    /// The instant effects reach their code through `land_spell` (the effect dispatch has a list of the ids it
    /// walks): the percent mana, the health transfer and the reclaim.
    #[tokio::test]
    async fn the_new_instant_effects_run_when_a_spell_lands() {
        let (mut s, c, npc) = zone_fixture();
        {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.max_mana = 1000;
            cl.mana = 0;
        }
        let mob = s.spell_mob(c).unwrap();
        let pct = spell(980, 522, 100, 0, false);
        s.spells.insert_for_test(pct.clone());
        s.land_spell(c, c, &mob, &pct).await;
        assert_eq!(s.entity.clients[&c].mana, 10);
        // health transfer: the NPC takes per mille of the caster's maximum
        s.entity.clients.get_mut(&c).unwrap().max_hp = 10_000;
        s.set_hp_and_send(c, 10_000);
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.max_hp = 10_000;
            n.current_hp = 10_000;
        }
        let mut ht = spell(981, 509, 0, 0, true);
        ht.limit_value[0] = -10;
        s.spells.insert_for_test(ht.clone());
        s.land_spell(c, npc, &mob, &ht).await;
        assert_eq!(s.mob_hp(npc).unwrap().0, 10_000 - 100);
    }

    /// The bonus effects a buff carries reach the bonuses through the real buff walk (the `handles` list): the
    /// proc chance, the instrument mods, the extra attack chances and the hit point to mana conversion.
    #[tokio::test]
    async fn buff_bonus_effects_reach_the_bonuses_through_a_landed_buff() {
        let (mut s, c, _) = zone_fixture();
        let mob = s.spell_mob(c).unwrap();
        for (id, effect, value) in [
            (960u16, 250, 5),
            (961, 118, 3),
            (962, 179, 2),
            (963, 261, 4),
            (964, 266, 20),
            (965, 498, 15),
            (966, 499, 10),
            (967, 324, 50),
        ] {
            let sp = spell(id, effect, value, 100, false);
            s.spells.insert_for_test(sp.clone());
            s.land_spell(c, c, &mob, &sp).await;
        }
        let b = &s.entity.clients[&c].buffs.stats;
        assert_eq!(b.spell_proc_chance, 5);
        assert_eq!(b.amplification, 3);
        assert_eq!(b.song_mod_cap, 4);
        assert_eq!(b.extra_attack_chance[0], 20);
        assert_eq!(b.extra_attack_chance_primary[0], 15);
        assert_eq!(b.extra_attack_chance_secondary[0], 10);
        assert_eq!(b.more.hp_to_mana_convert, 50);
    }

    /// The tick of a buff: SE 334 BardAEDot hurts a standing target and not a moving one (without
    /// `Spells:PreNerfBardAEDoT`), SE 63 WipeHateList wipes the hate list of the target on a chance of 100.
    #[tokio::test]
    async fn bard_aedot_and_wipe_hate_work_on_the_tick() {
        let (mut s, c, npc) = zone_fixture();
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.max_hp = 10_000;
            n.current_hp = 10_000;
            n.combat.hate.add(c, 100, 0);
        }
        s.spells.insert_for_test(spell(970, 334, -50, 100, true));
        put(&mut s, npc, 0, 970);
        let tick = |s: &mut crate::Server, id: u16| {
            s.buffs_mut(id).unwrap().tick.trigger();
        };
        tick(&mut s, npc);
        s.process_spell_ticks().await;
        assert!(
            s.mob_hp(npc).unwrap().0 < 10_000,
            "the standing target takes the song"
        );
        let hp = s.mob_hp(npc).unwrap().0;
        s.entity.npcs.get_mut(&npc).unwrap().mob.moving = true;
        tick(&mut s, npc);
        s.process_spell_ticks().await;
        assert_eq!(s.mob_hp(npc).unwrap().0, hp, "a mover takes nothing");
        // the wipe: a chance of 100 over the caster charisma and level
        s.spells.insert_for_test(spell(971, 63, 100, 100, true));
        s.buffs_mut(npc).unwrap().slots[0] = None;
        put(&mut s, npc, 1, 971);
        s.buffs_mut(npc).unwrap().slots[1].as_mut().unwrap().caster = c;
        s.entity.npcs.get_mut(&npc).unwrap().mob.moving = false;
        tick(&mut s, npc);
        s.process_spell_ticks().await;
        assert!(s.entity.npcs[&npc].combat.hate.is_empty());
    }

    /// 68 reclaim, 475 trigger, 477 / 478 rampage list and 476 stance through `land_spell`.
    #[tokio::test]
    async fn the_other_new_instant_effects_land() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        let (mut s, c, _) = zone_fixture();
        let mob = s.spell_mob(c).unwrap();
        // 475: the limit spell (a snare) lands on the target at 100 %
        let mut trig = spell(980, 475, 100, 0, false);
        trig.limit_value[0] = 981;
        s.spells.insert_for_test(trig.clone());
        let mut snare = spell(981, 3, -35, 100, true);
        snare.formula.no_resist = 1;
        snare.formula.target_type = 5;
        snare.range = 200.0;
        s.spells.insert_for_test(snare);
        let mut n = Npc::new(
            std::sync::Arc::new(NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                special_abilities: "3,1".into(),
                ..Default::default()
            }),
            0,
            [1.0; 4],
            None,
        );
        n.combat.rampage = vec![7, c, 9];
        n.combat.hate.add(c, 10, 0);
        let npc = s.add_npc(n);
        s.land_spell(c, npc, &mob, &trig).await;
        assert_eq!(s.entity.npcs[&npc].buffs.speed, -35);
        // the NPC becomes the caster pet for the reclaim below
        s.entity.npcs.get_mut(&npc).unwrap().pet =
            Some(crate::pets::PetState::new(c, b"Owner".to_vec(), 0, 982, 0));
        // 477 / 478: the caster goes to the front or the back of the rampage list
        s.spells.insert_for_test(spell(983, 477, 100, 0, false));
        let top = s.spells.get(983).unwrap().clone();
        s.land_spell(c, c, &mob, &top).await;
        assert_eq!(s.entity.npcs[&npc].combat.rampage, vec![c, 7, 9]);
        s.spells.insert_for_test(spell(984, 478, 100, 0, false));
        let tail = s.spells.get(984).unwrap().clone();
        s.land_spell(c, c, &mob, &tail).await;
        assert_eq!(s.entity.npcs[&npc].combat.rampage, vec![7, 9, c]);
        // 68: the pet of the caster is released and the mana comes back
        let mut pet_spell = spell(982, 254, 0, 0, false);
        pet_spell.formula.mana = 100;
        s.spells.insert_for_test(pet_spell);
        {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.max_mana = 1000;
            cl.mana = 0;
        }
        let reclaim = spell(985, 68, 0, 0, false);
        s.spells.insert_for_test(reclaim.clone());
        s.land_spell(c, npc, &mob, &reclaim).await;
        assert!(s.entity.npcs[&npc].p_depop);
        assert_eq!(s.entity.clients[&c].mana, 75);
        // 476: a buff with the stance effect marks the stance as on
        s.spells.insert_for_test(spell(986, 476, 981, 100, false));
        let stance = s.spells.get(986).unwrap().clone();
        s.land_spell(c, c, &mob, &stance).await;
        assert!(s.entity.clients[&c].combat.weapon_stance.spell_enabled);
    }

    /// `Mob::CalcBonuses` ends in `SetAttackTimer`: a haste buff landing on a client who is already swinging
    /// shortens the next swing times. Before, the timers stayed at the unhasted delay until a weapon swap.
    #[test]
    fn a_haste_buff_changes_the_swing_timer_of_a_client_in_combat() {
        let (mut s, c, _) = zone_fixture();
        s.entity.clients.get_mut(&c).unwrap().combat.auto_attack = true;
        s.refresh_client_attack_timers(c);
        let cl = |s: &crate::Server| s.entity.clients[&c].combat.timers.primary.clone();
        let mut t = cl(&s);
        crate::timer::set_for_test(10_000);
        assert!(t.check());
        let plain = t.duration();
        s.spells.insert_for_test(spell(4200, 11, 150, 100, false));
        let row = CharacterBuffs {
            spell_id: 4200,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        let b = s.buffs_mut(c).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(Buff { row, caster: c });
        s.recalculate_buffs(c);
        let mut t = cl(&s);
        crate::timer::set_for_test(20_000);
        assert!(t.check());
        assert!(t.duration() < plain, "{} < {plain}", t.duration());
    }
}
