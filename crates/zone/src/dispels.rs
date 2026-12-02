//! Dispels: zone/spell_effects.cpp `SpellEffect::CancelMagic`, `DispelDetrimental`,
//! `DispelBeneficial` and `Purify`, `Mob::DispelMagic` and `Mob::TryDispel` - upstream 57a09d4.
//!
//! The caster's level is its own level (`GetCasterLevel`'s focus and item bonuses are not ported).

use eq_formulas::Mob;

use crate::Server;
use crate::spell_data::SpellData;

pub(crate) const SE_CANCEL_MAGIC: i32 = 27;
pub(crate) const SE_DISPEL_DETRIMENTAL: i32 = 154;
pub(crate) const SE_DISPEL_BENEFICIAL: i32 = 209;
pub(crate) const SE_PURIFY: i32 = 291;

/// SpecialAbility::DispellImmunity
const DISPEL_IMMUNITY: usize = 18;
const CHAT_SPELL_FAILURE: u32 = 289;
/// "Your target looks unaffected."
const SPELL_NO_EFFECT: u32 = 268;
/// SPELL_RESURRECTION_SICKNESS (four of them) and SPELL_REVIVAL_SICKNESS: a purify leaves them
const SICKNESSES: [u16; 5] = [756, 757, 5249, 13087, 37624];

pub(crate) fn is_dispel_effect(effect: i32) -> bool {
    matches!(
        effect,
        SE_CANCEL_MAGIC | SE_DISPEL_DETRIMENTAL | SE_DISPEL_BENEFICIAL | SE_PURIFY
    )
}

/// Mob::TryDispel's chance in percent: 32 for a caster of the level the buff was cast at, seven
/// more for each level above and two less for each below, 10 at least. The spell's value counts
/// as levels (less one), in the eight bits of the C++ level.
pub(crate) fn dispel_chance(caster_level: u8, buff_level: u8, level_modifier: i32) -> i32 {
    let caster_level = (i32::from(caster_level) + level_modifier - 1) as u8;
    let level_diff = i32::from(caster_level) - i32::from(buff_level);
    let chance = 32
        + if level_diff > 0 {
            level_diff * 7
        } else {
            level_diff * 2
        };
    if chance >= 100 { 100 } else { chance.max(10) }
}

