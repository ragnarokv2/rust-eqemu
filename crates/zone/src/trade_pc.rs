//! Trades between two players (zone/trading.cpp `Trade::Start`, `Trade::AddEntity`,
//! `Trade::SendItemData`, `Client::FinishTrade` (the client half), `Client::CheckTradeLoreConflict`,
//! `Client::CheckTradeNonDroppable`; client_packet.cpp `Handle_OP_TradeRequest`,
//! `Handle_OP_TradeRequestAck`, `Handle_OP_TradeAcceptClick`, `Handle_OP_CancelTrade`;
//! client_process.cpp `OPMoveCoin`'s trade part and the disconnect cleanup).
//!
//! The flow: A sends OP_TradeRequest, B answers OP_TradeRequestAck (both sides get a `TradeState`
//! with each other), each side moves items from the cursor into trade slots 3000-3007 (the partner
//! is shown them with `ItemPacketTradeView`) and coin from the purse into the window (OP_MoveCoin,
//! the partner gets OP_TradeCoins). Anything added resets both accepts. When both have clicked
//! accept the trade completes: the lore / no-drop checks, then each side's trade slots go to the
//! other (bags first, stacks into partial stacks, the rest into free slots; what does not fit goes
//! back to the giver's cursor) and the coin changes sides; both get OP_FinishTrade. A cancel, a
//! disconnect, a zone change or a death returns everything to both sides.
//!
//! Fixed vs C++ (money and item integrity):
//! - the server is single threaded, so a completion is one step: both sides' coin and items move
//!   before anything else runs. The completion refuses (and gives everything back) when it would
//!   overflow a purse (the C++ `AddMoneyToPP` drops the coin), or when the trade slots no longer
//!   hold what the partner was shown (an item moved, deleted or changed after the last add).
//! - a cancel returns BOTH sides at once (the C++ returns only the canceller's side and waits for
//!   the partner's client to send its own cancel; a hacked client never would).
//! - `Trade::AddEntity` of a partial stack onto a trade slot stack that overflows the stack size
//!   deletes the wrong amount from the cursor when the moved count is less than the cursor stack;
//!   the cursor keeps what did not fit.
//! - an OP_TradeRequestAck only opens a trade when that player asked, neither is already in a trade
//!   (a second `Start` zeroes the coin of the first), and the moves out of the trade slots and
//!   bags while trading with a player are refused.
//!
//! Kept C++ behavior: no distance check between the two players (the client enforces it), the
//! trade coin lives only in memory (a zone crash while a window is open loses it, as in the C++),
//! an evolving item's row goes to the receiver (`inst->TransferOwnership`: `evolve_transfer_ownership`).
//!
//! The player event of a finished trade is `pe_trade`; the hook `ZoneHooks::player_trade` is called beside it.
//! Not ported: bot trades.

use std::collections::HashMap;

use eq_rof2::ops::{
    OP_CancelTrade, OP_FinishTrade, OP_TradeAcceptClick, OP_TradeBusy, OP_TradeCoins,
    OP_TradeRequest, OP_TradeRequestAck,
};

use crate::Server;
use crate::inventory::{chat_color, item_link, packet_type};
use crate::inventory_profile::{INVALID_INDEX, InventoryProfile, invbag, invslot};
use crate::item_data::ItemDataExt;
use crate::item_instance::ItemInstance;
use crate::log;
use crate::loot::Coin;
use crate::trade::{TradePhase, TradeState};

/// string ids: TRADE_CANCEL_LORE, TRADE_HAS_BEEN_CANCELLED
const TRADE_CANCEL_LORE: u32 = 104;
const TRADE_HAS_BEEN_CANCELLED: u32 = 1449;
/// TradeCoin_Struct's unknown5
const TRADE_COIN_UNKNOWN5: u16 = 0x4fd2;

/// One item the trade log hook is told about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TradeLogItem {
    pub slot: i16,
    pub item_id: u32,
    pub charges: i16,
    pub in_bag: bool,
}

/// What one player gave in a completed trade.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TradeLogSide {
    pub client: u16,
    pub character_id: u32,
    /// copper, silver, gold, platinum
    pub coin: [u32; 4],
    pub items: Vec<TradeLogItem>,
}

/// `Client::PlayerTradeEventLog`'s two sides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerTradeLog {
    pub a: TradeLogSide,
    pub b: TradeLogSide,
}

fn coin_of(c: [u32; 4]) -> Coin {
    Coin {
        copper: c[0],
        silver: c[1],
        gold: c[2],
        platinum: c[3],
    }
}

fn put_u32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

