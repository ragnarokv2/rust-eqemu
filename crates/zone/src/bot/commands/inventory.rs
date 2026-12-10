//! `^inventory`, `^inventorylist` and `^inventoryremove` (zone/bot_commands/bot_inventory.cpp).
//!
//! TODO(B4): a bot's inventory (`Bot::GetBotItem`, `m_inv`, `BotDatabase::LoadItems`) is not built yet. The
//! parsing, the checks and the messages are ported; the slots read as empty, so `^inventorylist` lists 23
//! empty slots (and the database count line when `bot_inventories` has rows), and `^inventoryremove` answers
//! that the slot is already unequipped. The item link, the lore checks and the move to the owner's
//! inventory of `^inventoryremove` come with B4.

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
        for slot in 0..=EQUIPMENT_END {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "Slot {slot} ({}) | Empty",
                    possessions_slot_name(slot as i16)
                ),
            );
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
        let inventory_count = 0u32;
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
        // TODO(B4): GetBotItem(slot) is the bot's item; with none loaded the slot is empty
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
    }
}
