//! Bazaar trader mode (zone/trading.cpp: Client::TraderStartTrader, TraderEndTrader,
//! TraderPriceUpdate, TraderShowItems, BulkSendTraderInventory, BuyTraderItem and what they
//! call; client_packet.cpp: Handle_OP_Trader, Handle_OP_TraderShop, Handle_OP_TraderBuy;
//! worldserver.cpp: ServerOP_TraderMessaging).
//!
//! A trader puts items from a Trader's Satchel up for sale (the `trader` table holds what is for
//! sale), a customer clicks the trader (`OP_TraderShop`) and gets the items as merchant item
//! packets, buys one (`OP_TraderBuy`: the coin moves, the item goes to the customer and is taken
//! from the trader, both inventories and the table are saved).
//!
//! Not ported: parcel delivery of a bazaar purchase (the parcel system), direct-to-inventory
//! delivery (upstream answers "not implemented" too), the barter / buyer system, player event
//! logs, `Bazaar:UseAlternateBazaarSearch` (the shard trader ids), the bazaar search itself
//! (bazaar.rs).

use eq_db_repos::tables::character_parcels::CharacterParcels;
use eq_db_repos::tables::trader::Trader;
use eq_rof2::ops::*;
use eq_rof2::structs::emu::{
    BecomeTrader_Struct, ClickTrader_Struct, Trader_ShowItems_Struct, Trader_Struct,
    TraderBuy_Struct, TraderClick_Struct, TraderPriceUpdate_Struct,
};

use crate::Server;
use crate::db::ok;
use crate::inventory::{MoveItem, Save, chat_color, packet_type};
use crate::inventory_profile::{INVALID_INDEX, InventoryProfile, invslot};
use crate::item_data::{ItemDataExt, item as item_const};
use crate::item_instance::ItemInstance;
use crate::log;

/// The struct helpers of the RoF2 codec (its `Pod`) and the C string ones of the zone.
mod pod {
    pub use crate::pod::{cstr, strn0cpy};
    pub use eq_rof2::pod::{to_vec, zeroed};
}

/// `pack->size == sizeof(T)` then the struct.
fn exact<T: eq_rof2::pod::Pod>(d: &[u8]) -> Option<T> {
    if d.len() != size_of::<T>() {
        return None;
    }
    eq_rof2::pod::read(d).ok()
}

/// BazaarTraderBarterActions
pub mod act {
    pub const TRADER_OFF: u32 = 0;
    pub const TRADER_ON: u32 = 1;
    pub const PRICE_UPDATE: u32 = 3;
    pub const END_TRANSACTION: u32 = 4;
    pub const BUY_TRADER_ITEM: u32 = 10;
    pub const LIST_TRADER_ITEMS: u32 = 11;
    pub const CUSTOMER_BROWSING: u32 = 13;
    pub const ITEM_MOVE: u32 = 19;
    pub const TRADER_ACK2: u32 = 22;
    pub const ADD_TRADER_TO_BAZAAR_WINDOW: u32 = 24;
    pub const REMOVE_TRADER_FROM_BAZAAR_WINDOW: u32 = 25;
    pub const CLICK_TRADER: u32 = 28;
}

/// BazaarPurchaseActions (TraderBuy_Struct::method)
const BAZAAR_BY_VENDOR: u32 = 0;
const BAZAAR_BY_PARCEL: u32 = 1;
const BAZAAR_BY_DIRECT_TO_INVENTORY: u32 = 2;
/// BazaarPurchaseSubActions::Failed
const PURCHASE_FAILED: u32 = 1;
/// BazaarPriceChange_*
const PRICE_CHANGE_FAIL: u32 = 0;
const PRICE_CHANGE_UPDATE: u32 = 1;
const PRICE_CHANGE_REMOVE: u32 = 2;
const PRICE_CHANGE_ADD: u32 = 3;
/// BazaarBuyItem (the action of the packet the trader gets)
const BAZAAR_BUY_ITEM: u32 = 10;

/// InventoryTypeSize.Bazaar
const BAZAAR_SIZE: usize = 200;
/// `Zones::BAZAAR`
pub const BAZAAR_ZONE_ID: u32 = 151;
/// EQ::constants::StaticLookup(RoF2)->BazaarTraderLimit
pub const BAZAAR_TRADER_LIMIT: u32 = 600;
/// trading.cpp MAX_TRANSACTION_VALUE
const MAX_TRANSACTION_VALUE: u64 = 2_000_000_000;

const TRADER_MODE_ON: u32 = 6742;
const TRADER_BUSY: u32 = 1468;

/// What a client has of the bazaar (Client::trader, customer_id, trader_id, trader_count).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TraderState {
    /// IsTrader()
    pub trader: bool,
    /// the entity id of the customer browsing this trader (0 = none)
    pub customer_id: u16,
    /// the entity id of the trader this client is browsing (0 = none)
    pub trader_id: u16,
    /// the traders this client's bazaar window lists (GetTraderCount)
    pub trader_count: u32,
    /// SetTraderTransactionDate: when this client last searched the bazaar
    pub transaction_date: i64,
}

/// One item of the satchels (GetItems_Struct slot `ndx`).
#[derive(Clone, Copy, Debug)]
struct Satchel {
    item_id: u32,
    serial: i32,
    charges: i16,
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn serial16(sn: u32) -> [i8; 17] {
    let mut a = [0i8; 17];
    pod::strn0cpy(&mut a, format!("{sn:016}").as_bytes());
    a
}

/// The serial number text of a TraderBuy_Struct (Strings::ToUnsignedBigInt)
fn serial_of(tb: &TraderBuy_Struct) -> u64 {
    let s = tb.serial_number;
    String::from_utf8_lossy(&pod::cstr(&s))
        .trim()
        .parse()
        .unwrap_or(0)
}

impl Server {
    // ---- the satchels -----------------------------------------------------------------------

    /// Client::GetTraderItems: what is in the Trader's Satchels, in slot order (at most the 200
    /// the bazaar takes).
    fn trader_items_of(&self, id: u16) -> Vec<Satchel> {
        let mut v = vec![];
        let Some(cl) = self.entity.clients.get(&id) else {
            return v;
        };
        let inv = &cl.items.inv;
        for i in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
            if v.len() >= BAZAAR_SIZE {
                break;
            }
            let Some(bag) = inv.get(i) else { continue };
            if bag.item.BagType != item_const::BAG_TYPE_TRADERS_SATCHEL {
                continue;
            }
            for x in 0..bag.item.BagSlots {
                if v.len() >= BAZAAR_SIZE {
                    break;
                }
                let slot = InventoryProfile::calc_slot_id2(i, x);
                if let Some(it) = inv.get(slot) {
                    v.push(Satchel {
                        item_id: it.id(),
                        serial: it.serial_number,
                        charges: if it.charges == 0 { 1 } else { it.charges },
                    });
                }
            }
        }
        v
    }

