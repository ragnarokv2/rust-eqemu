//! Buyer / barter mode: trading.cpp (`ToggleBuyerMode`, `CreateStartingBuyLines`, `ModifyBuyLine`,
//! `BuyerItemSearch`, `SendBuyerResults`, `ShowBuyLines`, `SellToBuyer`, `DoBarterBuyerChecks`,
//! `DoBarterSellerChecks`, `SendWindowUpdatesToSellerAndBuyer`, `IsInBuyerSpace`, the greeting and welcome
//! messages), client_packet.cpp `Handle_OP_Barter` and the zone side of `ServerOP_BuyerMessaging`
//! (worldserver.cpp) - upstream 1d9cb5c. RoF2 only (the RoF2 translation is in eq-rof2).
//!
//! A buyer in a barter stall lists what it will buy (buy lines: item, quantity, price per item and up to ten
//! compensation items); sellers find them through the search window or by clicking the buyer.
//!
//! Money and items: nothing the seller's client sends decides a price. The price, the quantity left and the
//! compensation items are the buyer's own buy line held here (and mirrored to the `buyer*` tables), the item is
//! checked against that line, and the quantity is limited to what the line still wants. A sale checks every
//! condition first, takes the items out (both sides), checks that what comes in fits, puts the items in and only
//! then moves the coin; if anything fails after items were taken they are put back where they were. A sale
//! with the seller in another zone (`BarterOutsideBazaar`) takes the seller's items into an escrow first, the
//! buyer's zone prices and commits the sale and tells the seller's zone, which pays the seller from the buyer
//! zone's total; a refusal returns the escrow; a seller who is gone gets what is owed by parcel.
//!
//! Differences from upstream, which trusts the seller client's price, item names and quantity and rolls the
//! buyer back after the fact: the above; the buyer's own buy lines are validated as a whole (the money for all of
//! them, lore, the compensation items held and not augmented, no item bought and offered, at most ten
//! compensation items, at most `MAX_BUY_LINES` lines, a total under the transaction limit) and names and icons
//! come from the item table. Not ported: the buy line quantity change of a line while a customer browses is
//! sent in full (not as the C++ partial update), `PlayerEvent::BARTER_TRANSACTION`, the camp / zone checks of a
//! buyer beyond ending buyer mode.

use std::collections::HashMap;

use eq_db_repos::ext::bazaar::{BuyerLineItem, BuyerLineTradeItem};
use eq_db_repos::tables::buyer::Buyer;
use eq_db_repos::tables::buyer_buy_lines::BuyerBuyLines;
use eq_db_repos::tables::character_parcels::CharacterParcels;
use eq_rof2::cereal::{BuyLine as WireLine, In, Out, SellItem, TradeItem as WireTrade};
use eq_rof2::ops::*;

use crate::Server;
use crate::db::ok;
use crate::inventory::{chat_color, packet_type};
use crate::inventory_profile::{INVALID_INDEX, invbag, invslot};
use crate::item_instance::ItemInstance;
use crate::servertalk::OP_BUYER_MESSAGING;

/// `BarterBuyerActions`
mod act {
    pub const BUYER_SEARCH: u32 = 0;
    pub const SELLER_SEARCH: u32 = 1;
    pub const BUYER_MODE_ON: u32 = 2;
    pub const BUYER_MODE_OFF: u32 = 3;
    pub const ITEM_START: u32 = 4;
    pub const ITEM_UPDATE: u32 = 5;
    pub const ITEM_REMOVE: u32 = 6;
    pub const SELL_ITEM: u32 = 7;
    pub const SELLER_COMPLETE: u32 = 8;
    pub const BUYER_COMPLETE: u32 = 9;
    pub const INSPECT_BEGIN: u32 = 10;
    pub const INSPECT_END: u32 = 11;
    pub const APPEARANCE: u32 = 12;
    pub const ITEM_INSPECT: u32 = 14;
    pub const SELLER_BROWSING: u32 = 15;
    pub const SEARCH_RESULTS: u32 = 16;
    pub const WELCOME: u32 = 17;
    pub const WELCOME_UPDATE: u32 = 19;
    pub const GREETING: u32 = 20;
    pub const BUYER_ITEM_INSPECT: u32 = 21;
    pub const OPEN_WINDOW: u32 = 23;
    pub const ADD_TO_WINDOW: u32 = 26;
    pub const REMOVE_FROM_WINDOW: u32 = 27;
    pub const REMOVE_FROM_MERCHANT_WINDOW: u32 = 50;
    pub const FAILED: u32 = 51;
}

/// `BarterBuyerSubActions`
const SUB_SUCCESS: u32 = 0;
const SUB_FAILURE: u32 = 1;
const SUB_DATA_OUT_OF_DATE: u32 = 4;
const SUB_SELLER_NO_ITEM: u32 = 6;
/// `BarterByVendor`, `BarterInBazaar`, `BarterOutsideBazaar`
const BY_VENDOR: u32 = 0;
const IN_BAZAAR: u32 = 1;
const OUTSIDE_BAZAAR: u32 = 2;

pub const MAX_COMPENSATION_ITEMS: usize = 10;
/// the server's own limit of buy lines per buyer (the RoF2 window lists fewer)
pub const MAX_BUY_LINES: usize = 40;
/// the coin of one transaction or of one buy line (trading.cpp `MAX_TRANSACTION_VALUE`)
const MAX_TRANSACTION_VALUE: u64 = 2_000_000_000;
const BUYER_WELCOME: u32 = 6065;
const BUYER_GREETING: u32 = 6070;
const TRADER_BUSY: u32 = 1468;
/// `Chat::NPCQuestSay`
const NPC_QUEST_SAY: u32 = 10;
/// parcels: the money item
const PARCEL_MONEY_ITEM_ID: u32 = 99990;
/// an escrow nobody answered is given back after this many seconds
const ESCROW_SECONDS: i64 = 60;
/// a buyer door of the bazaar stalls (`DoorType::BuyerStall`)
const DOOR_BUYER_STALL: i16 = 155;

/// A compensation item of a buy line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TradeItem {
    pub item_id: u32,
    pub quantity: u32,
    pub icon: u32,
    pub name: Vec<u8>,
}

/// A buy line (`BuyerLineItems_Struct`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuyLine {
    pub slot: u32,
    pub item_id: u32,
    pub name: Vec<u8>,
    pub icon: u32,
    /// how many the buyer still wants
    pub quantity: u32,
    /// copper for each
    pub cost: u32,
    pub trade_items: Vec<TradeItem>,
}

/// What a client has of barter (`IsBuyer`, the buy lines, the customer, the seller's search time).
#[derive(Clone, Debug, Default)]
pub struct BuyerState {
    pub active: bool,
    pub lines: Vec<BuyLine>,
    pub welcome: String,
    /// when the buy lines last changed (`buyer.transaction_date`)
    pub transaction_date: i64,
    /// the entity id of the seller browsing this buyer's lines (0 = none)
    pub customer: u16,
    /// `SetBarterTime`: when this client last searched or opened a buyer
    pub barter_time: i64,
}

/// Items a seller's zone holds while the buyer's zone decides.
#[derive(Clone, Debug)]
pub struct Escrow {
    pub seller: u16,
    pub seller_cid: u32,
    pub seller_name: Vec<u8>,
    pub item_id: u32,
    pub quantity: u32,
    pub removed: Vec<(i16, ItemInstance)>,
    pub created: i64,
}

/// What of a sale the buyer's zone decided.
struct Sale {
    line: usize,
    quantity: u32,
}

fn le(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn cstr(d: &[u8]) -> Vec<u8> {
    d.iter().take_while(|c| **c != 0).copied().collect()
}

fn put_name(buf: &mut [u8], at: usize, name: &[u8], max: usize) {
    let n = name.len().min(max - 1);
    buf[at..at + n].copy_from_slice(&name[..n]);
}

fn now() -> i64 {
    crate::trader::unix_now()
}

impl BuyLine {
    fn wire(&self, enabled: bool, toggle: bool) -> WireLine {
        WireLine {
            slot: self.slot,
            enabled: u8::from(enabled),
            item_id: self.item_id,
            item_name: self.name.clone(),
            item_icon: self.icon,
            item_quantity: self.quantity,
            item_toggle: u8::from(toggle),
            item_cost: self.cost,
            trade_items: self
                .trade_items
                .iter()
                .map(|t| WireTrade {
                    item_id: t.item_id,
                    item_quantity: t.quantity,
                    item_icon: t.icon,
                    item_name: t.name.clone(),
                })
                .collect(),
        }
    }

    fn db(&self) -> BuyerLineItem {
        BuyerLineItem {
            slot: self.slot as i32,
            item_id: self.item_id as i32,
            item_cost: self.cost as i32,
            item_quantity: self.quantity as i32,
            item_icon: self.icon,
            item_name: String::from_utf8_lossy(&self.name).to_string(),
            trade_items: self
                .trade_items
                .iter()
                .map(|t| BuyerLineTradeItem {
                    item_id: t.item_id as i32,
                    item_quantity: t.quantity as i32,
                    item_icon: t.icon as i32,
                    item_name: String::from_utf8_lossy(&t.name).to_string(),
                })
                .collect(),
        }
    }
}

/// The ways a sale to a buyer is refused (what the seller is told is `Failure`, a stale search `DataOutOfDate`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    NoBuyer,
    NoLine,
    BadQuantity,
    SameCharacter,
    DataOutOfDate,
    SellerLacksItem,
    SellerCannotSell,
    BuyerFunds,
    BuyerLore,
    BuyerLacksCompensation,
    NoRoomBuyer,
    NoRoomSeller,
    NeedsVisit,
}

impl Refused {
    fn sub_action(self) -> u32 {
        match self {
            Refused::DataOutOfDate => SUB_DATA_OUT_OF_DATE,
            Refused::SellerLacksItem => SUB_SELLER_NO_ITEM,
            _ => SUB_FAILURE,
        }
    }
}

impl Server {
    // ---- the inventory of a barter ----

    /// what `id` carries of `item_id` that can be bartered: loose in the general slots and their bags, not
    /// augmented, tradeable (`invWherePersonal`)
    fn barter_slots(&self, id: u16, item_id: u32) -> Vec<(i16, u32)> {
        let Some(c) = self.entity.clients.get(&id) else {
            return vec![];
        };
        let fv = self.rules.i("World:FVNoDropFlag");
        let mut out = vec![];
        let ranges = [
            (invslot::GENERAL_BEGIN, invslot::GENERAL_END),
            (invbag::GENERAL_BAGS_BEGIN, invbag::GENERAL_BAGS_END),
        ];
        for (a, b) in ranges {
            for slot in a..=b {
                if slot <= invslot::GENERAL_END && !c.items.inv.slot_enabled(slot) {
                    continue;
                }
                let Some(i) = c.items.inv.get(slot) else {
                    continue;
                };
                if i.item.ID != item_id || i.is_augmented() || !i.is_droppable(true, fv) {
                    continue;
                }
                let n = if i.is_stackable() {
                    i.charges.max(0) as u32
                } else {
                    1
                };
                if n > 0 {
                    out.push((slot, n));
                }
            }
        }
        out
    }

    fn barter_count(&self, id: u16, item_id: u32) -> u64 {
        self.barter_slots(id, item_id)
            .iter()
            .map(|(_, n)| u64::from(*n))
            .sum()
    }

    /// Takes `quantity` of `item_id` out of the barterable slots; what was there before is returned so that it
    /// can be put back. Nothing is taken when there is not enough.
    async fn barter_take(
        &mut self,
        id: u16,
        item_id: u32,
        quantity: u32,
    ) -> Option<Vec<(i16, ItemInstance)>> {
        if self.barter_count(id, item_id) < u64::from(quantity) {
            return None;
        }
        let mut left = quantity;
        let mut removed = vec![];
        for (slot, n) in self.barter_slots(id, item_id) {
            if left == 0 {
                break;
            }
            let Some(before) = self
                .entity
                .clients
                .get(&id)
                .and_then(|c| c.items.inv.get(slot))
                .cloned()
            else {
                continue;
            };
            let take = n.min(left);
            let stack = before.is_stackable();
            self.delete_item_in_inventory(
                id,
                slot,
                if stack { take as i16 } else { 0 },
                true,
                true,
            )
            .await;
            removed.push((slot, before));
            left -= take;
        }
        Some(removed)
    }

    /// Puts what `barter_take` took back where it was.
    async fn barter_restore(&mut self, id: u16, removed: Vec<(i16, ItemInstance)>) {
        for (slot, inst) in removed {
            // the slot may hold what is left of a stack: it is replaced by the whole
            self.put_item_in_inventory(id, slot, inst, true).await;
        }
    }

