//! `Client:Kick()`, `Client:WorldKick()`, `Client:Disconnect()` and `Client:ShowZoneShardMenu()` (lua_client.cpp,
//! gate G7; client.cpp:3323 Kick, 3329 WorldKick sends OP_GMKick to the client then kicks, client.h:486 Disconnect,
//! client.cpp:12952 ShowZoneShardMenu). Three characters are kicked by their own scripts while an observer watches the
//! zone: the observer sees each one leave, and the world-kicked one is told with an OP_GMKick. A zone with
//! `shard_at_player_count` set answers the shard menu with its "Available Zone Shards:" line and the one
//! shard of this zone with its player count; with the column 0 the menu says nothing (not run: the harness zone is
//! booted from the scratch table). Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

async fn wait_key(c: &mut mysql_async::Conn, p: &str, key: &str) -> HashMap<String, String> {
    let mut have: HashMap<String, String> = HashMap::new();
    for _ in 0..100 {
        let rows: Vec<(String, String)> = c
            .query(format!(
                "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
            ))
            .await
            .unwrap();
        have = rows
            .into_iter()
            .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v))
            .collect();
        if have.contains_key(key) {
            break;
        }
        eq_bot::time::sleep(Duration::from_millis(300)).await;
    }
    assert!(have.contains_key(key), "{key} never answered");
    have
}

#[test]
fn group7c_client_kicks() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        // each character kicks itself when its own name says so: the observer says nothing
        let script = r#"function event_command(e)
  local me = e.self
  if e.command == 'g7ck' then
    me:Kick()
  elseif e.command == 'g7cw' then
    me:WorldKick()
  elseif e.command == 'g7cd' then
    me:Disconnect()
  end
  eq.set_data('g7c:done' .. e.command, '1')
end
"#;
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut watcher = st.new_character("kickwatch", "Kickwatch").await;
        st.enter(&mut watcher, "Kickwatch").await;
        let mut bad: Vec<String> = Vec::new();
        for (user, name, cmd) in [
            ("kickone", "Kickone", "g7ck"),
            ("kicktwo", "Kicktwo", "g7cw"),
            ("kickthree", "Kickthree", "g7cd"),
        ] {
            let mut victim = st.new_character(user, name).await;
            st.enter(&mut victim, name).await;
            eq_bot::time::sleep(Duration::from_millis(2500)).await;
            let seen = |w: &eq_bot::Bot| {
                w.with_model(|m| m.spawns.values().any(|s| s.info.name.starts_with(name)))
            };
            if !seen(&watcher) {
                bad.push(format!("{name} never showed to the observer"));
            }
            let gm_kicks = victim.op_count(eq_rof2::ops::OP_GMKick);
            victim.say(&format!("#{cmd}"));
            wait_key(&mut c, &p, &format!("done{cmd}")).await;
            let mut gone = false;
            for _ in 0..60 {
                if !seen(&watcher) {
                    gone = true;
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(500)).await;
            }
            if !gone {
                bad.push(format!("{name} ({cmd}) is still in the zone"));
            }
            // only WorldKick tells the client first
            let told = victim.op_count(eq_rof2::ops::OP_GMKick) > gm_kicks;
            if told != (cmd == "g7cw") {
                bad.push(format!("{name} ({cmd}): OP_GMKick sent {told}"));
            }
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}

#[test]
fn group7c_client_zone_shard_menu() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks = vec!["UPDATE {p}zone SET shard_at_player_count = 100".to_string()];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let script = r#"function event_command(e)
  e.self:ShowZoneShardMenu()
  eq.set_data('g7c:doneg7cs', '1')
end
"#;
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("menubot", "Menubot").await;
        st.enter(&mut bot, "Menubot").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        bot.say("#g7cs");
        wait_key(&mut c, &p, "doneg7cs").await;
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        let texts = bot.with_model(|m| m.texts.clone());
        let mut bad: Vec<String> = Vec::new();
        if !texts.iter().any(|x| x.contains("Available Zone Shards:")) {
            bad.push(format!("no 'Available Zone Shards:' line in {texts:?}"));
        }
        // the one shard is this zone, instance 0, with the players that logged in lately, marked as ours
        if !texts.iter().any(|x| {
            x.contains("#1 ") && x.contains(" (0) [1/100] players") && x.contains("(Yours)")
        }) {
            bad.push(format!("no shard line [1/100] (Yours) in {texts:?}"));
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}

