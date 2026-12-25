//! Tests of trade_pc.rs: two or four fake players in one zone, most of them with no database.

use std::collections::BTreeMap;
use std::sync::Arc;

use eq_rof2::ops::{
    OP_CancelTrade, OP_FinishTrade, OP_FinishWindow, OP_FinishWindow2, OP_ItemPacket, OP_TradeBusy,
    OP_TradeCoins,
};

use crate::Server;
use crate::client::{Client, ClientState, ConnState};
use crate::inventory::{MoveItem, Save};
use crate::inventory_profile::invslot;
use crate::item_data::ItemData;
use crate::item_instance::{ItemInstance, Serials};
use crate::itest;
use crate::trade::TradeState;

const SWORD: u32 = 1001;
const GEM: u32 = 1002; // stackable, 20 per stack
const BAG: u32 = 1003;
const NODROP: u32 = 1004;
const LORE: u32 = 1005;
const ORE: u32 = 1006; // stackable, 20 per stack

fn data(id: u32) -> Arc<ItemData> {
    let mut d: ItemData = eq_rof2::pod::zeroed();
    d.ID = id;
    d.NoDrop = 255;
    d.Size = 1;
    match id {
        GEM | ORE => {
            d.Stackable = 1;
            d.StackSize = 20;
        }
        BAG => {
            d.ItemClass = 1;
            d.BagSlots = 8;
            d.BagSize = 4;
            d.Size = 4;
        }
        NODROP => d.NoDrop = 0,
        LORE => {
            d.LoreFlag = 1;
            d.LoreGroup = -1;
        }
        _ => {}
    }
    Arc::new(d)
}

fn inst(id: u32, charges: i16) -> ItemInstance {
    ItemInstance::new(data(id), charges, &mut Serials::default())
}

fn world(n: usize) -> (Server, Vec<u16>) {
    world_on(itest::dead_db(), n)
}

fn world_on(db: crate::db::Db, n: usize) -> (Server, Vec<u16>) {
    let (mut s, _) = itest::server(0, db, vec![]);
    let mut ids = vec![];
    for i in 0..n {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = format!("Trader{i}").into_bytes();
        c.character_id = 100 + i as u32;
        c.level = 5;
        c.items.loaded = true;
        ids.push(s.entity.add_client(c));
    }
    (s, ids)
}

fn pair(a: u16, b: u16) -> Vec<u8> {
    let mut v = u32::from(a).to_le_bytes().to_vec();
    v.extend(u32::from(b).to_le_bytes());
    v
}

/// OP_TradeRequest from `a` to `b` and `b`'s OP_TradeRequestAck.
async fn begin(s: &mut Server, a: u16, b: u16) {
    s.handle_trade_request(a, &pair(b, a)).await;
    s.handle_trade_request_ack(b, &pair(a, b));
}

fn put(s: &mut Server, id: u16, slot: i16, i: ItemInstance) {
    s.cl(id).unwrap().items.inv.put_item(slot, i);
}

fn mv(from: i32, to: i32, n: u32) -> MoveItem {
    MoveItem {
        from_slot: from as u32,
        to_slot: to as u32,
        number_in_stack: n,
    }
}

/// The client drags `from` onto the cursor, then into `to`.
async fn offer(s: &mut Server, id: u16, from: i16, to: i16) -> bool {
    let cursor = i32::from(invslot::slotCursor);
    if i32::from(from) != cursor && !s.swap_item(id, &mut mv(from.into(), cursor, 0)).await {
        return false;
    }
    s.swap_item(id, &mut mv(cursor, to.into(), 0)).await
}

/// OP_MoveCoin from the purse to the trade window.
async fn coin(s: &mut Server, id: u16, kind: i32, amount: i32) {
    let mut d = vec![];
    for v in [1, 3, kind, kind, amount] {
        d.extend(v.to_le_bytes());
    }
    s.handle_move_coin(id, &d).await;
}

fn count(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> usize {
    s.cl(id)
        .unwrap()
        .outbox
        .iter()
        .filter(|(o, _)| *o == op)
        .count()
}

fn add_inst(m: &mut BTreeMap<u32, i64>, i: &ItemInstance) {
    *m.entry(i.id()).or_default() += if i.is_stackable() {
        i64::from(i.charges)
    } else {
        1
    };
    for c in i.contents.values() {
        add_inst(m, c);
    }
}

/// Everything the clients own: coin (purse and window) in copper and items (every slot, bags, cursor,
/// trade slots).
fn totals(s: &Server, ids: &[u16]) -> (i64, BTreeMap<u32, i64>) {
    let mut coin = 0i64;
    let mut items = BTreeMap::new();
    for id in ids {
        let c = &s.entity.clients[id];
        let t = c.trade.coin;
        coin += i64::from(c.pp.copper) + i64::from(t[0]);
        coin += 10 * (i64::from(c.pp.silver) + i64::from(t[1]));
        coin += 100 * (i64::from(c.pp.gold) + i64::from(t[2]));
        coin += 1000 * (i64::from(c.pp.platinum) + i64::from(t[3]));
        // the cursor's and the bank's coin, and what is in the parcel window
        let w = c.parcel.coin;
        coin += i64::from(c.pp.copper_cursor + c.pp.copper_bank + w[3]);
        coin += 10 * i64::from(c.pp.silver_cursor + c.pp.silver_bank + w[2]);
        coin += 100 * i64::from(c.pp.gold_cursor + c.pp.gold_bank + w[1]);
        coin += 1000 * i64::from(c.pp.platinum_cursor + c.pp.platinum_bank + w[0]);
        // (the cursor is slot 33 and the queue behind it: counted once, from the queue)
        for (_, i) in c
            .items
            .inv
            .top_items()
            .filter(|(s, _)| *s != invslot::slotCursor)
        {
            add_inst(&mut items, i);
        }
        for i in &c.items.inv.cursor {
            add_inst(&mut items, i);
        }
    }
    (coin, items)
}

fn slot_item(s: &mut Server, id: u16, slot: i16) -> Option<(u32, i16)> {
    s.cl(id)
        .unwrap()
        .items
        .inv
        .get(slot)
        .map(|i| (i.id(), i.charges))
}

#[tokio::test(flavor = "current_thread")]
async fn a_trade_swaps_items_and_coin_and_shows_the_partner() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 23, inst(SWORD, 0));
    put(&mut s, b, 23, inst(GEM, 5));
    s.cl(a).unwrap().pp.platinum = 10;
    s.cl(b).unwrap().pp.gold = 7;
    let before = totals(&s, &v);
    begin(&mut s, a, b).await;
    assert_eq!(s.pc_partner(a), Some(b));
    assert!(offer(&mut s, a, 23, 3000).await);
    assert!(offer(&mut s, b, 23, 3000).await);
    // each side was shown the other's item
    assert!(count(&mut s, b, OP_ItemPacket) >= 1);
    coin(&mut s, a, 3, 4).await;
    coin(&mut s, b, 2, 3).await;
    assert_eq!(count(&mut s, b, OP_TradeCoins), 1);
    assert_eq!({ s.cl(a).unwrap().pp.platinum }, 6);
    s.handle_trade_accept_click(a, &[0; 8]).await;
    assert_eq!(count(&mut s, a, OP_FinishTrade), 0);
    s.handle_trade_accept_click(b, &[0; 8]).await;
    assert_eq!(count(&mut s, a, OP_FinishTrade), 1);
    assert_eq!(count(&mut s, b, OP_FinishTrade), 1);
    // the sword is B's, the gems A's; the window is empty and the trade is over
    assert_eq!(slot_item(&mut s, b, 23), Some((SWORD, 0)));
    assert_eq!(slot_item(&mut s, a, 23), Some((GEM, 5)));
    assert_eq!(slot_item(&mut s, a, 3000), None);
    assert_eq!(slot_item(&mut s, b, 3000), None);
    assert_eq!({ s.cl(a).unwrap().pp.gold }, 3);
    assert_eq!({ s.cl(b).unwrap().pp.platinum }, 4);
    assert_eq!(s.pc_partner(a), None);
    assert_eq!(totals(&s, &v), before);
}

