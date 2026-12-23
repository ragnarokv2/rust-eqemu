//! Invisibility: SE_Invisibility / Invisibility2 (12, 314), InvisVsUndead / InvisVsUndead2 (28, 315),
//! InvisVsAnimals / ImprovedInvisAnimals (29, 316) and SE_SeeInvis (13): `Mob::CalcInvisibleLevel`,
//! `CalcSeeInvisibleLevel`, `SetInvisible`, `IsInvisible`, `BreakInvisibleSpells`, `BuffFadeByEffect`, the
//! buff tic of `DoBuffTic`, `CommonBreakInvisibleFromCombat`, and `Client::DoEnduranceUpkeep` (SE_Stamina's
//! `EnduranceReduction` is read there).
//!
//! Not ported: the GM invisibility spawn flag, and the invisible
//! Lua / GM command hooks that set `nobuff_invisible` (`#invis` is not ported either).

use crate::Server;
use crate::client::Client;
use crate::combat::Body;
use crate::mob::MobState;
use crate::npc::Npc;
use crate::spell_data::SpellData;

/// `AppearanceType::Invisibility`
const AT_INVISIBILITY: u16 = 3;
/// `Chat::Spells`, `INVIS_BEGIN_BREAK`: "You feel yourself starting to appear."
const SPELLS: u32 = 264;
const INVIS_BEGIN_BREAK: u32 = 275;
/// `EQ::skills::SkillDivination`
const DIVINATION: usize = 18;
const UNDEAD: u8 = 3;
const SUMMONED_UNDEAD: u8 = 8;
const ANIMAL: u8 = 21;

pub(crate) const INVISIBILITY: [i32; 2] = [12, 314];
pub(crate) const INVIS_UNDEAD: [i32; 2] = [28, 315];
pub(crate) const INVIS_ANIMALS: [i32; 2] = [316, 29];
const NEGATE_IF_COMBAT: i32 = 94;

/// `Mob::GetSeeInvisibleLevelFromNPCStat`: the `see_invis` column of an NPC type is a level (100 per level
/// above the first) and a chance in percent; `roll` is a 0..=99 roll for each chance asked.
pub(crate) fn see_invis_level(stat: i32, mut roll: impl FnMut() -> i32) -> u8 {
    const MAX: i32 = crate::spell_bonuses::MAX_INVISIBILITY_LEVEL;
    if stat <= 0 {
        return 0;
    }
    if stat == 1 {
        return 1;
    }
    // a random chance of the basic level (the C++ goes on to the enhanced levels either way)
    if stat > 1 && stat < 100 && roll() < stat {
        return 1;
    }
    let level = 1 + stat / 100;
    let chance = stat % 100;
    if chance == 0 || roll() < chance {
        return level.min(MAX) as u8;
    }
    (level - 1).min(MAX) as u8
}

/// `Mob::IsInvisible(other)`: `me` is invisible to `other`. `hidden` is a client's hide, `other_sees_hide`
/// the NPC type's `see_hide`.
pub(crate) fn is_invisible(
    me: &MobState,
    hidden: bool,
    other: &MobState,
    other_sees_hide: bool,
    sneaking_behind: bool,
) -> bool {
    // "handle sneaking": who sneaks behind the other is not seen by it
    if sneaking_behind {
        return true;
    }
    if me.invisible != 0 && me.invisible > other.see_invis {
        return true;
    }
    if matches!(other.bodytype, UNDEAD | SUMMONED_UNDEAD)
        && me.invisible_undead != 0
        && me.invisible_undead > other.see_invis_undead
    {
        return true;
    }
    if other.bodytype == ANIMAL
        && me.invisible_animals != 0
        && me.invisible_animals > other.see_invis
    {
        return true;
    }
    hidden && !other_sees_hide
}

/// `Client::IsInvisible(npc)`: `is_invisible_to` for who holds the two and not the `Server`.
pub(crate) fn client_invisible_to(c: &Client, npc: &Npc) -> bool {
    let sees_hide = if c.combat.improved_hidden {
        npc.npc_type.see_improved_hide != 0
    } else {
        npc.npc_type.see_hide != 0 || npc.npc_type.see_improved_hide != 0
    };
    let behind = c.combat.sneaking && crate::combat::behind(Body::from(c), Body::from(npc));
    is_invisible(&c.mob, c.combat.hidden, &npc.mob, sees_hide, behind)
}

