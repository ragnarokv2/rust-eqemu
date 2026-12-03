//! SE_Illusion (58) and SE_IllusionCopy (156): `Mob::ApplySpellEffectIllusion` and the reset to the base look
//! when the buff fades (`BuffFadeBySlot`). The look itself is `Server::send_illusion` (illusion.rs).
//! Not ported: `SetFaceAppearance` for a Drakkin illusion (the heritage goes into the packet only), the
//! wear change of an NPC (only clients have materials here), `GetCasterLevel` bonuses.

use crate::Server;
use crate::illusion::Appearance;

const SPELL_MINOR_ILLUSION: u16 = 287;
const SPELL_ILLUSION_TREE: u16 = 601;
const SPELL_ILLUSION_FEMALE: u16 = 1731;
const SPELL_ILLUSION_MALE: u16 = 1732;
const RACE_ELEMENTAL: i32 = 75;
const RACE_DRAKKIN: i32 = 522;
/// `AppearanceType::Size`
const AT_SIZE: u16 = 29;
/// `EQ::textures::LastTintableTexture` (tintFeet)
const LAST_TINTABLE_TEXTURE: usize = 6;

impl Server {
    fn target_look(&self, caster: u16) -> Option<(u16, u8, u8, u16, u8)> {
        let t = self.target_of(caster)?;
        let (race, gender, texture) = if let Some(n) = self.entity.npcs.get(&t) {
            (n.race, n.gender, n.texture)
        } else {
            let c = self.entity.clients.get(&t)?;
            (c.race, c.gender, u8::MAX)
        };
        let base_race = self.entity.npcs.get(&t).map_or_else(
            || {
                self.entity
                    .clients
                    .get(&t)
                    .map_or(race, |c| c.pp.race as u16)
            },
            |n| {
                if n.use_model != 0 {
                    n.use_model
                } else {
                    n.npc_type.race
                }
            },
        );
        Some((race, gender, texture, base_race, 0))
    }

    fn target_of(&self, id: u16) -> Option<u16> {
        self.entity
            .clients
            .get(&id)
            .and_then(|c| c.combat.target)
            .or_else(|| self.entity.npcs.get(&id).and_then(|n| n.combat.target))
    }

    fn wear_changes(&mut self, id: u16) {
        for slot in 0..=LAST_TINTABLE_TEXTURE {
            self.send_wear_change(id, slot);
        }
    }

    /// `Mob::ApplySpellEffectIllusion(spell_id, caster, buffslot, base, limit, max)` on `target`.
    pub(crate) fn apply_spell_effect_illusion(
        &mut self,
        spell_id: u16,
        caster: u16,
        target: u16,
        buffslot: i32,
        (base, limit, max): (i32, i32, i32),
    ) {
        if base == -1 {
            // gender illusions: they copy the caster's target
            let Some((race, gender, texture, base_race, _)) = self.target_look(caster) else {
                self.illusion_persistence(spell_id, caster, target, buffslot);
                return;
            };
            let a = if spell_id == SPELL_ILLUSION_MALE || spell_id == SPELL_ILLUSION_FEMALE {
                Appearance {
                    gender_id: u8::from(spell_id == SPELL_ILLUSION_FEMALE),
                    race_id: base_race,
                    texture,
                    ..Default::default()
                }
            } else {
                Appearance {
                    gender_id: u8::from(gender == 0),
                    race_id: race,
                    texture,
                    ..Default::default()
                }
            };
            self.send_illusion(target, &a);
        } else {
            let current_gender = self
                .entity
                .npcs
                .get(&target)
                .map(|n| n.gender)
                .or_else(|| self.entity.clients.get(&target).map(|c| c.gender))
                .unwrap_or(0);
            let gender_id = if max > 0 && (max != 3 || limit == 0) {
                (max - 1) as u8
            } else {
                crate::default_gender::default_gender(base as u16, current_gender)
            };
            let race_size = crate::npc::race_gender_default_height(base, i32::from(gender_id));
            let mut a = Appearance {
                gender_id,
                race_id: base as u16,
                ..Default::default()
            };
            if base != RACE_ELEMENTAL && base != RACE_DRAKKIN {
                if max > 0 {
                    if limit != 0 {
                        a.texture = limit as u8;
                        a.helmet_texture = if max != 3 { max as u8 } else { limit as u8 };
                    }
                } else {
                    a.texture = limit as u8;
                    a.helmet_texture = max as u8;
                }
            } else if base == RACE_ELEMENTAL {
                a.texture = limit as u8;
            } else {
                a.drakkin_heritage = limit as u32;
            }
            self.send_illusion(target, &a);
            self.send_appearance(target, AT_SIZE, race_size as u32, true);
        }
        self.wear_changes(target);
        self.illusion_persistence(spell_id, caster, target, buffslot);
    }

    /// The tail of `ApplySpellEffectIllusion`: the buff persists through death when the caster cast it on
    /// itself and has illusion persistence (or the rule is on); Minor Illusion and Illusion: Tree never do.
    fn illusion_persistence(&mut self, spell_id: u16, caster: u16, target: u16, buffslot: i32) {
        let Ok(slot) = usize::try_from(buffslot) else {
            return;
        };
        let persists = caster == target
            && spell_id != SPELL_MINOR_ILLUSION
            && spell_id != SPELL_ILLUSION_TREE
            && (self.rules.b("Spells:IllusionsAlwaysPersist")
                || self.entity.clients.get(&target).is_some_and(|c| {
                    c.mob.buffs.stats.illusion_persistence != 0
                        || c.aa.bonuses.illusion_persistence != 0
                })
                || self
                    .entity
                    .npcs
                    .get(&target)
                    .is_some_and(|n| n.mob.buffs.stats.illusion_persistence != 0));
        if let Some(b) = self
            .buffs_mut(target)
            .and_then(|b| b.slots.get_mut(slot))
            .and_then(Option::as_mut)
        {
            b.row.persistent = u8::from(persists);
        }
    }

    /// SE_IllusionCopy: the caster takes the look and size of its target.
    pub(crate) fn illusion_copy(&mut self, caster: u16, target: u16) {
        if self
            .entity
            .clients
            .get(&target)
            .is_some_and(|c| c.illusion_block)
            && self.entity.clients.contains_key(&caster)
        {
            return;
        }
        let Some((race, gender, texture, _, _)) = self.target_look(caster) else {
            return;
        };
        self.send_illusion(
            target,
            &Appearance {
                gender_id: gender,
                race_id: race,
                texture,
                ..Default::default()
            },
        );
        let size = self
            .target_of(caster)
            .and_then(|t| {
                self.entity
                    .npcs
                    .get(&t)
                    .map(|n| n.size)
                    .or_else(|| self.entity.clients.get(&t).map(|c| c.size))
            })
            .unwrap_or(0.0);
        self.send_appearance(caster, AT_SIZE, size as u32, true);
        self.wear_changes(caster);
    }

    /// `BuffFadeBySlot`'s SE_Illusion / SE_IllusionCopy: the base race, gender and size come back.
    pub(crate) fn illusion_faded(&mut self, id: u16) {
        self.send_illusion(id, &Appearance::default());
        self.wear_changes(id);
    }
}
