//! `Bot::GetPrioritizedBotSpellsBySpellType` (botspellsai.cpp:1045) and the checks it makes: `BotRequiresLoSToCast`
//! (spdat_bot.cpp:507), `IsInGroupOrRaid` (mob.cpp:8634), `IsValidSpellTypeSubType` (bot.cpp:12504) and
//! `HasValidAETarget` (bot.cpp:12279).

use super::types as t;
use crate::Server;
use crate::quest_spell_preds::spell_pred;
use crate::spell_data::SpellData;

/// `CommandedSubTypes`
pub mod sub_type {
    pub const SINGLE_TARGET: u16 = 1;
    pub const GROUP_TARGET: u16 = 2;
    pub const AE_TARGET: u16 = 3;
    pub const SEE_INVIS: u16 = 4;
    pub const INVIS: u16 = 5;
    pub const INVIS_UNDEAD: u16 = 6;
    pub const INVIS_ANIMALS: u16 = 7;
    pub const SHRINK: u16 = 8;
    pub const GROW: u16 = 9;
    pub const SELO: u16 = 10;
}

/// `BotSpell_wPriority`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BotSpellWPriority {
    pub spell_id: u16,
    pub spell_index: u32,
    pub mana_cost: i16,
    pub priority: i16,
}

const SPELL_ANCIENT_LIFEBANE: u16 = 2115;

fn has(s: &SpellData, e: i32) -> bool {
    s.formula.effect_id.contains(&e)
}

/// `IsAnyDamageSpell` (spdat.cpp:189)
pub(crate) fn is_any_damage_spell(s: &SpellData) -> bool {
    let f = &s.formula;
    if matches!(f.target_type, 13 | 20) || s.id == SPELL_ANCIENT_LIFEBANE {
        return false;
    }
    (0..12).any(|i| {
        f.base_value[i] < 0
            && (f.effect_id[i] == 79 || (f.effect_id[i] == 0 && f.buff_duration < 1))
    })
}

impl Server {
    fn spell_is(&self, spell: &SpellData, name: &str) -> bool {
        self.with_spell_ctx(|c| {
            matches!(
                spell_pred(spell, c, name, 0),
                Some(eq_quest_lua::ItemVal::Bool(true))
            )
        })
    }

    /// `BotRequiresLoSToCast` (spdat_bot.cpp:507)
    pub fn bot_requires_los_to_cast(&self, spell_type: u16, spell: &SpellData) -> bool {
        t::requires_target(spell_type) && self.spell_is(spell, "is_target_required_for_spell")
    }

