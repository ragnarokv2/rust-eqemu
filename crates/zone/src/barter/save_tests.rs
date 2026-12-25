//! A barter sale the server is killed in the middle of.

use super::*;
use crate::client::{Client, ClientState};
use crate::item_data::{DbItems, ItemData};
use mysql_async::prelude::Queryable;

const ORE: u32 = 7002;

/// A coin write that never lands takes the item removal of the same side with it.
#[tokio::test]
async fn a_seller_keeps_the_item_until_the_coin_for_it_is_saved() {
    let tables = [("inventory", ""), ("character_currency", "")];
    crate::itest::with_scratch(&tables, |db| async move {
        let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
        let mut d: ItemData = eq_rof2::pod::zeroed();
        (d.ID, d.NoDrop, d.Size, d.StackSize, d.Stackable) = (ORE, 1, 1, 20, 1);
        let mut source = DbItems::default();
        source.insert(d);
        s.items.source = Box::new(source);
        let [buyer, seller] = [1, 2].map(|cid| {
            let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
            (c.character_id, c.client_state) = (cid, ClientState::Connected);
            (c.items.loaded, c.currency_loaded) = (true, true);
            c.pp.platinum = 10;
            s.entity.add_client(c)
        });
        let ore = ItemInstance::new(s.get_item(ORE).unwrap(), 1, &mut s.items.serials);
        s.cl(seller).unwrap().items.inv.put_item(23, ore);
        s.cl(seller).unwrap().buyer.barter_time = 1;
        let b = &mut s.cl(buyer).unwrap().buyer;
        b.active = true;
        b.lines = vec![BuyLine {
            slot: 3,
            item_id: ORE,
            quantity: 1,
            cost: 100,
            ..Default::default()
        }];
        let t = db.t("inventory");
        db.raw(&format!(
            "INSERT INTO {t} (character_id, slot_id, item_id, charges, custom_data, guid) VALUES (2, 23, {ORE}, 1, '', 0)"
        ))
        .await;
        let money = db.t("character_currency");
        db.raw(&format!(
            "CREATE TRIGGER {money}_full BEFORE INSERT ON {money} FOR EACH ROW BEGIN IF NEW.id = 2 THEN SIGNAL SQLSTATE '45000'; END IF; END"
        ))
        .await;
        s.writer = crate::writer::DbWriter::new(db.clone());
        assert!(s.barter_sale(seller, buyer, 3, ORE, 1).await.is_ok());
        s.writer.hold_all().await.expect("the queue ran out");
        let mut c = db.conn().await.unwrap();
        let rows: Vec<u32> = c
            .query(format!("SELECT character_id FROM {t} WHERE character_id = 2"))
            .await
            .unwrap();
        assert_eq!(rows, [2], "the unpaid seller's row is still there");
    })
    .await;
}
