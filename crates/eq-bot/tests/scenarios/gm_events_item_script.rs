//! Quest events of an item's own script (`global/items/<item id>.lua`): a GM bot summons a cap, wears it,
//! takes it off, drops it on the ground and destroys a second one on the cursor. The item script records
//! each event's arguments (zone/lua_parser_events.cpp: handle_item_equip, handle_item_unequip,
//! handle_item_drop, handle_item_destroy: `e.self` the item, `e.owner` the client, `e.slot_id` the slot of
//! the first two). Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const ITEM: &str = r#"
function event_equip_item(e) eq.set_data("g7i:equip_item", e.owner:GetName() .. " " .. e.self:GetID() .. " " .. e.slot_id) end
function event_unequip_item(e) eq.set_data("g7i:unequip_item", e.owner:GetName() .. " " .. e.self:GetID() .. " " .. e.slot_id) end
function event_drop_item(e) eq.set_data("g7i:drop_item", e.owner:GetName() .. " " .. e.self:GetID()) end
function event_item_enter_zone(e) eq.set_data("g7i:item_enter_zone", e.owner:GetName() .. " " .. e.self:GetID()) end
function event_destroy_item(e) eq.set_data("g7i:destroy_item", e.owner:GetName() .. " " .. e.self:GetID()) end
"#;

/// The script a scaling item uses: its charm file's name.
const SCALER: &str = r#"
function event_scale_calc(e) eq.set_data("g7i:scale_calc", e.owner:GetName() .. " " .. e.self:GetID()) end
"#;

const PLAYER: &str = r#"
function event_player_pickup(e) eq.set_data("g7i:player_pickup", e.item:GetID()) end
function event_drop_item_client(e) eq.set_data("g7i:drop_item_client", e.item_id .. " " .. e.slot_id) end
"#;

#[test]
fn group7_item_script_events() {
    run_with(
        // Dagger of the White Rose: a scaling item (it has a charm file)
        vec!["INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1359".to_string()],
        |st| async move {
            let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
            let items = qdir.join("quests").join("global").join("items");
            std::fs::create_dir_all(&items).unwrap();
            std::fs::write(items.join("1001.lua"), ITEM).unwrap();
            std::fs::write(items.join("CHRMProgression.lua"), SCALER).unwrap();
            let player = qdir.join("quests").join("global").join("global_player.lua");
            std::fs::write(&player, PLAYER).unwrap();
            eq_bot::time::sleep(Duration::from_millis(3000)).await;

            let mut gm = st.new_gm("itemscriptgm", "Itemscriptgm").await;
            // a cap in the bags when the character zones in: EVENT_ITEM_ENTER_ZONE of its script
            give(&st, "Itemscriptgm", 24, 1001, 1).await;
            give(&st, "Itemscriptgm", 25, 1359, 1).await;
            st.enter(&mut gm, "Itemscriptgm").await;
            let pause = |ms| eq_bot::time::sleep(Duration::from_millis(ms));
            gm.say("#summonitem 1001");
            pause(1500).await;
            gm.move_item((0, 33), (0, 2), 0); // to the head
            pause(1000).await;
            gm.move_item((0, 2), (0, 33), 0); // and back to the cursor
            pause(1000).await;
            let known: std::collections::HashSet<u32> =
                gm.with_model(|m| m.objects.keys().copied().collect());
            gm.send_raw(ops::OP_GroundSpawn, vec![]); // the cursor item onto the ground (OP_GroundSpawn)
            gm.wait_until(
                |m| m.objects.keys().any(|k| !known.contains(k)),
                Duration::from_secs(5),
            )
            .await
            .expect("the dropped item is an object");
            let dropped = gm
                .with_model(|m| {
                    m.objects
                        .values()
                        .find(|o| !known.contains(&o.drop_id))
                        .map(|o| o.drop_id)
                })
                .unwrap();
            // picked up again: EVENT_PLAYER_PICKUP of the player script (the item on the cursor)
            gm.click_object(dropped);
            pause(1500).await;
            gm.move_item((0, 33), (0, -1), 0); // the picked up cap to nowhere (its own destroy event)
            pause(1000).await;
            gm.say("#summonitem 1001");
            pause(1000).await;
            gm.move_item((0, 33), (0, -1), 0); // the cursor item to nowhere: destroyed

            let p = st.prefix.clone();
            let mut c = st.conn().await;
            for (ev, want) in [
                ("equip_item", "Itemscriptgm 1001 2"),
                ("unequip_item", "Itemscriptgm 1001 2"),
                ("drop_item", "Itemscriptgm 1001"),
                ("drop_item_client", "1001 33"),
                ("player_pickup", "1001"),
                ("item_enter_zone", "Itemscriptgm 1001"),
                ("scale_calc", "Itemscriptgm 1359"),
                ("destroy_item", "Itemscriptgm 1001"),
            ] {
                let q = format!(
                    "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7i:{ev}' LIMIT 1"
                );
                let mut v: Option<String> = None;
                for _ in 0..50 {
                    v = c.query_first(q.clone()).await.unwrap();
                    if v.is_some() {
                        break;
                    }
                    pause(200).await;
                }
                assert_eq!(v.as_deref(), Some(want), "{ev}");
            }
            let _ = std::fs::remove_file(items.join("1001.lua"));
            let _ = std::fs::remove_file(items.join("CHRMProgression.lua"));
            let _ = std::fs::remove_file(&player);
        },
    );
}