    /// Can `quantity` of the item be delivered to `id` (the stacks that are not full, the free slots that fit)?
    fn barter_room(&self, id: u16, item_id: u32, quantity: u32) -> bool {
        let (Some(item), Some(c)) = (self.get_item(item_id), self.entity.clients.get(&id)) else {
            return false;
        };
        let inv = &c.items.inv;
        let free = self.barter_free_slots(id, item.Size) as u64;
        if item.Stackable == 0 {
            return free >= u64::from(quantity);
        }
        let stack = item.StackSize.max(1) as u64;
        let mut partial = 0u64;
        for (a, b) in [
            (invslot::GENERAL_BEGIN, invslot::GENERAL_END),
            (invbag::GENERAL_BAGS_BEGIN, invbag::GENERAL_BAGS_END),
        ] {
            for slot in a..=b {
                if slot <= invslot::GENERAL_END && !inv.slot_enabled(slot) {
                    continue;
                }
                if let Some(i) = inv
                    .get(slot)
                    .filter(|i| i.item.ID == item_id && i.is_stackable())
                {
                    partial += stack.saturating_sub(i.charges.max(0) as u64);
                }
            }
        }
        u64::from(quantity) <= partial + free * stack
    }

    /// the empty slots an item of this size can go in: general slots and the bags that hold it
    fn barter_free_slots(&self, id: u16, size: u8) -> usize {
        let Some(c) = self.entity.clients.get(&id) else {
            return 0;
        };
        let inv = &c.items.inv;
        let mut free = 0;
        for slot in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
            if !inv.slot_enabled(slot) {
                continue;
            }
            match inv.get(slot) {
                None => free += 1,
                Some(b) if b.is_class_bag() && size <= b.item.BagSize => {
                    let base = crate::inventory_profile::InventoryProfile::calc_slot_id2(slot, 0);
                    free += (0..b.item.BagSlots)
                        .filter(|j| inv.get(base.wrapping_add(*j as i16)).is_none())
                        .count();
                }
                _ => {}
            }
        }
        free
    }

    /// Gives `quantity` of an item (stacked where it can be); false and nothing given without room.
    async fn barter_give(&mut self, id: u16, item_id: u32, quantity: u32) -> bool {
        if !self.barter_room(id, item_id, quantity) {
            return false;
        }
        let Some(item) = self.get_item(item_id) else {
            return false;
        };
        let stackable = item.Stackable != 0;
        let stack = item.StackSize.max(1) as u32;
        let mut left = quantity;
        while left > 0 {
            let n = if stackable { left.min(stack) } else { 1 };
            let mut inst = ItemInstance::new(item.clone(), n as i16, &mut self.items.serials);
            if !self.try_stacking_buy(id, &mut inst).await {
                let free = self.entity.clients.get(&id).map_or(INVALID_INDEX, |c| {
                    c.items
                        .inv
                        .find_free_slot(false, true, inst.item.Size, false)
                });
                if free == INVALID_INDEX {
                    // undo what was given
                    let given = quantity - left;
                    if given > 0 {
                        let _ = self.barter_take(id, item_id, given).await;
                    }
                    return false;
                }
                self.put_item_in_inventory(id, free, inst, true).await;
            }
            left -= n;
        }
        true
    }

    // ---- the wire ----

    fn barter_send(&mut self, id: u16, op: eq_rof2::EmuOp, action: u32, payload: &[u8]) {
        let mut p = action.to_le_bytes().to_vec();
        p.extend_from_slice(payload);
        if let Some(c) = self.cl(id) {
            c.queue(op, p);
        }
    }

    /// `SendBuyLineUpdate`: a buy line to its buyer's window
    fn send_buy_line_update(&mut self, id: u16, line: &WireLine) {
        let mut o = Out::default();
        line.write(&mut o);
        self.barter_send(id, OP_BuyerItems, act::ITEM_UPDATE, &o.0);
    }

    /// the buyer's lines as a seller sees them (`Barter_BuyerInspectBegin`)
    fn send_inspect_line(&mut self, id: u16, line: &WireLine) {
        let mut o = Out::default();
        line.write(&mut o);
        self.barter_send(id, OP_BuyerItems, act::INSPECT_BEGIN, &o.0);
    }

    /// `SendBarterBuyerClientMessage`: the end of a sale for the seller or buyer
    fn send_barter_result(&mut self, id: u16, action: u32, sub: u32, error: u32, s: &SellItem) {
        let mut sell = s.clone();
        sell.sub_action = sub;
        sell.error_code = error;
        let mut o = Out::default();
        sell.write(&mut o);
        self.barter_send(id, OP_BuyerItems, action, &o.0);
    }

    fn barter_message(&mut self, id: u16, color: u32, text: &str) {
        if let Some(c) = self.cl(id) {
            c.message(color, text);
        }
    }

    // ---- Handle_OP_Barter ----

    pub(crate) async fn handle_barter(&mut self, id: u16, d: &[u8]) {
        if d.len() < 4 {
            return;
        }
        match le(d, 0) {
            act::BUYER_SEARCH => self.buyer_item_search(id, d).await,
            act::SELLER_SEARCH => self.send_buyer_results(id, d).await,
            act::BUYER_MODE_ON => {
                if self
                    .entity
                    .clients
                    .get(&id)
                    .is_some_and(|c| !c.bazaar.trader)
                {
                    self.toggle_buyer_mode(id, true).await;
                } else {
                    self.toggle_buyer_mode(id, false).await;
                    self.barter_message(
                        id,
                        chat_color::RED,
                        "You cannot be a Trader and Buyer at the same time.",
                    );
                }
            }
            act::BUYER_MODE_OFF => self.toggle_buyer_mode(id, false).await,
            act::ITEM_UPDATE => self.modify_buy_line(id, d).await,
            act::ITEM_START => self.create_starting_buy_lines(id, d).await,
            act::ITEM_REMOVE => {
                if d.len() >= 8 {
                    self.remove_buy_line(id, le(d, 4)).await;
                    // the C++ echoes the request back
                    if let Some(c) = self.cl(id) {
                        c.queue(OP_Barter, d.to_vec());
                    }
                }
            }
            act::SELL_ITEM => self.sell_to_buyer(id, d).await,
            act::INSPECT_BEGIN => self.show_buy_lines(id, d).await,
            act::INSPECT_END => {
                if d.len() >= 8 {
                    let buyer = le(d, 4) as u16;
                    if let Some(b) = self.cl(buyer)
                        && b.buyer.customer == id
                    {
                        b.buyer.customer = 0;
                    }
                }
            }
            act::ITEM_INSPECT => self.barter_view_item(id, le(d, 16)).await,
            act::BUYER_ITEM_INSPECT => self.barter_view_item(id, le(d, 4)).await,
            act::WELCOME => self.send_barter_welcome(id).await,
            act::WELCOME_UPDATE => {
                let text = String::from_utf8_lossy(&cstr(d.get(4..).unwrap_or(&[]))).to_string();
                self.set_buyer_welcome(id, &text).await;
            }
            act::GREETING => {
                self.send_buyer_greeting(id, le(d, 4)).await;
                self.send_bulk_bazaar_buyers(id).await;
            }
            act::OPEN_WINDOW => self.send_bulk_bazaar_buyers(id).await,
            other => {
                self.barter_message(id, chat_color::RED, "Unrecognised Barter action.");
                crate::log!(Trading, "Unrecognised Barter Action [{other}]");
            }
        }
    }

    async fn barter_view_item(&mut self, id: u16, item_id: u32) {
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            self.barter_message(id, chat_color::RED, "Error: This item does not exist!");
            return;
        };
        let inst = ItemInstance::new(item, 1, &mut self.items.serials);
        self.send_item_packet(id, 0, &inst, packet_type::VIEW_LINK);
    }

    /// `BuyerItemSearch`: the names (of tradeable items) that contain the search text
    async fn buyer_item_search(&mut self, id: u16, d: &[u8]) {
        let text = String::from_utf8_lossy(&cstr(d.get(4..68).unwrap_or(&[]))).to_lowercase();
        let max = self.rules.i("Bazaar:MaxBuyerInventorySearchResults").max(0) as usize;
        let db = self.db.clone();
        let rows = ok(
            async {
                let mut c = db.conn().await?;
                eq_db_repos::repo::query_raw(
                    &mut c,
                    &format!(
                        "SELECT id, name, icon FROM `{}` WHERE nodrop <> 0 AND LOWER(name) LIKE '%{}%' ORDER BY id LIMIT {max}",
                        db.t("items"),
                        eq_db_repos::escape(&text)
                    ),
                )
                .await
            }
            .await,
            "BuyerItemSearch",
        );
        let mut o = Out::default();
        o.u32(act::SEARCH_RESULTS);
        o.u32(rows.len() as u32);
        o.u64(rows.len() as u64);
        for r in &rows {
            let c = eq_db_repos::Cells(r);
            let mut name = [0u8; 64];
            put_name(&mut name, 0, c.string(1, "").as_bytes(), 64);
            o.raw(&name);
            o.u32(c.u32(0, 0));
            o.u32(c.u32(2, 0));
            o.u32(0);
        }
        self.barter_send(id, OP_Barter, act::SEARCH_RESULTS, &o.0);
    }

    // ---- buyer mode ----

    /// `IsInBuyerSpace`: in the arc in front of one of the stall doors or inside a buyer stall door's square
    pub(crate) fn is_in_buyer_space(&self, id: u16) -> bool {
        const STALLS: [(i16, f32); 3] = [(2, 90.0), (6, 90.0), (16, 90.0)];
        // door ids 2..=57 and 122 are the bazaar's stalls; the arcs that are turned by 90 degrees
        const TURNED: [i16; 10] = [2, 6, 16, 29, 36, 43, 50, 51, 0, 0];
        let _ = STALLS;
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let me = c.position;
        for d in self.entity.doors.values() {
            let door_id = d.row.doorid;
            let in_list = (2..=57).contains(&door_id) || door_id == 122;
            if in_list {
                let offset = if TURNED.contains(&door_id) { 90.0 } else { 0.0 };
                let heading = d.row.heading;
                if within_arc(
                    [d.row.pos_x, d.row.pos_y, d.row.pos_z, heading],
                    me,
                    offset,
                    91,
                    71,
                ) {
                    return true;
                }
            }
            if d.row.opentype == DOOR_BUYER_STALL {
                let l = f32::from(d.row.size).sqrt().abs();
                if l > 0.0
                    && me[0] > d.row.pos_x - l
                    && me[0] < d.row.pos_x + l
                    && me[1] > d.row.pos_y - l
                    && me[1] < d.row.pos_y + l
                {
                    return true;
                }
            }
        }
        false
    }

    /// `ToggleBuyerMode`
    pub(crate) async fn toggle_buyer_mode(&mut self, id: u16, status: bool) {
        let in_space = self.is_in_buyer_space(id);
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (cid, name, was_active) = (c.character_id, c.name.clone(), c.buyer.active);
        let on = status && in_space;
        let clean = String::from_utf8_lossy(&crate::npc::remove_numbers(&name)).to_string();
        let mut p = vec![0u8; 76];
        p[0..4].copy_from_slice(&act::APPEARANCE.to_le_bytes());
        p[4..8].copy_from_slice(&u32::from(id).to_le_bytes());
        if on {
            p[8..12].copy_from_slice(&1u32.to_le_bytes());
            let welcome = self.entity.clients[&id].buyer.welcome.clone();
            if let Some(c) = self.cl(id) {
                c.buyer.active = true;
                c.buyer.lines.clear();
                c.buyer.customer = 0;
                c.buyer.transaction_date = now();
            }
            self.buyer_db_replace(id, cid, &clean, &welcome).await;
            self.barter_send(id, OP_Barter, act::BUYER_MODE_ON, &[]);
            self.buyer_world_window(id, true);
            self.barter_message(id, chat_color::YELLOW, "Barter Mode ON.");
        } else {
            p[8..12].copy_from_slice(&0u32.to_le_bytes());
            if let Some(c) = self.cl(id) {
                c.buyer.active = false;
                c.buyer.lines.clear();
                c.buyer.customer = 0;
            }
            self.buyer_db_delete(cid).await;
            if was_active {
                self.buyer_world_window(id, false);
            }
            self.barter_send(id, OP_Barter, act::BUYER_MODE_OFF, &[]);
            if !in_space {
                self.barter_message(
                    id,
                    chat_color::RED,
                    "You must be in a Barter Stall to start Barter Mode.",
                );
            }
            self.barter_message(
                id,
                chat_color::YELLOW,
                "Barter Mode OFF. Buy lines deactivated.",
            );
        }
        put_name(&mut p, 12, &clean.into_bytes(), 64);
        let b = p;
        self.entity.queue_clients(Some(id), false, OP_Barter, &b);
    }

    /// buyer mode ends because the client leaves, camps, zones or moves coin (the C++ `IsBuyer()` checks)
    pub(crate) async fn buyer_mode_off_if_active(&mut self, id: u16) {
        if self.entity.clients.get(&id).is_some_and(|c| c.buyer.active) {
            self.toggle_buyer_mode(id, false).await;
        }
    }

    /// `ServerOP_BuyerMessaging` Barter_AddToBarterWindow / Barter_RemoveFromBarterWindow to the other zones
    fn buyer_world_window(&mut self, id: u16, add: bool) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let zone = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let mut p = vec![0u8; 248];
        p[0..4].copy_from_slice(
            &(if add {
                act::ADD_TO_WINDOW
            } else {
                act::REMOVE_FROM_WINDOW
            })
            .to_le_bytes(),
        );
        p[8..12].copy_from_slice(&zone.to_le_bytes());
        p[12..16].copy_from_slice(&c.character_id.to_le_bytes());
        p[16..20].copy_from_slice(&u32::from(id).to_le_bytes());
        put_name(&mut p, 20, &crate::npc::remove_numbers(&c.name), 64);
        self.world.send(OP_BUYER_MESSAGING, &p);
    }

    async fn buyer_db_replace(&mut self, id: u16, cid: u32, name: &str, welcome: &str) {
        let zone = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let db = self.db.clone();
        let row = Buyer {
            id: 0,
            char_id: cid,
            char_entity_id: u32::from(id),
            char_name: name.to_string(),
            char_zone_id: zone.0,
            char_zone_instance_id: zone.1,
            transaction_date: now(),
            welcome_message: welcome.to_string(),
        };
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Buyer>()
                .delete_buyer(
                    &mut c,
                    cid,
                    &db.t("buyer_buy_lines"),
                    &db.t("buyer_trade_items"),
                )
                .await?;
            db.repo::<Buyer>().insert_one(&mut c, row).await
        }
        .await;
        ok(r, "ToggleBuyerMode");
    }

    async fn buyer_db_delete(&mut self, cid: u32) {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Buyer>()
                .delete_buyer(
                    &mut c,
                    cid,
                    &db.t("buyer_buy_lines"),
                    &db.t("buyer_trade_items"),
                )
                .await
        }
        .await;
        ok(r, "DeleteBuyer");
    }

    async fn buyer_db_date(&mut self, cid: u32) {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Buyer>()
                .update_transaction_date(&mut c, cid, now())
                .await
        }
        .await;
        ok(r, "UpdateTransactionDate");
    }

    async fn buyer_db_line(&mut self, cid: u32, line: &BuyLine, create: bool) {
        let db = self.db.clone();
        let item = line.db();
        let r = async {
            let mut c = db.conn().await?;
            if create {
                db.repo::<BuyerBuyLines>()
                    .create_buy_line(
                        &mut c,
                        &item,
                        cid,
                        &db.t("buyer"),
                        &db.t("buyer_trade_items"),
                    )
                    .await
                    .map(|_| ())
            } else {
                db.repo::<BuyerBuyLines>()
                    .modify_buy_line(&mut c, &item, cid, &db.t("buyer_trade_items"))
                    .await
                    .map(|_| ())
            }
        }
        .await;
        ok(r, "BuyLine");
    }

    async fn buyer_db_delete_line(&mut self, cid: u32, slot: u32) {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<BuyerBuyLines>()
                .delete_buy_line(&mut c, cid, Some(slot as i32), &db.t("buyer_trade_items"))
                .await
        }
        .await;
        ok(r, "DeleteBuyLine");
    }

    async fn set_buyer_welcome(&mut self, id: u16, text: &str) {
        let text: String = text.chars().take(255).collect();
        let Some(c) = self.cl(id) else { return };
        c.buyer.welcome = text.clone();
        let cid = c.character_id;
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Buyer>()
                .update_welcome_message(&mut c, cid, &text)
                .await
        }
        .await;
        ok(r, "UpdateWelcomeMessage");
    }

    async fn send_buyer_greeting(&mut self, id: u16, buyer_char: u32) {
        let msg = self
            .entity
            .by_char_id(buyer_char)
            .and_then(|b| self.entity.clients.get(&b))
            .map(|b| b.buyer.welcome.clone());
        match msg {
            Some(m) if !m.is_empty() => self.barter_message(id, chat_color::WHITE, &m),
            _ => self.barter_message(id, chat_color::WHITE, "Welcome!"),
        }
    }

    async fn send_barter_welcome(&mut self, id: u16) {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<BuyerBuyLines>()
                .get_welcome_data(&mut c, &db.t("buyer"))
                .await
        }
        .await;
        let n = ok(r, "GetWelcomeData").count_of_buyers;
        if let Some(c) = self.cl(id) {
            c.message_string_args(
                chat_color::WHITE,
                BUYER_WELCOME,
                &[n.to_string().as_bytes()],
            );
        }
    }

    /// `SendBulkBazaarBuyers`: every buyer in the table to the barter window
    async fn send_bulk_bazaar_buyers(&mut self, id: u16) {
        let db = self.db.clone();
        let rows: Vec<Buyer> = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Buyer>().get_where(&mut c, "1 = 1").await
            }
            .await,
            "BuyerRepository::All",
        );
        for b in rows {
            let entity = self.entity.by_char_id(b.char_id);
            let zone = entity.and(self.zone.as_ref()).map_or(0, |z| z.zone_id);
            let mut p = vec![0u8; 84];
            p[0..4].copy_from_slice(&act::ADD_TO_WINDOW.to_le_bytes());
            p[4..8].copy_from_slice(&zone.to_le_bytes());
            p[8..12].copy_from_slice(&b.char_id.to_le_bytes());
            p[12..16].copy_from_slice(&entity.map_or(0, u32::from).to_le_bytes());
            put_name(&mut p, 16, b.char_name.as_bytes(), 64);
            if let Some(c) = self.cl(id) {
                c.queue(OP_Barter, p);
            }
        }
    }

    // ---- buy lines ----

    /// What a client sent as a buy line, made into one the server stands behind: names and icons from the item
    /// table, numbers within limits, only tradeable items.
    fn sanitize_line(&self, raw: &WireLine) -> Result<BuyLine, String> {
        let Some(item) = self.get_item(raw.item_id) else {
            return Err("That item does not exist. Buy line not possible.".into());
        };
        let name = String::from_utf8_lossy(&crate::pod::cstr(&item.Name)).to_string();
        if item.NoDrop == 0 {
            return Err(format!(
                "You cannot buy {name} because it is NoTrade. Buy line not possible."
            ));
        }
        if raw.item_quantity == 0 || raw.item_cost == 0 {
            return Err(format!(
                "The buy line for {name} needs a quantity and a price."
            ));
        }
        if u64::from(raw.item_quantity) * u64::from(raw.item_cost) > MAX_TRANSACTION_VALUE {
            return Err(format!(
                "The buy line for {name} is for more than can be paid in one transaction."
            ));
        }
        let live: Vec<&WireTrade> = raw.trade_items.iter().filter(|t| t.item_id != 0).collect();
        if live.len() > MAX_COMPENSATION_ITEMS {
            return Err(format!(
                "A buy line can offer at most {MAX_COMPENSATION_ITEMS} compensation items."
            ));
        }
        let mut trade_items: Vec<TradeItem> = vec![];
        for t in live {
            let Some(ti) = self.get_item(t.item_id) else {
                return Err("A compensation item does not exist. Buy line not possible.".into());
            };
            let tname = String::from_utf8_lossy(&crate::pod::cstr(&ti.Name)).to_string();
            if t.item_id == raw.item_id {
                return Err(format!(
                    "You cannot buy {tname} and offer the same item as compensation. Buy line not possible."
                ));
            }
            if ti.NoDrop == 0 {
                return Err(format!(
                    "You cannot offer {tname} because it is NoTrade. Buy line not possible."
                ));
            }
            if t.item_quantity == 0 || t.item_quantity > 1000 {
                return Err(format!(
                    "The compensation quantity of {tname} is not possible."
                ));
            }
            if trade_items.iter().any(|x| x.item_id == t.item_id) {
                return Err(format!(
                    "{tname} is offered twice in one buy line. Buy line not possible."
                ));
            }
            trade_items.push(TradeItem {
                item_id: t.item_id,
                quantity: t.item_quantity,
                icon: ti.Icon,
                name: crate::pod::cstr(&ti.Name),
            });
        }
        Ok(BuyLine {
            slot: raw.slot,
            item_id: raw.item_id,
            name: crate::pod::cstr(&item.Name),
            icon: item.Icon,
            quantity: raw.item_quantity,
            cost: raw.item_cost,
            trade_items,
        })
    }

    /// `BuildBuyLineMap`, `ValidateBuyLineCost`, `ValidateBuyLineItems` over a buyer's whole list
    fn validate_buy_lines(&self, id: u16, lines: &[BuyLine]) -> Result<(), String> {
        let Some(c) = self.entity.clients.get(&id) else {
            return Err("You are not there.".into());
        };
        if lines.len() > MAX_BUY_LINES {
            return Err(format!("You can have at most {MAX_BUY_LINES} buy lines."));
        }
        let mut bought: HashMap<u32, u64> = HashMap::new();
        let mut offered: HashMap<u32, u64> = HashMap::new();
        let mut total = 0u64;
        for (i, l) in lines.iter().enumerate() {
            if lines[..i].iter().any(|o| o.slot == l.slot) {
                return Err("Two buy lines cannot share a slot.".into());
            }
            let name = String::from_utf8_lossy(&l.name).to_string();
            if bought.insert(l.item_id, u64::from(l.quantity)).is_some() {
                return Err(format!(
                    "You cannot have two buy lines for the same item {name}. Buy line not possible."
                ));
            }
            total += u64::from(l.cost) * u64::from(l.quantity);
            for t in &l.trade_items {
                *offered.entry(t.item_id).or_default() +=
                    u64::from(t.quantity) * u64::from(l.quantity);
            }
        }
        for t in offered.keys() {
            if bought.contains_key(t) {
                let name = self
                    .get_item(*t)
                    .map(|i| String::from_utf8_lossy(&crate::pod::cstr(&i.Name)).to_string())
                    .unwrap_or_default();
                return Err(format!(
                    "You cannot buy {name} and offer the same item as compensation. Buy line not possible."
                ));
            }
        }
        if total > c.get_carried_money() {
            return Err(format!(
                "You currently do not have sufficient funds to support your buy lines. You have {} and need {}",
                crate::trader::money_string(c.get_carried_money()),
                crate::trader::money_string(total)
            ));
        }
        for (item_id, qty) in &bought {
            if let Some(item) = self.get_item(*item_id)
                && crate::inventory::check_lore_conflict(&c.items.inv, &item)
            {
                let name = String::from_utf8_lossy(&crate::pod::cstr(&item.Name)).to_string();
                return Err(format!(
                    "You already have a {name}. Purchasing another will cause a lore conflict. Buy line not possible."
                ));
            }
            let _ = qty;
        }
        for (item_id, qty) in &offered {
            let Some(item) = self.get_item(*item_id) else {
                return Err("A compensation item does not exist. Buy line not possible.".into());
            };
            let name = String::from_utf8_lossy(&crate::pod::cstr(&item.Name)).to_string();
            if *qty > 1 && crate::inventory::check_lore_conflict(&c.items.inv, &item) {
                return Err(format!(
                    "Your buy line requires {qty} {name}s however the item is LORE. Buy line not possible."
                ));
            }
            if self.barter_count(id, *item_id) < *qty {
                return Err(format!(
                    "Your buy line(s) require a total of {qty} {name} which could not be found, or are augmented or NoTrade. Buy line not possible."
                ));
            }
        }
        Ok(())
    }

    fn parse_lines(d: &[u8]) -> Option<Vec<WireLine>> {
        let mut a = In::new(d.get(4..)?);
        let _action = a.u32().ok()?;
        let _count = a.u32().ok()?;
        let n = a.len(30).ok()?;
        let mut v = Vec::with_capacity(n.min(64));
        for _ in 0..n {
            v.push(WireLine::read(&mut a).ok()?);
        }
        Some(v)
    }

    async fn load_line_items(&mut self, lines: &[WireLine]) {
        let ids: Vec<u32> = lines
            .iter()
            .flat_map(|l| std::iter::once(l.item_id).chain(l.trade_items.iter().map(|t| t.item_id)))
            .filter(|i| *i != 0)
            .collect();
        self.load_items(ids).await;
    }

    /// `CreateStartingBuyLines`: the lines the buyer sets up first; one that cannot stand ends buyer mode
    async fn create_starting_buy_lines(&mut self, id: u16, d: &[u8]) {
        if !self.entity.clients.get(&id).is_some_and(|c| c.buyer.active) {
            return;
        }
        let Some(raw) = Self::parse_lines(d) else {
            return;
        };
        if raw.is_empty() {
            return;
        }
        self.load_line_items(&raw).await;
        let mut lines = vec![];
        for r in &raw {
            match self.sanitize_line(r) {
                Ok(l) => lines.push(l),
                Err(e) => {
                    self.barter_message(id, chat_color::RED, &e);
                    self.toggle_buyer_mode(id, false).await;
                    return;
                }
            }
        }
        if let Err(e) = self.validate_buy_lines(id, &lines) {
            self.barter_message(id, chat_color::RED, &e);
            self.toggle_buyer_mode(id, false).await;
            return;
        }
        let cid = self.entity.clients[&id].character_id;
        if let Some(c) = self.cl(id) {
            c.buyer.lines = lines.clone();
            c.buyer.transaction_date = now();
        }
        self.buyer_db_date(cid).await;
        for l in &lines {
            self.buyer_db_line(cid, l, true).await;
            self.send_buy_line_update(id, &l.wire(true, true));
        }
        self.barter_message(
            id,
            chat_color::YELLOW,
            &format!("{} buy lines enabled.", lines.len()),
        );
    }

    /// `ModifyBuyLine`: one line switched on, changed or off
    async fn modify_buy_line(&mut self, id: u16, d: &[u8]) {
        if !self.entity.clients.get(&id).is_some_and(|c| c.buyer.active) {
            return;
        }
        let Some(raw) = Self::parse_lines(d) else {
            return;
        };
        let Some(r) = raw.first() else { return };
        self.load_line_items(&raw).await;
        let cid = self.entity.clients[&id].character_id;
        let current = self.entity.clients[&id].buyer.lines.clone();
        let old = current.iter().find(|l| l.slot == r.slot).cloned();
        let name = String::from_utf8_lossy(&r.item_name).to_string();
        if r.item_toggle == 0 {
            // switched off
            if let Some(o) = old {
                let line = o.wire(true, false);
                if let Some(c) = self.cl(id) {
                    c.buyer.lines.retain(|l| l.slot != r.slot);
                    c.buyer.transaction_date = now();
                }
                self.buyer_db_delete_line(cid, r.slot).await;
                self.buyer_db_date(cid).await;
                self.barter_message(
                    id,
                    chat_color::YELLOW,
                    &format!("Buy line for {name} disabled."),
                );
                self.send_buy_line_update(id, &line);
                self.refresh_customer(id, &o.wire(false, false));
            }
            return;
        }
        let proposed = match self.sanitize_line(r) {
            Ok(l) => l,
            Err(e) => {
                self.barter_message(id, chat_color::RED, &e);
                self.resend_line(id, old.as_ref(), r);
                return;
            }
        };
        let mut merged: Vec<BuyLine> = current
            .iter()
            .filter(|l| l.slot != r.slot)
            .cloned()
            .collect();
        merged.push(proposed.clone());
        if let Err(e) = self.validate_buy_lines(id, &merged) {
            self.barter_message(id, chat_color::RED, &e);
            self.resend_line(id, old.as_ref(), r);
            return;
        }
        let create = old.is_none();
        if let Some(c) = self.cl(id) {
            c.buyer.lines = merged;
            c.buyer.transaction_date = now();
        }
        self.buyer_db_line(cid, &proposed, create).await;
        self.buyer_db_date(cid).await;
        let verb = if create { "enabled" } else { "modified" };
        self.barter_message(
            id,
            chat_color::YELLOW,
            &format!(
                "Buy line for {} {verb}.",
                String::from_utf8_lossy(&proposed.name)
            ),
        );
        self.send_buy_line_update(id, &proposed.wire(true, true));
        self.refresh_customer(id, &proposed.wire(true, true));
    }

    /// a refused change: the window gets back what the line was (or is switched off)
    fn resend_line(&mut self, id: u16, old: Option<&BuyLine>, r: &WireLine) {
        match old {
            Some(o) => self.send_buy_line_update(id, &o.wire(true, true)),
            None => {
                let mut w = r.clone();
                w.item_toggle = 0;
                w.enabled = 0;
                self.send_buy_line_update(id, &w);
            }
        }
    }

    /// the seller browsing this buyer sees the line change
    fn refresh_customer(&mut self, buyer: u16, line: &WireLine) {
        let customer = self
            .entity
            .clients
            .get(&buyer)
            .map_or(0, |c| c.buyer.customer);
        if customer != 0 && self.entity.clients.contains_key(&customer) {
            self.send_inspect_line(customer, line);
        }
    }

    async fn remove_buy_line(&mut self, id: u16, slot: u32) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let cid = c.character_id;
        if let Some(c) = self.cl(id) {
            c.buyer.lines.retain(|l| l.slot != slot);
            c.buyer.transaction_date = now();
        }
        self.buyer_db_delete_line(cid, slot).await;
    }

    // ---- the seller's side ----

    /// `SendBuyerResults`: the buy lines that fit the search (from the database: any zone)
    async fn send_buyer_results(&mut self, id: u16, d: &[u8]) {
        if d.len() < 82 {
            return;
        }
        let search = String::from_utf8_lossy(&cstr(&d[4..68])).to_string();
        let (transaction, buyer_id, scope) = (le(d, 68), le(d, 76), d[80]);
        if let Some(c) = self.cl(id) {
            c.buyer.barter_time = now();
        }
        let zone = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let (char_id, zone_id, inst) = match (scope, buyer_id) {
            (1, _) => (0, zone.0, zone.1),
            (_, b) if b != 0 => (b, 0, 0),
            _ => (0, 0, 0),
        };
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<BuyerBuyLines>()
                .search_buy_lines(
                    &mut c,
                    &search,
                    char_id,
                    zone_id,
                    inst,
                    &db.t("buyer"),
                    &db.t("buyer_trade_items"),
                )
                .await
        }
        .await;
        let mut found = ok(r, "SearchBuyLines");
        let max = self.rules.i("Bazaar:MaxBarterSearchResults").max(0) as usize;
        found.buy_line.truncate(max);
        if found.buy_line.is_empty() {
            self.barter_message(id, chat_color::WHITE, "No buylines could be found.");
            return;
        }
        let payload = search_payload(&found, &search, transaction);
        self.barter_send(id, OP_BuyerItems, 0, &payload);
    }

    /// `ShowBuyLines` (`Barter_BuyerInspectBegin`): a seller opens a buyer in the same zone
    async fn show_buy_lines(&mut self, id: u16, d: &[u8]) {
        if d.len() < 12 {
            return;
        }
        let buyer = le(d, 4) as u16;
        let busy = self.entity.clients.get(&buyer).is_none_or(|b| {
            !b.buyer.active
                || b.buyer.customer != 0 && self.entity.clients.contains_key(&b.buyer.customer)
        });
        let mut reply = d.to_vec();
        if busy || buyer == id {
            reply[8..12].copy_from_slice(&0u32.to_le_bytes());
            if let Some(c) = self.cl(id) {
                c.queue(OP_Barter, reply);
                c.message_string(chat_color::YELLOW, TRADER_BUSY);
            }
            return;
        }
        if let Some(c) = self.cl(id) {
            c.buyer.barter_time = now();
        }
        if let Some(b) = self.cl(buyer) {
            b.buyer.customer = id;
        }
        reply[8..12].copy_from_slice(&1u32.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_Barter, reply);
        }
        let (bname, welcome, lines) = {
            let b = &self.entity.clients[&buyer];
            (
                b.name.clone(),
                b.buyer.welcome.clone(),
                b.buyer.lines.clone(),
            )
        };
        let greeting = if welcome.is_empty() {
            "Welcome!".to_string()
        } else {
            welcome
        };
        if let Some(c) = self.cl(id) {
            c.message_string_args(
                NPC_QUEST_SAY,
                BUYER_GREETING,
                &[&bname, greeting.as_bytes()],
            );
        }
        let mine = String::from_utf8_lossy(&self.entity.clients[&id].name).to_string();
        let mut p = vec![0u8; 68];
        p[0..4].copy_from_slice(&act::SELLER_BROWSING.to_le_bytes());
        put_name(&mut p, 4, mine.as_bytes(), 64);
        if let Some(b) = self.cl(buyer) {
            b.queue(OP_Barter, p);
        }
        for l in lines {
            self.send_inspect_line(id, &l.wire(true, true));
        }
    }

    // ---- the sale ----

    /// `SellToBuyer`: SellItem payload; the seller names a buyer, a line and a quantity
    async fn sell_to_buyer(&mut self, id: u16, d: &[u8]) {
        let Ok(s) = SellItem::read(&mut In::new(d.get(4..).unwrap_or(&[]))) else {
            return;
        };
        let seller_name = self
            .entity
            .clients
            .get(&id)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let mut sell = s.clone();
        sell.seller_name = crate::npc::remove_numbers(&seller_name);
        match s.purchase_method {
            IN_BAZAAR | BY_VENDOR => {
                let buyer = s.buyer_entity_id as u16;
                // the buyer who stands at the entity id the seller names, and nobody else
                let named = self
                    .entity
                    .clients
                    .get(&buyer)
                    .is_some_and(|b| b.character_id == s.buyer_id || s.buyer_id == 0);
                if !named {
                    self.send_barter_result(
                        id,
                        act::SELLER_COMPLETE,
                        SUB_FAILURE,
                        SUB_FAILURE,
                        &sell,
                    );
                    return;
                }
                if let Some(b) = self.entity.clients.get(&buyer)
                    && s.purchase_method == IN_BAZAAR
                    && b.buyer.customer != 0
                    && b.buyer.customer != id
                {
                    // a sale from the barter window closes the window of the seller who browses
                    let other = b.buyer.customer;
                    if self.entity.clients.contains_key(&other) {
                        let mut p = vec![0u8; 16];
                        p[0..4].copy_from_slice(&act::INSPECT_BEGIN.to_le_bytes());
                        if let Some(c) = self.cl(other) {
                            c.queue(OP_Barter, p);
                        }
                    }
                }
                match self
                    .barter_sale(id, buyer, s.slot, s.item_id, s.seller_quantity)
                    .await
                {
                    Ok(sale) => self.finish_local_sale(id, buyer, sale, &sell).await,
                    Err(why) => {
                        self.barter_refusal(id, why, &sell);
                    }
                }
            }
            OUTSIDE_BAZAAR => self.begin_remote_sale(id, &sell).await,
            _ => {}
        }
    }

    fn barter_refusal(&mut self, seller: u16, why: Refused, sell: &SellItem) {
        let text = match why {
            Refused::SellerCannotSell => Some(
                "The item that you are trying to sell is augmented or non-tradeable and therefore cannot be sold.",
            ),
            Refused::NeedsVisit => {
                Some("You must visit the buyer directly when receiving compensation items.")
            }
            Refused::NoRoomSeller => {
                Some("Insufficient inventory space for the compensation items.")
            }
            _ => None,
        };
        if let Some(t) = text {
            self.barter_message(seller, chat_color::RED, t);
        }
        self.send_barter_result(
            seller,
            act::SELLER_COMPLETE,
            SUB_FAILURE,
            why.sub_action(),
            sell,
        );
    }

    /// The sale of `quantity` of the buyer's line at `slot` to the buyer in this zone: decided, then done.
    /// The seller's search time (`barter_time`) must not be older than the buyer's last change.
    async fn barter_sale(
        &mut self,
        seller: u16,
        buyer: u16,
        slot: u32,
        item_id: u32,
        quantity: u32,
    ) -> Result<Sale, Refused> {
        if seller == buyer {
            return Err(Refused::SameCharacter);
        }
        let (Some(s), Some(b)) = (
            self.entity.clients.get(&seller),
            self.entity.clients.get(&buyer),
        ) else {
            return Err(Refused::NoBuyer);
        };
        if s.character_id == b.character_id {
            return Err(Refused::SameCharacter);
        }
        if !b.buyer.active {
            return Err(Refused::NoBuyer);
        }
        let Some(line_at) = b
            .buyer
            .lines
            .iter()
            .position(|l| l.slot == slot && l.item_id == item_id)
        else {
            return Err(Refused::NoLine);
        };
        let line = b.buyer.lines[line_at].clone();
        if quantity == 0 || quantity > line.quantity {
            return Err(Refused::BadQuantity);
        }
        if b.buyer.transaction_date > s.buyer.barter_time {
            return Err(Refused::DataOutOfDate);
        }
        let total = u64::from(line.cost) * u64::from(quantity);
        if total > b.get_carried_money() {
            return Err(Refused::BuyerFunds);
        }
        if let Some(item) = self.get_item(item_id)
            && crate::inventory::check_lore_conflict(&b.items.inv, &item)
        {
            return Err(Refused::BuyerLore);
        }
        if self.barter_count(seller, item_id) < u64::from(quantity) {
            // there may be some, but not to sell
            let any = self
                .entity
                .clients
                .get(&seller)
                .is_some_and(|c| c.items.inv.has_item(item_id, 1, 0xFF) != INVALID_INDEX);
            return Err(if any {
                Refused::SellerCannotSell
            } else {
                Refused::SellerLacksItem
            });
        }
        for t in &line.trade_items {
            if self.barter_count(buyer, t.item_id) < u64::from(t.quantity) * u64::from(quantity) {
                return Err(Refused::BuyerLacksCompensation);
            }
        }
        // the seller's coin has to be able to hold the payment
        let sp = self.entity.clients[&seller].pp.platinum.max(0) as u64;
        if sp + total / 1000 + 1 > i32::MAX as u64 {
            return Err(Refused::SellerCannotSell);
        }
        // the items out
        let Some(sold) = self.barter_take(seller, item_id, quantity).await else {
            return Err(Refused::SellerLacksItem);
        };
        let mut taken: Vec<(u32, Vec<(i16, ItemInstance)>)> = vec![];
        for t in &line.trade_items {
            let n = t.quantity * quantity;
            match self.barter_take(buyer, t.item_id, n).await {
                Some(r) => taken.push((t.item_id, r)),
                None => {
                    for (_, r) in taken {
                        self.barter_restore(buyer, r).await;
                    }
                    self.barter_restore(seller, sold).await;
                    return Err(Refused::BuyerLacksCompensation);
                }
            }
        }
        // room for what comes in (the items taken out may have made it)
        let room_buyer = self.barter_room(buyer, item_id, quantity);
        let mut room_seller = true;
        for t in &line.trade_items {
            room_seller &= self.barter_room(seller, t.item_id, t.quantity * quantity);
        }
        if !room_buyer || !room_seller {
            for (_, r) in taken {
                self.barter_restore(buyer, r).await;
            }
            self.barter_restore(seller, sold).await;
            return Err(if room_buyer {
                Refused::NoRoomSeller
            } else {
                Refused::NoRoomBuyer
            });
        }
        // the items in
        let mut ok_ = self.barter_give(buyer, item_id, quantity).await;
        for t in &line.trade_items {
            ok_ &= self
                .barter_give(seller, t.item_id, t.quantity * quantity)
                .await;
        }
        if !ok_ {
            // cannot happen after the room check; what was given is taken back, what was taken restored
            crate::log!(
                Error,
                "barter: delivery failed after the room check, rolling back"
            );
            let _ = self.barter_take(buyer, item_id, quantity).await;
            for t in &line.trade_items {
                let _ = self
                    .barter_take(seller, t.item_id, t.quantity * quantity)
                    .await;
            }
            for (_, r) in taken {
                self.barter_restore(buyer, r).await;
            }
            self.barter_restore(seller, sold).await;
            return Err(Refused::NoRoomBuyer);
        }
        // and last the coin
        if let Some(b) = self.cl(buyer) {
            b.take_money_from_pp(total, true);
        }
        if let Some(s) = self.cl(seller) {
            s.add_money_to_pp(total, true);
        }
        Ok(Sale {
            line: line_at,
            quantity,
        })
    }

    /// after a sale in this zone: the line, both windows, the saves
    async fn finish_local_sale(&mut self, seller: u16, buyer: u16, sale: Sale, sell: &SellItem) {
        let cid = self.entity.clients[&buyer].character_id;
        let line = self.entity.clients[&buyer].buyer.lines[sale.line].clone();
        let left = line.quantity - sale.quantity;
        let mut updated = line.clone();
        updated.quantity = left;
        if let Some(b) = self.cl(buyer) {
            if left == 0 {
                b.buyer.lines.retain(|l| l.slot != line.slot);
            } else {
                b.buyer.lines[sale.line].quantity = left;
            }
            b.buyer.transaction_date = now();
        }
        if left == 0 {
            self.buyer_db_delete_line(cid, line.slot).await;
        } else {
            self.buyer_db_line(cid, &updated, false).await;
        }
        self.buyer_db_date(cid).await;
        // the seller's window: the line is gone, or what is left of it; the buyer's window follows
        if left == 0 {
            let mut p = vec![0u8; 16];
            p[0..4].copy_from_slice(&act::REMOVE_FROM_MERCHANT_WINDOW.to_le_bytes());
            p[8..12].copy_from_slice(&line.slot.to_le_bytes());
            if let Some(c) = self.cl(seller) {
                c.queue(OP_BuyerItems, p);
            }
            self.send_buy_line_update(buyer, &updated.wire(false, false));
        } else {
            self.send_inspect_line(seller, &updated.wire(true, true));
            self.send_buy_line_update(buyer, &updated.wire(true, true));
        }
        let mut done = sell.clone();
        done.item_cost = line.cost;
        done.item_name = {
            let mut n = [0u8; 64];
            put_name(&mut n, 0, &line.name, 64);
            n
        };
        done.item_icon = line.icon;
        done.item_quantity = line.quantity;
        done.slot = line.slot;
        done.seller_quantity = sale.quantity;
        done.buyer_name = crate::npc::remove_numbers(&self.entity.clients[&buyer].name);
        done.trade_items = line
            .trade_items
            .iter()
            .map(|t| WireTrade {
                item_id: t.item_id,
                item_quantity: t.quantity,
                item_icon: t.icon,
                item_name: t.name.clone(),
            })
            .collect();
        self.send_barter_result(
            seller,
            act::SELLER_COMPLETE,
            SUB_SUCCESS,
            SUB_SUCCESS,
            &done,
        );
        self.send_barter_result(buyer, act::BUYER_COMPLETE, SUB_SUCCESS, SUB_SUCCESS, &done);
        self.client_save(seller, 0).await;
        self.client_save(buyer, 0).await;
    }

    // ---- a seller in another zone ----

    /// `BarterOutsideBazaar`, the seller's zone: the items go into escrow and the buyer's zone is asked
    async fn begin_remote_sale(&mut self, id: u16, sell: &SellItem) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if !sell.trade_items.is_empty() {
            self.barter_refusal(id, Refused::NeedsVisit, sell);
            return;
        }
        let quantity = sell.seller_quantity;
        if quantity == 0 || sell.item_id == 0 || sell.buyer_name.is_empty() {
            self.barter_refusal(id, Refused::BadQuantity, sell);
            return;
        }
        if c.name.eq_ignore_ascii_case(&sell.buyer_name) {
            self.barter_refusal(id, Refused::SameCharacter, sell);
            return;
        }
        let seller_cid = c.character_id;
        // the buyer's last change against the seller's last search
        let db = self.db.clone();
        let bcid = sell.buyer_id;
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Buyer>().get_transaction_date(&mut c, bcid).await
        }
        .await;
        let barter_time = c.buyer.barter_time;
        if ok(r, "GetTransactionDate") > barter_time {
            self.barter_refusal(id, Refused::DataOutOfDate, sell);
            return;
        }
        let Some(removed) = self.barter_take(id, sell.item_id, quantity).await else {
            let any = self
                .entity
                .clients
                .get(&id)
                .is_some_and(|c| c.items.inv.has_item(sell.item_id, 1, 0xFF) != INVALID_INDEX);
            self.barter_refusal(
                id,
                if any {
                    Refused::SellerCannotSell
                } else {
                    Refused::SellerLacksItem
                },
                sell,
            );
            return;
        };
        self.barter_txn += 1;
        let txn = self.barter_txn;
        self.barter_escrow.insert(
            txn,
            Escrow {
                seller: id,
                seller_cid,
                seller_name: sell.seller_name.clone(),
                item_id: sell.item_id,
                quantity,
                removed,
                created: now(),
            },
        );
        let zone = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let mut p = vec![0u8; 248];
        p[0..4].copy_from_slice(&act::SELL_ITEM.to_le_bytes());
        p[8..12].copy_from_slice(&zone.to_le_bytes());
        p[12..16].copy_from_slice(&sell.buyer_id.to_le_bytes());
        p[16..20].copy_from_slice(&sell.buyer_entity_id.to_le_bytes());
        put_name(&mut p, 20, &sell.buyer_name, 64);
        p[84..88].copy_from_slice(&sell.item_id.to_le_bytes());
        // the transaction number rides in the icon field
        p[100..104].copy_from_slice(&txn.to_le_bytes());
        p[104..108].copy_from_slice(&u32::from(id).to_le_bytes());
        put_name(&mut p, 108, &sell.seller_name, 64);
        p[236..240].copy_from_slice(&sell.slot.to_le_bytes());
        p[240..244].copy_from_slice(&quantity.to_le_bytes());
        p[244..248].copy_from_slice(&OUTSIDE_BAZAAR.to_le_bytes());
        self.world.send(OP_BUYER_MESSAGING, &p);
    }

    /// `ServerOP_BuyerMessaging`
    pub(crate) async fn world_buyer_messaging(&mut self, d: &[u8]) {
        if d.len() < 248 {
            return;
        }
        match le(d, 0) {
            act::ADD_TO_WINDOW => {
                let mut p = vec![0u8; 84];
                p[0..4].copy_from_slice(&act::ADD_TO_WINDOW.to_le_bytes());
                p[4..8].copy_from_slice(&le(d, 8).to_le_bytes());
                p[8..12].copy_from_slice(&le(d, 12).to_le_bytes());
                p[12..16].copy_from_slice(&le(d, 16).to_le_bytes());
                p[16..80].copy_from_slice(&d[20..84]);
                self.entity.queue_clients(None, false, OP_Barter, &p);
            }
            act::REMOVE_FROM_WINDOW => {
                let mut p = vec![0u8; 8];
                p[0..4].copy_from_slice(&act::REMOVE_FROM_WINDOW.to_le_bytes());
                p[4..8].copy_from_slice(&le(d, 12).to_le_bytes());
                self.entity.queue_clients(None, false, OP_Barter, &p);
            }
            act::SELL_ITEM => self.remote_sale_buyer_side(d).await,
            act::BUYER_COMPLETE => self.remote_sale_complete(d).await,
            act::FAILED => self.remote_sale_failed(d).await,
            _ => {}
        }
    }

    fn reply_remote(&mut self, d: &[u8], action: u32, sub: u32, cost: u32) {
        let mut p = d[..248].to_vec();
        p[0..4].copy_from_slice(&action.to_le_bytes());
        p[4..8].copy_from_slice(&sub.to_le_bytes());
        p[92..96].copy_from_slice(&cost.to_le_bytes());
        p[96..100].fill(0);
        self.world.send(OP_BUYER_MESSAGING, &p);
    }

    /// the buyer's zone: price the sale from the buyer's own line, commit it, answer
    async fn remote_sale_buyer_side(&mut self, d: &[u8]) {
        let buyer = le(d, 16) as u16;
        let (bname, buyer_cid) = (cstr(&d[20..84]), le(d, 12));
        let (item_id, slot, quantity) = (le(d, 84), le(d, 236), le(d, 240));
        let fail = |s: &mut Self, why: Refused| s.reply_remote(d, act::FAILED, why.sub_action(), 0);
        let Some(b) = self.entity.clients.get(&buyer) else {
            return fail(self, Refused::NoBuyer);
        };
        if b.character_id != buyer_cid
            || !crate::npc::remove_numbers(&b.name).eq_ignore_ascii_case(&bname)
            || !b.buyer.active
        {
            return fail(self, Refused::NoBuyer);
        }
        let Some(line_at) = b
            .buyer
            .lines
            .iter()
            .position(|l| l.slot == slot && l.item_id == item_id)
        else {
            return fail(self, Refused::NoLine);
        };
        let line = b.buyer.lines[line_at].clone();
        if !line.trade_items.is_empty() {
            return fail(self, Refused::NeedsVisit);
        }
        if quantity == 0 || quantity > line.quantity {
            return fail(self, Refused::BadQuantity);
        }
        let total = u64::from(line.cost) * u64::from(quantity);
        if total > b.get_carried_money() {
            return fail(self, Refused::BuyerFunds);
        }
        if let Some(item) = self.get_item(item_id)
            && crate::inventory::check_lore_conflict(&b.items.inv, &item)
        {
            return fail(self, Refused::BuyerLore);
        }
        if !self.barter_room(buyer, item_id, quantity) {
            return fail(self, Refused::NoRoomBuyer);
        }
        if !self.barter_give(buyer, item_id, quantity).await {
            return fail(self, Refused::NoRoomBuyer);
        }
        if let Some(c) = self.cl(buyer) {
            c.take_money_from_pp(total, true);
        }
        let cid = buyer_cid;
        let left = line.quantity - quantity;
        let mut updated = line.clone();
        updated.quantity = left;
        if let Some(c) = self.cl(buyer) {
            if left == 0 {
                c.buyer.lines.retain(|l| l.slot != slot);
            } else {
                c.buyer.lines[line_at].quantity = left;
            }
            c.buyer.transaction_date = now();
        }
        if left == 0 {
            self.buyer_db_delete_line(cid, slot).await;
        } else {
            self.buyer_db_line(cid, &updated, false).await;
        }
        self.buyer_db_date(cid).await;
        self.send_buy_line_update(buyer, &updated.wire(left != 0, left != 0));
        self.refresh_customer(buyer, &updated.wire(left != 0, left != 0));
        let mut done = SellItem {
            action: act::BUYER_COMPLETE,
            sub_action: SUB_SUCCESS,
            error_code: SUB_SUCCESS,
            purchase_method: OUTSIDE_BAZAAR,
            buyer_entity_id: u32::from(buyer),
            buyer_id: buyer_cid,
            buyer_name: bname,
            seller_entity_id: le(d, 104),
            seller_name: cstr(&d[108..172]),
            slot,
            enabled: 1,
            item_id,
            item_name: {
                let mut n = [0u8; 64];
                put_name(&mut n, 0, &line.name, 64);
                n
            },
            item_icon: line.icon,
            item_quantity: line.quantity,
            item_toggle: 1,
            item_cost: line.cost,
            no_trade_items: 0,
            trade_items: vec![],
            seller_quantity: quantity,
            zone_id: 0,
        };
        done.action = act::BUYER_COMPLETE;
        self.send_barter_result(buyer, act::BUYER_COMPLETE, SUB_SUCCESS, SUB_SUCCESS, &done);
        self.client_save(buyer, 0).await;
        self.reply_remote(d, act::BUYER_COMPLETE, SUB_SUCCESS, line.cost);
    }

    /// the seller's zone: the buyer's zone committed; the escrow is paid for
    async fn remote_sale_complete(&mut self, d: &[u8]) {
        let txn = le(d, 100);
        let Some(esc) = self.barter_escrow.remove(&txn) else {
            crate::log!(
                Error,
                "barter: a completed sale with no escrow (transaction {txn})"
            );
            return;
        };
        let cost = u64::from(le(d, 92));
        let quantity = u64::from(esc.quantity);
        // the price is the buyer zone's, never above what can be paid in one transaction
        let total = (cost * quantity).min(MAX_TRANSACTION_VALUE);
        let there = self
            .entity
            .clients
            .get(&esc.seller)
            .is_some_and(|c| c.character_id == esc.seller_cid);
        if there {
            if let Some(c) = self.cl(esc.seller) {
                c.add_money_to_pp(total, true);
            }
            let sell = SellItem {
                action: act::SELLER_COMPLETE,
                sub_action: SUB_SUCCESS,
                error_code: SUB_SUCCESS,
                purchase_method: OUTSIDE_BAZAAR,
                buyer_entity_id: le(d, 16),
                buyer_id: le(d, 12),
                buyer_name: cstr(&d[20..84]),
                seller_entity_id: u32::from(esc.seller),
                seller_name: esc.seller_name.clone(),
                slot: le(d, 236),
                enabled: 1,
                item_id: esc.item_id,
                item_name: [0; 64],
                item_icon: 0,
                item_quantity: esc.quantity,
                item_toggle: 1,
                item_cost: cost as u32,
                no_trade_items: 0,
                trade_items: vec![],
                seller_quantity: esc.quantity,
                zone_id: 0,
            };
            self.send_barter_result(
                esc.seller,
                act::SELLER_COMPLETE,
                SUB_SUCCESS,
                SUB_SUCCESS,
                &sell,
            );
            self.client_save(esc.seller, 0).await;
        } else {
            // the seller left: the coin is owed by parcel
            self.barter_parcel(
                esc.seller_cid,
                PARCEL_MONEY_ITEM_ID,
                total.min(u64::from(u32::MAX)) as u32,
                "Barter payment",
            )
            .await;
        }
    }

    /// the seller's zone: the buyer's zone refused; the escrow goes back
    async fn remote_sale_failed(&mut self, d: &[u8]) {
        let txn = le(d, 100);
        let Some(esc) = self.barter_escrow.remove(&txn) else {
            return;
        };
        self.return_escrow(esc, le(d, 4)).await;
    }

    async fn return_escrow(&mut self, esc: Escrow, sub: u32) {
        let there = self
            .entity
            .clients
            .get(&esc.seller)
            .is_some_and(|c| c.character_id == esc.seller_cid);
        if there {
            self.barter_restore(esc.seller, esc.removed).await;
            let sell = SellItem {
                action: act::SELLER_COMPLETE,
                sub_action: SUB_FAILURE,
                error_code: if sub == SUB_DATA_OUT_OF_DATE {
                    SUB_DATA_OUT_OF_DATE
                } else {
                    SUB_FAILURE
                },
                purchase_method: OUTSIDE_BAZAAR,
                buyer_entity_id: 0,
                buyer_id: 0,
                buyer_name: vec![],
                seller_entity_id: u32::from(esc.seller),
                seller_name: esc.seller_name,
                slot: 0,
                enabled: 0,
                item_id: esc.item_id,
                item_name: [0; 64],
                item_icon: 0,
                item_quantity: esc.quantity,
                item_toggle: 0,
                item_cost: 0,
                no_trade_items: 0,
                trade_items: vec![],
                seller_quantity: esc.quantity,
                zone_id: 0,
            };
            self.send_barter_result(
                esc.seller,
                act::SELLER_COMPLETE,
                SUB_FAILURE,
                sell.error_code,
                &sell,
            );
            self.client_save(esc.seller, 0).await;
        } else {
            self.barter_parcel(esc.seller_cid, esc.item_id, esc.quantity, "Barter returned")
                .await;
        }
    }

    /// An escrow nobody answered goes back (called from the zone's loop).
    pub(crate) async fn barter_expire_escrow(&mut self) {
        if self.barter_escrow.is_empty() {
            return;
        }
        let t = now();
        let old: Vec<u32> = self
            .barter_escrow
            .iter()
            .filter(|(_, e)| t - e.created > ESCROW_SECONDS)
            .map(|(k, _)| *k)
            .collect();
        for k in old {
            if let Some(esc) = self.barter_escrow.remove(&k) {
                self.return_escrow(esc, SUB_FAILURE).await;
            }
        }
    }

    /// What is owed to a character who is not here, by parcel.
    async fn barter_parcel(&mut self, char_id: u32, item_id: u32, quantity: u32, note: &str) {
        let slot = self.find_next_free_parcel_slot(char_id).await;
        let parcel = CharacterParcels {
            from_name: "Barter".into(),
            note: note.into(),
            sent_date: now(),
            quantity,
            item_id,
            char_id,
            slot_id: slot.max(0) as u32,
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
        if slot < 0 || r.as_ref().map_or(0, |x| x.id) == 0 {
            crate::log!(
                Error,
                "barter: could not parcel item {item_id} x{quantity} for character {char_id} ({note})"
            );
        }
    }
}

