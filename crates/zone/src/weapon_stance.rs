//! SE_Weapon_Stance (476), `Client::ApplyWeaponsStance` (client.cpp): a buff or an AA names, per weapon
//! setup (0 two hander, 1 shield, 2 dual wield), a buff spell. Each time the weapons change the matching buff
//! is cast on the client and the others are taken off. The AA is switched with its toggle hotkey
//! (`aa.cpp` `TogglePassiveAlternativeAdvancement`). Item worn effects with the effect are not computed
//! in this port (no item bonus), so only the spell and AA kinds exist.

use crate::Server;
use crate::combat::weapon;
use eq_formulas::combat::{SLOT_PRIMARY, SLOT_SECONDARY};

const SE_WEAPON_STANCE: i32 = 476;

/// `Client::weaponstance`
#[derive(Clone, Debug, Default)]
pub struct WeaponStanceState {
    pub spell_enabled: bool,
    pub aa_enabled: bool,
    pub spell_buff: u16,
    pub aa_buff: u16,
}

impl Server {
    /// (two hander, shield, dual wield) equipped
    fn stance_equipment(&self, id: u16) -> (bool, bool, bool) {
        let Some(c) = self.entity.clients.get(&id) else {
            return (false, false, false);
        };
        let main = weapon(c, SLOT_PRIMARY);
        let off = weapon(c, SLOT_SECONDARY);
        let two = main.is_some_and(|i| matches!(i.item.ItemType, 1 | 4 | 35));
        let shield = off.is_some_and(|i| i.item.ItemType == 8);
        // HasDualWeaponsEquipped: Mob::CalcItemBonuses sets it from CanThisClassDualWield
        let dual = crate::combat::can_dual_wield(c, &self.combat_data, &self.rules);
        (two, shield, dual)
    }

    /// The buff of each stance from `(spell, stance type)` entries: a spell of a higher rank wins.
    fn stance_spells(&self, entries: impl Iterator<Item = (i32, i32)>) -> [u16; 3] {
        let mut out = [0u16; 3];
        for (spell, kind) in entries {
            let (Ok(spell), Ok(kind)) = (u16::try_from(spell), usize::try_from(kind)) else {
                continue;
            };
            let Some(new) = self.spells.get(spell) else {
                continue;
            };
            if kind > 2 {
                continue;
            }
            let better = out[kind] == 0
                || self
                    .spells
                    .get(out[kind])
                    .is_some_and(|old| old.rank < new.rank);
            if better {
                out[kind] = spell;
            }
        }
        out
    }

    fn has_buff_of(&self, id: u16, spell: u16) -> bool {
        spell != 0
            && self.entity.mob_ref(id).is_some_and(|m| {
                m.buffs
                    .slots
                    .iter()
                    .flatten()
                    .any(|b| b.row.spell_id == spell)
            })
    }

