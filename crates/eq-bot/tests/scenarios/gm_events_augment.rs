//! The augment events: a bot puts the augment 33045 (on its cursor) into the Cloth Cap 1001 (in its inventory)
//! and takes it out again (OP_AugmentItem, AugmentItem_Struct: item slot, augment index, solvent slot, action).
//! The cap's script records EVENT_AUGMENT_ITEM and EVENT_UNAUGMENT_ITEM, the augment's script
//! EVENT_AUGMENT_INSERT and EVENT_AUGMENT_REMOVE, the player's EVENT_AUGMENT_INSERT_CLIENT and
//! EVENT_AUGMENT_REMOVE_CLIENT (zone/lua_parser_events.cpp: handle_item_augment, handle_item_augment_insert,
//! handle_player_augment_insert: `e.item_id`, `e.augment_index`...). Runs a real stack (scratch tables);
//! skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const CAP: &str = r#"
function event_augment_item(e) eq.set_data("g7a:augment_item", e.aug:GetID() .. " " .. e.slot_id) end
function event_unaugment_item(e) eq.set_data("g7a:unaugment_item", e.aug:GetID() .. " " .. e.slot_id) end
"#;

const AUGMENT: &str = r#"
function event_augment_insert(e) eq.set_data("g7a:augment_insert", e.item:GetID() .. " " .. e.slot_id) end
function event_augment_remove(e) eq.set_data("g7a:augment_remove", e.item:GetID() .. " " .. e.slot_id) end
"#;

const PLAYER: &str = r#"
function event_augment_insert_client(e) eq.set_data("g7a:augment_insert_client", e.item_id .. " " .. e.augment_id .. " " .. e.augment_slot) end
function event_augment_remove_client(e) eq.set_data("g7a:augment_remove_client", e.item_id .. " " .. e.augment_id .. " " .. e.augment_slot) end
"#;

/// RoF2 AugmentItem_Struct (40 bytes): dest instance id, container index, container slot (an InventorySlot_Struct:
/// type, unknown, slot, sub index, aug index, unknown), augment index, augment (solvent) slot, action.
fn augment(item_slot: i16, aug_index: u32, action: i32) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [0u32, 0] {
        b.extend(v.to_le_bytes());
    }
    for v in [0i16, 0, item_slot, -1, -1, 0] {
        b.extend(v.to_le_bytes());
    }
    b.extend(aug_index.to_le_bytes());
    // no solvent: an invalid slot
    for v in [-1i16, 0, -1, -1, -1, 0] {
        b.extend(v.to_le_bytes());
    }
    b.extend(action.to_le_bytes());
    b
}

#[test]
fn group7_augment_events() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1001, 33045)".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        let items = global.join("items");
        std::fs::create_dir_all(&items).unwrap();
        std::fs::write(items.join("1001.lua"), CAP).unwrap();
        std::fs::write(items.join("33045.lua"), AUGMENT).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let name = "Augevbot";
        let mut bot = st.new_character("augevbot", name).await;
        give(&st, name, 23, 1001, 1).await;
        give(&st, name, 33, 33045, 1).await;
        st.enter(&mut bot, name).await;
        bot.send_raw(ops::OP_AugmentItem, augment(23, 0, 0));
        eq_bot::time::sleep(Duration::from_secs(2)).await;
        bot.send_raw(ops::OP_AugmentItem, augment(23, 0, 1));

        let p = st.prefix.clone();
        let mut c = st.conn().await;
        for (key, want) in [
            ("g7a:augment_item", "33045 0"),
            ("g7a:augment_insert", "1001 0"),
            ("g7a:augment_insert_client", "1001 33045 0"),
            ("g7a:unaugment_item", "33045 0"),
            ("g7a:augment_remove", "1001 0"),
            ("g7a:augment_remove_client", "1001 33045 0"),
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
        let _ = std::fs::remove_file(items.join("1001.lua"));
        let _ = std::fs::remove_file(items.join("33045.lua"));
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
