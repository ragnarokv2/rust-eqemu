//! The bot's mez: `Bot::BotCastMez` (botspellsai.cpp:275), `GetFirstIncomingMobToMez` (1462), `IsValidMezTarget`
//! (bot.cpp:10324), `IsMobEngagedByAnyone` (bot.cpp:10278) and `Mob::HasBotAttackFlag` (mob.cpp:8560).

use super::types as t;
use crate::Server;

/// `SpecialAbility::MesmerizeImmunity`
const MESMERIZE_IMMUNITY: usize = 13;
const SE_CURRENT_HP: i32 = 0;

impl Server {
    /// `Mob::HasBotAttackFlag(tar)` for a bot: the target's flags hold the bot owner's character (they run out after
    /// `bot_attack_flag_timer`, 10 s).
    pub fn bot_has_attack_flag(&mut self, bot: u16, tar: u16) -> bool {
        let Some(owner_character) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map(|b| b.owner_character_id)
        else {
            return false;
        };
        let now = crate::timer::current_time();
        let flags = &mut self.bot_commands.attack_flags;
        if let Some((_, started)) = flags.get(&tar)
            && now.wrapping_sub(*started) >= 10_000
        {
            flags.remove(&tar);
        }
        flags
            .get(&tar)
            .is_some_and(|(l, _)| l.contains(&owner_character))
    }

    /// `Bot::IsMobEngagedByAnyone(tar)` (bot.cpp:10278): a member of the raid or group has `tar` targeted and is
    /// fighting it, casting something that breaks a mez, or auto attacking.
    pub fn bot_is_mob_engaged_by_anyone(&self, bot: u16, tar: u16) -> bool {
        for m in self.bot_spell_target_list(bot, true) {
            if self.entity.mob_ref(m).is_none() {
                continue;
            }
            let target = self
                .entity
                .npcs
                .get(&m)
                .map(|n| n.combat.target)
                .or_else(|| self.entity.clients.get(&m).map(|c| c.combat.target));
            if target.flatten() != Some(tar) {
                continue;
            }
            let casting = self
                .entity
                .mob_ref(m)
                .and_then(|x| x.casting.active.as_ref())
                .map(|c| c.spell.clone());
            if let Some(n) = self.entity.npcs.get(&m)
                && let Some(b) = n.bot.as_deref()
            {
                let non_spell_fighter = matches!(n.mob.class_, 1 | 7 | 9 | 16);
                let melee_or_casting = n.is_engaged()
                    && (!non_spell_fighter
                        || (n.mob.level >= b.base_settings.stop_melee_level && casting.is_none()));
                if melee_or_casting {
                    return true;
                }
            }
            if casting
                .as_ref()
                .is_some_and(|s| !s.is_beneficial() && super::prioritized::is_any_damage_spell(s))
            {
                return true;
            }
            if self
                .entity
                .clients
                .get(&m)
                .is_some_and(|c| c.combat.auto_attack || c.combat.auto_fire)
            {
                return true;
            }
        }
        false
    }

    /// `Bot::IsValidMezTarget(owner, npc, spell_id)` (bot.cpp:10324)
    pub fn bot_is_valid_mez_target(
        &mut self,
        bot: u16,
        owner: u16,
        npc: u16,
        spell_id: u16,
    ) -> bool {
        if self.has_ability(npc, MESMERIZE_IMMUNITY) {
            return false;
        }
        let Some(n) = self.entity.npcs.get(&npc) else {
            return false;
        };
        if !n.combat.hate.contains(owner) || n.mob.buffs.mezzed {
            return false;
        }
        if self.bot_has_attack_flag(bot, npc) {
            return false;
        }
        if self.pet_owner_of(npc).is_some_and(|o| {
            self.entity.clients.contains_key(&o)
                || self.entity.npcs.get(&o).is_some_and(|x| x.bot.is_some())
        }) {
            return false;
        }
        let body = self.entity.mob_ref(npc).map_or(0, |m| m.bodytype);
        let Some(spell) = self.spells.get(spell_id) else {
            return false;
        };
        if !super::casting::valid_target_type(spell.formula.target_type, body) {
            return false;
        }
        let target = self.entity.npcs.get(&bot).and_then(|x| x.combat.target);
        if !target.is_some_and(|t| self.is_attack_allowed(bot, t)) {
            return false;
        }
        if !self.do_los_checks(bot, npc) || self.bot_is_mob_engaged_by_anyone(bot, npc) {
            return false;
        }
        // a damage over time already on it breaks the mez
        let dot = self.entity.mob_ref(npc).is_some_and(|m| {
            m.buffs.slots.iter().flatten().any(|b| {
                self.spells.get(b.row.spell_id).is_some_and(|s| {
                    !s.is_beneficial() && s.formula.effect_id.contains(&SE_CURRENT_HP)
                })
            })
        });
        !dot
    }

