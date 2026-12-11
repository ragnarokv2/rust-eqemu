//! A bot clicking a worn item (zone/bot.cpp:9398 `GetClickItem`, 9476 `DoItemClick`; the item parts of
//! `Mob::CastedSpellFinished`, spells.cpp:2851 and 7335 `GetItemSlotToConsumeCharge`): `^itemuse`'s engine.
//!
//! shortcut: the charge a click uses is taken from the worn item in memory only (`BotDatabase::SaveItemBySlot`
//! comes with the bot inventory, B4), and an augment's click (a bot's worn items carry none) is not looked for.

use super::WornItem;
use crate::Server;
use crate::bot::spells::cast::ITEM_SLOT;
use eq_db_repos::latin1_decode;

/// `MAG_EPIC_1_0`
const MAG_EPIC_1_0: u32 = 28034;

fn item_name(item: &eq_rof2::structs::emu::ItemData) -> String {
    latin1_decode(&crate::pod::cstr(&{ item.Name }))
}

impl Server {
    /// `Bot::GetClickItem(slot_id)`: the worn item of the slot when the bot may click it; the owner is told why not.
    pub fn bot_get_click_item(&mut self, bot: u16, slot: i16) -> Option<WornItem> {
        let n = self.entity.npcs.get(&bot)?;
        let level = n.level;
        let w = n
            .bot
            .as_deref()?
            .worn
            .iter()
            .find(|w| w.slot == slot)?
            .clone();
        let name = item_name(&w.item);
        let (id, effect, req, level2) = (
            { w.item.ID },
            { w.item.Click.Effect },
            { w.item.ReqLevel },
            { w.item.Click.Level2 },
        );
        let say = |s: &mut Self, text: String| s.bot_owner_message(bot, &text);
        if id == MAG_EPIC_1_0 && !self.rules.b("Bots:CanClickMageEpicV1") {
            say(
                self,
                format!("{name} is currently disabled for bots to click."),
            );
            return None;
        }
        if effect <= 0 {
            say(self, format!("{name} does not have a clickable effect."));
            return None;
        }
        if !self.spells.is_valid(effect as u32) {
            say(
                self,
                format!("{name} does not have a valid clickable effect."),
            );
            return None;
        }
        if req > level {
            say(
                self,
                format!("I am below the level requirement of {req} for {name}."),
            );
            return None;
        }
        if level2 > level {
            say(self, format!("I must be level {level2} to use {name}."));
            return None;
        }
        if w.charges == 0 {
            say(self, format!("{name} is out of charges."));
            return None;
        }
        Some(w)
    }

