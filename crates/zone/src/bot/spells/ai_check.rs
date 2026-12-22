//! The spell AI's cast checks: `Bot::AI_PursueCastCheck`, `AI_IdleCastCheck`, `AI_EngagedCastCheck`
//! (botspellsai.cpp:615-830), `Bot::AttemptAICastSpell` (bot.cpp:11317), `AttemptCloseBeneficialSpells`
//! (bot.cpp:7432) and `GetSpellTypesPrioritized` (bot.cpp:11292).

use super::settings::priority;
use super::types as t;
use crate::Server;

/// `BotSpellTypeOrder`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BotSpellTypeOrder {
    pub spell_type: u16,
    pub priority: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Pursue,
    Idle,
    Engaged,
}

impl Server {
    /// `Bot::GetSpellTypesPrioritized(priority_type)`: the types with a priority, lowest number first.
    pub fn bot_spell_types_prioritized(
        &self,
        bot: u16,
        priority_type: u8,
    ) -> Vec<BotSpellTypeOrder> {
        let Some(b) = self.entity.npcs.get(&bot).and_then(|n| n.bot.as_deref()) else {
            return Vec::new();
        };
        let mut order: Vec<_> = (t::START..=t::END)
            .filter_map(|i| {
                let s = b.spell_ai.type_setting(i)?;
                let p = match priority_type {
                    priority::IDLE => s.idle_priority,
                    priority::ENGAGED => s.engaged_priority,
                    priority::PURSUE => s.pursue_priority,
                    _ => 0,
                };
                (p != 0).then_some(BotSpellTypeOrder {
                    spell_type: i,
                    priority: p,
                })
            })
            .collect();
        order.sort_by_key(|o| o.priority);
        order
    }

    /// `Bot::AttemptAICastSpell(spell_type, tar)` (bot.cpp:11317)
    pub fn bot_attempt_ai_cast_spell(
        &mut self,
        bot: u16,
        spell_type: u16,
        tar: Option<u16>,
    ) -> bool {
        let target = self.entity.npcs.get(&bot).and_then(|n| n.combat.target);
        let beneficial = t::is_beneficial(spell_type);
        let mut tar = tar.or(target);
        if tar.is_none() && !beneficial {
            return false;
        }
        let (taunting, commanded, class, aggro_check) = {
            let Some(n) = self.entity.npcs.get(&bot) else {
                return false;
            };
            let Some(b) = n.bot.as_deref() else {
                return false;
            };
            (
                n.taunting,
                b.spell_ai.commanded_spell,
                n.mob.class_,
                b.spell_ai
                    .type_setting(spell_type)
                    .is_some_and(|s| s.aggro_check),
            )
        };
        let sitting = self
            .entity
            .npcs
            .get(&bot)
            .is_some_and(|n| n.appearance == 1);
        if !taunting && !commanded && aggro_check && self.bot_has_or_may_get_aggro(bot, sitting, 0)
        {
            return false;
        }
        // Class::Bard casts beneficial spells on itself
        if beneficial && class == 8 {
            tar = Some(bot);
        }
        let Some(tar) = tar else {
            return false;
        };
        let chance = super::list::chance_to_cast_by_spell_type(&self.rules, spell_type);
        self.bot_precast_checks(bot, tar, spell_type)
            && self.bot_ai_cast_spell(bot, tar, chance, spell_type, u16::MAX, u16::MAX)
    }

    /// `Bot::AttemptCloseBeneficialSpells(spell_type)` (bot.cpp:7432): the spell type tried on each of the bot's spell
    /// targets and their pets.
    pub fn bot_attempt_close_beneficial_spells(&mut self, bot: u16, spell_type: u16) -> bool {
        let cross = self.rules.b("Bots:CrossRaidBuffingAndHealing");
        for m in self.bot_spell_target_list(bot, cross) {
            if cross && t::is_group_target_only(spell_type) {
                let same = match (self.mob_latin1_name(bot), self.mob_latin1_name(m)) {
                    (Some(a), Some(b)) => self
                        .raids
                        .by_member(&a)
                        .is_some_and(|r| r.group_of(&a) == r.group_of(&b)),
                    _ => false,
                };
                if same {
                    continue;
                }
            }
            if self.bot_attempt_ai_cast_spell(bot, spell_type, Some(m)) {
                return true;
            }
            let Some(pet) = self.pet_of(m) else {
                continue;
            };
            let familiar = self
                .entity
                .npcs
                .get(&pet)
                .and_then(|n| n.pet.as_ref())
                .is_some_and(|p| p.pet_type == crate::pets::pet_type::FAMILIAR);
            if (!familiar || self.rules.b("Bots:AllowBuffingHealingFamiliars"))
                && self.bot_attempt_ai_cast_spell(bot, spell_type, Some(pet))
            {
                return true;
            }
        }
        false
    }

    /// `Bot::AI_PursueCastCheck`
    pub fn bot_ai_pursue_cast_check(&mut self, bot: u16) -> bool {
        self.bot_ai_cast_check(bot, Check::Pursue)
    }

