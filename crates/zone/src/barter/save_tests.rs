//! A barter sale the server is killed in the middle of.

use super::*;
use crate::client::{Client, ClientState};
use crate::item_data::{DbItems, ItemData};
use mysql_async::prelude::Queryable;

const ORE: u32 = 7002;

const GEM: u32 = 7003;

/// A coin write that is refused gives the whole sale up, whichever side's it is: the ore and the gem the
/// buyer pays with besides the coin stay where they were, in the tables and in memory, and no coin moves.
#[tokio::test]
async fn a_sale_whose_coin_is_refused_is_not_made() {
    let tables = [
        ("inventory", ""),
        ("character_currency", ""),
        ("data_buckets", ""),
    ];
    for refused in [1, 2] {
        crate::itest::with_scratch(&tables, move |db| async move {
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            let mut source = DbItems::default();
            for item in [ORE, GEM] {
                let mut d: ItemData = eq_rof2::pod::zeroed();
                (d.ID, d.NoDrop, d.Size, d.StackSize, d.Stackable) = (item, 1, 1, 20, 1);
                source.insert(d);
            }
            s.items.source = Box::new(source);
            let [buyer, seller] = [1, 2].map(|cid| {
                let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
                (c.character_id, c.client_state) = (cid, ClientState::Connected);
                (c.items.loaded, c.currency_loaded) = (true, true);
                c.pp.platinum = 10;
                s.entity.add_client(c)
            });
            let t = db.t("inventory");
            for (id, cid, item) in [(seller, 2, ORE), (buyer, 1, GEM)] {
                let held = ItemInstance::new(s.get_item(item).unwrap(), 1, &mut s.items.serials);
                s.cl(id).unwrap().items.inv.put_item(23, held);
                db.raw(&format!(
                    "INSERT INTO {t} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES ({cid}, 23, {item}, 1, '', 0)"
                ))
                .await;
            }
            s.cl(seller).unwrap().buyer.barter_time = 1;
            let b = &mut s.cl(buyer).unwrap().buyer;
            b.active = true;
            b.lines = vec![BuyLine {
                slot: 3,
                item_id: ORE,
                quantity: 1,
                cost: 100,
                trade_items: vec![TradeItem {
                    item_id: GEM,
                    quantity: 1,
                    ..Default::default()
                }],
                ..Default::default()
            }];
            let money = db.t("character_currency");
            db.raw(&format!(
                "CREATE TRIGGER {money}_full BEFORE INSERT ON {money} FOR EACH ROW BEGIN IF NEW.id = {refused} THEN SIGNAL SQLSTATE '45000'; END IF; END"
            ))
            .await;
            s.writer = crate::writer::DbWriter::new(db.clone());
            let r = s.barter_sale(seller, buyer, 3, ORE, 1).await;
            assert!(matches!(r, Err(Refused::NotSaved)), "coin of {refused}");
            for (id, item) in [(seller, ORE), (buyer, GEM)] {
                let c = s.cl(id).unwrap();
                assert_eq!(c.items.inv.get(23).map(|i| i.item.ID), Some(item));
                assert_eq!(c.purse(), [0, 0, 0, 10]);
            }
            s.writer.hold_all().await.expect("the queue ran out");
            let mut c = db.conn().await.unwrap();
            let rows: Vec<(u32, u32)> = c
                .query(format!("SELECT character_id, item_id FROM {t} ORDER BY character_id"))
                .await
                .unwrap();
            assert_eq!(rows, [(1, GEM), (2, ORE)]);
            let money: Vec<u32> = c
                .query(format!("SELECT id FROM {}", db.t("character_currency")))
                .await
                .unwrap();
            assert!(money.is_empty(), "no purse was written");
        })
        .await;
    }
}
