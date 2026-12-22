//! A bot's alternate advancement (zone/bot.cpp:1307 `LoadAAs`, 12616 `GetSpellByAA`, 11356 `AttemptAACastSpell`;
//! `Mob::GetAA`): the ranks a bot can use at its level are all "bought" (`aa_ranks`), kept in the NPC's `aa` with
//! their bonuses.

use crate::Server;
use crate::aa::{AaRules, Env, Rank};
use crate::bot::commands::chat;

/// `aa2HandBash`
pub const AA_2H_BASH: i32 = 196;
/// `aaSpellCastingReinforcement`, `aaSpellCastingReinforcementMastery`, `aaMesmerizationMastery`
pub const AA_SPELL_CASTING_REINFORCEMENT: i32 = 86;
pub const AA_SPELL_CASTING_REINFORCEMENT_MASTERY: i32 = 266;
pub const AA_MESMERIZATION_MASTERY: i32 = 781;

impl Server {
    /// `Bot::LoadAAs` (run by `Bot::Bot`, and again by `SetExpansionBitmask`).
    pub(crate) fn bot_load_aas(&mut self, bot: u16) {
        let Some(data) = self.zone.as_ref().map(|z| z.aa.clone()) else {
            return;
        };
        let Some(who) = self.aa_subject(bot) else {
            return;
        };
        let env = Env {
            data: &data,
            rules: AaRules::from_rules(&self.rules),
            who,
            required_exp: 0,
        };
        let state = env.load_bot_aas();
        if let Some(n) = self.entity.npcs.get_mut(&bot) {
            n.aa = Some(Box::new(state));
        }
    }

    /// `Bot::GetExpansionBitmask` (bot.cpp:8276): a bot's own mask, or Bots:BotExpansionSettings while it has none (< 0).
    pub(crate) fn bot_expansions(&self, b: &crate::bot::BotState) -> i32 {
        if b.expansion_bitmask >= 0 {
            b.expansion_bitmask
        } else {
            self.rules.i("Bots:BotExpansionSettings")
        }
    }

    /// `Bot::SetExpansionBitmask(mask)` (bot.cpp:8285): the mask, then `LoadAAs` (the ranks the expansions allow).
    pub(crate) fn bot_set_expansion_bitmask(&mut self, bot: u16, mask: i32) {
        let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        else {
            return;
        };
        b.expansion_bitmask = mask;
        self.bot_load_aas(bot);
    }

    /// `Mob::GetAA(rank_id)` of a bot: the points it has in the ability the rank belongs to.
    pub(crate) fn bot_get_aa(&self, bot: u16, rank_id: i32) -> u32 {
        let Some(z) = self.zone.as_ref() else {
            return 0;
        };
        let Some(a) = z.aa.ability_by_rank(rank_id) else {
            return 0;
        };
        self.entity
            .npcs
            .get(&bot)
            .and_then(|n| n.aa.as_ref())
            .and_then(|s| s.ranks.get(&a.id))
            .map_or(0, |r| r.0)
    }

    /// `Bot::GetSpellByAA(id, rank)`: the spell of the rank the bot has of the ability (0, no rank, when it has none).
    pub(crate) fn bot_spell_by_aa(&self, bot: u16, aa_id: i32) -> Option<(u16, Rank)> {
        let z = self.zone.as_ref()?;
        let ability = z.aa.ability(aa_id).filter(|a| a.first_rank_id != 0)?;
        let points = self.bot_get_aa(bot, ability.first_rank_id);
        if points == 0 {
            return None;
        }
        let (_, rank) = z.aa.ability_and_rank(ability.id, points as i32)?;
        Some((u16::try_from(rank.spell).ok()?, rank.clone()))
    }

