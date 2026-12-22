//! The bot's cast entry points: `Bot::AIDoSpellCast` (botspellsai.cpp:567), `Bot::CastSpell` / `DoCastSpell`
//! (bot.cpp:5900, 6064) and the interrupt, on the NPC cast path (`npc_spells.rs`).

use crate::Server;
use crate::timer::current_time64;

/// `CastingSlot::Gem2`: the slot the spell AI casts from (`AI_Bot_Event_SpellCastFinished` runs for it).
pub const AI_SLOT: u32 = 1;
/// `CastingSlot::Item`: an item click
pub const ITEM_SLOT: u32 = 22;

impl Server {
    /// `IsBotNonSpellFighter`: a Warrior, Monk, Rogue or Berserker (a Bard is a spell caster).
    fn bot_is_non_spell_fighter(class: u8) -> bool {
        matches!(class, 1 | 7 | 9 | 16)
    }

    /// Starts the cast of `spell_id` on `target` as `Mob::CastSpell` does for an NPC: the begin cast to those near, the
    /// cast timer (`cast_ms`), the mana it will use (-1 the spell's own), the `slot` and the list entry. False when the
    /// bot is casting already or the spell or target is not valid.
    #[allow(clippy::too_many_arguments)]
    fn bot_begin_cast(
        &mut self,
        bot: u16,
        spell_id: u16,
        target: u16,
        slot: u32,
        cast_ms: u32,
        mana_cost: i32,
        ai_index: usize,
        resist_adjust: i32,
    ) -> bool {
        let Some(entry) = self.spells.get(spell_id).cloned() else {
            return false;
        };
        // a resurrection is cast at a corpse, which is no mob of a spell's caster or target kind here
        if self.spell_mob(target).is_none() && !self.entity.corpses.contains_key(&target) {
            return false;
        }
        let Some(n) = self.entity.npcs.get_mut(&bot) else {
            return false;
        };
        if n.mob.casting.is_casting() || n.current_hp <= 0 || n.p_depop {
            return false;
        }
        let mana = if mana_cost < 0 {
            i64::from(entry.formula.mana)
        } else {
            i64::from(mana_cost)
        };
        let mut cast = crate::spells::Cast::npc(
            entry.clone(),
            target,
            cast_ms.max(1),
            ai_index,
            resist_adjust,
        );
        cast.slot = slot;
        cast.mana = mana.clamp(0, n.mob.mana.max(0)) as u32;
        cast.origin = n.position;
        n.mob.casting.active = Some(cast);
        let begin = eq_rof2::structs::emu::BeginCast_Struct {
            caster_id: bot,
            spell_id: entry.id,
            cast_time: cast_ms,
        };
        self.entity.queue_close_clients(
            bot,
            false,
            self.rules.i("Range:BeginCast") as f32,
            eq_rof2::ops::OP_BeginCast,
            eq_rof2::pod::bytes(&begin),
        );
        true
    }