impl Server {
    /// `Mob::IsInvisible(other)` for two entities.
    pub(crate) fn is_invisible_to(&self, me: u16, other: u16) -> bool {
        if let (Some(c), Some(n)) = (self.entity.clients.get(&me), self.entity.npcs.get(&other)) {
            return client_invisible_to(c, n);
        }
        let (Some(a), Some(b)) = (self.entity.mob_ref(me), self.entity.mob_ref(other)) else {
            return false;
        };
        let hidden = self
            .entity
            .clients
            .get(&me)
            .is_some_and(|c| c.combat.hidden);
        let improved = self
            .entity
            .clients
            .get(&me)
            .is_some_and(|c| c.combat.improved_hidden);
        let sees_hide = self.entity.npcs.get(&other).is_some_and(|n| {
            if improved {
                n.npc_type.see_improved_hide != 0
            } else {
                n.npc_type.see_hide != 0 || n.npc_type.see_improved_hide != 0
            }
        });
        let sneaking = self
            .entity
            .clients
            .get(&me)
            .map(|c| c.combat.sneaking)
            .or_else(|| self.entity.npcs.get(&me).map(|n| n.combat.sneaking))
            .unwrap_or(false);
        let behind = sneaking
            && self
                .combat_body(me)
                .zip(self.combat_body(other))
                .is_some_and(|(m, o)| crate::combat::behind(m, o));
        is_invisible(a, hidden, b, sees_hide, behind)
    }

    /// `Mob::CalcInvisibleLevel` and `CalcSeeInvisibleLevel` (a part of `CalcBonuses`): the levels follow
    /// the buffs, and a change of the invisibility level is sent as the invisibility appearance.
    pub(crate) fn calc_invisible_levels(&mut self, id: u16) {
        // the item and AA parts of SeeInvis: a client's worn effects and AAs, an NPC's equipment
        let gear = if let Some(c) = self.entity.clients.get(&id) {
            let mut item = eq_formulas::StatBonuses::default();
            let worn = crate::spell_bonuses::BonusMob::default();
            for fx in c.vitals.worn_fx.iter().filter(|f| f.id == 13) {
                crate::spell_bonuses::apply_spell_bonus(&mut item, &worn, fx);
            }
            item.see_invis.max(c.aa.bonuses.see_invis)
        } else {
            self.entity
                .npcs
                .get(&id)
                .and_then(|n| n.item_bonuses.as_ref())
                .map_or(0, |b| b.see_invis)
        };
        let Some(m) = self.entity.mob_mut(id) else {
            return;
        };
        let s = &m.buffs.stats;
        let was = m.invisible;
        let invisible = s
            .invisibility
            .max(i32::from(m.nobuff_invisible))
            .clamp(0, 255) as u8;
        let undead = s.invisibility_verse_undead.clamp(0, 255) as u8;
        let animals = s.invisibility_verse_animal.clamp(0, 255) as u8;
        let see = s
            .see_invis
            .max(gear)
            .max(i32::from(m.innate_see_invis))
            .clamp(0, 255) as u8;
        m.invisible = invisible;
        m.invisible_undead = undead;
        m.invisible_animals = animals;
        m.see_invis = see;
        if was != invisible {
            self.send_appearance(id, AT_INVISIBILITY, u32::from(invisible), true);
        }
        self.break_charm_pet_if_conditions_met(id);
    }

