//! What a player pays for a mercenary and what is left of it: the hire price and the upkeep are taken and saved
//! (`Client::UpdateMercTimer`, zone/merc.cpp; `Handle_OP_MercenaryHire`), the merc is back after its owner is
//! dropped without a camp and after its owner dies (`Client::SpawnMercOnZone`), and a dismissal ends it. Skips
//! without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use crate::merc_common::{hire_prepared, tweaks};
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

#[test]
fn a_merc_is_paid_for_survives_a_disconnect_and_a_death_and_is_dismissed() {
    let t = tweaks(&[
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES \
         (1, 'Mercs:ChargeMercPurchaseCost', 'true'), (1, 'Mercs:ChargeMercUpkeepCost', 'true'), \
         (1, 'Mercs:UpkeepIntervalMS', '4000')",
    ]);
    crate::common::run_with(t, |st| async move {
        let (gm, _, name) = hire_prepared(
            &st,
            "mercpath",
            "Mercpath",
            3,
            20,
            &["REPLACE INTO {p}character_currency (id, platinum) VALUES ({id}, 100)"],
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
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(saved, 96_900, "the hire price is saved");
        tokio::time::sleep(Duration::from_millis(5_000)).await;
        let later: u64 = c.query_first(&purse).await.unwrap().unwrap();
        assert!(
            later < saved && (saved - later) % 3_100 == 0,
            "the upkeep is taken and saved: {saved} then {later}"
        );

        // no camp: the client is gone, and logs in again
        drop(gm);
        tokio::time::sleep(Duration::from_secs(3)).await;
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
        tokio::time::sleep(Duration::from_secs(3)).await;
        let rows: Option<u32> = c
            .query_first(format!("SELECT COUNT(*) FROM {p}mercs"))
            .await
            .unwrap();
        assert_eq!(rows, Some(1), "the death keeps the merc");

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
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(rows, Some(0), "dismissed");
    });
}