    /// `Bot::AIDoSpellCast(i, tar, mana_cost)`: the AI casts entry `i` of its list on `tar`. Returns the time (ms) the
    /// spell may be cast again by the AI's reckoning (`oDontDoAgainBefore`) when the cast started.
    pub fn bot_ai_do_spell_cast(
        &mut self,
        bot: u16,
        i: usize,
        tar: u16,
        mana_cost: i32,
    ) -> Option<u64> {
        let (entry, class, engaged, has_mana) = {
            let n = self.entity.npcs.get(&bot)?;
            let e = n
                .bot
                .as_deref()?
                .spell_ai
                .lists
                .as_ref()?
                .spells
                .get(i)?
                .clone();
            (e, n.mob.class_, n.is_engaged(), n.mob.mana)
        };
        let spell = self.spells.get(entry.spellid)?.clone();
        // -1 is no mana cost, -2 instant cast (no mana)
        let cost = match mana_cost {
            -1 => i64::from(spell.formula.mana),
            -2 => 0,
            c => i64::from(c),
        };
        // Allow bots to cast buff spells even if they are out of mana
        if self.rules.b("Bots:FinishBuffing")
            && cost > has_mana
            && !engaged
            && super::types::is_buff(entry.r#type as u16)
            && let Some(n) = self.entity.npcs.get_mut(&bot)
        {
            n.mob.mana = cost;
        }
        let mana_now = self.entity.npcs.get(&bot).map_or(0, |n| n.mob.mana);
        let mut started = false;
        if self.bot_is_valid_spell_range(bot, entry.spellid, tar)
            && (i64::from(mana_cost) <= mana_now || Self::bot_is_non_spell_fighter(class))
        {
            if let Some(b) = self
                .entity
                .npcs
                .get_mut(&bot)
                .and_then(|n| n.bot.as_deref_mut())
            {
                b.spell_ai.casting_index = Some(i);
            }
            started = self.bot_begin_cast(
                bot,
                entry.spellid,
                tar,
                AI_SLOT,
                spell.formula.cast_time,
                if entry.manacost == -2 { 0 } else { mana_cost },
                i,
                entry.resist_adjust,
            );
            // IsCasting() && IsSitting(): Stand()
            if started
                && let Some(n) = self.entity.npcs.get_mut(&bot)
                && n.appearance == 1
            {
                n.appearance = crate::npc::EA_STANDING;
            }
        }
        // if the spell wasn't cast, any extra mana given to the bot is taken back
        if !started && let Some(n) = self.entity.npcs.get_mut(&bot) {
            n.mob.mana = has_mana;
        }
        // DoCastSpell's oSpellWillFinish
        started.then(|| {
            current_time64()
                + u64::from(if spell.formula.recast_time > 20000 {
                    10000
                } else {
                    spell.formula.recast_time
                })
        })
    }

    /// `Bot::CastSpell` + `Bot::DoCastSpell` (bot.cpp:5900, 6064): the checks of a bot that is told to cast (a
    /// commanded cast), then the cast. A Bard casts at once (`cast_time` 0); -1 is the spell's own cast time.
    pub fn bot_cast_spell(
        &mut self,
        bot: u16,
        spell_id: u16,
        target: u16,
        slot: u32,
        cast_time: i32,
        mana_cost: i32,
    ) -> bool {
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            return false;
        };
        let Some(z) = self.zone.as_ref() else {
            return false;
        };
        let (class, pos, casting_same, casting) = {
            let Some(n) = self.entity.npcs.get(&bot) else {
                return false;
            };
            (
                n.mob.class_,
                n.position,
                n.mob
                    .casting
                    .active
                    .as_ref()
                    .is_some_and(|c| c.spell.id == spell_id),
                n.mob.casting.is_casting(),
            )
        };
        if crate::blocked_spells::is_spell_blocked(
            &z.blocked_spells,
            u32::from(spell_id),
            [pos[0], pos[1], pos[2]],
        ) {
            return false;
        }
        // casting_spell_id == spell_id: ZeroCastingVars
        if casting_same && let Some(n) = self.entity.npcs.get_mut(&bot) {
            n.mob.casting.active = None;
        }
        let casting = casting && !casting_same;
        let disc = self.rules.f().is_discipline(spell.id, &spell.formula);
        let (stunned, mezzed, aura, silenced, amnesiad) = {
            let Some(n) = self.entity.npcs.get(&bot) else {
                return false;
            };
            let b = &n.mob.buffs;
            (
                n.combat.stun.is_active(),
                b.mezzed,
                b.divine_aura,
                b.silenced,
                b.amnesiac,
            )
        };
        if class != 8
            && (casting
                || ((stunned || mezzed || aura) && !spell.cast_not_standing)
                || (silenced && !disc)
                || (amnesiad && disc))
        {
            if casting {
                self.interrupt_active_spell(bot);
            }
            return false;
        }
        let can_combat = self.zone.as_ref().is_some_and(|z| z.can_combat);
        if !spell.is_beneficial() && !can_combat {
            return false;
        }
        if aura {
            // InterruptSpell(SPELL_FIZZLE)
            return false;
        }
        // CheckFizzle (bot.cpp:5956): `Mob::CheckFizzle` is true and Bot does not override it, so a bot never fizzles
        let ms = if class == 8 {
            0
        } else if cast_time < 0 {
            spell.formula.cast_time
        } else {
            cast_time as u32
        };
        self.bot_begin_cast(bot, spell_id, target, slot, ms, mana_cost, usize::MAX, 0)
    }

    /// `Mob::InterruptSpell` of a bot: the cast stops, the AI's autocast timer restarts for a failed cast.
    pub fn bot_interrupt_spell(&mut self, bot: u16) {
        self.interrupt_active_spell(bot);
    }
}