    /// `Bot::DoItemClick(item, slot_id)`: the click casts the item's spell at the owner's target (else the bot).
    pub fn bot_do_item_click(
        &mut self,
        bot: u16,
        item: &eq_rof2::structs::emu::ItemData,
        slot: i16,
    ) {
        let Some(owner) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner)
        else {
            return;
        };
        let tar = self
            .entity
            .clients
            .get(&owner)
            .and_then(|c| c.combat.target)
            .filter(|&t| self.entity.mob_ref(t).is_some())
            .unwrap_or(bot);
        if !self.do_los_checks(bot, tar) {
            return;
        }
        if self
            .entity
            .npcs
            .get(&bot)
            .is_some_and(|n| n.mob.casting.is_casting())
        {
            self.bot_interrupt_spell(bot);
        }
        let effect = { item.Click.Effect } as u16;
        let spell_name = self
            .spells
            .get(effect)
            .map(|s| s.name.clone())
            .unwrap_or_default();
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.is_using_item_click = true;
            b.item_click_slot = slot;
        }
        let target_name = self.bot_clean_name(tar);
        self.bot_raid_group_say(
            bot,
            &format!("Attempting to cast [{spell_name}] on {target_name}."),
        );
        let invisible_ok = self
            .spells
            .get(effect)
            .is_some_and(|s| s.cast_not_standing || s.sneak);
        if !invisible_ok {
            self.common_break_invisible(bot);
        }
        // a Bard's click goes through `DoBardCastingFromItemClick`, which for a bot is the same cast (the song it
        // would stop is a client's; `Bot::DoCastSpell` makes a bard's cast time 0)
        if !self.bot_cast_spell(bot, effect, tar, ITEM_SLOT, { item.CastTime } as i32, 0) {
            let name = item_name(item);
            self.bot_owner_message(
                bot,
                &format!("Casting failed for {name}. This could be due to zone restrictions, target restrictions or other limiting factors."),
            );
        }
    }

    /// `Mob::GetItemSlotToConsumeCharge(spell_id, slot)` for a bot: the slot when the item there gives a charge for
    /// this click (a limited item that still has charges); a missing item is told to the owner.
    fn bot_item_slot_to_consume_charge(
        &mut self,
        bot: u16,
        spell_id: u16,
        slot: i16,
    ) -> Option<i16> {
        let w = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.worn.iter().find(|w| w.slot == slot))
            .cloned();
        let Some(w) = w.filter(|w| {
            w.item.ItemClass == 0
                && { w.item.Click.Effect } == i32::from(spell_id)
                && w.charges != 0
        }) else {
            let name = self.bot_clean_name(bot);
            if let Some(o) = self
                .entity
                .npcs
                .get(&bot)
                .and_then(|n| n.bot.as_deref())
                .and_then(|b| b.owner)
            {
                self.bot_msg(
                    o,
                    crate::bot::commands::chat::RED,
                    &format!("Casting Error: Active casting item not found in inventory slot {slot} for {name}"),
                );
            }
            return None;
        };
        ({ w.item.MaxCharges } > -1).then_some(slot)
    }

    /// The item parts of a finished click (`CastedSpellFinished`): a landed cast uses a charge and starts the item's
    /// reuse timer. A cast that did not land leaves the click flag set, as upstream does.
    pub(crate) fn bot_item_click_finished(&mut self, bot: u16, ok: bool, spell_id: u16) {
        let Some(slot) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map(|b| b.item_click_slot)
        else {
            return;
        };
        if !ok {
            return;
        }
        let consume = self.bot_item_slot_to_consume_charge(bot, spell_id, slot);
        let now = crate::timer::current_time();
        let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        else {
            return;
        };
        if let Some(c) = consume
            && let Some(w) = b.worn.iter_mut().find(|w| w.slot == c)
        {
            w.charges = w.charges.wrapping_sub(1);
        }
        if let Some(w) = b.worn.iter().find(|w| w.slot == slot).cloned() {
            b.spell_ai.timers.set_item_reuse_timer(
                { w.item.ID },
                { w.item.RecastDelay } as i32,
                { w.item.RecastType },
                0,
                now,
            );
            b.is_using_item_click = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::casting::tests::world;
    use crate::spell_effects::tests::spell;
    use std::sync::Arc;

    /// bot.cpp:9398-9560, spells.cpp:2851: a click needs a valid clickable effect, the levels and a charge; it casts the
    /// item's spell on the owner's target, and the landed cast uses a charge and starts the reuse timer.
    #[tokio::test]
    async fn a_bot_clicks_a_worn_item() {
        let (mut s, bot, npc, _) = world().await;
        s.zone.as_mut().unwrap().can_combat = true;
        crate::timer::set_for_test(11_000);
        s.spells.insert_for_test(spell(7001, 0, -10, 0, true));
        s.entity.mob_mut(bot).unwrap().mana = 100;
        let mut item: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        item.ID = 12345;
        item.Click.Effect = 7001;
        item.MaxCharges = 5;
        item.RecastDelay = 30;
        item.RecastType = -1;
        let worn = |s: &mut Server, i: eq_rof2::structs::emu::ItemData, charges: i16| {
            let b = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap();
            b.worn.retain(|w| w.slot != 12);
            b.worn.push(WornItem {
                inst: None,
                slot: 12,
                item: Arc::new(i),
                color: 0,
                charges,
            });
        };
        worn(&mut s, item, 0);
        assert!(s.bot_get_click_item(bot, 12).is_none(), "out of charges");
        assert!(
            s.bot_get_click_item(bot, 13).is_none(),
            "no item, no message"
        );
        worn(&mut s, item, 3);
        let w = s.bot_get_click_item(bot, 12).expect("clickable");
        s.entity
            .clients
            .values_mut()
            .for_each(|c| c.combat.target = Some(npc));
        s.bot_do_item_click(bot, &w.item, 12);
        let c = s.entity.npcs[&bot].mob.casting.active.as_ref().unwrap();
        assert_eq!((c.spell.id, c.slot), (7001, ITEM_SLOT));
        s.bot_item_click_finished(bot, true, 7001);
        let b = s.entity.npcs[&bot].bot.as_deref().unwrap();
        assert_eq!(b.worn.iter().find(|w| w.slot == 12).unwrap().charges, 2);
        assert!(!b.is_using_item_click);
        assert!(
            !s.entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap()
                .spell_ai
                .timers
                .check_item_reuse_timer(12345, -1, 11_000),
            "the reuse timer runs"
        );
    }
}
