//! The spell effects of `Mob::SpellEffect` that move hit points, mana or endurance between pools:
//!
//! * BalanceHP 153 and BalanceMana 187 (`Group::BalanceHP`, `Group::BalanceMana` and the raid
//!   forms): what the caster's group lacks is shared out evenly, with a penalty;
//! * ManaBurn 350: the caster's mana becomes damage, or a heal;
//! * HealGroupFromMana 400 (`Group::HealGroup`): the caster's mana becomes a heal shared by the group;
//! * ManaDrainWithDmg 401 and EndDrainWithDmg 402: the target loses mana or endurance and is hurt
//!   by what it lost;
//! * Health_Transfer 509 and `Mob::ApplyHealthTransferDamage` (Lifeburn, Act of Valor): damage or a
//!   heal from the caster's hit points, which the caster pays when the cast is done;
//! * Instant_Mana_Pct 522 and Instant_Endurance_Pct 523: a part of the target's pool.
//!
//! An NPC's mana is not tracked in this port, so the effects that read or change mana do nothing
//! for an NPC (an NPC caster's ManaBurn, a mana drain or a percent of mana on an NPC).

use crate::Server;
use crate::spell_data::SpellData;

const SE_BALANCE_HP: i32 = 153;
const SE_BALANCE_MANA: i32 = 187;
const SE_MANA_BURN: i32 = 350;
const SE_HEAL_GROUP_FROM_MANA: i32 = 400;
const SE_MANA_DRAIN_WITH_DMG: i32 = 401;
const SE_END_DRAIN_WITH_DMG: i32 = 402;
pub(crate) const SE_HEALTH_TRANSFER: i32 = 509;
const SE_INSTANT_MANA_PCT: i32 = 522;
const SE_INSTANT_ENDURANCE_PCT: i32 = 523;

/// EQ::skills::SkillHandtoHand
const SKILL_HAND_TO_HAND: usize = 28;

pub(crate) fn is_pool_effect(effect: i32) -> bool {
    matches!(
        effect,
        SE_BALANCE_HP
            | SE_BALANCE_MANA
            | SE_MANA_BURN
            | SE_HEAL_GROUP_FROM_MANA
            | SE_MANA_DRAIN_WITH_DMG
            | SE_END_DRAIN_WITH_DMG
            | SE_HEALTH_TRANSFER
            | SE_INSTANT_MANA_PCT
            | SE_INSTANT_ENDURANCE_PCT
    )
}

/// `Group::BalanceHP` / `Group::BalanceMana`: what each of `pools` (now, most) is left lacking. The
/// sum of what they lack (each no more than `limit`), raised by `penalty` percent, is split evenly.
/// The mana form caps the share by `limit` as well.
fn balanced_lack(pools: &[(i64, i64)], penalty: i32, limit: i32, cap_share: bool) -> Option<i64> {
    if pools.is_empty() {
        return None;
    }
    let limit = i64::from(limit);
    let mut taken: i64 = pools
        .iter()
        .map(|&(now, most)| {
            let lack = most - now;
            if limit != 0 && lack > limit {
                limit
            } else {
                lack
            }
        })
        .sum();
    taken += taken * i64::from(penalty) / 100;
    taken /= pools.len() as i64;
    if cap_share && limit != 0 && taken > limit {
        taken = limit;
    }
    Some(taken)
}

/// What a pool holds after the balance: "this way the ability will never kill someone".
fn balanced(most: i64, lack: i64) -> i64 {
    if most - lack < 1 { 1 } else { most - lack }
}

/// ManaBurn and HealGroupFromMana: of `mana`, no more than `max_mana` is used at `ratio` tenths a
/// point. Gives the amount and the mana left.
fn burn_mana(mana: i64, max_mana: i32, ratio: i32) -> (i64, i64) {
    let max_mana = i64::from(max_mana);
    if mana <= max_mana {
        (i64::from(ratio) * mana / 10, 0)
    } else {
        (i64::from(ratio) * max_mana / 10, mana - max_mana)
    }
}

/// ManaDrainWithDmg and EndDrainWithDmg: of `pool`, `drain` is taken (all of it when there is
/// less), and what was taken hurts at `ratio`: "-10 to make the damage the right sign". Gives the
/// damage and the pool left.
fn drain_with_damage(pool: i64, drain: i32, ratio: i32) -> (i64, i64) {
    let drain = i64::from(drain);
    if pool - drain > -1 {
        (drain / -10 * i64::from(ratio), pool - drain)
    } else {
        (pool / -10 * i64::from(ratio), 0)
    }
}