    /// Client::FindTraderItemBySerialNumber: the slot of the item with that serial number in the
    /// satchels.
    fn find_trader_item_by_serial(&self, id: u16, serial: i32) -> Option<i16> {
        let inv = &self.entity.clients.get(&id)?.items.inv;
        for i in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
            let Some(bag) = inv.get(i) else { continue };
            if bag.item.BagType != item_const::BAG_TYPE_TRADERS_SATCHEL {
                continue;
            }
            for x in 0..bag.item.BagSlots {
                let slot = InventoryProfile::calc_slot_id2(i, x);
                if inv.get(slot).is_some_and(|it| it.serial_number == serial) {
                    return Some(slot);
                }
            }
        }
        log!(Trading, "Couldn't find item! Serial No. was [{serial}]");
        None
    }

    /// Client::FindTraderItem: the slot of the item with that serial number holding at least
    /// `quantity` charges.
    fn find_trader_item(&self, id: u16, serial: i32, quantity: u16) -> Option<i16> {
        let inv = &self.entity.clients.get(&id)?.items.inv;
        for i in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
            let Some(bag) = inv.get(i) else { continue };
            if bag.item.BagType != item_const::BAG_TYPE_TRADERS_SATCHEL {
                continue;
            }
            for x in 0..bag.item.BagSlots {
                let slot = InventoryProfile::calc_slot_id2(i, x);
                if let Some(it) = inv.get(slot)
                    && it.serial_number == serial
                    && (it.charges >= quantity as i16 || (it.charges <= 0 && quantity == 1))
                {
                    return Some(slot);
                }
            }
        }
        None
    }

    /// database.CreateItem(item_id, charges, augments) for a `trader` row, with the price, merchant
    /// slot and count the merchant window shows.
    fn trader_row_item(&mut self, t: &Trader, for_merchant: bool) -> Option<ItemInstance> {
        let item = self.get_item(t.item_id)?;
        let augs = [
            t.aug_slot_1,
            t.aug_slot_2,
            t.aug_slot_3,
            t.aug_slot_4,
            t.aug_slot_5,
            t.aug_slot_6,
        ];
        let aug_items: Vec<_> = augs.iter().map(|&a| self.get_item(a)).collect();
        let serials = &mut self.items.serials;
        let mut inst = ItemInstance::create_base(item, t.item_charges as i16, serials);
        for (i, a) in aug_items.into_iter().enumerate() {
            if let Some(a) = a {
                inst.put_augment(i as u8, ItemInstance::create_base(a, 0, serials));
            }
        }
        if for_merchant {
            inst.charges = t.item_charges as i16;
            inst.serial_number = t.item_sn as i32;
            inst.merchant_slot = t.item_sn;
            inst.price = t.item_cost;
            if inst.is_stackable() {
                inst.merchant_count = t.item_charges;
            }
        }
        Some(inst)
    }

    /// The item of a `trader` row (augments included), its items loaded.
    pub(crate) async fn trader_row_instance(&mut self, t: &Trader) -> Option<ItemInstance> {
        self.load_trader_items(std::slice::from_ref(t)).await;
        self.trader_row_item(t, false)
    }

    async fn load_trader_items(&mut self, rows: &[Trader]) {
        let mut ids: Vec<u32> = rows.iter().map(|t| t.item_id).collect();
        for t in rows {
            ids.extend([
                t.aug_slot_1,
                t.aug_slot_2,
                t.aug_slot_3,
                t.aug_slot_4,
                t.aug_slot_5,
                t.aug_slot_6,
            ]);
        }
        ids.retain(|&i| i != 0);
        ids.sort_unstable();
        ids.dedup();
        self.load_items(ids).await;
    }

    /// TraderRepository::GetWhere(`char_id` = ...)
    async fn trader_rows(&self, char_id: u32) -> Vec<Trader> {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Trader>()
                .get_where(&mut c, &format!("`char_id` = '{char_id}'"))
                .await
        }
        .await;
        ok(r, "TraderRepository::GetWhere")
    }

    async fn trader_delete_where(&self, filter: String) {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Trader>().delete_where(&mut c, &filter).await
        }
        .await;
        ok(r, "TraderRepository::DeleteWhere");
    }

    async fn trader_replace(&self, rows: Vec<Trader>) {
        if rows.is_empty() {
            return;
        }
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Trader>().replace_many(&mut c, &rows).await
        }
        .await;
        ok(r, "TraderRepository::ReplaceMany");
    }

    // ---- the trader's side ------------------------------------------------------------------

    /// Client::SendTraderMode: OP_Trader {action, entity_id}
    fn send_trader_mode(&mut self, id: u16, action: u32) {
        let Some(cl) = self.cl(id) else { return };
        let mut s: Trader_ShowItems_Struct = pod::zeroed();
        s.action = action;
        s.entity_id = id as u32;
        cl.queue(OP_Trader, pod::to_vec(&s));
    }

    /// Client::SendBecomeTraderToWorld: ServerOP_TraderMessaging (TraderMessaging_Struct)
    fn send_become_trader_to_world(&mut self, id: u16, action: u32) {
        let (zone_id, instance_id) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let Some(cl) = self.entity.clients.get(&id) else {
            return;
        };
        let mut b = Vec::with_capacity(84);
        for v in [action, zone_id, instance_id, cl.character_id, id as u32] {
            b.extend(v.to_le_bytes());
        }
        let mut name = [0u8; 64];
        let n = cl.name.len().min(63);
        name[..n].copy_from_slice(&cl.name[..n]);
        b.extend(name);
        self.world.send(crate::servertalk::OP_TRADER_MESSAGING, &b);
    }

    /// Client::TraderEndTrader without the delete of the `trader` rows (the caller does it).
    fn trader_end_state(&mut self, id: u16) -> Option<u32> {
        let customer = self.entity.clients.get(&id)?.bazaar.customer_id;
        if customer != 0
            && let Some(c) = self.cl(customer)
        {
            c.queue(OP_ShopEnd, vec![]);
        }
        let cid = self.entity.clients.get(&id)?.character_id;
        self.send_become_trader_to_world(id, act::TRADER_OFF);
        self.send_trader_mode(id, act::TRADER_OFF);
        let cl = self.cl(id)?;
        cl.bazaar.customer_id = 0;
        cl.bazaar.trader = false;
        Some(cid)
    }

    /// Client::TraderEndTrader
    pub async fn trader_end_trader(&mut self, id: u16) {
        if let Some(cid) = self.trader_end_state(id) {
            self.trader_delete_where(format!("`char_id` = '{cid}'"))
                .await;
        }
    }

    /// Client::TraderEndTrader for the callers that cannot wait for the database (a summon
    /// moving the trader): the rows are deleted by a task of their own.
    pub(crate) fn trader_end_trader_now(&mut self, id: u16) {
        if !self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.bazaar.trader)
        {
            return;
        }
        if let Some(cid) = self.trader_end_state(id) {
            let db = self.db.clone();
            tokio::spawn(async move {
                let r = async {
                    let mut c = db.conn().await?;
                    db.repo::<Trader>()
                        .delete_where(&mut c, &format!("`char_id` = '{cid}'"))
                        .await
                }
                .await;
                ok(r, "TraderRepository::DeleteWhere");
            });
        }
    }

    /// The part of ~Client / ProcessMovePC / zoning that ends trader mode and forgets who was
    /// with whom: no client keeps the id of a client that is gone.
    pub(crate) fn bazaar_forget(&mut self, gone: u16) {
        for c in self.entity.clients.values_mut() {
            if c.bazaar.customer_id == gone {
                c.bazaar.customer_id = 0;
            }
            if c.bazaar.trader_id == gone {
                c.bazaar.trader_id = 0;
            }
        }
    }

    /// Client::WithCustomer: 1 when `customer` now browses this trader, 0 when another does.
    fn with_customer(&mut self, trader: u16, customer: u16) -> u8 {
        let Some(t) = self.entity.clients.get(&trader) else {
            return 0;
        };
        if customer == 0 {
            if let Some(t) = self.cl(trader) {
                t.bazaar.customer_id = 0;
            }
            return 0;
        }
        let current = t.bazaar.customer_id;
        let gone = current != 0 && !self.entity.clients.contains_key(&current);
        if current == 0 || gone {
            if gone {
                log!(Trading, "Previous customer has gone away");
            }
            if let Some(t) = self.cl(trader) {
                t.bazaar.customer_id = customer;
            }
            return 1;
        }
        0
    }

    /// Client::TraderShowItems: the trader's own list (serial numbers and prices)
    async fn trader_show_items(&mut self, id: u16) {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        let rows = self.trader_rows(cid).await;
        let mut s: Trader_Struct = pod::zeroed();
        let (mut items, mut costs) = (s.items, s.item_cost);
        for (i, r) in rows.iter().take(BAZAAR_SIZE).enumerate() {
            costs[i] = r.item_cost;
            // RoF2 gets the serial number, the older clients the item id
            items[i] = r.item_sn as u64;
        }
        s.items = items;
        s.item_cost = costs;
        s.action = act::LIST_TRADER_ITEMS;
        if let Some(cl) = self.cl(id) {
            cl.queue(OP_Trader, pod::to_vec(&s));
        }
    }

    /// Client::TraderStartTrader
    async fn trader_start_trader(&mut self, id: u16, d: &[u8]) {
        let Some(inb) = exact::<ClickTrader_Struct>(d) else {
            return;
        };
        let serials_in = inb.serial_number;
        let costs_in = inb.item_cost;
        let inv = self.trader_items_of(id);

        // no-trade items in the satchels
        for s in &inv {
            if s.item_id == 0 || s.serial == 0 {
                continue;
            }
            let Some(slot) = self.find_trader_item_by_serial(id, s.serial) else {
                continue;
            };
            let Some(cl) = self.cl(id) else { return };
            let Some(inst) = cl.items.inv.get(slot) else {
                continue;
            };
            if inst.item.NoDrop == 0 {
                let m = format!(
                    "Item: {} is NODROP and found in a Trader's Satchel. Please remove and restart trader mode",
                    inst.item.name()
                );
                cl.message(chat_color::RED, &m);
                self.trader_end_trader(id).await;
                return;
            }
        }

        let (cid, zone_id, instance_id) = {
            let Some(cl) = self.entity.clients.get(&id) else {
                return;
            };
            let (z, i) = self
                .zone
                .as_ref()
                .map_or((0, 0), |z| (z.zone_id, z.instance_id));
            (cl.character_id, z, i)
        };
        let mut valid = true;
        let mut rows: Vec<Trader> = vec![];
        for (i, s) in inv.iter().enumerate() {
            if s.serial <= 0 {
                continue;
            }
            let Some(slot) = self.find_trader_item_by_serial(id, s.serial) else {
                valid = false;
                break;
            };
            let listed = serials_in.contains(&(s.serial as i64));
            let Some(cl) = self.cl(id) else { return };
            let Some(inst) = cl.items.inv.get_mut(slot) else {
                valid = false;
                break;
            };
            if listed {
                inst.price = costs_in[i];
                let augs = inst.augment_ids();
                rows.push(Trader {
                    id: 0,
                    char_entity_id: id as u32,
                    char_id: cid,
                    char_zone_id: zone_id,
                    char_zone_instance_id: instance_id as i32,
                    item_charges: if inst.charges == 0 {
                        1
                    } else {
                        inst.charges as i32
                    },
                    item_cost: inst.price,
                    item_id: inst.id(),
                    item_sn: s.serial as u32,
                    slot_id: i as u8,
                    listing_date: unix_now(),
                    aug_slot_1: augs[0],
                    aug_slot_2: augs[1],
                    aug_slot_3: augs[2],
                    aug_slot_4: augs[3],
                    aug_slot_5: augs[4],
                    aug_slot_6: augs[5],
                    ..Default::default()
                });
            } else {
                let m = format!(
                    "Item: {} has no price set. Please set a price and try again.",
                    inst.item.name()
                );
                cl.message(chat_color::RED, &m);
                valid = false;
            }
        }
        if !valid {
            if let Some(cl) = self.cl(id) {
                cl.message(
                    chat_color::RED,
                    "You are not able to become a trader at this time.  Invalid item found.",
                );
            }
            self.trader_end_trader(id).await;
            return;
        }

        self.trader_delete_where(format!("`char_id` = '{cid}';"))
            .await;
        self.trader_replace(rows).await;

        // refreshes the Trader window to display the End Trader button
        if let Some(cl) = self.cl(id) {
            let mut ack = [0u8; 12];
            ack[..4].copy_from_slice(&act::TRADER_ACK2.to_le_bytes());
            cl.queue(OP_Trader, ack.to_vec());
            cl.message_string(chat_color::YELLOW, TRADER_MODE_ON);
            cl.bazaar.trader = true;
        }
        self.send_trader_mode(id, act::TRADER_ON);
        self.send_become_trader_to_world(id, act::TRADER_ON);
        log!(Trading, "Trader Mode ON for client [{id}]");
    }

    /// Client::TraderPriceUpdate
    async fn trader_price_update(&mut self, id: u16, d: &[u8]) {
        let Some(mut tpus) = exact::<TraderPriceUpdate_Struct>(d) else {
            log!(Error, "Wrong size on a trader price update: [{}]", d.len());
            return;
        };
        let (cid, customer, zone_id, instance_id) = {
            let Some(cl) = self.entity.clients.get(&id) else {
                return;
            };
            let (z, i) = self
                .zone
                .as_ref()
                .map_or((0, 0), |z| (z.zone_id, z.instance_id));
            (cl.character_id, cl.bazaar.customer_id, z, i)
        };
        let serial = tpus.SerialNumber;
        let new_price = tpus.NewPrice;
        let mut rows = self.trader_rows(cid).await;
        rows.truncate(BAZAAR_SIZE);

        // the client sends one update with the serial number of the item whose price changed: the
        // same price goes to every identical item (all stacks, or the same number of charges)
        let (mut update_id, mut update_charges, mut old_price) = (0u32, 0i32, 0u32);
        for r in &rows {
            if r.item_id > 0 && r.item_sn as i32 == serial {
                update_id = r.item_id;
                update_charges = r.item_charges;
                old_price = r.item_cost;
                break;
            }
        }

        if update_id == 0 {
            // removed from sale while still in trader mode: it may be in the satchels, to put up again
            if new_price == 0 {
                tpus.SubAction = PRICE_CHANGE_REMOVE;
                self.queue_price_update(id, &tpus);
                return;
            }
            let sat = self.trader_items_of(id);
            let found = sat
                .iter()
                .find(|s| s.item_id > 0 && s.serial == serial)
                .copied();
            let item = found.and_then(|f| self.get_item(f.item_id));
            let (Some(found), Some(item)) = (found, item) else {
                tpus.SubAction = PRICE_CHANGE_FAIL;
                self.queue_price_update(id, &tpus);
                self.trader_end_trader(id).await;
                log!(Trading, "Item not found in Trader Satchels either");
                return;
            };
            // the client prices every copy of an item alike once it is added again
            if item.Stackable == 0
                && sat
                    .iter()
                    .any(|s| s.item_id == found.item_id && s.charges != found.charges)
                && let Some(cl) = self.cl(id)
            {
                let m = format!(
                    "Warning: You have more than one {} with different charges. They have all been added for sale at the same price.",
                    item.name()
                );
                cl.message(chat_color::RED, &m);
            }
            let mut added = vec![];
            for (i, s) in sat.iter().enumerate() {
                if s.item_id != found.item_id {
                    continue;
                }
                let augs = self
                    .find_trader_item_by_serial(id, s.serial)
                    .and_then(|slot| self.entity.clients.get(&id)?.items.inv.get(slot))
                    .map(|it| it.augment_ids())
                    .unwrap_or([0; 6]);
                added.push(Trader {
                    id: 0,
                    char_entity_id: id as u32,
                    char_id: cid,
                    char_zone_id: zone_id,
                    char_zone_instance_id: instance_id as i32,
                    item_charges: s.charges as i32,
                    item_cost: new_price,
                    item_id: s.item_id,
                    item_sn: s.serial as u32,
                    slot_id: i as u8,
                    listing_date: unix_now(),
                    aug_slot_1: augs[0],
                    aug_slot_2: augs[1],
                    aug_slot_3: augs[2],
                    aug_slot_4: augs[3],
                    aug_slot_5: augs[4],
                    aug_slot_6: augs[5],
                    ..Default::default()
                });
            }
            self.trader_replace(added.clone()).await;
            rows.extend(added);
            if customer != 0 {
                self.update_customer_items_added(customer, &rows, found.item_id)
                    .await;
            }
            tpus.SubAction = PRICE_CHANGE_ADD;
            self.queue_price_update(id, &tpus);
            return;
        }

        // a trader raising a price while a customer browses would sell at the higher price unseen
        if old_price != 0 && new_price > old_price && customer != 0 {
            tpus.SubAction = PRICE_CHANGE_FAIL;
            self.queue_price_update(id, &tpus);
            self.trader_end_trader(id).await;
            if let Some(cl) = self.cl(id) {
                cl.message(
                    chat_color::RED,
                    "You must remove the item from sale before you can increase the price while a customer is browsing.",
                );
                cl.message(
                    chat_color::RED,
                    "Click 'Begin Trader' to restart Trader mode with the increased price for this item.",
                );
            }
            return;
        }

        tpus.SubAction = if old_price == 0 {
            PRICE_CHANGE_ADD
        } else if new_price != 0 {
            PRICE_CHANGE_UPDATE
        } else {
            PRICE_CHANGE_REMOVE
        };
        self.queue_price_update(id, &tpus);
        if old_price == new_price {
            return;
        }
        self.update_trader_item_price(cid, update_id, update_charges, new_price)
            .await;
        if customer != 0 {
            self.update_customer_price_changed(
                customer,
                &rows,
                update_id,
                update_charges,
                new_price,
            )
            .await;
        }
    }

    fn queue_price_update(&mut self, id: u16, tpus: &TraderPriceUpdate_Struct) {
        if let Some(cl) = self.cl(id) {
            cl.queue(OP_Trader, pod::to_vec(tpus));
        }
    }

    /// ZoneDatabase::UpdateTraderItemPrice
    async fn update_trader_item_price(
        &mut self,
        char_id: u32,
        item_id: u32,
        charges: i32,
        price: u32,
    ) {
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            return;
        };
        if price == 0 {
            self.trader_delete_where(format!("`char_id` = '{char_id}' AND `item_id` = {item_id}"))
                .await;
            return;
        }
        // a stack is priced as a whole, other items by their charges
        let filter = if item.Stackable == 0 && charges != 0 {
            format!(
                "char_id = '{char_id}' AND item_id = '{item_id}' AND item_charges = '{charges}'"
            )
        } else {
            format!("char_id = '{char_id}' AND item_id = '{item_id}'")
        };
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            let repo = db.repo::<Trader>();
            let mut rows = repo.get_where(&mut c, &filter).await?;
            if rows.is_empty() {
                return Ok(0);
            }
            for r in &mut rows {
                r.item_cost = price;
                r.listing_date = unix_now();
            }
            repo.replace_many(&mut c, &rows).await
        }
        .await;
        ok(r, "TraderRepository::UpdateItem");
    }

    /// UpdateTraderCustomerItemsAdded
    async fn update_customer_items_added(&mut self, customer: u16, rows: &[Trader], item_id: u32) {
        if !self.entity.clients.contains_key(&customer) {
            return;
        }
        self.load_trader_items(rows).await;
        let Some(item) = self.get_item(item_id) else {
            return;
        };
        if let Some(c) = self.cl(customer) {
            c.message(
                chat_color::RED,
                &format!("The Trader has put up {} for sale.", item.name()),
            );
        }
        for r in rows.iter().filter(|r| r.item_id == item_id) {
            let Some(inst) = self.trader_row_item(r, true) else {
                return;
            };
            self.send_item_packet(customer, invslot::slotCursor, &inst, packet_type::MERCHANT);
        }
    }

    /// UpdateTraderCustomerPriceChanged
    async fn update_customer_price_changed(
        &mut self,
        customer: u16,
        rows: &[Trader],
        item_id: u32,
        charges: i32,
        new_price: u32,
    ) {
        if !self.entity.clients.contains_key(&customer) {
            return;
        }
        self.load_trader_items(rows).await;
        let Some(item) = self.get_item(item_id) else {
            return;
        };
        let rows = &rows[..rows.len().min(BAZAAR_SIZE)];
        if new_price == 0 {
            if let Some(c) = self.cl(customer) {
                c.message(
                    chat_color::RED,
                    &format!("The Trader has withdrawn the {} from sale.", item.name()),
                );
                for r in rows.iter().filter(|r| r.item_id == item_id) {
                    let mut b = [0u8; 16];
                    b[4..8].copy_from_slice(&(customer as u32).to_le_bytes());
                    b[8..12].copy_from_slice(&r.item_sn.to_le_bytes());
                    c.queue(OP_TraderDelItem, b.to_vec());
                }
            }
            return;
        }
        let Some(first) = rows.iter().find(|r| r.item_id == item_id) else {
            return;
        };
        let Some(mut inst) = self.trader_row_item(first, false) else {
            return;
        };
        if charges > 0 {
            inst.charges = charges as i16;
        }
        inst.price = new_price;
        if inst.is_stackable() {
            inst.merchant_count = charges;
        }
        if let Some(c) = self.cl(customer) {
            c.message(
                chat_color::RED,
                &format!("The Trader has changed the price of {}.", item.name()),
            );
        }
        for r in rows {
            if r.item_id != item_id || (item.Stackable == 0 && r.item_charges != charges) {
                continue;
            }
            inst.serial_number = r.item_sn as i32;
            inst.merchant_slot = r.item_sn;
            self.send_item_packet(customer, invslot::slotCursor, &inst, packet_type::MERCHANT);
        }
    }

    // ---- the customer's side ----------------------------------------------------------------

    /// Client::BulkSendTraderInventory: what the trader has for sale, as merchant items
    async fn bulk_send_trader_inventory(&mut self, customer: u16, trader_char_id: u32) {
        let mut rows = self.trader_rows(trader_char_id).await;
        rows.truncate(BAZAAR_SIZE);
        self.load_trader_items(&rows).await;
        for r in &rows {
            if r.item_id == 0 || r.item_cost == 0 {
                continue;
            }
            let Some(item) = self.get_item(r.item_id) else {
                continue;
            };
            if item.NoDrop == 0 {
                continue;
            }
            let Some(inst) = self.trader_row_item(r, true) else {
                continue;
            };
            self.send_item_packet(customer, invslot::slotCursor, &inst, packet_type::MERCHANT);
        }
    }

    /// Client::SendSingleTraderItem
    async fn send_single_trader_item(&mut self, customer: u16, char_id: u32, serial: u32) {
        let rows: Vec<Trader> = self
            .trader_rows(char_id)
            .await
            .into_iter()
            .filter(|r| r.item_sn == serial)
            .collect();
        self.load_trader_items(&rows).await;
        let Some(r) = rows.first() else {
            log!(
                Trading,
                "Could not find item serial number {serial} for character id {char_id}"
            );
            return;
        };
        if self.get_item(r.item_id).is_none_or(|i| i.NoDrop == 0) {
            return;
        }
        if let Some(inst) = self.trader_row_item(r, true) {
            self.send_item_packet(customer, invslot::slotCursor, &inst, packet_type::MERCHANT);
        }
    }

    /// Client::TradeRequestFailed
    fn trade_request_failed(&mut self, id: u16, tbs: &TraderBuy_Struct) {
        let mut out = *tbs;
        out.already_sold = 0xFFFF_FFFF;
        out.trader_id = 0xFFFF_FFFF;
        if let Some(cl) = self.cl(id) {
            cl.queue(OP_TraderBuy, pod::to_vec(&out));
        }
    }

    /// Client::NukeTraderItem: the sold item leaves the trader's inventory and the customer's window
    #[allow(clippy::too_many_arguments)]
    async fn nuke_trader_item(
        &mut self,
        trader: u16,
        slot: i16,
        charges: i16,
        mut quantity: i16,
        customer: u16,
        serial: i32,
    ) {
        let Some(char_id) = self.entity.clients.get(&trader).map(|c| c.character_id) else {
            return;
        };
        if !self.entity.clients.contains_key(&customer) {
            return;
        }
        if quantity < charges {
            self.send_single_trader_item(customer, char_id, serial as u32)
                .await;
            if let Some(cl) = self.cl(trader) {
                cl.items.inv.delete_item(slot, quantity);
            }
        } else {
            if let Some(c) = self.cl(customer) {
                let mut b = [0u8; 16];
                b[4..8].copy_from_slice(&(customer as u32).to_le_bytes());
                b[8..12].copy_from_slice(&(serial as u32).to_le_bytes());
                c.queue(OP_TraderDelItem, b.to_vec());
            }
            if let Some(cl) = self.cl(trader) {
                cl.items.inv.delete_item(slot, 0);
            }
        }
        // removes it from the trader's bags
        self.inv_save(trader, Save::Slot(slot)).await;
        let op = if quantity < charges {
            OP_DeleteItem
        } else {
            OP_MoveItem
        };
        if quantity >= charges {
            quantity = 1;
        }
        let mi = MoveItem {
            from_slot: slot as i32 as u32,
            to_slot: 0xFFFF_FFFF,
            number_in_stack: 0xFFFF_FFFF,
        };
        if let Some(cl) = self.cl(trader) {
            for _ in 0..quantity {
                cl.queue(op, mi.bytes());
            }
        }
    }

    /// Client::FindAndNukeTraderItem
    async fn find_and_nuke_trader_item(
        &mut self,
        trader: u16,
        serial: i32,
        mut quantity: i16,
        customer: u16,
    ) {
        let Some(slot) = self.find_trader_item(trader, serial, quantity as u16) else {
            log!(
                Trading,
                "Could NOT find a match for Item: [{serial}] with a quantity of: [{quantity}] on Trader: [{trader}]"
            );
            return;
        };
        let Some(cl) = self.entity.clients.get(&trader) else {
            return;
        };
        let Some(item) = cl.items.inv.get(slot) else {
            return;
        };
        let (charges, stackable, item_id, sn) = (
            item.charges,
            item.is_stackable(),
            item.id(),
            item.serial_number,
        );
        let char_id = cl.character_id;
        if !stackable {
            quantity = if charges > 0 { charges } else { 1 };
        }
        if charges <= quantity || (charges <= 0 && quantity == 1) || !stackable {
            self.delete_item_in_inventory(trader, slot, quantity, false, true)
                .await;
            let rows = self.trader_rows(char_id).await;
            let mut count = 0;
            let mut deleted = false;
            for r in rows.iter().take(BAZAAR_SIZE) {
                if !deleted && r.item_sn as i32 == serial {
                    self.nuke_trader_item(trader, slot, charges, quantity, customer, serial)
                        .await;
                    deleted = true;
                    let db = self.db.clone();
                    let id = r.id;
                    let res = async {
                        let mut c = db.conn().await?;
                        db.repo::<Trader>()
                            .delete_where(&mut c, &format!("`id` = {id}"))
                            .await
                    }
                    .await;
                    ok(res, "TraderRepository::DeleteMany");
                } else if r.item_id > 0 {
                    count += 1;
                }
            }
            if count == 0 {
                self.trader_end_trader(trader).await;
            }
            return;
        }
        // part of a stack: the table keeps the rest
        let db = self.db.clone();
        let left = (charges - quantity) as i32;
        let res = async {
            let mut c = db.conn().await?;
            let repo = db.repo::<Trader>();
            let rows = repo
                .get_where(
                    &mut c,
                    &format!("char_id = '{char_id}' AND item_sn = '{}'", sn as u32),
                )
                .await?;
            if rows.len() != 1 {
                return Ok(0);
            }
            let mut r = rows.into_iter().next().unwrap();
            r.item_charges = left;
            r.listing_date = unix_now();
            repo.replace_one(&mut c, &r).await
        }
        .await;
        ok(res, "TraderRepository::UpdateQuantity");
        self.nuke_trader_item(trader, slot, charges, quantity, customer, sn)
            .await;
        let _ = item_id;
    }

    /// Client::SendTraderItem: the bought item goes to the buyer
    async fn send_trader_item(&mut self, id: u16, item_id: u32, quantity: u16, t: &Trader) {
        self.load_trader_items(std::slice::from_ref(t)).await;
        let mut row = t.clone();
        row.item_id = item_id;
        row.item_charges = quantity as i32;
        let Some(mut inst) = self.trader_row_item(&row, false) else {
            log!(Trading, "Bogus item deleted in Client::SendTraderItem!");
            return;
        };
        inst.charges = quantity as i16;
        if !self.try_stacking_buy(id, &mut inst).await {
            let free = self.entity.clients.get(&id).map_or(INVALID_INDEX, |c| {
                c.items
                    .inv
                    .find_free_slot(false, true, inst.item.Size, false)
            });
            self.put_item_in_inventory(id, free, inst, true).await;
        }
        self.client_save(id, 0).await;
    }

    /// Client::BuyTraderItem
    async fn buy_trader_item(&mut self, id: u16, tbs: &mut TraderBuy_Struct, trader: u16) {
        if !self
            .entity
            .clients
            .get(&trader)
            .is_some_and(|c| c.bazaar.trader)
        {
            self.trade_request_failed(id, tbs);
            return;
        }
        let mut out: TraderBuy_Struct = pod::zeroed();
        out.item_id = tbs.item_id;

        // RoF+ sends the serial number, not the item id
        tbs.item_id = serial_of(tbs) as u32;
        let Some(slot) = self.find_trader_item_by_serial(trader, tbs.item_id as i32) else {
            let sn = tbs.item_id;
            log!(Trading, "Unable to find item sn [{sn}] on trader");
            self.trade_request_failed(id, tbs);
            return;
        };
        let Some(buy) = self
            .entity
            .clients
            .get(&trader)
            .and_then(|c| c.items.inv.get(slot))
            .cloned()
        else {
            self.trade_request_failed(id, tbs);
            return;
        };
        // one of a non-stackable item; of a stack the most the trader has
        let wanted = tbs.quantity;
        out.quantity = if !buy.is_stackable() || buy.charges <= 0 {
            1
        } else if (buy.charges as u32) < wanted {
            buy.charges as u32
        } else {
            wanted
        };
        let price = tbs.price;
        let (trader_name, buyer_name) = {
            let n = |c: Option<&crate::client::Client>| {
                c.map(|c| String::from_utf8_lossy(&c.name).into_owned())
                    .unwrap_or_default()
            };
            (
                n(self.entity.clients.get(&trader)),
                n(self.entity.clients.get(&id)),
            )
        };
        if price as u64 * out.quantity as u64 == 0 {
            let m = "Internal error. Aborting trade. Please report this to the ServerOP. Error code is 1";
            for who in [id, trader] {
                if let Some(c) = self.cl(who) {
                    c.message(chat_color::RED, m);
                }
            }
            log!(
                Error,
                "Bazaar: Zero price transaction between [{buyer_name}] and [{trader_name}] aborted. Item: [{}] Charges: [{}] Qty [{wanted}] Price: [{price}]",
                buy.item.name(),
                buy.charges
            );
            self.trade_request_failed(id, tbs);
            return;
        }
        let total = price as u64 * out.quantity as u64;
        if total > MAX_TRANSACTION_VALUE {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::RED,
                    &format!(
                        "That would exceed the single transaction limit of {} platinum.",
                        MAX_TRANSACTION_VALUE / 1000
                    ),
                );
            }
            self.trade_request_failed(id, tbs);
            return;
        }
        // RoF+ prices one item
        out.price = price;
        if !self
            .cl(id)
            .is_some_and(|c| c.take_money_from_pp(total, false))
        {
            // the C++ logs a possible hack event
            self.trade_request_failed(id, tbs);
            return;
        }
        if let Some(c) = self.cl(trader) {
            c.add_money_to_pp(total, true);
        }
        for who in [id, trader] {
            if let Some(cl) = self.entity.clients.get(&who) {
                let (cid, pp) = (cl.character_id, cl.pp.clone());
                crate::writer::save_currency(&self.writer, cid, &pp).await;
            }
        }

        // ReturnTraderReq: the customer's answer (item id 0 for RoF+, as the C++ passes it)
        let mut ret = *tbs;
        ret.item_id = 0;
        ret.quantity = out.quantity;
        ret.trader_id = id as u32;
        ret.already_sold = 0;
        if let Some(c) = self.cl(id) {
            c.queue(OP_TraderBuy, pod::to_vec(&ret));
        }

        out.trader_id = id as u32;
        out.action = BAZAAR_BUY_ITEM;
        pod::strn0cpy(&mut out.seller_name, trader_name.as_bytes());
        pod::strn0cpy(&mut out.buyer_name, buyer_name.as_bytes());
        pod::strn0cpy(&mut out.item_name, buy.item.name().as_bytes());
        out.serial_number = serial16(buy.serial_number as u32);

        let buyer_cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        let augs = buy.augment_ids();
        let t = Trader {
            item_charges: if buy.is_stackable() {
                out.quantity as i32
            } else {
                buy.charges as i32
            },
            item_id: buy.id(),
            aug_slot_1: augs[0],
            aug_slot_2: augs[1],
            aug_slot_3: augs[2],
            aug_slot_4: augs[3],
            aug_slot_5: augs[4],
            aug_slot_6: augs[5],
            char_id: buyer_cid,
            ..Default::default()
        };
        let give = if buy.is_stackable() {
            out.quantity as u16
        } else {
            buy.charges.max(0) as u16
        };
        self.send_trader_item(id, buy.id(), give, &t).await;
        if self.rules.b("Bazaar:AuditTrail") {
            self.bazaar_audit_trail(
                &trader_name,
                &buyer_name,
                &buy.item.name(),
                out.quantity,
                out.price,
                0,
            )
            .await;
        }
        self.find_and_nuke_trader_item(trader, tbs.item_id as i32, out.quantity as i16, id)
            .await;
        if let Some(c) = self.cl(trader) {
            c.queue(OP_Trader, pod::to_vec(&out));
        }
    }

    /// BazaarAuditTrail
    async fn bazaar_audit_trail(
        &self,
        seller: &str,
        buyer: &str,
        item: &str,
        quantity: u32,
        cost: u32,
        tran_type: u32,
    ) {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('\'', "\\'");
        let sql = format!(
            "INSERT INTO `{}` (`time`, `seller`, `buyer`, `itemname`, `quantity`, `totalcost`, `trantype`) VALUES (NOW(), '{}', '{}', '{}', {quantity}, {cost}, {tran_type})",
            self.db.t("trader_audit"),
            esc(seller),
            esc(buyer),
            esc(item)
        );
        let _ = self.db.raw(&sql).await;
    }

    // ---- packets ----------------------------------------------------------------------------

    /// Client::Handle_OP_Trader
    pub async fn handle_trader(&mut self, id: u16, d: &[u8]) {
        let Some(action) = d
            .get(..4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        else {
            return;
        };
        match action {
            act::TRADER_OFF => {
                self.trader_end_trader(id).await;
                log!(Trading, "End Trader Session");
            }
            act::TRADER_ON => {
                // IsBuyer(): the buyer mode is not ported, nobody is one
                self.trader_start_trader(id, d).await;
            }
            act::PRICE_UPDATE | act::ITEM_MOVE => {
                self.trader_price_update(id, d).await;
            }
            act::END_TRANSACTION => {
                let Some(sis) = exact::<Trader_ShowItems_Struct>(d) else {
                    return;
                };
                let who = sis.entity_id as u16;
                if self.entity.clients.contains_key(&who) {
                    self.with_customer(who, 0);
                }
            }
            act::LIST_TRADER_ITEMS => self.trader_show_items(id).await,
            _ => log!(Error, "Unknown size for OP_Trader: [{}]", d.len()),
        }
    }

    /// Client::Handle_OP_TraderShop
    pub async fn handle_trader_shop(&mut self, id: u16, d: &[u8]) {
        let Some(code) = d
            .get(..4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        else {
            return;
        };
        match code {
            act::CLICK_TRADER => {
                let Some(inb) = exact::<TraderClick_Struct>(d) else {
                    return;
                };
                let trader = inb.TraderID as u16;
                if !self.entity.clients.contains_key(&trader) {
                    log!(Trading, "OP_TraderShop: no client with the trader id");
                    return;
                }
                let approval = self.with_customer(trader, id);
                let mut out: TraderClick_Struct = pod::zeroed();
                out.Code = act::CLICK_TRADER;
                out.TraderID = inb.TraderID;
                out.Unknown008 = 0x3f80_0000;
                out.Approval = approval as u32;
                if let Some(c) = self.cl(id) {
                    c.queue(OP_TraderShop, pod::to_vec(&out));
                }
                if approval != 0 {
                    let tcid = self.entity.clients[&trader].character_id;
                    self.bulk_send_trader_inventory(id, tcid).await;
                    // Trader_CustomerBrowsing
                    let mut s: Trader_ShowItems_Struct = pod::zeroed();
                    s.action = act::CUSTOMER_BROWSING;
                    s.entity_id = id as u32;
                    if let Some(t) = self.cl(trader) {
                        t.queue(OP_Trader, pod::to_vec(&s));
                    }
                    if let Some(c) = self.cl(id) {
                        c.bazaar.trader_id = trader;
                    }
                } else if let Some(c) = self.cl(id) {
                    c.message_string(chat_color::YELLOW, TRADER_BUSY);
                }
            }
            act::END_TRANSACTION => {
                let trader = self
                    .entity
                    .clients
                    .get(&id)
                    .map_or(0, |c| c.bazaar.trader_id);
                if let Some(c) = self.cl(id) {
                    c.bazaar.trader_id = 0;
                }
                if trader != 0 && self.entity.clients.contains_key(&trader) {
                    self.with_customer(trader, 0);
                }
                if let Some(c) = self.cl(id) {
                    c.queue(OP_ShopEndConfirm, vec![]);
                }
            }
            _ => {}
        }
    }

    /// Client::Handle_OP_TraderBuy
    pub async fn handle_trader_buy(&mut self, id: u16, d: &[u8]) {
        let Some(mut tb) = exact::<TraderBuy_Struct>(d) else {
            return;
        };
        let trader = tb.trader_id as u16;
        match tb.method {
            BAZAAR_BY_VENDOR => {
                if self.entity.clients.contains_key(&trader) && tb.trader_id <= u16::MAX as u32 {
                    log!(Trading, "Buy item directly from vendor id [{trader}]");
                    self.buy_trader_item(id, &mut tb, trader).await;
                }
            }
            BAZAAR_BY_PARCEL => {
                if !self.rules.b("Parcel:EnableParcelMerchants")
                    || !self.rules.b("Bazaar:EnableParcelDelivery")
                {
                    log!(
                        Trading,
                        "Bazaar purchase attempt by parcel delivery though 'Parcel:EnableParcelMerchants' or 'Bazaar::EnableParcelDelivery' not enabled."
                    );
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat_color::YELLOW,
                            "The bazaar parcel delivey system is not enabled on this server.  Please visit the vendor directly in the Bazaar.",
                        );
                    }
                    tb.method = BAZAAR_BY_PARCEL;
                    tb.sub_action = PURCHASE_FAILED;
                    self.trade_request_failed(id, &tb);
                    return;
                }
                self.buy_trader_item_outside_bazaar(id, &mut tb).await;
            }
            BAZAAR_BY_DIRECT_TO_INVENTORY => {
                let enabled = self.rules.b("Parcel:EnableDirectToInventoryDelivery");
                let m = if enabled {
                    "Direct inventory delivery is not yet implemented.  Please visit the vendor directly or purchase via parcel delivery."
                } else {
                    "Direct inventory delivey is not enabled on this server.  Please visit the vendor directly."
                };
                if let Some(c) = self.cl(id) {
                    c.message(chat_color::YELLOW, m);
                }
                tb.method = BAZAAR_BY_DIRECT_TO_INVENTORY;
                tb.sub_action = PURCHASE_FAILED;
                self.trade_request_failed(id, &tb);
            }
            _ => {}
        }
    }

    /// ServerOP_TraderMessaging: a trader started or stopped in some zone; every client's bazaar
    /// window learns it, and in the bazaar zone the stall shows.
    pub fn world_trader_messaging(&mut self, d: &[u8]) {
        if d.len() < 84 {
            return;
        }
        let u = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
        let (action, zone_id, instance_id, trader_id, entity_id) = (u(0), u(4), u(8), u(12), u(16));
        let name = &d[20..84];
        let (my_zone, my_instance) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let mut out: BecomeTrader_Struct = pod::zeroed();
        out.entity_id = entity_id;
        out.zone_id = zone_id as u16;
        out.zone_instance_id = instance_id as u16;
        out.trader_id = trader_id;
        pod::strn0cpy(&mut out.trader_name, name);
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for cid in ids {
            // RoF2 clients only
            let Some(c) = self.cl(cid) else { continue };
            match action {
                act::TRADER_ON => {
                    out.action = act::ADD_TRADER_TO_BAZAAR_WINDOW;
                    if c.bazaar.trader_count < BAZAAR_TRADER_LIMIT {
                        c.bazaar.trader_count += 1;
                        c.queue_connected(OP_BecomeTrader, pod::to_vec(&out));
                    }
                }
                act::TRADER_OFF => {
                    out.action = act::REMOVE_TRADER_FROM_BAZAAR_WINDOW;
                    if c.bazaar.trader_count <= BAZAAR_TRADER_LIMIT {
                        c.bazaar.trader_count = c.bazaar.trader_count.saturating_sub(1);
                        c.queue_connected(OP_BecomeTrader, pod::to_vec(&out));
                    }
                }
                _ => {
                    out.action = 0;
                    c.queue_connected(OP_BecomeTrader, pod::to_vec(&out));
                }
            }
            if my_zone == BAZAAR_ZONE_ID && instance_id == my_instance {
                self.send_become_trader(cid, action, entity_id as u16);
            }
        }
    }

    /// Client::SendBecomeTrader
    fn send_become_trader(&mut self, to: u16, action: u32, entity_id: u16) {
        if entity_id == 0 {
            return;
        }
        let (zone_id, instance_id) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let Some(t) = self.entity.clients.get(&entity_id) else {
            return;
        };
        let mut out: BecomeTrader_Struct = pod::zeroed();
        out.action = if action == act::TRADER_ON {
            act::TRADER_ON
        } else {
            act::TRADER_OFF
        };
        out.entity_id = entity_id as u32;
        out.trader_id = t.character_id;
        out.zone_id = zone_id as u16;
        out.zone_instance_id = instance_id as u16;
        pod::strn0cpy(&mut out.trader_name, &t.name);
        if let Some(c) = self.cl(to) {
            c.queue(OP_BecomeTrader, pod::to_vec(&out));
        }
    }
}