impl Server {
    /// `Bot::AttemptForcedCastSpell(tar, spell_id, is_disc)` (bot.cpp:11461): a commanded cast of one spell or
    /// discipline, with the checks and the owner messages of `^cast`.
    pub fn bot_attempt_forced_cast_spell(
        &mut self,
        bot: u16,
        tar: Option<u16>,
        spell_id: u16,
        is_disc: bool,
    ) -> bool {
        use crate::bot::commands::chat;
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            return false;
        };
        let tar = match tar {
            Some(t) if !(spell.formula.target_type == 6 && t != bot) => t,
            _ => bot,
        };
        let spell_is = |s: &Self, name: &str| s.bot_spell_is(name, spell_id);
        let has_pet = self.pet_of(bot).is_some();
        if spell_is(self, "is_charm_spell") || (spell_is(self, "is_pet_spell") && has_pet) {
            return false;
        }
        const SE_REVIVE: i32 = 81;
        if spell.formula.effect_id.contains(&SE_REVIVE)
            && !self
                .entity
                .corpses
                .get(&tar)
                .is_some_and(|c| c.player.is_some())
        {
            return false;
        }
        let owner = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner);
        let target_name = self.bot_clean_name(tar);
        if spell.is_beneficial() {
            let tar_owner = self.pet_owner_of(tar);
            let of_client_bot = |s: &Self, id: u16| {
                s.entity.clients.contains_key(&id)
                    || s.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some())
            };
            let in_group = |s: &Self, id: u16| {
                owner.is_some_and(|o| s.bot_is_in_group_or_raid(o, Some(id), true))
            };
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
        let name = self.bot_clean_name(bot);
        if !spell.is_beneficial()
            && !(owner.is_some_and(|o| self.is_attack_allowed(o, tar))
                && self.is_attack_allowed(bot, tar))
        {
            if let Some(o) = owner {
                self.bot_msg(
                    o,
                    chat::YELLOW,
                    &format!("{name} says, 'I cannot attack [{target_name}]'."),
                );
            }
            return false;
        }
        if !is_disc && !self.bot_check_spell_recast_timer(bot, spell_id) {
            return false;
        }
        let group = crate::quest_spell_preds::is_group(&spell);
        if !self.bot_is_in_group_or_raid(bot, Some(tar), true)
            && (!self.rules.b("Bots:EnableBotTGB") || (group && !Self::tgb_compatible(&spell)))
        {
            return false;
        }
        let has_los = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .is_some_and(|b| b.spell_ai.has_los);
        if !has_los && !self.do_los_checks(bot, tar) {
            return false;
        }
        if !self.bot_cast_checks(bot, spell_id, Some(tar), u16::MAX, false, false) {
            if let Some(o) = owner {
                self.bot_msg(
                    o,
                    chat::RED,
                    &format!("{name} says, 'Ability failed to cast. This could be due to any number of things: range, mana, line of sight, immune, target type, etc.'"),
                );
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
                "Interrupting {current}. I have been commanded to try to cast {} on {target_name}.",
                spell.name
            );
            self.bot_raid_group_say(bot, &text);
            self.bot_interrupt_spell(bot);
        }
        if !self.bot_cast_spell(bot, spell_id, tar, 0, -1, -1) {
            return false;
        }
        let who = if tar == bot {
            "myself".to_string()
        } else {
            target_name
        };
        self.bot_raid_group_say(bot, &format!("Casting {} on {who}.", spell.name));
        let now = crate::timer::current_time64();
        let timer_id = spell.extra.ints.endur_timer_index as u32;
        if !is_disc {
            let mut duration = 0i32;
            if let (Some(c), Some(x)) = (self.spell_mob(bot), self.spell_mob(tar)) {
                duration = self.rules.f().calc_buff_duration(
                    &self.rules.formula,
                    spell.id,
                    &spell.formula,
                    &x,
                    &c,
                    0,
                );
                // GetActSpellDuration
                duration =
                    self.rules
                        .f()
                        .act_spell_duration(&c, spell.id, &spell.formula, duration);
            }
            let duration = duration.max(0) as u32;
            if let Some(b) = self
                .entity
                .npcs
                .get_mut(&bot)
                .and_then(|n| n.bot.as_deref_mut())
            {
                b.spell_ai.timers.set_spell_recast_timer(
                    spell_id,
                    timer_id,
                    spell.formula.recast_time,
                    spell.formula.recovery_time,
                    duration,
                    now,
                );
            }
        } else if spell.formula.recast_time > 0 {
            let reduce = self.focus_effect(bot, crate::spell_mods::FocusKind::ReduceRecast, &spell);
            let secs = (spell.formula.recast_time as i32 / 1000 - reduce).max(0) as u32;
            if let Some(b) = self
                .entity
                .npcs
                .get_mut(&bot)
                .and_then(|n| n.bot.as_deref_mut())
            {
                b.spell_ai.timers.set_disc_reuse_timer(
                    spell_id,
                    timer_id,
                    spell.formula.recast_time,
                    spell.formula.recovery_time,
                    secs * 1000,
                    now,
                );
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::bot::spells::casting::tests::world;
    use crate::bot::spells::list::{BotSpell, BotSpellLists};
    use crate::spell_effects::tests::spell;

    /// bot.cpp:5900-6060: a commanded cast starts a cast (with the spell's own cast time for -1), a second one while
    /// casting is refused, an interrupt ends it; a silenced bot does not cast.
    #[tokio::test]
    async fn a_commanded_cast_starts_and_is_interrupted() {
        let (mut s, bot, npc, _) = world().await;
        s.zone.as_mut().unwrap().can_combat = true;
        let mut sp = spell(950, 0, -20, 0, true);
        sp.formula.cast_time = 3000;
        sp.formula.mana = 10;
        s.spells.insert_for_test(sp);
        s.entity.mob_mut(bot).unwrap().mana = 100;
        assert!(s.bot_cast_spell(bot, 950, npc, 0, -1, -1));
        let c = s.entity.npcs[&bot].mob.casting.active.as_ref().unwrap();
        assert_eq!((c.spell.id, c.mana, c.slot), (950, 10, 0));
        // a cast of another spell while casting is refused
        assert!(!s.bot_cast_spell(bot, 951, npc, 0, -1, -1));
        s.bot_interrupt_spell(bot);
        assert!(s.entity.npcs[&bot].mob.casting.active.is_none());
        s.entity.npcs.get_mut(&bot).unwrap().mob.buffs.silenced = true;
        assert!(!s.bot_cast_spell(bot, 950, npc, 0, -1, -1));
    }

    /// botspellsai.cpp:2679: a finished AI cast sets the entry's recast (its own delay, or the spell's) and the
    /// autocast timer to the recovery (at least the trigger); a failed one the fail recast.
    #[test]
    fn the_ai_cast_event_sets_the_recast_and_the_timer() {
        let mut ai = crate::bot::spells::state::BotSpellAi {
            autocast_trigger: 500,
            ..Default::default()
        };
        let mut l = BotSpellLists::default();
        l.spells.push(BotSpell {
            spellid: 1,
            recast_delay: 5,
            ..Default::default()
        });
        l.spells.push(BotSpell {
            spellid: 2,
            recast_delay: -1,
            ..Default::default()
        });
        l.spell_var.fail_recast = 7000;
        ai.lists = Some(l);
        ai.casting_index = Some(0);
        ai.event_cast_finished(true, 100, 9000, 1000);
        assert_eq!(ai.lists.as_ref().unwrap().spells[0].time_cancast, 6000);
        assert_eq!(
            (ai.autocast_at, ai.autocast_enabled, ai.casting_index),
            (1500, true, None)
        );
        ai.casting_index = Some(1);
        ai.event_cast_finished(true, 800, 9000, 1000);
        assert_eq!(ai.lists.as_ref().unwrap().spells[1].time_cancast, 10000);
        assert_eq!(ai.autocast_at, 1800);
        ai.event_cast_finished(false, 0, 0, 2000);
        assert_eq!(ai.autocast_at, 9000);
        assert!(!ai.autocast_due(8999) && ai.autocast_due(9000));
    }

    /// bot.cpp:11461-11570: a commanded cast of a nuke at an NPC starts the cast, interrupts the one before and
    /// sets the spell's recast timer; a charm spell and a recast that has not run out are refused.
    #[tokio::test]
    async fn a_forced_cast_checks_casts_and_sets_the_recast() {
        let (mut s, bot, npc, _) = world().await;
        s.zone.as_mut().unwrap().can_combat = true;
        crate::timer::set_for_test(11_000);
        s.entity.mob_mut(bot).unwrap().mana = 100;
        let mut nuke = spell(955, 0, -50, 0, true);
        nuke.range = 1000.0;
        nuke.formula.mana = 10;
        nuke.formula.target_type = 5;
        nuke.formula.recast_time = 6000;
        s.spells.insert_for_test(nuke);
        let mut charm = spell(956, 22, 0, 0, true);
        charm.range = 1000.0;
        s.spells.insert_for_test(charm);
        assert!(!s.bot_attempt_forced_cast_spell(bot, Some(npc), 956, false));
        assert!(s.bot_attempt_forced_cast_spell(bot, Some(npc), 955, false));
        assert_eq!(
            s.entity.npcs[&bot]
                .mob
                .casting
                .active
                .as_ref()
                .map(|c| c.spell.id),
            Some(955)
        );
        // finished: the timer holds it for the recast time
        s.entity.npcs.get_mut(&bot).unwrap().mob.casting.active = None;
        assert!(!s.bot_attempt_forced_cast_spell(bot, Some(npc), 955, false));
        // no target at all and a self spell go to the bot itself
        assert!(!s.bot_attempt_forced_cast_spell(bot, None, 957, false));
    }
}
