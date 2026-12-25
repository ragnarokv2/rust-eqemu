//! More quest events, raised by what GM bots do: a merchant window (open, buy, sell), a task assigned and
//! updated to the end (`#task`), a popup the script shows and the bot answers, a corpse looted, a group joined
//! (two bots), a box the player walks out of and into (`eq.add_area`, `eq.set_proximity`),
//! and the events a zone controller NPC gets for what happens to the others (spawn, death, loot). Global
//! player and NPC scripts written into the stack's quest directory (the zone's watcher loads them) leave a data
//! bucket behind for each event; the scenario waits for every bucket. Runs a real stack (scratch tables) with
//! bots speaking the RoF2 wire; skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_bot::Bot;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_connect(e)
  eq.add_area(1, 0, e.self:GetX() - 20, e.self:GetX() + 20, e.self:GetY() - 20, e.self:GetY() + 20, -2000, 2000)
end
function event_enter_area(e) eq.set_data("g7b:p:enter_area", "1") end
function event_leave_area(e) eq.set_data("g7b:p:leave_area", "1") end
function event_merchant_open(e) eq.set_data("g7b:p:merchant_open", "1") end
function event_merchant_presell(e) eq.set_data("g7b:p:merchant_presell", "1") end
function event_merchant_buy(e) eq.set_data("g7b:p:merchant_buy", "1") end
function event_merchant_sell(e) eq.set_data("g7b:p:merchant_sell", "1") end
function event_task_accepted(e) eq.set_data("g7b:p:task_accepted", "1") end
function event_task_before_update(e) eq.set_data("g7b:p:task_before_update", "1") end
function event_task_update(e) eq.set_data("g7b:p:task_update", "1") end
function event_task_stage_complete(e) eq.set_data("g7b:p:task_stage_complete", "1") end
function event_task_complete(e) eq.set_data("g7b:p:task_complete", "1") end
function event_loot(e) eq.set_data("g7b:p:loot", "1") end
function event_group_change(e) eq.set_data("g7b:p:group_change", "1") end
function event_popup_response(e) eq.set_data("g7b:p:popup_response", "1") end
function event_command(e)
  e.self:Popup("g7b", "a popup", 7001)
end
"#;

const NPC: &str = r#"
function event_spawn(e)
  eq.set_proximity(e.self:GetX() - 15, e.self:GetX() + 15, e.self:GetY() - 15, e.self:GetY() + 15)
end
function event_enter(e) eq.set_data("g7b:n:enter", "1") end
function event_exit(e) eq.set_data("g7b:n:exit", "1") end
"#;

/// The script of the zone controller (NPC type 10, which the zone spawns itself) hears what happens to the others.
const CONTROLLER: &str = r#"
function event_spawn_zone(e) eq.set_data("g7b:z:spawn_zone", "1") end
function event_death_zone(e) eq.set_data("g7b:z:death_zone", "1") end
function event_loot_zone(e) eq.set_data("g7b:z:loot_zone", "1") end
"#;

const EXPECTED: &[&str] = &[
    "g7b:p:enter_area",
    "g7b:p:leave_area",
    "g7b:p:merchant_open",
    "g7b:p:merchant_buy",
    "g7b:p:merchant_sell",
    "g7b:p:task_accepted",
    "g7b:p:task_before_update",
    "g7b:p:task_update",
    "g7b:p:task_stage_complete",
    "g7b:p:task_complete",
    "g7b:p:loot",
    "g7b:p:group_change",
    "g7b:p:popup_response",
    "g7b:n:enter",
    "g7b:n:exit",
    "g7b:z:spawn_zone",
    "g7b:z:death_zone",
    "g7b:z:loot_zone",
];

