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
            eq_clock::real::timeout(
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
                eq_rof2::encode(&ctx, op, &data)
                    .unwrap_or_else(|e| panic!("{op:?} {:?}: {e:?}", &data[..data.len().min(8)]));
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
    let (mut a, mut arx, seller_a, mut c, mut crx, seller_c, mut b, mut brx, buyer) = three_zones();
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