/// BazaarPurchaseSubActions
const DATA_OUT_DATED: u32 = 3;
const TOO_MANY_PARCELS: u32 = 5;
const INSUFFICIENT_FUNDS: u32 = 7;
/// ServerOP_BazaarPurchase: the TraderBuy_Struct, the augments, the buyer, the quantity the trader
/// had and the `trader` row id (BazaarPurchaseMessaging_Struct, 320 bytes)
const BAZAAR_PURCHASE_SIZE: usize = 320;

/// Client::DetermineMoneyString
pub fn money_string(cp: u64) -> String {
    let plat = cp / 1000;
    let gold = (cp - plat * 1000) / 100;
    let silver = (cp - plat * 1000 - gold * 100) / 10;
    let copper = cp - plat * 1000 - gold * 100 - silver * 10;
    if plat == 0 && gold == 0 && silver == 0 && copper == 0 {
        return "No Money".into();
    }
    let mut m = String::new();
    if plat != 0 {
        m += &format!("{plat}p ");
    }
    if gold != 0 {
        m += &format!("{gold}g ");
    }
    if silver != 0 {
        m += &format!("{silver}s ");
    }
    if copper != 0 {
        m += &format!("{copper}c");
    }
    m
}

impl Server {
    async fn trader_active_transaction(&self, row_id: u64, on: bool) {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Trader>()
                .update_active_transaction(&mut c, row_id, on)
                .await
        }
        .await;
        ok(r, "TraderRepository::UpdateActiveTransaction");
    }

    /// Client::BuyTraderItemOutsideBazaar: a purchase from the search window, delivered by parcel
    pub(crate) async fn buy_trader_item_outside_bazaar(
        &mut self,
        id: u16,
        tbs: &mut TraderBuy_Struct,
    ) {
        let (trader_cid, serial) = (tbs.trader_id, serial_of(tbs) as u32);
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Trader>()
                .get_item_by_serial_number(&mut c, serial, trader_cid)
                .await
        }
        .await;
        let item = ok(
            r.map(|o| o.unwrap_or_default()),
            "TraderRepository::GetItemBySerialNumber",
        );
        let seen = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.bazaar.transaction_date);
        let fail = |this: &mut Server, tbs: &mut TraderBuy_Struct, sub: u32| {
            tbs.method = BAZAAR_BY_PARCEL;
            tbs.sub_action = sub;
            this.trade_request_failed(id, tbs);
        };
        if item.id == 0 || seen < item.listing_date {
            log!(
                Trading,
                "Attempt to purchase an item outside of the Bazaar trader_id [{trader_cid}] item serial_number [{serial}] The Traders data was outdated."
            );
            fail(self, tbs, DATA_OUT_DATED);
            return;
        }
        if item.active_transaction != 0 {
            log!(
                Trading,
                "Attempt to purchase an item outside of the Bazaar trader_id [{trader_cid}] item serial_number [{serial}] The item is already within an active transaction."
            );
            fail(self, tbs, DATA_OUT_DATED);
            return;
        }
        self.trader_active_transaction(item.id, true).await;

        self.load_trader_items(std::slice::from_ref(&item)).await;
        let Some(buy) = self.trader_row_item(&item, false) else {
            log!(
                Trading,
                "Unable to find item id [{}] item_sn [{}] on trader",
                item.item_id,
                item.item_sn
            );
            self.trader_active_transaction(item.id, false).await;
            fail(self, tbs, PURCHASE_FAILED);
            return;
        };
        let my_cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        let next_slot = self.find_next_free_parcel_slot(my_cid).await;
        if next_slot == crate::inventory_profile::INVALID_INDEX as i32 {
            self.trader_active_transaction(item.id, false).await;
            fail(self, tbs, TOO_MANY_PARCELS);
            return;
        }

        // the quantity of this purchase
        let mut charges = tbs.quantity as i32;
        if !buy.is_stackable() {
            charges = if buy.charges <= 0 {
                1
            } else {
                buy.charges as i32
            };
        } else {
            if charges <= 0 {
                log!(
                    Trading,
                    "Rejecting purchase with zero/negative quantity [{charges}] for stackable item"
                );
                self.trader_active_transaction(item.id, false).await;
                fail(self, tbs, PURCHASE_FAILED);
                return;
            }
            if charges > item.item_charges {
                charges = item.item_charges;
            }
            tbs.quantity = charges as u32;
        }
        let quantity = tbs.quantity;
        let price = tbs.price;
        let total_cost = price as u64 * quantity as u64;
        if total_cost > MAX_TRANSACTION_VALUE {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::RED,
                    &format!(
                        "That would exceed the single transaction limit of {} platinum.",
                        MAX_TRANSACTION_VALUE / 1000
                    ),
                );
            }
            self.trader_active_transaction(item.id, false).await;
            self.trade_request_failed(id, tbs);
            return;
        }
        let fee = (total_cost as f64 * self.rules.r("Bazaar:ParcelDeliveryCostMod") as f64).round()
            as u64;
        if !self
            .cl(id)
            .is_some_and(|c| c.take_money_from_pp(total_cost + fee, false))
        {
            // the C++ logs a possible hack event
            self.trader_active_transaction(item.id, false).await;
            fail(self, tbs, INSUFFICIENT_FUNDS);
            return;
        }
        if let Some(c) = self.cl(id) {
            c.message(
                chat_color::RED,
                &format!("You paid {} for the parcel delivery.", money_string(fee)),
            );
        }

        let seller = {
            let n = tbs.seller_name;
            String::from_utf8_lossy(&pod::cstr(&n)).into_owned()
        };
        let augs = buy.augment_ids();
        let parcel = CharacterParcels {
            from_name: seller.clone(),
            note: "Delivered from a Bazaar Purchase".into(),
            sent_date: unix_now(),
            quantity: charges as u32,
            item_id: buy.id(),
            aug_slot_1: augs[0],
            aug_slot_2: augs[1],
            aug_slot_3: augs[2],
            aug_slot_4: augs[3],
            aug_slot_5: augs[4],
            aug_slot_6: augs[5],
            char_id: my_cid,
            slot_id: next_slot as u32,
            id: 0,
            ..Default::default()
        };
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<CharacterParcels>()
                .insert_one(&mut c, parcel.clone())
                .await
        }
        .await;
        let my_name = self
            .entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).into_owned())
            .unwrap_or_default();
        if r.as_ref().map_or(0, |p| p.id) == 0 {
            log!(
                Error,
                "Failed to add parcel to database.  From {} to {my_name} item {} quantity {}",
                parcel.from_name,
                parcel.item_id,
                parcel.quantity
            );
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::YELLOW,
                    "Unable to save parcel to the database. Please contact an administrator.",
                );
            }
            self.trader_active_transaction(item.id, false).await;
            fail(self, tbs, PURCHASE_FAILED);
            return;
        }

        // ReturnTraderReq: RoF+ names the item id
        let mut ret = *tbs;
        ret.item_id = buy.id();
        ret.quantity = quantity;
        ret.trader_id = id as u32;
        ret.already_sold = 0;
        if let Some(c) = self.cl(id) {
            c.queue(OP_TraderBuy, pod::to_vec(&ret));
        }

        // the buyer's mailbox: world tells the zone the parcel is there
        let mut ps: eq_rof2::structs::emu::Parcel_Struct = pod::zeroed();
        ps.item_slot = parcel.slot_id;
        pod::strn0cpy(&mut ps.send_to, my_name.as_bytes());
        self.world
            .send(crate::servertalk::OP_PARCEL_DELIVERY, &pod::to_vec(&ps));

        // the trader's row is gone, or the stack is smaller
        let db = self.db.clone();
        let (row_id, row_char, row_sn) = (item.id, item.char_id, item.item_sn);
        let all = item.item_charges <= quantity as i32 || !buy.is_stackable();
        let left = item.item_charges - quantity as i32;
        let r = async {
            let mut c = db.conn().await?;
            let repo = db.repo::<Trader>();
            if all {
                repo.delete_one(&mut c, row_id).await
            } else {
                repo.update_quantity(&mut c, row_char, row_sn, left as i16)
                    .await
            }
        }
        .await;
        ok(r, "TraderRepository::DeleteOne/UpdateQuantity");

        if self.rules.b("Bazaar:AuditTrail") {
            self.bazaar_audit_trail(&seller, &my_name, &buy.item.name(), quantity, price, 0)
                .await;
        }

        // ServerOP_BazaarPurchase: the trader's zone takes the item and pays the trader
        let mut m = pod::to_vec(tbs);
        for v in [
            augs[0],
            augs[1],
            augs[2],
            augs[3],
            augs[4],
            augs[5],
            my_cid,
            item.item_charges as u32,
            item.id as u32,
        ] {
            m.extend(v.to_le_bytes());
        }
        let mut name = [0u8; 64];
        let n = my_name.len().min(63);
        name[..n].copy_from_slice(&my_name.as_bytes()[..n]);
        m[20..84].copy_from_slice(&name);
        self.world.send(crate::servertalk::OP_BAZAAR_PURCHASE, &m);

        if let Some(c) = self.cl(id) {
            c.send_money_update();
        }
        if let Some(c) = self.entity.clients.get(&id) {
            let (cid, pp) = (c.character_id, c.pp.clone());
            crate::writer::save_currency(&self.writer, cid, &pp).await;
        }
    }

    /// ServerOP_BazaarPurchase: a customer bought from a trader of this zone by parcel; the item
    /// leaves the trader's inventory and the coin goes to the trader.
    pub async fn world_bazaar_purchase(&mut self, d: &[u8]) {
        if d.len() != BAZAAR_PURCHASE_SIZE {
            return;
        }
        let Ok(tbs) = eq_rof2::pod::read::<TraderBuy_Struct>(&d[..284]) else {
            return;
        };
        let (trader_cid, price, quantity) = (tbs.trader_id, tbs.price, tbs.quantity);
        let row_id = u32le(d, 316);
        let Some(trader) = self
            .entity
            .clients
            .iter()
            .find(|(_, c)| c.character_id == trader_cid)
            .map(|(i, _)| *i)
        else {
            log!(
                Trading,
                "Request trader_id [{trader_cid}] could not be found in this zone"
            );
            return;
        };
        let customer = self.entity.clients[&trader].bazaar.customer_id;
        if customer != 0
            && let Some(c) = self.cl(customer)
        {
            // CancelTraderTradeWindow
            c.queue(OP_ShopEnd, vec![]);
        }
        let sn = serial_of(&tbs) as i32;
        self.trader_active_transaction(u64::from(row_id), false)
            .await;
        self.remove_item_by_serial_number(trader, sn, quantity)
            .await;
        let total = price as u64 * quantity as u64;
        if let Some(c) = self.cl(trader) {
            c.add_money_to_pp(total, true);
            c.queue(OP_Trader, pod::to_vec(&tbs));
        }
        if let Some(c) = self.entity.clients.get(&trader) {
            let (cid, pp) = (c.character_id, c.pp.clone());
            crate::writer::save_currency(&self.writer, cid, &pp).await;
        }
    }
}

