//! The bot calls of the hate list on an NPC (lua_mob.cpp, gate G7): a bot of the owner's group fights a training
//! dummy (as `bot_fight.rs`), so the dummy has a bot on its hate list; the dummy's script then reads the list by bots
//! (`GetHateListBotCount`, `GetHateListBots`, `GetHateTopBot`, `GetHateRandomBot`, `GetHateClosestBot`; a bot is no NPC:
//! `Bot::IsNPC` is false, bot.h:326) and hurts them (`DamageHateListBots`, `DamageAreaBots`, and
//! `DamageHateListBotsPercentage` and `DamageAreaBotsPercentage` calls that must not break). The owner sees the damage
//! packets. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900062;

#[test]
fn group7c_mob_hate_list_bots() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    tweaks.push(
        "INSERT INTO {p}zone_points (zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask) \
         SELECT '{short}', 90, y, x, z, 0, 3, 10, 10, 3, 0, 4294967295 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    );
    // the dummy of zone 3: many hit points, no damage, no aggro radius
    tweaks.push(format!(
        "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, aggroradius, assistradius) \
         VALUES ({TYPE}, 'Dummy_Hate', 1, 1, 1, 100000, 0, 1, 0, 0, 0, 0)"
    ));
    tweaks.push(format!(
        "INSERT INTO {{p}}spawngroup (id, name) VALUES ({TYPE}, 'hatebots{TYPE}')"
    ));
    tweaks.push(format!(
        "INSERT INTO {{p}}spawnentry (spawngroupID, npcID, chance) VALUES ({TYPE}, {TYPE}, 100)"
    ));
    tweaks.push(format!(
        "INSERT INTO {{p}}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT {TYPE}, {TYPE}, short_name, 0, 40, 10, 3, 0, 600, 0 FROM {{p}}zone WHERE zoneidnumber = 3 AND version = 0 LIMIT 1"
    ));
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        // the dummy's script: once a bot is on its list it records what the bot calls give, then hurts the bots by
        // the list (5), then by the area (7)
        let script = format!(
            r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
local phase = 0
function event_spawn(e)
  if e.self:GetNPCTypeID() == {TYPE} then eq.set_timer('hb', 1000) end
end
function event_timer(e)
  if e.timer ~= 'hb' or e.self:GetNPCTypeID() ~= {TYPE} then return end
  local me = e.self
  if phase == 0 and me:GetHateListBotCount() >= 1 then
    phase = 1
    rec('counts', function() return me:GetHateListBotCount() .. ',' .. me:GetHateListNPCCount() .. ',' .. #me:GetHateListBots().entries .. ',' .. #me:GetHateListBots(100000).entries .. ',' .. #me:GetHateListNPCs().entries end)
    rec('picks', function() return me:GetHateTopBot():GetCleanName() .. ',' .. me:GetHateRandomBot():GetCleanName() .. ',' .. me:GetHateClosestBot():GetCleanName() .. ',' .. me:GetHateClosestBot(true):GetCleanName() end)
    rec('entry', function() return me:GetHateListBots().entries[1].ent:GetCleanName() end)
    me:DamageHateListBots(5)
    me:DamageHateListBotsPercentage(5)
    eq.set_data('g7c:done1', '1')
  elseif phase == 1 then
    phase = 2
    me:DamageAreaBots(7)
    me:DamageAreaBotsPercentage(100, 1)
    eq.set_data('g7c:done2', '1')
  end
end
"#
        );
        std::fs::write(global.join("global_npc.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut owner = st.new_character("hbowner", "Hbowner").await;
        st.enter(&mut owner, "Hbowner").await;
        owner.say("^create Botone 1 1 male");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("Bot Created | Name: Botone"))
                },
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is created");
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let cid: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}character_data WHERE name = 'Hbowner'"
            ))
            .await
            .unwrap()
            .unwrap();
        let bot_id: u32 = c
            .query_first(format!(
                "SELECT bot_id FROM {p}bot_data WHERE name = 'Botone'"
            ))
            .await
            .unwrap()
            .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}group_leaders (gid, leadername, marknpc, leadershipaa, maintank, assist, puller, mentoree, mentor_percent) \
             VALUES (902, 'Hbowner', '', '', '', '', '', '', 0)"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}group_id (group_id, name, character_id, bot_id, merc_id) VALUES \
             (902, 'Hbowner', {cid}, 0, 0), (902, 'Botone', 0, {bot_id}, 0)"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(15),
            )
            .await
            .expect("the bot zoned in with its owner");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.contains("Dummy")),
                Duration::from_secs(15),
            )
            .await
            .expect("the dummy spawned");
        let (dummy, bot) = owner.with_model(|m| {
            (
                m.spawn_by_name("Dummy_Hate").unwrap().info.id as u16,
                m.spawns
                    .values()
                    .find(|s| s.info.name.starts_with("Botone"))
                    .unwrap()
                    .info
                    .id as u16,
            )
        });
        owner.target_id(dummy);
        owner.say("^attack");
        // the script answers once the bot has hurt the dummy and so stands on its list
        let mut have: HashMap<String, String> = HashMap::new();
        for _ in 0..200 {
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
            if have.contains_key("done2") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(500)).await;
        }
        assert!(
            have.contains_key("done2"),
            "the dummy never answered: {have:?}"
        );
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        let mut bad: Vec<String> = Vec::new();
        let got = |k: &str| have.get(&format!("n{k}")).cloned().unwrap_or_default();
        // one bot on the list, no NPC on it, the same bot by every pick
        if got("counts") != "1,0,1,1,0" {
            bad.push(format!("counts: {:?}", got("counts")));
        }
        if got("picks") != "Botone,Botone,Botone,Botone" {
            bad.push(format!("picks: {:?}", got("picks")));
        }
        if got("entry") != "Botone" {
            bad.push(format!("entry: {:?}", got("entry")));
        }
        // the dummy's own hits are 0: the damage of the script's calls is the 5 of the list and the 7 of the area
        let damage: Vec<i32> = owner.with_model(|m| {
            m.damage_seen
                .iter()
                .filter(|&&(t, s, _, d)| t == bot && s == dummy && d > 0)
                .map(|&(_, _, _, d)| d)
                .collect()
        });
        if !damage.contains(&5) || !damage.contains(&7) {
            bad.push(format!(
                "damage the bot took from the dummy: {damage:?}, want a 5 and a 7"
            ));
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
    });
}
