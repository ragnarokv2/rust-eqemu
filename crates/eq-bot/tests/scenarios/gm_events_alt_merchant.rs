//! EVENT_ALT_CURRENCY_MERCHANT_BUY and _SELL: a bot buys Journeyman's Boots (2300) for 5 of currency 90 from an
//! alternate currency merchant (class 70) and sells them back. The player script records what upstream passes
//! (zone/lua_parser_events.cpp: handle_player_alt_currency_merchant: `currency_id`, `npc_id`, `merchant_id`,
//! `item_id`, `item_cost`). Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_alt_currency_merchant_buy(e)
  eq.set_data("g7q:buy", e.currency_id .. " " .. e.merchant_id .. " " .. e.item_id .. " " .. e.item_cost)
end
function event_alt_currency_merchant_sell(e)
  eq.set_data("g7q:sell", e.currency_id .. " " .. e.merchant_id .. " " .. e.item_id)
end
"#;

#[test]
fn group7_alt_currency_merchant_events() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1425, 2300)".to_string(),
        // bought into the general slots the bot reads, not worn
        "UPDATE {p}items SET slots = 0 WHERE id = 2300".to_string(),
        "INSERT INTO {p}alternate_currency (id, item_id) VALUES (90, 1425)".to_string(),
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, merchant_id, alt_currency_id) \
         VALUES (1900072, 'Alt_Merchant_Ev', 50, 1, 70, 100, 0, 1, 1900072, 90)"
            .to_string(),
        "INSERT INTO {p}merchantlist (merchantid, slot, item, alt_currency_cost, probability) VALUES (1900072, 1, 2300, 5, 100)"
            .to_string(),
        "INSERT INTO {p}spawngroup (id, name) VALUES (1900072, 'g7q1900072')".to_string(),
        "INSERT INTO {p}spawnentry (spawngroupID, npcID, chance) VALUES (1900072, 1900072, 100)".to_string(),
        "INSERT INTO {p}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT 1900072, 1900072, '{short}', 0, x + 3, y, z, 0, 10, 0 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Merchant:EnableAltCurrencySell', 'true')"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let name = "Altevbot";
        let mut bot = st.new_character("altevbot", name).await;
        let p = st.prefix.clone();
        st.conn()
            .await
            .query_drop(format!(
                "INSERT INTO {p}character_alt_currency (char_id, currency_id, amount) SELECT id, 90, 20 FROM {p}character_data WHERE name = '{name}'"
            ))
            .await
            .unwrap();
        st.enter(&mut bot, name).await;
        let t = Duration::from_secs(5);
        bot.wait_until(
            |m| {
                m.spawns
                    .values()
                    .any(|s| s.info.name.contains("Alt_Merchant"))
            },
            Duration::from_secs(15),
        )
        .await
        .expect("the merchant spawns");
        let (npc, x, y, z) = bot.with_model(|m| {
            let s = m
                .spawns
                .values()
                .find(|s| s.info.name.contains("Alt_Merchant"))
                .unwrap();
            (s.info.id, s.info.x, s.info.y, s.info.z)
        });
        bot.move_to_and_wait(x - 2.0, y, z, Duration::from_secs(10))
            .await
            .expect("walk to the merchant");
        let since = bot.op_count(ops::OP_AltCurrencyMerchantReply);
        bot.send_raw(
            ops::OP_AltCurrencyMerchantRequest,
            npc.to_le_bytes().to_vec(),
        );
        assert!(
            bot.wait_op(ops::OP_AltCurrencyMerchantReply, since, t)
                .await
        );
        // AltCurrencyPurchaseItem_Struct {merchant_entity_id, item_id, unknown}
        let mut buy = npc.to_le_bytes().to_vec();
        buy.extend(2300u32.to_le_bytes());
        buy.extend(0u32.to_le_bytes());
        bot.send_raw(ops::OP_AltCurrencyPurchase, buy);
        bot.wait_until(|m| m.inv.values().any(|i| *i == 2300), t)
            .await
            .expect("the boots are in the inventory");
        let slot = bot.item_slot(2300).unwrap();
        // RoF2 AltCurrencySellItem_Struct {merchant_entity_id, inventory_slot (typeless, 8 bytes), charges, cost}
        let mut sell = npc.to_le_bytes().to_vec();
        for v in [slot, -1, -1, 0] {
            sell.extend(v.to_le_bytes());
        }
        sell.extend(1u32.to_le_bytes());
        sell.extend(0u32.to_le_bytes());
        bot.send_raw(ops::OP_AltCurrencySell, sell);

        let mut c = st.conn().await;
        for key in ["g7q:buy", "g7q:sell"] {
            let q =
                format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%{key}' LIMIT 1");
            let mut v: Option<String> = None;
            for _ in 0..50 {
                v = c.query_first(q.clone()).await.unwrap();
                if v.is_some() {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(200)).await;
            }
            let v = v.unwrap_or_else(|| panic!("no bucket {key}"));
            let want = if key == "g7q:buy" {
                "90 1900072 2300 5"
            } else {
                "90 1900072 2300"
            };
            assert_eq!(v, want, "{key}");
        }
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
