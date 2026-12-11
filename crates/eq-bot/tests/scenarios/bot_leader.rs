//! B5 of docs/bots-mercs-plan.md: a bot follows its group's leader, not its owner, when the leader is a client
//! (`Bot::SetFollowMob`: `GetFollowID()` while that mob is here, else the group leader through `SetLeashOwner`). The
//! bot's owner and a second character are in one group the second leads (the `group_id` rows, as `bot_zoned.rs`)
//! and zone to zone 3; the leader walks away and the bot comes after it while the owner stays where it is.
//! In this crate "bot" is the test client: the EQEmu bot is Botone. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

#[test]
fn a_bot_follows_the_leader_of_its_group() {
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
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the group zones to");
            return;
        }
        let mut owner = st.new_character("leashowner", "Leashowner").await;
        st.enter(&mut owner, "Leashowner").await;
        let mut leader = st.new_character("leashleader", "Leashleader").await;
        st.enter(&mut leader, "Leashleader").await;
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
        let owner_cid: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}character_data WHERE name = 'Leashowner'"
            ))
            .await
            .unwrap()
            .unwrap();
        let leader_cid: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}character_data WHERE name = 'Leashleader'"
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
             VALUES (903, 'Leashleader', '', '', '', '', '', '', 0)"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}group_id (group_id, name, character_id, bot_id, merc_id) VALUES \
             (903, 'Leashleader', {leader_cid}, 0, 0), (903, 'Leashowner', {owner_cid}, 0, 0), (903, 'Botone', 0, {bot_id}, 0)"
        ))
        .await
        .unwrap();
        leader.zone_to(3, 0);
        leader
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the leader zoned");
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
        // zoned bots follow their owner (bot.cpp:3962); the owner has them follow the leader: `^follow` with the
        // leader targeted (`SetFollowMob` takes `GetFollowID()` while that mob is here)
        owner
            .wait_until(
                |m| {
                    m.spawns
                        .values()
                        .any(|s| s.info.name.starts_with("Leashleader"))
                },
                Duration::from_secs(15),
            )
            .await
            .expect("the leader is in sight");
        assert!(owner.target_name("Leashleader"));
        owner.say("^follow spawned");
        owner
            .wait_until(
                |m| m.texts.iter().any(|t| t.contains("Following Leashleader")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot follows the leader");
        // the leader walks off; the owner stays
        let (ox, oy) = owner.with_model(|m| (m.me.x, m.me.y));
        leader.move_to(ox + 120.0, oy, 3.0);
        owner
            .wait_until(
                move |m| {
                    let Some(s) = m
                        .spawns
                        .values()
                        .find(|s| s.info.name.starts_with("Botone"))
                    else {
                        return false;
                    };
                    let Some(l) = m
                        .spawns
                        .values()
                        .find(|s| s.info.name.starts_with("Leashleader"))
                    else {
                        return false;
                    };
                    let to_leader =
                        ((s.info.x - l.info.x).powi(2) + (s.info.y - l.info.y).powi(2)).sqrt();
                    l.info.x > ox + 80.0 && to_leader < 40.0
                },
                Duration::from_secs(90),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot never came to the leader: {e:?} {:?} group {:?}",
                    owner.with_model(|m| m
                        .spawns
                        .values()
                        .map(|s| (s.info.name.clone(), s.info.x, s.info.y))
                        .collect::<Vec<_>>()),
                    owner.with_model(|m| m.group_members.clone())
                )
            });
        owner.with_model(|m| {
            let me = (m.me.x, m.me.y);
            assert!(
                (me.0 - ox).abs() < 5.0 && (me.1 - oy).abs() < 5.0,
                "the owner stayed"
            );
        });
    });
}