    /// `Bot::AI_IdleCastCheck`
    pub fn bot_ai_idle_cast_check(&mut self, bot: u16) -> bool {
        self.bot_ai_cast_check(bot, Check::Idle)
    }

    /// `Bot::AI_EngagedCastCheck`
    pub fn bot_ai_engaged_cast_check(&mut self, bot: u16) -> bool {
        self.bot_ai_cast_check(bot, Check::Engaged)
    }

    /// `Bot::TryBardMovementCasts` (bot.cpp:2491): a moving bard that is not held or passive gets an idle cast
    /// check on each `AI_think_timer` beat. `think_due` is the result of that timer's `Check()`, taken by the
    /// caller when everything before it in the condition holds (the timer is only checked then).
    pub fn bot_try_bard_movement_casts(
        &mut self,
        bot: u16,
        think_due: impl FnOnce() -> bool,
    ) -> bool {
        let ok = self.entity.npcs.get(&bot).is_some_and(|n| {
            n.class_ == 8
                && n.moving
                && !n.mob.casting.is_casting()
                && n.bot
                    .as_deref()
                    .is_some_and(|b| !b.orders.hold && b.stance != crate::bot::stance::PASSIVE)
        });
        if !(ok && think_due()) {
            return false;
        }
        self.bot_ai_idle_cast_check(bot);
        true
    }