    /// `Mob::IsInGroupOrRaid(other, same_raid_group)` (mob.cpp:8634) for a client or bot `me` and `other`.
    pub fn bot_is_in_group_or_raid(
        &self,
        me: u16,
        other: Option<u16>,
        same_raid_group: bool,
    ) -> bool {
        let Some(other) = other else {
            return false;
        };
        let is_member = |id: u16| {
            self.entity.clients.contains_key(&id)
                || self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some())
        };
        if !is_member(me) || !is_member(other) {
            return false;
        }
        if me == other {
            return true;
        }
        let (Some(a), Some(b)) = (self.mob_latin1_name(me), self.mob_latin1_name(other)) else {
            return false;
        };
        if let Some(raid) = self.raids.by_member(&a) {
            if raid.member(&b).is_none() {
                return false;
            }
            let (ga, gb) = (raid.group_of(&a), raid.group_of(&b));
            return !(ga == crate::raids::RAID_GROUPLESS
                || gb == crate::raids::RAID_GROUPLESS
                || (same_raid_group && ga != gb));
        }
        match (
            self.groups.get_group_by_client_name(&a),
            self.groups.get_group_by_client_name(&b),
        ) {
            (Some(x), Some(y)) => x.id == y.id,
            _ => false,
        }
    }

    /// `Bot::IsValidSpellTypeSubType` (bot.cpp:12504): whether a spell fits the commanded sub type (`u16::MAX` takes any).
    pub fn bot_is_valid_spell_type_sub_type(&mut self, bot: u16, sub: u16, spell_id: u16) -> bool {
        use sub_type as st;
        if sub == u16::MAX {
            return true;
        }
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            return false;
        };
        let (any_ae, group) = (
            self.with_spell_ctx(|c| crate::bot::spells::spdat::is_any_ae(&spell, c)),
            crate::quest_spell_preds::is_group(&spell),
        );
        let level = self.entity.mob_ref(bot).map_or(0, |m| i32::from(m.level));
        let size_value = |s: &mut Self, effect: i32| -> Option<i64> {
            let i = spell.formula.effect_id.iter().position(|&e| e == effect)?;
            let m = s.spell_mob(bot)?;
            let mut rng = crate::combat::FormulaRandom(&mut crate::npc_spells::Lowest);
            Some(
                s.rules
                    .f()
                    .calc_spell_effect_value_formula(
                        &m,
                        spell.formula.formula[i],
                        i64::from(spell.formula.base_value[i]),
                        i64::from(spell.formula.max_value[i]),
                        level,
                        &spell.formula,
                        0,
                        &mut rng,
                    )
                    .value,
            )
        };
        match sub {
            st::SINGLE_TARGET => !any_ae && !group,
            st::GROUP_TARGET => group,
            st::AE_TARGET => any_ae && !group,
            st::SEE_INVIS => has(&spell, 13),
            st::INVIS => has(&spell, 12) || has(&spell, 314),
            st::INVIS_UNDEAD => has(&spell, 28) || has(&spell, 315),
            st::INVIS_ANIMALS => has(&spell, 29) || has(&spell, 316),
            st::SHRINK | st::GROW => {
                let less = sub == st::SHRINK;
                [89, 298].into_iter().any(|e| {
                    size_value(self, e).is_some_and(|v| if less { v < 100 } else { v > 100 })
                })
            }
            st::SELO => {
                spell.is_beneficial() && has(&spell, 3) && crate::bard::is_bard_song(&spell)
            }
            _ => false,
        }
    }

    /// `Bot::HasValidAETarget(caster, spell_id, spell_type, tar)` (bot.cpp:12279): enough of the mobs near the bot
    /// (that are on its owner's hate list) would be hit by the AE spell.
    pub fn bot_has_valid_ae_target(
        &mut self,
        bot: u16,
        spell_id: u16,
        spell_type: u16,
        tar: Option<u16>,
    ) -> bool {
        const PACIFY: usize = 31;
        const MESMERIZE: usize = 13;
        const DISPEL: usize = 18;
        const FEAR: usize = 17;
        const SNARE: usize = 16;
        const SLOW: usize = 12;
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            return false;
        };
        let Some(mob) = self.spell_mob_for(bot, &spell) else {
            return false;
        };
        let spell_range = self.rules.f().act_spell_range(&mob, spell.range);
        let spell_ae_range = self.caster_aoe_range(bot, &spell);
        let (commanded, owner, count_needed) = {
            let Some(b) = self.entity.npcs.get(&bot).and_then(|n| n.bot.as_deref()) else {
                return false;
            };
            (
                b.spell_ai.commanded_spell,
                b.owner,
                b.spell_ai
                    .type_setting(spell_type)
                    .map_or(0, |s| s.ae_or_group_target_count),
            )
        };
        let Some(me) = self.combat_body(bot) else {
            return false;
        };
        let dist =
            |a: crate::combat::Body, b: crate::combat::Body| crate::spells::distance(a, b).sqrt();
        let scan = self.rules.i("Range:MobCloseScanDistance") as f32;
        let pbae = self.with_spell_ctx(|c| crate::bot::spells::spdat::is_pbae(&spell, c));
        let breaks_mez = !spell.is_beneficial() && is_any_damage_spell(&spell);
        let close: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(id, n)| **id != bot && n.bot.is_none() && !n.p_depop)
            .map(|(&id, _)| id)
            .collect();
        let mut count = 0u16;
        for m in close {
            let Some(mb) = self.combat_body(m) else {
                continue;
            };
            if dist(me, mb) > scan {
                continue;
            }
            let immune = match spell_type {
                t::AE_LULL => Some(PACIFY),
                t::AE_MEZ => Some(MESMERIZE),
                t::AE_DISPEL => Some(DISPEL),
                t::AE_FEAR => Some(FEAR),
                t::AE_SNARE => Some(SNARE),
                t::AE_SLOW => Some(SLOW),
                _ => None,
            };
            if immune.is_some_and(|a| self.has_ability(m, a)) {
                continue;
            }
            let on_owner_hate = owner.is_some_and(|o| {
                self.entity
                    .npcs
                    .get(&m)
                    .is_some_and(|n| n.combat.hate.contains(o))
            });
            if !commanded && !on_owner_hate {
                continue;
            }
            if breaks_mez && self.entity.mob_ref(m).is_some_and(|x| x.buffs.mezzed) {
                continue;
            }
            if pbae {
                if spell_ae_range >= dist(me, mb)
                    && self.bot_cast_checks(bot, spell_id, Some(m), spell_type, true, true)
                {
                    count += 1;
                }
            } else {
                let Some(tb) = tar.and_then(|t| self.combat_body(t)) else {
                    continue;
                };
                if spell_range < dist(me, tb) || !self.do_los_checks(bot, m) {
                    continue;
                }
                if spell_ae_range >= dist(tb, mb)
                    && self.bot_cast_checks(bot, spell_id, Some(m), spell_type, true, true)
                {
                    count += 1;
                }
            }
        }
        count >= count_needed
    }

    /// `Bot::GetBotSpellsBySpellType(caster, spell_type)` (botspellsai.cpp:1004): the ids of the bot's valid spells of
    /// the type that are off recast and need no line of sight it lacks, last of the list first.
    pub fn bot_spells_by_spell_type(&mut self, bot: u16, spell_type: u16) -> Vec<u16> {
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
            return Vec::new();
        };
        let now = crate::timer::current_time();
        let mut out = Vec::new();
        for e in list.iter().rev() {
            let id = e.spell.spellid;
            let Some(spell) = self.spells.get(id).cloned() else {
                continue;
            };
            if self.bot_requires_los_to_cast(spell_type, &spell) && !has_los {
                continue;
            }
            let timer_id = spell.extra.ints.endur_timer_index as u32;
            let ready = self
                .entity
                .npcs
                .get_mut(&bot)
                .and_then(|n| n.bot.as_deref_mut())
                .is_some_and(|b| {
                    b.spell_ai
                        .timers
                        .check_spell_recast_timer(id, timer_id, now)
                });
            let is_type = e.spell.r#type == u32::from(spell_type)
                || e.spell.r#type == u32::from(t::parent_type(spell_type));
            let valid_type = self.with_spell_ctx(|c| {
                crate::bot::spells::spdat::is_valid_spell_type_by_spell_id(spell_type, &spell, c)
            });
            if ready && is_type && valid_type {
                out.push(id);
            }
        }
        out
    }

    /// `Bot::GetPrioritizedBotSpellsBySpellType(caster, spell_type, tar, AE, sub_target_type, sub_type)`
    /// (botspellsai.cpp:1045): the spells of the type the bot may cast on the target now, lowest priority first.
    pub fn bot_prioritized_spells_by_type(
        &mut self,
        bot: u16,
        spell_type: u16,
        tar: Option<u16>,
        ae: bool,
        sub_target_type: u16,
        sub_type: u16,
    ) -> Vec<BotSpellWPriority> {
        let mut result = Vec::new();
        let Some((list, commanded, has_los, class)) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref().map(|b| (n, b)))
            .filter(|(_, b)| b.spell_ai.has_spells())
            .map(|(n, b)| {
                (
                    b.spell_ai.spells_of_type(spell_type).to_vec(),
                    b.spell_ai.commanded_spell,
                    b.spell_ai.has_los,
                    n.mob.class_,
                )
            })
        else {
            return result;
        };
        let now = crate::timer::current_time();
        for e in list.iter().rev() {
            let id = e.spell.spellid;
            let Some(spell) = self.spells.get(id).cloned() else {
                continue;
            };
            if self.bot_requires_los_to_cast(spell_type, &spell) && !has_los {
                continue;
            }
            // Class::Bard
            if spell_type == t::HATE_REDUX && class == 8 && spell.formula.target_type != 5 {
                continue;
            }
            let timer_id = spell.extra.ints.endur_timer_index as u32;
            let ready = self
                .entity
                .npcs
                .get_mut(&bot)
                .and_then(|n| n.bot.as_deref_mut())
                .is_some_and(|b| {
                    b.spell_ai
                        .timers
                        .check_spell_recast_timer(id, timer_id, now)
                });
            let (is_type, valid_type) = (
                e.spell.r#type == u32::from(spell_type)
                    || e.spell.r#type == u32::from(t::parent_type(spell_type)),
                self.with_spell_ctx(|c| {
                    crate::bot::spells::spdat::is_valid_spell_type_by_spell_id(
                        spell_type, &spell, c,
                    )
                }),
            );
            if !(ready && is_type && valid_type) {
                continue;
            }
            if commanded
                && (!self.bot_is_valid_spell_type_sub_type(bot, sub_target_type, id)
                    || !self.bot_is_valid_spell_type_sub_type(bot, sub_type, id))
            {
                continue;
            }
            let (any_ae, group) = (
                self.with_spell_ctx(|c| crate::bot::spells::spdat::is_any_ae(&spell, c)),
                crate::quest_spell_preds::is_group(&spell),
            );
            if (!ae && any_ae && !group) || (ae && !any_ae) {
                continue;
            }
            if !self.bot_is_in_group_or_raid(bot, tar, true)
                && (!self.rules.b("Bots:EnableBotTGB") || (group && !Self::tgb_compatible(&spell)))
            {
                continue;
            }
            let pbae = self.with_spell_ctx(|c| crate::bot::spells::spdat::is_pbae(&spell, c));
            if !pbae && !self.bot_cast_checks(bot, id, tar, spell_type, false, t::is_ae(spell_type))
            {
                continue;
            }
            if commanded
                || !ae
                || !t::requires_ae_checks(spell_type)
                || self.bot_has_valid_ae_target(bot, id, spell_type, tar)
            {
                result.push(BotSpellWPriority {
                    spell_id: id,
                    spell_index: e.index,
                    mana_cost: e.spell.manacost,
                    priority: e.spell.priority,
                });
            }
        }
        // std::sort is not stable; a stable sort keeps the order of equal priorities
        result.sort_by_key(|r| r.priority);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::casting::tests::world;
    use crate::spell_effects::tests::spell;

    /// botspellsai.cpp:1045-1130 and bot.cpp:12504: a bot without spells gives none; the sub types pick by group, AE,
    /// and effect.
    #[tokio::test]
    async fn sub_types_and_the_empty_list() {
        let (mut s, bot, npc, _) = world().await;
        assert!(
            s.bot_prioritized_spells_by_type(bot, t::NUKE, Some(npc), false, u16::MAX, u16::MAX)
                .is_empty()
        );
        let mut see = spell(940, 0, -20, 0, true);
        see.formula.effect_id[0] = 13;
        s.spells.insert_for_test(see);
        assert!(s.bot_is_valid_spell_type_sub_type(bot, u16::MAX, 940));
        assert!(s.bot_is_valid_spell_type_sub_type(bot, sub_type::SEE_INVIS, 940));
        assert!(!s.bot_is_valid_spell_type_sub_type(bot, sub_type::INVIS, 940));
        assert!(s.bot_is_valid_spell_type_sub_type(bot, sub_type::SINGLE_TARGET, 940));
        assert!(!s.bot_is_valid_spell_type_sub_type(bot, sub_type::GROUP_TARGET, 940));
        assert!(s.bot_is_in_group_or_raid(bot, Some(bot), true));
        assert!(!s.bot_is_in_group_or_raid(bot, Some(npc), true));
        assert!(!s.bot_is_in_group_or_raid(bot, None, true));
    }
}