fn u32le(d: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
}

#[cfg(test)]
mod tests {
    use crate::itest::{dead_db, server};

    /// A client that leaves is nobody's customer and nobody's trader (the ids are reused).
    #[tokio::test]
    async fn a_removed_client_is_scrubbed_from_traders_and_customers() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let trader = s.client_new("127.0.0.1:1".parse().unwrap());
        let customer = s.client_new("127.0.0.1:2".parse().unwrap());
        s.cl(trader).unwrap().bazaar.trader = true;
        assert_eq!(
            s.with_customer(trader, customer),
            1,
            "a free trader takes the customer"
        );
        s.cl(customer).unwrap().bazaar.trader_id = trader;
        let other = s.client_new("127.0.0.1:3".parse().unwrap());
        assert_eq!(
            s.with_customer(trader, other),
            0,
            "a trader with a customer is busy"
        );
        s.remove_entity(customer, Some(1));
        assert_eq!(s.cl(trader).unwrap().bazaar.customer_id, 0);
        assert_eq!(
            s.with_customer(trader, other),
            1,
            "the trader is free again"
        );
        s.cl(other).unwrap().bazaar.trader_id = trader;
        s.remove_entity(trader, Some(1));
        assert_eq!(s.cl(other).unwrap().bazaar.trader_id, 0);
    }
}
