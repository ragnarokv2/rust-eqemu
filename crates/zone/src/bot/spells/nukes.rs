//! The nuke and stun pickers of the bot AI and `Bot::BotCastNuke` (botspellsai.cpp:435): `GetBestBotSpellForNukeByTargetType`
//! (1721), `...StunByTargetType` (1766), `GetBestBotWizardNukeSpellByTargetResists` (1814),
//! `GetBestBotSpellForNukeByBodyType` (2788).

use super::selectors::BotSpellPick;
use super::types as t;
use crate::Server;

/// `SpellTargetType`: TargetOptional 1, Animal 9, Undead 10, Summoned 11, Plant 16, Giant 17, Dragon 18, UndeadAE 24,
/// SummonedAE 25, Target 5
mod st {
    pub const TARGET_OPTIONAL: i32 = 1;
    pub const TARGET: i32 = 5;
    pub const ANIMAL: i32 = 9;
    pub const UNDEAD: i32 = 10;
    pub const SUMMONED: i32 = 11;
    pub const PLANT: i32 = 16;
    pub const GIANT: i32 = 17;
    pub const DRAGON: i32 = 18;
    pub const UNDEAD_AE: i32 = 24;
    pub const SUMMONED_AE: i32 = 25;
}
const SE_CURRENT_HP: i32 = 0;
const SE_STUN: i32 = 21;
/// `SpecialAbility::StunImmunity`
const STUN_IMMUNITY: usize = 15;
/// `Class::Paladin`, `Class::Wizard`
const PALADIN: u8 = 3;
const WIZARD: u8 = 12;

impl Server {
    fn bot_picks_commanded(&self, bot: u16) -> bool {
        self.entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .is_some_and(|b| b.spell_ai.commanded_spell)
    }

    /// The shared body of `GetBestBotSpellFor{Nuke,Stun}ByTargetType`: the first spell with the effect and target type
    /// (any `preds` true) that suits AE or single use and passes the checks.
    fn bot_best_by_target_type(
        &mut self,
        bot: u16,
        target_type: i32,
        spell_type: u16,
        ae: bool,
        tar: Option<u16>,
        effect: i32,
        preds: &[&str],
    ) -> BotSpellPick {
        let tar = tar.or_else(|| self.entity.npcs.get(&bot).and_then(|n| n.combat.target));
        let commanded = self.bot_picks_commanded(bot);
        for s in
            self.bot_spells_for_effect_and_target_type(bot, spell_type, effect, Some(target_type))
        {
            if !preds.iter().any(|p| self.bot_spell_is(p, s.spell_id)) {
                continue;
            }
            let Some(spell) = self.spells.get(s.spell_id).cloned() else {
                continue;
            };
            let (any_ae, group) = (
                self.with_spell_ctx(|c| crate::bot::spells::spdat::is_any_ae(&spell, c)),
                crate::quest_spell_preds::is_group(&spell),
            );
            if (!ae && any_ae && !group) || (ae && !any_ae) {
                continue;
            }
            let pbae = self.with_spell_ctx(|c| crate::bot::spells::spdat::is_pbae(&spell, c));
            if !pbae
                && !self.bot_cast_checks(
                    bot,
                    s.spell_id,
                    tar,
                    spell_type,
                    false,
                    t::is_ae(spell_type),
                )
            {
                continue;
            }
            if commanded || !ae || self.bot_has_valid_ae_target(bot, s.spell_id, spell_type, tar) {
                return s;
            }
        }
        BotSpellPick::default()
    }

    /// `Bot::GetBestBotSpellForNukeByTargetType`
    pub fn bot_best_nuke_by_target_type(
        &mut self,
        bot: u16,
        target_type: i32,
        spell_type: u16,
        ae: bool,
        tar: Option<u16>,
    ) -> BotSpellPick {
        self.bot_best_by_target_type(
            bot,
            target_type,
            spell_type,
            ae,
            tar,
            SE_CURRENT_HP,
            &["is_pure_nuke_spell", "is_damage_spell"],
        )
    }

    /// `Bot::GetBestBotSpellForStunByTargetType`
    pub fn bot_best_stun_by_target_type(
        &mut self,
        bot: u16,
        target_type: i32,
        spell_type: u16,
        ae: bool,
        tar: Option<u16>,
    ) -> BotSpellPick {
        self.bot_best_by_target_type(
            bot,
            target_type,
            spell_type,
            ae,
            tar,
            SE_STUN,
            &["is_stun_spell"],
        )
    }