/// Instant_Mana_Pct and Instant_Endurance_Pct: `base` hundredths of a percent of the most the pool
/// holds, no more than `max`, given or taken by the sign of `base`.
fn percent_of_pool(most: i64, base: i32, max: i32) -> i64 {
    let mut amount = (most * i64::from(base) / 10000).abs();
    if max != 0 && amount > i64::from(max) {
        amount = i64::from(max);
    }
    if base < 0 { -amount } else { amount }
}

impl Server {
    /// The members of the caster's raid group, or of its group, who are in the zone within `range`
    /// of the caster (200 when the spell has none). None for a caster in neither.
    fn pool_group(&self, caster: u16, range: f32) -> Option<Vec<u16>> {
        let c = self.entity.clients.get(&caster)?;
        let name = eq_db_repos::latin1_decode(&c.name);
        let names: Vec<String> = match self.raids.by_member(&name) {
            // a raid member outside the raid's groups falls back to a group (they have none)
            Some(r) if r.group_of(&name) < 11 => {
                let gid = r.group_of(&name);
                r.members
                    .iter()
                    .filter(|m| m.group == gid)
                    .map(|m| m.name.clone())
                    .collect()
            }
            _ => self
                .groups
                .get_group_by_client_name(&name)?
                .members
                .iter()
                .map(|m| m.name.clone())
                .collect(),
        };
        let range = if range == 0.0 { 200.0 } else { range };
        let from = self.combat_body(caster)?;
        Some(
            names
                .iter()
                .filter_map(|n| self.entity.by_name(n.as_bytes()))
                .filter(|&id| {
                    self.combat_body(id)
                        .is_some_and(|at| crate::combat::dist_squared(at, from) <= range * range)
                })
                .collect(),
        )
    }

    /// `Group::BalanceHP` for the caster's group.
    fn balance_hp(&mut self, caster: u16, penalty: i32, range: f32, limit: i32) {
        let Some(members) = self.pool_group(caster, range) else {
            return;
        };
        let pools: Vec<(i64, i64)> = members.iter().filter_map(|&m| self.mob_hp(m)).collect();
        let Some(lack) = balanced_lack(&pools, penalty, limit, false) else {
            return;
        };
        for id in members {
            if let Some((_, most)) = self.mob_hp(id) {
                self.set_mob_hp(id, balanced(most, lack));
            }
        }
    }