#[tokio::test(flavor = "current_thread")]
async fn an_add_resets_an_accept() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 23, inst(SWORD, 0));
    put(&mut s, a, 24, inst(SWORD, 0));
    begin(&mut s, a, b).await;
    s.handle_trade_accept_click(a, &[0; 8]).await;
    assert!(offer(&mut s, a, 24, 3000).await);
    s.handle_trade_accept_click(b, &[0; 8]).await;
    assert_eq!(s.pc_partner(a), Some(b), "A's accept was reset by the add");
    s.handle_trade_accept_click(a, &[0; 8]).await;
    assert_eq!(s.pc_partner(a), None);
    assert_eq!(slot_item(&mut s, b, 23), Some((SWORD, 0)));
}

#[tokio::test(flavor = "current_thread")]
async fn cancel_returns_both_sides_at_once() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 23, inst(SWORD, 0));
    put(&mut s, b, 23, inst(BAG, 0));
    s.cl(b)
        .unwrap()
        .items
        .inv
        .get_mut(23)
        .unwrap()
        .contents
        .insert(0, inst(GEM, 3));
    s.cl(a).unwrap().pp.platinum = 9;
    let before = totals(&s, &v);
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, 23, 3000).await);
    assert!(offer(&mut s, b, 23, 3001).await);
    coin(&mut s, a, 3, 5).await;
    s.handle_cancel_trade(a, &pair(b, 0)).await;
    assert_eq!(count(&mut s, b, OP_CancelTrade), 1);
    assert_eq!(s.pc_partner(a), None);
    assert_eq!(s.cl(b).unwrap().trade.with, None);
    assert_eq!({ s.cl(a).unwrap().pp.platinum }, 9);
    assert_eq!(slot_item(&mut s, a, 23), Some((SWORD, 0)));
    assert_eq!(slot_item(&mut s, b, 23), Some((BAG, 0)));
    assert_eq!(totals(&s, &v), before);
    // B's late cancel finds no trade
    s.handle_cancel_trade(b, &pair(a, 0)).await;
    assert_eq!(totals(&s, &v), before);
}

#[tokio::test(flavor = "current_thread")]
async fn disconnect_zone_and_death_return_both_sides() {
    for case in 0..3 {
        let (mut s, v) = world(2);
        let (a, b) = (v[0], v[1]);
        put(&mut s, a, 23, inst(GEM, 8));
        put(&mut s, b, 23, inst(SWORD, 0));
        s.cl(b).unwrap().pp.copper = 77;
        let before = totals(&s, &v);
        begin(&mut s, a, b).await;
        assert!(offer(&mut s, a, 23, 3002).await);
        assert!(offer(&mut s, b, 23, 3000).await);
        coin(&mut s, b, 0, 70).await;
        s.handle_trade_accept_click(a, &[0; 8]).await;
        match case {
            0 => s.on_disconnect(a, true).await,
            1 => s.handle_zone_change(b, &[]).await,
            _ => s.trade_cancel_for(a, false).await,
        }
        assert_eq!(s.cl(a).unwrap().trade, TradeState::default());
        assert_eq!(s.cl(b).unwrap().trade, TradeState::default());
        assert_eq!(totals(&s, &v), before, "case {case}");
        assert_eq!(count(&mut s, b, OP_FinishTrade), 0);
        // Client::OnDisconnect (client_process.cpp:715-726) tells the partner nothing: only a cancel the client sends
        // is forwarded
        assert_eq!(count(&mut s, b, OP_CancelTrade), 0, "case {case}");
    }
}

/// A player who dies in a trade has both sides returned and the partner told (a guard: upstream's `Death` does nothing for it).
#[tokio::test(flavor = "current_thread")]
async fn a_death_in_a_trade_returns_both_sides_and_tells_the_partner() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 23, inst(GEM, 8));
    let before = totals(&s, &v);
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, 23, 3002).await);
    count(&mut s, b, OP_CancelTrade);
    s.trade_cancel_for_death(a).await;
    assert_eq!(count(&mut s, b, OP_CancelTrade), 1);
    assert_eq!(s.cl(b).unwrap().trade, TradeState::default());
    assert_eq!(totals(&s, &v), before);
}

#[tokio::test(flavor = "current_thread")]
async fn a_lore_conflict_cancels_and_returns() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 23, inst(LORE, 0));
    put(&mut s, b, 23, inst(LORE, 0));
    put(&mut s, b, 24, inst(SWORD, 0));
    let before = totals(&s, &v);
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, 23, 3000).await);
    assert!(offer(&mut s, b, 24, 3000).await);
    s.handle_trade_accept_click(a, &[0; 8]).await;
    s.handle_trade_accept_click(b, &[0; 8]).await;
    assert_eq!(totals(&s, &v), before);
    assert_eq!(slot_item(&mut s, a, 23), Some((LORE, 0)));
    assert_eq!(slot_item(&mut s, b, 24), Some((SWORD, 0)));
    assert_eq!(s.pc_partner(a), None);
}