fn tweaks() -> Vec<String> {
    vec![
        // upstream's default (the rule set this runs against may have it off)
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Zone:UseZoneController', 'true')"
            .to_string(),
        // a merchant with a ration and a flask (items copied from the real table, tradeable)
        "INSERT INTO {p}merchantlist (merchantid, slot, item, faction_required, level_required, alt_currency_cost, classes_required) VALUES \
         (1900011, 1, 1425, 0, 0, 0, 65535), (1900011, 2, 3646, 0, 0, 0, 65535)"
            .to_string(),
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1425, 3646, 13071)".to_string(),
        format!("UPDATE {{p}}items SET {TRADEABLE} WHERE id IN (1425, 3646)"),
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, merchant_id) VALUES \
         (1900011, 'Merchant_G7b', 20, 1, 41, 100, 0, 1, 1900011), \
         (10, 'Zone_Controller', 1, 127, 1, 100, 0, 11, 0)"
            .to_string(),
        // a rat that always carries a ration
        "INSERT INTO {p}loottable (id, name, mincash, maxcash, avgcoin) VALUES (1900012, 'g7b looter', 0, 0, 0)".to_string(),
        "INSERT INTO {p}loottable_entries (loottable_id, lootdrop_id, multiplier, droplimit, mindrop, probability) VALUES (1900012, 1900012, 1, 0, 0, 100)".to_string(),
        "INSERT INTO {p}lootdrop (id, name) VALUES (1900012, 'g7b looter drop')".to_string(),
        "INSERT INTO {p}lootdrop_entries (lootdrop_id, item_id, item_charges, equip_item, chance, multiplier) VALUES (1900012, 1425, 1, 0, 100, 1)".to_string(),
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, loottable_id) VALUES (1900012, 'Looter_G7b', 2, 1, 1, 300, 0, 1, 1900012)".to_string(),
        // a task of two steps: the GM completes the first by hand, looting the ration does the second
        "INSERT INTO {p}tasks (id, type, duration, duration_code, title, description, reward_text, reward_id_list, cash_reward, exp_reward, reward_method, min_level, max_level, min_players, max_players, repeatable, enabled) \
         VALUES (9101, 2, 0, 0, 'G7b Errand', 'Two steps', 'Thanks', '', 0, 0, 0, 0, 0, 1, 1, 1, 1)"
            .to_string(),
        "INSERT INTO {p}task_activities (taskid, activityid, req_activity_id, step, activitytype, target_name, goalmethod, goalcount, npc_match_list, item_id_list, optional, min_x, min_y, min_z, max_x, max_y, max_z) VALUES \
         (9101, 0, -1, 0, 100, 'first', 0, 1, '', '', 0, 0, 0, 0, 0, 0, 0), \
         (9101, 1, 0, 1, 3, 'second', 0, 1, '', '1425', 0, 0, 0, 0, 0, 0, 0)"
            .to_string(),
    ]
}

/// A GM whose account has `status` (the stack's `new_gm` makes 250).
async fn gm_with_status(st: &Stack, user: &str, name: &str, status: u32) -> Bot {
    let gm = st.new_gm(user, name).await;
    let p = st.prefix.clone();
    st.conn()
        .await
        .query_drop(format!(
            "UPDATE {p}account SET status = {status} WHERE id = (SELECT account_id FROM {p}character_data WHERE name = '{name}')"
        ))
        .await
        .unwrap();
    drop(gm);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut bot = Bot::connect(st.config()).await.expect("connect");
    bot.login(user, &format!("{user}pw")).await.expect("login");
    bot
}

/// Spawn an NPC of the type, wait for it and target it; returns its entity id.
async fn spawn_and_target(gm: &Bot, ty: u32) -> u16 {
    let known: std::collections::HashSet<u16> =
        gm.with_model(|m| m.spawns.keys().copied().collect());
    gm.say(&format!("#npctypespawn {ty}"));
    gm.wait_until(
        |m| m.spawns.keys().any(|k| !known.contains(k)),
        Duration::from_secs(10),
    )
    .await
    .expect("the NPC spawns");
    let id = gm.with_model(|m| {
        m.spawns
            .keys()
            .copied()
            .find(|k| !known.contains(k))
            .unwrap()
    });
    gm.target_id(id);
    tokio::time::sleep(Duration::from_millis(800)).await;
    id
}

