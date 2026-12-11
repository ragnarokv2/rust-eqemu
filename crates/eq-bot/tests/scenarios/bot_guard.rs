//! B5 of docs/bots-mercs-plan.md: where a bot that is not fighting stands (`Bot::TryNonCombatMovementChecks`,
//! zone/bot.cpp:2504, the guard point of `^guard`). The owner's group row holds the bot, the owner zones to zone 3 (a zone
//! point row, as `bot_zoned.rs`): the bot follows its owner when the owner walks off; with `^guard` it stays where it
//! is (the owner walks off again and it does not come); `^guard clear` and it follows again. In this crate "bot" is the
//! test client: the EQEmu bot is Botone. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

#[test]
fn a_bot_on_guard_stays_where_it_is_and_one_that_is_not_follows_its_owner() {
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
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let mut owner = st.new_character("guardowner", "Guardowner").await;
        st.enter(&mut owner, "Guardowner").await;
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
                "SELECT id FROM {p}character_data WHERE name = 'Guardowner'"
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
             VALUES (904, 'Guardowner', '', '', '', '', '', '', 0)"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}group_id (group_id, name, character_id, bot_id, merc_id) VALUES \
             (904, 'Guardowner', {cid}, 0, 0), (904, 'Botone', 0, {bot_id}, 0)"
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
        let bot = owner.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.name.starts_with("Botone"))
                .unwrap()
                .info
                .id as u16
        });
        let near = |owner: &eq_bot::Bot, d: f32| {
            owner.with_model(|m| {
                let (b, me) = (&m.spawns[&bot].info, &m.me);
                ((b.x - me.x).powi(2) + (b.y - me.y).powi(2)).sqrt() < d
            })
        };
        let (me_x, me_y, me_z) = owner.with_model(|m| (m.me.x, m.me.y, m.me.z));
        // the bot stands guard where it is
        owner.say("^guard byname Botone");
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let (gx, gy) = owner.with_model(|m| (m.spawns[&bot].info.x, m.spawns[&bot].info.y));
        // the owner walks 80 away: the bot does not follow
        owner
            .move_to_and_wait(me_x + 80.0, me_y, me_z, Duration::from_secs(30))
            .await
            .expect("the owner walks off");
        tokio::time::sleep(Duration::from_secs(6)).await;
        let (x, y) = owner.with_model(|m| (m.spawns[&bot].info.x, m.spawns[&bot].info.y));
        assert!(
            ((x - gx).powi(2) + (y - gy).powi(2)).sqrt() < 10.0,
            "the guard stays: ({gx}, {gy}) to ({x}, {y})"
        );
        assert!(!near(&owner, 40.0), "and is not with its owner");
        // not on guard any more: it follows
        owner.say("^guard clear byname Botone");
        owner
            .wait_until(
                {
                    let bot = bot;
                    move |m| {
                        let (b, me) = (&m.spawns[&bot].info, &m.me);
                        ((b.x - me.x).powi(2) + (b.y - me.y).powi(2)).sqrt() < 40.0
                    }
                },
                Duration::from_secs(90),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot follows again: {e:?} {:?}",
                    owner.with_model(|m| (
                        m.spawns[&bot].info.x,
                        m.spawns[&bot].info.y,
                        m.me.x,
                        m.me.y
                    ))
                )
            });
    });
}
