//! The spell pickers of the bot AI: `GetBotSpellsForSpellEffect` (botspellsai.cpp:917), the `GetBestBotSpellFor*Heal`
//! family (botspellsai.cpp:1161-1440), `GetSpellByHealType` (bot.cpp:10663) and `GetNumberNeedingHealedInGroup`
//! (bot.cpp:7718).

use super::types as t;
use crate::Server;
use crate::quest_spell_preds::spell_pred;

/// `BotSpell`: a spell picked from the list (id, index in the list, mana cost; id 0 for none).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BotSpellPick {
    pub spell_id: u16,
    pub spell_index: u32,
    pub mana_cost: i16,
}

/// `SpellEffect::CurrentHP`, `HealOverTime`, `CompleteHeal`
const SE_CURRENT_HP: i32 = 0;
const SE_HEAL_OVER_TIME: i32 = 100;
const SE_COMPLETE_HEAL: i32 = 101;

impl Server {
    pub(crate) fn bot_spell_is(&self, name: &str, id: u16) -> bool {
        self.spells.get(id).is_some_and(|s| {
            self.with_spell_ctx(|c| {
                matches!(
                    spell_pred(s, c, name, 0),
                    Some(eq_quest_lua::ItemVal::Bool(true))
                )
            })
        })
    }

    /// `Bot::CheckSpellRecastTimer(spell_id)`: expired timers go, then whether the spell's timer has run out.
    pub fn bot_check_spell_recast_timer(&mut self, bot: u16, spell_id: u16) -> bool {
        let Some(spell) = self.spells.get(spell_id) else {
            return false;
        };
        let timer_id = spell.extra.ints.endur_timer_index as u32;
        let now = crate::timer::current_time64();
        self.entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
            .is_some_and(|b| {
                b.spell_ai
                    .timers
                    .check_spell_recast_timer(spell_id, timer_id, now)
            })
    }

    /// `GetSpellTriggerSpellID(spell_id, effect)` != 0
    fn bot_spell_triggers(&self, id: u16, effect: i32) -> bool {
        self.spells.get(id).is_some_and(|s| {
            self.with_spell_ctx(|c| {
                crate::bot::spells::spdat::trigger_spell(s, c, effect).is_some()
            })
        })
    }

    /// `Bot::GetBotSpellsForSpellEffect(caster, spell_type, spell_effect)` (botspellsai.cpp:917): the bot's spells of
    /// the type that carry the effect (or trigger a spell that does) and are ready, last of the list first.
    pub fn bot_spells_for_spell_effect(
        &mut self,
        bot: u16,
        spell_type: u16,
        effect: i32,
    ) -> Vec<BotSpellPick> {
        self.bot_spells_for_effect_and_target_type(bot, spell_type, effect, None)
    }

    /// `Bot::GetBotSpellsForSpellEffectAndTargetType` (botspellsai.cpp:959): as above, only the spells of the target
    /// type (`None`: `ST_TargetOptional`, any).
    pub fn bot_spells_for_effect_and_target_type(
        &mut self,
        bot: u16,
        spell_type: u16,
        effect: i32,
        target_type: Option<i32>,
    ) -> Vec<BotSpellPick> {
        let mut result = Vec::new();
        let Some((list, has_owner, has_los)) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .filter(|b| b.spell_ai.has_spells())
            .map(|b| {
                (
                    b.spell_ai.spells_of_type(spell_type).to_vec(),
                    b.owner.is_some(),
                    b.spell_ai.has_los,
                )
            })
        else {
            return result;
        };
        if !has_owner {
            return result;
        }
        for e in list.iter().rev() {
            let id = e.spell.spellid;
            let Some(spell) = self.spells.get(id).cloned() else {
                continue;
            };
            if self.bot_requires_los_to_cast(spell_type, &spell) && !has_los {
                continue;
            }
            let type_ok = e.spell.r#type == u32::from(spell_type)
                || e.spell.r#type == u32::from(t::parent_type(spell_type));
            let valid_type = self.with_spell_ctx(|c| {
                crate::bot::spells::spdat::is_valid_spell_type_by_spell_id(spell_type, &spell, c)
            });
            if self.bot_check_spell_recast_timer(bot, id)
                && type_ok
                && valid_type
                && (spell.formula.effect_id.contains(&effect)
                    || self.bot_spell_triggers(id, effect))
                && target_type.is_none_or(|tt| tt == 1 || spell.formula.target_type == tt)
            {
                result.push(BotSpellPick {
                    spell_id: id,
                    spell_index: e.index,
                    mana_cost: e.spell.manacost,
                });
            }
        }
        result
    }

