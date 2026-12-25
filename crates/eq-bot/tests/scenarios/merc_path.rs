//! What a player pays for a mercenary and what is left of it: the hire price and the upkeep are taken and saved
//! (`Client::UpdateMercTimer`, zone/merc.cpp; `Handle_OP_MercenaryHire`), the merc is back after its owner is
//! dropped without a camp and after its owner zones (`Client::SpawnMercOnZone`), a death of the owner suspends it
//! (`Client::Death`), and a dismissal ends it. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use crate::merc_common::{hire_prepared, spawn_npc, tweaks};
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

#[test]
fn a_merc_is_paid_for_survives_a_disconnect_and_a_death_and_is_dismissed() {
    let t = tweaks(&[
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES \
         (1, 'Mercs:ChargeMercPurchaseCost', 'true'), (1, 'Mercs:ChargeMercUpkeepCost', 'true'), \
         (1, 'Mercs:UpkeepIntervalMS', '4000')",
        "INSERT INTO {p}zone_points (zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask) \
         SELECT '{short}', 90, y, x, z, 0, 3, 10, 10, 3, 0, 4294967295 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1",
    ]);
    crate::common::run_with(t, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let (gm, merc, name) = hire_prepared(
            &st,
            "mercpath",
            "Mercpath",
            3,
            20,
            &[
                "REPLACE INTO {p}character_currency (id, platinum) VALUES ({id}, 100)",
                "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1001",
                "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) VALUES ({id}, 23, 1001, 1)",
            ],
        )
        .await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let purse = format!(
            "SELECT platinum * 1000 + gold * 100 + silver * 10 + copper FROM {p}character_currency \
             WHERE id = (SELECT id FROM {p}character_data WHERE name = 'Mercpath')"
        );
        // a level 20 owner: 31 per calc_cost, times 100 copper, once for the hire
        let mut saved = 0u64;
        for _ in 0..30 {
            saved = c.query_first(&purse).await.unwrap().unwrap();
            if saved < 100_000 {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(saved, 96_900, "the hire price is saved");
        eq_bot::time::sleep(Duration::from_millis(5_000)).await;
        let later: u64 = c.query_first(&purse).await.unwrap().unwrap();
        assert!(
            later < saved && (saved - later).is_multiple_of(3_100),
            "the upkeep is taken and saved: {saved} then {later}"
        );

        // a mercenary takes no gear: a Cloth Cap handed to it through the trade window comes back
        gm.move_item_slot(23, 33, 0);
        let acks = gm.op_count(ops::OP_TradeRequestAck);
        gm.trade_request(u32::from(merc));
        assert!(
            gm.wait_op(ops::OP_TradeRequestAck, acks, Duration::from_secs(5))
                .await,
            "the merc acks the trade request"
        );
        gm.move_item_slot(33, 3000, 0);
        let done = gm.op_count(ops::OP_FinishTrade);
        gm.trade_accept(u32::from(merc));
        assert!(
            gm.wait_op(ops::OP_FinishTrade, done, Duration::from_secs(5))
                .await,
            "the trade ends"
        );
        eq_bot::time::sleep(Duration::from_secs(2)).await;
        let caps: Vec<u32> = c
            .query(format!(
                "SELECT slot_id FROM {p}inventory WHERE item_id = 1001"
            ))
            .await
            .unwrap();
        assert!(
            caps.len() == 1 && !(3000..=3007).contains(&caps[0]),
            "the owner still has the cap, once: {caps:?}"
        );

        // no camp: the client is gone, and logs in again
        drop(gm);
        eq_bot::time::sleep(Duration::from_secs(3)).await;
        let mut gm = eq_bot::Bot::connect(st.config()).await.expect("connect");
        gm.login("mercpath", "mercpathpw")
            .await
            .expect("login again");
        st.enter(&mut gm, "Mercpath").await;
        let merc_name = name.clone();
        gm.wait_until(
            |m| m.spawns.values().any(|s| s.info.name == merc_name),
            Duration::from_secs(20),
        )
        .await
        .expect("the merc is back after the disconnect");
        let rows: Option<u32> = c
            .query_first(format!("SELECT COUNT(*) FROM {p}mercs"))
            .await
            .unwrap();
        assert_eq!(rows, Some(1), "one merc, once");

        // the owner zones: the merc is there with it, once
        gm.zone_to(3, 0);
        gm.wait_until(
            |m| m.me.zone_id == 3 && m.zoned_in(),
            Duration::from_secs(30),
        )
        .await
        .expect("the owner zoned");
        let merc_name = name.clone();
        gm.wait_until(
            |m| m.spawns.values().any(|s| s.info.name == merc_name),
            Duration::from_secs(20),
        )
        .await
        .expect("the merc zoned with its owner");
        eq_bot::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(
            gm.with_model(|m| m.spawns.values().filter(|s| s.info.name == name).count()),
            1
        );

        // the owner dies and is back at its bind point; the merc is not lost
        let id = gm.with_model(|m| m.me.id);
        gm.target_id(id);
        gm.say("#kill");
        gm.wait_until(
            |m| m.dead.contains_key(&id) || m.me.id != id,
            Duration::from_secs(10),
        )
        .await
        .expect("the owner died");
        gm.wait_until(|m| m.zoned_in(), Duration::from_secs(30))
            .await
            .expect("the owner is back");
        eq_bot::time::sleep(Duration::from_secs(3)).await;
        let rows: Option<u32> = c
            .query_first(format!("SELECT COUNT(*) FROM {p}mercs"))
            .await
            .unwrap();
        assert_eq!(rows, Some(1), "the death keeps the merc");
        let suspended: Option<u8> = c
            .query_first(format!("SELECT IsSuspended FROM {p}mercs"))
            .await
            .unwrap();
        assert_eq!(suspended, Some(1), "suspended by the death");

        gm.send_raw(ops::OP_MercenaryDismiss, vec![]);
        let mut rows = Some(1);
        for _ in 0..50 {
            rows = c
                .query_first(format!("SELECT COUNT(*) FROM {p}mercs"))
                .await
                .unwrap();
            if rows == Some(0) {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(rows, Some(0), "dismissed");
    });
}

/// `Client::CheckCanHireMerc` (zone/merc.cpp): an owner without the price hires nothing and pays nothing.
#[test]
fn a_merc_is_not_hired_without_the_price() {
    let t = tweaks(&[
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Mercs:ChargeMercPurchaseCost', 'true')",
    ]);
    crate::common::run_with(t, |st| async move {
        let mut gm = st.new_gm("mercpoor", "Mercpoor").await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        // level 20: the price is 3100 copper, the purse holds 1000
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 20 WHERE name = 'Mercpoor'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}character_currency (id, platinum) SELECT id, 1 FROM {p}character_data WHERE name = 'Mercpoor'"
        ))
        .await
        .unwrap();
        st.enter(&mut gm, "Mercpoor").await;
        let liaison_type: u32 = c
            .query_first(format!(
                "SELECT merchant_id FROM {p}merc_merchant_entries WHERE merc_merchant_entry_id = 1"
            ))
            .await
            .unwrap()
            .expect("the liaison's npc type");
        let liaison = spawn_npc(&mut gm, liaison_type).await;
        let answers = gm.op_count(ops::OP_MercenaryHire);
        let mut body = Vec::new();
        for v in [3u32, u32::from(liaison), 0, 0] {
            body.extend_from_slice(&v.to_le_bytes());
        }
        gm.send_raw(ops::OP_MercenaryHire, body);
        assert!(
            gm.wait_op(ops::OP_MercenaryHire, answers, Duration::from_secs(10))
                .await,
            "the hire is answered"
        );
        eq_bot::time::sleep(Duration::from_secs(1)).await;
        assert!(gm.with_model(|m| {
            !m.spawns
                .values()
                .any(|s| s.info.last_name == "Mercpoor's Mercenary")
        }));
        let rows: Option<u32> = c
            .query_first(format!("SELECT COUNT(*) FROM {p}mercs"))
            .await
            .unwrap();
        assert_eq!(rows, Some(0));
        let platinum: Option<u32> = c
            .query_first(format!(
                "SELECT platinum FROM {p}character_currency WHERE id = (SELECT id FROM {p}character_data WHERE name = 'Mercpoor')"
            ))
            .await
            .unwrap();
        assert_eq!(platinum, Some(1));
    });
}