    /// `Group::BalanceMana` for the caster's group: those without mana do not count in the split.
    fn balance_mana(&mut self, caster: u16, penalty: i32, range: f32, limit: i32) {
        let Some(members) = self.pool_group(caster, range) else {
            return;
        };
        let pools: Vec<(i64, i64)> = members
            .iter()
            .filter_map(|m| self.entity.clients.get(m))
            .filter(|c| c.max_mana > 0)
            .map(|c| (c.mana, c.max_mana))
            .collect();
        let Some(lack) = balanced_lack(&pools, penalty, limit, true) else {
            return;
        };
        for id in members {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.set_mana(balanced(c.max_mana, lack));
            }
        }
    }

    /// One of the effects above as the spell lands on `target`.
    pub(crate) async fn pool_effect(
        &mut self,
        caster: u16,
        target: u16,
        entry: &SpellData,
        i: usize,
    ) {
        let s = &entry.formula;
        let (base, limit, max) = (s.base_value[i], entry.limit_value[i], s.max_value[i]);
        match s.effect_id[i] {
            SE_BALANCE_HP => self.balance_hp(caster, base, entry.range, limit),
            SE_BALANCE_MANA => self.balance_mana(caster, base, entry.range, limit),
            SE_MANA_BURN => {
                let Some(c) = self.entity.clients.get_mut(&caster) else {
                    return;
                };
                let (amount, left) = burn_mana(c.mana, base, limit);
                c.set_mana(left);
                if s.detrimental {
                    Box::pin(self.spell_hit_points(caster, target, -amount, entry.id, false)).await;
                } else {
                    self.heal_damage(target, amount);
                }
            }
            SE_HEAL_GROUP_FROM_MANA => {
                let Some(c) = self.entity.clients.get_mut(&caster) else {
                    return;
                };
                let (amount, left) = burn_mana(c.mana, base, limit);
                c.set_mana(left);
                match self.pool_group(caster, entry.range) {
                    // `Group::HealGroup`: an even share for each member in range
                    Some(members) if !members.is_empty() => {
                        let share = amount / members.len() as i64;
                        for id in members {
                            self.heal_damage(id, share);
                        }
                    }
                    Some(_) => {}
                    None => self.heal_damage(caster, amount),
                }
            }
            SE_MANA_DRAIN_WITH_DMG => {
                let Some(c) = self.entity.clients.get_mut(&target) else {
                    return;
                };
                let (damage, left) = drain_with_damage(c.mana, base, limit);
                c.set_mana(left);
                if damage > 0 {
                    Box::pin(self.spell_hit_points(caster, target, -damage, entry.id, false)).await;
                }
            }
            SE_END_DRAIN_WITH_DMG => {
                let Some(c) = self.entity.clients.get_mut(&target) else {
                    return;
                };
                let (damage, left) = drain_with_damage(c.endurance, base, limit);
                c.set_endurance(left);
                if damage > 0 {
                    Box::pin(self.spell_hit_points(caster, target, -damage, entry.id, false)).await;
                }
            }
            SE_HEALTH_TRANSFER => {
                // the caster's own part is `apply_health_transfer_damage`, when the cast is done
                let Some((_, most)) = self.mob_hp(caster) else {
                    return;
                };
                let amount = (most * i64::from(limit) / 1000).abs();
                if limit < 0 {
                    Box::pin(self.spell_hit_points(caster, target, -amount, entry.id, false)).await;
                } else {
                    self.heal_damage(target, amount);
                }
            }
            SE_INSTANT_MANA_PCT => {
                if let Some(c) = self.entity.clients.get_mut(&target) {
                    let mana = c.mana + percent_of_pool(c.max_mana, base, max);
                    c.set_mana(mana);
                }
            }
            SE_INSTANT_ENDURANCE_PCT => {
                if let Some(c) = self.entity.clients.get_mut(&target) {
                    let endurance = c.endurance + percent_of_pool(c.max_end, base, max);
                    c.set_endurance(endurance);
                }
            }
            _ => {}
        }
    }

    /// `Mob::ApplyHealthTransferDamage`, when a cast is done: each Health_Transfer effect of the
    /// spell leaves the caster with its full hit points less `base` tenths of a percent of them, or
    /// dead ("This allows for the AE spells to function without repeatedly killing caster").
    pub(crate) async fn apply_health_transfer_damage(&mut self, caster: u16, entry: &SpellData) {
        let s = &entry.formula;
        for (i, &effect) in s.effect_id.iter().enumerate() {
            if effect != SE_HEALTH_TRANSFER {
                continue;
            }
            let Some((_, most)) = self.mob_hp(caster) else {
                return;
            };
            let hp = most - most * i64::from(s.base_value[i]) / 1000;
            if hp > 0 {
                self.set_mob_hp(caster, hp);
                continue;
            }
            // Mob::Kill
            let hit = eq_formulas::combat::DamageHitInfo {
                skill: SKILL_HAND_TO_HAND,
                ..Default::default()
            };
            if self.entity.npcs.contains_key(&caster) {
                Box::pin(self.npc_death(caster, caster, &hit, None)).await;
            } else if self
                .entity
                .clients
                .get(&caster)
                .is_some_and(|c| !c.combat.dead)
            {
                Box::pin(self.client_melee_death(caster, caster, &hit, None)).await;
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::groups::{Group, GroupMember};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    /// a made-up instant spell with no resist check: (effect, base value, limit value, max)
    fn spell(id: u16, effects: &[(i32, i32, i32, i32)], detrimental: bool) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.name = format!("Spell {id}");
        s.formula.effect_id = [254; 12];
        for (i, &(effect, value, limit, max)) in effects.iter().enumerate() {
            s.formula.effect_id[i] = effect;
            s.formula.formula[i] = 100;
            s.formula.base_value[i] = value;
            s.formula.max_value[i] = max;
            s.limit_value[i] = limit;
        }
        s.formula.buff_duration_formula = 0;
        s.formula.buff_duration = 0;
        s.formula.detrimental = detrimental;
        s.formula.resist_type = 0;
        s.formula.target_type = 5;
        s.range = 100.0;
        s
    }

    fn client(s: &mut Server, name: &[u8], class: u8, at: [f32; 4]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = class;
        c.level = 50;
        c.name = name.to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.pp.STA = 255;
        c.current_hp = 1000;
        c.max_hp = 1000;
        c.max_mana = if class == 1 { 0 } else { 1000 };
        c.mana = c.max_mana;
        c.max_end = 1000;
        c.endurance = 1000;
        c.position = at;
        s.entity.add_client(c)
    }

    /// clerics "Aaa", "Bbb" and a warrior "Ccc" together, a cleric "Ddd" 500 away, all one group,
    /// and an NPC of 3000 hit points
    fn fixture() -> (Server, [u16; 4], u16) {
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
        let ids = [
            client(&mut s, b"Aaa", 2, [0.0; 4]),
            client(&mut s, b"Bbb", 2, [5.0, 0.0, 0.0, 0.0]),
            client(&mut s, b"Ccc", 1, [0.0, 5.0, 0.0, 0.0]),
            client(&mut s, b"Ddd", 2, [500.0, 0.0, 0.0, 0.0]),
        ];
        let members: Vec<GroupMember> = ids
            .iter()
            .map(|i| {
                let c = &s.entity.clients[i];
                GroupMember {
                    name: String::from_utf8_lossy(&c.name).to_string(),
                    character_id: c.character_id,
                    is_merc: false,
                    roles: 0,
                }
            })
            .collect();
        let mut g = Group::new(7, members[0].name.clone());
        g.members = members;
        s.groups.groups.insert(7, g);
        let foe = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 30,
                max_hp: 3000,
                current_hp: 3000,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ));
        (s, ids, foe)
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

    fn set_hp(s: &mut Server, id: u16, hp: i64) {
        s.entity.clients.get_mut(&id).unwrap().current_hp = hp;
    }

    fn mana(s: &Server, id: u16) -> i64 {
        s.entity.clients[&id].mana
    }

    fn set_mana(s: &mut Server, id: u16, mana: i64) {
        s.entity.clients.get_mut(&id).unwrap().mana = mana;
    }

    #[test]
    fn the_sums_of_the_pool_effects() {
        // 300 + 0 + 600 lacking, a tenth more, split in three
        let pools = [(700, 1000), (1000, 1000), (400, 1000)];
        assert_eq!(balanced_lack(&pools, 10, 0, false), Some(330));
        // no member counts for more than the limit; the mana form caps the share as well
        assert_eq!(balanced_lack(&pools, 10, 500, false), Some(293));
        assert_eq!(balanced_lack(&pools, 10, 200, true), Some(146));
        assert_eq!(balanced_lack(&[(0, 1000)], 100, 300, true), Some(300));
        assert_eq!(balanced_lack(&[], 10, 0, false), None);
        assert_eq!(balanced(1000, 330), 670);
        assert_eq!(balanced(100, 330), 1);
        // mana burned at 20 tenths a point, 500 at most
        assert_eq!(burn_mana(300, 500, 20), (600, 0));
        assert_eq!(burn_mana(800, 500, 20), (1000, 300));
        // a drain of 200 at -3: 200 / -10 * -3
        assert_eq!(drain_with_damage(1000, 200, -3), (60, 800));
        assert_eq!(drain_with_damage(200, 200, -3), (60, 0));
        assert_eq!(drain_with_damage(50, 200, -3), (15, 0));
        assert_eq!(percent_of_pool(2000, 2500, 0), 500);
        assert_eq!(percent_of_pool(2000, -2500, 300), -300);
        assert_eq!(percent_of_pool(2000, 2500, 300), 300);
    }

    #[tokio::test]
    async fn the_group_in_range_shares_what_it_lacks() {
        let (mut s, [a, b, c, d], _) = fixture();
        set_hp(&mut s, a, 700);
        set_hp(&mut s, c, 400);
        set_hp(&mut s, d, 100);
        land(
            &mut s,
            a,
            a,
            spell(600, &[(SE_BALANCE_HP, 10, 0, 0)], false),
        )
        .await;
        assert_eq!([hp(&s, a), hp(&s, b), hp(&s, c)], [670; 3]);
        // out of range: untouched
        assert_eq!(hp(&s, d), 100);
        // mana: the warrior has none and does not count in the split
        set_mana(&mut s, a, 700);
        set_mana(&mut s, b, 400);
        land(
            &mut s,
            a,
            a,
            spell(601, &[(SE_BALANCE_MANA, 0, 0, 0)], false),
        )
        .await;
        assert_eq!([mana(&s, a), mana(&s, b), mana(&s, c)], [550, 550, 0]);
        assert_eq!(mana(&s, d), 1000);
        // nobody to share with: nothing happens
        s.groups.groups.clear();
        set_hp(&mut s, a, 100);
        land(
            &mut s,
            a,
            a,
            spell(600, &[(SE_BALANCE_HP, 10, 0, 0)], false),
        )
        .await;
        assert_eq!(hp(&s, a), 100);
    }

    #[tokio::test]
    async fn mana_burned_for_damage_and_for_the_groups_heal() {
        let (mut s, [a, b, c, d], foe) = fixture();
        set_mana(&mut s, a, 300);
        land(
            &mut s,
            a,
            foe,
            spell(610, &[(SE_MANA_BURN, 500, 20, 0)], true),
        )
        .await;
        assert_eq!((mana(&s, a), hp(&s, foe)), (0, 2400));
        // 800 mana: 500 are used, 1000 hit points for the three in range
        set_mana(&mut s, a, 800);
        for id in [a, b, c, d] {
            set_hp(&mut s, id, 100);
        }
        land(
            &mut s,
            a,
            a,
            spell(611, &[(SE_HEAL_GROUP_FROM_MANA, 500, 20, 0)], false),
        )
        .await;
        assert_eq!(mana(&s, a), 300);
        assert_eq!(
            [hp(&s, a), hp(&s, b), hp(&s, c), hp(&s, d)],
            [433, 433, 433, 100]
        );
        // without a group the caster takes it all
        s.groups.groups.clear();
        land(
            &mut s,
            a,
            a,
            spell(611, &[(SE_HEAL_GROUP_FROM_MANA, 500, 20, 0)], false),
        )
        .await;
        assert_eq!((mana(&s, a), hp(&s, a)), (0, 433 + 600));
    }

    #[tokio::test]
    async fn drains_and_percents_of_a_pool() {
        let (mut s, [a, ..], foe) = fixture();
        land(
            &mut s,
            foe,
            a,
            spell(620, &[(SE_MANA_DRAIN_WITH_DMG, 200, -3, 0)], true),
        )
        .await;
        assert_eq!((mana(&s, a), hp(&s, a)), (800, 940));
        land(
            &mut s,
            foe,
            a,
            spell(621, &[(SE_END_DRAIN_WITH_DMG, 400, -1, 0)], true),
        )
        .await;
        assert_eq!((s.entity.clients[&a].endurance, hp(&s, a)), (600, 900));
        // a quarter of the mana back, and a tenth of the endurance gone (150 at most)
        land(
            &mut s,
            a,
            a,
            spell(622, &[(SE_INSTANT_MANA_PCT, 2500, 0, 150)], false),
        )
        .await;
        assert_eq!(mana(&s, a), 950);
        land(
            &mut s,
            foe,
            a,
            spell(623, &[(SE_INSTANT_ENDURANCE_PCT, -1000, 0, 0)], true),
        )
        .await;
        assert_eq!(s.entity.clients[&a].endurance, 500);
        // an NPC has no pool to drain
        land(
            &mut s,
            a,
            foe,
            spell(620, &[(SE_MANA_DRAIN_WITH_DMG, 200, -3, 0)], true),
        )
        .await;
        assert_eq!(hp(&s, foe), 3000);
    }

    #[tokio::test]
    async fn health_is_transferred_and_paid_when_the_cast_is_done() {
        let (mut s, [a, b, ..], foe) = fixture();
        // half the caster's hit points as damage, a quarter of them paid
        let burn = spell(630, &[(SE_HEALTH_TRANSFER, 250, -500, 0)], true);
        s.spells.insert_for_test(burn);
        let burn = s.spells.get(630).unwrap().clone();
        s.spell_finished(a, foe, &burn).await;
        assert_eq!((hp(&s, foe), hp(&s, a)), (2500, 750));
        // as a heal, from full hit points: the caster is left with a tenth
        set_hp(&mut s, b, 100);
        let valor = spell(631, &[(SE_HEALTH_TRANSFER, 900, 300, 0)], false);
        s.spells.insert_for_test(valor);
        let valor = s.spells.get(631).unwrap().clone();
        s.spell_finished(a, b, &valor).await;
        assert_eq!((hp(&s, b), hp(&s, a)), (400, 100));
        // all of them: the caster dies
        let lifeburn = spell(632, &[(SE_HEALTH_TRANSFER, 1000, -1000, 0)], true);
        s.spells.insert_for_test(lifeburn);
        let lifeburn = s.spells.get(632).unwrap().clone();
        s.spell_finished(a, foe, &lifeburn).await;
        assert_eq!(hp(&s, foe), 1500);
        assert!(
            s.entity
                .clients
                .values()
                .any(|c| c.name == b"Aaa" && c.combat.dead)
        );
    }
}
