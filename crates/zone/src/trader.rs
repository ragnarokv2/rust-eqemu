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
//! Parcel delivery of a bazaar purchase is `buy_trader_item_outside_bazaar`; direct-to-inventory
//! delivery answers "not implemented", as upstream does. The barter / buyer system is barter.rs, the
//! player event logs are `pe_trader_sale` and `pe_trader_parcel_purchase`, the bazaar search itself
//! (with the shard trader ids of `Bazaar:UseAlternateBazaarSearch`) is bazaar.rs.

use crate::transfer_check::Transfer;
use eq_db_repos::tables::character_parcels::CharacterParcels;
use eq_db_repos::tables::trader::Trader;
use eq_rof2::ops::*;
use eq_rof2::structs::emu::{
    BecomeTrader_Struct, ClickTrader_Struct, Trader_ShowItems_Struct, Trader_Struct,
    TraderBuy_Struct, TraderClick_Struct, TraderPriceUpdate_Struct,
};

use crate::Server;
use crate::db::ok;
use crate::inventory::{InvOp, MoveItem, Save, chat_color, packet_type};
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

/// What a claim puts in `trader.active_transaction`, so that only its buyer gives the row back.
/// shortcut: the column is one byte, so buyers whose ids are equal modulo 255 share a mark; a wider
/// column if that ever frees a row it should not.
pub(crate) fn claim_mark(buyer: u32) -> u8 {
    (buyer % 255) as u8 + 1
}

/// The serial number text of a TraderBuy_Struct (Strings::ToUnsignedBigInt)
fn serial_of(tb: &TraderBuy_Struct) -> u64 {
    let s = tb.serial_number;
    String::from_utf8_lossy(&pod::cstr(&s))
        .trim()
        .parse()
        .unwrap_or(0)
}