impl Server {
    /// The other player of `id`'s trade, when it is a client that trades back with `id`.
    pub(crate) fn pc_partner(&self, id: u16) -> Option<u16> {
        let w = self.entity.clients.get(&id)?.trade.with?;
        let o = self.entity.clients.get(&w)?;
        (o.trade.with == Some(id) && o.become_npc.is_none()).then_some(w)
    }

    /// The trade slot contents (bags with what is in them): what the partner has been shown.
    pub(crate) fn trade_offer(&self, id: u16) -> Vec<(i16, u32, i16)> {
        let mut v = vec![];
        let Some(c) = self.entity.clients.get(&id) else {
            return v;
        };
        for slot in invslot::TRADE_BEGIN..=invslot::TRADE_END {
            let Some(i) = c.items.inv.get(slot) else {
                continue;
            };
            v.push((slot, i.id(), i.charges));
            for (idx, b) in &i.contents {
                v.push((
                    InventoryProfile::calc_slot_id2(slot, *idx),
                    b.id(),
                    b.charges,
                ));
            }
        }
        v.sort_unstable();
        v
    }

    fn trade_both_phase(&mut self, id: u16, phase: TradePhase) {
        let w = self.cl(id).and_then(|c| c.trade.with);
        for i in [Some(id), w].into_iter().flatten() {
            if let Some(c) = self.cl(i) {
                c.trade.phase = phase;
            }
        }
    }

    /// Handle_OP_TradeRequest to a player: the request goes on to them. The trade starts with their
    /// OP_TradeRequestAck.
    pub(crate) async fn trade_request_client(&mut self, id: u16, to: u16, d: &[u8]) {
        // a trade whose partner is gone or no longer trades back must not make either side busy
        self.trade_drop_stale(id).await;
        self.trade_drop_stale(to).await;
        let ok = to != id
            && self
                .entity
                .clients
                .get(&to)
                .is_some_and(|t| !t.combat.dead && !t.zoning)
            && self
                .entity
                .clients
                .get(&id)
                .is_some_and(|c| !c.combat.dead && c.trade.with.is_none());
        if !ok {
            return;
        }
        self.common_break_invisible(id);
        if let Some(c) = self.cl(id) {
            c.trade.requested = Some(to);
        }
        // the sender of the request is who sent it, not what the packet says
        let mut b = d.to_vec();
        b[4..8].copy_from_slice(&put_u32(u32::from(id)));
        if let Some(t) = self.cl(to) {
            t.queue(OP_TradeRequest, b);
        }
    }

    /// A trade of `id` that nothing continues: the partner left the zone or trades with someone else
    /// (what a cancel or a departure did not clear). It ends now, with the coin and items back.
    async fn trade_drop_stale(&mut self, id: u16) {
        let Some(w) = self.entity.clients.get(&id).and_then(|c| c.trade.with) else {
            return;
        };
        let stale = match self.entity.clients.get(&w) {
            Some(p) => p.trade.with != Some(id),
            None => !self.entity.npcs.contains_key(&w),
        };
        if stale {
            log!(
                Trading,
                "[{}] had a trade with [{w}] that nothing continues: ended",
                self.name_of(id)
            );
            self.trade_cancel_for(id, false).await;
        }
    }