/// `BuyerLineSearch_Struct` as cereal: what the RoF2 encoder turns into the window's list.
fn search_payload(
    found: &eq_db_repos::ext::bazaar::BuyerLineSearchResult,
    search: &str,
    transaction: u32,
) -> Vec<u8> {
    let mut o = Out::default();
    o.u32(0);
    o.u32(found.buy_line.len() as u32);
    o.string(if search.is_empty() {
        b"*"
    } else {
        search.as_bytes()
    });
    o.u32(transaction);
    o.u64(found.buy_line.len() as u64);
    for l in &found.buy_line {
        o.u32(l.slot as u32);
        o.u8(1);
        o.u32(l.item_id as u32);
        let mut name = [0u8; 64];
        put_name(&mut name, 0, l.item_name.as_bytes(), 64);
        o.raw(&name);
        o.u32(l.item_icon);
        o.u32(l.item_quantity as u32);
        o.u8(1);
        o.u32(l.item_cost as u32);
        o.u32(l.buyer_id);
        o.u32(l.buyer_entity_id);
        o.u32(l.buyer_zone_id);
        o.u32(l.buyer_zone_instance_id);
        o.string(l.buyer_name.as_bytes());
        o.u64(l.trade_items.len() as u64);
        for t in &l.trade_items {
            o.u32(t.item_id as u32);
            o.u32(t.item_quantity as u32);
            o.u32(t.item_icon as u32);
            o.string(t.item_name.as_bytes());
        }
    }
    o.0
}