/// BulkSendTraderInventory (trading.cpp:1024): the merchant slot (and count) of the packet are set for a stackable only;
/// `LoadSingleTraderItem` (zonedb.cpp:373) sets the slot for every item.
fn bulk_item_slot(inst: &mut ItemInstance) {
    if !inst.is_stackable() {
        inst.merchant_slot = 0;
    }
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
                    // nothing that cannot be traded is sold, whatever the table still lists
                    && it.item.NoDrop != 0
                    && it.is_droppable(true, inv.fv_no_drop_rule)
                    && !it.has_unrecorded()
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
        self.trader_listing(char_id).await.unwrap_or_default()
    }

    /// `trader_rows`, None when they could not be read.
    async fn trader_listing(&self, char_id: u32) -> Option<Vec<Trader>> {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Trader>()
                .get_where(&mut c, &format!("`char_id` = '{char_id}'"))
                .await
        }
        .await;
        ok(r.map(Some), "TraderRepository::GetWhere")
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
            // as upstream whatever World:FVNoDropFlag frees; what cannot be traded otherwise (attuned, a NO
            // DROP augment) is left unlisted below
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
        let fv = self.rules.i("World:FVNoDropFlag");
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
            if listed && inst.is_droppable(true, fv) && !inst.has_unrecorded() {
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
            } else if !listed {
                let m = format!(
                    "Item: {} has no price set. Please set a price and try again.",
                    inst.item.name()
                );
                cl.message(chat_color::RED, &m);
                valid = false;
            } else {
                let name = inst.item.name();
                let m = format!(
                    "Item: {name} is attuned or holds a NO DROP item, or carries custom data or an ornamentation a sale would lose, and was not put up for sale."
                );
                cl.message(chat_color::RED, &m);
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
            // only in trader mode, and never a no-drop item (starting trader mode refuses those): a listed
            // item can be bought from anywhere, by parcel
            let trading = self
                .entity
                .clients
                .get(&id)
                .is_some_and(|c| c.bazaar.trader);
            let item = found
                .and_then(|f| self.get_item(f.item_id))
                .filter(|i| trading && i.NoDrop != 0);
            let (Some(found), Some(item)) = (found, item) else {
                tpus.SubAction = PRICE_CHANGE_FAIL;
                self.queue_price_update(id, &tpus);
                self.trader_end_trader(id).await;
                log!(
                    Trading,
                    "Not put up for sale: not in the Trader Satchels, no-drop or not a trader"
                );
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
            let fv = self.rules.i("World:FVNoDropFlag");
            let mut added = vec![];
            for (i, s) in sat.iter().enumerate() {
                if s.item_id != found.item_id {
                    continue;
                }
                // nothing NO DROP or attuned goes on sale: trader mode refuses it, upstream's price
                // update lists it
                if self
                    .find_trader_item_by_serial(id, s.serial)
                    .and_then(|slot| self.entity.clients.get(&id)?.items.inv.get(slot))
                    .is_none_or(|it| !it.is_droppable(true, fv) || it.has_unrecorded())
                {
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
            // every copy was left out: nothing went on sale
            if added.is_empty() {
                tpus.SubAction = PRICE_CHANGE_FAIL;
                self.queue_price_update(id, &tpus);
                return;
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
            let Some(mut inst) = self.trader_row_item(r, true) else {
                continue;
            };
            bulk_item_slot(&mut inst);
            self.send_item_packet(customer, invslot::slotCursor, &inst, packet_type::MERCHANT);
        }
    }

    /// Client::SendSingleTraderItem
    async fn send_single_trader_item(&mut self, customer: u16, char_id: u32, serial: u32) {
        let rows: Vec<Trader> = self
            .trader_rows(char_id)
            .await
            .into_iter()
            // ZoneDatabase::LoadSingleTraderItem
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
        // the item is only taken when the table still lists it. Fixed vs C++: a list that could not
        // be read does not say it is gone (the customer has the item: the trader must not keep it)
        let listed = self.trader_listing(char_id).await;
        if listed
            .as_ref()
            .is_some_and(|l| !l.iter().any(|r| r.item_sn as i32 == serial))
        {
            log!(
                Trading,
                "No trader row for serial [{serial}]: nothing removed"
            );
            return;
        }
        if charges <= quantity || (charges <= 0 && quantity == 1) || !stackable {
            self.delete_item_in_inventory(trader, slot, quantity, false, true)
                .await;
            let Some(rows) = self.trader_listing(char_id).await.or(listed) else {
                self.nuke_trader_item(trader, slot, charges, quantity, customer, serial)
                    .await;
                self.trader_delete_where(format!(
                    "`char_id` = '{char_id}' AND `item_sn` = '{}'",
                    sn as u32
                ))
                .await;
                return;
            };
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
        let _ = left;
        let res = async {
            let mut c = db.conn().await?;
            // relative, so a concurrent change of the quantity is not overwritten
            eq_db_repos::repo::query_affected(
                &mut c,
                &format!(
                    "UPDATE `{}` SET item_charges = item_charges - {quantity}, listing_date = FROM_UNIXTIME({}) WHERE char_id = '{char_id}' AND item_sn = '{}' AND item_charges >= {quantity}",
                    db.t("trader"),
                    unix_now(),
                    sn as u32
                ),
            )
            .await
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
    }

    /// Takes a bought item back from a buyer whose copy was not saved. The saves this makes run after the
    /// one that was not, so a write that is only late does not leave a second copy.
    async fn unbuy(&mut self, id: u16, before: crate::barter::Snap, on_cursor: usize) {
        self.barter_rollback(id, before).await;
        let Some(c) = self.cl(id) else { return };
        if c.items.inv.cursor.len() <= on_cursor {
            return;
        }
        // a full inventory took it at the back of the cursor, which no packet takes back: the client reads it anew
        c.items.inv.cursor.truncate(on_cursor);
        c.kick("the purchase was not saved");
        self.inv_save(id, Save::Cursor).await;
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
        if trader == id {
            // nobody buys from themselves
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
        if !self.entity.clients.get(&trader).is_some_and(|c| {
            buy.item.NoDrop != 0
                && buy.is_droppable(true, c.items.inv.fv_no_drop_rule)
                // the removal below refuses it, so the trader would keep it
                && !buy.has_unrecorded()
        }) {
            self.trade_request_failed(id, tbs);
            return;
        }
        // one of a non-stackable item; of a stack the most the trader has
        let wanted = tbs.quantity;
        out.quantity = if !buy.is_stackable() || buy.charges <= 0 {
            1
        } else if (buy.charges as u32) < wanted {
            buy.charges as u32
        } else {
            wanted
        };
        // the price is what the trader listed, never what the client says; a client that saw an
        // other price (the trader changed it) is refused and browses again
        let trader_cid = self
            .entity
            .clients
            .get(&trader)
            .map_or(0, |c| c.character_id);
        let listed = self
            .trader_rows(trader_cid)
            .await
            .into_iter()
            .find(|r| r.item_sn == tbs.item_id)
            .map_or(0, |r| r.item_cost);
        let price = listed;
        if listed == 0 || tbs.price != listed {
            let sent = tbs.price;
            log!(
                Trading,
                "Bazaar: purchase refused, the client sent price [{sent}] and the trader listed [{listed}]"
            );
            self.trade_request_failed(id, tbs);
            return;
        }
        tbs.price = listed;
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
        let full = self.entity.clients.get(&id).map_or([0; 4], |c| c.purse());
        if !self
            .cl(id)
            .is_some_and(|c| c.take_money_from_pp(total, false))
        {
            self.pe_possible_hack(
                id,
                "Attempted to buy something in bazaar but did not have enough money.",
            );
            self.trade_request_failed(id, tbs);
            return;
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
        // what leaves the trader, as `find_and_nuke_trader_item` will leave it, and their pay
        let sold_slot = self.find_trader_item(trader, tbs.item_id as i32, out.quantity as u16);
        let was =
            sold_slot.and_then(|s| self.entity.clients.get(&trader)?.items.inv.get(s).cloned());
        let left = was
            .clone()
            .filter(|i| i.is_stackable() && i.charges > out.quantity as i16)
            .map(|mut i| {
                i.charges -= out.quantity as i16;
                i
            });
        let pay = [total % 10, total / 10 % 10, total / 100 % 10, total / 1000].map(|v| v as i64);
        let before = self.barter_snapshot(id);
        let on_cursor = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.items.inv.cursor.len());
        // both characters' halves are saved together (`SendTraderItem`, then what the trader loses)
        self.hold_sale(buyer_cid, trader_cid);
        self.hold_coin_change(id, full);
        self.send_trader_item(id, buy.id(), give, &t).await;
        if let Some(s) = sold_slot {
            self.hold_op(trader_cid, InvOp::Slot(s, left));
        }
        self.hold_op(trader_cid, InvOp::CoinChange(pay, rand::random()));
        let sale = self.take_held_saves(true);
        let got = self.writer.mark(buyer_cid);
        self.submit_sale(buyer_cid, trader_cid, sale, None).await;
        if !self.writer.landed(&got, "bazaar buy").await {
            // not confirmed: memory goes back, and so do the tables behind the sale should it still be
            // written (nothing is made when it was given up)
            self.hold_sale(buyer_cid, trader_cid);
            self.unbuy(id, before, on_cursor).await;
            let short = self.entity.clients.get(&id).map_or([0; 4], |c| c.purse());
            if let Some(c) = self.cl(id) {
                c.add_money_to_pp(total, true);
            }
            self.hold_coin_change(id, short);
            if let (Some(s), Some(was)) = (sold_slot, was) {
                self.hold_op(trader_cid, InvOp::Slot(s, Some(was)));
            }
            self.hold_op(
                trader_cid,
                InvOp::CoinChange(pay.map(|v| -v), rand::random()),
            );
            let undo = self.take_held_saves(true);
            self.submit_sale(buyer_cid, trader_cid, undo, Some(got))
                .await;
            if let Some(c) = self.entity.clients.get(&id) {
                let (cid, pp) = (c.character_id, c.saved_pp());
                crate::writer::save_currency(&self.writer, cid, &pp).await;
            }
            self.trade_request_failed(id, tbs);
            return;
        }
        // `Trader->AddMoneyToPP(.., true)` (trading.cpp:1463), here only once the sale stands: a sale that
        // is taken back has told the trader nothing
        if let Some(c) = self.cl(trader) {
            c.add_money_to_pp(total, true);
        }
        // SendTraderItem's Save, after `landed`: a refused row of another table is not the item's
        self.client_save(id, 0).await;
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
        // its save of the trader's slot writes again what the sale wrote
        self.find_and_nuke_trader_item(trader, tbs.item_id as i32, out.quantity as i16, id)
            .await;
        self.pe_trader_sale(id, trader, &buy, price, out.quantity, buy.charges as i32);
        // the buyer's alone: the trader's pay was saved with the sale
        if let Some(cl) = self.entity.clients.get(&id) {
            let (cid, pp) = (cl.character_id, cl.saved_pp());
            crate::writer::save_currency(&self.writer, cid, &pp).await;
        }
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
        let esc = eq_db_repos::escape;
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
                if self.entity.clients.get(&id).is_some_and(|c| c.buyer.active) {
                    self.trader_end_trader(id).await;
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat_color::RED,
                            "You cannot be a Trader and Buyer at the same time.",
                        );
                    }
                    return;
                }
                if self
                    .transfer_blocked(id, Transfer::PlayerMarket, None, true)
                    .await
                {
                    self.trader_end_trader(id).await;
                    return;
                }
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
                let trader_char = self.entity.clients.get(&trader).map(|c| c.character_id);
                let blocked = self
                    .transfer_blocked(id, Transfer::PlayerMarket, trader_char, true)
                    .await;
                let approval = if blocked {
                    0
                } else {
                    self.with_customer(trader, id)
                };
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
        // Bazaar:UseAlternateBazaarSearch: a shard's pseudo trader id becomes the character that has the item
        if self.rules.b("Bazaar:UseAlternateBazaarSearch")
            && tb.trader_id >= crate::bazaar::TRADER_CONVERT_ID
        {
            let instance = tb.trader_id - crate::bazaar::TRADER_CONVERT_ID;
            let Some((cid, name)) = self.trader_of_shard_item(instance, serial_of(&tb)).await
            else {
                log!(
                    Trading,
                    "Unable to convert trader id for {instance} and serial number {}.  Trader Buy aborted.",
                    serial_of(&tb)
                );
                return;
            };
            tb.trader_id = cid;
            pod::strn0cpy(&mut tb.seller_name, name.as_bytes());
        }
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
                let seller = String::from_utf8_lossy(&pod::cstr(&tb.seller_name)).into_owned();
                let seller_id = self.character_id_by_name(&seller).await;
                if self
                    .transfer_blocked(id, Transfer::PlayerMarket, Some(seller_id), true)
                    .await
                {
                    self.send_parcel_icon_status(id);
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
        let alt = self.rules.b("Bazaar:UseAlternateBazaarSearch");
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
            // Bazaar:UseAlternateBazaarSearch: only the traders of this shard reach a window
            let shows = !alt || (zone_id == BAZAAR_ZONE_ID && instance_id == my_instance);
            match action {
                act::TRADER_ON => {
                    out.action = act::ADD_TRADER_TO_BAZAAR_WINDOW;
                    if c.bazaar.trader_count < BAZAAR_TRADER_LIMIT && shows {
                        c.bazaar.trader_count += 1;
                        c.queue_connected(OP_BecomeTrader, pod::to_vec(&out));
                    }
                }
                act::TRADER_OFF => {
                    out.action = act::REMOVE_TRADER_FROM_BAZAAR_WINDOW;
                    if c.bazaar.trader_count <= BAZAAR_TRADER_LIMIT && shows {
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
/// `already_sold` of a ServerOP_BazaarPurchase: the request, the trader's zone done, or not served
const PURCHASE_REQUEST: u32 = 0;
const PURCHASE_DONE: u32 = 1;
const PURCHASE_REFUSED: u32 = 2;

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
    /// Give back a row `buyer` claimed (not one another buyer has claimed since): `listing_date`
    /// stays, so what other buyers saw is still what is listed.
    async fn release_trader_row(&self, row_id: u64, buyer: u32) {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            eq_db_repos::repo::query_affected(
                &mut c,
                &format!(
                    "UPDATE `{}` SET active_transaction = 0 WHERE id = {row_id} AND active_transaction = {}",
                    db.t("trader"),
                    claim_mark(buyer)
                ),
            )
            .await
        }
        .await;
        ok(r, "TraderRepository::UpdateActiveTransaction");
    }

    /// One statement claims a row for a purchase: of two buyers (in any zone process) only one
    /// finds `active_transaction = 0`.
    async fn claim_trader_row(&self, row_id: u64, buyer: u32) -> bool {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            eq_db_repos::repo::query_affected(
                &mut c,
                &format!(
                    "UPDATE `{}` SET active_transaction = {} WHERE id = {row_id} AND active_transaction = 0",
                    db.t("trader"),
                    claim_mark(buyer)
                ),
            )
            .await
        }
        .await;
        ok(r, "TraderRepository::ClaimForTransaction") == 1
    }

    /// The pending purchases of this zone's customers, by `trader` row: what the answer of the
    /// trader's zone completes or undoes.
    async fn row_by_id(&self, row_id: u64) -> Option<Trader> {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Trader>()
                .get_where(&mut c, &format!("`id` = {row_id} LIMIT 1"))
                .await
        }
        .await;
        ok(r, "TraderRepository::GetWhere").into_iter().next()
    }

    /// Client::BuyTraderItemOutsideBazaar: a purchase from the search window, delivered by parcel.
    /// The buyer's zone claims the row, takes the coin and asks the trader's zone (through world)
    /// to take the item and pay the trader; the parcel is made when that zone answers.
    pub(crate) async fn buy_trader_item_outside_bazaar(
        &mut self,
        id: u16,
        tbs: &mut TraderBuy_Struct,
    ) {
        let (trader_cid, serial) = (tbs.trader_id, serial_of(tbs) as u32);
        let my_cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        let fail = |this: &mut Server, tbs: &mut TraderBuy_Struct, sub: u32| {
            tbs.method = BAZAAR_BY_PARCEL;
            tbs.sub_action = sub;
            this.trade_request_failed(id, tbs);
        };
        if trader_cid == my_cid {
            fail(self, tbs, PURCHASE_FAILED);
            return;
        }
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
        if item.id == 0 || seen < item.listing_date || item.active_transaction != 0 {
            log!(
                Trading,
                "Attempt to purchase an item outside of the Bazaar trader_id [{trader_cid}] item serial_number [{serial}] The Traders data was outdated or the item is in a transaction."
            );
            fail(self, tbs, DATA_OUT_DATED);
            return;
        }
        // the price is the trader's, not the client's
        let (sent_price, listed) = (tbs.price, item.item_cost);
        if listed == 0 || sent_price != listed {
            log!(
                Trading,
                "Bazaar parcel purchase refused: the client sent price [{sent_price}] and the trader listed [{listed}]"
            );
            fail(self, tbs, DATA_OUT_DATED);
            return;
        }
        if !self.claim_trader_row(item.id, my_cid).await {
            log!(
                Trading,
                "Bazaar parcel purchase: another buyer holds item [{serial}]"
            );
            fail(self, tbs, DATA_OUT_DATED);
            return;
        }
        // from here the row is ours: every way out gives it back
        let claimed = item.id;
        let Some(item) = self.row_by_id(claimed).await else {
            self.release_trader_row(claimed, my_cid).await;
            fail(self, tbs, DATA_OUT_DATED);
            return;
        };
        self.load_trader_items(std::slice::from_ref(&item)).await;
        let Some(buy) = self.trader_row_item(&item, false) else {
            log!(
                Trading,
                "Unable to find item id [{}] item_sn [{}] on trader",
                item.item_id,
                item.item_sn
            );
            self.release_trader_row(item.id, my_cid).await;
            fail(self, tbs, PURCHASE_FAILED);
            return;
        };
        let next_slot = self.find_next_free_parcel_slot(my_cid).await;
        if next_slot == crate::inventory_profile::INVALID_INDEX as i32 {
            self.release_trader_row(item.id, my_cid).await;
            fail(self, tbs, TOO_MANY_PARCELS);
            return;
        }

        // what is bought: one of a plain item (its charges go with it), up to the stack otherwise
        let mut charges = tbs.quantity as i32;
        let quantity;
        if !buy.is_stackable() {
            charges = if buy.charges <= 0 {
                1
            } else {
                buy.charges as i32
            };
            quantity = 1u32;
        } else {
            if charges <= 0 {
                self.release_trader_row(item.id, my_cid).await;
                fail(self, tbs, PURCHASE_FAILED);
                return;
            }
            charges = charges.min(item.item_charges);
            quantity = charges as u32;
        }
        tbs.quantity = quantity;
        let price = listed;
        tbs.price = price;
        let total_cost = price as u64 * quantity as u64;
        if total_cost == 0 || total_cost > MAX_TRANSACTION_VALUE {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::RED,
                    &format!(
                        "That would exceed the single transaction limit of {} platinum.",
                        MAX_TRANSACTION_VALUE / 1000
                    ),
                );
            }
            self.release_trader_row(item.id, my_cid).await;
            self.trade_request_failed(id, tbs);
            return;
        }
        let fee = self.parcel_delivery_fee(total_cost);
        if !self
            .cl(id)
            .is_some_and(|c| c.take_money_from_pp(total_cost + fee, false))
        {
            let who = self.name_of(id);
            self.pe_possible_hack(
                id,
                &format!(
                    "{who} attempted to buy {} in bazaar but did not have enough money.",
                    buy.item.name()
                ),
            );
            self.release_trader_row(item.id, my_cid).await;
            fail(self, tbs, INSUFFICIENT_FUNDS);
            return;
        }
        if let Some(c) = self.entity.clients.get(&id) {
            let (cid, pp) = (c.character_id, c.saved_pp());
            crate::writer::save_currency(&self.writer, cid, &pp).await;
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
        self.pe_trader_parcel_purchase(
            id,
            &buy,
            tbs.trader_id,
            &seller,
            price,
            quantity,
            if buy.is_stackable() { 1 } else { charges },
            total_cost,
        );
        let my_name = self
            .entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).into_owned())
            .unwrap_or_default();
        let augs = buy.augment_ids();
        self.bazaar_pending.insert(
            item.id,
            PendingParcelBuy {
                buyer_cid: my_cid,
                buyer_name: my_name.clone(),
                tbs: *tbs,
                item_id: buy.id(),
                item_name: buy.item.name(),
                quantity,
                price,
                paid: total_cost + fee,
                seller,
            },
        );

        // ServerOP_BazaarPurchase: the trader's zone takes the item and pays the trader
        let mut req = *tbs;
        req.already_sold = PURCHASE_REQUEST;
        let mut m = pod::to_vec(&req);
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
    }

    fn parcel_delivery_fee(&self, total: u64) -> u64 {
        (total as f64 * self.rules.r("Bazaar:ParcelDeliveryCostMod") as f64).round() as u64
    }

    /// ServerOP_BazaarPurchase, by what `already_sold` says: a request for this zone's trader, the
    /// answer (done, or the trader could not be served) for this zone's pending buyer.
    pub async fn world_bazaar_purchase(&mut self, d: &[u8]) {
        if d.len() != BAZAAR_PURCHASE_SIZE {
            return;
        }
        let Ok(tbs) = eq_rof2::pod::read::<TraderBuy_Struct>(&d[..284]) else {
            return;
        };
        let marker = tbs.already_sold;
        let row_id = u32le(d, 316);
        match marker {
            PURCHASE_REQUEST => self.bazaar_purchase_request(d, tbs, row_id).await,
            PURCHASE_DONE | PURCHASE_REFUSED => {
                self.bazaar_purchase_answer(d, row_id, marker == PURCHASE_DONE)
                    .await
            }
            _ => {}
        }
    }

    fn bazaar_answer(&mut self, d: &[u8], marker: u32) {
        let mut m = d.to_vec();
        m[272..276].copy_from_slice(&marker.to_le_bytes());
        self.world.send(crate::servertalk::OP_BAZAAR_PURCHASE, &m);
    }

    /// The trader's zone: the parcel, the item off the trader, the pay and the row in one save; answer.
    async fn bazaar_purchase_request(&mut self, d: &[u8], tbs: TraderBuy_Struct, row_id: u32) {
        let (trader_cid, quantity, price) = (tbs.trader_id, tbs.quantity, tbs.price);
        let sn = serial_of(&tbs) as i32;
        let trader = self
            .entity
            .clients
            .iter()
            .find(|(_, c)| c.character_id == trader_cid)
            .map(|(i, _)| *i);
        // the row says what it costs and that this purchase holds it
        let row = self.row_by_id(u64::from(row_id)).await;
        let ok_row = row.as_ref().filter(|r| {
            r.active_transaction != 0
                && r.char_id == trader_cid
                && r.item_sn as i32 == sn
                && price > 0
                && quantity > 0
                && quantity as i32 <= r.item_charges.max(1)
        });
        let (Some(trader), Some(row)) = (trader, ok_row) else {
            log!(
                Trading,
                "Request trader_id [{trader_cid}] could not be served in this zone"
            );
            self.bazaar_answer(d, PURCHASE_REFUSED);
            return;
        };
        // the item as it is now, which has to be the one the buyer's zone described and was paid for
        let units = |c: i16| c.max(1) as u32;
        let augs: [u32; 6] = std::array::from_fn(|i| u32le(d, 284 + 4 * i));
        let held = self
            .find_trader_item(trader, sn, quantity as u16)
            .and_then(|slot| self.entity.clients[&trader].items.inv.get(slot))
            .filter(|i| {
                i.id() == row.item_id
                    && i.augment_ids() == augs
                    && (i.is_stackable() || units(i.charges) == units(row.item_charges as i16))
            })
            .map(|i| {
                if i.is_stackable() {
                    quantity
                } else {
                    units(i.charges)
                }
            });
        let Some(charges) = held else {
            self.bazaar_answer(d, PURCHASE_REFUSED);
            return;
        };
        // one transaction: the buyer's parcel, the item off the trader, the pay and the trader's row. A full
        // mailbox or a refused write ends the sale with nothing changed.
        let buyer_cid = u32le(d, 308);
        let parcel_slot = self.find_next_free_parcel_slot(buyer_cid).await;
        if parcel_slot < 0 {
            self.bazaar_answer(d, PURCHASE_REFUSED);
            return;
        }
        let seller = {
            let n = tbs.seller_name;
            String::from_utf8_lossy(&pod::cstr(&n)).into_owned()
        };
        let parcel = CharacterParcels {
            from_name: seller,
            note: "Delivered from a Bazaar Purchase".into(),
            sent_date: unix_now(),
            quantity: charges,
            item_id: row.item_id,
            aug_slot_1: augs[0],
            aug_slot_2: augs[1],
            aug_slot_3: augs[2],
            aug_slot_4: augs[3],
            aug_slot_5: augs[4],
            aug_slot_6: augs[5],
            char_id: buyer_cid,
            slot_id: parcel_slot as u32,
            id: 0,
            ..Default::default()
        };
        // the sale writes the trader's side itself: what they have queued goes first, or nothing is sold
        if self
            .writer
            .wait_at(trader_cid, "bazaar sale")
            .await
            .is_err()
        {
            self.bazaar_answer(d, PURCHASE_REFUSED);
            return;
        }
        let Some(c) = self.entity.clients.get(&trader) else {
            return;
        };
        // a purse that was never read cannot be paid into
        if !c.items.loaded || !c.currency_loaded {
            self.bazaar_answer(d, PURCHASE_REFUSED);
            return;
        }
        let mut after = c.items.inv.clone();
        let taken = Self::take_by_serial(&mut after, sn, quantity);
        let total = price as u64 * quantity as u64;
        let db = self.db.clone();
        let sql = if row.item_charges <= quantity as i32 {
            format!("DELETE FROM `{}` WHERE id = {}", db.t("trader"), row.id)
        } else {
            format!(
                "UPDATE `{}` SET item_charges = item_charges - {quantity}, active_transaction = 0, listing_date = FROM_UNIXTIME({}) WHERE id = {}",
                db.t("trader"),
                unix_now(),
                row.id
            )
        };
        self.hold_pay(trader_cid);
        for &(slot, _) in &taken {
            self.hold_op(trader_cid, crate::inventory::slot_save(&after, slot));
        }
        self.hold_coin_plus(trader, total);
        self.hold_op(trader_cid, InvOp::Sql(sql));
        let mut sender = crate::parcels::Sender {
            cid: trader_cid,
            ops: self.take_held_saves(true),
            unknown: false,
        };
        let r = async {
            let mut c = db.conn().await?;
            let out = parcel.clone();
            crate::parcels::write_parcel(&db, &mut c, out, Vec::new(), Some(&mut sender)).await
        }
        .await;
        let written = ok(r, "CharacterParcelsRepository::InsertOne") != 0;
        // shortcut: a COMMIT that cannot be read back goes on as made, but the pay is not saved below: if
        // it was not made the trader keeps the item unpaid and the buyer has paid for nothing; if it was, the
        // pay is already in the tables. The log has it. A durable check would settle it.
        if !written && !sender.unknown {
            self.bazaar_answer(d, PURCHASE_REFUSED);
            return;
        }
        if !written {
            log!(
                Error,
                "Bazaar sale of item [{}] x [{quantity}] serial [{sn}] of trader [{trader_cid}] to [{buyer_cid}] for [{total}] copper may not be saved",
                row.item_id
            );
        }
        let customer = self.entity.clients[&trader].bazaar.customer_id;
        if customer != 0
            && let Some(c) = self.cl(customer)
        {
            // CancelTraderTradeWindow
            c.queue(OP_ShopEnd, vec![]);
        }
        // memory follows the tables; the saves above are these
        for (slot, charges) in taken {
            self.delete_item_in_inventory(trader, slot, charges, true, false)
                .await;
        }
        let mut paid = tbs;
        paid.price = price;
        if let Some(c) = self.cl(trader) {
            c.add_money_to_pp(total, true);
            c.queue(OP_Trader, pod::to_vec(&paid));
            if !written {
                // they come in again with what the tables say: the pay above is not saved over it
                c.currency_loaded = false;
                c.world_kick();
            }
        }
        self.bazaar_answer(d, PURCHASE_DONE);
        // the buyer's mailbox: world tells the zone the parcel is there
        let mut ps: eq_rof2::structs::emu::Parcel_Struct = pod::zeroed();
        ps.item_slot = parcel.slot_id;
        let name = tbs.buyer_name;
        pod::strn0cpy(&mut ps.send_to, pod::cstr(&name).as_ref());
        self.world
            .send(crate::servertalk::OP_PARCEL_DELIVERY, &pod::to_vec(&ps));
    }

    /// The buyer's zone: the trader's zone wrote the parcel and took the item, or did neither (give the coin
    /// back and free the row). `message` is what both zones know of the purchase.
    async fn bazaar_purchase_answer(&mut self, message: &[u8], row_id: u32, done: bool) {
        // a row freed and claimed again has another buyer's purchase pending
        let buyer_cid = u32le(message, 308);
        let row = u64::from(row_id);
        let pending = match self.bazaar_pending.get(&row) {
            Some(p) if p.buyer_cid == buyer_cid => self.bazaar_pending.remove(&row),
            _ => None,
        };
        let buyer = self
            .entity
            .clients
            .iter()
            .find(|(_, c)| c.character_id == buyer_cid)
            .map(|(i, _)| *i);
        if !done {
            // a buyer who zoned while the answer was on its way left the pending purchase behind: the
            // message says what was paid
            let paid = match (
                &pending,
                eq_rof2::pod::read::<TraderBuy_Struct>(&message[..284]),
            ) {
                (Some(p), _) => p.paid,
                (None, Ok(t)) => {
                    let total = u64::from(t.price) * u64::from(t.quantity);
                    total + self.parcel_delivery_fee(total)
                }
                (None, Err(_)) => return,
            };
            self.release_trader_row(row, buyer_cid).await;
            // (a buyer still zoning in has no purse to add to yet: the row takes it)
            let loaded = buyer.filter(|b| {
                self.entity
                    .clients
                    .get(b)
                    .is_some_and(|c| c.currency_loaded)
            });
            self.refund_cp(buyer_cid, loaded, paid).await;
            if let (Some(b), Some(p)) = (buyer, pending) {
                let mut t = p.tbs;
                t.method = BAZAAR_BY_PARCEL;
                t.sub_action = PURCHASE_FAILED;
                self.trade_request_failed(b, &t);
            }
            return;
        }
        let Some(p) = pending else {
            log!(
                Trading,
                "Bazaar purchase answer for row [{row_id}] with nobody waiting for it"
            );
            return;
        };
        // ReturnTraderReq: RoF+ names the item id
        if let Some(b) = buyer {
            let mut ret = p.tbs;
            ret.item_id = p.item_id;
            ret.quantity = p.quantity;
            ret.trader_id = b as u32;
            ret.already_sold = 0;
            if let Some(c) = self.cl(b) {
                c.queue(OP_TraderBuy, pod::to_vec(&ret));
                c.send_money_update();
            }
        }
        if self.rules.b("Bazaar:AuditTrail") {
            self.bazaar_audit_trail(
                &p.seller,
                &p.buyer_name,
                &p.item_name,
                p.quantity,
                p.price,
                0,
            )
            .await;
        }
    }

    /// Coin back to a buyer, online or not.
    async fn refund_cp(&mut self, cid: u32, online: Option<u16>, cp: u64) {
        if let Some(b) = online {
            if let Some(c) = self.cl(b) {
                c.add_money_to_pp(cp, true);
            }
            if let Some(c) = self.entity.clients.get(&b) {
                let (cid, pp) = (c.character_id, c.saved_pp());
                crate::writer::save_currency(&self.writer, cid, &pp).await;
            }
            return;
        }
        // the queue drops it for a locked character (`lock_character`): the log is what is left of the debt
        if self.writer.is_locked(cid) {
            log!(
                Error,
                "bazaar refund not written, the character is locked: [{cid}] is owed [{cp}] copper"
            );
        }
        // behind what the buyer left queued here, which holds the purse from before
        let move_id = rand::random();
        self.writer
            .submit_always(cid, move |db| async move {
                db.add_character_copper(cid, cp, move_id).await;
            })
            .await;
    }
}

/// A parcel purchase waiting for the trader's zone (`Server::bazaar_pending`, by `trader` row).
#[derive(Clone)]
pub struct PendingParcelBuy {
    pub buyer_cid: u32,
    pub buyer_name: String,
    pub tbs: TraderBuy_Struct,
    pub item_id: u32,
    pub item_name: String,
    pub quantity: u32,
    pub price: u32,
    /// the coin taken: price times quantity and the delivery fee
    pub paid: u64,
    pub seller: String,
}

fn u32le(d: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
}

#[cfg(test)]
mod tests {
    use super::bulk_item_slot;
    #[test]
    fn the_bulk_list_gives_a_merchant_slot_to_stackables_only() {
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1;
        let mut one = crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(d),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        one.merchant_slot = 77;
        bulk_item_slot(&mut one);
        assert_eq!(one.merchant_slot, 0);
        d.Stackable = 1;
        d.StackSize = 20;
        let mut stack = crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(d),
            5,
            &mut crate::item_instance::Serials::default(),
        );
        stack.merchant_slot = 77;
        bulk_item_slot(&mut stack);
        assert_eq!(stack.merchant_slot, 77);
    }

    use super::{PURCHASE_REFUSED, PendingParcelBuy, TraderBuy_Struct};
    use crate::itest::{dead_db, server};
    use eq_rof2::pod;

    /// A refusal that arrives after another buyer has claimed the row frees only its own claim.
    #[tokio::test]
    async fn a_refusal_does_not_free_a_row_another_buyer_has_claimed() {
        use mysql_async::prelude::Queryable;
        crate::itest::with_scratch(&[("trader", "")], |db| async move {
            let (mut s, _rx) = server(0, db.clone(), vec![]);
            db.raw(&format!(
                "INSERT INTO {} (id, char_id, item_id, item_sn, item_charges, item_cost, active_transaction) VALUES (7, 991001, 2, 77, 1, 100, 0)",
                db.t("trader")
            ))
            .await;
            assert!(s.claim_trader_row(7, 991002).await);
            let refusal = |buyer: u32| {
                let mut d = vec![0u8; 512];
                d[308..312].copy_from_slice(&buyer.to_le_bytes());
                d
            };
            let mut c = db.conn().await.unwrap();
            let claim = format!("SELECT active_transaction != 0 FROM {}", db.t("trader"));
            s.bazaar_purchase_answer(&refusal(991003), 7, false).await;
            assert_eq!(c.query::<u8, _>(&claim).await.unwrap(), vec![1]);
            s.bazaar_purchase_answer(&refusal(991002), 7, false).await;
            assert_eq!(c.query::<u8, _>(&claim).await.unwrap(), vec![0]);
        })
        .await;
    }

    /// The customer has the item by the time it leaves the trader: a trader list that cannot be read
    /// does not leave the trader with it too.
    #[tokio::test]
    async fn a_sold_item_leaves_the_trader_when_the_listing_cannot_be_read() {
        use crate::inventory_profile::{InventoryProfile, invslot};
        use crate::item_instance::ItemInstance;
        let (mut s, customer, _) = crate::spell_effects::tests::zone_fixture();
        let trader = s.client_new("127.0.0.1:1".parse().unwrap());
        let mut satchel: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        (satchel.ID, satchel.ItemClass, satchel.BagSlots) = (1, 1, 4);
        satchel.BagType = super::item_const::BAG_TYPE_TRADERS_SATCHEL;
        let mut sold: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        (sold.ID, sold.NoDrop) = (2, 1);
        let mut bag = ItemInstance::new(std::sync::Arc::new(satchel), 1, &mut s.items.serials);
        let sold = ItemInstance::new(std::sync::Arc::new(sold), 1, &mut s.items.serials);
        let serial = sold.serial_number;
        bag.put(0, sold);
        let c = s.cl(trader).unwrap();
        c.items.loaded = true;
        c.items.inv.put_item(invslot::GENERAL_BEGIN, bag);
        let slot = InventoryProfile::calc_slot_id2(invslot::GENERAL_BEGIN, 0);
        assert!(s.cl(trader).unwrap().items.inv.get(slot).is_some());
        s.find_and_nuke_trader_item(trader, serial, 1, customer)
            .await;
        assert!(s.cl(trader).unwrap().items.inv.get(slot).is_none());
    }

    /// A claim on a row that then cannot be read is given back.
    #[tokio::test]
    async fn a_claimed_row_that_cannot_be_read_is_freed() {
        use mysql_async::prelude::Queryable;
        crate::itest::with_scratch(&[("trader", "")], |db| async move {
            let (through, faults) = crate::itest::db_through_proxy(&db).await;
            let (mut s, _rx) = server(0, through, vec![]);
            let id = s.client_new("127.0.0.1:1".parse().unwrap());
            s.cl(id).unwrap().character_id = 991002;
            db.raw(&format!(
                "INSERT INTO {} (id, char_id, item_id, item_sn, item_charges, item_cost, active_transaction) VALUES (1, 991001, 2, 77, 1, 100, 0)",
                db.t("trader")
            ))
            .await;
            let mut buy: TraderBuy_Struct = eq_rof2::pod::zeroed();
            (buy.trader_id, buy.price, buy.quantity) = (991001, 100, 1);
            super::pod::strn0cpy(&mut buy.serial_number, b"77");
            *faults.lose_reply_to.lock().unwrap() = Some("`id` = 1 LIMIT 1");
            s.buy_trader_item_outside_bazaar(id, &mut buy).await;
            assert!(faults.lose_reply_to.lock().unwrap().is_none(), "the read was not reached");
            let mut c = db.conn().await.unwrap();
            let claimed: Vec<u8> = c
                .query(format!("SELECT active_transaction FROM {}", db.t("trader")))
                .await
                .unwrap();
            assert_eq!(claimed, vec![0]);
        })
        .await;
    }

    /// An answer for a row is not another buyer's pending purchase: the row can have been claimed again. The
    /// buyer it names gets back what it says was paid.
    #[tokio::test]
    async fn a_purchase_answer_is_matched_by_buyer_as_well_as_row() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let id = s.client_new("127.0.0.1:1".parse().unwrap());
        {
            let c = s.cl(id).unwrap();
            c.character_id = 10;
            c.currency_loaded = true;
        }
        s.bazaar_pending.insert(
            7,
            PendingParcelBuy {
                buyer_cid: 9,
                buyer_name: "Other".into(),
                tbs: pod::zeroed(),
                item_id: 1,
                item_name: String::new(),
                quantity: 1,
                price: 500,
                paid: 500,
                seller: String::new(),
            },
        );
        let mut tbs: TraderBuy_Struct = pod::zeroed();
        tbs.price = 100;
        tbs.quantity = 2;
        tbs.already_sold = PURCHASE_REFUSED;
        let mut m = pod::to_vec(&tbs);
        for v in [0, 0, 0, 0, 0, 0, 10, 7, 0u32] {
            m.extend(v.to_le_bytes());
        }
        s.world_bazaar_purchase(&m).await;
        assert!(
            s.bazaar_pending.contains_key(&7),
            "9's purchase is still open"
        );
        let pp = &s.cl(id).unwrap().pp;
        let coin = 1000 * pp.platinum + 100 * pp.gold + 10 * pp.silver + pp.copper;
        let fee = s.parcel_delivery_fee(200) as i32;
        assert_eq!(coin, 200 + fee);
    }

    /// The coin of a refused purchase for a buyer who is not in this zone lands after the saves they left
    /// queued here, which would otherwise write the purse from before over it.
    #[tokio::test]
    async fn a_refund_for_a_buyer_who_left_is_not_overwritten_by_their_queued_save() {
        use mysql_async::prelude::Queryable;
        crate::itest::with_scratch(
            &[("character_currency", ""), ("data_buckets", "")],
            |db| async move {
                let (mut s, _rx) = server(0, db.clone(), vec![]);
                s.writer = crate::writer::DbWriter::new(db.clone());
                s.writer
                    .submit(9, |db| async move {
                        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                        let mut pp: crate::structs::emu::PlayerProfile_Struct =
                            crate::pod::zeroed();
                        pp.copper = 5;
                        db.save_character_currency(9, &mut pp).await;
                    })
                    .await;
                let mut tbs: TraderBuy_Struct = pod::zeroed();
                tbs.price = 100;
                tbs.quantity = 2;
                tbs.already_sold = PURCHASE_REFUSED;
                let mut m = pod::to_vec(&tbs);
                for v in [0, 0, 0, 0, 0, 0, 9, 7, 0u32] {
                    m.extend(v.to_le_bytes());
                }
                s.world_bazaar_purchase(&m).await;
                s.writer.flush(9).await.unwrap();
                let copper: Option<u64> = db
                    .conn()
                    .await
                    .unwrap()
                    .query_first(format!(
                        "SELECT copper FROM {} WHERE id = 9",
                        db.t("character_currency")
                    ))
                    .await
                    .unwrap();
                let paid = 5 + 200 + s.parcel_delivery_fee(200);
                assert_eq!(copper, Some(paid));
                // a run again after its reply was lost finds the id used
                let mut c = db.conn().await.unwrap();
                c.query_drop(format!(
                    "INSERT INTO {} (`key`, value) VALUES ('rust-coin-1', '1')",
                    db.t("data_buckets")
                ))
                .await
                .unwrap();
                db.add_character_copper(9, 40, 1).await;
                let copper: Option<u64> = c
                    .query_first(format!(
                        "SELECT copper FROM {} WHERE id = 9",
                        db.t("character_currency")
                    ))
                    .await
                    .unwrap();
                assert_eq!(copper, Some(paid), "the move was made once");
                // whoever locked the buyer has their rows: the refund is not written past the lock
                s.writer.lock_character(9);
                s.world_bazaar_purchase(&m).await;
                s.writer.flush(9).await.unwrap();
                let copper: Option<u64> = c
                    .query_first(format!(
                        "SELECT copper FROM {} WHERE id = 9",
                        db.t("character_currency")
                    ))
                    .await
                    .unwrap();
                assert_eq!(copper, Some(paid), "a locked character's row is left");
            },
        )
        .await;
    }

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

    /// A NO DROP or attuned item in a satchel is not listed by a price update either (trader mode refuses
    /// it): a listed item can be bought.
    #[tokio::test]
    async fn a_price_update_does_not_list_a_no_drop_item() {
        use mysql_async::prelude::Queryable;
        crate::itest::with_scratch(&[("trader", "")], |db| async move {
            let (mut s, _rx) = server(0, db.clone(), vec![]);
            let id = s.client_new("127.0.0.1:1".parse().unwrap());
            s.cl(id).unwrap().character_id = 1;
            let mut serials = crate::item_instance::Serials::default();
            let item = |id: u32, no_drop: u8, serials: &mut crate::item_instance::Serials| {
                let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
                (d.ID, d.NoDrop) = (id, no_drop);
                if id == 1 {
                    d.ItemClass = 1;
                    d.BagSlots = 8;
                    d.BagType = super::item_const::BAG_TYPE_TRADERS_SATCHEL;
                }
                crate::item_instance::ItemInstance::new(std::sync::Arc::new(d), 1, serials)
            };
            let mut source = crate::item_data::DbItems::default();
            for (id, no_drop) in [(2, 0), (3, 1), (4, 1)] {
                source.insert(*item(id, no_drop, &mut serials).item);
            }
            s.items.source = Box::new(source);
            let satchel = super::invslot::GENERAL_BEGIN;
            let bag = item(1, 1, &mut serials);
            s.cl(id).unwrap().items.inv.put_item(satchel, bag);
            // NO DROP, attuned, tradable, and the tradable one again out of trader mode
            let mut listed = vec![];
            let mut answers = vec![];
            for (x, (item_id, no_drop, attuned)) in [(2, 0, false), (3, 1, true), (4, 1, false)]
                .into_iter()
                .enumerate()
            {
                let mut it = item(item_id, no_drop, &mut serials);
                it.attuned = attuned;
                let serial = it.serial_number;
                let slot = super::InventoryProfile::calc_slot_id2(satchel, x as u8);
                s.cl(id).unwrap().items.inv.put_item(slot, it);
                let mut p = vec![0u8; 24];
                p[0..4].copy_from_slice(&super::act::PRICE_UPDATE.to_le_bytes());
                p[8..12].copy_from_slice(&serial.to_le_bytes());
                p[16..20].copy_from_slice(&500u32.to_le_bytes());
                if item_id == 4 {
                    // outside trader mode nothing is put up for sale
                    s.cl(id).unwrap().bazaar.trader = false;
                    s.handle_trader(id, &p).await;
                    let mut c = db.conn().await.unwrap();
                    let none = c
                        .query::<u32, _>(format!("SELECT item_id FROM {}", db.t("trader")))
                        .await
                        .unwrap();
                    assert!(none.is_empty(), "{none:?}");
                }
                s.cl(id).unwrap().bazaar.trader = true;
                s.cl(id).unwrap().outbox.clear();
                s.handle_trader(id, &p).await;
                // TraderPriceUpdate_Struct.SubAction
                let reply = &s.cl(id).unwrap().outbox;
                let reply = reply
                    .iter()
                    .find(|(o, _)| *o == eq_rof2::ops::OP_Trader)
                    .expect("an answer");
                answers.push(u32::from_le_bytes(reply.1[4..8].try_into().unwrap()));
                let mut c = db.conn().await.unwrap();
                listed = c
                    .query::<u32, _>(format!(
                        "SELECT item_id FROM {} ORDER BY item_id",
                        db.t("trader")
                    ))
                    .await
                    .unwrap();
            }
            assert_eq!(listed, [4]);
            assert_eq!(
                answers,
                [
                    super::PRICE_CHANGE_FAIL,
                    super::PRICE_CHANGE_FAIL,
                    super::PRICE_CHANGE_ADD
                ]
            );
        })
        .await;
    }

    /// What trades is found by its serial; the same item attuned, or NO DROP, is not.
    #[tokio::test]
    async fn a_tradable_item_is_found_in_the_satchel() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let id = s.client_new("127.0.0.1:1".parse().unwrap());
        let mut bag: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        (bag.ID, bag.ItemClass, bag.BagSlots) = (1, 1, 8);
        bag.BagType = super::item_const::BAG_TYPE_TRADERS_SATCHEL;
        let mut serials = crate::item_instance::Serials::default();
        let satchel = super::invslot::GENERAL_BEGIN;
        let bag = crate::item_instance::ItemInstance::new(bag.into(), 1, &mut serials);
        s.cl(id).unwrap().items.inv.put_item(satchel, bag);
        let slot = super::InventoryProfile::calc_slot_id2(satchel, 0);
        for (no_drop, attuned, found) in [(1, false, Some(slot)), (1, true, None), (0, false, None)]
        {
            let mut thing: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            (thing.ID, thing.NoDrop) = (2, no_drop);
            let mut it = crate::item_instance::ItemInstance::new(thing.into(), 1, &mut serials);
            it.attuned = attuned;
            let serial = it.serial_number;
            s.cl(id).unwrap().items.inv.put_item(slot, it);
            assert_eq!(
                s.find_trader_item(id, serial, 1),
                found,
                "{no_drop} {attuned}"
            );
        }
    }

    /// `TraderStartTrader` refuses a NO DROP item whatever World:FVNoDropFlag frees; an attuned item (which the
    /// C++ lists) stops nothing and is neither listed nor sold.
    #[tokio::test]
    async fn an_attuned_item_is_not_sold() {
        use mysql_async::prelude::Queryable;
        crate::itest::with_scratch(&[("trader", "")], |db| async move {
            let (mut s, _rx) = server(0, db.clone(), vec![]);
            s.rules.set("World:FVNoDropFlag", "1");
            let id = s.client_new("127.0.0.1:1".parse().unwrap());
            s.cl(id).unwrap().character_id = 1;
            s.cl(id).unwrap().items.inv.fv_no_drop_rule = 1;
            let mut bag: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            (bag.ID, bag.ItemClass, bag.BagSlots) = (1, 1, 8);
            bag.BagType = super::item_const::BAG_TYPE_TRADERS_SATCHEL;
            let mut serials = crate::item_instance::Serials::default();
            let satchel = super::invslot::GENERAL_BEGIN;
            let make = |d, serials: &mut crate::item_instance::Serials| {
                crate::item_instance::ItemInstance::new(std::sync::Arc::new(d), 1, serials)
            };
            let bag = make(bag, &mut serials);
            s.cl(id).unwrap().items.inv.put_item(satchel, bag);
            let slot = super::InventoryProfile::calc_slot_id2(satchel, 0);
            // (NoDrop 0 and FVNoDrop 0: freed by the FV rule), then an attuned tradable item
            let mut listed = vec![];
            // the last has custom data, which no `trader` row holds. Before, it was listed and sold without it.
            for (no_drop, attuned, custom) in
                [(0, false, false), (1, true, false), (1, false, true)]
            {
                let mut thing: crate::item_data::ItemData = eq_rof2::pod::zeroed();
                (thing.ID, thing.NoDrop) = (2, no_drop);
                let mut it = make(thing, &mut serials);
                it.attuned = attuned;
                if custom {
                    it.custom_data.insert("maker".into(), "me".into());
                }
                let serial = it.serial_number;
                s.cl(id).unwrap().items.inv.put_item(slot, it);
                // ClickTrader_Struct: the first serial and its price
                let mut p = vec![0u8; size_of::<super::ClickTrader_Struct>()];
                p[0..4].copy_from_slice(&super::act::TRADER_ON.to_le_bytes());
                let at = core::mem::offset_of!(super::ClickTrader_Struct, serial_number);
                p[at..at + 8].copy_from_slice(&i64::from(serial).to_le_bytes());
                s.handle_trader(id, &p).await;
                let mut c = db.conn().await.unwrap();
                let rows: Vec<u32> = c
                    .query(format!("SELECT item_id FROM {}", db.t("trader")))
                    .await
                    .unwrap();
                listed.push((s.cl(id).unwrap().bazaar.trader, rows.len()));
                assert_eq!(s.find_trader_item(id, serial, 1), None, "not sold");
                let told = s.cl(id).unwrap().outbox.iter().any(|(_, b)| {
                    String::from_utf8_lossy(b).contains("attuned or holds a NO DROP item")
                });
                assert_eq!(told, attuned || custom);
                s.cl(id).unwrap().outbox.clear();
            }
            assert_eq!(listed, [(false, 0), (true, 0), (true, 0)]);
        })
        .await;
    }

    /// The reply to a write of the buyer's parcel is lost, to the insert or to the COMMIT: the parcel
    /// is there only when the trader's item is not.
    #[tokio::test]
    async fn a_bazaar_parcel_whose_insert_reply_is_lost_is_not_a_second_copy() {
        let lose: fn(&crate::itest::Faults) = |f| {
            *f.lose_reply_to.lock().unwrap() = Some("Delivered from a Bazaar Purchase");
        };
        bazaar_parcel_purchase(false, lose, false, |_| {}).await;
    }

    #[tokio::test]
    async fn a_bazaar_parcel_whose_commit_reply_is_lost_is_not_a_second_copy() {
        let lose: fn(&crate::itest::Faults) = |f| {
            f.lose_commit_reply
                .store(true, std::sync::atomic::Ordering::SeqCst);
        };
        bazaar_parcel_purchase(false, lose, false, |_| {}).await;
    }

    /// The COMMIT is not made and the parcel's row cannot be read: the trader is sent out, and what their
    /// session saves then leaves them the item and the purse they had.
    #[tokio::test]
    async fn a_bazaar_parcel_sale_that_cannot_be_read_back_does_not_save_the_pay() {
        let gone: fn(&crate::itest::Faults) = |f| {
            f.down_after_loss
                .store(true, std::sync::atomic::Ordering::SeqCst);
            *f.cut_before.lock().unwrap() = Some("COMMIT");
        };
        bazaar_parcel_purchase(false, gone, false, |_| {}).await;
    }

    /// As the bazaar buy: what left a trader whose session is dropped as late is written all the same.
    #[tokio::test]
    async fn a_bazaar_parcel_takes_the_item_from_a_trader_whose_saves_are_late() {
        bazaar_parcel_purchase(false, |_| {}, true, |_| {}).await;
    }

    /// The parcel, the removal and the pay are one transaction: a sale the tables refuse changes nothing.
    #[tokio::test]
    async fn a_bazaar_parcel_sale_the_tables_refuse_changes_nothing() {
        bazaar_parcel_purchase(true, |_| {}, false, |_| {}).await;
    }

    async fn bazaar_parcel_purchase(
        unpaid: bool,
        lose: fn(&crate::itest::Faults),
        trader_behind: bool,
        mark: fn(&mut crate::item_instance::ItemInstance),
    ) {
        use crate::inventory_profile::{InventoryProfile, invslot};
        use mysql_async::prelude::Queryable;
        let tables = [
            ("trader", ""),
            ("inventory", ""),
            ("character_parcels", ""),
            ("character_currency", ""),
        ];
        crate::itest::with_scratch(&tables, move |db| async move {
            let (through, faults) = crate::itest::db_through_proxy(&db).await;
            let (mut s, _rx) = server(0, through, vec![]);
            let id = s.client_new("127.0.0.1:1".parse().unwrap());
            let make = |item: u32, serials: &mut crate::item_instance::Serials| {
                let mut d: crate::item_data::ItemData = pod::zeroed();
                (d.ID, d.NoDrop) = (item, 1);
                if item == 1 {
                    d.ItemClass = 1;
                    d.BagSlots = 10;
                    d.BagType = super::item_const::BAG_TYPE_TRADERS_SATCHEL;
                }
                crate::item_instance::ItemInstance::new(std::sync::Arc::new(d), 1, serials)
            };
            let satchel = make(1, &mut s.items.serials);
            let mut ware = make(2, &mut s.items.serials);
            mark(&mut ware);
            let marked = ware.has_unrecorded();
            let serial = ware.serial_number;
            let slot = InventoryProfile::calc_slot_id2(invslot::GENERAL_BEGIN, 0);
            let c = s.cl(id).unwrap();
            c.character_id = 991001;
            (c.items.loaded, c.currency_loaded) = (true, true);
            c.items.inv.put_item(invslot::GENERAL_BEGIN, satchel);
            c.items.inv.put_item(slot, ware);
            db.raw(&format!(
                "INSERT INTO {} (id, char_id, item_id, item_sn, item_charges, item_cost, active_transaction) VALUES (1, 991001, 2, {serial}, 1, 100, 1)",
                db.t("trader")
            ))
            .await;
            db.raw(&format!(
                "INSERT INTO {} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES (991001, {slot}, 2, 1, '', 0)",
                db.t("inventory")
            ))
            .await;
            if unpaid {
                let t = db.t("character_currency");
                db.raw(&format!(
                    "CREATE TRIGGER {t}_full BEFORE INSERT ON {t} FOR EACH ROW BEGIN SIGNAL SQLSTATE '45000'; END"
                ))
                .await;
                s.writer = crate::writer::DbWriter::new(db.clone());
            }
            if trader_behind {
                s.writer = crate::writer::DbWriter::new(db.clone());
                s.writer
                    .submit(991001, |_| async { crate::db::note_dropped() })
                    .await;
                // the loss itself has been told: what is asked here is where later saves go
                let _ = s.writer.flush(991001).await;
            }
            let mut buy: TraderBuy_Struct = pod::zeroed();
            (buy.trader_id, buy.price, buy.quantity) = (991001, 100, 1);
            super::pod::strn0cpy(&mut buy.serial_number, serial.to_string().as_bytes());
            let mut d = vec![0u8; 512];
            d[308..312].copy_from_slice(&991002u32.to_le_bytes());
            lose(&faults);
            s.bazaar_purchase_request(&d, buy, 1).await;
            // a database that went away comes back for the save of the session that was sent out
            let unread = faults.down.swap(false, std::sync::atomic::Ordering::SeqCst);
            if unread {
                s.cl(id).unwrap().client_data_loaded = true;
                s.client_save(id, 1).await;
            }
            let _ = s.writer.hold_all().await;
            let mut c = db.conn().await.unwrap();
            if unread {
                let purse: Vec<i64> = c
                    .query(format!(
                        "SELECT platinum * 1000 + gold * 100 + silver * 10 + copper FROM {}",
                        db.t("character_currency")
                    ))
                    .await
                    .unwrap();
                assert_eq!(purse.iter().sum::<i64>(), 0, "not paid");
                for (table, rows) in [("inventory", 1), ("trader", 1), ("character_parcels", 0)] {
                    let n: Option<usize> = c
                        .query_first(format!("SELECT COUNT(*) FROM {}", db.t(table)))
                        .await
                        .unwrap();
                    assert_eq!(n, Some(rows), "{table}");
                }
                return;
            }
            let parcels: Vec<u32> = c
                .query(format!("SELECT char_id FROM {}", db.t("character_parcels")))
                .await
                .unwrap();
            let sold = s.cl(id).unwrap().items.inv.get(slot).is_none();
            assert_eq!(parcels, if sold { vec![991002] } else { vec![] });
            let rows: Vec<u32> = c
                .query(format!("SELECT item_id FROM {}", db.t("inventory")))
                .await
                .unwrap();
            assert!(!trader_behind || sold);
            assert!(!marked || !sold);
            assert!(!unpaid || !sold);
            assert_eq!(rows.is_empty(), sold);
            let listed: Vec<u32> = c
                .query(format!("SELECT item_id FROM {}", db.t("trader")))
                .await
                .unwrap();
            assert_eq!(listed.is_empty(), sold);
        })
        .await;
    }

    /// A purchase whose copy the tables refuse is undone: the trader keeps the item, the coin goes back.
    #[tokio::test]
    async fn a_bazaar_buy_whose_item_is_not_saved_gives_the_coin_back() {
        bazaar_buy_refused_by(
            "inventory",
            991002,
            "SIGNAL SQLSTATE '45000'",
            false,
            |_| {},
        )
        .await;
    }

    /// The same when the write is only slow: it lands after the purchase was undone and is taken out again.
    #[tokio::test]
    async fn a_bazaar_buy_whose_item_is_saved_late_leaves_one_copy() {
        bazaar_buy_refused_by("inventory", 991002, "DO SLEEP(3)", false, |_| {}).await;
    }

    /// A row of the buyer's that has nothing to do with the purchase does not undo it.
    #[tokio::test]
    async fn a_bazaar_buy_stands_when_another_save_of_the_buyer_is_refused() {
        bazaar_buy_refused_by(
            "character_data",
            991002,
            "SIGNAL SQLSTATE '45000'",
            false,
            |_| {},
        )
        .await;
    }

    /// The trader's session is dropped as late: what left them is written all the same, the buyer has it.
    #[tokio::test]
    async fn a_bazaar_buy_takes_the_item_from_a_trader_whose_saves_are_late() {
        bazaar_buy_refused_by("inventory", 991002, "DO 0", true, |_| {}).await;
    }

    /// The copy the buyer would get is made from the item id, and the removal from the trader refuses
    /// custom data: the sale is refused, or both would keep one.
    #[tokio::test]
    async fn an_item_with_custom_data_is_not_bought_from_the_trader() {
        bazaar_buy_refused_by("inventory", 991002, "DO 0", false, custom_data).await;
    }

    /// The same for an ornamentation no augment gives: the copy would not have it.
    #[tokio::test]
    async fn an_ornamented_item_is_not_bought_from_the_trader() {
        bazaar_buy_refused_by("inventory", 991002, "DO 0", false, |i| i.ornament_icon = 1).await;
    }

    /// A parcel purchase goes through the trader's zone, which refuses both as well.
    #[tokio::test]
    async fn a_bazaar_parcel_purchase_of_an_item_with_custom_data_is_refused() {
        bazaar_parcel_purchase(false, |_| {}, false, custom_data).await;
    }

    #[tokio::test]
    async fn a_bazaar_parcel_purchase_of_an_ornamented_item_is_refused() {
        bazaar_parcel_purchase(false, |_| {}, false, |i| i.ornament_icon = 1).await;
    }

    fn custom_data(i: &mut crate::item_instance::ItemInstance) {
        i.custom_data.insert("maker".into(), "me".into());
    }

    /// The coin and the copy are one transaction: without the coin's write the buyer gets nothing.
    #[tokio::test]
    async fn a_bazaar_buy_whose_coin_is_not_saved_gives_the_buyer_nothing() {
        let refused = "SIGNAL SQLSTATE '45000'";
        bazaar_buy_refused_by("character_currency", 991002, refused, false, |_| {}).await;
    }

    /// Both halves are one transaction: without the trader's pay nothing moves, for either of them.
    #[tokio::test]
    async fn a_trader_keeps_the_item_until_the_pay_for_it_is_saved() {
        let refused = "SIGNAL SQLSTATE '45000'";
        bazaar_buy_refused_by("character_currency", 991001, refused, false, |_| {}).await;
    }

    async fn bazaar_buy_refused_by(
        table: &'static str,
        of: u32,
        fault: &'static str,
        trader_behind: bool,
        mark: fn(&mut crate::item_instance::ItemInstance),
    ) {
        use crate::inventory_profile::{InventoryProfile, invslot};
        use mysql_async::prelude::Queryable;
        let tables = [
            ("trader", ""),
            ("inventory", ""),
            ("character_currency", ""),
            ("character_data", ""),
            ("data_buckets", ""),
        ];
        crate::itest::with_scratch(&tables, move |db| async move {
            let (mut s, _rx) = server(0, db.clone(), vec![]);
            let item = |id: u32| {
                let mut d: crate::item_data::ItemData = pod::zeroed();
                (d.ID, d.NoDrop) = (id, 1);
                if id == 1 {
                    d.ItemClass = 1;
                    d.BagSlots = 10;
                    d.BagType = super::item_const::BAG_TYPE_TRADERS_SATCHEL;
                }
                d
            };
            let mut source = crate::item_data::DbItems::default();
            source.insert(item(2));
            s.items.source = Box::new(source);
            let new = |id: u32, serials: &mut crate::item_instance::Serials| {
                crate::item_instance::ItemInstance::new(std::sync::Arc::new(item(id)), 1, serials)
            };
            let mut ids = vec![];
            for (cid, addr) in [(991001, "127.0.0.1:1"), (991002, "127.0.0.1:2")] {
                let id = s.client_new(addr.parse().unwrap());
                let c = s.cl(id).unwrap();
                c.character_id = cid;
                c.items.loaded = true;
                c.currency_loaded = true;
                ids.push(id);
            }
            let (trader, buyer) = (ids[0], ids[1]);
            let satchel = new(1, &mut s.items.serials);
            let mut ware = new(2, &mut s.items.serials);
            mark(&mut ware);
            let serial = ware.serial_number;
            let slot = InventoryProfile::calc_slot_id2(invslot::GENERAL_BEGIN, 0);
            let t = s.cl(trader).unwrap();
            t.bazaar.trader = true;
            t.items.inv.put_item(invslot::GENERAL_BEGIN, satchel);
            t.items.inv.put_item(slot, ware);
            let c = s.cl(buyer).unwrap();
            c.pp.platinum = 10;
            (c.client_data_loaded, c.data_loaded, c.account_id) = (true, true, 2);
            let column = if table == "inventory" { "character_id" } else { "id" };
            for q in [
                format!(
                    "INSERT INTO {} (id, account_id, name) VALUES (991002, 2, 'b')",
                    db.t("character_data")
                ),
                format!(
                    "INSERT INTO {} (char_id, item_id, item_sn, item_charges, item_cost) VALUES (991001, 2, {serial}, 1, 100)",
                    db.t("trader")
                ),
                format!(
                    "INSERT INTO {} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES (991001, {slot}, 2, 1, '', 0)",
                    db.t("inventory")
                ),
                format!(
                    "CREATE TRIGGER {t}_full BEFORE INSERT ON {t} FOR EACH ROW BEGIN IF NEW.{column} = {of} THEN {fault}; END IF; END",
                    t = db.t(table)
                ),
            ] {
                db.raw(&q).await;
            }
            // every purse row that was committed: one of a transaction that is rolled back leaves no trace
            let (money, seen) = (db.t("character_currency"), db.t("data_buckets"));
            db.raw(&format!(
                "CREATE TRIGGER {money}_seen AFTER INSERT ON {money} FOR EACH ROW INSERT INTO {seen} (`key`, value, expires) VALUES (UUID(), CONCAT(NEW.id, ' ', NEW.platinum * 1000 + NEW.gold * 100 + NEW.silver * 10 + NEW.copper), 0)"
            ))
            .await;
            s.writer = crate::writer::DbWriter::new(db.clone());
            let coin = |s: &mut crate::Server, id: u16| s.cl(id).unwrap().get_carried_money();
            let before = (coin(&mut s, trader), coin(&mut s, buyer));
            let mut buy: TraderBuy_Struct = pod::zeroed();
            (buy.price, buy.quantity) = (100, 1);
            super::pod::strn0cpy(&mut buy.serial_number, serial.to_string().as_bytes());
            if trader_behind {
                s.writer
                    .submit(991001, |_| async { crate::db::note_dropped() })
                    .await;
            }
            s.buy_trader_item(buyer, &mut buy, trader).await;
            let _ = s.writer.hold_all().await;
            let mut c = db.conn().await.unwrap();
            let told = s.cl(trader).unwrap().outbox.iter();
            let told = told.filter(|(op, _)| *op == eq_rof2::ops::OP_MoneyUpdate).count();
            let rows: Vec<u32> = c
                .query(format!("SELECT character_id FROM {}", db.t("inventory")))
                .await
                .unwrap();
            if !matches!(table, "inventory" | "character_currency") || trader_behind {
                assert_eq!(told, 1, "the trader hears of the sale");
                assert_eq!(
                    (coin(&mut s, trader), coin(&mut s, buyer)),
                    (before.0 + 100, before.1 - 100)
                );
                assert_eq!(rows, [991002]);
                return;
            }
            assert_eq!(told, 0, "no money update for a sale that was not made");
            assert_eq!((coin(&mut s, trader), coin(&mut s, buyer)), before);
            assert!(s.cl(trader).unwrap().items.inv.get(slot).is_some());
            assert!(
                s.cl(buyer)
                    .unwrap()
                    .items
                    .inv
                    .get(invslot::GENERAL_BEGIN)
                    .is_none()
            );
            assert_eq!(rows, [991001]);
            let paid: Option<Option<i64>> = c
                .query_first(format!(
                    "SELECT CAST(SUM(platinum * 1000 + gold * 100 + silver * 10 + copper) AS SIGNED) FROM {} WHERE id = 991001",
                    db.t("character_currency")
                ))
                .await
                .unwrap();
            assert_eq!(paid.flatten().unwrap_or(0), 0, "the trader is not paid");
            // the coin is one transaction with the item: a purse short of it was never committed
            if table == "inventory" && fault.starts_with("SIGNAL") {
                let purses: Vec<String> = c
                    .query(format!(
                        "SELECT value FROM {seen} WHERE value LIKE '991002 %'"
                    ))
                    .await
                    .unwrap();
                assert!(purses.iter().all(|p| p == "991002 10000"), "{purses:?}");
                assert!(!purses.is_empty(), "the refund is written");
            }
        })
        .await;
    }
}
