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
//! sent in full (not as the C++ partial update), the camp / zone checks of a
//! buyer beyond ending buyer mode. `PlayerEvent::BARTER_TRANSACTION` is `pe_barter`.

use crate::transfer_check::Transfer;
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

#[cfg(test)]
mod save_tests;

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
    /// internal: the seller's zone asks the buyer's zone what became of a transaction
    pub const QUERY: u32 = 56;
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
/// an unanswered escrow asks the buyer's zone how the sale went every this many seconds
const ESCROW_QUERY_SECONDS: i64 = 20;
/// the buyer's zone keeps what it decided about a transaction this long
const OUTCOME_KEEP_SECONDS: i64 = 3600;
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
    /// the milliseconds into that second (a search and an edit in the same second are told apart)
    pub transaction_sub: u32,
    /// the entity id of the seller browsing this buyer's lines (0 = none)
    pub customer: u16,
    /// `SetBarterTime`: when this client last searched or opened a buyer
    pub barter_time: i64,
    /// the milliseconds into that second
    pub barter_sub: u32,
}

/// What `barter_take` took: the slot, the instance before and how many of it were taken.
pub type Removed = Vec<(i16, ItemInstance, u32)>;

/// The barterable slots of an inventory as they were (`barter_snapshot`).
pub(crate) type Snap = Vec<(i16, Option<ItemInstance>)>;

/// Items a seller's zone holds while the buyer's zone decides.
#[derive(Clone, Debug)]
pub struct Escrow {
    pub seller: u16,
    pub seller_cid: u32,
    pub seller_name: Vec<u8>,
    pub item_id: u32,
    pub quantity: u32,
    pub removed: Removed,
    pub created: i64,
    /// the zone's boot nonce and the transaction number: with the zone and instance the transaction's identity
    pub nonce: u32,
    pub txn: u32,
    pub next_query: i64,
    /// the request as sent, to ask after it
    pub request: Vec<u8>,
}

/// What the buyer's zone decided about a transaction (kept, so that a repeated or late message cannot commit it
/// twice or after it was given up).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// committed at this price for each
    Done(u32),
    Failed(u32),
    /// asked about before it arrived: it never will commit
    Cancelled,
    /// the buyer zone claimed it and has not finished: nobody may settle it yet
    Pending,
}

/// a transaction's identity: seller zone, instance, boot nonce, number
pub type TxnKey = (u32, u32, u32, u32);

/// What of a sale the buyer's zone decided.
struct Sale {
    line: usize,
    quantity: u32,
}