    /// `Bot::GetBestBotSpellForNukeByBodyType`: a nuke made for the target's body type (undead, summoned, animal ...).
    pub fn bot_best_nuke_by_body_type(
        &mut self,
        bot: u16,
        body_type: u8,
        spell_type: u16,
        ae: bool,
        tar: Option<u16>,
    ) -> BotSpellPick {
        if body_type == 0 {
            return BotSpellPick::default();
        }
        let target_type = match body_type {
            3 | 8 | 12 => {
                if ae {
                    st::UNDEAD_AE
                } else {
                    st::UNDEAD
                }
            }
            24 | 27 | 28 => {
                if ae {
                    st::SUMMONED_AE
                } else {
                    st::SUMMONED
                }
            }
            21 => st::ANIMAL,
            25 => st::PLANT,
            4 => st::GIANT,
            26 => st::DRAGON,
            _ => return BotSpellPick::default(),
        };
        self.bot_best_nuke_by_target_type(bot, target_type, spell_type, ae, tar)
    }

    /// `Bot::GetBestBotWizardNukeSpellByTargetResists` (botspellsai.cpp:1814): the wizard picks the nuke of the
    /// element the target resists least, or a lure nuke when it resists all three.
    pub fn bot_best_wizard_nuke_by_target_resists(
        &mut self,
        bot: u16,
        target: u16,
        spell_type: u16,
    ) -> BotSpellPick {
        const LURE_RESIST_VALUE: i32 = -100;
        let (Some(me), Some(tm)) = (self.spell_mob(bot), self.spell_mob(target)) else {
            return BotSpellPick::default();
        };
        let diff = i32::from(tm.level) - i32::from(me.level);
        let mut level_mod = diff * diff / 2;
        if diff < 0 {
            level_mod = -level_mod;
        }
        let max_resist = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.spell_ai.type_setting(spell_type))
            .map_or(0, |s| i32::from(s.resist_limit));
        let lure = tm.mr + level_mod > max_resist
            && tm.cr + level_mod > max_resist
            && tm.fr + level_mod > max_resist;
        let list = self.bot_spells_for_effect_and_target_type(
            bot,
            spell_type,
            SE_CURRENT_HP,
            Some(st::TARGET),
        );
        let mut first_magic = BotSpellPick::default();
        let mut selected = None;
        for s in &list {
            if !self.bot_is_valid_spell_range(bot, s.spell_id, target) {
                continue;
            }
            let Some(spell) = self.spells.get(s.spell_id).cloned() else {
                continue;
            };
            let (resist, difficulty) = (
                spell.formula.resist_type,
                i32::from(spell.formula.resist_difficulty),
            );
            let mut pick = false;
            if lure && difficulty < LURE_RESIST_VALUE {
                pick = self.bot_cast_checks(bot, s.spell_id, Some(target), spell_type, true, false);
            } else if !lure && self.bot_spell_is("is_pure_nuke_spell", s.spell_id) {
                // RESIST_MAGIC 1, FIRE 2, COLD 3
                let weakest = |a: i32, b: i32, c: i32| a < b || a < c;
                if weakest(tm.mr, tm.cr, tm.fr) && resist == 1 && difficulty > LURE_RESIST_VALUE {
                    pick = self.bot_cast_checks(
                        bot,
                        s.spell_id,
                        Some(target),
                        spell_type,
                        true,
                        false,
                    );
                } else if weakest(tm.cr, tm.mr, tm.fr)
                    && resist == 3
                    && difficulty > LURE_RESIST_VALUE
                {
                    pick = self.bot_cast_checks(
                        bot,
                        s.spell_id,
                        Some(target),
                        spell_type,
                        true,
                        false,
                    );
                } else if weakest(tm.fr, tm.cr, tm.mr)
                    && resist == 2
                    && difficulty > LURE_RESIST_VALUE
                {
                    pick = self.bot_cast_checks(
                        bot,
                        s.spell_id,
                        Some(target),
                        spell_type,
                        true,
                        false,
                    );
                } else if resist == 1
                    && difficulty > LURE_RESIST_VALUE
                    && self.bot_cast_checks(bot, s.spell_id, Some(target), spell_type, true, false)
                {
                    first_magic = *s;
                }
            }
            if pick {
                selected = Some(*s);
                break;
            }
        }
        if selected.is_none() {
            for s in &list {
                if self.bot_check_spell_recast_timer(bot, s.spell_id)
                    && self.bot_cast_checks(bot, s.spell_id, Some(target), spell_type, true, false)
                {
                    selected = Some(*s);
                    break;
                }
            }
        }
        selected.unwrap_or(first_magic)
    }

    /// `Bot::BotCastNuke` (botspellsai.cpp:435): stuns by their own chance, nukes by body type, the wizard's resist
    /// aware pick, else the prioritized list.
    pub(crate) fn bot_cast_nuke(&mut self, bot: u16, tar: u16, class: u8, spell_type: u16) -> bool {
        let commanded = self.bot_picks_commanded(bot);
        let ae = t::is_ae(spell_type);
        let mut pick = BotSpellPick::default();
        if matches!(spell_type, t::STUN | t::AE_STUN) {
            let casting = self
                .entity
                .mob_ref(tar)
                .is_some_and(|m| m.casting.is_casting());
            let mut chance = if casting {
                self.rules.i("Bots:StunCastChanceIfCasting")
            } else {
                self.rules.i("Bots:StunCastChanceNormal")
            };
            if class == PALADIN {
                chance = self.rules.i("Bots:StunCastChancePaladins");
            }
            let stunned = self
                .entity
                .npcs
                .get(&tar)
                .is_some_and(|n| n.combat.stun.is_active())
                || self
                    .entity
                    .clients
                    .get(&tar)
                    .is_some_and(|c| c.combat.stun.is_active());
            let roll = self
                .zone
                .as_mut()
                .map_or(100, |z| z.spawns.random.int(1, 100));
            if !self.has_ability(tar, STUN_IMMUNITY) && (commanded || (!stunned && roll <= chance))
            {
                pick = self.bot_best_stun_by_target_type(
                    bot,
                    st::TARGET_OPTIONAL,
                    spell_type,
                    ae,
                    Some(tar),
                );
            }
            if pick.spell_id == 0 {
                return false;
            }
        }
        if pick.spell_id == 0 {
            let body = self.entity.mob_ref(tar).map_or(0, |m| m.bodytype);
            pick = self.bot_best_nuke_by_body_type(bot, body, spell_type, ae, Some(tar));
        }
        if spell_type == t::NUKE && class == WIZARD && pick.spell_id == 0 {
            pick = self.bot_best_wizard_nuke_by_target_resists(bot, tar, spell_type);
        }
        if pick.spell_id == 0 {
            let list = self.bot_prioritized_spells_by_type(
                bot,
                spell_type,
                Some(tar),
                ae,
                u16::MAX,
                u16::MAX,
            );
            for s in list {
                if self.spells.get(s.spell_id).is_none() {
                    continue;
                }
                if self
                    .bot_ai_do_spell_cast(bot, s.spell_index as usize, tar, i32::from(s.mana_cost))
                    .is_some()
                {
                    self.bot_set_casted_spell_type(bot, spell_type);
                    return true;
                }
            }
            return false;
        }
        if self
            .bot_ai_do_spell_cast(
                bot,
                pick.spell_index as usize,
                tar,
                i32::from(pick.mana_cost),
            )
            .is_some()
        {
            self.bot_set_casted_spell_type(bot, spell_type);
            return true;
        }
        false
    }

    /// `SetCastedSpellType(spell_type)`
    pub(crate) fn bot_set_casted_spell_type(&mut self, bot: u16, spell_type: u16) {
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spell_ai.casted_spell_type = spell_type;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::casting::tests::world;
    use crate::bot::spells::list::{BotSpell, BotSpellLists, assign_spells_to_types};
    use crate::bot::spells::settings::category as c;
    use crate::spell_effects::tests::spell;

    /// botspellsai.cpp:435-512: a bot nukes with the first nuke of its list at its target; a nuke for undead is
    /// picked for an undead target.
    #[tokio::test]
    async fn a_bot_nukes_and_picks_the_body_type_nuke() {
        let (mut s, bot, npc, _) = world().await;
        s.zone.as_mut().unwrap().can_combat = true;
        crate::timer::set_for_test(11_000);
        s.entity.mob_mut(bot).unwrap().mana = 100;
        assert!(s.rules.set("Bots:PercentChanceToCastNuke", "100"));
        let mut nuke = spell(980, 0, -100, 0, true);
        nuke.range = 1000.0;
        nuke.formula.mana = 10;
        nuke.formula.target_type = 5;
        s.spells.insert_for_test(nuke);
        let mut undead = spell(981, 0, -100, 0, true);
        undead.range = 1000.0;
        undead.formula.mana = 10;
        undead.formula.target_type = st::UNDEAD;
        s.spells.insert_for_test(undead);
        let mk = |id, prio| BotSpell {
            spellid: id,
            r#type: u32::from(t::NUKE),
            manacost: -1,
            priority: prio,
            recast_delay: -1,
            minlevel: 1,
            maxlevel: 255,
            ..Default::default()
        };
        let lists = BotSpellLists {
            spells: vec![mk(980, 1), mk(981, 2)],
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
                b.spell_ai.set_type_setting(cat, t::NUKE, v);
            }
        }
        // an undead target gets the undead nuke
        s.entity.mob_mut(npc).unwrap().bodytype = 3;
        let pick = s.bot_best_nuke_by_body_type(bot, 3, t::NUKE, false, Some(npc));
        assert_eq!(pick.spell_id, 981);
        // a plain target gets the first nuke of the list
        s.entity.mob_mut(npc).unwrap().bodytype = 1;
        assert!(s.bot_ai_cast_spell(bot, npc, 100, t::NUKE, u16::MAX, u16::MAX));
        assert_eq!(
            s.entity.npcs[&bot]
                .mob
                .casting
                .active
                .as_ref()
                .map(|c| c.spell.id),
            Some(980)
        );
    }
}