    /// `Bot::AttemptAACastSpell(tar, spell_id, rank)` (bot.cpp:11356): the commanded cast of an AA spell, with the
    /// messages to the owner.
    pub(crate) fn bot_attempt_aa_cast_spell(
        &mut self,
        bot: u16,
        tar: Option<u16>,
        spell_id: u16,
        rank: &Rank,
    ) -> bool {
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            return false;
        };
        let tar = match tar {
            Some(t) if spell.formula.target_type != 6 => t,
            _ => bot,
        };
        if !self.do_los_checks(bot, tar) {
            return false;
        }
        let owner = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner);
        let name = self.bot_clean_name(bot);
        let target_name = self.bot_clean_name(tar);
        let now = crate::timer::current_time64();
        if !self.bot_check_spell_recast_timer(bot, spell_id) {
            let timer_id = spell.extra.ints.endur_timer_index as u32;
            let remaining = self
                .entity
                .npcs
                .get(&bot)
                .and_then(|n| n.bot.as_deref())
                .map_or(0, |b| {
                    b.spell_ai
                        .timers
                        .get_spell_recast_remaining_time(spell_id, timer_id, now)
                });
            if let Some(o) = owner {
                self.bot_msg(
                    o,
                    chat::YELLOW,
                    &format!(
                        "{name} says, 'Ability recovery time not yet met. {} remaining.'",
                        crate::strings::seconds_to_time(i64::from(remaining / 1000))
                    ),
                );
            }
            return false;
        }
        if spell.is_beneficial() {
            let of_client_bot = |s: &Self, id: u16| {
                s.entity.clients.contains_key(&id)
                    || s.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some())
            };
            let in_group = |s: &Self, id: u16| {
                owner.is_some_and(|o| s.bot_is_in_group_or_raid(o, Some(id), false))
            };
            let tar_owner = self.pet_owner_of(tar);
            let is_npc = self.entity.npcs.get(&tar).is_some_and(|n| n.bot.is_none());
            let invalid = (is_npc && tar_owner.is_none())
                || tar_owner.is_some_and(|o| of_client_bot(self, o) && !in_group(self, o))
                || (of_client_bot(self, tar) && !in_group(self, tar));
            if invalid {
                if let Some(o) = owner {
                    self.bot_msg(
                        o,
                        chat::YELLOW,
                        &format!("[{target_name}] is an invalid target. Only players or their pet in your group or raid are eligible targets."),
                    );
                }
                return false;
            }
        }
        if !spell.is_beneficial() && !self.is_attack_allowed(bot, tar) {
            if let Some(o) = owner {
                self.bot_msg(
                    o,
                    chat::YELLOW,
                    &format!("{name} says, 'I cannot attack [{target_name}]'."),
                );
            }
            return false;
        }
        let failed = "Ability failed to cast. This could be due to any number of things: range, mana, line of sight, immune, target type, etc.";
        if !self.bot_cast_checks(bot, spell_id, Some(tar), u16::MAX, false, false) {
            if let Some(o) = owner {
                self.bot_msg(o, chat::RED, &format!("{name} says, '{failed}'"));
            }
            return false;
        }
        let current = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.mob.casting.active.as_ref())
            .map(|c| c.spell.name.clone());
        if let Some(current) = current {
            let text = format!(
                "Interrupting {current}. I have been commanded to try to cast an AA - {} on {target_name}.",
                spell.name
            );
            self.bot_raid_group_say(bot, &text);
            self.bot_interrupt_spell(bot);
        }
        if !self.bot_cast_spell(bot, spell_id, tar, 0, -1, -1) {
            if let Some(o) = owner {
                self.bot_msg(o, chat::RED, &format!("{name} says, '{failed}'"));
            }
            return false;
        }
        let who = if tar == bot {
            "myself".to_string()
        } else {
            target_name
        };
        self.bot_raid_group_say(bot, &format!("Casting an AA - {} on {who}.", spell.name));
        let reduction = match (self.zone.as_ref().map(|z| z.aa.clone()), rank.ability) {
            (Some(data), Some(a)) => self.aa_cooldown_reduction(&data, bot, a),
            _ => 0,
        };
        let secs = (rank.recast_time - reduction).max(0) as u32;
        let timer_id = spell.extra.ints.endur_timer_index as u32;
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            // SetSpellRecastTimer(spell_id, timer_duration): the AA's own recast, not the spell's
            b.spell_ai.timers.set_spell_recast_timer(
                spell_id,
                timer_id,
                spell.formula.recast_time,
                spell.formula.recovery_time,
                secs * 1000,
                now,
            );
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::aa::AaData;
    use crate::aa_tests::rank;
    use crate::bot::spells::casting::tests::world;
    use eq_db_repos::tables::aa_ability::AaAbility;
    use eq_db_repos::tables::aa_ranks::AaRanks;
    use std::sync::Arc;

    /// bot.cpp:1307, 12616: a bot has every rank of an ability its level, class and expansions allow (the chain stops
    /// at the first it cannot use), the ability whose first rank is above its level not at all; `GetSpellByAA` answers
    /// the spell of the rank it reached.
    #[tokio::test]
    async fn a_bot_has_the_aa_ranks_of_its_level() {
        let (mut s, bot, _, _) = world().await;
        let ab = |id: u32, first: i32| AaAbility {
            id,
            first_rank_id: first,
            classes: 65535,
            races: 65535,
            deities: 65535,
            ..Default::default()
        };
        let rk = |id: u32, level: i32, next: i32, spell: i32| AaRanks {
            spell,
            ..rank(id, 1, level, next)
        };
        s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
            vec![ab(70, 700), ab(71, 710)],
            vec![
                rk(700, 1, 701, 5001),
                rk(701, 3, 702, 5002),
                rk(702, 20, -1, 5003),
                rk(710, 99, -1, 5004),
            ],
            vec![],
            vec![],
        ));
        s.entity.npcs.get_mut(&bot).unwrap().level = 5;
        s.bot_load_aas(bot);
        assert_eq!(s.bot_get_aa(bot, 700), 2);
        assert_eq!(
            s.bot_get_aa(bot, 702),
            2,
            "any rank of the ability names it"
        );
        assert_eq!(s.bot_get_aa(bot, 710), 0);
        assert_eq!(s.bot_spell_by_aa(bot, 70).map(|r| r.0), Some(5002));
        assert!(s.bot_spell_by_aa(bot, 71).is_none());
    }

    /// bot.cpp:8285 `SetExpansionBitmask`: the mask is kept and the AAs are loaded again, so a rank of an expansion
    /// the bot now has is its own.
    #[tokio::test]
    async fn setting_the_expansion_bitmask_loads_the_aas_again() {
        let (mut s, bot, _, _) = world().await;
        let ab = AaAbility {
            id: 80,
            first_rank_id: 800,
            classes: 65535,
            races: 65535,
            deities: 65535,
            ..Default::default()
        };
        // the rank belongs to the third expansion (bit 4)
        let rk = AaRanks {
            expansion: 3,
            ..rank(800, 1, 1, -1)
        };
        s.zone.as_mut().unwrap().aa =
            Arc::new(AaData::from_rows(vec![ab], vec![rk], vec![], vec![]));
        s.entity.npcs.get_mut(&bot).unwrap().level = 5;
        s.bot_set_expansion_bitmask(bot, 0);
        assert_eq!(s.bot_get_aa(bot, 800), 0);
        s.bot_set_expansion_bitmask(bot, 4);
        assert_eq!(
            s.entity.npcs[&bot]
                .bot
                .as_deref()
                .unwrap()
                .expansion_bitmask,
            4
        );
        assert_eq!(s.bot_get_aa(bot, 800), 1);
    }

    /// bot.cpp:8276 `GetExpansionBitmask`: a bot with no mask of its own (-1) has Bots:BotExpansionSettings. Before, -1
    /// gave it every expansion whatever the rule said.
    #[tokio::test]
    async fn a_bot_without_a_mask_takes_the_expansion_rule() {
        let (mut s, bot, _, _) = world().await;
        for (mask, rule, expansions) in [(-1, "0", 0), (-1, "4", 4), (2, "4", 2), (0, "4", 0)] {
            s.rules.set("Bots:BotExpansionSettings", rule);
            s.bot_set_expansion_bitmask(bot, mask);
            let got = s.aa_subject(bot).unwrap().expansions;
            assert_eq!(got, expansions, "mask {mask}, rule {rule}");
        }
    }

    /// bot.cpp:11356: a commanded AA cast casts the rank's spell and starts the AA's own recast; the second try is
    /// told how long is left.
    #[tokio::test]
    async fn an_aa_is_cast_and_then_recovers() {
        let (mut s, bot, _, owner) = world().await;
        s.zone.as_mut().unwrap().can_combat = true;
        crate::timer::set_for_test(11_000);
        let mut sp = crate::spell_effects::tests::spell(5001, 0, 5, 0, false);
        sp.formula.good_effect = 1;
        sp.formula.target_type = 6;
        sp.formula.cast_time = 2000;
        s.spells.insert_for_test(sp);
        s.entity.mob_mut(bot).unwrap().mana = 100;
        let rank = crate::aa::Rank {
            ability: Some(70),
            recast_time: 60,
            spell: 5001,
            ..Default::default()
        };
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .spell_ai
            .has_los = true;
        // only a player or pet of the owner's group may be buffed
        let (me, you) = (
            s.mob_latin1_name(bot).unwrap(),
            s.mob_latin1_name(owner).unwrap(),
        );
        assert!(!s.bot_attempt_aa_cast_spell(bot, None, 5001, &rank));
        let mut g = crate::groups::Group::new(9, you.clone());
        g.add_member(you, 1, false);
        g.add_member(me, 2, false);
        s.groups.groups.insert(9, g);
        assert!(s.bot_attempt_aa_cast_spell(bot, None, 5001, &rank));
        assert!(s.entity.npcs[&bot].mob.casting.active.is_some());
        s.bot_interrupt_spell(bot);
        assert!(!s.bot_attempt_aa_cast_spell(bot, None, 5001, &rank));
        let needle = b"Ability recovery time not yet met";
        let told = s.entity.clients[&owner]
            .outbox
            .iter()
            .any(|(_, d)| d.windows(needle.len()).any(|w| w == needle));
        assert!(told);
    }
}