#[tokio::test(flavor = "current_thread")]
async fn a_no_drop_item_cannot_enter_and_a_forced_one_is_returned() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 25, inst(NODROP, 0));
    begin(&mut s, a, b).await;
    // the move itself is the "No Drop hack": the client is kicked and the item destroyed
    assert!(!offer(&mut s, a, 25, 3000).await);
    assert!(
        s.cl(a).unwrap().items.inv.get(25).is_none()
            || s.cl(a).unwrap().items.inv.get(33).is_some()
    );

    // forced into the window anyway: the completion cancels
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    let before = totals(&s, &v);
    begin(&mut s, a, b).await;
    put(&mut s, a, 3000, inst(NODROP, 0));
    let before_forced = totals(&s, &v);
    assert_ne!(before, before_forced);
    s.cl(a).unwrap().trade.seen = s.trade_offer(a);
    s.handle_trade_accept_click(a, &[0; 8]).await;
    s.handle_trade_accept_click(b, &[0; 8]).await;
    assert_eq!(totals(&s, &v), before_forced);
    assert_eq!(slot_item(&mut s, a, 23), Some((NODROP, 0)));
    assert_eq!(slot_item(&mut s, b, 23), None);
}

#[tokio::test(flavor = "current_thread")]
async fn an_item_changed_after_it_was_shown_cancels_the_trade() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 23, inst(SWORD, 0));
    put(&mut s, b, 23, inst(SWORD, 0));
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, 23, 3000).await);
    assert!(offer(&mut s, b, 23, 3000).await);
    // A's item is swapped for another behind the partner's back (a script, a hacked client)
    let it = s.cl(a).unwrap().items.inv.pop_item(3000).unwrap();
    s.cl(a).unwrap().items.inv.put_item(3001, it);
    let before = totals(&s, &v);
    s.handle_trade_accept_click(a, &[0; 8]).await;
    s.handle_trade_accept_click(b, &[0; 8]).await;
    assert_eq!(s.pc_partner(a), None);
    assert_eq!(totals(&s, &v), before);
    assert_eq!(slot_item(&mut s, a, 23), Some((SWORD, 0)));
    assert_eq!(slot_item(&mut s, b, 23), Some((SWORD, 0)));
}

#[tokio::test(flavor = "current_thread")]
async fn moves_out_of_the_window_and_deletes_are_refused() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 23, inst(SWORD, 0));
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, 23, 3000).await);
    assert!(!offer(&mut s, a, 3000, 24).await);
    let d = MoveItem {
        from_slot: 3000,
        to_slot: 0xFFFF_FFFF,
        number_in_stack: 0xFFFF_FFFF,
    }
    .bytes();
    s.handle_delete_item(a, &d).await;
    assert_eq!(slot_item(&mut s, a, 3000), Some((SWORD, 0)));
}

#[tokio::test(flavor = "current_thread")]
async fn stacks_merge_and_a_full_inventory_returns_items_to_the_giver() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 23, inst(GEM, 15));
    put(&mut s, a, 24, inst(GEM, 12));
    put(&mut s, b, 23, inst(GEM, 10));
    let before = totals(&s, &v);
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, 23, 3000).await);
    assert!(offer(&mut s, a, 24, 3001).await);
    s.handle_trade_accept_click(a, &[0; 8]).await;
    s.handle_trade_accept_click(b, &[0; 8]).await;
    assert_eq!(totals(&s, &v), before);
    // B's 10 filled to 20 first; 15 + 12 + 10 = 37 = 20 + 17
    assert_eq!(slot_item(&mut s, b, 23), Some((GEM, 20)));
    assert_eq!(slot_item(&mut s, a, 3000), None);

    // B has no room: the items go back to A
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    for slot in 23..=32 {
        put(&mut s, b, slot, inst(SWORD, 0));
    }
    put(&mut s, a, 23, inst(SWORD, 0));
    let before = totals(&s, &v);
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, 23, 3000).await);
    s.handle_trade_accept_click(a, &[0; 8]).await;
    s.handle_trade_accept_click(b, &[0; 8]).await;
    assert_eq!(totals(&s, &v), before);
    assert_eq!(s.pc_partner(a), None);
}

#[tokio::test(flavor = "current_thread")]
async fn a_partial_stack_move_keeps_what_did_not_fit() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 23, inst(GEM, 12));
    put(&mut s, a, 24, inst(GEM, 20));
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, 23, 3000).await);
    let before = totals(&s, &v);
    // the cursor stack of 20 moves 15 onto the 12 in the slot: 8 fit, 12 stay on the cursor
    assert!(s.swap_item(a, &mut mv(24, 33, 0)).await);
    s.swap_item(a, &mut mv(33, 3000, 15)).await;
    assert_eq!(totals(&s, &v), before);
    assert_eq!(slot_item(&mut s, a, 3000), Some((GEM, 20)));
}

/// FinishTrade merges the partial stacks of one item inside the window, last slot first, each into as
/// many earlier ones as it takes; a partial stack of another item takes nothing.
#[tokio::test(flavor = "current_thread")]
async fn partial_stacks_in_the_window_fill_each_other() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    let window = [(ORE, 5), (GEM, 15), (GEM, 15), (GEM, 12)];
    for (n, (item, charges)) in (0..).zip(window) {
        put(&mut s, a, invslot::TRADE_BEGIN + n, inst(item, charges));
    }
    let before = totals(&s, &v);
    begin(&mut s, a, b).await;
    s.finish_trade(a, b, [0; 4]).await;
    assert_eq!(totals(&s, &v), before);
    let mut got: Vec<_> = (invslot::GENERAL_BEGIN..=invslot::GENERAL_END)
        .filter_map(|slot| slot_item(&mut s, b, slot))
        .collect();
    got.sort_unstable();
    assert_eq!(got, [(GEM, 2), (GEM, 20), (GEM, 20), (ORE, 5)]);

    // the last stack is poured first, into the earliest: the slot after it gets what is left over
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    for (n, (item, charges)) in (0..).zip([(GEM, 5), (GEM, 5), (SWORD, 0), (GEM, 18)]) {
        put(&mut s, a, invslot::TRADE_BEGIN + n, inst(item, charges));
    }
    begin(&mut s, a, b).await;
    s.finish_trade(a, b, [0; 4]).await;
    let got: Vec<_> = (0..3)
        .map(|n| slot_item(&mut s, b, invslot::GENERAL_BEGIN + n))
        .collect();
    assert_eq!(got, [Some((GEM, 20)), Some((GEM, 8)), Some((SWORD, 0))]);
}

