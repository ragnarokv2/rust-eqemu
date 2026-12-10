//! B2 of docs/bots-mercs-plan.md: a bot in its owner's group zones in with the owner
//! (`Bot::LoadAndSpawnAllZonedBots`, zone/bot.cpp:3903, called from `Handle_Connect_OP_ZoneEntry`,
//! client_packet.cpp:1643). The owner creates a bot, the scenario puts it in the owner's group the way
//! `group_id` rows hold one (`bot_id` set, no character), and the owner logs in again: the bot is in the
//! zone, a player-like spawn at the owner, and the group update lists it. The rules, tables and the
//! `^create` are those of `bot_commands.rs`. In this crate "bot" is the test client: the EQEmu bot is Botone.
//! (`^invite` is not ported, hence the rows.) Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

#[test]
fn a_grouped_bot_zones_in_with_its_owner() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("zonedowner", "Zonedowner").await;
        st.enter(&mut owner, "Zonedowner").await;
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
                "SELECT id FROM {p}character_data WHERE name = 'Zonedowner'"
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
        // the owner's group, as world writes it: the group_id rows and the leader row
        c.query_drop(format!(
            "REPLACE INTO {p}group_leaders (gid, leadername, marknpc, leadershipaa, maintank, assist, puller, mentoree, mentor_percent) \
             VALUES (900, 'Zonedowner', '', '', '', '', '', '', 0)"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}group_id (group_id, name, character_id, bot_id, merc_id) VALUES \
             (900, 'Zonedowner', {cid}, 0, 0), (900, 'Botone', 0, {bot_id}, 0)"
        ))
        .await
        .unwrap();

        // zone in again: the owner leaves and logs in
        drop(owner);
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let mut owner = eq_bot::Bot::connect(st.config())
            .await
            .expect("connect to loginserver");
        owner
            .login("zonedowner", "zonedownerpw")
            .await
            .expect("login again");
        st.enter(&mut owner, "Zonedowner").await;

        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(15),
            )
            .await
            .expect("the grouped bot zoned in with its owner");
        owner
            .wait_until(
                |m| m.group_members.iter().any(|n| n == "Botone"),
                Duration::from_secs(15),
            )
            .await
            .expect("the group update lists the bot");
        owner.with_model(|m| {
            let s = m
                .spawns
                .values()
                .find(|s| s.info.name.starts_with("Botone"))
                .unwrap();
            // Bot::FillSpawnStruct: a player-like spawn, Bot::Spawn: at the owner (it follows from there)
            assert!(!s.info.is_npc, "a bot spawns as a player");
            let d = ((s.info.x - m.me.x).powi(2) + (s.info.y - m.me.y).powi(2)).sqrt();
            assert!(d < 50.0, "the bot stands by its owner, {d} away");
        });
    });
}
