//! A bot clicks an item it wears: `Bot::TryItemClick`, `Bot::GetClickItem`, `Bot::DoItemClick` (zone/bot.cpp:9366-9520)
//! and what a finished item cast does to a bot (spells.cpp:1739-1779, 2851-2859: `GetItemSlotToConsumeCharge`, the
//! charge used and saved, `SetItemReuseTimer`).
//!
//! shortcuts: a bard's click (`DoBardCastingFromItemClick`) is the ordinary cast with no cast time (the song in the
//! middle is not stopped, an instant item does not skip the cast); the item race, class and deity check of an instant
//! click is the client's (`CheckItemRaceClassDietyRestrictionsOnCast` is not called for a bot's cast).

use super::db;
use crate::Server;
use crate::item_instance::ItemInstance;

/// `MAG_EPIC_1_0` (bot.h:37)
const MAG_EPIC_1_0: u32 = 28034;
/// `CastingSlot::Item`
const CASTING_SLOT_ITEM: u32 = 22;
/// `Chat::Red`
const RED: u32 = 13;

fn item_name(i: &eq_rof2::structs::emu::ItemData) -> String {
    eq_db_repos::latin1_decode(&crate::pod::cstr(&{ i.Name }))
}

impl Server {
    /// `Bot::GetClickItem(slot_id)`: the item in the slot when it can be clicked, else the owner is told why.
    pub(crate) fn bot_get_click_item(&mut self, bot: u16, slot: i16) -> Option<ItemInstance> {
        let w = self.bot_item(bot, slot)?.clone();
        let item = w.item.clone();
        let name = item_name(&item);
        let level = self.entity.npcs.get(&bot)?.level;
        if item.ID == MAG_EPIC_1_0 && !self.rules.b("Bots:CanClickMageEpicV1") {
            self.bot_owner_message(
                bot,
                &format!("{name} is currently disabled for bots to click."),
            );
            return None;
        }
        if item.Click.Effect <= 0 {
            self.bot_owner_message(bot, &format!("{name} does not have a clickable effect."));
            return None;
        }
        if self.spells.get(item.Click.Effect as u16).is_none() {
            self.bot_owner_message(
                bot,
                &format!("{name} does not have a valid clickable effect."),
            );
            return None;
        }
        if item.ReqLevel > level {
            self.bot_owner_message(
                bot,
                &format!(
                    "I am below the level requirement of {} for {name}.",
                    item.ReqLevel
                ),
            );
            return None;
        }
        if item.Click.Level2 > level {
            self.bot_owner_message(
                bot,
                &format!("I must be level {} to use {name}.", item.Click.Level2),
            );
            return None;
        }
        if w.charges == 0 {
            self.bot_owner_message(bot, &format!("{name} is out of charges."));
            return None;
        }
        self.bot_worn_instance(bot, slot)
    }

    /// `Bot::TryItemClick(slot_id)`
    pub(crate) fn bot_try_item_click(&mut self, bot: u16, slot: i16) {
        if self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            // (a slot whose row is unknown is not written: a spent charge would put the row back)
            .filter(|b| !b.closed_slots.contains(&slot))
            .and_then(|b| b.owner)
            .is_none()
        {
            return;
        }
        let Some(inst) = self.bot_get_click_item(bot, slot) else {
            return;
        };
        let item = inst.item.clone();
        let now = crate::timer::current_time64();
        let remaining = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
            .and_then(|b| {
                let t = &mut b.spell_ai.timers;
                (!t.check_item_reuse_timer(item.ID, item.RecastType, now))
                    .then(|| t.get_item_reuse_remaining_time(item.ID, item.RecastType, now))
            });
        if let Some(ms) = remaining {
            self.bot_owner_message(
                bot,
                &format!(
                    "I can use this item in {}.",
                    crate::strings::seconds_to_time(i64::from(ms / 1000))
                ),
            );
            return;
        }
        self.bot_do_item_click(bot, &item, slot);
    }