#[tokio::test(flavor = "current_thread")]
async fn coin_up_to_the_purse_limit_is_traded_and_an_unloaded_side_gets_nothing() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    s.cl(a).unwrap().pp.platinum = 100;
    s.cl(b).unwrap().pp.platinum = i32::MAX - 50;
    begin(&mut s, a, b).await;
    coin(&mut s, a, 3, 50).await;
    s.handle_trade_accept_click(a, &[0; 8]).await;
    s.handle_trade_accept_click(b, &[0; 8]).await;
    assert_eq!({ s.cl(b).unwrap().pp.platinum }, i32::MAX);
    assert_eq!({ s.cl(a).unwrap().pp.platinum }, 50);

    put(&mut s, a, invslot::GENERAL_BEGIN, inst(SWORD, 0));
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, invslot::GENERAL_BEGIN, invslot::TRADE_BEGIN).await);
    s.handle_trade_accept_click(a, &[0; 8]).await;
    s.cl(b).unwrap().items.loaded = false;
    s.handle_trade_accept_click(b, &[0; 8]).await;
    assert_eq!(slot_item(&mut s, b, invslot::GENERAL_BEGIN), None);
    let kept = slot_item(&mut s, a, invslot::GENERAL_BEGIN);
    assert_eq!(kept, Some((SWORD, 0)));
}

#[tokio::test(flavor = "current_thread")]
async fn a_coin_overflow_cancels_instead_of_losing_the_coin() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    s.cl(a).unwrap().pp.platinum = 100;
    s.cl(b).unwrap().pp.platinum = i32::MAX - 10;
    let before = totals(&s, &v);
    begin(&mut s, a, b).await;
    coin(&mut s, a, 3, 50).await;
    s.handle_trade_accept_click(a, &[0; 8]).await;
    s.handle_trade_accept_click(b, &[0; 8]).await;
    assert_eq!(totals(&s, &v), before);
    assert_eq!({ s.cl(a).unwrap().pp.platinum }, 100);
}

#[tokio::test(flavor = "current_thread")]
async fn only_the_asked_player_opens_a_trade_and_a_busy_player_is_busy() {
    let (mut s, v) = world(3);
    let (a, b, c) = (v[0], v[1], v[2]);
    // C acks a request nobody made
    s.handle_trade_request_ack(c, &pair(a, c));
    assert_eq!(s.cl(a).unwrap().trade.with, None);
    // A asks B; C cannot answer for B
    s.handle_trade_request(a, &pair(b, a)).await;
    s.handle_trade_request_ack(c, &pair(a, c));
    assert_eq!(s.cl(a).unwrap().trade.with, None);
    s.handle_trade_request_ack(b, &pair(a, b));
    assert_eq!(s.pc_partner(a), Some(b));
    // C asks A, A (busy) cannot start a second trade
    s.handle_trade_request(c, &pair(a, c)).await;
    s.handle_trade_request_ack(a, &pair(c, a));
    assert_eq!(s.cl(c).unwrap().trade.with, None);
    assert_eq!(s.pc_partner(a), Some(b));
    assert_eq!(count(&mut s, c, OP_TradeBusy), 1);
    // a trade with oneself
    s.handle_trade_request(c, &pair(c, c)).await;
    assert_eq!(s.cl(c).unwrap().trade.requested, None);
}