    /// `Mob::BreakCharmPetIfConditionsMet`: while the owner has any invisibility effect the charmed pet is lost
    /// when it could not see the owner either (`Pets:LivelikeBreakCharmOnInvis`: always).
    fn break_charm_pet_if_conditions_met(&mut self, id: u16) {
        let Some(pet) = self.pet_of(id).filter(|p| {
            self.entity
                .npcs
                .get(p)
                .and_then(|n| n.pet.as_ref())
                .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED)
        }) else {
            return;
        };
        let (hidden, improved) = self.entity.clients.get(&id).map_or((false, false), |c| {
            (c.combat.hidden, c.combat.improved_hidden)
        });
        // Mob::HasAnInvisibilityEffect: invisible, vs undead, vs animals, hidden or improved hidden
        let invisible = self.entity.mob_ref(id).is_some_and(|m| {
            m.invisible != 0 || m.invisible_animals != 0 || m.invisible_undead != 0
        }) || hidden
            || improved;
        if invisible
            && (self.rules.b("Pets:LivelikeBreakCharmOnInvis") || self.is_invisible_to(id, pet))
        {
            self.buff_fade_charm(pet);
        }
    }

    /// `Mob::BuffFadeByEffect(effect, slot_to_skip)`
    pub(crate) fn buff_fade_by_effect(&mut self, id: u16, effect: i32, skip: Option<usize>) {
        let Some(m) = self.entity.mob_ref(id) else {
            return;
        };
        let slots: Vec<usize> = m
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter(|&(i, b)| {
                Some(i) != skip
                    && b.as_ref().is_some_and(|b| {
                        self.spells
                            .get(b.row.spell_id)
                            .is_some_and(|s| s.formula.effect_id.contains(&effect))
                    })
            })
            .map(|(i, _)| i)
            .collect();
        for slot in slots {
            self.fade_spell_buff(id, slot);
        }
    }

    /// `Client::BreakInvis`: plain invisibility only; the vars drop, no buff fades.
    pub(crate) fn client_break_invis(&mut self, id: u16) {
        if self.entity.mob_ref(id).is_some_and(|m| m.invisible != 0) {
            let mut b = id.to_le_bytes().to_vec();
            b.extend(3u16.to_le_bytes());
            b.extend(0u32.to_le_bytes());
            self.entity
                .queue_clients(Some(id), true, eq_rof2::ops::OP_SpawnAppearance, &b);
            if let Some(m) = self.entity.mob_mut(id) {
                m.invisible = 0;
                m.nobuff_invisible = 0;
                m.invisible_undead = 0;
                m.invisible_animals = 0;
            }
            if let Some(c) = self.cl(id) {
                c.combat.hidden = false;
                c.combat.improved_hidden = false;
            }
        }
    }

    /// `Mob::BreakInvisibleSpells`: the invisibility buffs of every kind the mob is under fade.
    pub(crate) fn break_invisible_spells(&mut self, id: u16) {
        let Some(m) = self.entity.mob_mut(id) else {
            return;
        };
        let (invisible, undead, animals) = (m.invisible != 0, m.invisible_undead != 0, {
            m.invisible_animals != 0
        });
        if invisible {
            m.nobuff_invisible = 0;
            for e in INVISIBILITY {
                self.buff_fade_by_effect(id, e, None);
            }
        }
        if undead {
            if let Some(m) = self.entity.mob_mut(id) {
                m.invisible_undead = 0;
            }
            for e in INVIS_UNDEAD {
                self.buff_fade_by_effect(id, e, None);
            }
        }
        if animals {
            if let Some(m) = self.entity.mob_mut(id) {
                m.invisible_animals = 0;
            }
            for e in INVIS_ANIMALS {
                self.buff_fade_by_effect(id, e, None);
            }
        }
    }

    /// `Mob::CommonBreakInvisibleFromCombat`: attacking ends invisibility, hiding and a negate-if-combat buff.
    pub(crate) fn common_break_invisible_from_combat(&mut self, id: u16) {
        self.common_break_invisible(id);
        let negate = self
            .entity
            .mob_ref(id)
            .is_some_and(|m| m.buffs.stats.negate_if_combat);
        if negate {
            self.buff_fade_by_effect(id, NEGATE_IF_COMBAT, None);
        }
    }

    /// `DoBuffTic` of the invisibility effects: a plain invisibility (not versus Undead / Animals by their
    /// second spell) may drop to its last three tics by a chance that the divination skill and level lower,
    /// and the last tics warn "You feel yourself starting to appear." (not for a bard song).
    pub(crate) fn invisibility_tick(
        &mut self,
        id: u16,
        slot: usize,
        caster: u16,
        spell: &SpellData,
        effect: i32,
        tics: i32,
    ) {
        if crate::bard::is_bard_song(spell) {
            return;
        }
        if matches!(effect, 12 | 28 | 29) && tics > 3 {
            let who = self
                .spell_mob(caster)
                .or_else(|| self.spell_mob(id))
                .map_or((0.0, 0.0), |m| {
                    (f64::from(m.skill[DIVINATION]), f64::from(m.level))
                });
            let chance = 2.0 - 2.0 * ((who.0 + who.1 * 3.0) / 650.0);
            let roll = self
                .zone
                .as_mut()
                .map_or(100.0, |z| z.spawns.random.real(0.0, 100.0));
            if roll < chance
                && let Some(Some(b)) = self.buffs_mut(id).and_then(|b| b.slots.get_mut(slot))
            {
                // Mob::BuffModifyDurationBySpellID
                // BuffModifyDurationBySpellID(spell, 3)
                b.row.ticsremaining = 3;
            }
        }
        let tics = self
            .entity
            .mob_ref(id)
            .and_then(|m| m.buffs.slots.get(slot)?.as_ref())
            .map_or(tics, |b| b.row.ticsremaining);
        if tics <= 3
            && tics > 1
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            c.message_string(SPELLS, INVIS_BEGIN_BREAK);
        }
    }

    /// `Client::DoEnduranceUpkeep`: the endurance every buff with an upkeep costs each second, less the
    /// reduction of SE_Stamina; a buff the client cannot pay for fades.
    pub(crate) fn do_endurance_upkeep(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if !c.buffs.endur_upkeep {
            return;
        }
        let reduction = c.buffs.stats.endurance_reduction;
        let endurance = c.endurance;
        let upkeeps: Vec<(usize, i64)> = c
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, b)| {
                let u = i64::from(
                    self.spells
                        .get(b.as_ref()?.row.spell_id)?
                        .formula
                        .endurance_upkeep,
                );
                (u > 0).then_some((slot, u))
            })
            .collect();
        let has_effect = !upkeeps.is_empty();
        let mut sum = 0i64;
        let mut unpaid = vec![];
        for (slot, mut upkeep) in upkeeps {
            if reduction > 0 {
                if upkeep <= reduction {
                    continue;
                }
                upkeep -= reduction;
            }
            if upkeep + sum > endurance {
                unpaid.push(slot);
            } else {
                sum += upkeep;
            }
        }
        for slot in unpaid {
            self.fade_spell_buff(id, slot);
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            if sum != 0 {
                let end = c.endurance - sum;
                c.set_endurance(end);
            }
            if !has_effect {
                c.buffs.endur_upkeep = false;
            }
        }
    }

    /// The one-second `endupkeep_timer` pass of `Client::Process`.
    pub(crate) fn process_endurance_upkeep(&mut self) {
        let ids: Vec<u16> = self
            .entity
            .clients
            .values_mut()
            .filter(|c| c.in_zone() && !c.combat.dead && !c.zoning)
            .filter_map(|c| c.buffs.endupkeep.check().then_some(c.id))
            .collect();
        for id in ids {
            self.do_endurance_upkeep(id);
            self.refresh_worn_fx(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spell_effects::tests::{spell, zone_fixture};

    #[test]
    fn see_invis_columns_make_levels() {
        let mut always = || 0;
        assert_eq!(see_invis_level(0, &mut always), 0);
        assert_eq!(see_invis_level(1, &mut always), 1);
        assert_eq!(see_invis_level(50, &mut always), 1);
        assert_eq!(see_invis_level(300, &mut always), 4);
        // chance 50 for level 3 (stat 250): a roll of 49 gets it, 50 does not
        assert_eq!(see_invis_level(250, &mut || 49), 3);
        assert_eq!(see_invis_level(250, &mut || 50), 2);
        let mut never = || 99;
        assert_eq!(see_invis_level(50, &mut never), 0);
        assert_eq!(see_invis_level(25499, &mut never), 254);
    }

    /// `Mob::IsInvisible`'s "handle sneaking": a sneaker behind the other mob is invisible to it, in front
    /// of it or without sneaking it is seen.
    #[tokio::test]
    async fn a_sneaker_behind_a_mob_is_not_seen_by_it() {
        let (mut s, me, other) = zone_fixture();
        // the NPC at the origin looks along heading 0; the client stands behind it, then in front
        s.entity.npcs.get_mut(&other).unwrap().position = [0.0, 0.0, 0.0, 0.0];
        let (back, front) = {
            let n: crate::combat::Body = (&s.entity.npcs[&other]).into();
            let at = |y: f32| {
                let mut b = n;
                b.pos = [0.0, y, 0.0, 0.0];
                b
            };
            if crate::combat::behind(at(-10.0), n) {
                (-10.0, 10.0)
            } else {
                (10.0, -10.0)
            }
        };
        s.entity.clients.get_mut(&me).unwrap().position = [0.0, back, 0.0, 0.0];
        assert!(!s.is_invisible_to(me, other), "not sneaking");
        s.entity.clients.get_mut(&me).unwrap().combat.sneaking = true;
        assert!(s.is_invisible_to(me, other), "sneaking behind it");
        s.entity.clients.get_mut(&me).unwrap().position = [0.0, front, 0.0, 0.0];
        assert!(!s.is_invisible_to(me, other), "sneaking in front of it");
    }

    /// `Mob::CalcSeeInvisibleLevel`: the best of the buffs, the worn item effects, the AAs and the innate
    /// level. Before, a client's see-invisible gear and AAs did nothing.
    #[tokio::test]
    async fn worn_see_invisible_and_the_aa_raise_the_see_level() {
        let (mut s, me, _other) = zone_fixture();
        s.calc_invisible_levels(me);
        assert_eq!(s.entity.clients[&me].mob.see_invis, 0);
        s.entity.clients.get_mut(&me).unwrap().vitals.worn_fx = vec![crate::spell_bonuses::Fx {
            id: 13,
            value: 1,
            ..Default::default()
        }];
        s.calc_invisible_levels(me);
        assert_eq!(s.entity.clients[&me].mob.see_invis, 1);
        s.entity.clients.get_mut(&me).unwrap().aa.bonuses.see_invis = 2;
        s.calc_invisible_levels(me);
        assert_eq!(s.entity.clients[&me].mob.see_invis, 2);
    }

    #[tokio::test]
    async fn invisible_versus_the_see_levels_of_the_other() {
        let (mut s, me, other) = zone_fixture();
        let set = |s: &mut Server, f: &dyn Fn(&mut MobState, &mut MobState)| {
            let (c, n) = (
                &mut s.entity.clients.get_mut(&me).unwrap().mob,
                &mut s.entity.npcs.get_mut(&other).unwrap().mob,
            );
            f(c, n);
        };
        let seen = |s: &Server, hidden: bool, sees_hide: bool| {
            is_invisible(
                &s.entity.clients[&me].mob,
                hidden,
                &s.entity.npcs[&other].mob,
                sees_hide,
                false,
            )
        };
        set(&mut s, &|c, n| {
            c.invisible = 2;
            n.see_invis = 2;
        });
        assert!(!seen(&s, false, false));
        set(&mut s, &|_, n| n.see_invis = 1);
        assert!(seen(&s, false, false));
        // invisible versus undead only counts against undead
        set(&mut s, &|c, _| {
            c.invisible = 0;
            c.invisible_undead = 3;
        });
        assert!(!seen(&s, false, false));
        set(&mut s, &|_, n| {
            n.bodytype = UNDEAD;
            n.see_invis_undead = 3;
        });
        assert!(!seen(&s, false, false));
        set(&mut s, &|_, n| n.see_invis_undead = 2);
        assert!(seen(&s, false, false));
        // animals use the plain see invisible level
        set(&mut s, &|c, n| {
            c.invisible_undead = 0;
            c.invisible_animals = 5;
            n.bodytype = ANIMAL;
            n.see_invis = 5;
        });
        assert!(!seen(&s, false, false));
        set(&mut s, &|_, n| n.see_invis = 4);
        assert!(seen(&s, false, false));
        // hiding is seen only by see hide
        set(&mut s, &|c, _| c.invisible_animals = 0);
        assert!(seen(&s, true, false));
        assert!(!seen(&s, true, true));
    }

    /// An invisibility buff makes the level (and the appearance), breaking it fades the buff; a detrimental
    /// spell cast on the invisible mob breaks it too, and the fade of a buff takes the level away.
    #[tokio::test]
    async fn invisibility_buffs_follow_and_break() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let invis = spell(310, 12, 1, 100, false);
        s.spells.insert_for_test(invis.clone());
        s.land_spell(caster, caster, &mob, &invis).await;
        assert_eq!(s.entity.clients[&caster].invisible, 1);
        // the spawn packet of a client shows it
        s.break_invisible_spells(caster);
        assert_eq!(s.entity.clients[&caster].invisible, 0);
        assert!(
            s.entity.clients[&caster]
                .buffs
                .slots
                .iter()
                .all(Option::is_none)
        );
        // a detrimental spell breaks it
        s.land_spell(caster, caster, &mob, &invis).await;
        assert_eq!(s.entity.clients[&caster].invisible, 1);
        let nuke = spell(311, 0, -1, 0, true);
        s.spells.insert_for_test(nuke.clone());
        let npc_mob = s.spell_mob(npc).unwrap();
        s.land_spell(npc, caster, &npc_mob, &nuke).await;
        assert_eq!(s.entity.clients[&caster].invisible, 0);
        // the versus undead and animals kinds are their own levels
        let undead = spell(312, 28, 4, 100, false);
        let animals = spell(313, 29, 6, 100, false);
        for sp in [&undead, &animals] {
            s.spells.insert_for_test(sp.clone());
            s.land_spell(caster, caster, &mob, sp).await;
        }
        let c = &s.entity.clients[&caster];
        assert_eq!(
            (c.invisible, c.invisible_undead, c.invisible_animals),
            (0, 4, 6)
        );
        s.break_invisible_spells(caster);
        let c = &s.entity.clients[&caster];
        assert_eq!((c.invisible_undead, c.invisible_animals), (0, 0));
        assert!(c.buffs.slots.iter().all(Option::is_none));
    }

    /// A See Invisible buff raises `see_invis`.
    #[tokio::test]
    async fn see_invisible_buff_sets_the_level() {
        let (mut s, caster, _npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let see = spell(314, 13, 3, 100, false);
        s.spells.insert_for_test(see.clone());
        s.land_spell(caster, caster, &mob, &see).await;
        assert_eq!(s.entity.clients[&caster].see_invis, 3);
        s.fade_spell_buff(caster, 0);
        assert_eq!(s.entity.clients[&caster].see_invis, 0);
    }

    /// The upkeep of a buff is paid each second less the Stamina reduction; a buff that cannot be paid for fades.
    #[tokio::test]
    async fn endurance_upkeep_is_paid_and_reduced_by_stamina() {
        let (mut s, caster, _npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let mut disc = spell(315, 1, 5, 100, false);
        disc.formula.endurance_upkeep = 10;
        s.spells.insert_for_test(disc.clone());
        s.land_spell(caster, caster, &mob, &disc).await;
        assert!(s.entity.clients[&caster].buffs.endur_upkeep);
        s.entity.clients.get_mut(&caster).unwrap().max_end = 1000;
        s.entity.clients.get_mut(&caster).unwrap().endurance = 100;
        s.do_endurance_upkeep(caster);
        assert_eq!(s.entity.clients[&caster].endurance, 90);
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .buffs
            .stats
            .endurance_reduction = 4;
        s.do_endurance_upkeep(caster);
        assert_eq!(s.entity.clients[&caster].endurance, 84);
        // a reduction of the whole upkeep: free
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .buffs
            .stats
            .endurance_reduction = 10;
        s.do_endurance_upkeep(caster);
        assert_eq!(s.entity.clients[&caster].endurance, 84);
        // too little endurance: the buff fades
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .buffs
            .stats
            .endurance_reduction = 0;
        s.entity.clients.get_mut(&caster).unwrap().endurance = 9;
        s.do_endurance_upkeep(caster);
        assert!(
            s.entity.clients[&caster]
                .buffs
                .slots
                .iter()
                .all(Option::is_none)
        );
        s.do_endurance_upkeep(caster);
        assert!(!s.entity.clients[&caster].buffs.endur_upkeep);
    }
}