#[test]
fn group7b_more_quest_events_of_gm_sessions() {
    // the zone's own controller NPC (type 10) reads its script when the zone boots: it is there first
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    std::fs::write(global.join("zone_controller.lua"), CONTROLLER).unwrap();
    run_with(tweaks(), |st| async move {
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        std::fs::write(global.join("global_npc.lua"), NPC).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;

        let p = st.prefix.clone();
        let mut gm = gm_with_status(&st, "questgmc", "Questgmc", 255).await;
        {
            let mut c = st.conn().await;
            c.query_drop(format!(
                "UPDATE {p}character_data SET level = 10 WHERE name = 'Questgmc'"
            ))
            .await
            .unwrap();
            c.query_drop(format!(
                "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = 'Questgmc')"
            ))
            .await
            .unwrap();
            c.query_drop(format!(
                "REPLACE INTO {p}character_currency (id, platinum) SELECT id, 50 FROM {p}character_data WHERE name = 'Questgmc'"
            ))
            .await
            .unwrap();
        }
        st.enter(&mut gm, "Questgmc").await;
        let pause = |ms| tokio::time::sleep(Duration::from_millis(ms));
        let me = gm.with_model(|m| m.me.id);

        // the merchant window
        let merchant = spawn_and_target(&gm, 1900011).await;
        let since = gm.op_count(ops::OP_ShopRequest);
        gm.open_shop(u32::from(merchant));
        assert!(
            gm.wait_op(ops::OP_ShopRequest, since, Duration::from_secs(5))
                .await,
            "the merchant window opens"
        );
        let since = gm.op_count(ops::OP_ShopPlayerBuy);
        gm.buy_item(u32::from(merchant), 1);
        assert!(
            gm.wait_op(ops::OP_ShopPlayerBuy, since, Duration::from_secs(5))
                .await,
            "the purchase is answered"
        );
        let since = gm.op_count(ops::OP_ShopPlayerSell);
        gm.sell_item(u32::from(merchant), 23);
        assert!(
            gm.wait_op(ops::OP_ShopPlayerSell, since, Duration::from_secs(5))
                .await,
            "the sale is answered"
        );
        gm.close_shop();
        pause(500).await;

        // the task: assigned, first step (a command raises no task_before_update; the loot below does)
        for cmd in ["#task assign 9101", "#task update 9101 0"] {
            gm.say(cmd);
            pause(1500).await;
        }

        // the popup the script shows for an unknown command, and the answer of the client
        gm.say("#g7bnosuchcommand");
        pause(1500).await;
        let mut resp = Vec::new();
        resp.extend(0u32.to_le_bytes());
        resp.extend(7001u32.to_le_bytes());
        gm.send_raw(ops::OP_PopupResponse, resp);
        pause(500).await;

        // NPC with an item: a combat ability on it, then it dies and is looted
        let a = spawn_and_target(&gm, 1900012).await;
        gm.target_id(a);
        pause(500).await;
        let deaths = gm.op_count(ops::OP_Death);
        gm.say("#damage 99999");
        assert!(
            gm.wait_op(ops::OP_Death, deaths, Duration::from_secs(10))
                .await,
            "the NPC dies"
        );
        let corpse = a;
        let since = gm.op_count(ops::OP_ItemPacket);
        gm.loot_request(u32::from(corpse));
        gm.wait_op(ops::OP_ItemPacket, since, Duration::from_secs(5))
            .await;
        let took = gm.op_count(ops::OP_LootItem);
        gm.loot_item(u32::from(corpse), 23);
        gm.wait_op(ops::OP_LootItem, took, Duration::from_secs(3))
            .await;
        gm.end_loot(u32::from(corpse));
        pause(500).await;

        // a second bot joins the GM's group
        let mut mate = st.new_character("grpmate", "Grpmate").await;
        st.enter(&mut mate, "Grpmate").await;
        let mut ev_mate = mate.events();
        gm.group_invite("Grpmate");
        ev_mate
            .wait_for(
                |e| matches!(e, eq_bot::Event::GroupInvite { .. }),
                Duration::from_secs(5),
            )
            .await
            .expect("group invite");
        mate.group_accept("Questgmc");
        pause(1500).await;

        // out of the area and the proximity of the merchant and back in
        let (x, y, z) = gm.with_model(|m| (m.me.x, m.me.y, m.me.z));
        gm.move_to_and_wait(x + 120.0, y, z, Duration::from_secs(30))
            .await
            .ok();
        pause(1000).await;
        gm.move_to_and_wait(x, y, z, Duration::from_secs(30))
            .await
            .ok();
        let _ = me;

        let mut missing: Vec<&str> = EXPECTED.to_vec();
        let mut c = st.conn().await;
        for _ in 0..100 {
            let have: Vec<String> = c
                .query(format!(
                    "SELECT `key` FROM {p}data_buckets WHERE `key` LIKE '%g7b:%'"
                ))
                .await
                .unwrap();
            missing = EXPECTED
                .iter()
                .copied()
                .filter(|e| !have.iter().any(|k| k.contains(e)))
                .collect();
            if missing.is_empty() {
                break;
            }
            pause(300).await;
        }
        let texts = gm.with_model(|m| m.texts.clone());
        assert!(
            missing.is_empty(),
            "events never raised: {missing:?}\ntexts: {texts:?}"
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
        let _ = std::fs::remove_file(global.join("zone_controller.lua"));
    });
}