/// Random trade operations between four players: no coin or item is ever created or lost.
#[tokio::test(flavor = "current_thread")]
async fn fuzz_conserves_coin_and_items() {
    let mut finished = 0;
    for seed in 1..=8u64 {
        let (mut s, v) = world(4);
        for (n, id) in v.iter().enumerate() {
            let c = s.cl(*id).unwrap();
            c.pp.platinum = 50 + n as i32;
            c.pp.copper = 33;
            c.pp.silver = 0;
            c.pp.gold = 3;
            put(&mut s, *id, 23, inst(SWORD, 0));
            put(&mut s, *id, 24, inst(GEM, 12));
            put(&mut s, *id, 25, inst(BAG, 0));
            s.cl(*id)
                .unwrap()
                .items
                .inv
                .get_mut(25)
                .unwrap()
                .contents
                .insert(1, inst(GEM, 4));
        }
        // a lore item for one player only
        put(&mut s, v[0], 26, inst(LORE, 0));
        let before = totals(&s, &v);
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut rnd = move |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        // a general slot, a bag slot (of a bag, of something else, past the end), the cursor, the trade window
        const SLOTS: [(i16, i16); 14] = [
            (23, -1),
            (24, -1),
            (25, -1),
            (26, -1),
            (27, -1),
            (25, 1),
            (25, 3),
            (23, 0),
            (27, 2),
            (33, -1),
            (3000, -1),
            (3001, -1),
            (3002, -1),
            (3000, 1),
        ];
        const COUNTS: [u32; 8] = [0, 1, 2, 12, 20, 21, 0x7FFF_FFFF, u32::MAX];
        let slot_id = |(slot, sub): (i16, i16)| {
            if sub < 0 {
                slot
            } else {
                crate::inventory_profile::InventoryProfile::calc_slot_id2(slot, sub as u8)
            }
        };
        for step in 0..3000 {
            let a = v[rnd(4) as usize];
            let b = v[rnd(4) as usize];
            let op = rnd(15);
            match op {
                0 => s.handle_trade_request(a, &pair(b, a)).await,
                1 | 2 => s.handle_trade_request_ack(b, &pair(a, b)),
                3..=5 => {
                    let from = [23, 24, 25, 26, 27, 28, 29][rnd(7) as usize];
                    let to = 3000 + rnd(8) as i16;
                    let _ = offer(&mut s, a, from, to).await;
                }
                6 => coin(&mut s, a, rnd(4) as i32, rnd(40) as i32 - 3).await,
                7 | 8 => s.handle_trade_accept_click(a, &[0; 8]).await,
                9 => s.handle_cancel_trade(a, &pair(b, 0)).await,
                // a move or a split between any two places, with any count
                11 => {
                    let from = slot_id(SLOTS[rnd(14) as usize]);
                    let to = slot_id(SLOTS[rnd(14) as usize]);
                    let n = COUNTS[rnd(8) as usize];
                    let _ = s.swap_item(a, &mut mv(from.into(), to.into(), n)).await;
                }
                // OP_MoveMultipleItems, one or two moves
                12 => {
                    let count = 1 + rnd(2) as u32;
                    let mut d = count.to_le_bytes().to_vec();
                    for _ in 0..count {
                        let mut m = [0u8; 36];
                        for at in [0, 12] {
                            let (slot, sub) = SLOTS[rnd(14) as usize];
                            m[at + 4..at + 6].copy_from_slice(&slot.to_le_bytes());
                            m[at + 6..at + 8].copy_from_slice(&sub.to_le_bytes());
                        }
                        m[24..28].copy_from_slice(&COUNTS[rnd(8) as usize].to_le_bytes());
                        d.extend(m);
                    }
                    s.handle_move_multiple_items(a, &d).await;
                }
                // OP_MoveCoin between the cursor, the purse and the trade or parcel window, any type and amount
                13 | 14 => {
                    let amounts = [-1, 0, 1, 7, 999, 1000, 3_000_000, i32::MAX];
                    let d: Vec<u8> = [
                        rnd(2) as i32,
                        [0, 1, 3][rnd(3) as usize],
                        rnd(5) as i32,
                        rnd(5) as i32,
                        amounts[rnd(8) as usize],
                    ]
                    .iter()
                    .flat_map(|x| x.to_le_bytes())
                    .collect();
                    s.handle_move_coin(a, &d).await;
                }
                _ => match rnd(4) {
                    0 => s.trade_cancel_for(a, false).await,
                    1 => s.handle_zone_change(a, &[]).await,
                    // the cursor item goes back into a general slot
                    2 => {
                        let to = 27 + rnd(5) as i32;
                        let _ = s.swap_item(a, &mut mv(33, to, 0)).await;
                    }
                    _ => {
                        let from = 3000 + rnd(8) as i32;
                        let _ = s.swap_item(a, &mut mv(from, 29, 0)).await;
                    }
                },
            }
            // a zone change marks the client as zoning: undo it so the run goes on
            for id in &v {
                s.cl(*id).unwrap().zoning = false;
            }
            assert_eq!(totals(&s, &v), before, "seed {seed} step {step}");
        }
        finished += v
            .iter()
            .map(|id| count(&mut s, *id, OP_FinishTrade))
            .sum::<usize>();
        // end every trade: still the same
        for id in &v {
            s.trade_cancel_for(*id, false).await;
        }
        assert_eq!(totals(&s, &v), before);
    }
    assert!(finished > 20, "only {finished} trades completed");
}

/// The RoF2 client's side of a cancel: the one who cancels, and the partner whose client answers the
/// forwarded cancel with its own, both get their windows closed (end_trade1/2 of Handle_OP_CancelTrade).
/// Then the next trade between the same two works (live test 7: it never did, every drop was busy).
#[tokio::test(flavor = "current_thread")]
async fn a_cancel_by_the_tradee_closes_both_windows_and_the_next_trade_works() {
    let (mut s, v) = world(2);
    let (pc_a, testt) = (v[0], v[1]);
    put(&mut s, pc_a, 23, inst(SWORD, 0));
    let before = totals(&s, &v);
    for round in 0..3 {
        // trade 1 completes, trades 2.. are cancelled by the tradee
        begin(&mut s, pc_a, testt).await;
        assert_eq!(s.pc_partner(pc_a), Some(testt), "round {round}");
        assert_eq!(s.pc_partner(testt), Some(pc_a));
        let item_slot = 23;
        assert!(offer(&mut s, pc_a, item_slot, 3000).await, "round {round}");
        if round == 0 {
            s.handle_trade_accept_click(pc_a, &[0; 8]).await;
            s.handle_trade_accept_click(testt, &[0; 8]).await;
            assert_eq!(s.cl(pc_a).unwrap().trade, TradeState::default());
            assert_eq!(s.cl(testt).unwrap().trade, TradeState::default());
            // and the item goes back the other way for the next rounds
            let it = s.cl(testt).unwrap().items.inv.pop_item(23).unwrap();
            put(&mut s, pc_a, 23, it);
            continue;
        }
        let (fw1, fw2) = (
            count(&mut s, testt, OP_FinishWindow),
            count(&mut s, testt, OP_FinishWindow2),
        );
        // the tradee presses Cancel
        s.handle_cancel_trade(testt, &pair(pc_a, 0)).await;
        assert_eq!(s.cl(pc_a).unwrap().trade, TradeState::default());
        assert_eq!(s.cl(testt).unwrap().trade, TradeState::default());
        assert_eq!(count(&mut s, pc_a, OP_CancelTrade), round, "partner told");
        assert_eq!(count(&mut s, testt, OP_FinishWindow), fw1 + 1);
        assert_eq!(count(&mut s, testt, OP_FinishWindow2), fw2 + 1);
        // the cancel reached the asker as it was sent (the asker's own id, the sender's action)
        let (can_h, can_t) = (
            count(&mut s, pc_a, OP_CancelTrade),
            count(&mut s, testt, OP_CancelTrade),
        );
        // the initiator's client answers with its own cancel: it gets its windows closed too
        let (h1, h2) = (
            count(&mut s, pc_a, OP_FinishWindow),
            count(&mut s, pc_a, OP_FinishWindow2),
        );
        s.handle_cancel_trade(pc_a, &pair(testt, 0)).await;
        // and the canceller is told of the answer once more, as the C++ does
        assert_eq!(count(&mut s, testt, OP_CancelTrade), can_t + 1, "the echo");
        assert_eq!(
            count(&mut s, pc_a, OP_CancelTrade),
            can_h,
            "not to the asker again"
        );
        assert_eq!(count(&mut s, pc_a, OP_FinishWindow), h1 + 1);
        assert_eq!(count(&mut s, pc_a, OP_FinishWindow2), h2 + 1);
        assert_eq!(slot_item(&mut s, pc_a, 23), Some((SWORD, 0)));
    }
    assert_eq!(count(&mut s, pc_a, OP_TradeBusy), 0, "nobody was busy");
    assert_eq!(totals(&s, &v), before);
}

