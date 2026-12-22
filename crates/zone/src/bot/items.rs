//! The items a bot wears, in memory: `Bot::GetBotItem`, `GetBotItems`, `GetBotItemSlots`, `GetBotItemBySlot`,
//! `CountBotItem`, `HasBotItem`, `CheckLoreConflict`, `BotAddEquipItem`, `BotRemoveEquipItem`, `EquipBot` and
//! `ChangeBotRangedWeapons` (zone/bot.cpp). `BotState::worn` is the bot's `m_inv`: what the C++ reads from
//! `bot_inventories` (which every change writes first) is read from it.

use std::collections::BTreeMap;

use super::{WornItem, db};
use crate::Server;
use crate::inventory_profile::invslot;
use crate::item_instance::ItemInstance;

/// `INVALID_INDEX`
const INVALID_INDEX: i16 = -1;

impl Server {
    fn bot_state_worn(&self, bot: u16) -> &[WornItem] {
        self.entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map_or(&[], |b| b.worn.as_slice())
    }

    /// `Bot::GetBotItem(slot_id)`: the item worn in the slot.
    pub(crate) fn bot_item(&self, bot: u16, slot: i16) -> Option<&WornItem> {
        self.bot_state_worn(bot).iter().find(|w| w.slot == slot)
    }

    /// `Bot::GetBotItems(inv)`: everything the bot wears, by slot.
    #[allow(dead_code)] // the Lua `Bot` API (AddBotItem, RemoveBotItem, CountBotItem) and EquipBot at load: no caller here yet
    pub(crate) fn bot_items(&self, bot: u16) -> Vec<WornItem> {
        let mut v = self.bot_state_worn(bot).to_vec();
        v.sort_by_key(|w| w.slot);
        v
    }

    /// `Bot::GetBotItemSlots()`: slot to item id.
    #[allow(dead_code)] // the Lua `Bot` API (AddBotItem, RemoveBotItem, CountBotItem) and EquipBot at load: no caller here yet
    pub(crate) fn bot_item_slots(&self, bot: u16) -> BTreeMap<u16, u32> {
        self.bot_state_worn(bot)
            .iter()
            .map(|w| (w.slot as u16, w.item.ID))
            .collect()
    }

    /// `Bot::GetBotItemBySlot(slot_id)`: the item id in the slot, 0 for none (or a bot with no id).
    pub(crate) fn bot_item_by_slot(&self, bot: u16, slot: i16) -> u32 {
        self.bot_item(bot, slot).map_or(0, |w| w.item.ID)
    }

    /// `Bot::CountBotItem(item_id)`: the equipment slots that hold the item.
    #[allow(dead_code)] // the Lua `Bot` API (AddBotItem, RemoveBotItem, CountBotItem) and EquipBot at load: no caller here yet
    pub(crate) fn bot_count_item(&self, bot: u16, item_id: u32) -> u32 {
        self.bot_state_worn(bot)
            .iter()
            .filter(|w| (invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END).contains(&w.slot))
            .filter(|w| w.item.ID == item_id)
            .count() as u32
    }

    /// `Bot::HasBotItem(item_id)`: the first equipment slot that holds the item, `INVALID_INDEX` (-1) for none.
    pub(crate) fn bot_has_item(&self, bot: u16, item_id: u32) -> i16 {
        self.bot_state_worn(bot)
            .iter()
            .filter(|w| (invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END).contains(&w.slot))
            .filter(|w| w.item.ID == item_id)
            .map(|w| w.slot)
            .min()
            .unwrap_or(INVALID_INDEX)
    }

    /// `Bot::CheckLoreConflict(item)`: a lore item (or one of a lore group) that the bot wears already.
    pub(crate) fn bot_check_lore_conflict(
        &self,
        bot: u16,
        item: &eq_rof2::structs::emu::ItemData,
    ) -> bool {
        if item.LoreFlag == 0 || item.LoreGroup == 0 {
            return false;
        }
        let worn = self.bot_state_worn(bot);
        if item.LoreGroup == -1 {
            // standard lore items: look at what is worn
            return worn.iter().any(|w| w.item.ID == item.ID);
        }
        worn.iter().any(|w| w.item.LoreGroup == item.LoreGroup)
    }

