//! SE_CancelMagic (27), SE_DispelDetrimental (154), SE_DispelBeneficial (209) and SE_Purify (291) of
//! `Mob::SpellEffect`, with `Mob::DispelMagic` and `Mob::TryDispel`.

use crate::Server;
use crate::spell_data::SpellData;

pub(crate) const SE_CANCEL_MAGIC: i32 = 27;
pub(crate) const SE_DISPEL_DETRIMENTAL: i32 = 154;
pub(crate) const SE_DISPEL_BENEFICIAL: i32 = 209;
pub(crate) const SE_PURIFY: i32 = 291;
/// `SpecialAbility::DispellImmunity`
const DISPELL_IMMUNITY: usize = 18;
/// SPELL_NO_EFFECT: "Your target looks unaffected."
const SPELL_NO_EFFECT: u32 = 268;
/// Chat::SpellFailure
const CHAT_SPELL_FAILURE: u32 = 289;
/// the resurrection and revival sickness spells
const SICKNESS: [u16; 5] = [756, 757, 5249, 13087, 37624];

impl Server {
    /// `caster->GetCasterLevel(spell_id)`: the level and the effective casting level bonuses (the TryDispel
    /// callers pass it, not the plain level; kept small, `spell_mob` builds a whole `Mob`).
    #[inline(never)]
    pub(crate) fn effective_caster_level(&self, id: u16) -> Option<u8> {
        self.spell_mob(id).map(|m| m.caster_level().min(255) as u8)
    }

    /// `Mob::TryDispel`: the effect value is a level modifier on the caster's level.
    pub(crate) fn try_dispel(&mut self, caster_level: u8, buff_level: u8, modifier: i32) -> bool {
        // `caster_level += level_modifier - 1` on a uint8 wraps
        let level = i32::from((i32::from(caster_level) + modifier - 1) as u8);
        let mut chance = 32;
        let diff = level - i32::from(buff_level);
        if diff > 0 {
            chance += diff * 7;
        } else if diff < 0 {
            chance += diff * 2;
        }
        if chance >= 100 {
            return true;
        }
        self.roll_percent(i64::from(chance.max(10)))
    }

    fn buff_spell_at(&self, id: u16, slot: usize) -> Option<(std::sync::Arc<SpellData>, u8)> {
        let b = self.entity.mob_ref(id)?.buffs.slots.get(slot)?.as_ref()?;
        Some((self.spells.get(b.row.spell_id)?.clone(), b.row.caster_level))
    }

    /// One of the four dispel effects of `spell` (effect slot `i`, value `effect_value`) on `target`.
    pub(crate) fn dispel_effect(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        i: usize,
        effect_value: i64,
    ) {
        let effect = spell.formula.effect_id[i];
        let slots = self
            .entity
            .mob_ref(target)
            .map_or(0, |m| m.buffs.slots.len());
        if effect != SE_PURIFY {
            let immune = self.entity.npcs.get(&target).is_some_and(|n| {
                crate::combat_data::ability(&n.npc_type.special_abilities, DISPELL_IMMUNITY).0 != 0
            });
            if immune {
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message_string_args(
                        CHAT_SPELL_FAILURE,
                        SPELL_NO_EFFECT,
                        &[spell.name.as_bytes()],
                    );
                }
                return;
            }
        }
        match effect {
            SE_CANCEL_MAGIC => {
                let level = self.effective_caster_level(caster);
                for slot in 0..slots {
                    let Some((sp, buff_level)) = self.buff_spell_at(target, slot) else {
                        continue;
                    };
                    if sp.dispel_flag == 0
                        && !self.rules.f().is_discipline(sp.id, &sp.formula)
                        && let Some(level) = level
                        && self.try_dispel(level, buff_level, effect_value as i32)
                    {
                        self.fade_spell_buff(target, slot);
                        break;
                    }
                }
            }
            SE_DISPEL_DETRIMENTAL | SE_DISPEL_BENEFICIAL => {
                let chance = spell.formula.base_value[i];
                let want_beneficial = effect == SE_DISPEL_BENEFICIAL;
                for slot in 0..slots {
                    let Some((sp, _)) = self.buff_spell_at(target, slot) else {
                        continue;
                    };
                    if sp.is_beneficial() == want_beneficial && sp.dispel_flag == 0 {
                        let roll = self
                            .zone
                            .as_mut()
                            .map_or(1001, |z| z.spawns.random.int(1, 1000));
                        if roll <= chance {
                            self.fade_spell_buff(target, slot);
                            break;
                        }
                    }
                }
            }
            SE_PURIFY => {
                // up to base value detrimental effects, not charm, fear or the sicknesses
                let count = usize::try_from(spell.formula.base_value[i])
                    .unwrap_or(0)
                    .min(slots);
                for slot in 0..count {
                    let Some((sp, _)) = self.buff_spell_at(target, slot) else {
                        continue;
                    };
                    let has = |e: i32| sp.formula.effect_id.contains(&e);
                    if !sp.is_beneficial() && !has(22) && !has(23) && !SICKNESS.contains(&sp.id) {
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
    /// `Mob::TryDispel`: the caster's level plus the level modifier is a uint8 in the C++ and wraps, so a
    /// level 5 caster with a modifier of -10 dispels like level 250. Before, it dispelled like level -6.
    #[tokio::test]
    async fn the_dispel_level_wraps_like_a_byte() {
        let (mut s, _, _) = crate::spell_effects::tests::zone_fixture();
        for _ in 0..50 {
            assert!(s.try_dispel(5, 1, -10));
        }
    }
}
