//! B7 of docs/bots-mercs-plan.md: a client invites its bots to a raid (`Bot::ProcessRaidInvite`, `CreateBotRaid`,
//! `Raid::AddBot`, zone/bot_raid.cpp, zone/raids.cpp). The owner creates and spawns two bots, invites the first to a
//! raid (the raid is made, the owner and the bot are in it), the second into it, moves the first into raid group 0,
//! is refused a second invite of a bot that is in the raid already (ALREADY_IN_RAID) and takes the second out with
//! the raid disband command. What the owner sees: the raid updates (`Model::raid`), and the rows of `raid_members`
//! with `bot_id` set for a bot. In this crate "bot" is the test client: the EQEmu bots are Botone and Bottwo. Skips
//! without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

/// `ALREADY_IN_RAID`
const ALREADY_IN_RAID: u32 = 5060;
/// `RaidCommandDisband`
const CMD_DISBAND: u32 = 5;

#[test]
fn a_client_invites_its_bots_to_a_raid_moves_and_removes_them() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("raidowner", "Raidowner").await;
        st.enter(&mut owner, "Raidowner").await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        for (name, class) in [("Botone", 1), ("Bottwo", 2)] {
            let heard = owner.with_model(|m| m.texts.len());
            owner.say(&format!("^create {name} {class} 1 male"));
            let needle = format!("Bot Created | Name: {name}");
            owner
                .wait_until(
                    move |m| m.texts[heard..].iter().any(|t| t.contains(&needle)),
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is created");
            owner.say(&format!("^spawn {name}"));
            owner
                .wait_until(
                    move |m| m.spawns.values().any(|s| s.info.name.starts_with(name)),
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is in the zone");
        }
        let mine = |m: &eq_bot::Model, n: &str| m.raid.contains_key(n);

        // the first invite makes the raid: the owner and the bot are in it, neither in a raid group
        owner.raid_invite("Botone");
        owner
            .wait_until(
                move |m| mine(m, "Botone") && mine(m, "Raidowner"),
                Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the raid has the owner and the bot: {e:?} {:?}",
                    owner.with_model(|m| (m.raid.clone(), m.texts.clone()))
                )
            });
        // the second joins the raid
        owner.raid_invite("Bottwo");
        owner
            .wait_until(
                move |m| mine(m, "Botone") && mine(m, "Bottwo") && mine(m, "Raidowner"),
                Duration::from_secs(10),
            )
            .await
            .expect("the second bot is in the raid");
        assert_eq!(owner.with_model(|m| m.raid.len()), 3);

        // the owner moves the first bot into raid group 0
        owner.raid_move("Botone", 0);
        owner
            .wait_until(
                |m| m.raid.get("Botone") == Some(&0),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in raid group 0");

        // a bot that is in the raid cannot be invited again (ALREADY_IN_RAID)
        let seen = owner.with_model(|m| m.formatted.len());
        owner.raid_invite("Botone");
        owner
            .wait_until(
                move |m| m.formatted[seen..].iter().any(|f| f.0 == ALREADY_IN_RAID),
                Duration::from_secs(10),
            )
            .await
            .expect("the owner is told the bot is in a raid already");
        assert_eq!(owner.with_model(|m| m.raid.len()), 3);

        // the rows: the owner by character, the bots by bot id with no character
        let rows: Vec<(String, u32, u32)> = c
            .query(format!(
                "SELECT name, charid, bot_id FROM {p}raid_members ORDER BY name"
            ))
            .await
            .unwrap();
        let bot_ids: Vec<(String, u32)> = c
            .query(format!(
                "SELECT name, bot_id FROM {p}bot_data ORDER BY name"
            ))
            .await
            .unwrap();
        assert_eq!(rows.len(), 3, "{rows:?}");
        for (name, charid, bot_id) in &rows {
            match name.as_str() {
                "Raidowner" => assert!(*charid != 0 && *bot_id == 0, "{rows:?}"),
                n => {
                    let id = bot_ids.iter().find(|b| b.0 == n).map(|b| b.1);
                    assert_eq!((*charid, Some(*bot_id)), (0, id), "{rows:?}");
                }
            }
        }

        // the owner takes the second bot out of the raid (the raid disband command names the member in the leader field, as the move command)
        let me = owner.with_model(|m| m.me.name.clone());
        owner.send_raw(
            ops::OP_RaidInvite,
            eq_bot::wire::raid_general(CMD_DISBAND, &me, "Bottwo", 0),
        );
        owner
            .wait_until(
                |m| !m.raid.contains_key("Bottwo") && m.raid.contains_key("Botone"),
                Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the second bot left the raid: {e:?} {:?}",
                    owner.with_model(|m| m.raid.clone())
                )
            });
        let left: Vec<String> = c
            .query(format!("SELECT name FROM {p}raid_members ORDER BY name"))
            .await
            .unwrap();
        assert_eq!(left, vec!["Botone".to_string(), "Raidowner".to_string()]);
    });
}