impl Server {
    /// The dispel in slot `i` of `spell` lands on `target`.
    pub(crate) fn dispel_effect(
        &mut self,
        caster: u16,
        target: u16,
        m: &Mob,
        spell: &SpellData,
        i: usize,
        value: i64,
    ) {
        let effect = spell.formula.effect_id[i];
        if effect != SE_PURIFY
            && self.entity.npcs.get(&target).is_some_and(|n| {
                crate::combat_data::ability(&n.npc_type.special_abilities, DISPEL_IMMUNITY).0 != 0
            })
        {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string_args(
                    CHAT_SPELL_FAILURE,
                    SPELL_NO_EFFECT,
                    &[spell.name.as_bytes()],
                );
            }
            return;
        }
        // (slot, spell, the level it was cast at) of every buff, in slot order
        let buffs: Vec<(usize, std::sync::Arc<SpellData>, u8)> =
            self.entity.mob_ref(target).map_or(vec![], |t| {
                t.buffs
                    .slots
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, b)| {
                        let b = b.as_ref()?;
                        let s = self.spells.get(b.row.spell_id)?;
                        Some((slot, s.clone(), b.row.caster_level))
                    })
                    .collect()
            });
        match effect {
            // Mob::DispelMagic: the first buff the caster's level overcomes
            SE_CANCEL_MAGIC => {
                let value = value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                for (slot, s, level) in buffs {
                    if s.dispel_flag != 0 || self.rules.f().is_discipline(s.id, &s.formula) {
                        continue;
                    }
                    let chance = dispel_chance(m.level, level, value);
                    if chance >= 100 || self.roll(chance) {
                        self.fade_spell_buff(target, slot);
                        break;
                    }
                }
            }
            // the first harmful (or helpful) buff that a roll in a thousand takes
            SE_DISPEL_DETRIMENTAL | SE_DISPEL_BENEFICIAL => {
                let chance = spell.formula.base_value[i];
                let harmful = effect == SE_DISPEL_DETRIMENTAL;
                for (slot, s, _) in buffs {
                    if s.formula.detrimental == harmful
                        && s.dispel_flag == 0
                        && self.roll_int(1, 1000) <= chance
                    {
                        self.fade_spell_buff(target, slot);
                        break;
                    }
                }
            }
            // every harmful buff in the first slots, but a charm, a fear and the sicknesses
            SE_PURIFY => {
                let count = usize::try_from(spell.formula.base_value[i]).unwrap_or(0);
                for (slot, s, _) in buffs {
                    if slot < count
                        && s.formula.detrimental
                        && !crate::charm::is_charm_spell(&s)
                        && !crate::crowd_control::is_fear_spell(&s)
                        && !SICKNESSES.contains(&s.id)
                    {
                        self.fade_spell_buff(target, slot);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_rof2::ops::{OP_FormattedMessage, OP_SimpleMessage};

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    const DISPEL: u16 = 340;

    /// A buff of 20 tics (a change of one stat, another for each id from 350 on so that they
    /// stack) that can be dispelled.
    fn buff(id: u16, harmful: bool) -> SpellData {
        let mut spell = SpellData::from_row(SpellsNew::default(), id);
        spell.formula.effect_id = [254; 12];
        spell.formula.effect_id[0] = 4 + i32::from(id.saturating_sub(350) % 7);
        spell.formula.formula[0] = 100;
        spell.formula.base_value[0] = if harmful { -5 } else { 5 };
        spell.formula.buff_duration_formula = 3;
        spell.formula.buff_duration = 20;
        spell.formula.detrimental = harmful;
        spell.formula.target_type = 5;
        spell.formula.resist_type = 0;
        spell.formula.mana = 10;
        spell.dispel_flag = 0;
        spell
    }

    /// An instant spell with one dispel effect.
    fn dispel(effect: i32, base: i32, harmful: bool) -> SpellData {
        let mut spell = buff(DISPEL, harmful);
        spell.formula.effect_id[0] = effect;
        spell.formula.base_value[0] = base;
        spell.formula.buff_duration_formula = 0;
        spell.formula.buff_duration = 0;
        spell
    }

    fn npc(s: &mut Server, special: &str) -> u16 {
        s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 30,
                max_hp: 1000,
                current_hp: 1000,
                special_abilities: special.into(),
                ..Default::default()
            }),
            0,
            [5.0, 5.0, 0.0, 0.0],
            None,
        ))
    }

    /// A zone, a level 30 caster and an NPC.
    fn world() -> (Server, u16, u16) {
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
        c.class_ = 14;
        c.level = 30;
        c.name = b"Ench".to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 100;
        c.mana = 500;
        let caster = s.entity.add_client(c);
        let target = npc(&mut s, "");
        (s, caster, target)
    }

    async fn cast(s: &mut Server, caster: u16, target: u16, spell: &SpellData) {
        s.spells.insert_for_test(spell.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, target, &mob, spell).await;
    }

    /// The spells of the buffs on `id`, in slot order.
    fn buffs(s: &Server, id: u16) -> Vec<u16> {
        s.entity
            .mob_ref(id)
            .unwrap()
            .buffs
            .slots
            .iter()
            .flatten()
            .map(|b| b.row.spell_id)
            .collect()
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

    #[test]
    fn the_chance_of_a_cancel_magic() {
        // the same level: 32 with a value of 1
        assert_eq!(dispel_chance(30, 30, 1), 32);
        // seven more a level above (the value counts as levels), two less a level below
        assert_eq!(dispel_chance(31, 30, 1), 39);
        assert_eq!(dispel_chance(30, 30, 5), 60);
        assert_eq!(dispel_chance(30, 35, 1), 22);
        // never under 10, and sure from 100 on
        assert_eq!(dispel_chance(10, 60, 1), 10);
        assert_eq!(dispel_chance(60, 50, 1), 100);
        // the level is a byte in the C++
        assert_eq!(dispel_chance(250, 0, 10), 32 + 3 * 7);
    }

    #[tokio::test]
    async fn a_cancel_magic_takes_the_first_buff_it_overcomes() {
        let (mut s, caster, target) = world();
        let mut fixed = buff(350, false);
        fixed.dispel_flag = 1;
        cast(&mut s, caster, target, &fixed).await;
        cast(&mut s, caster, target, &buff(351, false)).await;
        cast(&mut s, caster, target, &buff(352, true)).await;
        assert_eq!(buffs(&s, target), vec![350, 351, 352]);
        // nine levels over the buffs: sure
        let cancel = dispel(SE_CANCEL_MAGIC, 11, true);
        cast(&mut s, caster, target, &cancel).await;
        assert_eq!(
            buffs(&s, target),
            vec![350, 352],
            "not the one that cannot be dispelled"
        );
        cast(&mut s, caster, target, &cancel).await;
        assert_eq!(buffs(&s, target), vec![350]);
        cast(&mut s, caster, target, &cancel).await;
        assert_eq!(buffs(&s, target), vec![350]);
    }

    #[tokio::test]
    async fn a_weak_cancel_magic_fails_now_and_then() {
        let (mut s, caster, target) = world();
        let cancel = dispel(SE_CANCEL_MAGIC, 1, true);
        let (mut gone, mut held) = (0, 0);
        for _ in 0..300 {
            cast(&mut s, caster, target, &buff(350, false)).await;
            cast(&mut s, caster, target, &cancel).await;
            if buffs(&s, target).is_empty() {
                gone += 1;
            } else {
                held += 1;
                s.fade_buffs_with_effect(target, 4);
            }
        }
        // 32 in a hundred
        assert!((50..150).contains(&gone), "{gone} of 300");
        assert!(held > 0);
    }

    #[tokio::test]
    async fn an_npc_can_be_immune_to_dispels() {
        let (mut s, caster, _) = world();
        let immune = npc(&mut s, "18,1");
        cast(&mut s, caster, immune, &buff(351, false)).await;
        lines(&mut s, caster);
        for effect in [SE_CANCEL_MAGIC, SE_DISPEL_BENEFICIAL] {
            cast(&mut s, caster, immune, &dispel(effect, 1000, true)).await;
            assert_eq!(buffs(&s, immune), vec![351]);
            assert_eq!(lines(&mut s, caster), vec![SPELL_NO_EFFECT]);
        }
    }

    #[tokio::test]
    async fn dispels_of_one_kind_of_buff() {
        let (mut s, caster, target) = world();
        cast(&mut s, caster, target, &buff(351, false)).await;
        cast(&mut s, caster, target, &buff(352, true)).await;
        cast(&mut s, caster, target, &buff(353, false)).await;
        cast(&mut s, caster, target, &buff(354, true)).await;
        // a thousand in a thousand: the first harmful one, and only one
        let cure = dispel(SE_DISPEL_DETRIMENTAL, 1000, false);
        cast(&mut s, caster, target, &cure).await;
        assert_eq!(buffs(&s, target), vec![351, 353, 354]);
        let strip = dispel(SE_DISPEL_BENEFICIAL, 1000, true);
        cast(&mut s, caster, target, &strip).await;
        assert_eq!(buffs(&s, target), vec![353, 354]);
        // no chance at all
        cast(
            &mut s,
            caster,
            target,
            &dispel(SE_DISPEL_BENEFICIAL, 0, true),
        )
        .await;
        assert_eq!(buffs(&s, target), vec![353, 354]);
    }

    #[tokio::test]
    async fn a_purify_clears_the_first_slots() {
        let (mut s, caster, target) = world();
        cast(&mut s, caster, target, &buff(351, true)).await;
        cast(&mut s, caster, target, &buff(352, false)).await;
        let mut fear = buff(353, true);
        fear.formula.effect_id[1] = crate::crowd_control::SE_FEAR;
        cast(&mut s, caster, target, &fear).await;
        cast(&mut s, caster, target, &buff(354, true)).await;
        cast(&mut s, caster, target, &buff(355, true)).await;
        assert_eq!(buffs(&s, target), vec![351, 352, 353, 354, 355]);
        // the first four slots: the harmful ones go, but not the fear
        cast(&mut s, caster, target, &dispel(SE_PURIFY, 4, false)).await;
        assert_eq!(buffs(&s, target), vec![352, 353, 355]);
    }

    /// What a dispel takes away is undone like any buff that ends: a mesmerised NPC wakes.
    #[tokio::test]
    async fn a_dispelled_mesmerise_wakes_the_npc() {
        let (mut s, caster, target) = world();
        let mut mez = buff(356, true);
        mez.formula.effect_id[0] = crate::crowd_control::SE_MEZ;
        mez.formula.base_value[0] = 1;
        mez.formula.max_value[0] = 55;
        cast(&mut s, caster, target, &mez).await;
        assert!(s.is_mezzed(target));
        cast(&mut s, caster, target, &dispel(SE_CANCEL_MAGIC, 11, true)).await;
        assert!(!s.is_mezzed(target));
    }
}
