//! The long tail of `Mob::SpellEffect`'s landing cases: SE_Taunt 199, SE_AETaunt 206, SE_ManaDrainWithDmg 401,
//! SE_EndDrainWithDmg 402, SE_ManaBurn 350, SE_HealGroupFromMana 400, SE_BalanceHP 153, SE_BalanceMana 187.
//! Kept C++ quirks: the drain effects hand a negative number to `Damage`, which raises the target's hit points by
//! it (`SetHP(GetHP() - damage)`); an NPC has no mana here (the drain, the burn and the balance only see
//! clients). A raid member's group effects go to its raid group.

use crate::Server;
use crate::spell_data::SpellData;

pub(crate) const SE_TAUNT: i32 = 199;
pub(crate) const SE_AE_TAUNT: i32 = 206;
pub(crate) const SE_MANA_DRAIN_WITH_DMG: i32 = 401;
pub(crate) const SE_END_DRAIN_WITH_DMG: i32 = 402;
pub(crate) const SE_MANA_BURN: i32 = 350;
pub(crate) const SE_HEAL_GROUP_FROM_MANA: i32 = 400;
pub(crate) const SE_BALANCE_HP: i32 = 153;
pub(crate) const SE_BALANCE_MANA: i32 = 187;
pub(crate) const SE_DESTROY: i32 = 41;
pub(crate) const SE_TOSS_UP: i32 = 84;
pub(crate) const SE_CALL_PET: i32 = 103;

impl Server {
    /// The members of a client's group that are in this zone (None when ungrouped).
    fn spell_group_ids(&self, id: u16) -> Option<Vec<u16>> {
        let name = String::from_utf8_lossy(&self.entity.clients.get(&id)?.name).to_string();
        // the raid form first: the raid group of the caster (the C++ tests `gid < 11`, so the twelfth
        // group gets nothing)
        if let Some(r) = self.raids.by_member(&name) {
            let gid = r.group_of(&name);
            return (gid < 11).then(|| {
                r.members
                    .iter()
                    .filter(|m| m.group == gid)
                    .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                    .collect()
            });
        }
        let g = self.groups.get_group_by_client_name(&name)?;
        Some(
            g.members
                .iter()
                .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                .collect(),
        )
    }

    pub(crate) fn max_mana_of(&self, id: u16) -> i64 {
        let Some(mob) = self.spell_mob(id).filter(|m| m.is_client) else {
            return 0;
        };
        self.rules
            .f()
            .calc_max_mana(&mob, &self.rules.formula, &self.combat_data.base)
            .max
            .max(0)
    }

    fn mana_of(&self, id: u16) -> i64 {
        self.entity.clients.get(&id).map_or(0, |c| c.mana)
    }

