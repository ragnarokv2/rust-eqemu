//! The items a bot wears, in memory: `Bot::GetBotItem`, `GetBotItems`, `GetBotItemSlots`, `GetBotItemBySlot`,
//! `CountBotItem`, `HasBotItem`, `CheckLoreConflict`, `BotAddEquipItem`, `BotRemoveEquipItem`, `EquipBot` and
//! `ChangeBotRangedWeapons` (zone/bot.cpp). `BotState::worn` is the bot's `m_inv`: what the C++ reads from
//! `bot_inventories` (which every change writes first) is read from it.

#[cfg(test)]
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
    pub(crate) fn bot_items(&self, bot: u16) -> Vec<WornItem> {
        let mut v = self.bot_state_worn(bot).to_vec();
        v.sort_by_key(|w| w.slot);
        v
    }

    /// `Bot::GetBotItemSlots()`: slot to item id.
    #[cfg(test)]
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
    #[cfg(test)]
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
        // what is worn and the augments in it (HasItem / HasItemByLoreGroup over m_worn)
        let mut worn = self.bot_state_worn(bot).iter().flat_map(|w| {
            let augments = w
                .inst
                .iter()
                .flat_map(|i| (0..6).filter_map(|s| i.augment(s)));
            std::iter::once(&*w.item).chain(augments.map(|a| &*a.item))
        });
        if item.LoreGroup == -1 {
            return worn.any(|i| i.ID == item.ID);
        }
        worn.any(|i| i.LoreGroup == item.LoreGroup)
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
        // BotDatabase::LoadItems (bot_database.cpp:1033-1039): attuned by the row, or by being worn
        let worn =
            (invslot::EQUIPMENT_BEGIN as u32..=invslot::EQUIPMENT_END as u32).contains(&r.slot_id);
        inst.attuned = r.inst_no_drop != 0 || (item.Attuneable != 0 && worn);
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

    /// zone/entity.cpp:5162: `SignalBotByBotID` in a running zone raises the bot's `EVENT_SIGNAL` with the signal.
    #[tokio::test]
    async fn a_signalled_bot_gets_event_signal() {
        let (mut s, bot, owner) = gear().await;
        let bot_id = s.entity.npcs[&bot].bot.as_ref().unwrap().bot_id;
        let dir = std::env::temp_dir().join(format!("zz_botsignal_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_bot.lua"),
            format!(
                "function event_trade(e) eq.get_entity_list():SignalBotByBotID({bot_id}, 7) end\n\
                 function event_signal(e) e.self:SetHP(e.signal) end"
            ),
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
        // a lore ring the bot already wears goes to event_trade, which signals
        give(&mut s, bot, owner, 5004, -1).await;
        give(&mut s, bot, owner, 5004, -1).await;
        s.quest_flush().await;
        assert_eq!(s.entity.npcs[&bot].current_hp, 7);
        s.quests = None;
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A stack that comes back to the owner goes to a free slot: `FindFreeSlotForTradeItem` offers a part stack of
    /// the same item, and the return is put there whole. Before, the owner's stack was destroyed (as in the C++).
    #[tokio::test]
    async fn a_returned_stack_does_not_overwrite_the_owners_part_stack() {
        let in_bag =
            crate::inventory_profile::InventoryProfile::calc_slot_id2(invslot::GENERAL_BEGIN, 0);
        for (held, window) in [
            (invslot::GENERAL_BEGIN, false),
            (in_bag, false),
            (invslot::GENERAL_BEGIN, true),
            (in_bag, true),
        ] {
            let (mut s, bot, owner) = gear().await;
            let mut src = DbItems::default();
            for id in [5010, 5011] {
                let mut arrows = item(id, 1 << invslot::slotAmmo, 27);
                arrows.Stackable = 1;
                arrows.StackSize = 100;
                src.insert(arrows);
            }
            let mut bag = item(5012, 0, 0);
            bag.ItemClass = 1;
            bag.BagSlots = 4;
            bag.BagSize = 4;
            src.insert(bag);
            s.items.source = Box::new(src);
            s.load_items(vec![5010, 5011, 5012]).await;
            let make = |s: &mut Server, id, n| {
                let item = s.get_item(id).unwrap();
                ItemInstance::create_base(item, n, &mut s.items.serials)
            };
            if held == in_bag {
                let bag = make(&mut s, 5012, 0);
                s.cl(owner)
                    .unwrap()
                    .items
                    .inv
                    .put_item(invslot::GENERAL_BEGIN, bag);
            }
            let five = make(&mut s, 5010, 5);
            s.cl(owner).unwrap().items.inv.put_item(held, five);
            let full = make(&mut s, 5010, 100);
            if window {
                // two full stacks in the window: the second has no slot on the bot and comes back
                let other = make(&mut s, 5010, 100);
                let c = s.cl(owner).unwrap();
                c.items.inv.put_item(invslot::TRADE_BEGIN, full);
                c.items.inv.put_item(invslot::TRADE_BEGIN + 1, other);
                c.trade = crate::trade::TradeState {
                    with: Some(bot),
                    phase: crate::trade::TradePhase::Accepted,
                    ..Default::default()
                };
                s.bot_finish_trade(bot, owner, BotTradeType::ClientNormal, -1)
                    .await;
            } else {
                // ^inventorygive of another kind: the arrows the bot wears come back
                s.cl(owner)
                    .unwrap()
                    .items
                    .inv
                    .put_item(invslot::slotCursor, full);
                s.bot_finish_trade(bot, owner, BotTradeType::ClientNoDropNoTrade, -1)
                    .await;
                let b = make(&mut s, 5011, 100);
                s.cl(owner)
                    .unwrap()
                    .items
                    .inv
                    .put_item(invslot::slotCursor, b);
                s.bot_finish_trade(bot, owner, BotTradeType::ClientNoDropNoTrade, -1)
                    .await;
                assert_eq!(s.bot_item_by_slot(bot, invslot::slotAmmo), 5011);
            }
            let inv = &s.cl(owner).unwrap().items.inv;
            let owned: i32 = (invslot::GENERAL_BEGIN..=invslot::GENERAL_END)
                .chain((0..4).map(|b| {
                    crate::inventory_profile::InventoryProfile::calc_slot_id2(
                        invslot::GENERAL_BEGIN,
                        b,
                    )
                }))
                .filter_map(|slot| inv.get(slot))
                .filter(|i| i.id() == 5010)
                .map(|i| i32::from(i.charges))
                .sum();
            assert_eq!(owned, 105, "held in {held}, window {window}");
        }
    }

    /// item_instance.cpp:236-252: an item with no slot is equipable by no class and no race, so it cancels the
    /// whole trade. Before, the rest of the window was equipped and it came back.
    #[tokio::test]
    async fn an_item_with_no_slot_cancels_the_trade() {
        let (mut s, bot, owner) = gear().await;
        let mut src = DbItems::default();
        src.insert(item(5001, 1 << invslot::slotPrimary, 0));
        src.insert(item(5020, 0, 0));
        s.items.source = Box::new(src);
        s.load_items(vec![5001, 5020]).await;
        for (slot, id) in [
            (invslot::TRADE_BEGIN, 5001),
            (invslot::TRADE_BEGIN + 1, 5020),
        ] {
            let item = s.get_item(id).unwrap();
            let inst = ItemInstance::create_base(item, 0, &mut s.items.serials);
            s.cl(owner).unwrap().items.inv.put_item(slot, inst);
        }
        s.cl(owner).unwrap().trade = crate::trade::TradeState {
            with: Some(bot),
            phase: crate::trade::TradePhase::Accepted,
            ..Default::default()
        };
        s.bot_finish_trade(bot, owner, BotTradeType::ClientNormal, -1)
            .await;
        assert_eq!(s.bot_item_by_slot(bot, invslot::slotPrimary), 0);
        let inv = &s.cl(owner).unwrap().items.inv;
        assert!(inv.has_item(5001, 0, !0) != -1 && inv.has_item(5020, 0, !0) != -1);
    }

    fn event_trade_script(s: &mut Server, name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("zz_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_bot.lua"),
            "function event_trade(e) end",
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
        dir
    }

    /// An item whose row did not save stays with the owner: the `EVENT_TRADE` hand-over takes what is left in the
    /// trade slots, not this one. Before, the script got it (and the owner lost it).
    #[tokio::test]
    async fn an_item_that_did_not_save_is_not_handed_to_the_script() {
        let (mut s, bot, owner) = gear().await;
        give(&mut s, bot, owner, 5004, -1).await;
        let dir = event_trade_script(&mut s, "botfail");
        // the sword (its save fails) and a second lore ring (the script's)
        for (slot, id) in [
            (invslot::TRADE_BEGIN, 5001),
            (invslot::TRADE_BEGIN + 1, 5004),
        ] {
            let item = s.get_item(id).unwrap();
            let inst = ItemInstance::create_base(item, 0, &mut s.items.serials);
            s.cl(owner).unwrap().items.inv.put_item(slot, inst);
        }
        s.cl(owner).unwrap().trade = crate::trade::TradeState {
            with: Some(bot),
            phase: crate::trade::TradePhase::Accepted,
            ..Default::default()
        };
        super::super::trade::FAIL_MOVE.set(Some((invslot::slotPrimary, true)));
        s.bot_finish_trade(bot, owner, BotTradeType::ClientNormal, -1)
            .await;
        super::super::trade::FAIL_MOVE.set(None);
        let inv = &s.cl(owner).unwrap().items.inv;
        assert_eq!(inv.get(invslot::TRADE_BEGIN).map(|i| i.id()), Some(5001));
        assert!(
            inv.get(invslot::TRADE_BEGIN + 1).is_none(),
            "the script has the ring"
        );
        s.quests = None;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The `EVENT_TRADE` hand-over takes a container from the owner; what is in it stays with the owner. Before,
    /// it was destroyed.
    #[tokio::test]
    async fn a_bag_handed_to_the_bot_script_leaves_its_contents() {
        let (mut s, bot, owner) = gear().await;
        let dir = event_trade_script(&mut s, "botbag");
        let mut bag = item(5040, 0, 0);
        bag.ItemClass = crate::item_data::item::ITEM_CLASS_BAG;
        bag.BagSlots = 8;
        let mut src = DbItems::default();
        src.insert(bag);
        src.insert(item(5041, 0, 0));
        s.items.source = Box::new(src);
        s.load_items(vec![5040, 5041]).await;
        let content = ItemInstance::create_base(s.get_item(5041).unwrap(), 0, &mut s.items.serials);
        let mut bag = ItemInstance::create_base(s.get_item(5040).unwrap(), 0, &mut s.items.serials);
        bag.contents.insert(0, content);
        s.cl(owner)
            .unwrap()
            .items
            .inv
            .put_item(invslot::TRADE_BEGIN, bag);
        s.cl(owner).unwrap().trade = crate::trade::TradeState {
            with: Some(bot),
            phase: crate::trade::TradePhase::Accepted,
            ..Default::default()
        };
        s.bot_finish_trade(bot, owner, BotTradeType::ClientNormal, -1)
            .await;
        let inv = &s.cl(owner).unwrap().items.inv;
        assert_eq!(inv.has_item(5040, 0, !0), -1, "the script has the bag");
        assert!(inv.has_item(5041, 0, !0) != -1);
        s.quests = None;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A bot script that pushes the handed-in bag back (the stock `items.return_bot_items`) returns the contents
    /// once: they are with the owner already. Before, the pushed bag held them too.
    #[tokio::test]
    async fn a_pushed_bot_trade_bag_does_not_double_its_contents() {
        let (mut s, bot, owner) = gear().await;
        let dir = event_trade_script(&mut s, "botpush");
        std::fs::write(
            dir.join("global/global_bot.lua"),
            "function event_trade(e) e.other:PushItemOnCursor(e.trade.item1) end",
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
        let mut bag = item(5040, 0, 0);
        bag.ItemClass = crate::item_data::item::ITEM_CLASS_BAG;
        bag.BagSlots = 8;
        let mut src = DbItems::default();
        src.insert(bag);
        src.insert(item(5041, 0, 0));
        s.items.source = Box::new(src);
        s.load_items(vec![5040, 5041]).await;
        let content = ItemInstance::create_base(s.get_item(5041).unwrap(), 0, &mut s.items.serials);
        let mut bag = ItemInstance::create_base(s.get_item(5040).unwrap(), 0, &mut s.items.serials);
        bag.contents.insert(0, content);
        s.cl(owner)
            .unwrap()
            .items
            .inv
            .put_item(invslot::TRADE_BEGIN, bag);
        s.cl(owner).unwrap().trade = crate::trade::TradeState {
            with: Some(bot),
            phase: crate::trade::TradePhase::Accepted,
            ..Default::default()
        };
        s.bot_finish_trade(bot, owner, BotTradeType::ClientNormal, -1)
            .await;
        s.quest_flush().await;
        let inv = &s.cl(owner).unwrap().items.inv;
        let all = inv
            .cursor
            .iter()
            .chain((invslot::GENERAL_BEGIN..=invslot::GENERAL_END).filter_map(|i| inv.get(i)));
        let (mut bags, mut contents) = (0, 0);
        for i in all {
            bags += usize::from(i.id() == 5040);
            contents += usize::from(i.id() == 5041) + i.contents.len();
        }
        assert_eq!((bags, contents), (1, 1));
        s.quests = None;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A trade that fails part way has taken items off the bot: its stats are worked out again (`CalcBotStats`,
    /// bot.cpp:4894-4897, where a return always comes with an accepted item). Before, they were not.
    #[tokio::test]
    async fn a_partly_failed_trade_recalculates_the_bot() {
        // (the write that fails, what is given, the bot's items that stay)
        for (fail, given, stay) in [
            ((invslot::slotPrimary, true), 5005, vec![5002]),
            ((invslot::slotPrimary, false), 5003, vec![5001]),
        ] {
            let (mut s, bot, owner) = gear().await;
            let mut src = DbItems::default();
            for (id, slot, ty) in [
                (5001, invslot::slotPrimary, 0),
                (5002, invslot::slotSecondary, 8),
                (5003, invslot::slotPrimary, 1),
                (5005, invslot::slotPrimary, 0),
            ] {
                src.insert(item(id, 1 << slot, ty));
            }
            s.items.source = Box::new(src);
            s.load_items(vec![5001, 5002, 5003, 5005]).await;
            give(&mut s, bot, owner, 5001, -1).await;
            give(&mut s, bot, owner, 5002, -1).await;
            // the owner's option to be told of each recalculation
            let c = s.cl(owner).unwrap();
            c.outbox.clear();
            let cid = c.character_id;
            s.bot_commands.owner_opts.insert((cid, 1), true);
            super::super::trade::FAIL_MOVE.set(Some(fail));
            give(&mut s, bot, owner, given, -1).await;
            super::super::trade::FAIL_MOVE.set(None);
            let worn: Vec<u32> = s.bot_state_worn(bot).iter().map(|w| w.item.ID).collect();
            assert_eq!(worn, stay);
            assert!(
                s.entity.clients[&owner]
                    .outbox
                    .iter()
                    .any(|(_, d)| String::from_utf8_lossy(d).contains("Updating ")),
                "{fail:?}: recalculated"
            );
        }
    }

    /// `Bot::CheckLoreConflict` reads `m_inv.HasItem` / `HasItemByLoreGroup` (inventory_profile.cpp:1492), which
    /// look into the augments of what is worn. Before, a lore augment could be had twice.
    #[tokio::test]
    async fn a_lore_augment_in_a_worn_item_is_a_conflict() {
        // (LoreGroup of the augment and of the ring given): a standard lore item, a lore group
        for group in [-1, 9] {
            let (mut s, bot, owner) = gear().await;
            let mut src = DbItems::default();
            src.insert(item(5001, 1 << invslot::slotPrimary, 0));
            let mut aug = item(5030, 1 << 15, 10);
            (aug.LoreFlag, aug.LoreGroup) = (1, group);
            src.insert(aug);
            let mut ring = item(5031, 1 << 15, 10);
            (ring.LoreFlag, ring.LoreGroup) = (1, group);
            src.insert(ring);
            s.items.source = Box::new(src);
            s.load_items(vec![5001, 5030, 5031]).await;
            let mut sword =
                ItemInstance::create_base(s.get_item(5001).unwrap(), 0, &mut s.items.serials);
            let gem = ItemInstance::create_base(s.get_item(5030).unwrap(), 0, &mut s.items.serials);
            sword.put_augment(0, gem);
            s.cl(owner)
                .unwrap()
                .items
                .inv
                .put_item(invslot::slotCursor, sword);
            s.bot_finish_trade(bot, owner, BotTradeType::ClientNoDropNoTrade, -1)
                .await;
            assert_eq!(s.bot_item_by_slot(bot, invslot::slotPrimary), 5001);
            // the same lore item alone (standard), or one of its group
            let given = if group == -1 { 5030 } else { 5031 };
            give(&mut s, bot, owner, given, -1).await;
            assert_eq!(s.bot_item_by_slot(bot, 15), 0, "group {group}");
        }
    }

    /// `DbWriter::lock_character` drops a character's saves: a bot trade, which writes past the queue, moves
    /// nothing for it either.
    #[tokio::test]
    async fn a_locked_character_trades_nothing_to_a_bot() {
        let (mut s, bot, owner) = gear().await;
        let cid = s.cl(owner).unwrap().character_id;
        s.writer.lock_character(cid);
        give(&mut s, bot, owner, 5001, -1).await;
        assert_eq!(s.bot_item_by_slot(bot, invslot::slotPrimary), 0);
        let inv = &s.cl(owner).unwrap().items.inv;
        assert_eq!(inv.get(invslot::slotCursor).map(|i| i.id()), Some(5001));
    }

    /// A refused window trade ends with OP_FinishTrade and `ResetTrade`, which sends no cancel. Before, an
    /// OP_CancelTrade followed.
    #[tokio::test]
    async fn a_refused_window_trade_sends_no_cancel() {
        let (mut s, bot, owner) = gear().await;
        let mut src = DbItems::default();
        src.insert(item(5020, 0, 0));
        s.items.source = Box::new(src);
        s.load_items(vec![5020]).await;
        let item = s.get_item(5020).unwrap();
        let inst = ItemInstance::create_base(item, 0, &mut s.items.serials);
        let c = s.cl(owner).unwrap();
        c.items.inv.put_item(invslot::TRADE_BEGIN, inst);
        c.trade = crate::trade::TradeState {
            with: Some(bot),
            phase: crate::trade::TradePhase::Trading,
            ..Default::default()
        };
        c.outbox.clear();
        s.handle_trade_accept_click(owner, &[]).await;
        let ops: Vec<_> = s.cl(owner).unwrap().outbox.iter().map(|o| o.0).collect();
        assert!(ops.contains(&eq_rof2::ops::OP_FinishTrade));
        assert!(!ops.contains(&eq_rof2::ops::OP_CancelTrade), "{ops:?}");
        let inv = &s.cl(owner).unwrap().items.inv;
        assert!(inv.has_item(5020, 0, !0) != -1);
    }

    /// bot.cpp:4376: with a bot script that has `event_trade`, an item with no slot goes to the script instead of
    /// cancelling the trade.
    #[tokio::test]
    async fn an_item_with_no_slot_goes_to_the_bot_script() {
        let (mut s, bot, owner) = gear().await;
        let mut src = DbItems::default();
        src.insert(item(5020, 0, 0));
        s.items.source = Box::new(src);
        s.load_items(vec![5020]).await;
        let dir = event_trade_script(&mut s, "botnoslot");
        give(&mut s, bot, owner, 5020, -1).await;
        let inv = &s.cl(owner).unwrap().items.inv;
        assert_eq!(inv.has_item(5020, 0, !0), -1, "the script has it");
        assert!(s.bot_state_worn(bot).is_empty());
        s.quests = None;
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// bot.cpp:4266: a trade still `Trading` is cancelled, a stranger's trade is too, and an engaged owner may
    /// not trade.
    #[tokio::test]
    async fn a_trade_not_accepted_is_cancelled() {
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

    /// bot_database.cpp:1075-1230 through a scratch copy of the table: the rows of a slot, the slots over the
    /// equipment refused, a replaced slot, the colors, deletion by bot id.
    #[tokio::test]
    async fn the_item_rows_of_a_bot() {
        let tables: &[(&str, &str)] = &[("inventory", "character_id = 77")];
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
            // an insert that fails keeps the row that was there (before, the slot was left empty)
            db.raw_ok(&format!(
                "ALTER TABLE `{prefix}bot_inventories` ADD CONSTRAINT `{prefix}no_shield` CHECK (item_id <> 5002)"
            ))
            .await
            .expect("the constraint");
            let shield =
                ItemInstance::create_base(s.get_item(5002).unwrap(), 0, &mut s.items.serials);
            assert!(!db::save_item_by_slot(&db, 7, 13, Some(&shield)).await);
            assert_eq!(slot_item(7, 13).await, Some(5001));
            // a COMMIT whose reply is lost has moved the item all the same: the rows say so (before, it counted
            // as not moved, and the owner kept the item the bot's row now held too)
            db::LOSE_REPLY.set(true);
            assert_eq!(db::move_item(&db, 7, 15, Some(&inst), None).await, db::Moved::Yes);
            assert_eq!(db::move_item(&db, 7, 15, None, None).await, db::Moved::Yes);
            db::LOSE_REPLY.set(false);
            assert_eq!(slot_item(7, 15).await, Some(0));
            // the owner's side is in the same transaction: written too when the reply is lost
            let mine = ItemInstance::create_base(s.get_item(5001).unwrap(), 0, &mut s.items.serials);
            let op = crate::inventory::InvOp::Slot(24, Some(mine));
            db::LOSE_REPLY.set(true);
            assert_eq!(
                db::move_item(&db, 7, 18, Some(&inst), Some((77, &op))).await,
                db::Moved::Yes
            );
            db::LOSE_REPLY.set(false);
            let owned = format!("SELECT COUNT(*) FROM {prefix}inventory WHERE character_id = 77 AND slot_id = 24");
            use mysql_async::prelude::Queryable;
            let n: Option<u32> = db.conn().await.unwrap().query_first(owned).await.unwrap();
            assert_eq!(n, Some(1));
            // a lost reply and rows that cannot be read: where the item is, nobody knows, so the bot's slot is
            // closed until the bot is loaded again (before, the next trade wrote over it)
            s.cl(_owner).unwrap().items.loaded = true;
            db::LOSE_REPLY.set(true);
            db::FAIL_READ.set(true);
            let take = |_: &crate::inventory_profile::InventoryProfile| {
                crate::inventory::InvOp::Slot(25, None)
            };
            assert!(!s.bot_move_item(_owner, 7, 16, Some(&inst), take).await);
            db::LOSE_REPLY.set(false);
            db::FAIL_READ.set(false);
            assert!(!s.bot_move_item(_owner, 7, 16, Some(&inst), take).await, "closed");
            assert!(s.bot_move_item(_owner, 7, 17, Some(&inst), take).await, "only that slot");
            // taking an item off a bot that has none there is refused and writes nothing on the owner's side
            // either (before, a second holder of the same bot could give the owner the item once more)
            let item = ItemInstance::create_base(s.get_item(5001).unwrap(), 0, &mut s.items.serials);
            let op = crate::inventory::InvOp::Slot(23, Some(item));
            assert_eq!(
                db::move_item(&db, 7, 3, None, Some((77, &op))).await,
                db::Moved::No
            );
            let owned = format!("SELECT COUNT(*) FROM {prefix}inventory WHERE character_id = 77 AND slot_id = 23");
            let n: Option<u32> = db.conn().await.unwrap().query_first(owned).await.unwrap();
            assert_eq!(n, Some(0));
            // colors: one slot, then the armor slots (-2), a bad slot refused
            assert!(db::save_equipment_color(&db, 7, 13, 0x445566).await);
            assert!(!db::save_equipment_color(&db, 7, 40, 1).await);
            assert!(!db::save_equipment_color(&db, 0, 13, 1).await);
            assert_eq!(db::load_item_rows(&db, 7).await.unwrap()[0].inst_color, 0x445566);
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
            // an attuneable item of a worn slot loads attuned, whatever the row says (a row from before)
            let mut loose = row.clone();
            loose.inst_no_drop = 0;
            let mut attuneable = *item.as_ref();
            attuneable.Attuneable = 1;
            let attuneable = std::sync::Arc::new(attuneable);
            assert!(s.bot_instance_from_row(&attuneable, &loose).attuned);
            assert!(!s.bot_instance_from_row(&item, &loose).attuned);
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
}