/// The action of the client's cancel goes on to the partner, whose own answer is forwarded back to the canceller
/// with its action and only once.
#[tokio::test(flavor = "current_thread")]
async fn a_cancel_is_forwarded_with_its_action_and_the_answer_is_echoed_once() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    begin(&mut s, a, b).await;
    let mut cancel = u32::from(b).to_le_bytes().to_vec();
    cancel.extend(7u32.to_le_bytes());
    s.handle_cancel_trade(a, &cancel).await;
    let seen = |s: &mut Server, id: u16| -> Vec<Vec<u8>> {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_CancelTrade)
            .map(|(_, d)| d.clone())
            .collect()
    };
    let got = seen(&mut s, b);
    assert_eq!(got.len(), 1);
    assert_eq!(
        &got[0][..4],
        &u32::from(b).to_le_bytes(),
        "fromid is the receiver's"
    );
    assert_eq!(
        &got[0][4..],
        &7u32.to_le_bytes(),
        "the action as the client sent it"
    );
    // B answers with action 9: A is told, once
    let mut answer = u32::from(a).to_le_bytes().to_vec();
    answer.extend(9u32.to_le_bytes());
    s.handle_cancel_trade(b, &answer).await;
    let echo = seen(&mut s, a);
    assert_eq!(echo.len(), 1);
    assert_eq!(&echo[0][..4], &u32::from(a).to_le_bytes());
    assert_eq!(&echo[0][4..], &9u32.to_le_bytes());
    s.handle_cancel_trade(b, &answer).await;
    assert_eq!(seen(&mut s, a).len(), 1, "a second cancel is not echoed");
}

/// A trade state that nothing continues (the partner no longer trades back) does not make anyone busy.
#[tokio::test(flavor = "current_thread")]
async fn a_stale_trade_state_is_ended_by_the_next_request() {
    let (mut s, v) = world(3);
    let (a, b, c) = (v[0], v[1], v[2]);
    put(&mut s, a, 23, inst(SWORD, 0));
    let before = totals(&s, &v);
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, 23, 3000).await);
    // B's side is cleared without A's (a lost cancel): A still shows a trade with B
    s.cl(b).unwrap().trade = TradeState::default();
    assert_eq!(s.cl(a).unwrap().trade.with, Some(b));
    assert_eq!(s.pc_partner(a), None);
    // the next request ends it, the item comes back and the new trade opens
    begin(&mut s, a, c).await;
    assert_eq!(s.pc_partner(a), Some(c));
    assert_eq!(slot_item(&mut s, a, 23), Some((SWORD, 0)));
    assert_eq!(count(&mut s, a, OP_TradeBusy), 0);
    assert_eq!(count(&mut s, c, OP_TradeBusy), 0);
    assert_eq!(totals(&s, &v), before);
}

/// The soak's pairs trade their tradeskill ovens (a bag with a product in it): complete, cancelled by the
/// asker, cancelled by the tradee; every side ends with one oven, with its content, back in slot 23.
#[tokio::test(flavor = "current_thread")]
async fn bags_with_content_swap_and_return_to_the_first_slot() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    for who in [a, b] {
        put(&mut s, who, 23, inst(BAG, 0));
        s.cl(who)
            .unwrap()
            .items
            .inv
            .get_mut(23)
            .unwrap()
            .contents
            .insert(0, inst(GEM, 3));
    }
    let before = totals(&s, &v);
    for round in 0..6 {
        begin(&mut s, a, b).await;
        assert!(offer(&mut s, a, 23, 3000).await, "round {round}");
        assert!(offer(&mut s, b, 23, 3000).await, "round {round}");
        match round % 3 {
            0 => {
                s.handle_trade_accept_click(b, &[0; 8]).await;
                s.handle_trade_accept_click(a, &[0; 8]).await;
            }
            1 => {
                s.handle_cancel_trade(a, &pair(b, 0)).await;
                s.handle_cancel_trade(b, &pair(a, 0)).await;
            }
            _ => {
                s.handle_cancel_trade(b, &pair(a, 0)).await;
                s.handle_cancel_trade(a, &pair(b, 0)).await;
            }
        }
        for who in [a, b] {
            assert_eq!(slot_item(&mut s, who, 23), Some((BAG, 0)), "round {round}");
            assert_eq!(slot_item(&mut s, who, 3000), None, "round {round}");
            assert_eq!(
                s.cl(who).unwrap().items.inv.get(23).unwrap().contents.len(),
                1,
                "the content went with the bag"
            );
            for slot in 24..=32 {
                assert_eq!(
                    slot_item(&mut s, who, slot),
                    None,
                    "round {round} slot {slot}"
                );
            }
        }
        assert_eq!(totals(&s, &v), before);
    }
}

/// `Trade::SendItemData` (trading.cpp:176-184): the partner is shown the bag; the loop over the bag's slots reads the
/// trader's trade bag slots, still empty at that point, so no packet per content item follows.
#[tokio::test(flavor = "current_thread")]
async fn a_bag_put_in_the_window_is_shown_to_the_partner_in_one_item_packet() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 23, inst(BAG, 0));
    s.cl(a)
        .unwrap()
        .items
        .inv
        .get_mut(23)
        .unwrap()
        .contents
        .insert(0, inst(GEM, 3));
    begin(&mut s, a, b).await;
    count(&mut s, b, eq_rof2::ops::OP_ItemPacket);
    assert!(offer(&mut s, a, 23, 3000).await);
    assert_eq!(count(&mut s, b, eq_rof2::ops::OP_ItemPacket), 1);
}