    /// One kind (spell or AA) of `ApplyWeaponsStance`; true when the kind has stance spells.
    async fn apply_stance_kind(&mut self, id: u16, ids: [u16; 3], aa: bool) -> bool {
        if ids == [0; 3] {
            return false;
        }
        let (two, shield, dual) = self.stance_equipment(id);
        let equipped = [two, shield, dual];
        // the buff of a setup that is gone comes off (only the first one, as the C++ else-if chain)
        for k in 0..3 {
            if !equipped[k] && self.is_buff_spell(ids[k]) && self.has_buff_of(id, ids[k]) {
                self.buff_fade_by_spell_id(id, u32::from(ids[k]));
                break;
            }
        }
        // the buff of the setup in use goes on, unless it is on already
        for k in 0..3 {
            if equipped[k] && self.is_buff_spell(ids[k]) {
                if !self.has_buff_of(id, ids[k]) {
                    Box::pin(self.spell_on_target(id, id, ids[k])).await;
                }
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    if aa {
                        c.combat.weapon_stance.aa_buff = ids[k];
                    } else {
                        c.combat.weapon_stance.spell_buff = ids[k];
                    }
                }
                break;
            }
        }
        true
    }

    /// `Client::ApplyWeaponsStance`
    pub(crate) async fn apply_weapons_stance(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let st = c.combat.weapon_stance.clone();
        if !st.spell_enabled && !st.aa_enabled {
            return;
        }
        let mut enabled = false;
        if st.spell_enabled {
            let fx = self.buff_effects(id, SE_WEAPON_STANCE);
            let ids = self.stance_spells(fx.into_iter().map(|(v, l, _)| (v, l)));
            enabled |= Box::pin(self.apply_stance_kind(id, ids, false)).await;
        }
        if st.aa_enabled {
            let fx = self.aa_effects(id, SE_WEAPON_STANCE);
            let ids = self.stance_spells(fx.into_iter());
            enabled |= Box::pin(self.apply_stance_kind(id, ids, true)).await;
        }
        // no bonus left: the checks stop until a new one lands
        if !enabled && let Some(c) = self.entity.clients.get_mut(&id) {
            c.combat.weapon_stance.spell_enabled = false;
            c.combat.weapon_stance.aa_enabled = false;
        }
    }

    /// A buff with the effect landed (`SpellEffect` case) or the AA hotkey enabled it.
    pub(crate) async fn weapon_stance_effect(&mut self, id: u16, from_aa: bool) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if from_aa {
            c.combat.weapon_stance.aa_enabled = true;
        } else {
            c.combat.weapon_stance.spell_enabled = true;
        }
        Box::pin(self.apply_weapons_stance(id)).await;
    }

    /// `BuffFadeBySlot` of a buff with the effect: the buff it cast fades with it.
    pub(crate) fn weapon_stance_buff_faded(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let spell = std::mem::take(&mut c.combat.weapon_stance.spell_buff);
        c.combat.weapon_stance.spell_enabled = false;
        if spell != 0 {
            self.buff_fade_by_spell_id(id, u32::from(spell));
        }
    }

    /// The AA hotkey turned the ability off: its buff goes.
    pub(crate) fn weapon_stance_aa_off(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let spell = std::mem::take(&mut c.combat.weapon_stance.aa_buff);
        c.combat.weapon_stance.aa_enabled = false;
        if spell != 0 {
            self.buff_fade_by_spell_id(id, u32::from(spell));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::buffs::Buff;
    use crate::item_instance::{ItemInstance, Serials, test_item};
    use crate::spell_effects::tests::{spell, zone_fixture};
    use eq_db_repos::tables::character_buffs::CharacterBuffs;

    /// A buff with SE 476 (base: the stance spell, limit 0: two hander) casts the stance buff while a two
    /// hander is wielded, takes it off when the weapon goes, and the stance buff fades with its parent.
    /// The dual wield stance is `CanThisClassDualWield` (Mob::CalcItemBonuses): two weapons count only with the
    /// dual wield skill.
    #[test]
    fn the_dual_wield_stance_needs_the_class_to_dual_wield() {
        let (mut s, c, _) = zone_fixture();
        let mut serials = Serials::default();
        let mut wield = |s: &mut crate::Server, skill: u32, weapons: bool| {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.class_ = 1;
            cl.pp.skills[22] = skill; // Dual Wield
            for slot in [13, 14] {
                cl.items.inv.pop_item(slot);
                if weapons {
                    let w = ItemInstance::new(
                        test_item(10 + slot as u32, |d| {
                            d.ItemType = 0;
                            d.Damage = 5;
                            d.Delay = 30;
                        }),
                        0,
                        &mut serials,
                    );
                    cl.items.inv.put_item(slot, w);
                }
            }
            s.stance_equipment(c).2
        };
        assert!(!wield(&mut s, 0, true), "two weapons without the skill");
        // (HasSkill: the class needs a cap for it at `Character:MaxLevel` too)
        let max = s.rules.i("Character:MaxLevel").clamp(0, 255) as u8;
        assert!(
            !wield(&mut s, 50, true),
            "two weapons, no cap for the class"
        );
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((1, max, 22), 200);
        assert!(wield(&mut s, 50, true), "two weapons with the skill");
    }

    #[tokio::test]
    async fn the_stance_buff_follows_the_weapon_and_its_parent() {
        let (mut s, c, _) = zone_fixture();
        let stance = spell(800, 4, 10, 100, false);
        s.spells.insert_for_test(stance);
        let mut parent = spell(801, 476, 800, 100, false);
        parent.limit_value[0] = 0;
        s.spells.insert_for_test(parent.clone());
        let mut serials = Serials::default();
        let two_hander = ItemInstance::new(test_item(1, |d| d.ItemType = 1), 0, &mut serials);
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .items
            .inv
            .put_item(13, two_hander);
        // the parent buff lands
        let row = CharacterBuffs {
            spell_id: 801,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        s.add_spell_buff(c, &parent, Buff { row, caster: c })
            .unwrap();
        s.weapon_stance_effect(c, false).await;
        assert!(s.has_buff_of(c, 800), "the two hander gets its stance buff");
        // the weapon leaves: the buff comes off
        s.entity.clients.get_mut(&c).unwrap().items.inv.pop_item(13);
        s.apply_weapons_stance(c).await;
        assert!(!s.has_buff_of(c, 800));
        // wielded again, then the parent fades: both are gone
        let two_hander = ItemInstance::new(test_item(1, |d| d.ItemType = 1), 0, &mut serials);
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .items
            .inv
            .put_item(13, two_hander);
        s.apply_weapons_stance(c).await;
        assert!(s.has_buff_of(c, 800));
        let slot = s.entity.clients[&c]
            .buffs
            .slots
            .iter()
            .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 801))
            .unwrap();
        s.fade_spell_buff(c, slot);
        assert!(!s.has_buff_of(c, 800));
        assert!(!s.entity.clients[&c].combat.weapon_stance.spell_enabled);
    }
}
