//! A player's whole run with bots: one of each class created and spawned, five invited into the group, the owner
//! zones (`Bot::ProcessClientZoneChange`, zone/bot.cpp:7262: the grouped bots come along, the others camp), the
//! owner is dropped without a camp and logs in again, spawns a bot, dies and still has it, and deletes it. In this
//! crate "bot" is the test client: the EQEmu bots are Path<class>. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

/// classes 1 (warrior) to 16 (berserker)
const NAMES: [&str; 16] = [
    "Pathwar", "Pathclr", "Pathpal", "Pathrng", "Pathshd", "Pathdru", "Pathmnk", "Pathbrd",
    "Pathrog", "Pathshm", "Pathnec", "Pathwiz", "Pathmag", "Pathenc", "Pathbst", "Pathber",
];

async fn heard(bot: &eq_bot::Bot, needle: &str) {
    bot.wait_until(
        |m| m.texts.iter().any(|t| t.contains(needle)),
        Duration::from_secs(10),
    )
    .await
    .unwrap_or_else(|_| {
        panic!(
            "never heard {needle:?}; heard {:?}",
            bot.with_model(|m| m.texts.iter().rev().take(8).cloned().collect::<Vec<_>>())
        )
    });
}

fn spawned(bot: &eq_bot::Bot) -> Vec<&'static str> {
    bot.with_model(|m| {
        NAMES
            .into_iter()
            .filter(|n| m.spawns.values().any(|s| s.info.name.starts_with(n)))
            .collect()
    })
}

async fn spawn(owner: &eq_bot::Bot, name: &str) {
    owner.say(&format!("^spawn {name}"));
    owner
        .wait_until(
            |m| m.spawns.values().any(|s| s.info.name.starts_with(name)),
            Duration::from_secs(10),
        )
        .await
        .unwrap_or_else(|_| {
            panic!(
                "{name} never spawned; heard {:?}",
                owner.with_model(|m| m.texts.iter().rev().take(8).cloned().collect::<Vec<_>>())
            )
        });
}

#[test]
fn bots_of_every_class_group_zone_survive_a_disconnect_and_a_death() {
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
        let mut owner = st.new_gm("pathowner", "Pathowner").await;
        st.enter(&mut owner, "Pathowner").await;
        for (i, name) in NAMES.iter().enumerate() {
            owner.say(&format!("^create {name} {} 1 male", i + 1));
            heard(&owner, &format!("Bot Created | Name: {name} ")).await;
        }
        for name in NAMES {
            spawn(&owner, name).await;
        }
        assert_eq!(spawned(&owner).len(), 16);

        let grouped = ["Pathwar", "Pathclr", "Pathrog", "Pathenc", "Pathmag"];
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        for (i, name) in grouped.iter().enumerate() {
            owner.group_invite(name);
            // the owner's row and one for each bot
            let mut rows = 0;
            for _ in 0..50 {
                rows = c
                    .query_first(format!("SELECT COUNT(*) FROM {p}group_id"))
                    .await
                    .unwrap()
                    .unwrap_or(0);
                if rows == i + 2 {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(100)).await;
            }
            assert_eq!(rows, i + 2, "{name} joined the group");
        }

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
                |m| {
                    grouped
                        .iter()
                        .all(|n| m.spawns.values().any(|s| s.info.name.starts_with(n)))
                },
                Duration::from_secs(20),
            )
            .await
            .unwrap_or_else(|_| panic!("after zoning only {:?}", spawned(&owner)));
        eq_bot::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(spawned(&owner).len(), grouped.len(), "the others camped");

        // no camp: the client is gone
        drop(owner);
        eq_bot::time::sleep(Duration::from_secs(3)).await;
        let mut owner = eq_bot::Bot::connect(st.config()).await.expect("connect");
        owner
            .login("pathowner", "pathownerpw")
            .await
            .expect("login again");
        st.enter(&mut owner, "Pathowner").await;
        let count: Option<u32> = c
            .query_first(format!("SELECT COUNT(*) FROM {p}bot_data"))
            .await
            .unwrap();
        assert_eq!(count, Some(16));
        if !spawned(&owner).contains(&"Pathwar") {
            spawn(&owner, "Pathwar").await;
        }

        // the owner dies and comes back at its bind point; the bot can be had again
        owner.target_id(u32::from(owner.with_model(|m| m.me.id)) as _);
        let id = owner.with_model(|m| m.me.id);
        owner.say("#kill");
        owner
            .wait_until(
                |m| m.dead.contains_key(&id) || m.me.id != id,
                Duration::from_secs(10),
            )
            .await
            .expect("the owner died");
        owner
            .wait_until(|m| m.zoned_in(), Duration::from_secs(30))
            .await
            .expect("the owner is back");
        eq_bot::time::sleep(Duration::from_secs(2)).await;
        if !spawned(&owner).contains(&"Pathwar") {
            spawn(&owner, "Pathwar").await;
        }

        let bot = owner.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.name.starts_with("Pathwar"))
                .map(|s| s.info.id)
                .unwrap()
        });
        owner.target_id(bot as _);
        eq_bot::time::sleep(Duration::from_millis(300)).await;
        owner.say("^delete confirm");
        heard(&owner, "Successfully deleted bot 'Pathwar'").await;
        owner.say("^spawn Pathwar");
        eq_bot::time::sleep(Duration::from_secs(1)).await;
        assert!(!spawned(&owner).contains(&"Pathwar"));
    });
}

