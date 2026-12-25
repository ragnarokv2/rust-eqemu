//! EVENT_ITEM_CLICK, EVENT_ITEM_CLICK_CAST and their `_CLIENT` twins: a bot right-clicks a Potion of Escape
//! in its inventory (OP_ItemVerifyRequest). The item's script (`global/items/7883.lua`) and the player script
//! record what upstream passes (zone/lua_parser_events.cpp: handle_item_click and handle_player_item_click:
//! `e.slot_id`; the player's also `item_id`, `item_name`, `spell_id`). Runs a real stack (scratch tables);
//! skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const ITEM: &str = r#"
function event_item_click(e) eq.set_data("g7c:item_click", e.slot_id) end
function event_item_click_cast(e) eq.set_data("g7c:item_click_cast", e.slot_id) end
"#;

const PLAYER: &str = r#"
function event_item_click_client(e) eq.set_data("g7c:item_click_client", e.slot_id .. " " .. e.item_id .. " " .. e.spell_id) end
function event_item_click_cast_client(e) eq.set_data("g7c:item_click_cast_client", e.slot_id .. " " .. e.item_id) end
"#;

#[test]
fn group7_item_click_events() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 7883".to_string(),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 1322".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        let items = global.join("items");
        std::fs::create_dir_all(&items).unwrap();
        std::fs::write(items.join("7883.lua"), ITEM).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let name = "Clickevbot";
        let mut bot = st.new_character("clickevbot", name).await;
        give(&st, name, 23, 7883, 1).await;
        st.enter(&mut bot, name).await;
        // ItemVerifyRequest_Struct (RoF2): InventorySlot_Struct {type, unknown, slot, sub, aug, unknown}, target
        let mut b = Vec::new();
        for v in [0i16, 0, 23, -1, -1, 0] {
            b.extend(v.to_le_bytes());
        }
        b.extend(0u32.to_le_bytes());
        bot.send_raw(ops::OP_ItemVerifyRequest, b);

        let p = st.prefix.clone();
        let mut c = st.conn().await;
        for (key, want) in [
            ("g7c:item_click", "23"),
            ("g7c:item_click_cast", "23"),
            ("g7c:item_click_client", "23 7883 1322"),
            ("g7c:item_click_cast_client", "23 7883"),
        ] {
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
            assert_eq!(v.as_deref(), Some(want), "{key}");
        }
        let _ = std::fs::remove_file(items.join("7883.lua"));
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
