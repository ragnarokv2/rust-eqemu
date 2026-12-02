//! The latent spell effects of worn items (`Mob::AddItemBonuses`: `ApplySpellsBonuses(item->Worn.Effect,
//! item->Worn.Level, itembonuses, 0, item->Worn.Type)` for an item whose worn effect is of the worn
//! type): the effects of the spell count as item bonuses, worked out with the item's worn level as
//! the caster level.
//!
//! [`ItemBonuses`](crate::bonuses::ItemBonuses) only collects the spells (it has no spell table);
//! `Client::calc_bonuses` resolves them here against the table the combat data holds, and the
//! readers take the result from `Vitals::worn`: the stat bonuses go into the item bonuses of the
//! formulas' mob, the melee and hate bonuses into `Server::melee_bonus`, and the regeneration and
//! see invisible where the buffs' are read.

use eq_formulas::Mob;
use eq_formulas::rng::EqRandom;
use eq_formulas::spells::EffectArgs;

use crate::bonuses::ItemBonuses;
use crate::melee_bonuses::MeleeBonuses;
use crate::rules::Rules;
use crate::spell_bonuses::BuffEffect;
use crate::spell_data::Spells;

/// `EQ::item::ItemEffectWorn`
pub(crate) const ITEM_EFFECT_WORN: u8 = 2;
const SE_CURRENT_HP: i32 = 0;
const SE_CURRENT_MANA: i32 = 15;
const SE_CURRENT_ENDURANCE: i32 = 189;
const SE_MANA_REGEN_V2: i32 = 417;

/// What the worn items' latent spells give a client.
#[derive(Clone, Debug, Default)]
pub(crate) struct WornEffects {
    /// the effects `spell_bonuses::apply` has a case for, with their values
    pub effects: Vec<BuffEffect>,
    /// the melee and hate bonuses (melee_bonuses.rs)
    pub melee: MeleeBonuses,
    /// `itembonuses.SeeInvis`
    pub see_invis: u8,
    /// `itembonuses.HPRegen`, `ManaRegen` and `EnduranceRegen` from the effects (the items' own
    /// regeneration is in `ItemBonuses`)
    pub hp_regen: i32,
    pub mana_regen: i32,
    pub end_regen: i32,
    /// reflect, divine save, unfailing divinity and spell on death (spell_saves.rs)
    pub saves: Vec<crate::spell_saves::SaveEffect>,
}

/// A formula that draws gets the low end: a worn bonus does not change from one look to the next.
struct LowEnd;

impl EqRandom for LowEnd {
    fn int_range(&mut self, low: i32, _high: i32) -> i32 {
        low
    }
    fn real_range(&mut self, low: f64, _high: f64) -> f64 {
        low
    }
}