    /// `Bot::GetFirstIncomingMobToMez(caster, spell_id, spell_type, AE)` (botspellsai.cpp:1462)
    pub fn bot_first_incoming_mob_to_mez(
        &mut self,
        bot: u16,
        spell_id: u16,
        spell_type: u16,
        ae: bool,
    ) -> Option<u16> {
        let owner = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner)?;
        let spell = self.spells.get(spell_id).cloned()?;
        let mob = self.spell_mob_for(bot, &spell)?;
        let spell_range = self.rules.f().act_spell_range(&mob, spell.range);
        let spell_ae_range = self.caster_aoe_range(bot, &spell);
        let pbae = self.with_spell_ctx(|c| crate::bot::spells::spdat::is_pbae(&spell, c));
        let me = self.combat_body(bot)?;
        let scan = self.rules.i("Range:MobCloseScanDistance") as f32;
        let dist =
            |a: crate::combat::Body, b: crate::combat::Body| crate::spells::distance(a, b).sqrt();
        let required = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.spell_ai.type_setting(spell_type))
            .map_or(0, |s| s.ae_or_group_target_count);
        let close: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(id, n)| **id != bot && n.bot.is_none() && !n.p_depop)
            .map(|(id, _)| *id)
            .collect();
        let in_scan = |s: &Self, id: u16| s.combat_body(id).filter(|b| dist(me, *b) <= scan);
        for &npc in &close {
            let Some(nb) = in_scan(self, npc) else {
                continue;
            };
            if !self.bot_is_valid_mez_target(bot, owner, npc, spell_id) {
                continue;
            }
            let range = if pbae { spell_ae_range } else { spell_range };
            if range < dist(me, nb) {
                continue;
            }
            if ae {
                let mut count = 0u16;
                for &m in &close {
                    let Some(mb) = in_scan(self, m) else {
                        continue;
                    };
                    if !self.bot_is_valid_mez_target(bot, owner, m, spell_id) {
                        continue;
                    }
                    if spell_ae_range < dist(nb, mb) {
                        continue;
                    }
                    if self.bot_cast_checks(bot, spell_id, Some(m), spell_type, true, true) {
                        count += 1;
                    }
                    if count >= required {
                        break;
                    }
                }
                if count < required {
                    continue;
                }
                return Some(npc);
            }
            if spell_range < dist(me, nb)
                || !self.bot_cast_checks(bot, spell_id, Some(npc), spell_type, true, false)
            {
                continue;
            }
            return Some(npc);
        }
        None
    }

    /// `Bot::BotCastMez(tar, class, spell, spell_type)` (botspellsai.cpp:275)
    pub(crate) fn bot_cast_mez(&mut self, bot: u16, tar: u16, spell_type: u16) -> bool {
        let ae = t::is_ae(spell_type);
        let list =
            self.bot_prioritized_spells_by_type(bot, spell_type, Some(tar), ae, u16::MAX, u16::MAX);
        let mut tar = tar;
        for s in list {
            let Some(spell) = self.spells.get(s.spell_id).cloned() else {
                continue;
            };
            let (commanded, has_los) = self
                .entity
                .npcs
                .get(&bot)
                .and_then(|n| n.bot.as_deref())
                .map_or((false, false), |b| {
                    (b.spell_ai.commanded_spell, b.spell_ai.has_los)
                });
            if self.bot_requires_los_to_cast(spell_type, &spell) && !has_los {
                continue;
            }
            if !commanded {
                let Some(add) = self.bot_first_incoming_mob_to_mez(bot, s.spell_id, spell_type, ae)
                else {
                    continue;
                };
                tar = add;
            }
            if self
                .bot_ai_do_spell_cast(bot, s.spell_index as usize, tar, i32::from(s.mana_cost))
                .is_some()
            {
                let casted = if t::uses_target_settings(spell_type) {
                    if !commanded {
                        self.bot_set_spell_recast_timer(bot, spell_type, tar, true);
                    }
                    u16::MAX
                } else {
                    spell_type
                };
                self.bot_set_casted_spell_type(bot, casted);
                self.bot_say_casting(bot, s.spell_id, spell_type, tar);
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::casting::tests::world;
    use crate::bot::spells::list::{BotSpell, BotSpellLists, assign_spells_to_types};
    use crate::bot::spells::settings::category as c;
    use crate::spell_effects::tests::spell;

    /// bot.cpp:10324 and botspellsai.cpp:275: a bot mezzes an NPC that is on its owner's hate list and that nobody
    /// engages; an NPC the owner's attack flag marks, or one already mezzed, is no target.
    #[tokio::test]
    async fn a_bot_mezzes_the_incoming_mob() {
        let (mut s, bot, npc, owner) = world().await;
        s.zone.as_mut().unwrap().can_combat = true;
        crate::timer::set_for_test(11_000);
        s.entity.mob_mut(bot).unwrap().mana = 100;
        assert!(s.rules.set("Bots:PercentChanceToCastMez", "100"));
        let mut mez = spell(990, 31, 0, 0, true);
        mez.formula.max_value[0] = 100;
        mez.range = 1000.0;
        mez.formula.mana = 10;
        mez.formula.target_type = 5;
        s.spells.insert_for_test(mez);
        let lists = BotSpellLists {
            spells: vec![BotSpell {
                spellid: 990,
                r#type: u32::from(t::MEZ),
                manacost: -1,
                priority: 1,
                recast_delay: -1,
                minlevel: 1,
                maxlevel: 255,
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let b = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap();
            b.spell_ai.by_type = assign_spells_to_types(&lists.spells);
            b.spell_ai.lists = Some(lists);
            b.spell_ai.has_los = true;
            for (cat, v) in [
                (c::SPELL_HOLD, 0),
                (c::SPELL_MIN_THRESHOLD, 0),
                (c::SPELL_MAX_THRESHOLD, 100),
                (c::SPELL_TYPE_MIN_HP_PCT, 0),
                (c::SPELL_TYPE_MAX_HP_PCT, 100),
                (c::SPELL_TYPE_MIN_MANA_PCT, 0),
                (c::SPELL_TYPE_MAX_MANA_PCT, 100),
                (c::SPELL_TYPE_AGGRO_CHECK, 0),
            ] {
                b.spell_ai.set_type_setting(cat, t::MEZ, v);
            }
        }
        s.entity.npcs.get_mut(&bot).unwrap().combat.target = Some(npc);
        // not on the owner's hate list: no target
        assert!(!s.bot_is_valid_mez_target(bot, owner, npc, 990));
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(owner, 100, 0);
        assert!(s.bot_is_valid_mez_target(bot, owner, npc, 990));
        assert_eq!(
            s.bot_first_incoming_mob_to_mez(bot, 990, t::MEZ, false),
            Some(npc)
        );
        // an order to attack it takes it out
        let cid = s.entity.npcs[&bot]
            .bot
            .as_deref()
            .unwrap()
            .owner_character_id;
        s.bot_commands
            .attack_flags
            .insert(npc, (vec![cid], crate::timer::current_time()));
        assert!(!s.bot_is_valid_mez_target(bot, owner, npc, 990));
        s.bot_commands.attack_flags.clear();
        assert!(s.bot_ai_cast_spell(bot, npc, 100, t::MEZ, u16::MAX, u16::MAX));
        assert_eq!(
            s.entity.npcs[&bot]
                .mob
                .casting
                .active
                .as_ref()
                .map(|c| c.spell.id),
            Some(990)
        );
    }
}