    /// `Bot::BotAddEquipItem(slot_id, item_id)`: the item goes to the NPC equipment only for a slot that shows (a
    /// material slot: the wear change), and the light is worked out again. The item bonuses and the light read the
    /// bot's inventory (`Npc::item_source`).
    pub(crate) fn bot_add_equip_item(&mut self, bot: u16, slot: i16, item_id: u32) {
        if item_id == 0 {
            return;
        }
        let Some(item) = self.items.source.get_item(item_id) else {
            return;
        };
        let material = crate::inventory_profile::InventoryProfile::calc_material_from_slot(slot);
        if material != 255 {
            if let Some(e) = self
                .entity
                .npcs
                .get_mut(&bot)
                .and_then(|n| n.equipment.get_mut(slot as usize))
            {
                *e = Some(item);
            }
            self.send_mob_wear_change(bot, material, None);
        }
        self.npc_update_light(bot);
    }

    /// `Bot::BotRemoveEquipItem(slot_id)`: the slot's equipment goes (a chest also shows the arms again).
    pub(crate) fn bot_remove_equip_item(&mut self, bot: u16, slot: i16) {
        let material = crate::inventory_profile::InventoryProfile::calc_material_from_slot(slot);
        if material != 255 {
            if let Some(e) = self
                .entity
                .npcs
                .get_mut(&bot)
                .and_then(|n| n.equipment.get_mut(slot as usize))
            {
                *e = None;
            }
            self.send_mob_wear_change(bot, material, None);
            // textures::armorChest, armorArms
            if material == 1 {
                self.send_mob_wear_change(bot, 2, None);
            }
        }
        self.npc_update_light(bot);
    }

    pub(crate) fn bot_id_of_entity(&self, bot: u16) -> u32 {
        self.entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map_or(0, |b| b.bot_id)
    }

    /// The instance of a `bot_inventories` row (`BotDatabase::LoadItems`): charges, color, attunement, custom data,
    /// ornamentation and augments.
    pub(crate) fn bot_instance_from_row(
        &mut self,
        item: &std::sync::Arc<eq_rof2::structs::emu::ItemData>,
        r: &eq_db_repos::tables::bot_inventories::BotInventories,
    ) -> ItemInstance {
        let augs = [
            r.augment_1,
            r.augment_2,
            r.augment_3,
            r.augment_4,
            r.augment_5,
            r.augment_6,
        ];
        let aug_items: Vec<_> = augs.iter().map(|&a| self.get_item(a)).collect();
        let serials = &mut self.items.serials;
        let charges = if r.inst_charges == i16::MAX as u16 {
            -1
        } else {
            r.inst_charges as i16
        };
        let mut inst = ItemInstance::create_base(item.clone(), charges, serials);
        for (i, a) in aug_items.into_iter().enumerate() {
            if let Some(a) = a {
                inst.put_augment(i as u8, ItemInstance::create_base(a, 0, serials));
            }
        }
        inst.color = r.inst_color;
        inst.attuned = r.inst_no_drop != 0;
        inst.ornament_icon = r.ornament_icon;
        inst.ornament_idfile = r.ornament_id_file;
        inst.ornament_hero_model = r.ornament_hero_model as u32;
        inst.set_custom_data_string(&r.inst_custom_data);
        inst
    }

