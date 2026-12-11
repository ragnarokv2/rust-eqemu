//! B8 of docs/bots-mercs-plan.md: a bot pulls what its owner targets with `^pull` (`bot_command_pull`, bot_pull.cpp:20;
//! `Bot::BotPullerProcess` bot.cpp:3549, `PullingFlagChecks` bot.cpp:3309, `ReturningFlagChecks` bot.cpp:3261). The owner's
//! group row holds the bot, the owner zones to zone 3 (a zone point row, as `bot_zoned.rs`), where the scenario
//! put a training dummy (an NPC with a lot of hit points that does no damage and does not aggro), targets it and says
//! `^pull`. The warrior bot (the one to pull; it has nothing to shoot, so it uses `Bots:PullSpellID`, Throw Stone) casts the
//! pull spell at the dummy from where it stands (the dummy is within the spell's range): the owner sees damage packets
//! from the bot's entity on the dummy. In this crate
//! "bot" is the test client: the EQEmu bot is Botone. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

#[test]
fn a_bot_pulls_what_its_owner_targets_with_its_pull_spell() {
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
    // the spell a bot with nothing to shoot pulls with (`Bots:PullSpellID`, Throw Stone: no mana, range 70)
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 5225".to_string(),
    );
    // the dummy of zone 3: many hit points, no damage, no aggro radius
    tweaks.push(
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, aggroradius, assistradius) \
         VALUES (1900062, 'Dummy_Pull', 1, 1, 1, 100000, 0, 1, 0, 0, 0, 0)"
            .to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}spawngroup (id, name) VALUES (1900062, 'botfight1900062')".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}spawnentry (spawngroupID, npcID, chance) VALUES (1900062, 1900062, 100)"
            .to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT 1900062, 1900062, short_name, 0, 40, 10, 3, 0, 600, 0 FROM {p}zone WHERE zoneidnumber = 3 AND version = 0 LIMIT 1"
            .to_string(),
    );
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let mut owner = st.new_character("pullowner", "Pullowner").await;
        st.enter(&mut owner, "Pullowner").await;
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
                "SELECT id FROM {p}character_data WHERE name = 'Pullowner'"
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
             VALUES (903, 'Pullowner', '', '', '', '', '', '', 0)"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}group_id (group_id, name, character_id, bot_id, merc_id) VALUES \
             (903, 'Pullowner', {cid}, 0, 0), (903, 'Botone', 0, {bot_id}, 0)"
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
                m.spawn_by_name("Dummy_Pull").unwrap().info.id as u16,
                m.spawns
                    .values()
                    .find(|s| s.info.name.starts_with("Botone"))
                    .unwrap()
                    .info
                    .id as u16,
            )
        });
        let x0 = owner.with_model(|m| m.spawns[&bot].info.x);
        owner.target_id(dummy);
        owner.say("^pull");
        // the bot walks to the dummy and swings: damage from its entity on the dummy
        owner
            .wait_until(
                move |m| {
                    m.damage_seen
                        .iter()
                        .any(|&(t, s, _, _)| t == dummy && s == bot)
                },
                Duration::from_secs(60),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot hit (or missed) the dummy: {e:?} {:?}",
                    owner.with_model(|m| (
                        m.spawns[&bot].info.x,
                        m.spawns[&bot].info.y,
                        m.spawns[&dummy].info.x,
                        m.spawns[&dummy].info.y,
                        m.me.x,
                        m.me.y,
                        m.texts.clone(),
                        m.damage_seen.clone()
                    ))
                )
            });
        // the pull is the spell, cast from where the bot stands: the dummy (30 away) is within its range (the C++ makes a
        // bot at combat range or in range of the pull spell stand and cast, bot.cpp:2330), so it does not walk
        owner.with_model(|m| {
            let x1 = m.spawns[&bot].info.x;
            assert!((x1 - x0).abs() < 5.0, "the bot stays: {x0} to {x1}");
            let seen = m
                .damage_seen
                .iter()
                .filter(|&&(t, s, _, _)| t == dummy && s == bot)
                .count();
            assert!(seen >= 1, "the pull landed");
        });
    });
}