    /// The first of the spells with `effect` for which `pred` holds and `CastChecks` passes
    /// (`Bot::GetBestBotSpellForVeryFastHeal`, `Bot::GetBestBotSpellForFastHeal`, `Bot::GetBestBotSpellForHealOverTime`,
    /// `Bot::GetBestBotSpellForRegularSingleTargetHeal`).
    pub(crate) fn bot_best_single_heal(
        &mut self,
        bot: u16,
        tar: u16,
        spell_type: u16,
        effect: i32,
        pred: &str,
    ) -> BotSpellPick {
        for s in self.bot_spells_for_spell_effect(bot, spell_type, effect) {
            if self.bot_spell_is(pred, s.spell_id)
                && self.bot_cast_checks(bot, s.spell_id, Some(tar), spell_type, false, false)
            {
                return s;
            }
        }
        BotSpellPick::default()
    }

    /// `Bot::GetFirstBotSpellBySpellType(caster, spell_type)` (botspellsai.cpp:1132): the last spell of the type that is
    /// valid for it and ready.
    pub fn bot_first_spell_by_type(&mut self, bot: u16, spell_type: u16) -> BotSpellPick {
        let Some((list, has_los)) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .filter(|b| b.spell_ai.has_spells())
            .map(|b| {
                (
                    b.spell_ai.spells_of_type(spell_type).to_vec(),
                    b.spell_ai.has_los,
                )
            })
        else {
            return BotSpellPick::default();
        };
        for e in list.iter().rev() {
            let id = e.spell.spellid;
            let Some(spell) = self.spells.get(id).cloned() else {
                continue;
            };
            if self.bot_requires_los_to_cast(spell_type, &spell) && !has_los {
                continue;
            }
            let type_ok = e.spell.r#type == u32::from(spell_type)
                || e.spell.r#type == u32::from(t::parent_type(spell_type));
            let valid_type = self.with_spell_ctx(|c| {
                crate::bot::spells::spdat::is_valid_spell_type_by_spell_id(spell_type, &spell, c)
            });
            if self.bot_check_spell_recast_timer(bot, id) && type_ok && valid_type {
                return BotSpellPick {
                    spell_id: id,
                    spell_index: e.index,
                    mana_cost: e.spell.manacost,
                };
            }
        }
        BotSpellPick::default()
    }

    /// `Bot::GetBestBotSpellForPercentageHeal` (botspellsai.cpp:1236): the list from the end, a complete heal that
    /// passes the checks.
    pub(crate) fn bot_best_percentage_heal(
        &mut self,
        bot: u16,
        tar: u16,
        spell_type: u16,
    ) -> BotSpellPick {
        let Some(list) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .filter(|b| b.spell_ai.has_spells())
            .map(|b| b.spell_ai.spells_of_type(spell_type).to_vec())
        else {
            return BotSpellPick::default();
        };
        for e in list.iter().rev() {
            let id = e.spell.spellid;
            let Some(spell) = self.spells.get(id).cloned() else {
                continue;
            };
            let type_ok = e.spell.r#type == u32::from(spell_type)
                || e.spell.r#type == u32::from(t::parent_type(spell_type));
            let valid_type = self.with_spell_ctx(|c| {
                crate::bot::spells::spdat::is_valid_spell_type_by_spell_id(spell_type, &spell, c)
            });
            if type_ok
                && valid_type
                && self.bot_spell_is("is_complete_heal_spell", id)
                && self.bot_cast_checks(bot, id, Some(tar), spell_type, false, false)
            {
                return BotSpellPick {
                    spell_id: id,
                    spell_index: e.index,
                    mana_cost: e.spell.manacost,
                };
            }
        }
        BotSpellPick::default()
    }

