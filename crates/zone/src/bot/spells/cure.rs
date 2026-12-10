//! The bot's cures: `Bot::BotCastCure` (botspellsai.cpp:325), `GetBestBotSpellForCure` (2023) and `GetNeedsCured`
//! (bot.cpp:7859).

use super::selectors::BotSpellPick;
use super::types as t;
use crate::Server;

const SE_DISEASE_COUNTER: i32 = 35;
const SE_POISON_COUNTER: i32 = 36;
const SE_CURSE_COUNTER: i32 = 116;
const SE_CORRUPTION_COUNTER: i32 = 369;
const COUNTERS: [i32; 4] = [
    SE_POISON_COUNTER,
    SE_DISEASE_COUNTER,
    SE_CURSE_COUNTER,
    SE_CORRUPTION_COUNTER,
];

impl Server {
    /// `Mob::FindType(effect)`: a buff of the mob has the effect.
    fn bot_find_type(&self, mob: u16, effect: i32) -> bool {
        self.entity.mob_ref(mob).is_some_and(|m| {
            m.buffs.slots.iter().flatten().any(|b| {
                self.spells
                    .get(b.row.spell_id)
                    .is_some_and(|s| s.formula.effect_id.contains(&effect))
            })
        })
    }

    /// `Bot::GetNeedsCured(tar)` (bot.cpp:7859): a counter effect on it with a buff that still has tics left.
    pub fn bot_needs_cured(&self, tar: u16) -> bool {
        if !COUNTERS.iter().any(|&e| self.bot_find_type(tar, e)) {
            return false;
        }
        self.entity.mob_ref(tar).is_some_and(|m| {
            m.buffs.slots.iter().flatten().any(|b| {
                self.spells
                    .get(b.row.spell_id)
                    .is_some_and(|s| crate::spell_cures::calculate_counters(s) > 0)
                    && b.row.ticsremaining >= 1
            })
        })
    }