    /// `Bot::DoItemClick(item, slot_id)`: the click is cast on the owner's target (the bot itself without one).
    fn bot_do_item_click(
        &mut self,
        bot: u16,
        item: &std::sync::Arc<eq_rof2::structs::emu::ItemData>,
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
        let tar = self.cmd_target(owner).unwrap_or(bot);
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
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.process.using_item_click = true;
        }
        let effect = item.Click.Effect as u16;
        let Some(spell) = self.spells.get(effect).cloned() else {
            return;
        };
        let tar_name = self.bot_clean_name(tar);
        self.bot_raid_group_say(
            bot,
            &format!("Attempting to cast [{}] on {tar_name}.", spell.name),
        );
        // IsCastWhileInvisibleSpell
        if !(spell.cast_not_standing || spell.sneak) {
            self.common_break_invisible(bot);
        }
        if !self.bot_cast_spell(bot, effect, tar, CASTING_SLOT_ITEM, item.CastTime as i32, 0) {
            let name = item_name(item);
            if let Some(o) = self.entity.clients.get_mut(&owner) {
                o.message(
                    RED,
                    &format!("Casting failed for {name}. This could be due to zone restrictions, target restrictions or other limiting factors."),
                );
            }
            return;
        }
        if let Some(c) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.mob.casting.active.as_mut())
        {
            c.item_slot = slot;
        }
    }

    /// `Mob::GetItemSlotToConsumeCharge(spell_id, inventory_slot)` of a bot: the slot to take a charge from, -1 for
    /// none (an item with unlimited charges, or a click from an augment). An item that is not there is reported to
    /// the owner (`Casting Error`) and the cast interrupted.
    pub(crate) fn bot_item_slot_to_consume_charge(
        &mut self,
        bot: u16,
        spell_id: u16,
        slot: i16,
    ) -> i16 {
        let found = self.bot_item(bot, slot).cloned().map(|w| {
            let from_aug = w.inst.as_ref().is_some_and(|i| {
                (0..6).any(|a| {
                    i.augment(a)
                        .is_some_and(|g| g.item.Click.Effect == i32::from(spell_id))
                })
            });
            (w, from_aug)
        });
        if let Some((w, from_aug)) = found
            // item->IsClassCommon() && Click.Effect == spell_id && GetCharges() || fromaug
            && (from_aug
                || (w.item.ItemClass == 0 && w.item.Click.Effect == i32::from(spell_id) && w.charges != 0))
        {
            // a click from an augment never destroys its parent
            return if !from_aug && w.item.MaxCharges > -1 {
                slot
            } else {
                -1
            };
        }
        let name = self.bot_name_of(bot);
        if let Some(o) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner)
            && let Some(c) = self.entity.clients.get_mut(&o)
        {
            c.message(
                RED,
                &format!("Casting Error: Active casting item not found in inventory slot {slot} for {name}"),
            );
        }
        self.bot_interrupt_spell(bot);
        -1
    }

    /// What `Mob::CastedSpellFinished` does for a bot's finished item click (spells.cpp:1757-1779, 2851-2859): a
    /// charge is taken from the item (and saved), then the item's reuse timer starts. `charge_slot` is what
    /// `bot_item_slot_to_consume_charge` gave before the spell landed.
    pub(crate) async fn bot_item_click_finished(&mut self, bot: u16, slot: i16, charge_slot: i16) {
        if charge_slot >= 0 {
            let took = self
                .entity
                .npcs
                .get_mut(&bot)
                .and_then(|n| n.bot.as_deref_mut())
                .and_then(|b| b.worn.iter_mut().find(|w| w.slot == charge_slot))
                .map(|w| {
                    w.charges -= 1;
                    if let Some(i) = w.inst.as_mut() {
                        std::sync::Arc::make_mut(i).charges = w.charges;
                    }
                    (w.inst.clone(), w.item.ID)
                });
            let name = self.bot_name_of(bot);
            match took {
                Some((inst, id)) => {
                    let bot_id = self.bot_id_of_entity(bot);
                    let inst = match inst {
                        Some(i) => Some((*i).clone()),
                        None => self.bot_worn_instance(bot, charge_slot),
                    };
                    if !db::save_item_by_slot(&self.db, bot_id, charge_slot as u32, inst.as_ref())
                        .await
                    {
                        // upstream's format arguments are misaligned here (the item id lands in `%s`: undefined);
                        // the message it means to give
                        if let Some(o) = self
                            .entity
                            .npcs
                            .get(&bot)
                            .and_then(|n| n.bot.as_deref())
                            .and_then(|b| b.owner)
                            && let Some(c) = self.entity.clients.get_mut(&o)
                        {
                            c.message(
                                RED,
                                &format!(
                                    "{name} says, 'Failed to save item [{id}] slot [{charge_slot}] for [{name}]."
                                ),
                            );
                        }
                        return;
                    }
                }
                None => {
                    if let Some(c) = self
                        .entity
                        .npcs
                        .get(&bot)
                        .and_then(|n| n.bot.as_deref())
                        .and_then(|b| b.owner)
                        .and_then(|o| self.entity.clients.get_mut(&o))
                    {
                        c.message(
                            RED,
                            &format!("{name} says, 'Failed to update item charges."),
                        );
                    }
                }
            }
        }
        // `GetIsUsingItemClick() && slot == Item`: the reuse timer of the item
        let item = self.bot_item(bot, slot).map(|w| w.item.clone());
        let using = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .is_some_and(|b| b.process.using_item_click);
        if using && let Some(item) = item {
            let now = crate::timer::current_time64();
            if let Some(b) = self
                .entity
                .npcs
                .get_mut(&bot)
                .and_then(|n| n.bot.as_deref_mut())
            {
                b.spell_ai.timers.set_item_reuse_timer(
                    item.ID,
                    item.RecastDelay as i32,
                    item.RecastType,
                    0,
                    now,
                );
                b.process.using_item_click = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::bot::WornItem;
    use crate::bot::spells::casting::tests::world;
    use crate::spell_effects::tests::spell;
    use std::sync::Arc;

    fn clicky(
        effect: i32,
        level2: u8,
        req: u8,
        max_charges: i16,
    ) -> eq_rof2::structs::emu::ItemData {
        let mut i: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        i.ID = 9001;
        crate::pod::strcpy(&mut i.Name, b"Orb of Testing");
        i.Click.Effect = effect;
        i.Click.Level2 = level2;
        i.ReqLevel = req;
        i.MaxCharges = max_charges;
        i.RecastDelay = 60;
        i.RecastType = -1;
        i
    }

    fn told(s: &mut crate::Server, owner: u16) -> Vec<String> {
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.outbox
            .drain(..)
            .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
            .collect()
    }

    /// bot.cpp:9366-9520, spells.cpp:1739-1779, 2851-2859: the checks of `GetClickItem` with the owner's reasons, the
    /// cast of the click, then a charge used and saved (in memory without a database), and the reuse timer that
    /// refuses a second click.
    #[tokio::test]
    async fn a_bot_clicks_its_item() {
        let (mut s, bot, _npc, owner) = world().await;
        s.rules.set("Bots:Enabled", "true");
        s.zone.as_mut().unwrap().can_combat = true;
        crate::timer::set_for_test(20_000);
        let mut sp = spell(1234, 0, 100, 0, false);
        sp.name = "Orb Spell".into();
        sp.formula.target_type = 6;
        sp.formula.good_effect = 1;
        s.spells.insert_for_test(sp);
        s.spells.records = 2000;
        let put = |s: &mut crate::Server, item: eq_rof2::structs::emu::ItemData, charges: i16| {
            let b = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap();
            b.worn.clear();
            b.worn.push(WornItem {
                slot: 0,
                item: Arc::new(item),
                color: 0,
                inst: None,
                charges,
            });
        };
        let said =
            |s: &mut crate::Server, needle: &str| told(s, owner).iter().any(|t| t.contains(needle));
        told(&mut s, owner);

        // nothing in the slot: silent; an item with no effect, a bad effect, levels and no charges say why
        s.bot_try_item_click(bot, 5);
        assert!(told(&mut s, owner).is_empty());
        put(&mut s, clicky(0, 0, 0, 5), 5);
        s.bot_try_item_click(bot, 0);
        assert!(said(&mut s, "does not have a clickable effect."));
        put(&mut s, clicky(77, 0, 0, 5), 5);
        s.bot_try_item_click(bot, 0);
        assert!(said(&mut s, "does not have a valid clickable effect."));
        put(&mut s, clicky(1234, 0, 40, 5), 5);
        s.bot_try_item_click(bot, 0);
        assert!(said(
            &mut s,
            "I am below the level requirement of 40 for Orb of Testing."
        ));
        put(&mut s, clicky(1234, 40, 0, 5), 5);
        s.bot_try_item_click(bot, 0);
        assert!(said(&mut s, "I must be level 40 to use Orb of Testing."));
        put(&mut s, clicky(1234, 0, 0, 5), 0);
        s.bot_try_item_click(bot, 0);
        assert!(said(&mut s, "Orb of Testing is out of charges."));

        // the click: the cast starts from the item's slot and a charge is used when it lands; the save fails here
        // (no database) and upstream stops there: no reuse timer
        put(&mut s, clicky(1234, 0, 0, 5), 5);
        s.bot_try_item_click(bot, 0);
        let c = s.entity.npcs[&bot]
            .mob
            .casting
            .active
            .as_ref()
            .expect("casting");
        assert_eq!((c.spell.id, c.inv_slot()), (1234, 0));
        assert!(
            s.entity.npcs[&bot]
                .bot
                .as_deref()
                .unwrap()
                .process
                .using_item_click
        );
        told(&mut s, owner);
        s.npc_finish_cast(bot).await;
        let b = s.entity.npcs[&bot].bot.as_deref().unwrap();
        assert_eq!(b.worn[0].charges, 4);
        assert!(b.process.using_item_click);
        let t = told(&mut s, owner);
        assert!(
            t.iter()
                .any(|x| x.contains("Failed to save item [9001] slot [0]")),
            "{t:?}"
        );

        // an item with unlimited charges keeps them, and its reuse timer refuses a second click
        put(&mut s, clicky(1234, 0, 0, -1), 1);
        s.bot_try_item_click(bot, 0);
        told(&mut s, owner);
        s.npc_finish_cast(bot).await;
        let b = s.entity.npcs[&bot].bot.as_deref().unwrap();
        assert_eq!(b.worn[0].charges, 1);
        assert!(!b.process.using_item_click);
        s.bot_try_item_click(bot, 0);
        assert!(said(&mut s, "I can use this item in"));
        assert!(s.entity.npcs[&bot].mob.casting.active.is_none());
    }

    /// spells.cpp:2570-2575, bot.cpp:6188-6280: a grouped bot's click of a single target spell leaves `SpellFinished` past the
    /// refusal of a buff that did not take hold. With no buff targets (the target is outside the bot's group) nothing lands and the cast
    /// is over all the same: the mana and the item's charge are taken. Only the "GroupBuffing" hit point check gives it up: no mana,
    /// no charge.
    #[tokio::test]
    async fn a_grouped_bots_click_with_no_buff_targets_takes_its_mana_and_charge() {
        use crate::bot::spells::list::{BotSpell, BotSpellLists};
        for hp_fails in [false, true] {
            let (mut s, bot, _npc, owner) = world().await;
            s.rules.set("Bots:Enabled", "true");
            s.rules.set("Bots:GroupBuffing", "true");
            s.zone.as_mut().unwrap().can_combat = true;
            crate::timer::set_for_test(20_000);
            // a heal (a loss of hit points for the failing case: the check reads a first effect of hit points under zero)
            let mut sp = spell(1234, 0, if hp_fails { -100 } else { 100 }, 0, false);
            sp.name = "Orb Spell".into();
            sp.formula.target_type = 5;
            sp.formula.good_effect = 1;
            sp.formula.detrimental = false;
            sp.formula.buff_duration = 5;
            sp.formula.buff_duration_formula = 5;
            sp.formula.classes = [255; 16];
            sp.formula.classes[0] = 1;
            s.spells.insert_for_test(sp);
            s.spells.records = 2000;
            // the bot has a list with one entry only when the check is to fail (an item click lands once per entry)
            {
                let b = s
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .unwrap()
                    .bot
                    .as_deref_mut()
                    .unwrap();
                b.worn.clear();
                b.worn.push(WornItem {
                    slot: 0,
                    item: Arc::new(clicky(1234, 0, 0, 5)),
                    color: 0,
                    inst: None,
                    charges: 5,
                });
                b.spell_ai.lists = hp_fails.then(|| BotSpellLists {
                    spells: vec![BotSpell {
                        spellid: 1,
                        ..Default::default()
                    }],
                    ..Default::default()
                });
            }
            // the bot is in a raid group and its target, the owner, is outside the raid: `GetBuffTargets` gives nobody
            let me = s.mob_latin1_name(bot).unwrap();
            let mut raid = crate::raids::Raid::new(5, "Warbot");
            raid.members.push(crate::raids::RaidMember {
                name: me.clone(),
                group: 0,
                ..Default::default()
            });
            s.raids.raids.insert(5, raid);
            assert!(s.bot_single_spread_applies(bot, owner));
            assert!(s.bot_buff_targets(bot, Some(owner)).is_empty());
            {
                let c = s.entity.clients.get_mut(&owner).unwrap();
                c.max_hp = 1000;
                c.set_combat_hp(50);
                c.combat.target = Some(owner);
            }
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            (n.mob.mana, n.mob.max_mana) = (100, 100);
            s.bot_try_item_click(bot, 0);
            let active = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .mob
                .casting
                .active
                .as_mut();
            let active = active.expect("casting");
            // (the click costs the spell's mana as an AI cast does)
            active.ai_index = 0;
            active.mana = 10;
            s.npc_finish_cast(bot).await;
            let charges = s.entity.npcs[&bot].bot.as_deref().unwrap().worn[0].charges;
            let mana = s.entity.npcs[&bot].mob.mana;
            assert_eq!(
                (charges, mana),
                if hp_fails { (5, 100) } else { (4, 90) },
                "hp check fails: {hp_fails}"
            );
        }
    }
}