/// An item that leaves the trade window by a packet that tells the partner nothing is still "shown": a later add
/// does not make the new window the agreed one, and the completion refuses.
#[tokio::test(flavor = "current_thread")]
async fn a_later_add_does_not_accept_a_window_that_changed_unseen() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 23, inst(SWORD, 0));
    put(&mut s, a, 24, inst(GEM, 1));
    s.cl(a).unwrap().character_id = 100;
    s.cl(b).unwrap().pp.platinum = 5;
    let before = totals(&s, &v);
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, 23, 3000).await);
    // no packet is known to do this any more (OP_MoveMultipleItems refuses a trade slot): moved here directly
    let c = s.cl(a).unwrap();
    let sword = c.items.inv.pop_item(3000).unwrap();
    c.items.inv.put_item(27, sword);
    assert!(offer(&mut s, a, 24, 3001).await);
    coin(&mut s, b, 3, 5).await;
    s.handle_trade_accept_click(b, &[0; 8]).await;
    s.handle_trade_accept_click(a, &[0; 8]).await;
    assert_eq!(s.pc_partner(a), None);
    assert_eq!({ s.cl(b).unwrap().pp.platinum }, 5, "B paid for nothing");
    assert_eq!(slot_item(&mut s, b, 23), None);
    assert_eq!(totals(&s, &v), before);
}

/// A filled bag keeps its contents only in a general slot (behind another item on the cursor they have no rows):
/// a trade that would queue one is not made.
#[tokio::test(flavor = "current_thread")]
async fn a_trade_does_not_queue_a_filled_bag_behind_the_cursor() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    for (slot, gems) in [(23, 3), (24, 4)] {
        put(&mut s, a, slot, inst(BAG, 0));
        let c = s.cl(a).unwrap();
        c.items
            .inv
            .get_mut(slot)
            .unwrap()
            .contents
            .insert(1, inst(GEM, gems));
    }
    // one general slot free, for two filled bags
    for slot in invslot::GENERAL_BEGIN + 1..=invslot::GENERAL_END {
        put(&mut s, b, slot, inst(SWORD, 0));
    }
    let before = totals(&s, &v);
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, 23, 3000).await);
    assert!(offer(&mut s, a, 24, 3001).await);
    s.handle_trade_accept_click(a, &[0; 8]).await;
    s.handle_trade_accept_click(b, &[0; 8]).await;
    assert_eq!(s.pc_partner(a), None);
    assert_eq!(
        slot_item(&mut s, a, 23),
        Some((BAG, 0)),
        "the bags stay A's"
    );
    assert_eq!(slot_item(&mut s, a, 24), Some((BAG, 0)));
    assert!(s.cl(b).unwrap().items.inv.cursor.is_empty());
    assert_eq!(totals(&s, &v), before);
    // and both are told why
    for id in [a, b] {
        assert!(
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .any(|(_, p)| p.windows(20).any(|w| w == b"free inventory slot ")),
            "{id}"
        );
    }
}

/// A coin move whose result a purse counter cannot hold moves nothing (the C++ takes the coin and adds nothing).
#[tokio::test(flavor = "current_thread")]
async fn a_coin_move_that_does_not_fit_takes_nothing() {
    let (mut s, v) = world(1);
    let a = v[0];
    s.cl(a).unwrap().pp.platinum = 5_000_000;
    // purse platinum to purse copper
    let d: Vec<u8> = [1i32, 1, 3, 0, 3_000_000]
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    s.handle_move_coin(a, &d).await;
    let pp = &s.entity.clients[&a].pp;
    assert_eq!(({ pp.platinum }, { pp.copper }), (5_000_000, 0));
}

/// The kick of a zone shutdown returns what is in a trade window before the save: the purse is saved without it.
#[tokio::test(flavor = "current_thread")]
async fn a_shutdown_returns_the_coin_of_an_open_trade() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    s.cl(a).unwrap().pp.platinum = 100;
    begin(&mut s, a, b).await;
    coin(&mut s, a, 3, 50).await;
    s.save_and_world_kick_all().await;
    assert_eq!({ s.cl(a).unwrap().pp.platinum }, 100);
}

/// A move or split to a bag slot where no bag is (or past its size) would destroy what is moved (`_PutItem`).
#[tokio::test(flavor = "current_thread")]
async fn nothing_moves_into_a_bag_slot_that_is_not_there() {
    use crate::inventory_profile::InventoryProfile;
    let (mut s, v) = world(1);
    let a = v[0];
    put(&mut s, a, 23, inst(GEM, 12));
    put(&mut s, a, 25, inst(BAG, 0));
    let before = totals(&s, &v);
    // no bag at 26; the bag at 25 has 8 slots
    for (bag, sub) in [(26, 0), (25, 8)] {
        for n in [1, 0] {
            let to = InventoryProfile::calc_slot_id2(bag, sub);
            let _ = s.swap_item(a, &mut mv(23, to.into(), n)).await;
            assert_eq!(totals(&s, &v), before, "to {bag}/{sub}, count {n}");
        }
    }
}

/// The cursor's rows: a bag's contents never share a slot with a queued item, and a queued bag's contents are
/// written too (they load as items of the queue, as the front bag's do).
#[tokio::test]
async fn a_saved_cursor_keeps_the_contents_of_every_bag() {
    let tables: &[(&str, &str)] = &[("inventory", "")];
    crate::itest::with_scratch(tables, |db| async move {
        use mysql_async::prelude::Queryable;
        let (mut front, mut queued) = (inst(BAG, 0), inst(BAG, 0));
        front.contents.insert(1, inst(GEM, 3));
        queued.contents.insert(0, inst(GEM, 4));
        let cursor = std::collections::VecDeque::from([front, inst(SWORD, 0), queued]);
        let mut c = db.conn().await.unwrap();
        db.save_cursor(&mut c, 990003, &cursor).await.unwrap();
        let held: Vec<(u32, u32)> = c
            .query(format!(
                "SELECT item_id, charges FROM {} WHERE character_id = 990003 ORDER BY item_id, charges",
                db.t("inventory")
            ))
            .await
            .unwrap();
        let ids: Vec<u32> = held.iter().map(|r| r.0).collect();
        assert_eq!(ids, [SWORD, GEM, GEM, BAG, BAG], "{held:?}");
    })
    .await;
}