impl WornEffects {
    /// The effects of the spells `item` collected, for a wearer of `level` and `class`.
    pub(crate) fn calc(
        item: &ItemBonuses,
        level: u8,
        class: u8,
        spells: &Spells,
        rules: &Rules,
    ) -> WornEffects {
        let mut w = WornEffects::default();
        if item.worn().is_empty() {
            return w;
        }
        let mob = Mob {
            level,
            class,
            is_client: true,
            ..Mob::default()
        };
        for &(spell, worn_level) in item.worn() {
            let Some(entry) = spells.get(spell) else {
                continue;
            };
            for (i, &effect) in entry.formula.effect_id.iter().enumerate() {
                let melee = crate::melee_bonuses::is_melee_bonus_effect(effect);
                let save = crate::spell_saves::is_save_effect(effect);
                if !melee
                    && !save
                    && !crate::spell_bonuses::is_bonus_effect(effect)
                    && !matches!(
                        effect,
                        SE_CURRENT_HP
                            | SE_CURRENT_MANA
                            | SE_CURRENT_ENDURANCE
                            | SE_MANA_REGEN_V2
                            | crate::invisibility::SE_SEE_INVIS
                    )
                {
                    continue;
                }
                let value = rules.f().calc_spell_effect_value(
                    &mob,
                    &rules.formula,
                    entry.id,
                    &entry.formula,
                    i as i32,
                    EffectArgs {
                        caster_level: i32::from(worn_level),
                        instrument_mod: 10,
                        caster: None,
                        buff_caster: None,
                        ticsremaining: 0,
                    },
                    &mut LowEnd,
                );
                let value = value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                let e = BuffEffect {
                    id: effect,
                    value,
                    base: entry.formula.base_value[i],
                    limit: entry.limit_value[i],
                };
                match effect {
                    // "regens": only what heals
                    SE_CURRENT_HP => {
                        if value > 0 {
                            w.hp_regen = w.hp_regen.saturating_add(value);
                        }
                    }
                    SE_CURRENT_ENDURANCE => w.end_regen = w.end_regen.saturating_add(value),
                    SE_CURRENT_MANA | SE_MANA_REGEN_V2 => {
                        w.mana_regen = w.mana_regen.saturating_add(value);
                    }
                    crate::invisibility::SE_SEE_INVIS => {
                        let level =
                            value.clamp(0, crate::invisibility::MAX_INVISIBILITY_LEVEL as i32);
                        w.see_invis = w.see_invis.max(level as u8);
                    }
                    _ if melee => crate::melee_bonuses::apply(&mut w.melee, e),
                    _ if save => w.saves.push(crate::spell_saves::SaveEffect {
                        id: effect,
                        slot: None,
                        value,
                        limit: e.limit,
                        max: entry.formula.max_value[i],
                    }),
                    _ => w.effects.push(e),
                }
            }
        }
        w
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_formulas::mob::ALL_SKILLS;

    use super::*;
    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_instance::{ItemInstance, Serials};
    use crate::spell_data::SpellData;

    /// a made-up latent spell: (effect, base value, limit value) triples, formula 100
    fn spell(id: u16, effects: &[(i32, i32, i32)]) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.formula.effect_id = [254; 12];
        for (i, &(effect, value, limit)) in effects.iter().enumerate() {
            s.formula.effect_id[i] = effect;
            s.formula.formula[i] = 100;
            s.formula.base_value[i] = value;
            s.limit_value[i] = limit;
        }
        s
    }

    /// a server with a level 50 druid; the spells are known to the combat data as well
    fn fixture(spells: Vec<SpellData>) -> (Server, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        for sp in spells {
            s.spells.insert_for_test(sp);
        }
        s.combat_data.spells = s.spells.clone();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 6;
        c.level = 50;
        c.pp.race = 1;
        c.pp.STR = 75;
        c.name = b"Aaa".to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        (s, id)
    }

    /// puts an item with the worn effect `spell` (of `kind`) into `slot` and recalculates
    fn wear(s: &mut Server, client: u16, slot: i16, spell: i32, kind: u8, aug_spell: i32) {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9000 + slot as u32;
        d.Slots = 0x7f_ffff;
        d.Classes = 0xffff;
        d.Races = 0xffff;
        d.Worn.Effect = spell;
        d.Worn.Type = kind;
        d.Worn.Level = 10;
        let mut inst = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
        if aug_spell != 0 {
            let mut a: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            a.ID = 9500 + slot as u32;
            a.AugType = 1;
            a.Classes = 0xffff;
            a.Races = 0xffff;
            a.Worn.Effect = aug_spell;
            a.Worn.Type = ITEM_EFFECT_WORN;
            inst.put_augment(
                0,
                ItemInstance::new(Arc::new(a), 0, &mut Serials::default()),
            );
        }
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.items.inv.put_item(slot, inst);
        c.calc_bonuses(&s.combat_data, &s.rules);
    }