    fn set_mana_sent(&mut self, id: u16, mana: i64) {
        // `Mob::SetMana` (spell_effects.cpp:2709, groups.cpp:1443, raids.cpp:871: through a `Mob*`, not virtual): no report, the
        // `mana_timer` tick sends it
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.set_mana_raw(mana);
        }
    }

    /// `HealDamage(amount)` without the spell's messages: the hit points go up to the maximum.
    fn raise_hp(&mut self, id: u16, amount: i64) {
        if let Some((hp, max)) = self.mob_hp(id) {
            self.set_hp_and_send(id, (hp + amount).min(max));
        }
    }

    /// Whether `m` stands within `range` of `me` (the group effects' `DistanceSquared`).
    fn within(&self, me: u16, m: u16, range: f32) -> bool {
        let (Some(a), Some(b)) = (self.combat_body(me), self.combat_body(m)) else {
            return false;
        };
        (0..3).map(|k| (a.pos[k] - b.pos[k]).powi(2)).sum::<f32>() <= range * range
    }

    /// `EntityList::AETaunt`: every NPC within `range` (40 when 0) and 10 units of height that the taunter may
    /// attack and sees taunts at once.
    pub(crate) async fn ae_taunt(&mut self, taunter: u16, range: f32, bonus_hate: i64) {
        let range = if range == 0.0 { 40.0 } else { range };
        let Some(me) = self.combat_body(taunter) else {
            return;
        };
        let targets: Vec<u16> = self
            .entity
            .npcs
            .keys()
            .copied()
            .filter(|&n| {
                let Some(b) = self.combat_body(n) else {
                    return false;
                };
                let (dx, dy) = (me.pos[0] - b.pos[0], me.pos[1] - b.pos[1]);
                (me.pos[2] - b.pos[2]).abs() < 10.0
                    && self.attack_allowed(taunter, n)
                    && dx * dx + dy * dy <= range * range
                    && self.melee_los(me, b)
            })
            .collect();
        for n in targets {
            self.taunt(taunter, n, true, 0, true, bonus_hate).await;
        }
    }

    /// The landing cases above; `i` is the effect slot of `entry`, `target` the mob the spell lands on.
    pub(crate) async fn tail_effect(
        &mut self,
        caster: u16,
        target: u16,
        entry: &SpellData,
        i: usize,
        effect: i32,
        amount: i64,
    ) {
        let (base, limit) = (
            i64::from(entry.formula.base_value[i]),
            i64::from(entry.limit_value[i]),
        );
        match effect {
            SE_TAUNT => {
                if self.entity.npcs.contains_key(&target) {
                    self.taunt(caster, target, false, base as i32, true, limit)
                        .await;
                }
            }
            SE_AE_TAUNT => {
                if self.entity.clients.contains_key(&caster) {
                    let range = entry.formula.max_value[i] as f32;
                    self.ae_taunt(caster, range, base).await;
                }
            }
            SE_MANA_DRAIN_WITH_DMG | SE_END_DRAIN_WITH_DMG => {
                let endurance = effect == SE_END_DRAIN_WITH_DMG;
                let Some(c) = self.entity.clients.get(&target) else {
                    return;
                };
                let have = if endurance { c.endurance } else { c.mana };
                let (left, used) = if have - base > -1 {
                    (have - base, base)
                } else {
                    (0, have)
                };
                if endurance {
                    if let Some(c) = self.entity.clients.get_mut(&target) {
                        c.set_endurance(left);
                    }
                } else {
                    self.set_mana_sent(target, left);
                }
                // `base / -10 * limit`, the C++ int arithmetic
                let damage = used / -10 * limit;
                self.raise_hp(target, -damage);
            }
            SE_MANA_BURN => {
                if self.mob_hp(caster).is_none() {
                    return;
                }
                // `base` is the most mana it takes, `limit` the damage per 10 mana (negative in the stock rows)
                let have = self.mana_of(caster);
                let used = have.min(base);
                self.set_mana_sent(caster, have - used);
                if have > base {
                    crate::client_packet::heap(|| self.try_trigger_on_cast_requirement(caster))
                        .await;
                }
                // detrimental: `Damage(caster, -dmg)`, else `HealDamage(dmg)`; a negative amount to either changes
                // no hit points
                let dmg = limit * used / 10;
                let hp = if entry.formula.detrimental {
                    dmg.min(0)
                } else {
                    dmg.max(0)
                };
                self.spell_hit_points(caster, target, i64::from(hp), entry.id, false)
                    .await;
            }
            SE_HEAL_GROUP_FROM_MANA => {
                if !self.entity.clients.contains_key(&caster) {
                    return;
                }
                let have = self.mana_of(caster);
                let heal = if have <= base {
                    self.set_mana_sent(caster, 0);
                    limit * have / 10
                } else {
                    self.set_mana_sent(caster, have - base);
                    limit * base / 10
                };
                let Some(group) = self.spell_group_ids(caster) else {
                    self.raise_hp(caster, heal);
                    return;
                };
                let range = if entry.range == 0.0 {
                    200.0
                } else {
                    entry.range
                };
                let near: Vec<u16> = group
                    .into_iter()
                    .filter(|&m| self.within(caster, m, range))
                    .collect();
                if near.is_empty() {
                    return;
                }
                let each = heal / near.len() as i64;
                for m in near {
                    self.raise_hp(m, each);
                }
            }
            SE_BALANCE_HP | SE_BALANCE_MANA => {
                if !self.entity.clients.contains_key(&caster) {
                    return;
                }
                let Some(group) = self.spell_group_ids(caster) else {
                    return;
                };
                let mana = effect == SE_BALANCE_MANA;
                let range = if entry.range == 0.0 {
                    200.0
                } else {
                    entry.range
                };
                let near: Vec<u16> = group
                    .into_iter()
                    .filter(|&m| {
                        self.within(caster, m, range) && (!mana || self.max_mana_of(m) > 0)
                    })
                    .collect();
                if near.is_empty() {
                    return;
                }
                let max_of = |s: &Self, m: u16| {
                    if mana {
                        s.max_mana_of(m)
                    } else {
                        s.mob_hp(m).map_or(0, |(_, x)| x)
                    }
                };
                let missing = |s: &Self, m: u16| {
                    let cur = if mana {
                        s.mana_of(m)
                    } else {
                        s.mob_hp(m).map_or(0, |(c, _)| c)
                    };
                    let d = max_of(s, m) - cur;
                    if limit != 0 && d > limit { limit } else { d }
                };
                let mut taken: i64 = near.iter().map(|&m| missing(self, m)).sum();
                taken += taken * base / 100;
                taken /= near.len() as i64;
                if mana && limit != 0 && taken > limit {
                    taken = limit;
                }
                for m in near {
                    let max = max_of(self, m);
                    let to = if max - taken < 1 { 1 } else { max - taken };
                    if mana {
                        self.set_mana_sent(m, to);
                    } else if let Some(c) = self.entity.clients.get_mut(&m) {
                        // `SetHP` and an unforced `SendHPUpdate`: nothing to a member it left as it was
                        c.set_combat_hp(to);
                        c.send_hp_update(false);
                    } else {
                        self.set_hp_and_send(m, to);
                    }
                }
            }
            SE_DESTROY => {
                // an NPC of level 52 or less is depopped (and its spawn timer starts)
                if let Some(level) = self.entity.npcs.get(&target).map(|n| n.level) {
                    if level <= 52 {
                        self.npc_depop(target, true).await;
                    } else if let Some(c) = self.entity.clients.get_mut(&caster) {
                        // upstream tells the target (an NPC: nobody); the caster is the one who reads it
                        c.message(
                            crate::worldserver::chat::RED,
                            "Your target is too high level to be affected by this spell.",
                        );
                    }
                }
            }
            SE_TOSS_UP => {
                if self.entity.npcs.contains_key(&target) {
                    Box::pin(self.spell_hit_points(caster, target, -amount.abs(), entry.id, false))
                        .await;
                }
            }
            SE_CALL_PET => {
                // cast on the pet's owner: the pet comes to it
                if let Some(pet) = self.pet_of(target)
                    && let Some(to) = self.entity.mob_ref(target).map(|m| m.position)
                {
                    self.gm_move_npc(pet, to);
                    if let Some(n) = self.entity.npcs.get_mut(&pet)
                        && n.combat.target.is_none()
                    {
                        crate::movement::stop_navigation(n);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spell_effects::tests::{spell, zone_fixture};

    fn with_limit(id: u16, effect: i32, base: i32, limit: i32, bad: bool) -> SpellData {
        let mut s = spell(id, effect, base, 0, bad);
        s.limit_value[0] = limit;
        s
    }

    /// SE_ManaDrainWithDmg takes mana and (the C++ sign quirk) raises hit points; SE_ManaBurn turns the caster's
    /// mana into damage on a detrimental spell; SE_Taunt puts a client on an NPC's hate list.
    #[tokio::test]
    async fn drain_burn_and_taunt_effects() {
        let (mut s, caster, npc) = zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().mana = 500;
        s.set_hp_and_send(caster, 10);
        let max_hp = s.mob_hp(caster).unwrap().1;
        let drain = with_limit(350, SE_MANA_DRAIN_WITH_DMG, 100, 2, true);
        s.tail_effect(caster, caster, &drain, 0, SE_MANA_DRAIN_WITH_DMG, 0)
            .await;
        assert_eq!(s.mana_of(caster), 400);
        // 100 / -10 * 2 = -20 handed to Damage: the hit points rise by 20
        assert_eq!(s.mob_hp(caster).unwrap().0, (10 + 20).min(max_hp));
        // not enough mana: all of it goes, damage from what was there
        let big = with_limit(351, SE_MANA_DRAIN_WITH_DMG, 1000, 1, true);
        s.tail_effect(caster, caster, &big, 0, SE_MANA_DRAIN_WITH_DMG, 0)
            .await;
        assert_eq!(s.mana_of(caster), 0);
        // mana burn: `limit` is negative in every stock row, and `Damage` gets `-(limit * mana / 10)`. Before, the
        // target gained the hit points.
        s.entity.clients.get_mut(&caster).unwrap().mana = 300;
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        (n.max_hp, n.current_hp) = (1000, 1000);
        let before = s.mob_hp(npc).unwrap().0;
        let burn = with_limit(352, SE_MANA_BURN, 100, -20, true);
        s.tail_effect(caster, npc, &burn, 0, SE_MANA_BURN, 0).await;
        assert_eq!(s.mana_of(caster), 200);
        assert_eq!(s.mob_hp(npc).unwrap().0, before - 200);
        // taunt: the NPC gets hate for the caster
        let taunt = with_limit(353, SE_TAUNT, 100, 50, true);
        s.rules.set("Combat:TauntOverLevel", "true");
        s.tail_effect(caster, npc, &taunt, 0, SE_TAUNT, 0).await;
        assert!(s.entity.npcs[&npc].combat.hate.contains(caster));
    }
}

#[cfg(test)]
mod tests2 {
    use super::*;
    use crate::spell_effects::tests::{spell, zone_fixture};

    /// SE_BalanceHP is `SetHP` and an unforced `SendHPUpdate` (`Group::BalanceHP`): a member it leaves as it was
    /// gets no OP_HPUpdate. Before, one was sent on every cast.
    #[tokio::test]
    async fn a_balance_that_changes_nothing_sends_no_hp_update() {
        use eq_rof2::ops::OP_HPUpdate;
        let (mut s, caster, _) = zone_fixture();
        let name = String::from_utf8_lossy(&s.entity.clients[&caster].name).to_string();
        let mut group = crate::groups::Group::new(9, name.clone());
        group.add_member(name, 1, false);
        s.groups.groups.insert(9, group);
        // the fixture has no base data (maximum 0), so the balance leaves the caster at its floor of 1
        let c = s.entity.clients.get_mut(&caster).unwrap();
        c.set_combat_hp(1);
        c.send_hp_update(true);
        c.outbox.clear();
        let balance = spell(362, SE_BALANCE_HP, 0, 0, false);
        s.tail_effect(caster, caster, &balance, 0, SE_BALANCE_HP, 0)
            .await;
        let sent = |s: &crate::Server| {
            s.entity.clients[&caster]
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_HPUpdate)
        };
        assert!(!sent(&s));
    }

    /// SE_TossUp damages an NPC, SE_Destroy depops one of level 52 or less (SE_CallPet is not covered: it needs a pet).
    #[tokio::test]
    async fn toss_up_destroy_and_call_pet() {
        let (mut s, caster, npc) = zone_fixture();
        let toss = spell(360, SE_TOSS_UP, 40, 0, true);
        let before = s.mob_hp(npc).unwrap().0;
        s.tail_effect(caster, npc, &toss, 0, SE_TOSS_UP, 40).await;
        assert_eq!(s.mob_hp(npc).unwrap().0, before - 40);
        s.entity.npcs.get_mut(&npc).unwrap().level = 60;
        let destroy = spell(361, SE_DESTROY, 0, 0, true);
        s.tail_effect(caster, npc, &destroy, 0, SE_DESTROY, 0).await;
        assert!(!s.entity.npcs[&npc].p_depop, "level 60 is too high");
        s.entity.npcs.get_mut(&npc).unwrap().level = 52;
        s.tail_effect(caster, npc, &destroy, 0, SE_DESTROY, 0).await;
        assert!(s.entity.npcs.get(&npc).is_none_or(|n| n.p_depop));
    }
}