/// A cursor queue longer than the 200 cursor bag slots: every item is saved and loads back, in order.
#[tokio::test]
async fn a_long_cursor_queue_loses_nothing() {
    let tables: &[(&str, &str)] = &[
        ("inventory", ""),
        ("character_evolving_items", ""),
        ("sharedbank", ""),
        ("character_item_recast", ""),
        ("character_data", ""),
    ];
    crate::itest::with_scratch(tables, |db| async move {
        let cursor: std::collections::VecDeque<_> = (1..=205).map(|n| inst(GEM, n)).collect();
        let mut c = db.conn().await.unwrap();
        db.save_cursor(&mut c, 990004, &cursor).await.unwrap();

        let mut src = crate::item_data::DbItems::default();
        src.insert(*data(GEM));
        let rules = crate::rules::Rules::default();
        let mut serials = Serials::default();
        let mut ctx = crate::inventory_db::LoadCtx {
            items: &mut src,
            rules: &rules,
            serials: &mut serials,
        };
        let mut inv = crate::inventory_profile::InventoryProfile::default();
        db.get_inventory(&mut c, &mut ctx, 990004, &mut inv)
            .await
            .unwrap();
        let charges: Vec<i16> = inv.cursor.iter().map(|i| i.charges).collect();
        assert_eq!(charges, (1..=205).collect::<Vec<i16>>());

        // and a shorter queue leaves no old row behind
        let short = std::collections::VecDeque::from([inst(GEM, 1)]);
        db.save_cursor(&mut c, 990004, &short).await.unwrap();
        let rows = db.read_inventory_raw(&mut c, 990004).await.unwrap().rows;
        assert_eq!(rows.len(), 1);
    })
    .await;
}

/// Trader0 logs in a second time while their session is still in the zone.
async fn login_again(s: &mut Server) {
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone
        .as_mut()
        .unwrap()
        .client_auth_list
        .push(crate::zone::ClientAuth {
            charid: 100,
            charname: b"Trader0".to_vec(),
            ..Default::default()
        });
    let again = s
        .entity
        .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
    let mut d = vec![0u8; 68];
    d[4..11].copy_from_slice(b"Trader0");
    s.connect_zone_entry(again, &d).await;
}

/// A second login of the same character over a live session with a trade open: the window goes back before the
/// old client is saved, so what the new one reads has the coin.
#[tokio::test(flavor = "current_thread")]
async fn a_second_login_returns_the_open_trade_first() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    s.cl(a).unwrap().pp.platinum = 100;
    begin(&mut s, a, b).await;
    coin(&mut s, a, 3, 50).await;
    login_again(&mut s).await;
    assert_eq!({ s.cl(a).unwrap().pp.platinum }, 100);
    assert_eq!(s.cl(b).unwrap().trade, TradeState::default());
}

/// The filled bag takes the free slot before an empty one that was offered first.
#[tokio::test(flavor = "current_thread")]
async fn a_filled_bag_gets_the_free_slot_before_an_empty_one() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    put(&mut s, a, 23, inst(BAG, 0));
    put(&mut s, a, 24, inst(BAG, 0));
    s.cl(a)
        .unwrap()
        .items
        .inv
        .get_mut(24)
        .unwrap()
        .contents
        .insert(1, inst(GEM, 4));
    let free = invslot::GENERAL_BEGIN;
    for slot in free + 1..=invslot::GENERAL_END {
        put(&mut s, b, slot, inst(SWORD, 0));
    }
    begin(&mut s, a, b).await;
    assert!(offer(&mut s, a, 23, 3000).await);
    assert!(offer(&mut s, a, 24, 3001).await);
    s.handle_trade_accept_click(a, &[0; 8]).await;
    s.handle_trade_accept_click(b, &[0; 8]).await;
    assert_eq!(count(&mut s, b, OP_FinishTrade), 1);
    let got = s
        .cl(b)
        .unwrap()
        .items
        .inv
        .get(free)
        .map(|i| i.contents.len());
    assert_eq!(got, Some(1), "the filled bag is in the general slot");
}

/// Another login of the account kicks the old client: its open window goes back before it is saved.
#[tokio::test(flavor = "current_thread")]
async fn an_account_kick_returns_the_open_trade_first() {
    let (mut s, v) = world(2);
    let (a, b) = (v[0], v[1]);
    s.cl(a).unwrap().lsaccountid = 77;
    s.cl(a).unwrap().pp.platinum = 100;
    begin(&mut s, a, b).await;
    coin(&mut s, a, 3, 50).await;
    s.kick_and_save_lsid(77, "second login").await;
    assert_eq!({ s.cl(a).unwrap().pp.platinum }, 100);
    assert_eq!(s.cl(b).unwrap().trade, TradeState::default());
}

/// The platinum row and the inventory rows (slot, item) of the character.
async fn rows(db: &crate::db::Db, cid: u32) -> (Option<u32>, Vec<(u32, u32)>) {
    use mysql_async::prelude::Queryable;
    let mut c = db.conn().await.unwrap();
    let platinum = c
        .query_first(format!(
            "SELECT platinum FROM {} WHERE id = {cid}",
            db.t("character_currency")
        ))
        .await
        .unwrap();
    let items = c
        .query(format!(
            "SELECT slot_id, item_id FROM {} WHERE character_id = {cid} ORDER BY slot_id",
            db.t("inventory")
        ))
        .await
        .unwrap();
    (platinum, items)
}

/// The three kicks above, read back from the tables: what a later login loads has the coin and the item.
#[tokio::test(flavor = "current_thread")]
async fn a_kick_in_a_trade_saves_the_coin_and_the_item_back() {
    let tables: &[(&str, &str)] = &[("inventory", ""), ("character_currency", "")];
    crate::itest::with_scratch(tables, |db| async move {
        for kick in ["shutdown", "account kick", "second login"] {
            let (mut s, v) = world_on(db.clone(), 2);
            let (a, b) = (v[0], v[1]);
            for id in [a, b] {
                let c = s.cl(id).unwrap();
                (c.client_data_loaded, c.currency_loaded) = (true, true);
            }
            put(&mut s, a, 23, inst(SWORD, 0));
            s.inv_save(a, Save::Slot(23)).await;
            s.cl(a).unwrap().lsaccountid = 77;
            s.cl(a).unwrap().pp.platinum = 100;
            let pp = s.cl(a).unwrap().pp.clone();
            crate::writer::save_currency(&s.writer, 100, &pp).await;
            begin(&mut s, a, b).await;
            coin(&mut s, a, 3, 50).await;
            assert!(offer(&mut s, a, 23, 3000).await);
            assert_eq!(rows(&db, 100).await, (Some(50), vec![(3000, SWORD)]));
            match kick {
                "shutdown" => s.save_and_world_kick_all().await,
                "account kick" => s.kick_and_save_lsid(77, kick).await,
                _ => login_again(&mut s).await,
            }
            assert_eq!(
                rows(&db, 100).await,
                (Some(100), vec![(23, SWORD)]),
                "{kick}"
            );
        }
    })
    .await;
}
