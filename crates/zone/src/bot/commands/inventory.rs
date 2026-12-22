//! `^inventory`, `^inventorylist` and `^inventoryremove` (zone/bot_commands/bot_inventory.cpp).
//!

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::{Sep, is_number, to_int};
use crate::inventory::possessions_slot_name;

/// `EQ::invslot::EQUIPMENT_END`
const EQUIPMENT_END: u32 = 22;
/// `MERCHANT_BUSY` (zone/string_ids.h:259)
const MERCHANT_BUSY: u32 = 1143;

impl Server {
    /// `bot_command_inventory` (bot_inventory.cpp:20)
    pub(crate) async fn bot_command_inventory(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_inventory", &sep.a(0), "inventory") {
            return;
        }
        self.bot_send_subcommands(
            id,
            "bot inventory",
            &[
                "inventorygive",
                "inventorylist",
                "inventoryremove",
                "inventorywindow",
            ],
        )
        .await;
    }

    /// `bot_command_inventory_list` (bot_inventory.cpp:94)
    pub(crate) async fn bot_command_inventory_list(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_inventory_list", &sep.a(0), "inventorylist") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "Usage: {} ([actionable: target | byname] ([actionable_name]))",
                    sep.a(0)
                ),
            );
            return;
        }
        let name = sep.a(2);
        let (t, sbl) =
            self.bot_populate_sbl(id, &sep.a(1), abm::TARGET | abm::BY_NAME, Some(&name), 0);
        if t == AbType::None {
            return;
        }
        let bot = sbl[0];
        let mut inventory_count = 0u32;
        let mut is_2h_weapon = false;
        for slot in 0..=EQUIPMENT_END as i16 {
            if slot == crate::inventory_profile::invslot::slotSecondary && is_2h_weapon {
                continue;
            }
            let Some(inst) = self.bot_worn_instance(bot, slot) else {
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!("Slot {slot} ({}) | Empty", possessions_slot_name(slot)),
                );
                continue;
            };
            if slot == crate::inventory_profile::invslot::slotPrimary
                && matches!(inst.item.ItemType, 1 | 4 | 35)
            {
                is_2h_weapon = true;
            }
            let link = crate::inventory::item_link_inst(&inst);
            let remove = self
                .silent_link(&format!("^inventoryremove {slot}"), "Remove")
                .await;
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "Slot {slot} ({}) | {link} | {remove}",
                    possessions_slot_name(slot)
                ),
            );
            inventory_count += 1;
        }
        let bot_id = self.entity.npcs[&bot]
            .bot
            .as_deref()
            .map_or(0, |b| b.bot_id);
        // BotDatabase::QueryInventoryCount
        let database_count = self
            .db
            .raw(&format!(
                "SELECT COUNT(*) FROM `{}` WHERE `bot_id` = {bot_id}",
                self.db.t("bot_inventories")
            ))
            .await
            .first()
            .and_then(|r| r.first())
            .map_or(0, |c| {
                to_int(&eq_db_repos::latin1_decode(
                    c.as_deref().unwrap_or_default(),
                )) as u32
            });
        if inventory_count != database_count {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "Inventory-database item count mismatch, inventory has {inventory_count} item{} and the database has {database_count} item{}.",
                    if inventory_count != 1 { "s" } else { "" },
                    if database_count != 1 { "s" } else { "" }
                ),
            );
        }
    }

    /// `bot_command_inventory_remove` (bot_inventory.cpp:190)
    pub(crate) async fn bot_command_inventory_remove(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(
            id,
            "bot_command_inventory_remove",
            &sep.a(0),
            "inventoryremove",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "Usage: {} [Slot ID: 0-22] ([actionable: target | byname] ([actionable_name]))",
                    sep.a(0)
                ),
            );
            return;
        }
        let busy = self.tradeskills.objects.contains_key(&id)
            || self
                .entity
                .clients
                .get(&id)
                .is_some_and(|c| c.trade.phase == crate::trade::TradePhase::Trading);
        if busy {
            if let Some(c) = self.cl(id) {
                c.message_string(chat::TELL, MERCHANT_BUSY);
            }
            return;
        }
        let name = sep.a(3);
        let (t, sbl) =
            self.bot_populate_sbl(id, &sep.a(2), abm::TARGET | abm::BY_NAME, Some(&name), 0);
        if t == AbType::None {
            return;
        }
        let bot = sbl[0];
        if !is_number(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, "Slot ID must be a number.");
            return;
        }
        // Strings::ToUnsignedInt, then a uint16
        let slot = to_int(&sep.a(1)) as u16;
        if u32::from(slot) > EQUIPMENT_END {
            self.bot_msg(id, chat::WHITE, "Valid slots are 0 to 22.");
            return;
        }
        let Some(inst) = self.bot_worn_instance(bot, slot as i16) else {
            // slotShoulders, slotArms, slotHands, slotLegs, slotFeet
            let verb = if matches!(slot, 6 | 7 | 12 | 18 | 19) {
                "are"
            } else {
                "is"
            };
            self.bot_owner_message(
                bot,
                &format!(
                    "My {} (Slot {slot}) {verb} already unequipped.",
                    possessions_slot_name(slot as i16)
                ),
            );
            return;
        };
        let link = crate::inventory::item_link_inst(&inst);
        let lore = |s: &Self, item: &eq_rof2::structs::emu::ItemData| {
            s.entity
                .clients
                .get(&id)
                .is_some_and(|c| crate::inventory::check_lore_conflict(&c.items.inv, item))
        };
        let conflict = lore(self, &inst.item)
            || (0..crate::inventory_profile::invaug::SOCKET_COUNT)
                .any(|m| inst.augment(m as u8).is_some_and(|a| lore(self, &a.item)));
        if conflict {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "You cannot pick up {link} because it is a lore item you already possess."
                ),
            );
            return;
        }
        // Guard: the player's row is written before the bot's goes, so a stop in between loses
        // nothing; the client hears of the item once it is the player's alone
        let bot_id = self.bot_id_of_entity(bot);
        let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        let pushed = self.push_item_on_cursor(id, inst.clone(), false).await;
        if !pushed
            || !self.store_cursor(id).await
            || !crate::bot::db::delete_item_by_slot(&self.db, bot_id, slot as u32).await
        {
            if let Some(c) = self.cl(id) {
                c.items.inv.cursor.pop_back();
            }
            self.inv_save(id, crate::inventory::Save::Cursor).await;
            self.bot_msg(id, chat::WHITE, "The item could not be taken from the bot.");
            return;
        }
        if let Some(c) = self.entity.clients.get(&id)
            && let Some(held) = c.items.inv.cursor.back().cloned()
        {
            self.send_item_packet(
                id,
                crate::inventory_profile::invslot::slotCursor,
                &held,
                crate::inventory::packet_type::LIMBO,
            );
        }
        if matches!(
            slot as i16,
            crate::inventory_profile::invslot::slotRange
                | crate::inventory_profile::invslot::slotAmmo
        ) && let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            // SetBotRangedSetting(false)
            b.base_settings.ranged = false;
        }
        self.bot_remove_item_by_slot(bot, slot as i16).await;
        self.bot_remove_equip_item(bot, slot as i16);
        let text = self
            .bot_commands
            .owner_opts
            .get(&(cid, 1))
            .copied()
            .unwrap_or(false);
        self.bot_calc_bot_stats(bot, text);
        self.bot_owner_message(
            bot,
            &format!(
                "I have unequipped {link} from my {} (Slot {slot}).",
                possessions_slot_name(slot as i16)
            ),
        );
        self.bot_item_event(bot, crate::quest::Event::UnequipItemBot, &inst, slot as i16);
    }

    /// `bot_command_inventory_give` (bot_inventory.cpp:36): the item on the cursor goes to the bot (to the slot
    /// asked for, else the first it fits).
    pub(crate) async fn bot_command_inventory_give(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_inventory_give", &sep.a(0), "inventorygive") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "Usage: {} ([actionable: target | byname] ([actionable_name])) [optional: slot ID]",
                    sep.a(0)
                ),
            );
            return;
        }
        let mut ab_arg = 1;
        let mut slot_arg = 1;
        let mut chosen_slot: i16 = -1;
        let byname = sep.a(ab_arg) == "byname";
        if byname {
            slot_arg = ab_arg + 2;
        }
        if is_number(&sep.a(slot_arg)) {
            chosen_slot = to_int(&sep.a(slot_arg)) as i16;
            if !(0..=EQUIPMENT_END as i16).contains(&chosen_slot) {
                self.bot_msg(id, chat::YELLOW, "Please enter a valid inventory slot.");
                return;
            }
            if !byname {
                ab_arg += 1;
            }
        }
        let name = sep.a(ab_arg + 1);
        let (t, sbl) = self.bot_populate_sbl(
            id,
            &sep.a(ab_arg),
            abm::TARGET | abm::BY_NAME,
            Some(&name),
            0,
        );
        if t == AbType::None {
            return;
        }
        let bot = sbl[0];
        self.bot_finish_trade(
            bot,
            id,
            crate::bot::trade::BotTradeType::ClientNoDropNoTrade,
            chosen_slot,
        )
        .await;
    }
}