    /// `Bot::GetBestBotSpellForGroupHeal`, `Bot::GetBestBotSpellForGroupHealOverTime`,
    /// `Bot::GetBestBotSpellForGroupCompleteHeal`: the first group spell of its kind
    /// (not commanded: with enough in the group needing it).
    fn bot_best_group_heal(
        &mut self,
        bot: u16,
        tar: u16,
        spell_type: u16,
        effect: i32,
        pred: &str,
    ) -> BotSpellPick {
        if !self.bot_target_validation(bot, Some(tar)) {
            return BotSpellPick::default();
        }
        let (commanded, required) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map_or((false, 0), |b| {
                (
                    b.spell_ai.commanded_spell,
                    b.spell_ai
                        .type_setting(spell_type)
                        .map_or(0, |s| s.ae_or_group_target_count),
                )
            });
        for s in self.bot_spells_for_spell_effect(bot, spell_type, effect) {
            if !self.bot_spell_is(pred, s.spell_id) {
                continue;
            }
            if self.bot_target_validation(bot, Some(tar))
                && !commanded
                && self.bot_is_valid_spell_range(bot, s.spell_id, tar)
            {
                let Some(spell) = self.spells.get(s.spell_id).cloned() else {
                    continue;
                };
                let range = self.caster_aoe_range(bot, &spell);
                if u16::from(
                    self.bot_number_needing_healed_in_group(
                        bot, tar, spell_type, s.spell_id, range,
                    ),
                ) < required
                {
                    continue;
                }
            }
            return s;
        }
        BotSpellPick::default()
    }

    /// `Bot::GetSpellByHealType(spell_type, tar)` (bot.cpp:10663)
    pub fn bot_spell_by_heal_type(&mut self, bot: u16, spell_type: u16, tar: u16) -> BotSpellPick {
        if !self.bot_target_validation(bot, Some(tar)) {
            return BotSpellPick::default();
        }
        match spell_type {
            t::VERY_FAST_HEALS | t::PET_VERY_FAST_HEALS => self.bot_best_single_heal(
                bot,
                tar,
                spell_type,
                SE_CURRENT_HP,
                "is_very_fast_heal_spell",
            ),
            t::FAST_HEALS | t::PET_FAST_HEALS => {
                self.bot_best_single_heal(bot, tar, spell_type, SE_CURRENT_HP, "is_fast_heal_spell")
            }
            t::REGULAR_HEAL | t::PET_REGULAR_HEALS => self.bot_best_single_heal(
                bot,
                tar,
                spell_type,
                SE_CURRENT_HP,
                "is_regular_single_target_heal_spell",
            ),
            t::GROUP_HEALS => self.bot_best_group_heal(
                bot,
                tar,
                spell_type,
                SE_CURRENT_HP,
                "is_regular_group_heal_spell",
            ),
            t::COMPLETE_HEAL | t::PET_COMPLETE_HEALS => {
                self.bot_best_percentage_heal(bot, tar, spell_type)
            }
            t::GROUP_COMPLETE_HEALS => self.bot_best_group_heal(
                bot,
                tar,
                spell_type,
                SE_COMPLETE_HEAL,
                "is_group_complete_heal_spell",
            ),
            t::HOT_HEALS | t::PET_HOT_HEALS => self.bot_best_single_heal(
                bot,
                tar,
                spell_type,
                SE_HEAL_OVER_TIME,
                "is_heal_over_time_spell",
            ),
            t::GROUP_HOT_HEALS => self.bot_best_group_heal(
                bot,
                tar,
                spell_type,
                SE_HEAL_OVER_TIME,
                "is_group_heal_over_time_spell",
            ),
            _ => BotSpellPick::default(),
        }
    }

    /// `Bot::GetNumberNeedingHealedInGroup(tar, spell_type, spell_id, range)` (bot.cpp:7718): the members of the
    /// target's group (or of its bot's spell targets) within `range` of it for whom the cast passes the checks.
    pub fn bot_number_needing_healed_in_group(
        &mut self,
        bot: u16,
        tar: u16,
        spell_type: u16,
        spell_id: u16,
        range: f32,
    ) -> u8 {
        if !self.bot_target_validation(bot, Some(tar)) {
            return 0;
        }
        let list = if self.entity.clients.contains_key(&tar) {
            self.bot_gather_spell_targets(bot, false, Some(tar), false, false)
        } else {
            self.bot_spell_target_list(tar, false)
        };
        let mut count = 0u8;
        for m in list {
            let Some((a, b)) = self.combat_body(tar).zip(self.combat_body(m)) else {
                continue;
            };
            if self.bot_target_validation(bot, Some(m))
                && crate::spells::distance(a, b).sqrt() < range
                && self.bot_cast_checks(
                    bot,
                    spell_id,
                    Some(m),
                    spell_type,
                    true,
                    t::is_group(spell_type),
                )
            {
                count = count.wrapping_add(1);
            }
        }
        count
    }
}