    /// `Bot::GetBestBotSpellForCure(caster, tar, spell_type)` (botspellsai.cpp:2023)
    pub fn bot_best_cure(&mut self, bot: u16, tar: u16, spell_type: u16) -> BotSpellPick {
        let list = self.bot_prioritized_spells_by_type(
            bot,
            spell_type,
            Some(tar),
            false,
            u16::MAX,
            u16::MAX,
        );
        let required = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.spell_ai.type_setting(spell_type))
            .map_or(0, |s| s.ae_or_group_target_count);
        let group_type = t::is_group(spell_type);
        let (mut poisoned, mut diseased, mut cursed, mut corrupted) = (0u16, 0u16, 0u16, 0u16);
        for s in list {
            let Some(spell) = self.spells.get(s.spell_id).cloned() else {
                continue;
            };
            let is_group = crate::quest_spell_preds::is_group(&spell);
            let has = |e: i32| spell.formula.effect_id.contains(&e);
            let pick = BotSpellPick {
                spell_id: s.spell_id,
                spell_index: s.spell_index,
                mana_cost: s.mana_cost,
            };
            if group_type {
                if !is_group {
                    continue;
                }
                let targets = if group_type {
                    self.bot_spell_target_list(bot, false)
                } else {
                    self.bot_spell_target_list(bot, true)
                };
                for m in targets {
                    if self.bot_needs_cured(m)
                        && self.bot_cast_checks(
                            bot,
                            s.spell_id,
                            Some(m),
                            spell_type,
                            true,
                            group_type,
                        )
                    {
                        poisoned += u16::from(self.bot_find_type(m, SE_POISON_COUNTER));
                        diseased += u16::from(self.bot_find_type(m, SE_DISEASE_COUNTER));
                        cursed += u16::from(self.bot_find_type(m, SE_CURSE_COUNTER));
                        corrupted += u16::from(self.bot_find_type(m, SE_CORRUPTION_COUNTER));
                    }
                }
                // the counts are kept over the spells of the loop, as upstream does
                if (poisoned >= required && has(SE_POISON_COUNTER))
                    || (diseased >= required && has(SE_DISEASE_COUNTER))
                    || (cursed >= required && has(SE_CURSE_COUNTER))
                    || (corrupted >= required && has(SE_CORRUPTION_COUNTER))
                {
                    return pick;
                }
            } else {
                if is_group {
                    continue;
                }
                if COUNTERS
                    .iter()
                    .any(|&e| self.bot_find_type(tar, e) && has(e))
                {
                    return pick;
                }
            }
        }
        BotSpellPick::default()
    }

    /// `Bot::BotCastCure(tar, class, spell, spell_type)` (botspellsai.cpp:325). Upstream's `DontCureMeBefore` is never
    /// set for a bot (no cast passes its pointer), so it is 0 and never blocks.
    pub(crate) fn bot_cast_cure(&mut self, bot: u16, tar: u16, spell_type: u16) -> bool {
        let commanded = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .is_some_and(|b| b.spell_ai.commanded_spell);
        if !commanded && !self.bot_needs_cured(tar) {
            return false;
        }
        let pick = self.bot_best_cure(bot, tar, spell_type);
        let Some(spell) = self.spells.get(pick.spell_id).cloned() else {
            return false;
        };
        let has_los = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .is_some_and(|b| b.spell_ai.has_los);
        if self.bot_requires_los_to_cast(spell_type, &spell) && !has_los {
            return false;
        }
        if self
            .bot_ai_do_spell_cast(
                bot,
                pick.spell_index as usize,
                tar,
                i32::from(pick.mana_cost),
            )
            .is_none()
        {
            return false;
        }
        if !commanded {
            let targets = if crate::quest_spell_preds::is_group(&spell) {
                self.bot_gather_spell_targets(bot, false, Some(tar), false, false)
            } else {
                vec![tar]
            };
            for m in targets {
                self.bot_set_spell_recast_timer(bot, spell_type, m, true);
            }
        }
        let name = self.bot_spell_name(pick.spell_id);
        let text = if crate::quest_spell_preds::is_group(&spell) {
            format!("Curing the group with {name}.")
        } else {
            let who = if tar == bot {
                "myself".to_string()
            } else {
                self.bot_clean_name(tar)
            };
            format!("Curing {who} with {name}.")
        };
        self.bot_raid_group_say(bot, &text);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::casting::tests::world;
    use crate::bot::spells::list::{BotSpell, BotSpellLists, assign_spells_to_types};
    use crate::bot::spells::settings::category as c;
    use crate::spell_effects::tests::spell;

    /// bot.cpp:7859 and botspellsai.cpp:325: a bot that has a poison buff with tics left needs a cure; the cure
    /// with the poison counter is picked and cast on it; nothing is cast when no cure is needed.
    #[tokio::test]
    async fn a_poisoned_bot_is_cured() {
        let (mut s, bot, _npc, _) = world().await;
        crate::timer::set_for_test(11_000);
        s.entity.mob_mut(bot).unwrap().mana = 100;
        assert!(s.rules.set("Bots:PercentChanceToCastCure", "100"));
        let mut poison = spell(995, 36, 10, 30, true);
        poison.formula.target_type = 5;
        s.spells.insert_for_test(poison);
        let mut cure = spell(996, 36, -10, 0, false);
        cure.formula.good_effect = 1;
        cure.formula.target_type = 5;
        cure.range = 1000.0;
        cure.formula.mana = 10;
        s.spells.insert_for_test(cure);
        assert!(!s.bot_needs_cured(bot));
        {
            let b = s.buffs_mut(bot).unwrap();
            b.slots.resize_with(15, || None);
            b.slots[0] = Some(crate::buffs::Buff {
                row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                    spell_id: 995,
                    caster_level: 10,
                    ticsremaining: 20,
                    ..Default::default()
                },
                caster: 0,
            });
        }
        assert!(s.bot_needs_cured(bot));
        let lists = BotSpellLists {
            spells: vec![BotSpell {
                spellid: 996,
                r#type: u32::from(t::CURE),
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
                b.spell_ai.set_type_setting(cat, t::CURE, v);
            }
        }
        {
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            n.max_hp = 500;
            n.current_hp = 400;
        }
        let pick = s.bot_best_cure(bot, bot, t::CURE);
        assert_eq!(pick.spell_id, 996);
        assert!(s.bot_ai_cast_spell(bot, bot, 100, t::CURE, u16::MAX, u16::MAX));
        assert_eq!(
            s.entity.npcs[&bot]
                .mob
                .casting
                .active
                .as_ref()
                .map(|c| c.spell.id),
            Some(996)
        );
    }
}