/// `Client:SendToInstance(type, zone, version, x, y, z, heading, identifier, duration)` (client.cpp:10932): a solo
/// instance of the zone is made, its id kept in the data bucket `solo_<name>_<identifier>_<zone>`, the character is
/// assigned to it and moved there. Alone in its scenario: the harness has one spare zone process for one instance.
#[test]
fn group7c_client_send_to_instance() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let short: String = c
            .query_first(format!(
                "SELECT short_name FROM {p}zone WHERE zoneidnumber = 45 LIMIT 1"
            ))
            .await
            .unwrap()
            .expect("the zone 45");
        let script = format!(
            r#"function event_command(e)
  e.self:SendToInstance('solo', '{short}', 0, 0, 0, 0, 0, 'g7c', 3600)
  eq.set_data('g7c:doneg7ci', '1')
end
"#
        );
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("instbot", "Instbot").await;
        st.enter(&mut bot, "Instbot").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        let zoned = bot.op_count(eq_rof2::ops::OP_RequestClientZoneChange);
        bot.say("#g7ci");
        wait_key(&mut c, &p, "doneg7ci").await;
        let mut moved = false;
        for _ in 0..60 {
            if bot.op_count(eq_rof2::ops::OP_RequestClientZoneChange) > zoned {
                moved = true;
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(500)).await;
        }
        let mut bad: Vec<String> = Vec::new();
        if !moved {
            bad.push("no zone change request arrived".into());
        }
        let inst: Option<u32> = c
            .query_first(format!(
                "SELECT i.id FROM {p}instance_list i JOIN {p}instance_list_player ip ON ip.id = i.id WHERE i.zone = 45 AND ip.charid = (SELECT id FROM {p}character_data WHERE name = 'Instbot')"
            ))
            .await
            .unwrap();
        if inst.is_none() {
            bad.push("no solo instance of zone 45 assigned to the character".into());
        }
        let bucket: Option<String> = c
            .query_first(format!(
                "SELECT value FROM {p}data_buckets WHERE `key` = 'solo_Instbot_g7c_{short}'"
            ))
            .await
            .unwrap();
        if bucket != inst.map(|i| i.to_string()) {
            bad.push(format!("bucket {bucket:?} instance {inst:?}"));
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}

/// `Client:SendToGuildHall()` (client.cpp:9875): an instance of the zone `guildhall` is made (kept in the data bucket
/// `guild-hall-instance-<guild id>`), the character is assigned to it and moved there. Alone in its scenario like
/// `SendToInstance`: the harness has one spare zone process for one instance.
#[test]
fn group7c_client_send_to_guild_hall() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let zone: u32 = c
            .query_first(format!(
                "SELECT zoneidnumber FROM {p}zone WHERE short_name = 'guildhall' LIMIT 1"
            ))
            .await
            .unwrap()
            .expect("the zone guildhall");
        let script = r#"function event_command(e)
  e.self:SendToGuildHall()
  eq.set_data('g7c:doneg7cg', '1')
end
"#;
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("hallbot", "Hallbot").await;
        st.enter(&mut bot, "Hallbot").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        let zoned = bot.op_count(eq_rof2::ops::OP_RequestClientZoneChange);
        bot.say("#g7cg");
        wait_key(&mut c, &p, "doneg7cg").await;
        let mut moved = false;
        for _ in 0..60 {
            if bot.op_count(eq_rof2::ops::OP_RequestClientZoneChange) > zoned {
                moved = true;
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(500)).await;
        }
        let mut bad: Vec<String> = Vec::new();
        if !moved {
            bad.push("no zone change request arrived".into());
        }
        let inst: Option<u32> = c
            .query_first(format!(
                "SELECT i.id FROM {p}instance_list i JOIN {p}instance_list_player ip ON ip.id = i.id WHERE i.zone = {zone} AND ip.charid = (SELECT id FROM {p}character_data WHERE name = 'Hallbot')"
            ))
            .await
            .unwrap();
        if inst.is_none() {
            bad.push("no guild hall instance assigned to the character".into());
        }
        let bucket: Option<String> = c
            .query_first(format!(
                "SELECT value FROM {p}data_buckets WHERE `key` LIKE 'guild-hall-instance-%'"
            ))
            .await
            .unwrap();
        if bucket != inst.map(|i| i.to_string()) {
            bad.push(format!("bucket {bucket:?} instance {inst:?}"));
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