    /// Handle_OP_TradeRequestAck: TradeRequest_Struct {to_mob_id, from_mob_id}; the player who asked
    /// is told, and the trade (`Trade::Start` on both sides) begins.
    pub(crate) fn trade_request_ack(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            return;
        }
        let Some(to) = u16::try_from(u32::from_le_bytes([d[0], d[1], d[2], d[3]])).ok() else {
            return;
        };
        let asked = self
            .entity
            .clients
            .get(&to)
            .is_some_and(|r| r.trade.requested == Some(id));
        if !asked || to == id {
            return;
        }
        let busy = [id, to].iter().any(|i| {
            self.entity
                .clients
                .get(i)
                .is_none_or(|c| c.trade.with.is_some())
        });
        if busy {
            let mut b = put_u32(u32::from(to)).to_vec();
            b.extend(put_u32(u32::from(id)));
            b.extend([1, 0xEF, 0xFF, 0xFF]);
            if let Some(t) = self.cl(to) {
                t.trade.requested = None;
                t.queue(OP_TradeBusy, b);
            }
            return;
        }
        for (a, b) in [(id, to), (to, id)] {
            if let Some(c) = self.cl(a) {
                c.trade_cancel_echo = None;
                c.trade = TradeState {
                    with: Some(b),
                    phase: TradePhase::Trading,
                    ..Default::default()
                };
            }
        }
        let mut b = put_u32(u32::from(to)).to_vec();
        b.extend(put_u32(u32::from(id)));
        if let Some(t) = self.cl(to) {
            t.queue(OP_TradeRequestAck, b);
        }
    }

    /// The end of OPMoveCoin for a move into the trade window: the partner is told.
    pub(crate) fn trade_coin_added(&mut self, id: u16, coin_type: usize, amount: u32) {
        let Some(c) = self.cl(id) else { return };
        let Some(w) = c.trade.with else { return };
        let (name, total) = (String::from_utf8_lossy(&c.name).into_owned(), c.trade.coin);
        if !self.entity.clients.contains_key(&w) {
            return;
        }
        // "If one party accepted the trade then some coin was added, their state needs to be reset"
        self.trade_both_phase(id, TradePhase::Trading);
        let Some(r) = self.cl(w) else { return };
        r.message(
            chat_color::YELLOW,
            &format!("{name} adds some coins to the trade."),
        );
        r.message(
            chat_color::YELLOW,
            &format!(
                "The total trade is: {} PP, {} GP, {} SP, {} CP",
                total[3], total[2], total[1], total[0]
            ),
        );
        let mut b = put_u32(u32::from(w)).to_vec();
        b.push(coin_type as u8);
        b.extend(TRADE_COIN_UNKNOWN5.to_le_bytes());
        b.push(0);
        b.extend(put_u32(amount));
        r.queue(OP_TradeCoins, b);
    }

    /// `Trade::AddEntity`: the cursor item (or `stack` of it onto the stack already in the slot) goes
    /// into trade slot `slot`, and the partner is shown it. Called from SwapItem step 4.
    pub(crate) async fn trade_add_entity(&mut self, id: u16, slot: i16, stack: u32) {
        // "If one party accepted the trade then an item was added, their state needs to be reset"
        self.trade_both_phase(id, TradePhase::Trading);
        let Some(c) = self.cl(id) else { return };
        let Some(inst) = c.items.inv.get(invslot::slotCursor).cloned() else {
            c.message(
                chat_color::RED,
                "Error: Could not find item on your cursor!",
            );
            return;
        };
        let inst2 = c.items.inv.get(slot).cloned();
        let shown = if stack > 0 {
            let Some(inst2) = inst2.filter(|i2| {
                inst.is_stackable() && i2.id() == inst.id() && stack <= inst.charges.max(0) as u32
            }) else {
                c.kick("Error stacking item in trade");
                return;
            };
            let room = (inst2.item.StackSize as i32 - inst2.charges as i32).max(0);
            let moved = (stack as i32).min(room);
            let left = inst.charges as i32 - moved;
            if let Some(t) = c.items.inv.get_mut(slot) {
                t.charges = (inst2.charges as i32 + moved) as i16;
            }
            log!(
                Trading,
                "[{}] added partial item [{}] stack (qty: [{stack}]) to trade slot [{slot}]",
                String::from_utf8_lossy(&c.name),
                inst.item.name()
            );
            if left > 0 {
                if let Some(cur) = c.items.inv.get_mut(invslot::slotCursor) {
                    cur.charges = left as i16;
                }
                self.inv_save(id, crate::inventory::Save::Cursor).await;
            } else {
                self.delete_item_in_inventory(id, invslot::slotCursor, 0, false, true)
                    .await;
            }
            self.inv_save(id, crate::inventory::Save::Slot(slot)).await;
            self.cl(id).and_then(|c| c.items.inv.get(slot).cloned())
        } else {
            if inst2.as_ref().is_some_and(|i| i.id() != 0) {
                c.kick("Attempting to add null item to trade");
                return;
            }
            log!(
                Trading,
                "[{}] added item [{}] to trade slot [{slot}]",
                String::from_utf8_lossy(&c.name),
                inst.item.name()
            );
            self.put_item_in_inventory(id, slot, inst.clone(), false)
                .await;
            self.delete_item_in_inventory(id, invslot::slotCursor, 0, false, true)
                .await;
            Some(inst)
        };
        if let Some(i) = shown {
            self.trade_send_item_data(id, &i, slot);
        }
        // only what is in the slot of this add has now been shown: a slot that changed some other way stays
        // as the partner last saw it, and the completion refuses the trade
        let of_slot =
            |e: &(i16, u32, i16)| e.0 == slot || InventoryProfile::calc_slot_id(e.0) == slot;
        let offer = self.trade_offer(id);
        if let Some(c) = self.cl(id) {
            c.trade.seen.retain(|e| !of_slot(e));
            c.trade.seen.extend(offer.into_iter().filter(of_slot));
            c.trade.seen.sort_unstable();
        }
    }

    /// `Trade::SendItemData`: the partner (a player) is shown the item, and what is in it if it is a bag.
    fn trade_send_item_data(&mut self, id: u16, inst: &ItemInstance, dest: i16) {
        let Some(w) = self.cl(id).and_then(|c| c.trade.with) else {
            return;
        };
        if !self.entity.clients.contains_key(&w) {
            return;
        }
        self.send_item_packet(
            w,
            dest - invslot::TRADE_BEGIN,
            inst,
            packet_type::TRADE_VIEW,
        );
        // trading.cpp:176-184 then looks for the bag's contents in the trade bag slots with `GetInv().GetItem(bagslot_id)`,
        // where nothing is yet (the bag's contents are moved after this call): no extra item packet follows. The bag's
        // own packet carries what is in it.
    }

    /// `Handle_OP_TradeAcceptClick` between two players.
    pub(crate) async fn trade_accept_clients(&mut self, id: u16, other: u16, d: &[u8]) {
        if let Some(c) = self.cl(id) {
            c.trade.phase = TradePhase::Accepted;
        }
        if let Some(o) = self.cl(other) {
            o.queue(OP_TradeAcceptClick, d.to_vec());
        }
        if self.cl(other).map(|o| o.trade.phase) != Some(TradePhase::Accepted) {
            return;
        }
        self.trade_both_phase(id, TradePhase::Completing);
        let lore =
            self.check_trade_lore_conflict(id, other) | self.check_trade_lore_conflict(other, id);
        let hack_a = !lore && self.check_trade_non_droppable(id);
        let hack_b = !lore && !hack_a && self.check_trade_non_droppable(other);
        let changed = self.trade_offer(id)
            != self
                .cl(id)
                .map(|c| c.trade.seen.clone())
                .unwrap_or_default()
            || self.trade_offer(other)
                != self
                    .cl(other)
                    .map(|c| c.trade.seen.clone())
                    .unwrap_or_default();
        // a side whose inventory was never read cannot save what it gets: the trade is not made
        let unloaded = [id, other]
            .iter()
            .any(|i| self.entity.clients.get(i).is_none_or(|c| !c.items.loaded));
        // the items change hands only on top of both sides' own saves: a move into the window that
        // never reached the tables would leave the item there, and the copy at the receiver
        // shortcut: a refused save that another flush has reported in the meantime is not seen here;
        // a mark per side from the start of the trade if it happens
        let mut unsaved = false;
        for i in [id, other] {
            let Some(cid) = self.entity.clients.get(&i).map(|c| c.character_id) else {
                continue;
            };
            unsaved |=
                self.writer.flush_at(cid, "trade").await.is_err() || self.writer.dropped_late(cid);
        }
        let overflow = self.trade_coin_overflows(id, other) || unloaded || unsaved;
        let no_room =
            self.trade_bags_have_no_room(id, other) || self.trade_bags_have_no_room(other, id);
        if lore || hack_a || hack_b || changed || overflow || no_room {
            let string = if lore {
                TRADE_CANCEL_LORE
            } else {
                TRADE_HAS_BEEN_CANCELLED
            };
            for i in [id, other] {
                if let Some(c) = self.cl(i) {
                    c.message_string(chat_color::RED, string);
                    if no_room {
                        c.message(
                            chat_color::RED,
                            "The receiver needs a free inventory slot for each bag with items in it.",
                        );
                    }
                }
            }
            self.trade_return_both(id, other).await;
            let culprit = if hack_a {
                Some(id)
            } else if hack_b {
                Some(other)
            } else {
                None
            };
            if let Some(c) = culprit.and_then(|i| self.cl(i)) {
                c.message(
                    chat_color::YELLOW,
                    "Hacking activity detected in trade transaction.",
                );
            }
            if changed {
                log!(
                    Error,
                    "Trade between [{}] and [{}] cancelled: the trade slots changed after they were shown",
                    self.name_of(id),
                    self.name_of(other)
                );
            }
        } else {
            self.pe_trade(other, id);
            let log = self.player_trade_log(other, id);
            self.hooks.player_trade(self, &log);
            let (mine, theirs) = (self.trade_coin(id), self.trade_coin(other));
            // FinishTrade(other); other->FinishTrade(this)
            self.finish_trade(id, other, theirs).await;
            self.finish_trade(other, id, mine).await;
            self.trade_reset_both(id, other);
        }
        // All done
        for i in [other, id] {
            if let Some(c) = self.cl(i) {
                c.queue(OP_FinishTrade, vec![]);
            }
        }
    }

    fn trade_coin(&self, id: u16) -> [u32; 4] {
        self.entity
            .clients
            .get(&id)
            .map_or([0; 4], |c| c.trade.coin)
    }

    fn trade_reset_both(&mut self, a: u16, b: u16) {
        for i in [a, b] {
            if let Some(c) = self.cl(i) {
                c.trade = TradeState::default();
            }
        }
    }

    /// A bag with something in it goes to a general slot of the receiver: on the cursor, a load would take it
    /// apart (its contents come back as items of the queue, `cursor_rows`).
    fn trade_bags_have_no_room(&self, giver: u16, with: u16) -> bool {
        let (Some(g), Some(w)) = (
            self.entity.clients.get(&giver),
            self.entity.clients.get(&with),
        ) else {
            return false;
        };
        let bags = (invslot::TRADE_BEGIN..=invslot::TRADE_END)
            .filter_map(|s| g.items.inv.get(s))
            .filter(|i| i.is_class_bag() && !i.contents.is_empty())
            .count();
        let free = (invslot::GENERAL_BEGIN..=invslot::GENERAL_END)
            .filter(|&s| w.items.inv.get(s).is_none() && w.items.inv.slot_enabled(s))
            .count();
        bags > free
    }

    /// Whether either purse could not take the coin it is about to receive (`AddMoneyToPP` would
    /// drop it).
    fn trade_coin_overflows(&self, a: u16, b: u16) -> bool {
        let sum = |x: u16, y: u16| {
            let (Some(cx), Some(cy)) = (self.entity.clients.get(&x), self.entity.clients.get(&y))
            else {
                return false;
            };
            let have = [cx.pp.copper, cx.pp.silver, cx.pp.gold, cx.pp.platinum];
            (0..4).any(|n| i64::from(have[n]) + i64::from(cy.trade.coin[n]) > i64::from(i32::MAX))
        };
        sum(a, b) || sum(b, a)
    }

    /// The trade of `a` and `b` ends with each side getting its own back: `FinishTrade(this)` on both.
    async fn trade_return_both(&mut self, a: u16, b: u16) {
        let (ca, cb) = (self.trade_coin(a), self.trade_coin(b));
        self.finish_trade(a, a, ca).await;
        self.finish_trade(b, b, cb).await;
        self.trade_reset_both(a, b);
    }

    /// `Client::CheckTradeLoreConflict(other)`: `giver` puts a lore item in the window that `other`
    /// already carries.
    fn check_trade_lore_conflict(&mut self, giver: u16, other: u16) -> bool {
        let Some(c) = self.entity.clients.get(&giver) else {
            return true;
        };
        let Some(o) = self.entity.clients.get(&other) else {
            return true;
        };
        let mut ids = vec![];
        let mut check = |inst: &ItemInstance| {
            if crate::inventory::check_lore_conflict(&o.items.inv, &inst.item) {
                ids.push(inst.item.ID);
            }
        };
        for slot in invslot::TRADE_BEGIN..=invslot::TRADE_END {
            if let Some(i) = c.items.inv.get(slot) {
                check(i);
            }
        }
        for slot in invbag::TRADE_BAGS_BEGIN..=invbag::TRADE_BAGS_END {
            if let Some(i) = c.items.inv.get(slot) {
                check(i);
            }
        }
        let other_name = String::from_utf8_lossy(&o.name).into_owned();
        let found = !ids.is_empty();
        if found && self.rules.b("Character:PlayerTradingLoreFeedback") {
            for item_id in ids {
                let link = item_link(self.get_item(item_id).as_deref());
                if let Some(c) = self.cl(giver) {
                    c.message(
                        chat_color::RED,
                        &format!("{other_name} already has a lore {link} in their inventory."),
                    );
                }
            }
        }
        found
    }

    /// `Client::CheckTradeNonDroppable`
    fn check_trade_non_droppable(&self, id: u16) -> bool {
        let fv = self.rules.i("World:FVNoDropFlag");
        self.entity.clients.get(&id).is_some_and(|c| {
            (invslot::TRADE_BEGIN..=invslot::TRADE_END)
                .filter_map(|s| c.items.inv.get(s))
                .any(|i| !i.is_droppable(true, fv))
        })
    }

    fn player_trade_log(&self, a: u16, b: u16) -> PlayerTradeLog {
        let side = |id: u16| {
            let c = self.entity.clients.get(&id);
            let mut items = vec![];
            if let Some(c) = c {
                for slot in invslot::TRADE_BEGIN..=invslot::TRADE_END {
                    let Some(i) = c.items.inv.get(slot) else {
                        continue;
                    };
                    items.push(TradeLogItem {
                        slot,
                        item_id: i.id(),
                        charges: i.charges,
                        in_bag: false,
                    });
                    for (idx, bi) in &i.contents {
                        items.push(TradeLogItem {
                            slot: i16::from(*idx),
                            item_id: bi.id(),
                            charges: bi.charges,
                            in_bag: true,
                        });
                    }
                }
            }
            TradeLogSide {
                client: id,
                character_id: c.map_or(0, |c| c.character_id),
                coin: c.map_or([0; 4], |c| c.trade.coin),
                items,
            }
        };
        PlayerTradeLog {
            a: side(a),
            b: side(b),
        }
    }

    /// `FinishTrade(tradingWith)` for a player: `giver` receives `coin_in` (what `with` put in the
    /// window) and its trade slots go to `with`. `with == giver` is the cancel: everything goes back.
    /// The caller resets the trade.
    pub(crate) async fn finish_trade(&mut self, giver: u16, with: u16, coin_in: [u32; 4]) {
        log!(
            Trading,
            "Finishing trade with client [{}]",
            self.name_of(with)
        );
        let taker = self.entity.clients.get(&with).map(|c| c.character_id);
        // a slot is not cleared once a save of its item on the receiver is lost: marked per slot, at
        // the first copy, so another refused save (the coin, another item) does not leave it here
        // shortcut: whatever the receiver queues between that copy and the clear counts too; a mark per
        // job if an unrelated refusal in there ever leaves a slot with the giver
        let mut marks: HashMap<i16, crate::writer::Mark> = HashMap::new();
        // the coin leaves the window of `with` as it reaches `giver`: `saved_pp` counts it once
        if let Some(c) = self.cl(with) {
            c.trade.coin = [0; 4];
        }
        self.add_money_to_pp(giver, coin_of(coin_in)).await;
        let same = giver == with;
        if !same && coin_in != [0; 4] {
            Box::pin(self.save_coin_moved(with)).await;
        }
        let allow = same || self.can_trade_fv_no_drop_item(giver);
        let range = invslot::TRADE_BEGIN..=invslot::TRADE_END;
        // step 1: bags, those with something in them first: they need the general slots
        for filled in [true, false] {
            for slot in range.clone() {
                let Some(inst) = self.cl(giver).and_then(|c| c.items.inv.get(slot).cloned()) else {
                    continue;
                };
                if inst.is_class_bag() && inst.contents.is_empty() != filled {
                    let mark = taker.map(|c| {
                        marks
                            .entry(slot)
                            .or_insert_with(|| self.writer.mark(c))
                            .clone()
                    });
                    self.trade_give(giver, with, slot, inst, allow, mark).await;
                }
            }
        }
        // step 2a: stackables into the partial stacks of the receiver
        // set once a slot gave part of its units: only memory says so until the merge below is written
        let mut split: Option<crate::writer::Mark> = None;
        for slot in range.clone() {
            for _ in 0..64 {
                let Some(inst) = self.cl(giver).and_then(|c| c.items.inv.get(slot).cloned()) else {
                    break;
                };
                if !inst.is_stackable() {
                    break;
                }
                let part_slot = self.cl(with).map_or(INVALID_INDEX, |c| {
                    c.items
                        .inv
                        .find_free_slot_for_trade_item(&inst, invslot::GENERAL_BEGIN, 0)
                });
                if part_slot == invslot::slotCursor || part_slot == INVALID_INDEX {
                    break;
                }
                let Some(mut part) = self
                    .cl(with)
                    .and_then(|c| c.items.inv.get(part_slot).cloned())
                else {
                    break;
                };
                if part.id() != inst.id() {
                    log!(
                        Trading,
                        "[CLIENT] Client::ResetTrade() - an incompatible location reference was returned by Inventory::FindFreeSlotForTradeItem()"
                    );
                    break;
                }
                let (old, size) = (inst.charges as i32, part.item.StackSize as i32);
                let total = part.charges as i32 + old;
                let (new_part, left) = if total > size {
                    (size, total - size)
                } else {
                    (total, 0)
                };
                part.charges = new_part as i16;
                if let Some(g) = self.cl(giver).and_then(|c| c.items.inv.get_mut(slot)) {
                    g.charges = left as i16;
                }
                let mark = taker.map(|c| {
                    marks
                        .entry(slot)
                        .or_insert_with(|| self.writer.mark(c))
                        .clone()
                });
                if !self
                    .put_item_in_inventory(with, part_slot, part, true)
                    .await
                {
                    if let Some(g) = self.cl(giver).and_then(|c| c.items.inv.get_mut(slot)) {
                        g.charges = old as i16;
                    }
                    break;
                }
                if left == 0 {
                    self.items.behind = mark;
                    self.delete_item_in_inventory(giver, slot, 0, false, true)
                        .await;
                    self.items.behind = None;
                    break;
                }
                split = split.or(mark);
            }
        }
        // step 2b: merge partial stacks inside the window, so step 3 does not overwrite one
        // one transaction for the giver: the slot that empties goes only with the one that took its units
        // (step 3 leaves the giver's rows as they are when the receiver's write is lost), and not at
        // all when what step 2a gave the receiver is lost
        let cid = self
            .entity
            .clients
            .get(&giver)
            .map_or(0, |c| c.character_id);
        self.hold_pay(cid);
        for slot in range.clone().rev() {
            let Some(c) = self.cl(giver) else { break };
            let Some(inst) = c.items.inv.get(slot).cloned() else {
                continue;
            };
            if !inst.is_stackable() {
                continue;
            }
            let mut left = inst.charges as i32;
            let mut filled = vec![];
            for bias in invslot::TRADE_BEGIN..slot {
                let Some(b) = c.items.inv.get_mut(bias) else {
                    continue;
                };
                let size = b.item.StackSize as i32;
                if b.id() != inst.id() || b.charges as i32 >= size {
                    continue;
                }
                let total = b.charges as i32 + left;
                let (nb, nl) = if total > size {
                    (size, total - size)
                } else {
                    (total, 0)
                };
                b.charges = nb as i16;
                filled.push(bias);
                left = nl;
                if left == 0 {
                    break;
                }
            }
            if filled.is_empty() {
                continue;
            }
            if let Some(g) = c.items.inv.get_mut(slot) {
                g.charges = left as i16;
            }
            // units of one slot are in the other now: neither is cleared unless all of them arrived
            if let Some(mark) = &split {
                for s in filled.iter().chain([&slot]) {
                    marks.insert(*s, mark.clone());
                }
            }
            for bias in filled {
                self.inv_save(giver, crate::inventory::Save::Slot(bias))
                    .await;
            }
            if left == 0 {
                self.delete_item_in_inventory(giver, slot, 0, false, true)
                    .await;
            } else {
                self.inv_save(giver, crate::inventory::Save::Slot(slot))
                    .await;
            }
        }
        self.items.behind = split;
        self.commit_pay(cid).await;
        self.items.behind = None;
        // step 3: everything else
        for slot in range {
            let Some(inst) = self.cl(giver).and_then(|c| c.items.inv.get(slot).cloned()) else {
                continue;
            };
            let mark = taker.map(|c| {
                marks
                    .entry(slot)
                    .or_insert_with(|| self.writer.mark(c))
                    .clone()
            });
            self.trade_give(giver, with, slot, inst, allow, mark).await;
        }
    }

    /// One item of step 1 / step 3 of `FinishTrade`: into the receiver's free slot, or back onto the
    /// giver's cursor when it cannot go (no drop, no room); then out of the trade slot. The
    /// receiver's copy is saved (and waited for: the characters' saves are on separate queues) before the
    /// giver's slot is cleared, so a crash in between duplicates the item at worst (the trade slot comes back
    /// into the inventory at the next login).
    async fn trade_give(
        &mut self,
        giver: u16,
        with: u16,
        slot: i16,
        inst: ItemInstance,
        allow_no_drop: bool,
        mark: Option<crate::writer::Mark>,
    ) {
        let kind = if inst.is_class_bag() {
            "container"
        } else {
            "item"
        };
        log!(
            Trading,
            "Giving {kind} [{}] ([{}]) in slot [{slot}] to [{}]",
            inst.item.name(),
            inst.id(),
            self.name_of(with)
        );
        if !(inst.item.NoDrop != 0 || allow_no_drop) {
            log!(
                Trading,
                "{} [{}] ([{}]) is NoDrop, returning to giver",
                if inst.is_class_bag() {
                    "Container"
                } else {
                    "Item"
                },
                inst.item.name(),
                inst.id()
            );
        }
        let free = if inst.item.NoDrop != 0 || allow_no_drop {
            self.cl(with).map_or(INVALID_INDEX, |c| {
                c.items
                    .inv
                    .find_free_slot_for_trade_item(&inst, invslot::GENERAL_BEGIN, 0)
            })
        } else {
            INVALID_INDEX
        };
        let placed = free != INVALID_INDEX
            && self
                .put_item_in_inventory(with, free, inst.clone(), true)
                .await;
        if placed {
            self.evolve_transfer_ownership(&inst, with).await;
            log!(
                Trading,
                "{} [{}] ([{}]) successfully transferred, deleting from trade slot",
                if inst.is_class_bag() {
                    "Container"
                } else {
                    "Item"
                },
                inst.item.name(),
                inst.id()
            );
        } else {
            if free == INVALID_INDEX {
                log!(
                    Trading,
                    "[{}]'s inventory is full, returning {kind} [{}] ([{}]) to giver",
                    self.name_of(with),
                    inst.item.name(),
                    inst.id()
                );
            }
            // the save failed after the item was put in memory: undo, so it is not in two places
            if free != INVALID_INDEX
                && free != invslot::slotCursor
                && let Some(c) = self.cl(with)
            {
                c.items.inv.pop_item(free);
            }
            log!(Trading, "Item [{}] returned to the giver", inst.item.name());
            self.push_item_on_cursor(giver, inst, true).await;
        }
        // the two characters' saves run on separate queues: the receiver's copy reaches the database
        // before the giver's slot is cleared, as upstream's synchronous writes (a crash duplicates at
        // worst), and the slot is not cleared at all when the copy was lost
        if placed {
            self.items.behind = mark;
        }
        self.delete_item_in_inventory(giver, slot, 0, false, true)
            .await;
        self.items.behind = None;
    }

    /// `Handle_OP_CancelTrade` (and the cleanup of a disconnect, zone change or death) for a player
    /// trade: both sides get their coin and items back and the partner is told.
    pub(crate) async fn trade_cancel_clients(&mut self, id: u16, partner: u16, tell: bool) {
        let both = self
            .entity
            .clients
            .get(&partner)
            .is_some_and(|p| p.trade.with == Some(id));
        if both {
            self.trade_return_both(id, partner).await;
            // `Client::OnDisconnect` (client_process.cpp:715-726) returns both sides with FinishTrade and Reset and
            // sends the partner no OP_CancelTrade: only the client's own cancel (Handle_OP_CancelTrade) does
            if !tell {
                return;
            }
            // the cancel goes on to the partner as it came, with the partner's own id as `fromid`
            let action = self.trade_cancel_action;
            let mut b = put_u32(u32::from(partner)).to_vec();
            b.extend(put_u32(action));
            if let Some(p) = self.cl(partner) {
                p.queue(OP_CancelTrade, b);
                // its client answers with a cancel of its own, which the canceller is owed
                p.trade_cancel_echo = Some((id, action));
            }
        } else {
            // the partner no longer trades with us: only our side is left
            let c = self.trade_coin(id);
            self.finish_trade(id, id, c).await;
            if let Some(c) = self.cl(id) {
                c.trade = TradeState::default();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::client::{Client, ClientState, ConnState};
    use crate::inventory_profile::invslot;

    /// FinishTrade between two players: the item reaches the receiver, and the receiver's saves are waited
    /// for before the giver's trade slot is cleared (the two characters' saves are on separate queues).
    /// Before, the giver's clear could reach the database first, and a crash lost the item.
    #[tokio::test(flavor = "current_thread")]
    async fn a_traded_item_is_saved_on_the_receiver_before_it_leaves_the_giver() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut ids = vec![];
        for (n, name) in [(31u32, "Giver"), (32, "Taker")] {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.character_id = n;
            c.name = name.as_bytes().to_vec();
            c.items.loaded = true;
            ids.push(s.entity.add_client(c));
        }
        let (giver, taker) = (ids[0], ids[1]);
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1234;
        d.NoDrop = 1;
        let inst = crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(d),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        s.cl(giver)
            .unwrap()
            .items
            .inv
            .put_item(invslot::TRADE_BEGIN, inst);
        let f0 = s.writer.flushes(32);
        s.finish_trade(giver, taker, [0; 4]).await;
        assert!(
            s.cl(giver)
                .unwrap()
                .items
                .inv
                .get(invslot::TRADE_BEGIN)
                .is_none()
        );
        assert!(
            (invslot::GENERAL_BEGIN..=invslot::GENERAL_END).any(|g| s
                .cl(taker)
                .unwrap()
                .items
                .inv
                .get(g)
                .is_some_and(|i| i.id() == 1234)),
            "the taker has it"
        );
        assert_eq!(
            s.writer.flushes(32) - f0,
            1,
            "the taker's save was waited for"
        );
    }
}