fn le(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// the zone's boot nonce a message carries in the item name field (eight hex digits)
fn nonce_of(d: &[u8]) -> u32 {
    u32::from_str_radix(&String::from_utf8_lossy(&cstr(&d[172..236])), 16).unwrap_or(0)
}

/// the identity of a transaction: the seller's zone and instance, the zone's boot nonce, the number
fn txn_key(d: &[u8]) -> TxnKey {
    (le(d, 8), le(d, 4), nonce_of(d), le(d, 100))
}

/// the record of a transaction in `data_buckets`
fn store_key(d: &[u8]) -> String {
    let (zone, instance, nonce, txn) = txn_key(d);
    format!("barter:{zone}:{instance}:{nonce:08x}:{txn}")
}

// what a unit test's zones share in place of the database
#[cfg(test)]
thread_local! {
    static TEST_STORE: std::cell::RefCell<HashMap<String, String>> = Default::default();
}

fn cstr(d: &[u8]) -> Vec<u8> {
    d.iter().take_while(|c| **c != 0).copied().collect()
}

fn put_name(buf: &mut [u8], at: usize, name: &[u8], max: usize) {
    let n = name.len().min(max - 1);
    buf[at..at + n].copy_from_slice(&name[..n]);
}

/// (seconds, milliseconds into the second) of one clock reading
fn stamp() -> (i64, u32) {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (d.as_secs() as i64, d.subsec_millis())
}

impl BuyerState {
    /// the lines changed now
    fn touch(&mut self) {
        (self.transaction_date, self.transaction_sub) = stamp();
    }

    /// this seller searched now
    fn touch_search(&mut self) {
        (self.barter_time, self.barter_sub) = stamp();
    }

    /// The lines changed at or after a search made at (`time`, `sub`)?
    fn stale_for(&self, time: i64, sub: u32) -> bool {
        self.transaction_date > time
            || (self.transaction_date == time && self.transaction_sub >= sub)
    }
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
    /// what a side received could not be saved: the sale is undone
    NotSaved,
    /// the record says an earlier run of this request committed it (at this price)
    AlreadyDone(u32),
    /// claimed by another run of this request that has not finished
    InProgress,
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
    // ---- who decides a transaction ----

    /// One record per transaction, written with insert-if-absent into `data_buckets` (its unique key), so
    /// that whoever gets there first decides for every zone and across restarts: the buyer's zone commits a
    /// sale only after claiming `commit:<price>`, the seller's zone gives the items back only after claiming
    /// `cancelled`. Returns the record and whether this call wrote it; None when the store cannot be
    /// reached (the in-memory outcomes and the timed give-up are then all there is).
    async fn barter_decide(&self, key: &str, want: &str) -> Option<(String, bool)> {
        #[cfg(test)]
        if self.db.is_none() {
            return TEST_STORE.with(|m| {
                let mut m = m.borrow_mut();
                if let Some(v) = m.get(key) {
                    return Some((v.clone(), false));
                }
                m.insert(key.to_string(), want.to_string());
                Some((want.to_string(), true))
            });
        }
        use mysql_async::prelude::Queryable;
        let t = self.db.t("data_buckets");
        let expires = now() + 7 * 86400;
        let r: crate::db::R<(String, bool)> = async {
            let mut c = self.db.conn().await?;
            c.query_drop(format!(
                "INSERT IGNORE INTO {t} (`key`, value, expires, account_id, character_id, npc_id, bot_id, zone_id, instance_id) \
                 VALUES ('{key}', '{want}', {expires}, 0, 0, 0, 0, 0, 0)"
            ))
            .await?;
            let wrote = c.affected_rows() > 0;
            let v: Option<String> = c
                .query_first(format!(
                    "SELECT value FROM {t} WHERE `key` = '{key}' AND account_id = 0 AND character_id = 0 \
                     AND npc_id = 0 AND bot_id = 0 AND zone_id = 0 AND instance_id = 0"
                ))
                .await?;
            Ok((v.unwrap_or_default(), wrote))
        }
        .await;
        match r {
            Ok((v, w)) if !v.is_empty() => Some((v, w)),
            Ok(_) => None,
            Err(e) => {
                crate::log!(Error, "barter: the decision record is out of reach: {e}");
                None
            }
        }
    }

    /// The record, if there is one: Err when the store cannot be reached.
    async fn barter_peek(&self, key: &str) -> Result<Option<String>, ()> {
        #[cfg(test)]
        if self.db.is_none() {
            return Ok(TEST_STORE.with(|m| m.borrow().get(key).cloned()));
        }
        use mysql_async::prelude::Queryable;
        let t = self.db.t("data_buckets");
        let r: crate::db::R<Option<String>> = async {
            let mut c = self.db.conn().await?;
            c.query_first(format!(
                "SELECT value FROM {t} WHERE `key` = '{key}' AND account_id = 0 AND character_id = 0 \
                 AND npc_id = 0 AND bot_id = 0 AND zone_id = 0 AND instance_id = 0"
            ))
            .await
        }
        .await;
        r.map_err(|e| {
            crate::log!(Error, "barter: the decision record is out of reach: {e}");
        })
    }

    /// Replaces the record (a commit that could not be completed).
    async fn barter_record(&self, key: &str, value: &str) {
        #[cfg(test)]
        if self.db.is_none() {
            TEST_STORE.with(|m| {
                let mut m = m.borrow_mut();
                if m.get(key).is_some_and(|v| v.starts_with("pending:")) {
                    m.insert(key.to_string(), value.to_string());
                }
            });
            return;
        }
        use mysql_async::prelude::Queryable;
        let t = self.db.t("data_buckets");
        let r: crate::db::R<()> = async {
            let mut c = self.db.conn().await?;
            c.query_drop(format!(
                "UPDATE {t} SET value = '{value}' WHERE `key` = '{key}' AND value LIKE 'pending:%' AND account_id = 0 AND character_id = 0 \
                 AND npc_id = 0 AND bot_id = 0 AND zone_id = 0 AND instance_id = 0"
            ))
            .await
        }
        .await;
        ok(r, "barter decision record");
    }

    /// The outcome a record stands for.
    fn barter_outcome_of(record: &str) -> Outcome {
        if let Some(c) = record.strip_prefix("commit:") {
            Outcome::Done(c.parse().unwrap_or(0))
        } else if record.starts_with("pending:") {
            Outcome::Pending
        } else if let Some(r) = record.strip_prefix("failed:") {
            Outcome::Failed(r.parse().unwrap_or(SUB_FAILURE))
        } else {
            Outcome::Cancelled
        }
    }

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
                if i.item.ID != item_id
                    || i.is_augmented()
                    || !i.is_droppable(true, fv)
                    || i.has_unrecorded()
                {
                    continue;
                }
                // a bag with anything in it stays (selling it would lose what it holds)
                if i.is_class_bag() && !i.contents.is_empty() {
                    continue;
                }
                if i.is_class_bag() && slot <= invslot::GENERAL_END {
                    let base = crate::inventory_profile::InventoryProfile::calc_slot_id2(slot, 0);
                    if (0..i.item.BagSlots)
                        .any(|j| c.items.inv.get(base.wrapping_add(j as i16)).is_some())
                    {
                        continue;
                    }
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
    async fn barter_take(&mut self, id: u16, item_id: u32, quantity: u32) -> Option<Removed> {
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
            removed.push((slot, before, take));
            left -= take;
        }
        Some(removed)
    }

    /// Puts what `barter_take` took back without overwriting what the player has put there since: into its
    /// own slot when that is empty, else onto a stack, else into a free slot. What finds no place is returned
    /// (item, quantity) to be owed some other way.
    async fn barter_restore(&mut self, id: u16, removed: Removed) -> Vec<(u32, u32)> {
        let mut unplaced = vec![];
        for (slot, before, taken) in removed {
            let mut inst = before;
            if inst.is_stackable() {
                inst.charges = taken.min(i16::MAX as u32) as i16;
            }
            let empty = self
                .entity
                .clients
                .get(&id)
                .is_some_and(|c| c.items.inv.get(slot).is_none());
            if empty && self.barter_slot_usable(id, slot) {
                self.put_item_in_inventory(id, slot, inst.clone(), true)
                    .await;
                if self
                    .entity
                    .clients
                    .get(&id)
                    .is_some_and(|c| c.items.inv.get(slot).is_some())
                {
                    continue;
                }
            }
            if self.try_stacking_buy(id, &mut inst).await {
                continue;
            }
            let free = self.entity.clients.get(&id).map_or(INVALID_INDEX, |c| {
                c.items
                    .inv
                    .find_free_slot(false, false, inst.item.Size, false)
            });
            if free != INVALID_INDEX {
                self.put_item_in_inventory(id, free, inst.clone(), true)
                    .await;
            }
            if free == INVALID_INDEX
                || self
                    .entity
                    .clients
                    .get(&id)
                    .is_none_or(|c| c.items.inv.get(free).is_none())
            {
                let n = if inst.is_stackable() {
                    inst.charges.max(0) as u32
                } else {
                    1
                };
                unplaced.push((inst.item.ID, n));
            }
        }
        unplaced
    }

    /// A general slot, or a slot of a bag that is still in its place.
    fn barter_slot_usable(&self, id: u16, slot: i16) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        if (invslot::GENERAL_BEGIN..=invslot::GENERAL_END).contains(&slot) {
            return c.items.inv.slot_enabled(slot);
        }
        (invslot::GENERAL_BEGIN..=invslot::GENERAL_END).any(|g| {
            let base = crate::inventory_profile::InventoryProfile::calc_slot_id2(g, 0);
            c.items.inv.get(g).is_some_and(|b| {
                b.is_class_bag()
                    && (base..base.wrapping_add(b.item.BagSlots as i16)).contains(&slot)
            })
        })
    }

    /// The loose slots (general and their bags) as they are now, to put right after a failed sale.
    pub(crate) fn barter_snapshot(&self, id: u16) -> Snap {
        let Some(c) = self.entity.clients.get(&id) else {
            return vec![];
        };
        [
            (invslot::GENERAL_BEGIN, invslot::GENERAL_END),
            (invbag::GENERAL_BAGS_BEGIN, invbag::GENERAL_BAGS_END),
        ]
        .into_iter()
        .flat_map(|(a, b)| a..=b)
        .map(|slot| (slot, c.items.inv.get(slot).cloned()))
        .collect()
    }

    /// Undoes whatever a failed sale wrote: every slot that differs from the snapshot is put back as it was
    /// (merges into stacks, new items, removed ones), not guessed by item id.
    pub(crate) async fn barter_rollback(&mut self, id: u16, snap: Snap) {
        let key =
            |i: &Option<ItemInstance>| i.as_ref().map(|i| (i.item.ID, i.charges, i.serial_number));
        for (slot, before) in snap {
            let now = self
                .entity
                .clients
                .get(&id)
                .and_then(|c| c.items.inv.get(slot))
                .cloned();
            if key(&now) == key(&before) {
                continue;
            }
            match before {
                Some(inst) => {
                    self.put_item_in_inventory(id, slot, inst, true).await;
                }
                None => {
                    self.delete_item_in_inventory(id, slot, 0, true, true).await;
                }
            }
        }
    }

    /// Can all of `needs` (item id, quantity) be delivered to `id` together? The stacks that are not full are
    /// used first, and then the free slots, each by the smallest slot that holds the item (the items that
    /// need most room choose first), so that two items cannot both count the same last slot.
    fn barter_room_all(&self, id: u16, needs: &[(u32, u32)]) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let inv = &c.items.inv;
        // the free slots as the largest size each takes (a general slot takes any)
        let mut free: Vec<u8> = vec![];
        for slot in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
            if !inv.slot_enabled(slot) {
                continue;
            }
            match inv.get(slot) {
                None => free.push(u8::MAX),
                // a quiver does not take a general item: not counted (the placement skips it too)
                Some(b)
                    if b.is_class_bag()
                        && b.item.BagType != crate::item_data::item::BAG_TYPE_QUIVER =>
                {
                    let base = crate::inventory_profile::InventoryProfile::calc_slot_id2(slot, 0);
                    for j in 0..b.item.BagSlots {
                        if inv.get(base.wrapping_add(j as i16)).is_none() {
                            free.push(b.item.BagSize);
                        }
                    }
                }
                _ => {}
            }
        }
        let mut wanted: Vec<(u8, u64)> = vec![];
        for (item_id, quantity) in needs {
            let Some(item) = self.get_item(*item_id) else {
                return false;
            };
            let mut left = u64::from(*quantity);
            if item.Stackable != 0 {
                let stack = item.StackSize.max(1) as u64;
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
                            .filter(|i| i.item.ID == *item_id && i.is_stackable())
                        {
                            left =
                                left.saturating_sub(stack.saturating_sub(i.charges.max(0) as u64));
                        }
                    }
                }
                wanted.push((item.Size, left.div_ceil(stack)));
            } else {
                wanted.push((item.Size, left));
            }
        }
        // the items of the largest size first, each slot to the smallest that holds it
        wanted.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
        free.sort_unstable();
        for (size, slots) in wanted {
            for _ in 0..slots {
                let Some(at) = free.iter().position(|cap| *cap >= size) else {
                    return false;
                };
                free.remove(at);
            }
        }
        true
    }

    /// Can `quantity` of the item be delivered to `id` (the stacks that are not full, the free slots that fit)?
    fn barter_room(&self, id: u16, item_id: u32, quantity: u32) -> bool {
        self.barter_room_all(id, &[(item_id, quantity)])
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
        let snap = self.barter_snapshot(id);
        let mut left = quantity;
        while left > 0 {
            let n = if stackable { left.min(stack) } else { 1 };
            let mut inst = ItemInstance::new(item.clone(), n as i16, &mut self.items.serials);
            if !self.try_stacking_buy(id, &mut inst).await {
                // PutItemInInventoryWithStacking (inventory.cpp:4675): FindFirstFreeSlotThatFitsItem, which takes the
                // first general slot in order, a bag with room in it counting as that slot
                let free = self.entity.clients.get(&id).map_or(INVALID_INDEX, |c| {
                    c.items.inv.find_first_free_slot_that_fits_item(&inst.item)
                });
                if free == INVALID_INDEX {
                    // undo what was written
                    self.barter_rollback(id, snap).await;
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
        // buying and selling through barter hands items and platinum between players
        if matches!(
            le(d, 0),
            act::BUYER_MODE_ON | act::ITEM_UPDATE | act::ITEM_START | act::SELL_ITEM
        ) && self
            .transfer_blocked(id, Transfer::PlayerMarket, None, true)
            .await
        {
            if le(d, 0) == act::BUYER_MODE_ON
                || self.entity.clients.get(&id).is_some_and(|c| c.buyer.active)
            {
                self.toggle_buyer_mode(id, false).await;
            }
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
        // a scan of every item name (70 ms on PEQ, over a second cold): off the loop
        let sql = format!(
            "SELECT id, name, icon FROM {} WHERE nodrop <> 0 AND INSTR(LOWER(name), '{}') > 0 ORDER BY id LIMIT {max}",
            db.t("items"),
            eq_db_repos::escape(&text)
        );
        let selling = self.entity.clients.get(&id).is_some_and(|c| c.buyer.active);
        let read = async move {
            ok(
                async {
                    let mut c = db.conn().await?;
                    eq_db_repos::repo::query_raw(&mut c, &sql).await
                }
                .await,
                "BuyerItemSearch",
            )
        };
        self.off_loop(id, read, move |s, rows| {
            // the buyer window was closed in the meantime
            if selling && !s.cl(id).is_some_and(|c| c.buyer.active) {
                return;
            }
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
            s.barter_send(id, OP_Barter, act::SEARCH_RESULTS, &o.0);
        })
        .await;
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
        self.set_buyer_mode(id, status, in_space).await;
    }

    /// `toggle_buyer_mode` for where the client stood when it was asked (`IsInBuyerSpace`)
    pub(crate) async fn set_buyer_mode(&mut self, id: u16, status: bool, in_space: bool) {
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
                c.buyer.touch();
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
        self.db.delete_buyer(cid).await;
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

    /// Client::SendBuyerGreeting: the buyer's welcome message (from its `buyer` row: a buyer in
    /// another zone too), or "Welcome!".
    async fn send_buyer_greeting(&mut self, id: u16, buyer_char: u32) {
        let mut msg = self
            .entity
            .by_char_id(buyer_char)
            .and_then(|b| self.entity.clients.get(&b))
            .map(|b| b.buyer.welcome.clone());
        if msg.is_none() {
            let db = self.db.clone();
            msg = ok(
                async {
                    let mut c = db.conn().await?;
                    db.repo::<Buyer>()
                        .get_where(&mut c, &format!("`char_id` = '{buyer_char}'"))
                        .await
                }
                .await,
                "SendBuyerGreeting",
            )
            .into_iter()
            .next()
            .map(|b| b.welcome_message);
        }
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
            // BuyerAddBuyertoBarterWindow_Struct: 4 + 4 + 4 + 4 + 64 = 80 bytes (trading.cpp:3449)
            let mut p = vec![0u8; 80];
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
            c.buyer.touch();
        }
        self.buyer_db_date(cid).await;
        // trading.cpp:3256-3265: each line is answered as the client sent it (its enabled and toggle bytes)
        for (l, r) in lines.iter().zip(&raw) {
            self.buyer_db_line(cid, l, true).await;
            self.send_buy_line_update(id, &l.wire(r.enabled != 0, r.item_toggle != 0));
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
                    c.buyer.touch();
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
            c.buyer.touch();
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
            c.buyer.touch();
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
            c.buyer.touch_search();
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
            c.buyer.touch_search();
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
        if b.buyer.stale_for(s.buyer.barter_time, s.buyer.barter_sub) {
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
        // the seller's purse has to be able to hold the payment in every denomination
        if !self.entity.clients[&seller].money_fits(total) {
            return Err(Refused::SellerCannotSell);
        }
        let (snap_seller, snap_buyer) = (self.barter_snapshot(seller), self.barter_snapshot(buyer));
        // the items out; their saves are held until what each side receives is saved (the two characters' saves
        // run on separate queues), so a crash duplicates at worst and never loses
        self.hold_inventory_saves();
        let taken = self.barter_take(seller, item_id, quantity).await;
        let seller_out = self.take_held_saves(false);
        if taken.is_none() {
            self.take_held_saves(true);
            return Err(Refused::SellerLacksItem);
        }
        let mut buyer_short = false;
        for t in &line.trade_items {
            if self
                .barter_take(buyer, t.item_id, t.quantity * quantity)
                .await
                .is_none()
            {
                buyer_short = true;
                break;
            }
        }
        let buyer_out = self.take_held_saves(true);
        // nothing taken was written: the rollback puts the slots back in memory (and saves them as they were)
        if buyer_short {
            self.barter_rollback(buyer, snap_buyer).await;
            self.barter_rollback(seller, snap_seller).await;
            return Err(Refused::BuyerLacksCompensation);
        }
        // room for what comes in (the items taken out may have made it)
        let room_buyer = self.barter_room_all(buyer, &[(item_id, quantity)]);
        let comp: Vec<(u32, u32)> = line
            .trade_items
            .iter()
            .map(|t| (t.item_id, t.quantity * quantity))
            .collect();
        let room_seller = self.barter_room_all(seller, &comp);
        if !room_buyer || !room_seller {
            self.barter_rollback(buyer, snap_buyer).await;
            self.barter_rollback(seller, snap_seller).await;
            return Err(if room_buyer {
                Refused::NoRoomSeller
            } else {
                Refused::NoRoomBuyer
            });
        }
        let cid = |s: &Self, id: u16| s.entity.clients.get(&id).map_or(0, |c| c.character_id);
        let (buyer_got, seller_got) = (
            self.writer.mark(cid(self, buyer)),
            self.writer.mark(cid(self, seller)),
        );
        // the items in; should one not fit after all, every slot written is put back as it was
        let mut ok_ = self.barter_give(buyer, item_id, quantity).await;
        for t in &line.trade_items {
            if !ok_ {
                break;
            }
            ok_ = self
                .barter_give(seller, t.item_id, t.quantity * quantity)
                .await;
        }
        if !ok_ {
            crate::log!(
                Error,
                "barter: delivery failed after the room check, rolling back"
            );
            self.barter_rollback(buyer, snap_buyer).await;
            self.barter_rollback(seller, snap_seller).await;
            return Err(Refused::NoRoomBuyer);
        }
        // what each side received is in the tables before what left either side is written: a save that is given
        // up (or not made in time: the rollback's saves run after it) undoes the sale
        if !(self.writer.landed(&buyer_got, "barter").await
            && self.writer.landed(&seller_got, "barter").await)
        {
            self.barter_rollback(buyer, snap_buyer).await;
            self.barter_rollback(seller, snap_seller).await;
            return Err(Refused::NotSaved);
        }
        let (buyer_cid, seller_cid) = (cid(self, buyer), cid(self, seller));
        // `AddMoneyToPP(total_cost, false)` and `buyer->TakeMoneyFromPP(total_cost, false)` (trading.cpp:1995),
        // neither tells the client
        if let Some(b) = self.cl(buyer) {
            b.take_money_from_pp(total, false);
        }
        // the purse was checked against the same plan: nothing is left over
        if let Some(s) = self.cl(seller) {
            let unpaid = s.add_money_what_fits(total, false);
            debug_assert_eq!(unpaid, 0);
        }
        // the incoming items reuse slots just emptied
        // what each side received is saved: what left the other is not dropped however late
        self.items.moving = true;
        for (id, character, mut out) in [
            (seller, seller_cid, seller_out),
            (buyer, buyer_cid, buyer_out),
        ] {
            if let Some(c) = self.entity.clients.get(&id) {
                crate::inventory::as_it_stands(&mut out, &c.items.inv);
            }
            // each side's coin commits with what left it: a crash never leaves one without the other
            self.hold_coin(id);
            out.extend(self.take_held_saves(true));
            self.submit_held_saves(character, out).await;
        }
        self.items.moving = false;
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
            b.buyer.touch();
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
        self.pe_barter(buyer, "Successful Barter Transaction", &done);
        self.pe_barter(seller, "Successful Barter Transaction", &done);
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
        let barter_sub = c.buyer.barter_sub;
        // (the database keeps whole seconds: only a later second is certain here, the buyer zone decides the rest)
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
        let (zone, instance) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let mut p = vec![0u8; 248];
        p[0..4].copy_from_slice(&act::SELL_ITEM.to_le_bytes());
        // the seller's instance rides in the sub action, the seller's search time at 96, the zone's boot nonce in
        // the item name field: replies find their way back by zone and instance and are checked against these
        p[4..8].copy_from_slice(&instance.to_le_bytes());
        p[8..12].copy_from_slice(&zone.to_le_bytes());
        p[96..100].copy_from_slice(&(barter_time.max(0) as u32).to_le_bytes());
        // the milliseconds of the search second ride in the cost field, which a request does not use
        p[92..96].copy_from_slice(&barter_sub.to_le_bytes());
        put_name(
            &mut p,
            172,
            format!("{:08x}", self.barter_nonce).as_bytes(),
            64,
        );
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
                nonce: self.barter_nonce,
                txn,
                next_query: now() + ESCROW_QUERY_SECONDS,
                request: p.clone(),
            },
        );
        self.world.send(OP_BUYER_MESSAGING, &p);
    }

    /// `ServerOP_BuyerMessaging`
    pub(crate) async fn world_buyer_messaging(&mut self, d: &[u8]) {
        if d.len() < 248 {
            return;
        }
        match le(d, 0) {
            act::ADD_TO_WINDOW => {
                // worldserver.cpp:3833: sizeof(BuyerAddBuyertoBarterWindow_Struct) = 80
                let mut p = vec![0u8; 80];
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
            act::QUERY => self.remote_sale_query(d).await,
            _ => {}
        }
    }

    /// the reply to a request: the same packet with the action, the price (for each) and the reason
    fn reply_remote(&mut self, d: &[u8], action: u32, reason: u32, cost: u32) {
        let mut p = d[..248].to_vec();
        p[0..4].copy_from_slice(&action.to_le_bytes());
        p[92..96].copy_from_slice(&cost.to_le_bytes());
        p[96..100].copy_from_slice(&reason.to_le_bytes());
        self.world.send(OP_BUYER_MESSAGING, &p);
    }

    fn reply_outcome(&mut self, d: &[u8], o: Outcome) {
        match o {
            Outcome::Done(cost) => self.reply_remote(d, act::BUYER_COMPLETE, SUB_SUCCESS, cost),
            Outcome::Failed(reason) => self.reply_remote(d, act::FAILED, reason, 0),
            Outcome::Cancelled => self.reply_remote(d, act::FAILED, SUB_FAILURE, 0),
            // not decided: no answer (the seller's zone asks again later)
            Outcome::Pending => {}
        }
    }

    /// the buyer zone: price the sale from the buyer own line, commit it once, answer; a request that comes
    /// again (or after it was asked about) gets the answer it got, never a second commit
    async fn remote_sale_buyer_side(&mut self, d: &[u8]) {
        self.barter_prune_outcomes();
        let key = txn_key(d);
        if let Some((o, _)) = self.barter_outcomes.get(&key).copied() {
            self.reply_outcome(d, o);
            return;
        }
        // what was decided anywhere comes before any check of this request (a retry after a restart, a
        // sale committed by an earlier run, a cancel by the seller zone)
        match self.barter_peek(&store_key(d)).await {
            Ok(Some(v)) => {
                let o = Self::barter_outcome_of(&v);
                if o != Outcome::Pending {
                    self.barter_outcomes.insert(key, (o, now()));
                }
                self.reply_outcome(d, o);
                return;
            }
            Ok(None) => {}
            // no record, no commit: the sale is refused while the store cannot be reached
            Err(()) => {
                self.reply_outcome(d, Outcome::Failed(SUB_FAILURE));
                return;
            }
        }
        let outcome = match self.remote_sale_commit(d).await {
            Ok(cost) | Err(Refused::AlreadyDone(cost)) => Outcome::Done(cost),
            Err(Refused::InProgress) => Outcome::Pending,
            Err(why) => Outcome::Failed(why.sub_action()),
        };
        if outcome != Outcome::Pending {
            self.barter_outcomes.insert(key, (outcome, now()));
        }
        self.reply_outcome(d, outcome);
    }

    /// the buyer zone: what became of a transaction; one never seen is cancelled, so that it cannot arrive and
    /// commit after the seller zone has given the items back
    async fn remote_sale_query(&mut self, d: &[u8]) {
        self.barter_prune_outcomes();
        let key = txn_key(d);
        if let Some((o, _)) = self.barter_outcomes.get(&key).copied() {
            self.reply_outcome(d, o);
            return;
        }
        // not seen here (the buyer may have moved zones, or this zone restarted): the record decides, and
        // cancels it if nothing was committed anywhere
        let Some((v, _)) = self.barter_decide(&store_key(d), "cancelled").await else {
            return; // unknown: no answer, the seller's zone asks again
        };
        let o = Self::barter_outcome_of(&v);
        if o != Outcome::Pending {
            self.barter_outcomes.insert(key, (o, now()));
        }
        self.reply_outcome(d, o);
    }

    fn barter_prune_outcomes(&mut self) {
        let t = now();
        self.barter_outcomes
            .retain(|_, (_, at)| t - *at < OUTCOME_KEEP_SECONDS);
    }

    /// the commit of a sale from another zone; the price for each on success
    async fn remote_sale_commit(&mut self, d: &[u8]) -> Result<u32, Refused> {
        let buyer = le(d, 16) as u16;
        let (bname, buyer_cid) = (cstr(&d[20..84]), le(d, 12));
        let (item_id, slot, quantity) = (le(d, 84), le(d, 236), le(d, 240));
        let barter_time = i64::from(le(d, 96));
        let Some(b) = self.entity.clients.get(&buyer) else {
            return Err(Refused::NoBuyer);
        };
        if b.character_id != buyer_cid
            || !crate::npc::remove_numbers(&b.name).eq_ignore_ascii_case(&bname)
            || !b.buyer.active
        {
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
        if !line.trade_items.is_empty() {
            return Err(Refused::NeedsVisit);
        }
        if quantity == 0 || quantity > line.quantity {
            return Err(Refused::BadQuantity);
        }
        // the seller searched before the buyer last changed the lines
        if b.buyer.stale_for(barter_time, le(d, 92)) {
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
        if !self.barter_room_all(buyer, &[(item_id, quantity)]) {
            return Err(Refused::NoRoomBuyer);
        }
        // claim the transaction first, as `pending`: the seller's zone cannot cancel it from now on and cannot
        // settle it until this zone says `commit` after the items and the coin have moved; with no record
        // (the store out of reach) nothing is committed
        let ckey = store_key(d);
        match self
            .barter_decide(&ckey, &format!("pending:{}", line.cost))
            .await
        {
            None => return Err(Refused::NoBuyer),
            Some((v, false)) => {
                return match Self::barter_outcome_of(&v) {
                    Outcome::Done(c) => Err(Refused::AlreadyDone(c)),
                    Outcome::Pending => Err(Refused::InProgress),
                    _ => Err(Refused::NoBuyer),
                };
            }
            Some((_, true)) => {}
        }
        if !self.barter_give(buyer, item_id, quantity).await {
            self.barter_record(&ckey, &format!("failed:{SUB_FAILURE}"))
                .await;
            return Err(Refused::NoRoomBuyer);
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
            c.buyer.touch();
        }
        if left == 0 {
            self.buyer_db_delete_line(cid, slot).await;
        } else {
            self.buyer_db_line(cid, &updated, false).await;
        }
        self.buyer_db_date(cid).await;
        self.send_buy_line_update(buyer, &updated.wire(left != 0, left != 0));
        self.refresh_customer(buyer, &updated.wire(left != 0, left != 0));
        let done = SellItem {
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
        self.send_barter_result(buyer, act::BUYER_COMPLETE, SUB_SUCCESS, SUB_SUCCESS, &done);
        self.pe_barter(buyer, "Successful Barter Transaction", &done);
        self.client_save(buyer, 0).await;
        // the items and the coin moved and are saved: now the seller's zone may settle
        self.barter_record(&ckey, &format!("commit:{}", line.cost))
            .await;
        Ok(line.cost)
    }

    /// the escrow a reply belongs to: this zone and instance, this boot of the zone, and the seller, the item
    /// and the quantity of the transaction; anything else is not ours and is ignored
    fn escrow_of_reply(&mut self, d: &[u8]) -> Option<Escrow> {
        let (zone, instance) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let n = le(d, 100);
        let esc = self.barter_escrow.get(&n)?;
        let ours = le(d, 8) == zone
            && le(d, 4) == instance
            && nonce_of(d) == esc.nonce
            && esc.txn == n
            && cstr(&d[108..172]).eq_ignore_ascii_case(&esc.seller_name)
            && le(d, 84) == esc.item_id
            && le(d, 240) == esc.quantity
            && le(d, 104) == u32::from(esc.seller);
        if !ours {
            crate::log!(
                Error,
                "barter: a reply for transaction {n} that does not match its escrow, ignored"
            );
            return None;
        }
        self.barter_escrow.remove(&n)
    }

    /// the seller zone: the buyer zone committed; the escrow is paid for
    async fn remote_sale_complete(&mut self, d: &[u8]) {
        let Some(esc) = self.escrow_of_reply(d) else {
            return;
        };
        let cost = u64::from(le(d, 92));
        let quantity = u64::from(esc.quantity);
        // the price is the buyer zone, never above what can be paid in one transaction
        let total = (cost * quantity).min(MAX_TRANSACTION_VALUE);
        let there = self
            .entity
            .clients
            .get(&esc.seller)
            .is_some_and(|c| c.character_id == esc.seller_cid);
        if there {
            // coin up to what every denomination of the purse holds, the rest by parcel (it would saturate)
            let unpaid = self
                .cl(esc.seller)
                .map_or(total, |c| c.add_money_what_fits(total, true));
            if unpaid > 0 {
                self.barter_parcel(
                    esc.seller_cid,
                    PARCEL_MONEY_ITEM_ID,
                    unpaid as u32,
                    "Barter payment",
                )
                .await;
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
            self.pe_barter_escrow(
                esc.seller,
                "Successful Barter Transaction",
                (&esc.seller_name, esc.item_id, esc.quantity),
                &cstr(&d[20..84]),
                total,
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

    /// the seller zone: the buyer zone refused; the escrow goes back
    async fn remote_sale_failed(&mut self, d: &[u8]) {
        let Some(esc) = self.escrow_of_reply(d) else {
            return;
        };
        self.return_escrow(esc, le(d, 96)).await;
    }

    async fn return_escrow(&mut self, esc: Escrow, sub: u32) {
        let ev = (esc.seller_name.clone(), esc.item_id, esc.quantity);
        let there = self
            .entity
            .clients
            .get(&esc.seller)
            .is_some_and(|c| c.character_id == esc.seller_cid);
        if there {
            for (item, n) in self.barter_restore(esc.seller, esc.removed).await {
                self.barter_parcel(esc.seller_cid, item, n, "Barter returned")
                    .await;
            }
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
            self.pe_barter_escrow(
                esc.seller,
                "Failed Barter Transaction",
                (&ev.0, ev.1, ev.2),
                b"",
                0,
            );
            self.client_save(esc.seller, 0).await;
        } else {
            self.barter_parcel(esc.seller_cid, esc.item_id, esc.quantity, "Barter returned")
                .await;
        }
    }

    /// An escrow nobody has answered is not given back (the buyer zone may have committed): the buyer zone
    /// is asked after the transaction, and answers that it committed, refused, or (never having seen it)
    /// cancels it. Only an escrow that stays unanswered for `ESCROW_GIVE_UP_SECONDS` (the buyer zone gone)
    /// goes back, by parcel. Called from the zone loop.
    pub(crate) async fn barter_expire_escrow(&mut self) {
        self.barter_prune_outcomes();
        self.barter_pay_owed().await;
        if self.barter_escrow.is_empty() {
            return;
        }
        let t = now();
        let keys: Vec<u32> = self.barter_escrow.keys().copied().collect();
        for k in keys {
            let Some(e) = self.barter_escrow.get(&k) else {
                continue;
            };
            // after the first wait the record decides, without anybody having to answer: whatever was
            // committed is paid, and if nothing was, it is cancelled for good (a late request is refused)
            if t >= e.next_query {
                let mut reply = e.request.clone();
                if let Some((v, _)) = self.barter_decide(&store_key(&reply), "cancelled").await {
                    match Self::barter_outcome_of(&v) {
                        Outcome::Pending => {
                            if let Some(e) = self.barter_escrow.get_mut(&k) {
                                e.next_query = t + ESCROW_QUERY_SECONDS;
                            }
                        }
                        Outcome::Done(c) => {
                            reply[0..4].copy_from_slice(&act::BUYER_COMPLETE.to_le_bytes());
                            reply[92..96].copy_from_slice(&c.to_le_bytes());
                            reply[96..100].copy_from_slice(&SUB_SUCCESS.to_le_bytes());
                            self.remote_sale_complete(&reply).await;
                        }
                        o => {
                            let why = if let Outcome::Failed(r) = o {
                                r
                            } else {
                                SUB_FAILURE
                            };
                            reply[0..4].copy_from_slice(&act::FAILED.to_le_bytes());
                            reply[96..100].copy_from_slice(&why.to_le_bytes());
                            self.remote_sale_failed(&reply).await;
                        }
                    }
                    continue;
                }
            }
            let Some(e) = self.barter_escrow.get(&k) else {
                continue;
            };
            if t >= e.next_query {
                // the record is out of reach: ask the buyer's zone, never give up on a clock (it may
                // have committed)
                let mut p = e.request.clone();
                p[0..4].copy_from_slice(&act::QUERY.to_le_bytes());
                self.world.send(OP_BUYER_MESSAGING, &p);
                if let Some(e) = self.barter_escrow.get_mut(&k) {
                    e.next_query = t + ESCROW_QUERY_SECONDS;
                }
            }
        }
    }

    /// What is owed to a character who is not here, by parcel. A parcel that cannot be written stays owed
    /// (in memory, retried by `barter_expire_escrow`) instead of vanishing.
    async fn barter_parcel(&mut self, char_id: u32, item_id: u32, quantity: u32, note: &str) {
        if !self
            .barter_parcel_try(char_id, item_id, quantity, note)
            .await
        {
            crate::log!(
                Error,
                "barter: could not parcel item {item_id} x{quantity} for character {char_id} ({note}), kept owed"
            );
            self.barter_owed
                .push((char_id, item_id, quantity, note.to_string(), now() + 30));
        }
    }

    async fn barter_parcel_try(
        &mut self,
        char_id: u32,
        item_id: u32,
        quantity: u32,
        note: &str,
    ) -> bool {
        let slot = self.find_next_free_parcel_slot(char_id).await;
        if slot < 0 {
            return false;
        }
        let parcel = CharacterParcels {
            from_name: "Barter".into(),
            note: note.into(),
            sent_date: now(),
            quantity,
            item_id,
            char_id,
            slot_id: slot as u32,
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
        r.as_ref().map_or(0, |x| x.id) != 0
    }

    /// Retries what could not be parcelled.
    async fn barter_pay_owed(&mut self) {
        let t = now();
        if self.barter_owed.iter().all(|o| o.4 > t) {
            return;
        }
        for (cid, item, n, note, at) in std::mem::take(&mut self.barter_owed) {
            if at > t || !self.barter_parcel_try(cid, item, n, &note).await {
                self.barter_owed
                    .push((cid, item, n, note, if at > t { at } else { t + 30 }));
            }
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

    /// Client::SendBuyerGreeting: a buyer in another zone greets with the welcome message of
    /// its `buyer` row; no row is "Welcome!". Before, only a buyer in this zone was found.
    #[tokio::test]
    async fn a_buyer_elsewhere_greets_from_its_row() {
        crate::itest::with_scratch(&[("buyer", "id = 0")], |db| async move {
            use mysql_async::prelude::Queryable;
            let mut conn = db.conn().await.unwrap();
            conn.query_drop(format!(
                "INSERT INTO {} (char_id, char_entity_id, char_name, char_zone_id, char_zone_instance_id, transaction_date, welcome_message) VALUES (77, 0, 'Far', 2, 0, NOW(), 'Bring me ore')",
                db.t("buyer")
            ))
            .await
            .unwrap();
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            let id = add(&mut s, "Seller", 5, 0);
            let said = |s: &mut Server| {
                let c = s.entity.clients.get_mut(&id).unwrap();
                let t: Vec<String> = c
                    .outbox
                    .iter()
                    .map(|(_, d)| String::from_utf8_lossy(d).to_string())
                    .collect();
                c.outbox.clear();
                t
            };
            s.send_buyer_greeting(id, 77).await;
            assert!(said(&mut s).iter().any(|m| m.contains("Bring me ore")));
            s.send_buyer_greeting(id, 78).await;
            assert!(said(&mut s).iter().any(|m| m.contains("Welcome!")));
        })
        .await;
    }

    /// `BuyerItemSearch` is a `strstr` over the item names (zone/trading.cpp): `%` and `_` are ordinary characters.
    #[tokio::test]
    async fn an_item_search_takes_wildcards_literally() {
        crate::itest::with_scratch(&[("items", "id IN (1001, 1002)")], |db| async move {
            use mysql_async::prelude::Queryable;
            let mut conn = db.conn().await.unwrap();
            conn.query_drop(format!(
                "UPDATE {} SET nodrop = 1, name = IF(id = 1001, 'Cloth Cap', '100% _Wool\\\\ Cap')",
                db.t("items")
            ))
            .await
            .unwrap();
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            let id = add(&mut s, "Buyer", 5, 0);
            for (text, found) in [
                ("cap", 2),
                ("%", 1),
                ("_", 1),
                ("l\\", 1),
                ("c%p", 0),
                ("c_p", 0),
            ] {
                let mut search = act::BUYER_SEARCH.to_le_bytes().to_vec();
                search.resize(72, 0);
                search[4..4 + text.len()].copy_from_slice(text.as_bytes());
                s.buyer_item_search(id, &search).await;
                let out = std::mem::take(&mut s.cl(id).unwrap().outbox);
                let n = u32::from_le_bytes(out[0].1[8..12].try_into().unwrap());
                assert_eq!(n, found, "{text}");
            }
        })
        .await;
    }

    /// A buyer's item search runs off the loop: with the items table locked the handler returns at once, and the answer
    /// reaches only a client that is still there with its buyer window open.
    #[tokio::test]
    async fn a_slow_item_search_does_not_hold_the_zone() {
        crate::itest::with_scratch(&[("items", "id IN (1001, 1002)")], |db| async move {
            use mysql_async::prelude::Queryable;
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            s.writer.set_sync(false);
            let id = add(&mut s, "Buyer", 5, 0);
            let mut search = act::BUYER_SEARCH.to_le_bytes().to_vec();
            search.resize(72, 0);
            search[4..9].copy_from_slice(b"cloth");
            let answers = |s: &mut Server| {
                let c = s.entity.clients.get_mut(&id).unwrap();
                std::mem::take(&mut c.outbox).len()
            };
            let mut lock = db.conn().await.unwrap();
            for case in ["there", "window closed", "gone"] {
                lock.query_drop(format!("LOCK TABLES {} WRITE", db.t("items")))
                    .await
                    .unwrap();
                s.entity.clients.get_mut(&id).unwrap().buyer.active = true;
                tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    s.buyer_item_search(id, &search),
                )
                .await
                .expect("the loop does not wait for the query");
                assert_eq!(answers(&mut s), 0);
                match case {
                    "window closed" => s.entity.clients.get_mut(&id).unwrap().buyer.active = false,
                    // the same entity id is now another character
                    "gone" => s.entity.clients.get_mut(&id).unwrap().character_id = 6,
                    _ => {}
                }
                lock.query_drop("UNLOCK TABLES").await.unwrap();
                s.finish_one().await;
                assert_eq!(answers(&mut s), usize::from(case == "there"), "{case}");
            }
        })
        .await;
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
        world_on(crate::itest::dead_db())
    }

    fn world_on(db: crate::db::Db) -> (Server, Wire, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, db, vec![]);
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

    /// A sale whose buyer's copy the tables refuse is undone: the seller keeps the stack, nobody pays.
    #[tokio::test]
    async fn a_barter_sale_whose_item_is_not_saved_is_undone() {
        barter_sale_not_saved_by("SIGNAL SQLSTATE '45000'").await;
    }

    /// The same when the write is only slow: it lands after the sale was undone and is taken out again.
    #[tokio::test]
    async fn a_barter_sale_whose_item_is_saved_late_leaves_one_stack() {
        barter_sale_not_saved_by("DO SLEEP(3)").await;
    }

    async fn barter_sale_not_saved_by(fault: &'static str) {
        use mysql_async::prelude::Queryable;
        let tables = [
            ("inventory", ""),
            ("character_currency", ""),
            ("data_buckets", ""),
        ];
        crate::itest::with_scratch(&tables, move |db| async move {
            let (mut s, _rx, buyer, seller) = world_on(db.clone());
            stocked(&mut s, buyer, seller, 5, 100, &[]).await;
            give(&mut s, seller, 23, ORE, 4);
            db.raw(&format!(
                "INSERT INTO {} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES (2, 23, {ORE}, 4, '', 0)",
                db.t("inventory")
            ))
            .await;
            let t = db.t("inventory");
            db.raw(&format!(
                "CREATE TRIGGER {t}_full BEFORE INSERT ON {t} FOR EACH ROW BEGIN IF NEW.character_id = 1 THEN {fault}; END IF; END"
            ))
            .await;
            s.writer = crate::writer::DbWriter::new(db.clone());
            let coin = (money(&mut s, buyer), money(&mut s, seller));
            let pkt = sell_packet(buyer, 1, 3, ORE, 3, IN_BAZAAR, 100);
            s.handle_barter(seller, &pkt).await;
            let _ = s.writer.hold_all().await;
            assert_eq!((money(&mut s, buyer), money(&mut s, seller)), coin);
            assert_eq!((held(&mut s, buyer, ORE), held(&mut s, seller, ORE)), (0, 4));
            let mut c = db.conn().await.unwrap();
            let rows: Vec<(u32, i32, u32)> = c
                .query(format!(
                    "SELECT character_id, slot_id, charges FROM {t} ORDER BY 1, 2"
                ))
                .await
                .unwrap();
            assert_eq!(rows, [(2, 23, 4)]);
        })
        .await;
    }

    /// Each side receives into the slot it just emptied: the held save of that slot must not clear it.
    #[tokio::test]
    async fn a_sale_keeps_what_arrives_in_the_slot_just_emptied() {
        use mysql_async::prelude::Queryable;
        let tables = [
            ("inventory", ""),
            ("character_currency", ""),
            ("data_buckets", ""),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, _rx, buyer, seller) = world_on(db.clone());
            s.load_items(vec![SWORD, ORE, GEM]).await;
            give(&mut s, buyer, 23, GEM, 1);
            stocked(&mut s, buyer, seller, 1, 50, &[(GEM, 1)]).await;
            give(&mut s, seller, 23, ORE, 1);
            let t = db.t("inventory");
            db.raw(&format!(
                "INSERT INTO {t} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES (1, 23, {GEM}, 1, '', 0), (2, 23, {ORE}, 1, '', 0)"
            ))
            .await;
            s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
                .await;
            assert_eq!((held(&mut s, buyer, ORE), held(&mut s, seller, GEM)), (1, 1));
            let mut c = db.conn().await.unwrap();
            let rows: Vec<(u32, i32, u32)> = c
                .query(format!(
                    "SELECT character_id, slot_id, item_id FROM {t} ORDER BY 1, 2"
                ))
                .await
                .unwrap();
            assert_eq!(rows, [(1, 23, ORE), (2, 23, GEM)]);
        })
        .await;
    }

    /// The seller's session is dropped as late: what left them is written all the same, the buyer has it.
    #[tokio::test]
    async fn a_sale_takes_the_item_from_a_seller_whose_saves_are_late() {
        use mysql_async::prelude::Queryable;
        let tables = [
            ("inventory", ""),
            ("character_currency", ""),
            ("data_buckets", ""),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, _rx, buyer, seller) = world_on(db.clone());
            // the test server's own queue runs a job inside submit, where nothing is late
            s.writer = crate::writer::DbWriter::new(db.clone());
            stocked(&mut s, buyer, seller, 1, 50, &[]).await;
            give(&mut s, seller, 23, ORE, 1);
            let t = db.t("inventory");
            db.raw(&format!(
                "INSERT INTO {t} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES (2, 23, {ORE}, 1, '', 0)"
            ))
            .await;
            s.writer
                .submit(2, |_| async { crate::db::note_dropped() })
                .await;
            s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
                .await;
            let _ = s.writer.hold_all().await;
            assert_eq!(held(&mut s, buyer, ORE), 1);
            let mut c = db.conn().await.unwrap();
            let rows: Vec<u32> = c
                .query(format!("SELECT character_id FROM {t}"))
                .await
                .unwrap();
            assert_eq!(rows, [1]);
        })
        .await;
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
        // nor is ore with custom data, which the buyer's copy would not have. Before, it was sold without it.
        let ore = s.cl(seller).unwrap().items.inv.get_mut(23).unwrap();
        ore.custom_data.insert("maker".into(), "me".into());
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
            .await;
        assert_eq!(
            (held(&mut s, seller, ORE), held(&mut s, buyer, ORE)),
            (2, 0)
        );
        let ore = s.cl(seller).unwrap().items.inv.get_mut(23).unwrap();
        ore.custom_data.clear();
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
        // (a sale moves the items both ways, the receiving sides saved first)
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
        let cid = |s: &mut Server, id: u16| s.cl(id).unwrap().character_id;
        let (bc, sc) = (cid(&mut s, buyer), cid(&mut s, seller));
        let (fb, fs) = (s.writer.flushes(bc), s.writer.flushes(sc));
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
            .await;
        // what each side received was saved before what left it (the two characters' saves are on separate
        // queues); before, a crash could lose what had left one side
        assert!(s.writer.flushes(bc) > fb && s.writer.flushes(sc) > fs);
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

    /// `Handle_OP_ClientUpdate` ends buyer mode before it takes the new position (client_packet.cpp:4984), so walking
    /// out of the stall does not also say a stall is needed. Before, it did.
    #[tokio::test]
    async fn walking_out_of_the_stall_ends_buyer_mode_without_a_complaint() {
        let (mut s, _rx, buyer, _) = world();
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
        s.cl(buyer).unwrap().outbox.clear();
        let mut ppu: crate::structs::emu::PlayerPositionUpdateClient_Struct = crate::pod::zeroed();
        (ppu.spawn_id, ppu.x_pos, ppu.y_pos) = (buyer, 1000.0, 1.0);
        s.handle_connected(
            buyer,
            eq_rof2::ops::OP_ClientUpdate,
            crate::pod::bytes(&ppu),
        )
        .await;
        let c = s.cl(buyer).unwrap();
        assert!(!c.buyer.active);
        let said = |t: &[u8]| {
            c.outbox
                .iter()
                .any(|(_, b)| b.windows(t.len()).any(|w| w == t))
        };
        assert!(said(b"Barter Mode OFF"));
        assert!(!said(b"must be in a Barter Stall"));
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
        // an unanswered escrow is asked about, and cancelled at the buyer zone, then given back
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 2, OUTSIDE_BAZAAR, 1))
            .await;
        assert_eq!(held(&mut a, seller, ORE), 2);
        wire(&mut arx);
        for e in a.barter_escrow.values_mut() {
            e.next_query = 0;
        }
        a.barter_expire_escrow().await;
        // nothing was committed anywhere: the seller's zone cancels it in the record and takes it back
        assert_eq!(held(&mut a, seller, ORE), 4);
        assert!(a.barter_escrow.is_empty());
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

    /// the frames a zone put on its world link, delivered to another zone
    async fn deliver(from: &mut Wire, to: &mut Server) -> Vec<u32> {
        let mut actions = vec![];
        for (_, d) in wire(from) {
            actions.push(le(&d, 0));
            to.world_buyer_messaging(&d).await;
        }
        actions
    }

    /// Three zones: two seller zones (own boot nonces, the same transaction numbers) and the buyer's zone.
    fn three_zones() -> (Server, Wire, u16, Server, Wire, u16, Server, Wire, u16) {
        let (mut a, arx, seller_a) = {
            let (a, rx, _b, s) = world();
            (a, rx, s)
        };
        let (mut c, crx, seller_c) = {
            let (c, rx, _b, s) = world();
            (c, rx, s)
        };
        let (mut b, brx, buyer, _s) = world();
        a.barter_nonce = 0xA0A0;
        c.barter_nonce = 0xC0C0;
        b.barter_nonce = 0xB0B0;
        c.cl(seller_c).unwrap().name = b"Other".to_vec();
        for (z, id) in [(&mut a, seller_a), (&mut c, seller_c)] {
            z.cl(id).unwrap().buyer.barter_time = now() + 5;
        }
        b.cl(buyer).unwrap().buyer.active = true;
        (a, arx, seller_a, c, crx, seller_c, b, brx, buyer)
    }

    /// B1: the buyer's zone committed and its answer never reached the seller's zone (the seller moved, the
    /// zone dropped it): the escrow is not given back on the clock, the zone asks, learns that the sale
    /// happened and pays: the item exists once, the coin comes once.
    #[tokio::test]
    async fn a_lost_answer_does_not_return_an_item_that_was_sold() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        a.barter_nonce = 0xA0A0;
        b.barter_nonce = 0xB0B0;
        stocked(&mut b, buyer, 0, 5, 100, &[]).await;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        let (mb, ms) = (money(&mut b, buyer), money(&mut a, seller));
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1))
            .await;
        deliver(&mut arx, &mut b).await;
        assert_eq!(held(&mut b, buyer, ORE), 3, "the buyer's zone committed");
        // the answer is lost
        wire(&mut brx);
        // the clock runs: 70 s later the escrow is asked about, not returned
        for e in a.barter_escrow.values_mut() {
            e.created -= 70;
            e.next_query = 0;
        }
        a.barter_expire_escrow().await;
        // the seller's zone reads the record itself: committed, at the price of the buyer's line
        assert_eq!(held(&mut a, seller, ORE), 1, "not given back");
        assert!(
            deliver(&mut arx, &mut b).await.is_empty(),
            "no question to anybody"
        );
        assert!(a.barter_escrow.is_empty());
        assert_eq!(money(&mut a, seller), ms + 300);
        assert_eq!(money(&mut b, buyer), mb - 300);
        assert_eq!(
            (held(&mut a, seller, ORE), held(&mut b, buyer, ORE)),
            (1, 3)
        );
    }

    /// B1: the question reaches the buyer's zone before the request does: the transaction is cancelled there,
    /// the escrow comes back, and the request that arrives late is refused without a trace.
    #[tokio::test]
    async fn a_late_request_after_the_question_cannot_commit() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        a.barter_nonce = 0xA0A0;
        b.barter_nonce = 0xB0B0;
        stocked(&mut b, buyer, 0, 5, 100, &[]).await;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        let (mb, ms) = (money(&mut b, buyer), money(&mut a, seller));
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1))
            .await;
        let request = wire(&mut arx).remove(0).1;
        // the request is slow: the question overtakes it
        for e in a.barter_escrow.values_mut() {
            e.next_query = 0;
        }
        a.barter_expire_escrow().await;
        assert_eq!(held(&mut a, seller, ORE), 4, "back whole");
        // the late request is refused: the record says cancelled
        b.world_buyer_messaging(&request).await;
        deliver(&mut brx, &mut a).await;
        assert_eq!(
            (held(&mut a, seller, ORE), held(&mut b, buyer, ORE)),
            (4, 0)
        );
        assert_eq!((money(&mut a, seller), money(&mut b, buyer)), (ms, mb));
        // the same request twice commits once
        let (mut a2, mut a2rx, seller2, mut b2, mut b2rx, buyer2) = two_zones();
        a2.barter_nonce = 1;
        b2.barter_nonce = 2;
        stocked(&mut b2, buyer2, 0, 5, 100, &[]).await;
        give(&mut a2, seller2, 23, ORE, 4);
        a2.load_items(vec![ORE]).await;
        a2.handle_barter(
            seller2,
            &sell_packet(buyer2, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1),
        )
        .await;
        let request = wire(&mut a2rx).remove(0).1;
        b2.world_buyer_messaging(&request).await;
        b2.world_buyer_messaging(&request).await;
        assert_eq!(held(&mut b2, buyer2, ORE), 3, "once");
        let replies = wire(&mut b2rx);
        assert_eq!(replies.len(), 2);
        assert!(replies.iter().all(|(_, d)| le(d, 0) == act::BUYER_COMPLETE));
        a2.world_buyer_messaging(&replies[0].1).await;
        a2.world_buyer_messaging(&replies[1].1).await;
        assert_eq!(money(&mut a2, seller2), 1000 + 300, "paid once");
    }

    /// B2: two seller zones whose transaction numbers are the same: an answer for one, delivered to the
    /// other, is not taken for its own (the boot nonce, the zone, the seller and the item are checked).
    #[tokio::test]
    async fn the_same_transaction_number_in_two_zones_is_not_mixed_up() {
        let (mut a, mut arx, seller_a, mut c, mut crx, seller_c, mut b, mut brx, buyer) =
            three_zones();
        stocked(&mut b, buyer, 0, 8, 100, &[]).await;
        for (z, id) in [(&mut a, seller_a), (&mut c, seller_c)] {
            give(z, id, 23, ORE, 4);
            z.load_items(vec![ORE]).await;
        }
        a.handle_barter(
            seller_a,
            &sell_packet(buyer, 1, 3, ORE, 2, OUTSIDE_BAZAAR, 1),
        )
        .await;
        c.handle_barter(
            seller_c,
            &sell_packet(buyer, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1),
        )
        .await;
        assert_eq!(
            (
                a.barter_escrow.keys().copied().collect::<Vec<_>>(),
                c.barter_escrow.keys().copied().collect::<Vec<_>>()
            ),
            (vec![1], vec![1]),
            "both are transaction 1"
        );
        deliver(&mut arx, &mut b).await;
        deliver(&mut crx, &mut b).await;
        let replies = wire(&mut brx);
        assert_eq!(replies.len(), 2);
        let (money_a, money_c) = (money(&mut a, seller_a), money(&mut c, seller_c));
        // each answer is delivered to the wrong zone first
        c.world_buyer_messaging(&replies[0].1).await;
        a.world_buyer_messaging(&replies[1].1).await;
        assert_eq!(
            (c.barter_escrow.len(), a.barter_escrow.len()),
            (1, 1),
            "neither took the other's"
        );
        assert_eq!(
            (money(&mut a, seller_a), money(&mut c, seller_c)),
            (money_a, money_c)
        );
        // then to the right one
        a.world_buyer_messaging(&replies[0].1).await;
        c.world_buyer_messaging(&replies[1].1).await;
        assert_eq!(money(&mut a, seller_a), money_a + 200);
        assert_eq!(money(&mut c, seller_c), money_c + 300);
        assert!(a.barter_escrow.is_empty() && c.barter_escrow.is_empty());
        assert_eq!(
            (
                held(&mut a, seller_a, ORE),
                held(&mut c, seller_c, ORE),
                held(&mut b, buyer, ORE)
            ),
            (2, 1, 5)
        );
    }

    /// B2: an answer that names another item or quantity than the escrow holds is not an answer to it.
    #[tokio::test]
    async fn a_tampered_answer_is_ignored() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        a.barter_nonce = 0xA0A0;
        b.barter_nonce = 0xB0B0;
        stocked(&mut b, buyer, 0, 5, 100, &[]).await;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1))
            .await;
        deliver(&mut arx, &mut b).await;
        let real = wire(&mut brx).remove(0).1;
        let ms = money(&mut a, seller);
        for (at, v) in [
            (84usize, 9999u32),
            (240, 1),
            (104, 77),
            (4, 5),
            (8, 3),
            (172, 0),
        ] {
            let mut bad = real.clone();
            if at == 172 {
                bad[172..180].copy_from_slice(b"deadbeef");
            } else {
                bad[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
            a.world_buyer_messaging(&bad).await;
            assert_eq!(a.barter_escrow.len(), 1, "field at {at}");
        }
        assert_eq!(money(&mut a, seller), ms);
        a.world_buyer_messaging(&real).await;
        assert_eq!(money(&mut a, seller), ms + 300);
    }

    /// B5: the buyer changed the lines after the seller searched: the buyer's zone refuses and the escrow
    /// comes back.
    #[tokio::test]
    async fn a_line_changed_after_the_search_is_refused_at_the_buyer() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        a.barter_nonce = 0xA0A0;
        b.barter_nonce = 0xB0B0;
        stocked(&mut b, buyer, 0, 5, 100, &[]).await;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        // the buyer edits the price down after the seller's search
        b.cl(buyer).unwrap().buyer.transaction_date = now() + 100;
        let mb = money(&mut b, buyer);
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1))
            .await;
        deliver(&mut arx, &mut b).await;
        assert_eq!(deliver(&mut brx, &mut a).await, vec![act::FAILED]);
        assert_eq!(
            (held(&mut a, seller, ORE), held(&mut b, buyer, ORE)),
            (4, 0)
        );
        assert_eq!(money(&mut b, buyer), mb);
    }

    /// B6: a seller whose purse is nearly full is paid what it holds and the rest is owed (by parcel), the
    /// coin does not saturate away.
    #[tokio::test]
    async fn a_nearly_full_purse_is_paid_what_it_holds() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        a.barter_nonce = 0xA0A0;
        b.barter_nonce = 0xB0B0;
        b.cl(buyer).unwrap().pp.platinum = 3_000_000;
        stocked(&mut b, buyer, 0, 2, 1_000_000_000, &[]).await;
        give(&mut a, seller, 23, ORE, 2);
        a.load_items(vec![ORE]).await;
        a.cl(seller).unwrap().pp.platinum = i32::MAX - 10;
        a.cl(seller).unwrap().pp.gold = 0;
        a.cl(seller).unwrap().pp.silver = 0;
        a.cl(seller).unwrap().pp.copper = 0;
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 2, OUTSIDE_BAZAAR, 1))
            .await;
        deliver(&mut arx, &mut b).await;
        assert_eq!(held(&mut b, buyer, ORE), 2);
        deliver(&mut brx, &mut a).await;
        // the platinum fills, the rest of the price goes into the gold: all of it is paid
        assert_eq!(
            money(&mut a, seller),
            (i32::MAX as u64 - 10) * 1000 + 2_000_000_000,
            "nothing lost"
        );
        assert!(a.barter_owed.is_empty());
    }

    /// B3: a sale that gives the seller two compensation items for one free slot is refused up front, and
    /// nothing the seller holds (not even a copy of one of the items) is lost.
    #[tokio::test]
    async fn compensation_that_does_not_fit_costs_the_seller_nothing() {
        let (mut s, _rx, buyer, seller) = world();
        s.load_items(vec![SWORD, ORE, GEM, NOTRADE, JUNK]).await;
        give(&mut s, buyer, 23, GEM, 1);
        give(&mut s, buyer, 24, SWORD, 1);
        s.cl(buyer).unwrap().buyer.active = true;
        s.handle_barter(
            buyer,
            &lines_packet(
                act::ITEM_START,
                &[line(3, ORE, 1, 50, &[(GEM, 1), (SWORD, 1)])],
            ),
        )
        .await;
        assert_eq!(s.cl(buyer).unwrap().buyer.lines.len(), 1);
        s.cl(seller).unwrap().buyer.barter_time = now() + 5;
        // the seller: ore in the first slot, a gem of its own in the second, junk in all the others
        give(&mut s, seller, 23, ORE, 1);
        give(&mut s, seller, 24, GEM, 1);
        for slot in 25..=invslot::GENERAL_END {
            give(&mut s, seller, slot, JUNK, 1);
        }
        let before = (
            held(&mut s, seller, GEM),
            held(&mut s, seller, ORE),
            held(&mut s, seller, SWORD),
        );
        let (mb, ms) = (money(&mut s, buyer), money(&mut s, seller));
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
            .await;
        assert_eq!(
            (
                held(&mut s, seller, GEM),
                held(&mut s, seller, ORE),
                held(&mut s, seller, SWORD)
            ),
            before
        );
        assert_eq!(
            (
                held(&mut s, buyer, GEM),
                held(&mut s, buyer, SWORD),
                held(&mut s, buyer, ORE)
            ),
            (1, 1, 0)
        );
        assert_eq!((money(&mut s, buyer), money(&mut s, seller)), (mb, ms));
    }

    /// B3: the room of several items together: two items for the last free slot do not both fit.
    #[tokio::test]
    async fn room_is_counted_for_all_the_items_together() {
        let (mut s, _rx, _buyer, seller) = world();
        s.load_items(vec![SWORD, ORE, GEM, JUNK]).await;
        for slot in invslot::GENERAL_BEGIN..invslot::GENERAL_END {
            give(&mut s, seller, slot, JUNK, 1);
        }
        assert!(s.barter_room_all(seller, &[(GEM, 1)]));
        assert!(!s.barter_room_all(seller, &[(GEM, 1), (SWORD, 1)]));
        // a stack that has room does not need a slot
        give(&mut s, seller, invslot::GENERAL_BEGIN, ORE, 5);
        assert!(s.barter_room_all(seller, &[(GEM, 1), (ORE, 10)]));
        assert!(!s.barter_room_all(seller, &[(GEM, 1), (SWORD, 1), (ORE, 10)]));
    }

    /// B4: a bag with something in it is not for sale (and not an offered item): the contents would be lost;
    /// an empty one sells.
    #[tokio::test]
    async fn a_bag_with_contents_is_not_sold() {
        let (mut s, _rx, buyer, seller) = world();
        let mut src = DbItems::default();
        for (id, name, class, nodrop) in [(7010u32, "Pouch", 1u8, 1u8), (JUNK, "Junk", 0, 1)] {
            let mut d = item(id, name, 1, nodrop);
            d.ItemClass = class;
            if class == 1 {
                d.BagSlots = 4;
                d.BagSize = 4;
            }
            src.insert(d);
        }
        s.items.source = Box::new(src);
        s.load_items(vec![7010, JUNK]).await;
        s.cl(buyer).unwrap().buyer.active = true;
        s.handle_barter(
            buyer,
            &lines_packet(act::ITEM_START, &[line(3, 7010, 1, 50, &[])]),
        )
        .await;
        assert_eq!(s.cl(buyer).unwrap().buyer.lines.len(), 1);
        s.cl(seller).unwrap().buyer.barter_time = now() + 5;
        give(&mut s, seller, 23, 7010, 1);
        let child = crate::inventory_profile::InventoryProfile::calc_slot_id2(23, 0);
        give(&mut s, seller, child, JUNK, 1);
        let (mb, ms) = (money(&mut s, buyer), money(&mut s, seller));
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, 7010, 1, IN_BAZAAR, 1))
            .await;
        assert_eq!(held(&mut s, seller, 7010), 1, "the bag stays");
        assert_eq!(held(&mut s, seller, JUNK), 1, "and what is in it");
        assert_eq!((money(&mut s, buyer), money(&mut s, seller)), (mb, ms));
        // empty, it sells
        s.cl(seller).unwrap().items.inv.pop_item(child);
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, 7010, 1, IN_BAZAAR, 1))
            .await;
        assert_eq!(
            (held(&mut s, seller, 7010), held(&mut s, buyer, 7010)),
            (0, 1)
        );
    }

    /// An escrow nobody answers is cancelled in the record by the seller zone itself and goes back, once;
    /// a request that comes later is refused.
    #[tokio::test]
    async fn an_escrow_nobody_answers_is_cancelled_and_returned() {
        let (mut a, mut arx, seller, mut b, _brx, buyer) = two_zones();
        a.barter_nonce = 0xA0A0;
        b.barter_nonce = 0xB0B0;
        stocked(&mut b, buyer, 0, 5, 100, &[]).await;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1))
            .await;
        wire(&mut arx);
        for e in a.barter_escrow.values_mut() {
            e.next_query = 0;
        }
        a.barter_expire_escrow().await;
        assert!(a.barter_escrow.is_empty());
        assert_eq!(held(&mut a, seller, ORE), 4, "back, once");
    }

    /// B6: a purse that is full in every denomination cannot be paid; the price is owed (and stays owed when
    /// the parcel cannot be written), not saturated away.
    #[tokio::test]
    async fn an_unpayable_price_stays_owed() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        a.barter_nonce = 0xA0A0;
        b.barter_nonce = 0xB0B0;
        stocked(&mut b, buyer, 0, 2, 100, &[]).await;
        give(&mut a, seller, 23, ORE, 2);
        a.load_items(vec![ORE]).await;
        {
            let pp = &mut a.cl(seller).unwrap().pp;
            pp.platinum = i32::MAX;
            pp.gold = i32::MAX;
            pp.silver = i32::MAX;
            pp.copper = i32::MAX;
        }
        let before = money(&mut a, seller);
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 2, OUTSIDE_BAZAAR, 1))
            .await;
        deliver(&mut arx, &mut b).await;
        deliver(&mut brx, &mut a).await;
        assert_eq!(money(&mut a, seller), before, "nothing saturated or lost");
        assert_eq!(a.barter_owed.len(), 1, "the 200 copper stays owed");
        assert_eq!(a.barter_owed[0].2, 200);
    }

    /// B6: the purse check covers every denomination.
    #[test]
    fn money_fits_in_every_denomination() {
        let mut c = Client::new(
            "127.0.0.1:0".parse().unwrap(),
            0,
            &crate::rules::Rules::default(),
        );
        c.pp.platinum = i32::MAX;
        assert!(c.money_fits(999), "the lower denominations take it");
        c.pp.gold = i32::MAX;
        c.pp.silver = i32::MAX;
        c.pp.copper = i32::MAX - 5;
        assert!(c.money_fits(5));
        assert!(!c.money_fits(6));
        assert_eq!(c.add_money_what_fits(6, false), 1);
        assert_eq!({ c.pp.copper }, i32::MAX);
    }

    /// B1: the buyer moved on after the sale committed: the zone it is in now has never heard of the
    /// transaction, and is asked. The shared record says it committed: the seller is paid, nothing is
    /// given back, and a restarted buyer zone does not commit it a second time.
    #[tokio::test]
    async fn a_buyer_who_moved_does_not_cancel_a_committed_sale() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        let (mut c, mut crx, _cb) = {
            let (c, rx, buyer, _s) = world();
            (c, rx, buyer)
        };
        a.barter_nonce = 0xA0A0;
        b.barter_nonce = 0xB0B0;
        c.barter_nonce = 0xC0C0;
        stocked(&mut b, buyer, 0, 5, 100, &[]).await;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        let ms = money(&mut a, seller);
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1))
            .await;
        let request = wire(&mut arx).remove(0).1;
        b.world_buyer_messaging(&request).await;
        wire(&mut brx); // the answer is lost
        assert_eq!(held(&mut b, buyer, ORE), 3);
        // the question reaches the zone the buyer moved to
        let mut q = request.clone();
        q[0..4].copy_from_slice(&act::QUERY.to_le_bytes());
        c.world_buyer_messaging(&q).await;
        let answers = deliver(&mut crx, &mut a).await;
        assert_eq!(
            answers,
            vec![act::BUYER_COMPLETE],
            "committed, not cancelled"
        );
        assert_eq!(money(&mut a, seller), ms + 300);
        assert_eq!(held(&mut a, seller, ORE), 1);
        // a restarted buyer zone (no memory of it) does not commit the request again
        b.barter_outcomes.clear();
        b.world_buyer_messaging(&request).await;
        assert_eq!(held(&mut b, buyer, ORE), 3, "not committed a second time");
    }

    /// B5: a buyer who changed a line in the very second the seller searched is not sold to at the new
    /// price on the old data.
    #[tokio::test]
    async fn a_same_second_edit_is_out_of_date() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        stocked(&mut b, buyer, 0, 5, 100, &[]).await;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        let t = now();
        a.cl(seller).unwrap().buyer.barter_time = t;
        b.cl(buyer).unwrap().buyer.transaction_date = t;
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1))
            .await;
        deliver(&mut arx, &mut b).await;
        deliver(&mut brx, &mut a).await;
        assert_eq!(
            (held(&mut a, seller, ORE), held(&mut b, buyer, ORE)),
            (4, 0)
        );
    }

    /// B3: undoing a failed sale puts every written slot back as it was: a merge into a stack, a new item in
    /// an empty slot and a taken item, whatever the item ids.
    #[tokio::test]
    async fn rollback_restores_the_slots_not_the_item_ids() {
        let (mut s, _rx, seller, _buyer) = world();
        give(&mut s, seller, 23, ORE, 2);
        give(&mut s, seller, 24, ORE, 3);
        s.load_items(vec![ORE]).await;
        let snap = s.barter_snapshot(seller);
        s.barter_take(seller, ORE, 4).await.unwrap();
        assert!(s.barter_give(seller, ORE, 7).await);
        s.barter_rollback(seller, snap).await;
        assert_eq!(held(&mut s, seller, ORE), 5);
        let c = s.cl(seller).unwrap();
        assert_eq!(c.items.inv.get(23).unwrap().charges, 2);
        assert_eq!(c.items.inv.get(24).unwrap().charges, 3);
        assert!(
            (25..=30).all(|sl| c.items.inv.get(sl).is_none()),
            "no stray stack left"
        );
    }

    /// B9: giving an escrow back does not overwrite what the seller put in the slot meanwhile, nor the
    /// rest of the stack.
    #[tokio::test]
    async fn a_refund_does_not_overwrite_the_slot() {
        let (mut s, _rx, seller, _b) = world();
        give(&mut s, seller, 23, ORE, 4);
        s.load_items(vec![ORE, GEM]).await;
        let removed = s.barter_take(seller, ORE, 3).await.unwrap();
        // 1 ore is left in slot 23; the seller adds to it and puts a gem in another slot
        s.cl(seller).unwrap().items.inv.get_mut(23).unwrap().charges += 5;
        give(&mut s, seller, 24, GEM, 1);
        let unplaced = s.barter_restore(seller, removed).await;
        assert!(unplaced.is_empty());
        assert_eq!(
            held(&mut s, seller, ORE),
            9,
            "6 left + 3 returned, none lost, none overwritten"
        );
        assert_eq!(held(&mut s, seller, GEM), 1, "the new item is still there");
    }

    /// B1 (second look): a transaction the buyer zone has claimed but not finished is neither cancelled nor
    /// settled by the seller zone; once it says commit, the seller is paid.
    #[tokio::test]
    async fn a_claimed_sale_waits_until_the_buyer_zone_commits() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        a.barter_nonce = 0xA0A0;
        b.barter_nonce = 0xB0B0;
        stocked(&mut b, buyer, 0, 5, 100, &[]).await;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        let ms = money(&mut a, seller);
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1))
            .await;
        let request = wire(&mut arx).remove(0).1;
        let key = store_key(&request);
        // the buyer zone is in the middle of it
        TEST_STORE.with(|m| m.borrow_mut().insert(key.clone(), "pending:100".into()));
        for e in a.barter_escrow.values_mut() {
            e.next_query = 0;
        }
        a.barter_expire_escrow().await;
        assert_eq!(a.barter_escrow.len(), 1, "still held");
        assert_eq!((held(&mut a, seller, ORE), money(&mut a, seller)), (1, ms));
        // a repeat of the request while it is pending commits nothing and answers nothing
        b.world_buyer_messaging(&request).await;
        assert!(wire(&mut brx).is_empty());
        assert_eq!(held(&mut b, buyer, ORE), 0);
        // committed
        TEST_STORE.with(|m| m.borrow_mut().insert(key, "commit:100".into()));
        for e in a.barter_escrow.values_mut() {
            e.next_query = 0;
        }
        a.barter_expire_escrow().await;
        assert!(a.barter_escrow.is_empty());
        assert_eq!(money(&mut a, seller), ms + 300);
    }

    /// B6 (second look): a local sale pays a purse with maximum platinum through the gold, not into the
    /// saturated platinum.
    #[tokio::test]
    async fn a_local_sale_pays_a_full_platinum_purse() {
        let (mut s, _rx, buyer, seller) = world();
        stocked(&mut s, buyer, seller, 2, 1000, &[]).await;
        give(&mut s, seller, 23, ORE, 2);
        s.load_items(vec![ORE]).await;
        s.cl(seller).unwrap().pp.platinum = i32::MAX;
        s.cl(seller).unwrap().pp.gold = 0;
        let before = money(&mut s, seller);
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 1, IN_BAZAAR, 1))
            .await;
        assert_eq!(held(&mut s, buyer, ORE), 1, "sold");
        assert_eq!(money(&mut s, seller), before + 1000, "paid in full");
    }

    /// B9 (second look): a refund for a bag slot whose bag is gone is not put into the void.
    #[tokio::test]
    async fn a_refund_for_a_slot_without_its_bag_goes_elsewhere() {
        let (mut s, _rx, seller, _b) = world();
        give(&mut s, seller, 23, ORE, 1);
        s.load_items(vec![ORE]).await;
        let mut removed = s.barter_take(seller, ORE, 1).await.unwrap();
        removed[0].0 = invbag::GENERAL_BAGS_BEGIN + 3; // the bag that held it is not there
        let unplaced = s.barter_restore(seller, removed).await;
        assert!(unplaced.is_empty());
        assert_eq!(held(&mut s, seller, ORE), 1, "in a free slot");
        assert!(
            s.cl(seller)
                .unwrap()
                .items
                .inv
                .get(invbag::GENERAL_BAGS_BEGIN + 3)
                .is_none()
        );
    }

    /// B3 (second look): a delivery that finds no room writes nothing, the cursor included.
    #[tokio::test]
    async fn a_delivery_without_room_leaves_the_cursor_alone() {
        let (mut s, _rx, seller, _b) = world();
        s.load_items(vec![ORE, GEM]).await;
        for slot in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
            give(&mut s, seller, slot, GEM, 1);
        }
        let before = s.cl(seller).unwrap().items.inv.cursor.len();
        assert!(!s.barter_give(seller, ORE, 1).await);
        assert_eq!(s.cl(seller).unwrap().items.inv.cursor.len(), before);
    }

    /// B5 (the coverage run): a search a moment after the line was listed, in the same second, is fresh;
    /// only an edit at or after the search is stale.
    #[tokio::test]
    async fn a_search_later_in_the_same_second_is_fresh() {
        let (mut a, mut arx, seller, mut b, mut brx, buyer) = two_zones();
        stocked(&mut b, buyer, 0, 5, 100, &[]).await;
        give(&mut a, seller, 23, ORE, 4);
        a.load_items(vec![ORE]).await;
        let t = now();
        {
            let c = a.cl(seller).unwrap();
            c.buyer.barter_time = t;
            c.buyer.barter_sub = 600;
        }
        {
            let c = b.cl(buyer).unwrap();
            c.buyer.transaction_date = t;
            c.buyer.transaction_sub = 100;
        }
        a.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, OUTSIDE_BAZAAR, 1))
            .await;
        deliver(&mut arx, &mut b).await;
        deliver(&mut brx, &mut a).await;
        assert_eq!(
            (held(&mut a, seller, ORE), held(&mut b, buyer, ORE)),
            (1, 3)
        );
    }

    /// `CreateStartingBuyLines` (trading.cpp:3256-3265) answers each line as the client sent it: a line sent with
    /// the toggle byte at 0 comes back with 0 (it was always 1 here).
    #[tokio::test]
    async fn a_new_buy_line_is_answered_with_the_flags_the_client_sent() {
        async fn answer(toggle: u8) -> Vec<u8> {
            let (mut s, _rx, buyer, _seller) = world();
            s.load_items(vec![SWORD, ORE, GEM, NOTRADE, JUNK]).await;
            s.cl(buyer).unwrap().buyer.active = true;
            let mut l = line(3, ORE, 5, 100, &[]);
            l.item_toggle = toggle;
            s.handle_barter(buyer, &lines_packet(act::ITEM_START, &[l]))
                .await;
            let c = s.cl(buyer).unwrap();
            c.outbox
                .iter()
                .find(|(op, _)| *op == OP_BuyerItems)
                .map(|(_, d)| d.to_vec())
                .expect("the line is answered")
        }
        let (off, on) = (answer(0).await, answer(1).await);
        assert_eq!(off.len(), on.len());
        let differ: Vec<usize> = (0..off.len()).filter(|&i| off[i] != on[i]).collect();
        assert_eq!(differ.len(), 1, "only the toggle byte differs");
        assert_eq!((off[differ[0]], on[differ[0]]), (0, 1));
    }

    /// `BuyerAddBuyertoBarterWindow_Struct` is 80 bytes (worldserver.cpp:3833).
    #[tokio::test]
    async fn the_barter_window_entry_of_a_buyer_in_another_zone_is_80_bytes() {
        let (mut s, _rx, buyer, _seller) = world();
        let mut d = vec![0u8; 248];
        d[0..4].copy_from_slice(&act::ADD_TO_WINDOW.to_le_bytes());
        s.world_buyer_messaging(&d).await;
        let c = s.cl(buyer).unwrap();
        let p = c
            .outbox
            .iter()
            .find(|(op, _)| *op == OP_Barter)
            .expect("the entry");
        assert_eq!(p.1.len(), 80);
    }

    /// A sale puts what the seller sold where `PutItemInInventoryWithStacking` does (inventory.cpp:4675): the first general
    /// slot in order, a bag with room counting as its slot, so a bag in slot 23 is filled before the empty slot 24.
    #[tokio::test]
    async fn a_sold_item_goes_into_the_first_bag_with_room_before_a_later_empty_slot() {
        let (mut s, _rx, buyer, _seller) = world();
        let mut bag = item(7006, "Pouch", 1, 1);
        bag.ItemClass = 1;
        bag.BagSlots = 10;
        bag.BagSize = 5;
        let mut src = DbItems::default();
        for it in [item(SWORD, "Sword", 1, 1), item(ORE, "Ore", 20, 1), bag] {
            src.insert(it);
        }
        s.items.source = Box::new(src);
        s.load_items(vec![SWORD, ORE, 7006]).await;
        give(&mut s, buyer, 23, 7006, 1);
        assert!(s.barter_give(buyer, ORE, 4).await);
        let c = s.cl(buyer).unwrap();
        assert!(
            c.items.inv.get(24).is_none(),
            "the empty slot after the bag stays empty"
        );
        assert_eq!(c.items.inv.get(4010).map(|i| i.item.ID), Some(ORE));
    }

    /// A sale in the buyer's zone moves the coin without a money update to either (trading.cpp:1995-1996).
    #[tokio::test]
    async fn a_local_sale_sends_no_money_update() {
        let (mut s, _rx, buyer, seller) = world();
        stocked(&mut s, buyer, seller, 5, 100, &[]).await;
        give(&mut s, seller, 23, ORE, 4);
        for id in [buyer, seller] {
            s.cl(id).unwrap().outbox.clear();
        }
        s.handle_barter(seller, &sell_packet(buyer, 1, 3, ORE, 3, IN_BAZAAR, 100))
            .await;
        assert_eq!(held(&mut s, seller, ORE), 1, "the sale went through");
        for id in [buyer, seller] {
            let c = s.cl(id).unwrap();
            assert!(
                !c.outbox.iter().any(|(op, _)| *op == OP_MoneyUpdate),
                "no money update"
            );
        }
    }
}