    /// Whether the bot has the owner's pre-combat setting on: its group leader's (a client), else its owner's.
    fn bot_precombat(&self, bot: u16) -> bool {
        let leader = self
            .mob_latin1_name(bot)
            .and_then(|me| {
                self.groups
                    .get_group_by_client_name(&me)
                    .map(|g| g.leader_name.clone())
            })
            .and_then(|l| self.entity.by_name(l.as_bytes()));
        let owner = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner);
        leader
            .or(owner)
            .and_then(|c| self.entity.clients.get(&c))
            .is_some_and(|c| c.bot_precombat)
    }

    fn bot_ai_cast_check(&mut self, bot: u16, kind: Check) -> bool {
        let now = crate::timer::current_time64();
        let (blocked, target, due) = {
            let Some(n) = self.entity.npcs.get(&bot) else {
                return false;
            };
            let Some(b) = n.bot.as_deref() else {
                return false;
            };
            let buffs = &n.mob.buffs;
            (
                n.appearance == crate::npc::EA_DEAD
                    || n.mob.casting.is_casting()
                    || buffs.feared
                    || n.ai.is_feared()
                    || buffs.silenced
                    || buffs.amnesiac
                    || n.current_hp < 0,
                n.combat.target,
                b.spell_ai.autocast_due(now),
            )
        };
        if blocked || !due || (kind != Check::Idle && target.is_none()) {
            return false;
        }
        // prevent the timer from going off again while we are casting
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spell_ai.autocast_enabled = false;
        }
        if kind != Check::Idle && target.is_some_and(|t| !self.is_attack_allowed(bot, t)) {
            return false;
        }
        let pre_combat = kind == Check::Idle && self.bot_precombat(bot);
        let category = match kind {
            Check::Pursue => priority::PURSUE,
            Check::Idle => priority::IDLE,
            Check::Engaged => priority::ENGAGED,
        };
        let delay = self.rules.i("Bots:AICastSpellTypeDelay") as u32;
        let mut result = false;
        for current in self.bot_spell_types_prioritized(bot, category) {
            let ty = current.spell_type;
            let now = crate::timer::current_time64();
            let set_timer = |s: &mut Self, ms: u32| {
                if let Some(b) = s
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.spell_ai.set_spell_type_ai_timer(ty, ms, now);
                }
            };
            // (a type with priority 0 is not in the order: the held delay branch upstream never runs)
            if kind == Check::Idle
                && !pre_combat
                && matches!(ty, t::PRE_COMBAT_BUFF | t::PRE_COMBAT_BUFF_SONG)
            {
                continue;
            }
            if !self.rules.b("Bots:AllowAIMez") && matches!(ty, t::AE_MEZ | t::MEZ) {
                continue;
            }
            if t::is_commanded(ty) {
                continue;
            }
            if kind == Check::Idle && !t::is_beneficial(ty) {
                continue;
            }
            let (empty, ready) = {
                let b = self
                    .entity
                    .npcs
                    .get(&bot)
                    .and_then(|n| n.bot.as_deref())
                    .map(|b| &b.spell_ai);
                (
                    b.is_none_or(|a| {
                        a.spells_of_type(ty).is_empty()
                            && a.spells_of_type(t::parent_type(ty)).is_empty()
                    }),
                    b.is_some_and(|a| a.spell_type_ai_delay_check(ty, now)),
                )
            };
            if empty || !ready {
                continue;
            }
            let beneficial = t::is_beneficial(ty);
            match kind {
                Check::Pursue => {
                    result = self.bot_attempt_ai_cast_spell(bot, ty, None);
                    if !result && beneficial {
                        result = self.bot_attempt_close_beneficial_spells(bot, ty);
                    }
                    set_timer(self, delay);
                }
                Check::Engaged => {
                    result = self.bot_attempt_ai_cast_spell(bot, ty, None);
                    set_timer(self, delay);
                    if !result && beneficial {
                        result = self.bot_attempt_close_beneficial_spells(bot, ty);
                    }
                }
                Check::Idle => {
                    result = self.bot_attempt_ai_cast_spell(bot, ty, None);
                    if result {
                        break;
                    }
                    result = self.bot_attempt_close_beneficial_spells(bot, ty);
                    set_timer(self, delay);
                }
            }
            if result {
                break;
            }
        }
        let (min, max) = if kind == Check::Idle {
            (
                self.rules.i("Bots:MinDelayBetweenOutCombatCastAttempts"),
                self.rules.i("Bots:MaxDelayBetweenOutCombatCastAttempts"),
            )
        } else {
            (
                self.rules.i("Bots:MinDelayBetweenInCombatCastAttempts"),
                self.rules.i("Bots:MaxDelayBetweenInCombatCastAttempts"),
            )
        };
        let wait = self.zone.as_mut().map_or(0, |z| {
            crate::movement::random_timer(z.spawns.random.as_mut(), min, max)
        });
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
            && !b.spell_ai.autocast_enabled
        {
            b.spell_ai
                .start_autocast(wait, crate::timer::current_time64());
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::casting::tests::world;
    use crate::bot::spells::list::{BotSpell, BotSpellLists, assign_spells_to_types};
    use crate::bot::spells::settings::category as c;
    use crate::spell_effects::tests::spell;

    /// botspellsai.cpp:765-830: an engaged bot whose autocast timer is due casts the Slow of its list at its target;
    /// the timer stays off while it casts; with no target nothing happens. The order lists the types with a priority.
    #[tokio::test]
    async fn an_engaged_bot_casts_from_its_priority_order() {
        let (mut s, bot, npc, _) = world().await;
        s.zone.as_mut().unwrap().can_combat = true;
        crate::timer::set_for_test(11_000);
        s.entity.mob_mut(bot).unwrap().mana = 100;
        assert!(s.rules.set("Bots:PercentChanceToCastSlow", "100"));
        let mut slow = spell(970, 11, -30, 0, true);
        slow.range = 1000.0;
        slow.formula.mana = 10;
        slow.formula.target_type = 5;
        s.spells.insert_for_test(slow);
        let entry = BotSpell {
            spellid: 970,
            r#type: u32::from(t::SLOW),
            manacost: -1,
            priority: 1,
            recast_delay: -1,
            minlevel: 1,
            maxlevel: 255,
            ..Default::default()
        };
        let lists = BotSpellLists {
            spells: vec![entry],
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
                (c::SPELL_TYPE_ENGAGED_PRIORITY, 1),
                (c::SPELL_TYPE_AGGRO_CHECK, 0),
            ] {
                b.spell_ai.set_type_setting(cat, t::SLOW, v);
            }
            b.spell_ai.start_autocast(0, 11_000);
        }
        let order = s.bot_spell_types_prioritized(bot, priority::ENGAGED);
        assert!(
            order
                .iter()
                .any(|o| o.spell_type == t::SLOW && o.priority == 1)
        );
        // no target: nothing
        assert!(!s.bot_ai_engaged_cast_check(bot));
        s.entity.npcs.get_mut(&bot).unwrap().combat.target = Some(npc);
        assert!(s.bot_ai_engaged_cast_check(bot));
        assert_eq!(
            s.entity.npcs[&bot]
                .mob
                .casting
                .active
                .as_ref()
                .map(|c| c.spell.id),
            Some(970)
        );
        // the timer was disabled for the cast (and not restarted: the check restarts it only when it is off
        // after the pass, which it is, so it runs again after a random delay)
        let ai = &s.entity.npcs[&bot].bot.as_deref().unwrap().spell_ai;
        assert!(ai.autocast_enabled);
    }

    /// bot.cpp:2491: only a moving bard that is not held or passive, with the think timer due, checks idle casts.
    #[tokio::test]
    async fn a_moving_bard_checks_idle_casts() {
        let (mut s, bot, _, _) = world().await;
        let due = std::cell::Cell::new(0);
        let go = |s: &mut crate::Server| {
            s.bot_try_bard_movement_casts(bot, || {
                due.set(due.get() + 1);
                true
            })
        };
        assert!(!go(&mut s), "a warrior");
        {
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            n.class_ = 8;
            n.moving = true;
            n.bot.as_deref_mut().unwrap().orders.hold = false;
            n.bot.as_deref_mut().unwrap().stance = crate::bot::stance::BALANCED;
        }
        assert!(go(&mut s));
        assert_eq!(due.get(), 1);
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .orders
            .hold = true;
        assert!(!go(&mut s), "held");
        let n = s.entity.npcs.get_mut(&bot).unwrap();
        n.bot.as_deref_mut().unwrap().orders.hold = false;
        n.bot.as_deref_mut().unwrap().stance = crate::bot::stance::PASSIVE;
        assert!(!go(&mut s), "passive");
        assert_eq!(
            due.get(),
            1,
            "the timer is not checked when a condition before it fails"
        );
    }
}