/// A player that is no GM, of level 10, dies and leaves a corpse, which takes its entity id: the bot is still its
/// own, gives its item back once, and leaves the zone with it (a second player, who stays, sees it go). Before,
/// the bot kept the corpse's id as its owner and stayed there with its gear.
#[test]
fn a_bot_stays_its_owners_through_a_death_with_a_corpse() {
    const CAP: u32 = 1001;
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
        let mut owner = st.new_character("mortal", "Mortal").await;
        give(&st, "Mortal", 33, CAP, 1).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 10 WHERE name = 'Mortal'"
        ))
        .await
        .unwrap();
        st.enter(&mut owner, "Mortal").await;
        let mut gm = st.new_gm("reaper", "Reaper").await;
        st.enter(&mut gm, "Reaper").await;
        owner.say("^create Pathwar 1 1 male");
        heard(&owner, "Bot Created | Name: Pathwar ").await;
        spawn(&owner, "Pathwar").await;
        owner.say("^inventorygive byname Pathwar");
        heard(&owner, "I have accepted").await;

        let id = owner.with_model(|m| m.me.id);
        gm.wait_until(
            |m| m.spawn_by_name("Mortal").is_some(),
            Duration::from_secs(10),
        )
        .await
        .expect("the reaper sees its target");
        let target = gm.with_model(|m| m.spawn_by_name("Mortal").unwrap().info.id);
        gm.target_id(target as _);
        eq_bot::time::sleep(Duration::from_millis(300)).await;
        gm.say("#kill");
        owner
            .wait_until(|m| m.me.id != id && m.zoned_in(), Duration::from_secs(30))
            .await
            .expect("the owner died, left a corpse and is back with another id");
        eq_bot::time::sleep(Duration::from_secs(2)).await;
        let bots = |b: &eq_bot::Bot| {
            b.with_model(|m| {
                m.spawns
                    .values()
                    .filter(|s| s.info.name.starts_with("Pathwar"))
                    .count()
            })
        };
        // this client comes back through a zone change, which camps an ungrouped bot: none is left behind
        assert_eq!(bots(&gm), 0, "no Pathwar stays at the corpse");
        spawn(&owner, "Pathwar").await;
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(bots(&gm), 1, "one Pathwar in the zone");

        owner.say("^inventoryremove 2 byname Pathwar");
        heard(&owner, "I have unequipped").await;
        owner.say("^inventoryremove 2 byname Pathwar");
        heard(&owner, "already unequipped").await;
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        let caps: Option<u32> = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}inventory WHERE item_id = {CAP}"
            ))
            .await
            .unwrap();
        assert_eq!(caps, Some(1), "the cap once");

        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        eq_bot::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(bots(&gm), 0, "the bot left with its owner");
    });
}