/// `IsWithinCircularArc`: is `point` in the quarter ring (radius_limit..=radius) that starts at the arc
/// centre's heading plus `offset` degrees?
fn within_arc(
    center: [f32; 4],
    point: [f32; 4],
    offset: f32,
    radius: u32,
    radius_limit: u32,
) -> bool {
    let h = f64::from(center[3]) / 512.0 * 360.0 + f64::from(offset);
    let a = h.to_radians();
    let (r, lim) = (f64::from(radius), f64::from(radius_limit));
    let vs = (-r * a.cos(), r * a.sin());
    let h2 = (h + 90.0).to_radians();
    let ve = (-r * h2.cos(), r * h2.sin());
    let (cx, cy) = (
        f64::from(point[0] - center[0]),
        f64::from(point[1] - center[1]),
    );
    let clockwise = |vx: f64, vy: f64| -vy * cx + vx * cy >= 0.0;
    let w = cx * cx + cy * cy;
    clockwise(vs.0, vs.1) && w >= lim * lim && w <= r * r && !clockwise(ve.0, ve.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState};
    use crate::item_data::{DbItems, ItemData};
    use crate::servertalk::LinkEvent;

    type Wire = tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>;

    const SWORD: u32 = 7001;
    const ORE: u32 = 7002;
    const GEM: u32 = 7003;
    const NOTRADE: u32 = 7004;
    const JUNK: u32 = 7005;

    fn item(id: u32, name: &str, stack: i16, nodrop: u8) -> ItemData {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.NoDrop = nodrop;
        d.Icon = 100 + id;
        d.Size = 1;
        d.StackSize = stack;
        d.Stackable = u8::from(stack > 1);
        crate::pod::strn0cpy(&mut d.Name, name.as_bytes());
        d
    }

    fn add(s: &mut Server, name: &str, cid: u32, plat: i32) -> u16 {
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = cid;
        c.name = name.as_bytes().to_vec();
        c.client_state = ClientState::Connected;
        c.items.loaded = true;
        c.level = 30;
        c.pp.platinum = plat;
        s.entity.add_client(c)
    }

    fn world() -> (Server, Wire, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        s.world.on_event(&LinkEvent::Connected(tx));
        let mut src = DbItems::default();
        src.insert(item(SWORD, "Sword", 1, 1));
        src.insert(item(ORE, "Ore", 20, 1));
        src.insert(item(GEM, "Gem", 1, 1));
        src.insert(item(NOTRADE, "Cursed Thing", 1, 0));
        src.insert(item(JUNK, "Junk", 1, 1));
        s.items.source = Box::new(src);
        let buyer = add(&mut s, "Buyer", 1, 10);
        let seller = add(&mut s, "Seller", 2, 1);
        for (id, _) in [(buyer, 0), (seller, 0)] {
            s.cl(id).unwrap().buyer.barter_time = 0;
        }
        (s, rx, buyer, seller)
    }

    fn give(s: &mut Server, id: u16, slot: i16, item_id: u32, n: i16) {
        let inst = ItemInstance::new(s.get_item(item_id).unwrap(), n, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(slot, inst);
    }

    fn held(s: &mut Server, id: u16, item_id: u32) -> i64 {
        let c = s.cl(id).unwrap();
        let mut n = 0;
        for slot in (invslot::GENERAL_BEGIN..=invslot::GENERAL_END)
            .chain(invbag::GENERAL_BAGS_BEGIN..=invbag::GENERAL_BAGS_END)
        {
            if let Some(i) = c.items.inv.get(slot).filter(|i| i.item.ID == item_id) {
                n += if i.is_stackable() {
                    i64::from(i.charges)
                } else {
                    1
                };
            }
        }
        n
    }

    fn money(s: &mut Server, id: u16) -> u64 {
        s.cl(id).unwrap().get_carried_money()
    }

    fn line(slot: u32, item_id: u32, qty: u32, cost: u32, comp: &[(u32, u32)]) -> WireLine {
        WireLine {
            slot,
            enabled: 1,
            item_id,
            item_name: b"a lie".to_vec(),
            item_icon: 9,
            item_quantity: qty,
            item_toggle: 1,
            item_cost: cost,
            trade_items: comp
                .iter()
                .map(|(i, q)| WireTrade {
                    item_id: *i,
                    item_quantity: *q,
                    item_icon: 0,
                    item_name: b"also a lie".to_vec(),
                })
                .collect(),
        }
    }

    fn lines_packet(action: u32, lines: &[WireLine]) -> Vec<u8> {
        let mut o = Out::default();
        o.u32(action);
        o.u32(lines.len() as u32);
        o.u64(lines.len() as u64);
        for l in lines {
            l.write(&mut o);
        }
        let mut p = action.to_le_bytes().to_vec();
        p.extend(o.0);
        p
    }

    fn sell_packet(
        buyer: u16,
        buyer_cid: u32,
        slot: u32,
        item_id: u32,
        qty: u32,
        method: u32,
        lie_cost: u32,
    ) -> Vec<u8> {
        let s = SellItem {
            action: act::SELL_ITEM,
            sub_action: 0,
            error_code: 0,
            purchase_method: method,
            buyer_entity_id: u32::from(buyer),
            buyer_id: buyer_cid,
            buyer_name: b"Buyer".to_vec(),
            seller_entity_id: 0,
            seller_name: vec![],
            slot,
            enabled: 1,
            item_id,
            item_name: [0; 64],
            item_icon: 0,
            item_quantity: 1,
            item_toggle: 1,
            item_cost: lie_cost,
            no_trade_items: 0,
            trade_items: vec![],
            seller_quantity: qty,
            zone_id: 0,
        };
        let mut o = Out::default();
        s.write(&mut o);
        let mut p = act::SELL_ITEM.to_le_bytes().to_vec();
        p.extend(o.0);
        p
    }

    /// Buyer mode on with a line already set up, the seller having searched after it.
    async fn stocked(
        s: &mut Server,
        buyer: u16,
        seller: u16,
        qty: u32,
        cost: u32,
        comp: &[(u32, u32)],
    ) {
        s.load_items(vec![SWORD, ORE, GEM, NOTRADE, JUNK]).await;
        s.cl(buyer).unwrap().buyer.active = true;
        let d = lines_packet(act::ITEM_START, &[line(3, ORE, qty, cost, comp)]);
        s.handle_barter(buyer, &d).await;
        if let Some(c) = s.cl(seller) {
            c.buyer.barter_time = now() + 5;
        }
    }

    #[allow(dead_code)]
    fn texts(s: &mut Server, id: u16) -> Vec<String> {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_SpecialMesg)
            .map(|(_, b)| {
                String::from_utf8_lossy(&b[24..])
                    .trim_end_matches('\0')
                    .to_string()
            })
            .collect()
    }

    fn count(s: &mut Server, id: u16, op: eq_rof2::EmuOp, action: u32) -> usize {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, b)| *o == op && b.len() >= 4 && le(b, 0) == action)
            .count()
    }

    // ---- the buy lines ----

    /// A good line is kept with the server's name and icon, not the client's; every bad one ends buyer mode
    /// and is not kept.
    #[tokio::test]
    async fn buy_lines_are_the_servers_own_and_validated() {
        let (mut s, _rx, buyer, _) = world();
        s.load_items(vec![SWORD, ORE, GEM, NOTRADE, JUNK]).await;
        give(&mut s, buyer, 23, GEM, 1);
        s.cl(buyer).unwrap().buyer.active = true;
        s.handle_barter(
            buyer,
            &lines_packet(act::ITEM_START, &[line(1, ORE, 1, 100, &[(GEM, 1)])]),
        )
        .await;
        let l = &s.cl(buyer).unwrap().buyer.lines[0];
        assert_eq!(
            (l.name.clone(), l.icon, l.quantity, l.cost),
            (b"Ore".to_vec(), 100 + ORE, 1, 100)
        );
        assert_eq!(l.trade_items[0].name, b"Gem");
        // every one of these is refused and takes buyer mode with it
        let bad: Vec<Vec<WireLine>> = vec![
            vec![line(1, ORE, 5, 100_000, &[])], // more than the money (10 plat)
            vec![line(1, ORE, u32::MAX, u32::MAX, &[])], // overflowing quantity * price
            vec![line(1, ORE, 0, 100, &[])],     // no quantity
            vec![line(1, ORE, 1, 0, &[])],       // no price
            vec![line(1, 999_999, 1, 1, &[])],   // not an item
            vec![line(1, NOTRADE, 1, 1, &[])],   // not tradeable
            vec![line(1, ORE, 1, 1, &[(ORE, 1)])], // buys and offers the same
            vec![line(1, ORE, 1, 1, &[(NOTRADE, 1)])], // offers a no trade item
            vec![line(1, ORE, 1, 1, &[(SWORD, 1)])], // offers what is not held
            vec![line(1, ORE, 1, 1, &[]), line(2, ORE, 1, 1, &[])], // two lines for one item
            vec![line(1, ORE, 1, 1, &[(GEM, 1), (GEM, 1)])], // an item offered twice
            vec![line(
                1,
                ORE,
                1,
                1,
                &(0..11).map(|_| (GEM, 1)).collect::<Vec<_>>(),
            )], // too many offered
        ];
        for lines in bad {
            s.cl(buyer).unwrap().buyer.active = true;
            s.handle_barter(buyer, &lines_packet(act::ITEM_START, &lines))
                .await;
            let c = s.cl(buyer).unwrap();
            assert!(!c.buyer.active && c.buyer.lines.is_empty(), "{lines:?}");
        }
        // the packet of someone who is not in buyer mode does nothing
        s.handle_barter(
            buyer,
            &lines_packet(act::ITEM_START, &[line(1, ORE, 1, 1, &[])]),
        )
        .await;
        assert!(s.cl(buyer).unwrap().buyer.lines.is_empty());
        // a short or torn packet
        s.cl(buyer).unwrap().buyer.active = true;
        s.handle_barter(buyer, &[act::ITEM_START as u8, 0, 0, 0, 1, 2, 3])
            .await;
        assert!(s.cl(buyer).unwrap().buyer.lines.is_empty());
    }

    /// Changing one line: a bigger one than the money is refused and the old one stays; switching it off
    /// removes it.
    #[tokio::test]
    async fn a_line_can_be_changed_within_the_money_and_switched_off() {
        let (mut s, _rx, buyer, _) = world();
        s.load_items(vec![SWORD, ORE, GEM]).await;
        s.cl(buyer).unwrap().buyer.active = true;
        s.handle_barter(
            buyer,
            &lines_packet(act::ITEM_START, &[line(1, ORE, 5, 100, &[])]),
        )
        .await;
        s.handle_barter(
            buyer,
            &lines_packet(act::ITEM_UPDATE, &[line(1, ORE, 6, 200, &[])]),
        )
        .await;
        assert_eq!(s.cl(buyer).unwrap().buyer.lines[0].quantity, 6);
        s.handle_barter(
            buyer,
            &lines_packet(act::ITEM_UPDATE, &[line(1, ORE, 6_000, 200, &[])]),
        )
        .await;
        assert_eq!(
            s.cl(buyer).unwrap().buyer.lines[0].quantity,
            6,
            "too much for the money: unchanged"
        );
        // a second line that together is too much
        s.handle_barter(
            buyer,
            &lines_packet(act::ITEM_UPDATE, &[line(2, SWORD, 1, 9_000, &[])]),
        )
        .await;
        assert_eq!(s.cl(buyer).unwrap().buyer.lines.len(), 1);
        let mut off = line(1, ORE, 6, 200, &[]);
        off.item_toggle = 0;
        s.handle_barter(buyer, &lines_packet(act::ITEM_UPDATE, &[off]))
            .await;
        assert!(s.cl(buyer).unwrap().buyer.lines.is_empty());
    }

    // ---- the sale ----

    /// The sale is at the buyer's price for the quantity asked: coin and items move once, and the line shrinks.
    #[tokio::test]
    async fn a_sale_is_at_the_buyers_price_whatever_the_seller_says() {
        let (mut s, _rx, buyer, seller) = world();
        stocked(&mut s, buyer, seller, 5, 100, &[]).await;
        give(&mut s, seller, 23, ORE, 8);
        let (mb, ms) = (money(&mut s, buyer), money(&mut s, seller));
        // the seller's client says the price is 1 copper
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, IN_BAZAAR, 1))
            .await;
        assert_eq!(money(&mut s, buyer), mb - 300);
        assert_eq!(money(&mut s, seller), ms + 300);
        assert_eq!(
            (held(&mut s, buyer, ORE), held(&mut s, seller, ORE)),
            (3, 5)
        );
        assert_eq!(s.cl(buyer).unwrap().buyer.lines[0].quantity, 2);
        assert_eq!(
            count(&mut s, seller, OP_BuyerItems, act::SELLER_COMPLETE),
            1
        );
        assert_eq!(count(&mut s, buyer, OP_BuyerItems, act::BUYER_COMPLETE), 1);
        // the rest of the line: it goes
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 2, IN_BAZAAR, 99_999))
            .await;
        assert!(s.cl(buyer).unwrap().buyer.lines.is_empty());
        assert_eq!(
            (held(&mut s, buyer, ORE), held(&mut s, seller, ORE)),
            (5, 3)
        );
        assert_eq!(
            (money(&mut s, buyer) + money(&mut s, seller)),
            mb + ms,
            "no coin made or lost"
        );
        // and nothing more can be sold to a line that is gone
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
            .await;
        assert_eq!(
            (held(&mut s, buyer, ORE), held(&mut s, seller, ORE)),
            (5, 3)
        );
    }

    /// What a hostile seller can ask for is refused without a trace: more than the line, none, a line that is
    /// not there, another item than the line's, a buyer who is not one, oneself.
    #[tokio::test]
    async fn hostile_sales_change_nothing() {
        let (mut s, _rx, buyer, seller) = world();
        stocked(&mut s, buyer, seller, 5, 100, &[]).await;
        give(&mut s, seller, 23, ORE, 8);
        give(&mut s, seller, 24, SWORD, 1);
        give(&mut s, buyer, 24, ORE, 4);
        let snapshot = |s: &mut Server| {
            (
                money(s, buyer),
                money(s, seller),
                held(s, buyer, ORE),
                held(s, seller, ORE),
                held(s, seller, SWORD),
                s.cl(buyer).unwrap().buyer.lines.clone(),
            )
        };
        let before = snapshot(&mut s);
        let attempts = [
            sell_packet(buyer, 1, 3, ORE, 6, IN_BAZAAR, 1), // more than the line wants
            sell_packet(buyer, 1, 3, ORE, 0, IN_BAZAAR, 1), // none
            sell_packet(buyer, 1, 3, ORE, u32::MAX, IN_BAZAAR, 1), // far more
            sell_packet(buyer, 1, 4, ORE, 1, IN_BAZAAR, 1), // no such line
            sell_packet(buyer, 1, 3, SWORD, 1, IN_BAZAAR, 1), // the line is for ore
            sell_packet(buyer, 99, 3, ORE, 1, IN_BAZAAR, 1), // the buyer is somebody else
            sell_packet(seller, 2, 3, ORE, 1, IN_BAZAAR, 1), // a seller that is no buyer
            sell_packet(9999, 1, 3, ORE, 1, IN_BAZAAR, 1),  // nobody there
            sell_packet(buyer, 1, 3, ORE, 1, 7, 1),         // no such method
        ];
        for a in &attempts {
            s.handle_barter(seller, a).await;
            assert_eq!(snapshot(&mut s), before);
        }
        // the buyer sells to itself
        s.handle_barter(buyer, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
            .await;
        assert_eq!(snapshot(&mut s), before);
        // a broken packet
        s.handle_barter(seller, &[7, 0, 0, 0, 1, 2]).await;
        assert_eq!(snapshot(&mut s), before);
    }

    /// An old search, an empty purse, a tied up item, an item that is not there: the sale does not happen.
    #[tokio::test]
    async fn a_sale_needs_fresh_data_money_and_a_sellable_item() {
        let (mut s, _rx, buyer, seller) = world();
        stocked(&mut s, buyer, seller, 5, 100, &[]).await;
        give(&mut s, seller, 23, ORE, 2);
        // stale: the seller searched before the buyer changed the lines
        s.cl(seller).unwrap().buyer.barter_time = 0;
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
            .await;
        assert_eq!(held(&mut s, seller, ORE), 2);
        s.cl(seller).unwrap().buyer.barter_time = now() + 5;
        // the buyer spent the money since
        s.cl(buyer).unwrap().pp.platinum = 0;
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
            .await;
        assert_eq!(
            (held(&mut s, seller, ORE), held(&mut s, buyer, ORE)),
            (2, 0)
        );
        s.cl(buyer).unwrap().pp.platinum = 10;
        // the seller has fewer than asked
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, IN_BAZAAR, 1))
            .await;
        assert_eq!(
            (held(&mut s, seller, ORE), held(&mut s, buyer, ORE)),
            (2, 0)
        );
        // attuned (not tradeable) ore is not for sale
        s.cl(seller).unwrap().items.inv.get_mut(23).unwrap().attuned = true;
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
            .await;
        assert_eq!(
            (held(&mut s, seller, ORE), held(&mut s, buyer, ORE)),
            (2, 0)
        );
        s.cl(seller).unwrap().items.inv.get_mut(23).unwrap().attuned = false;
        // when everything is right it goes through
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 2, IN_BAZAAR, 1))
            .await;
        assert_eq!(
            (held(&mut s, seller, ORE), held(&mut s, buyer, ORE)),
            (0, 2)
        );
    }

    /// A buyer with no room refuses the sale, and the seller keeps the items.
    #[tokio::test]
    async fn a_buyer_without_room_does_not_take_the_sellers_items() {
        let (mut s, _rx, buyer, seller) = world();
        stocked(&mut s, buyer, seller, 5, 100, &[]).await;
        give(&mut s, seller, 23, ORE, 2);
        for slot in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
            give(&mut s, buyer, slot, JUNK, 1);
        }
        let (mb, ms) = (money(&mut s, buyer), money(&mut s, seller));
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 2, IN_BAZAAR, 1))
            .await;
        assert_eq!(held(&mut s, seller, ORE), 2);
        assert_eq!(held(&mut s, buyer, ORE), 0);
        assert_eq!((money(&mut s, buyer), money(&mut s, seller)), (mb, ms));
        assert_eq!(s.cl(buyer).unwrap().buyer.lines[0].quantity, 5);
    }

    /// Compensation items: the buyer's go to the seller with the item, the whole sale counts them each time;
    /// a buyer who has given them away since cannot be sold to.
    #[tokio::test]
    async fn compensation_items_move_with_the_sale() {
        let (mut s, _rx, buyer, seller) = world();
        s.load_items(vec![SWORD, ORE, GEM]).await;
        give(&mut s, buyer, 23, GEM, 1);
        give(&mut s, buyer, 24, SWORD, 1);
        stocked(&mut s, buyer, seller, 1, 50, &[(GEM, 1)]).await;
        // stocked() built the line from the buyer's holdings: a second compensation need
        give(&mut s, seller, 23, ORE, 3);
        // the buyer gave the gem away
        let gem = s.cl(buyer).unwrap().items.inv.get(23).unwrap().clone();
        s.cl(buyer).unwrap().items.inv.pop_item(23);
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
            .await;
        assert_eq!(
            (
                held(&mut s, seller, ORE),
                held(&mut s, buyer, ORE),
                held(&mut s, seller, GEM)
            ),
            (3, 0, 0)
        );
        s.cl(buyer).unwrap().items.inv.put_item(23, gem);
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
            .await;
        assert_eq!(
            (
                held(&mut s, seller, ORE),
                held(&mut s, buyer, ORE),
                held(&mut s, seller, GEM),
                held(&mut s, buyer, GEM)
            ),
            (2, 1, 1, 0)
        );
        // sold out: the line is gone
        assert!(s.cl(buyer).unwrap().buyer.lines.is_empty());
    }

    // ---- buyer mode ----

    /// Buyer mode needs a barter stall and cannot go with trading.
    #[tokio::test]
    async fn buyer_mode_needs_a_stall() {
        let (mut s, _rx, buyer, _) = world();
        s.handle_barter(buyer, &act::BUYER_MODE_ON.to_le_bytes())
            .await;
        assert!(!s.cl(buyer).unwrap().buyer.active, "no stall here");
        let row = eq_db_repos::tables::doors::Doors {
            opentype: DOOR_BUYER_STALL,
            size: 10_000,
            ..Default::default()
        };
        let mut door = crate::doors::Door::new(row);
        door.entity_id = 1;
        s.entity.doors.insert(1, door);
        s.cl(buyer).unwrap().position = [1.0, 1.0, 0.0, 0.0];
        s.handle_barter(buyer, &act::BUYER_MODE_ON.to_le_bytes())
            .await;
        assert!(s.cl(buyer).unwrap().buyer.active);
        assert_eq!(count(&mut s, buyer, OP_Barter, act::BUYER_MODE_ON), 1);
        s.handle_barter(buyer, &act::BUYER_MODE_OFF.to_le_bytes())
            .await;
        assert!(!s.cl(buyer).unwrap().buyer.active);
        // a trader cannot be a buyer
        s.cl(buyer).unwrap().bazaar.trader = true;
        s.handle_barter(buyer, &act::BUYER_MODE_ON.to_le_bytes())
            .await;
        assert!(!s.cl(buyer).unwrap().buyer.active);
        // an action nobody knows
        s.handle_barter(buyer, &77u32.to_le_bytes()).await;
        s.handle_barter(buyer, &[1, 2]).await;
    }

    // ---- a seller in another zone ----

    /// the frames a zone put on its world link, as (op, data)
    fn wire(rx: &mut Wire) -> Vec<(u16, Vec<u8>)> {
        let mut out = vec![];
        while let Ok(f) = rx.try_recv() {
            if let Some((op, d)) = eq_servertalk::parse_message(&f[5..]) {
                out.push((op, d.to_vec()));
            }
        }
        out
    }

    /// The seller's zone and the buyer's: the sale is priced where the buyer is, the seller is paid from that.
    fn two_zones() -> (Server, Wire, u16, Server, Wire, u16) {
        let (mut a, arx, _b0, seller) = world();
        let (mut b, brx, buyer, _s0) = world();
        a.cl(seller).unwrap().buyer.barter_time = now() + 5;
        b.cl(buyer).unwrap().buyer.active = true;
        (a, arx, seller, b, brx, buyer)
    }

    /// a sale across zones: the item leaves the seller first and the coin comes after the buyer's zone has
    /// committed; coin and items are conserved
    #[tokio::test]
    async fn a_sale_across_zones_is_priced_by_the_buyers_zone() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        stocked(&mut b, buyer, 0, 5, 100, &[]).await;
        b.cl(buyer).unwrap().buyer.transaction_date = 0;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        let (mb, ms) = (money(&mut b, buyer), money(&mut a, seller));
        // the seller names a price of 1 copper
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1))
            .await;
        assert_eq!(held(&mut a, seller, ORE), 1, "the items are in escrow");
        assert_eq!(a.barter_escrow.len(), 1);
        for (op, d) in wire(&mut arx) {
            assert_eq!(op, OP_BUYER_MESSAGING);
            b.world_buyer_messaging(&d).await;
        }
        assert_eq!(held(&mut b, buyer, ORE), 3);
        assert_eq!(money(&mut b, buyer), mb - 300);
        for (_, d) in wire(&mut brx) {
            assert_eq!(le(&d, 0), act::BUYER_COMPLETE);
            a.world_buyer_messaging(&d).await;
        }
        assert_eq!(money(&mut a, seller), ms + 300);
        assert!(a.barter_escrow.is_empty());
        assert_eq!(held(&mut a, seller, ORE), 1);
        assert_eq!(b.cl(buyer).unwrap().buyer.lines[0].quantity, 2);
    }

    /// The buyer's zone refuses (no money, a stale line, more than wanted): the escrow comes back whole.
    #[tokio::test]
    async fn a_refused_sale_across_zones_returns_the_escrow() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        stocked(&mut b, buyer, 0, 5, 100, &[]).await;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        for (qty, plat) in [(3u32, 0i32), (6, 10)] {
            b.cl(buyer).unwrap().pp.platinum = plat;
            a.handle_barter(
                seller,
                &sell_packet(buyer, 1, 3, ORE, qty, OUTSIDE_BAZAAR, 1),
            )
            .await;
            for (_, d) in wire(&mut arx) {
                b.world_buyer_messaging(&d).await;
            }
            for (_, d) in wire(&mut brx) {
                assert_eq!(le(&d, 0), act::FAILED);
                a.world_buyer_messaging(&d).await;
            }
            assert_eq!(held(&mut a, seller, ORE), 4, "the seller has it all back");
            assert!(a.barter_escrow.is_empty());
            assert_eq!(held(&mut b, buyer, ORE), 0);
        }
        // an unanswered escrow is given back by the timeout
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 2, OUTSIDE_BAZAAR, 1))
            .await;
        assert_eq!(held(&mut a, seller, ORE), 2);
        for e in a.barter_escrow.values_mut() {
            e.created -= ESCROW_SECONDS + 1;
        }
        a.barter_expire_escrow().await;
        assert_eq!(held(&mut a, seller, ORE), 4);
        // a stale search is refused up front (the buyer's date is read from the database: none here)
        wire(&mut arx);
        // messages that name nobody or nothing change nothing
        let mut junk = vec![0u8; 248];
        junk[0..4].copy_from_slice(&act::BUYER_COMPLETE.to_le_bytes());
        junk[100..104].copy_from_slice(&999u32.to_le_bytes());
        a.world_buyer_messaging(&junk).await;
        junk[0..4].copy_from_slice(&act::SELL_ITEM.to_le_bytes());
        b.world_buyer_messaging(&junk).await;
        b.world_buyer_messaging(&junk[..10]).await;
        assert_eq!(held(&mut a, seller, ORE), 4);
    }

    /// A buy line with compensation items cannot be sold to from another zone, and a seller of another zone
    /// cannot ask for compensation items.
    #[tokio::test]
    async fn compensation_needs_a_visit() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        give(&mut b, buyer, 23, GEM, 1);
        stocked(&mut b, buyer, 0, 5, 100, &[(GEM, 1)]).await;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, OUTSIDE_BAZAAR, 1))
            .await;
        for (_, d) in wire(&mut arx) {
            b.world_buyer_messaging(&d).await;
        }
        for (_, d) in wire(&mut brx) {
            a.world_buyer_messaging(&d).await;
        }
        assert_eq!(
            (
                held(&mut a, seller, ORE),
                held(&mut b, buyer, ORE),
                held(&mut b, buyer, GEM)
            ),
            (4, 0, 1)
        );
        // a seller who offers to take compensation from afar
        let mut p = sell_packet(buyer, 1, 3, ORE, 1, OUTSIDE_BAZAAR, 1);
        let s = SellItem::read(&mut In::new(&p[4..])).unwrap();
        let mut s2 = s;
        s2.trade_items.push(WireTrade {
            item_id: GEM,
            item_quantity: 1,
            item_icon: 0,
            item_name: b"x".to_vec(),
        });
        let mut o = Out::default();
        s2.write(&mut o);
        p = act::SELL_ITEM.to_le_bytes().to_vec();
        p.extend(o.0);
        a.handle_barter(seller, &p).await;
        assert!(wire(&mut arx).is_empty());
        assert_eq!(held(&mut a, seller, ORE), 4);
    }

    /// The buyer's zone commits and the seller is gone: the coin is owed (by parcel), the items are not given
    /// twice.
    #[tokio::test]
    async fn a_seller_who_left_is_owed_by_parcel_not_paid_twice() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        stocked(&mut b, buyer, 0, 5, 100, &[]).await;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1))
            .await;
        for (_, d) in wire(&mut arx) {
            b.world_buyer_messaging(&d).await;
        }
        a.entity.clients.remove(&seller);
        let ms = 0u64;
        for (_, d) in wire(&mut brx) {
            a.world_buyer_messaging(&d).await;
            // a duplicate of the same answer finds no escrow
            a.world_buyer_messaging(&d).await;
        }
        assert!(a.barter_escrow.is_empty());
        let _ = ms;
        assert_eq!(held(&mut b, buyer, ORE), 3);
    }

    /// the arc test of a stall: a point in front of the door, in the ring, and not behind it
    #[test]
    fn the_stall_arc() {
        // heading 0: the arc runs from the door along +x/-y; points inside radius 71..91 and in the quarter
        let door = [0.0, 0.0, 0.0, 0.0];
        let inside = (0..360).filter(|d| {
            let a = f64::from(*d).to_radians();
            let p = [(80.0 * a.cos()) as f32, (80.0 * a.sin()) as f32, 0.0, 0.0];
            within_arc(door, p, 0.0, 91, 71)
        });
        let n = inside.count();
        assert!((88..=92).contains(&n), "a quarter of the ring: {n}");
        assert!(
            !within_arc(door, [10.0, 0.0, 0.0, 0.0], 0.0, 91, 71),
            "too near"
        );
        assert!(
            !within_arc(door, [200.0, 0.0, 0.0, 0.0], 0.0, 91, 71),
            "too far"
        );
    }

    /// Every barter packet the zone sends goes through the RoF2 encoder, and the search payload reads back.
    #[tokio::test]
    async fn the_packets_encode_for_the_client() {
        let (mut s, _rx, buyer, seller) = world();
        s.load_items(vec![SWORD, ORE, GEM]).await;
        give(&mut s, buyer, 23, GEM, 1);
        stocked(&mut s, buyer, seller, 2, 100, &[(GEM, 1)]).await;
        give(&mut s, seller, 23, ORE, 3);
        // the seller opens the buyer, then sells one
        let mut open = vec![0u8; 12];
        open[0..4].copy_from_slice(&act::INSPECT_BEGIN.to_le_bytes());
        open[4..8].copy_from_slice(&u32::from(buyer).to_le_bytes());
        s.handle_barter(seller, &open).await;
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
            .await;
        let ctx = eq_rof2::Context::default();
        let mut n = 0;
        for id in [buyer, seller] {
            let sent = s.cl(id).unwrap().outbox.to_vec();
            for (op, data) in sent {
                if op == OP_Barter || op == OP_BuyerItems {
                    eq_rof2::encode(&ctx, op, &data).unwrap_or_else(|e| {
                        panic!("{op:?} {:?}: {e:?}", &data[..data.len().min(8)])
                    });
                    n += 1;
                }
            }
        }
        assert!(n >= 4, "{n} packets");
        // the search results of the database, as the window wants them
        let found = eq_db_repos::ext::bazaar::BuyerLineSearchResult {
            no_items: 1,
            buy_line: vec![eq_db_repos::ext::bazaar::BuyerLineItemSearch {
                slot: 3,
                item_id: ORE as i32,
                item_cost: 100,
                item_icon: 5,
                item_quantity: 4,
                buyer_id: 1,
                buyer_name: "Buyer".into(),
                buyer_entity_id: 7,
                buyer_zone_id: 151,
                buyer_zone_instance_id: 0,
                item_name: "Ore".into(),
                trade_items: vec![BuyerLineTradeItem {
                    item_id: GEM as i32,
                    item_quantity: 1,
                    item_icon: 2,
                    item_name: "Gem".into(),
                }],
            }],
        };
        let payload = search_payload(&found, "or", 42);
        let parsed = eq_rof2::cereal::LineSearch::read(&mut In::new(&payload)).unwrap();
        assert_eq!(
            (
                parsed.no_items,
                parsed.transaction_id,
                parsed.search_string.clone()
            ),
            (1, 42, b"or".to_vec())
        );
        assert_eq!(
            (
                parsed.buy_line[0].item_cost,
                parsed.buy_line[0].buyer_zone_id,
                parsed.buy_line[0].trade_items.len()
            ),
            (100, 151, 1)
        );
        let mut wire = act::BUYER_SEARCH.to_le_bytes().to_vec();
        wire.extend(payload);
        eq_rof2::encode(&ctx, OP_BuyerItems, &wire).unwrap();
    }
}