    /// `m_inv.PutItem(slot, inst)`: the slot holds the instance's item (an older one is replaced).
    pub(crate) fn bot_put_item(&mut self, bot: u16, slot: i16, inst: &ItemInstance) {
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.worn.retain(|w| w.slot != slot);
            b.worn.push(WornItem {
                slot,
                item: inst.item.clone(),
                color: inst.color,
                inst: Some(std::sync::Arc::new(inst.clone())),
                // LoadItems: no charges of a stackable item is one
                charges: if inst.charges == 0 && inst.item.Stackable != 0 {
                    1
                } else {
                    inst.charges
                },
            });
        }
    }

    /// The instance the bot holds in the slot (`m_inv[slot]`): the one it was loaded or given with, else a plain
    /// one of the worn item.
    pub(crate) fn bot_worn_instance(&mut self, bot: u16, slot: i16) -> Option<ItemInstance> {
        let w = self.bot_item(bot, slot)?.clone();
        if let Some(i) = w.inst {
            // the charges the bot holds now (an arrow spent from the stack, an item click)
            let mut inst = (*i).clone();
            inst.charges = w.charges;
            return Some(inst);
        }
        let serials = &mut self.items.serials;
        let mut inst = ItemInstance::create_base(w.item, -1, serials);
        inst.color = w.color;
        Some(inst)
    }

    /// `Bot::BotTradeAddItem(inst, slot_id, save_to_database)`: saved first when asked (and put in the bot's
    /// inventory), then put on.
    #[allow(dead_code)] // the Lua `Bot` API (AddBotItem, RemoveBotItem, CountBotItem) and EquipBot at load: no caller here yet
    pub(crate) async fn bot_trade_add_item(
        &mut self,
        bot: u16,
        inst: &ItemInstance,
        slot: i16,
        save_to_database: bool,
    ) {
        if save_to_database {
            let bot_id = self.bot_id_of_entity(bot);
            if !db::save_item_by_slot(&self.db, bot_id, slot as u32, Some(inst)).await {
                return;
            }
            self.bot_put_item(bot, slot, inst);
        }
        self.bot_add_equip_item(bot, slot, inst.id());
    }

    /// `database.CreateItem(item_id, charges, augments..., attuned)`: None for an unknown item.
    fn bot_create_item(
        &mut self,
        item_id: u32,
        charges: i16,
        attuned: bool,
        augs: [u32; 6],
    ) -> Option<ItemInstance> {
        let item = self.get_item(item_id)?;
        let aug_items: Vec<_> = augs.iter().map(|&a| self.get_item(a)).collect();
        let serials = &mut self.items.serials;
        let mut inst = ItemInstance::create_base(item, charges, serials);
        for (i, a) in aug_items.into_iter().enumerate() {
            if let Some(a) = a {
                inst.put_augment(i as u8, ItemInstance::create_base(a, 0, serials));
            }
        }
        inst.attuned = attuned;
        Some(inst)
    }

    /// `Bot::AddBotItem(slot_id, item_id, charges, attuned, augments)`: the item is saved in the slot and put on.
    #[allow(dead_code)] // the Lua `Bot` API (AddBotItem, RemoveBotItem, CountBotItem) and EquipBot at load: no caller here yet
    pub(crate) async fn bot_add_item(
        &mut self,
        bot: u16,
        slot: i16,
        item_id: u32,
        charges: i16,
        attuned: bool,
        augs: [u32; 6],
    ) {
        let Some(inst) = self.bot_create_item(item_id, charges, attuned, augs) else {
            crate::log!(
                Error,
                "Bot:AddItem Invalid Item data: ID [{item_id}] Charges [{charges}] Aug1 [{}] Aug2 [{}] Aug3 [{}] Aug4 [{}] Aug5 [{}] Aug6 [{}] Attuned [{attuned}]",
                augs[0],
                augs[1],
                augs[2],
                augs[3],
                augs[4],
                augs[5]
            );
            return;
        };
        let bot_id = self.bot_id_of_entity(bot);
        if !db::save_item_by_slot(&self.db, bot_id, slot as u32, Some(&inst)).await {
            let name = self.bot_clean_name(bot);
            crate::log!(
                Error,
                "Failed to save item by slot to slot [{slot}] for [{name}]."
            );
            return;
        }
        self.bot_put_item(bot, slot, &inst);
        self.bot_add_equip_item(bot, slot, item_id);
    }

    /// `Bot::RemoveBotItemBySlot(slot_id)`: the row and the inventory slot go, the light is worked out again.
    pub(crate) async fn bot_remove_item_by_slot(&mut self, bot: u16, slot: i16) {
        let bot_id = self.bot_id_of_entity(bot);
        if bot_id == 0 {
            return;
        }
        db::delete_item_by_slot(&self.db, bot_id, slot as u32).await;
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.worn.retain(|w| w.slot != slot);
        }
        self.npc_update_light(bot);
    }

    /// `Bot::RemoveBotItem(item_id)`: the first slot that holds the item is emptied and taken off, and the
    /// stats are worked out again.
    #[allow(dead_code)] // the Lua `Bot` API (AddBotItem, RemoveBotItem, CountBotItem) and EquipBot at load: no caller here yet
    pub(crate) async fn bot_remove_item(&mut self, bot: u16, item_id: u32) {
        let slot = self.bot_has_item(bot, item_id);
        if slot == INVALID_INDEX {
            return;
        }
        self.bot_remove_item_by_slot(bot, slot).await;
        self.bot_remove_equip_item(bot, slot);
        let owner = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner);
        let text = owner
            .and_then(|o| self.entity.clients.get(&o))
            .and_then(|c| {
                self.bot_commands
                    .owner_opts
                    .get(&(c.character_id, 1))
                    .copied()
            })
            .unwrap_or(false);
        self.bot_calc_bot_stats(bot, text);
    }

    /// `Bot::EquipBot()`: everything the bot wears is put on (`BotTradeAddItem(inst, slot, false)`).
    #[allow(dead_code)] // the Lua `Bot` API (AddBotItem, RemoveBotItem, CountBotItem) and EquipBot at load: no caller here yet
    pub(crate) fn bot_equip(&mut self, bot: u16) {
        for w in self.bot_items(bot) {
            if (invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END).contains(&w.slot) {
                self.bot_add_equip_item(bot, w.slot, w.item.ID);
            }
        }
    }

    /// `Bot::ChangeBotRangedWeapons(is_ranged)`: the melee weapons on, or off for the bow and the ammo.
    /// (`SetAttackTimer` is the AI's: the attack timers read the equipment when they swing.)
    pub(crate) fn bot_change_ranged_weapons(&mut self, bot: u16, is_ranged: bool) {
        if !is_ranged {
            let (p, s) = (
                self.bot_item_by_slot(bot, invslot::slotPrimary),
                self.bot_item_by_slot(bot, invslot::slotSecondary),
            );
            self.bot_add_equip_item(bot, invslot::slotPrimary, p);
            self.bot_add_equip_item(bot, invslot::slotSecondary, s);
            self.bot_raid_group_say(bot, "My blade is ready");
        } else {
            self.bot_remove_equip_item(bot, invslot::slotPrimary);
            self.bot_remove_equip_item(bot, invslot::slotSecondary);
            let (a, r) = (
                self.bot_item_by_slot(bot, invslot::slotAmmo),
                self.bot_item_by_slot(bot, invslot::slotRange),
            );
            self.bot_add_equip_item(bot, invslot::slotAmmo, a);
            self.bot_add_equip_item(bot, invslot::slotSecondary, r);
            self.bot_raid_group_say(bot, "My blades are sheathed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::casting::tests::world;
    use crate::bot::trade::BotTradeType;
    use crate::item_data::DbItems;

    fn item(id: u32, slots: u32, ty: u8) -> eq_rof2::structs::emu::ItemData {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.Slots = slots;
        d.ItemType = ty;
        d.Classes = 0xFFFF;
        d.Races = 0xFFFF;
        d.NoDrop = 1;
        d
    }

    async fn gear() -> (Server, u16, u16) {
        let (mut s, bot, _npc, owner) = world().await;
        let mut src = DbItems::default();
        // a 1H sword, a shield, a 2H sword, a lore ring
        src.insert(item(5001, 1 << invslot::slotPrimary, 0));
        src.insert(item(5002, 1 << invslot::slotSecondary, 8));
        src.insert(item(5003, 1 << invslot::slotPrimary, 1));
        let mut ring = item(5004, 1 << 15, 10);
        ring.LoreFlag = 1;
        ring.LoreGroup = -1;
        src.insert(ring);
        s.items.source = Box::new(src);
        s.load_items(vec![5001, 5002, 5003, 5004]).await;
        (s, bot, owner)
    }

    /// Puts the item on the client's cursor and gives it with `^inventorygive`.
    async fn give(s: &mut Server, bot: u16, owner: u16, id: u32, slot: i16) {
        let item = s.get_item(id).unwrap();
        let inst = ItemInstance::create_base(item, 0, &mut s.items.serials);
        s.cl(owner)
            .unwrap()
            .items
            .inv
            .put_item(invslot::slotCursor, inst);
        s.bot_finish_trade(bot, owner, BotTradeType::ClientNoDropNoTrade, slot)
            .await;
    }

    /// bot.cpp:4266-4890: an item from the cursor goes to the first slot it fits; a shield takes the secondary;
    /// a two handed weapon replaces both and sends them back to the owner; a lore item the bot has is refused.
    #[tokio::test]
    async fn the_cursor_goes_to_the_bot_and_what_it_replaces_comes_back() {
        let (mut s, bot, owner) = gear().await;
        give(&mut s, bot, owner, 5001, -1).await;
        assert_eq!(s.bot_item_by_slot(bot, invslot::slotPrimary), 5001);
        assert!(
            s.cl(owner)
                .unwrap()
                .items
                .inv
                .get(invslot::slotCursor)
                .is_none()
        );
        assert_eq!(
            s.entity.npcs[&bot].equipment[invslot::slotPrimary as usize]
                .as_ref()
                .map(|i| i.ID),
            Some(5001)
        );
        give(&mut s, bot, owner, 5002, -1).await;
        assert_eq!(s.bot_item_by_slot(bot, invslot::slotSecondary), 5002);
        assert_eq!(s.bot_has_item(bot, 5002), invslot::slotSecondary);
        assert_eq!(s.bot_count_item(bot, 5001), 1);
        assert_eq!(s.bot_item_slots(bot).len(), 2);
        // the 2H weapon replaces the sword and the shield
        give(&mut s, bot, owner, 5003, -1).await;
        assert_eq!(s.bot_item_by_slot(bot, invslot::slotPrimary), 5003);
        assert_eq!(s.bot_item_by_slot(bot, invslot::slotSecondary), 0);
        let inv = &s.cl(owner).unwrap().items.inv;
        assert!(inv.has_item(5001, 0, !0) != -1 && inv.has_item(5002, 0, !0) != -1);
        // a lore ring: taken once, refused the second time
        give(&mut s, bot, owner, 5004, -1).await;
        assert_eq!(s.bot_has_item(bot, 5004), 15);
        // bot.cpp:4059: equipment[] holds only a slot that shows (a ring does not); the inventory is what the item
        // bonuses and the light are made from
        let n = &s.entity.npcs[&bot];
        assert!(n.equipment[15].is_none());
        assert_eq!(n.item_source()[15].as_ref().map(|i| i.ID), Some(5004));
        assert_eq!(
            n.item_source()[invslot::slotPrimary as usize]
                .as_ref()
                .map(|i| i.ID),
            Some(5003)
        );
        let ring = s.get_item(5004).unwrap();
        assert!(s.bot_check_lore_conflict(bot, &ring));
        give(&mut s, bot, owner, 5004, -1).await;
        assert_eq!(s.bot_count_item(bot, 5004), 1);
        // the sword goes to a slot of the asker's choosing when it fits there
        give(&mut s, bot, owner, 5001, invslot::slotSecondary).await;
        assert_eq!(s.bot_item_by_slot(bot, invslot::slotSecondary), 0);
    }

    /// bot.cpp:4376 `trade_event_exists`: with a `global_bot.lua` that has `event_trade`, an item the bot cannot
    /// take (here a lore ring it already wears) goes to the script, with the item in `e.trade`, and is not
    /// returned to the owner (the script gives the owner a sword to show it ran).
    #[tokio::test]
    async fn a_bot_script_takes_the_item_the_bot_refuses() {
        let (mut s, bot, owner) = gear().await;
        give(&mut s, bot, owner, 5004, -1).await;
        assert_eq!(s.bot_has_item(bot, 5004), 15);
        let dir = std::env::temp_dir().join(format!("zz_bottrade_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_bot.lua"),
            "function event_trade(e) if e.trade.item1:GetID() == 5004 then e.other:SummonItem(5001) end end",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        give(&mut s, bot, owner, 5004, -1).await;
        s.quest_flush().await;
        let c = s.cl(owner).unwrap();
        assert!(
            c.items.inv.get(invslot::slotCursor).is_none()
                || c.items.inv.has_item(5004, 0, !0) == -1
        );
        assert!(
            c.items.inv.has_item(5001, 0, !0) != -1,
            "the script ran with the item"
        );
        assert_eq!(
            c.items.inv.has_item(5004, 0, !0),
            -1,
            "the ring is not returned"
        );
        assert_eq!(s.bot_count_item(bot, 5004), 1);
        s.quests = None;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// bot.cpp:4266: a trade from the window is cancelled as upstream (the trade is `Trading`), a stranger's trade
    /// is too, and an engaged owner may not trade.
    #[tokio::test]
    async fn a_window_trade_is_cancelled_like_upstream() {
        let (mut s, bot, owner) = gear().await;
        let item = s.get_item(5001).unwrap();
        let inst = ItemInstance::create_base(item, 0, &mut s.items.serials);
        s.cl(owner)
            .unwrap()
            .items
            .inv
            .put_item(invslot::TRADE_BEGIN, inst);
        s.cl(owner).unwrap().trade = crate::trade::TradeState {
            with: Some(bot),
            phase: crate::trade::TradePhase::Trading,
            ..Default::default()
        };
        s.bot_finish_trade(bot, owner, BotTradeType::ClientNormal, -1)
            .await;
        assert_eq!(s.bot_item_by_slot(bot, invslot::slotPrimary), 0);
        // the item is back in the owner's inventory
        assert!(
            s.cl(owner)
                .unwrap()
                .items
                .inv
                .get(invslot::TRADE_BEGIN)
                .is_none()
        );
        assert!(s.cl(owner).unwrap().items.inv.has_item(5001, 0, !0) != -1);
        // engaged
        s.cl(owner).unwrap().vitals.aggro_count = 1;
        give(&mut s, bot, owner, 5001, -1).await;
        assert_eq!(s.bot_item_by_slot(bot, invslot::slotPrimary), 0);
    }

    /// A write that fails moves no item: the old row of a slot stays when the new one cannot be
    /// inserted, a row that cannot be deleted says so, and rows that cannot be read are not "none".
    #[tokio::test]
    async fn a_failed_bot_item_write_loses_and_duplicates_nothing() {
        let tables: &[(&str, &str)] = &[];
        crate::itest::with_scratch(tables, |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            for q in eq_db_repos::bot_scratch::statements(&prefix) {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            let (mut s, _bot, _npc, _owner) = world().await;
            s.items.source = {
                let mut src = DbItems::default();
                src.insert(item(5001, 1 << 13, 0));
                Box::new(src)
            };
            let inst =
                ItemInstance::create_base(s.get_item(5001).unwrap(), -1, &mut s.items.serials);
            assert!(db::save_item_by_slot(&db, 7, 13, Some(&inst)).await);
            let t = db.t("bot_inventories");
            let q = format!(
                "ALTER TABLE {t} ADD CONSTRAINT zz_bot CHECK (bot_id <> 7 OR item_id = 5001)"
            );
            assert!(db.raw_ok(&q).await.is_some());
            let mut other = item(5003, 1 << 13, 0);
            other.ID = 5003;
            let other =
                ItemInstance::create_base(std::sync::Arc::new(other), -1, &mut s.items.serials);
            assert!(!db::save_item_by_slot(&db, 7, 13, Some(&other)).await);
            let rows = db::load_item_rows(&db, 7).await.unwrap();
            assert_eq!(rows.iter().map(|r| r.item_id).collect::<Vec<_>>(), [5001]);
            let q = format!("ALTER TABLE {t} RENAME COLUMN slot_id TO gone");
            assert!(db.raw_ok(&q).await.is_some());
            assert!(!db::delete_item_by_slot(&db, 7, 13).await);
            assert!(db::load_item_rows(&db, 7).await.is_none());
        })
        .await;
    }

    /// bot_database.cpp:1075-1230 through a scratch copy of the table: the rows of a slot, the slots over the
    /// equipment refused, a replaced slot, the colors, deletion by bot id.
    #[tokio::test]
    async fn the_item_rows_of_a_bot() {
        let tables: &[(&str, &str)] = &[];
        crate::itest::with_scratch(tables, |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            for q in eq_db_repos::bot_scratch::statements(&prefix) {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            let (mut s, _bot, _npc, _owner) = world().await;
            s.db = db.clone();
            s.items.source = {
                let mut src = DbItems::default();
                src.insert(item(5001, 1 << 13, 0));
                src.insert(item(5002, 1 << 14, 8));
                Box::new(src)
            };
            s.load_items(vec![5001, 5002]).await;
            let mut inst =
                ItemInstance::create_base(s.get_item(5001).unwrap(), -1, &mut s.items.serials);
            inst.color = 0x112233;
            inst.attuned = true;
            let aug = ItemInstance::create_base(s.get_item(5002).unwrap(), 0, &mut s.items.serials);
            inst.put_augment(1, aug);
            assert!(!db::save_item_by_slot(&db, 0, 13, Some(&inst)).await);
            assert!(!db::save_item_by_slot(&db, 7, 23, Some(&inst)).await);
            assert!(db::save_item_by_slot(&db, 7, 13, None).await);
            assert!(db::save_item_by_slot(&db, 7, 13, Some(&inst)).await);
            assert!(
                db::save_item_by_slot(&db, 7, 13, Some(&inst)).await,
                "a slot is replaced"
            );
            assert!(db::save_item_by_slot(&db, 7, 14, Some(&inst)).await);
            assert!(db::save_item_by_slot(&db, 8, 13, Some(&inst)).await);
            // (found, item id): the id is left at 0 for no row
            let slot_item = |bot: u32, slot: u32| {
                let db = &db;
                async move {
                    let mut id = 0;
                    db::load_item_by_slot(db, bot, slot, &mut id)
                        .await
                        .then_some(id)
                }
            };
            assert_eq!(slot_item(7, 13).await, Some(5001));
            assert_eq!(slot_item(7, 3).await, Some(0));
            assert_eq!(slot_item(7, 23).await, None);
            let mut slots = std::collections::BTreeMap::new();
            assert!(db::load_item_slots(&db, 7, &mut slots).await);
            assert_eq!(
                slots.into_iter().collect::<Vec<_>>(),
                vec![(13, 5001), (14, 5001)]
            );
            // the row has the charges of an unlimited item, the color, the attunement and the augment
            let rows = db::load_item_rows(&db, 7).await.unwrap();
            assert_eq!(rows.len(), 2);
            assert_eq!(
                (
                    rows[0].inst_charges,
                    rows[0].inst_color,
                    rows[0].inst_no_drop,
                    rows[0].augment_2
                ),
                (i16::MAX as u16, 0x112233, 1, 5002)
            );
            // colors: one slot, then the armor slots (-2), a bad slot refused
            assert!(db::save_equipment_color(&db, 7, 13, 0x445566).await);
            assert!(!db::save_equipment_color(&db, 7, 40, 1).await);
            assert!(!db::save_equipment_color(&db, 0, 13, 1).await);
            assert_eq!(
                db::load_item_rows(&db, 7).await.unwrap()[0].inst_color,
                0x445566
            );
            assert!(db::delete_item_by_slot(&db, 7, 13).await);
            assert!(!db::delete_item_by_slot(&db, 7, 23).await);
            assert_eq!(slot_item(7, 13).await, Some(0));
            assert_eq!(
                slot_item(8, 13).await,
                Some(5001),
                "another bot's slot is not touched"
            );
            // the bot loads its instance back from a row
            let item = s.get_item(5001).unwrap();
            let row = db::load_item_rows(&db, 8).await.unwrap().remove(0);
            let back = s.bot_instance_from_row(&item, &row);
            assert_eq!(
                (back.charges, back.color, back.attuned),
                (-1, 0x112233, true)
            );
            assert_eq!(back.augment_item_id(1), 5002);
        })
        .await;
    }

    /// bot.cpp:6326 (`CalcBonuses`): the bot's item bonuses carry `CalcHeroicBonuses` (heroic STA 45: 450 hit points and
    /// 45 / 20 regen at a multiplier of 1).
    #[tokio::test]
    async fn the_items_of_a_bot_carry_their_heroic_bonuses() {
        let (mut s, bot, owner) = gear().await;
        let mut heroic = item(5005, 1 << invslot::slotPrimary, 0);
        heroic.HeroicSta = 45;
        let mut src = DbItems::default();
        src.insert(heroic);
        s.items.source = Box::new(src);
        s.load_items(vec![5005]).await;
        give(&mut s, bot, owner, 5005, invslot::slotPrimary).await;
        s.refresh_npc_item_bonuses();
        let b = s.entity.npcs[&bot].item_bonuses.clone().expect("bonuses");
        assert_eq!(b.heroic_max_hp, 450);
        assert_eq!(b.heroic_hp_regen, 2);
    }

    /// `^inventoryremove`: the player's row is written before the bot's goes, and a bot row that
    /// cannot go takes the item back off the cursor.
    #[tokio::test]
    async fn an_item_leaves_the_bot_only_after_the_player_has_it() {
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        crate::itest::with_scratch(&[("inventory", "")], |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            for q in eq_db_repos::bot_scratch::statements(&prefix) {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            let (mut s, bot, owner) = gear().await;
            give(&mut s, bot, owner, 5001, -1).await;
            s.db = db.clone();
            s.writer = crate::writer::DbWriter::new(db.clone());
            s.rules.set("Bots:Enabled", "true");
            s.bot_commands = crate::bot::commands::BotCommands::built_in();
            s.bot_commands.loaded = true;
            let c = s.cl(owner).unwrap();
            c.items.loaded = true;
            c.combat.target = Some(bot);
            let inst =
                ItemInstance::create_base(s.get_item(5001).unwrap(), -1, &mut s.items.serials);
            assert!(db::save_item_by_slot(&db, 7, 13, Some(&inst)).await);
            let (worn, inv) = (db.t("bot_inventories"), db.t("inventory"));
            let held = format!("SELECT item_id FROM {inv} WHERE item_id = 5001");
            let q = format!(
                "CREATE TRIGGER {prefix}zz_bot BEFORE DELETE ON {worn} FOR EACH ROW SIGNAL SQLSTATE '45000'"
            );
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
            s.bot_command_dispatch(owner, b"^inventoryremove 13").await;
            s.writer.flush(42).await;
            assert!(s.cl(owner).unwrap().items.inv.cursor.is_empty());
            assert!(db.raw(&held).await.is_empty());
            assert_eq!(s.bot_item_by_slot(bot, invslot::slotPrimary), 5001);

            // the player's row cannot be written: the bot keeps the item
            assert!(db.raw_ok(&format!("DROP TRIGGER {prefix}zz_bot")).await.is_some());
            let q = format!(
                "CREATE TRIGGER {prefix}zz_inv BEFORE INSERT ON {inv} FOR EACH ROW SIGNAL SQLSTATE '45000'"
            );
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
            s.bot_command_dispatch(owner, b"^inventoryremove 13").await;
            s.writer.flush(42).await;
            assert!(s.cl(owner).unwrap().items.inv.cursor.is_empty());
            assert!(db.raw(&held).await.is_empty());
            assert_eq!(s.bot_item_by_slot(bot, invslot::slotPrimary), 5001);
            assert!(db.raw_ok(&format!("DROP TRIGGER {prefix}zz_inv")).await.is_some());

            // the bot's row may go only once the player's is there
            let q = format!(
                "CREATE TRIGGER {prefix}zz_bot BEFORE DELETE ON {worn} FOR EACH ROW IF NOT EXISTS ({held}) THEN SIGNAL SQLSTATE '45000'; END IF"
            );
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
            s.bot_command_dispatch(owner, b"^inventoryremove 13").await;
            s.writer.flush(42).await;
            assert_eq!(s.bot_item_by_slot(bot, invslot::slotPrimary), 0);
            assert_eq!(db.raw(&held).await.len(), 1);
            assert_eq!(s.cl(owner).unwrap().items.inv.cursor.len(), 1);
        })
        .await;
    }
}