    #[test]
    fn a_worn_effect_counts_as_an_item_bonus() {
        // 300: haste 140%, +25 STR, +30 magic resist, a 20% dodge bonus, formula 102 AC (base + level)
        let mut latent = spell(300, &[(11, 140, 0), (4, 25, 0), (50, 30, 0), (174, 20, 0)]);
        latent.formula.effect_id[4] = 1;
        latent.formula.formula[4] = 102;
        latent.formula.base_value[4] = 5;
        let (mut s, me) = fixture(vec![latent]);
        let before = crate::combat::client_mob(&s.entity.clients[&me], &s.combat_data, &s.rules);
        wear(&mut s, me, 2, 300, ITEM_EFFECT_WORN, 0);
        let c = &s.entity.clients[&me];
        assert_eq!(c.vitals.item.worn(), &[(300, 10)]);
        let m = crate::combat::client_mob(c, &s.combat_data, &s.rules);
        assert_eq!(m.itembonuses.haste, 40);
        assert_eq!(m.itembonuses.str, 25);
        assert_eq!(m.itembonuses.mr, 30);
        assert_eq!(m.itembonuses.dodge_chance, 20);
        // the item's worn level is the caster level of the formula
        assert_eq!(m.itembonuses.ac, 15);
        // and the stats the formulas work out follow
        assert_eq!(m.str, before.str + 25);
        assert_eq!(m.mr, before.mr + 30);
        // taken off again, nothing is left
        let c = s.entity.clients.get_mut(&me).unwrap();
        c.items.inv.pop_item(2);
        c.calc_bonuses(&s.combat_data, &s.rules);
        let m = crate::combat::client_mob(&s.entity.clients[&me], &s.combat_data, &s.rules);
        assert_eq!((m.itembonuses.haste, m.itembonuses.str), (0, 0));
        assert!(s.entity.clients[&me].vitals.worn.effects.is_empty());
    }

    #[test]
    fn only_the_worn_type_counts_and_an_augment_adds_its_own() {
        let (mut s, me) = fixture(vec![spell(300, &[(4, 25, 0)]), spell(301, &[(4, 10, 0)])]);
        // a click effect in the worn column, an unknown spell: nothing
        wear(&mut s, me, 2, 300, 1, 0);
        wear(&mut s, me, 3, 999, ITEM_EFFECT_WORN, 0);
        let m = crate::combat::client_mob(&s.entity.clients[&me], &s.combat_data, &s.rules);
        assert_eq!(m.itembonuses.str, 0);
        // the item's effect and its augment's
        wear(&mut s, me, 4, 300, ITEM_EFFECT_WORN, 301);
        let m = crate::combat::client_mob(&s.entity.clients[&me], &s.combat_data, &s.rules);
        assert_eq!(m.itembonuses.str, 35);
    }

    #[test]
    fn regeneration_see_invisible_and_the_melee_bonuses_of_worn_items() {
        // 300: 15 HP a tick, 3 mana a tick, see invisible, +20% damage with every skill, 30% stun resist
        let (mut s, me) = fixture(vec![
            spell(
                300,
                &[
                    (0, 15, 0),
                    (15, 3, 0),
                    (13, 1, 0),
                    (185, 20, -1),
                    (195, 30, 0),
                ],
            ),
            // a damage over time in the worn column heals nothing and hurts nothing
            spell(301, &[(0, -40, 0)]),
        ]);
        let regen = |s: &Server| {
            let c = &s.entity.clients[&me];
            (
                c.calc_hp_regen(&s.combat_data, &s.rules, false),
                c.calc_mana_regen(&s.rules, false),
            )
        };
        let (hp, mana) = regen(&s);
        wear(&mut s, me, 2, 300, ITEM_EFFECT_WORN, 0);
        wear(&mut s, me, 3, 301, ITEM_EFFECT_WORN, 0);
        let c = &s.entity.clients[&me];
        assert_eq!((c.vitals.worn.hp_regen, c.vitals.worn.mana_regen), (15, 3));
        assert_eq!(regen(&s), (hp + 15, mana + 3));
        assert_eq!(crate::invisibility::Sight::from(c).see_invis, 1);
        assert_eq!(c.vitals.worn.melee.damage_modifier[0].get(ALL_SKILLS), 20);
        assert_eq!(s.hit_mods(me, me, 0).damage, 20);
        assert_eq!(s.melee_bonus(me, |b| b.stun_resist), 30);
    }
}
