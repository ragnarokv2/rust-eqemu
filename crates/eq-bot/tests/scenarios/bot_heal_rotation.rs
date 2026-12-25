//! A heal rotation of two cleric bots keeps a wounded player up (`bot_heal_rotation.cpp`, `HealRotation`
//! zone/heal_rotation.cpp, `Bot::AIHealRotation` botspellsai.cpp). The owner (a GM, to wound people with `#damage`)
//! creates and spawns two clerics and invites them into the group (another player stays out of it), then
//! `^healrotationcreate`s a rotation on the first, adds the second as a member and the player as a target, and starts it.
//! The player is wounded: only the rotation heals a player outside the group, so its hit points coming back is the
//! rotation's doing. The tables and rules are those of
//! `bot_group.rs`. In this crate "bot" is the test client: the EQEmu bots are Healone and Healtwo. Skips without
//! EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;

#[test]
fn a_heal_rotation_of_two_clerics_heals_its_target() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    // the cleric bot's spell list (npc spells 3002) is Minor Healing as its regular heal; the scratch copy of the
    // spells has only a few rows, so Minor Healing comes from the real table
    tweaks.push(crate::merc_common::minor_healing());
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3002".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3002, 200, 1, 1, 255, -1, -1, 1)"
            .to_string(),
    );
    run_with(tweaks, |st| async move {
        let mut owner = st.new_gm("botrotate", "Botrotate").await;
        st.enter(&mut owner, "Botrotate").await;
        for name in ["Healone", "Healtwo"] {
            owner.say(&format!("^create {name} 2 1 male"));
            owner
                .wait_until(
                    |m| {
                        m.texts
                            .iter()
                            .any(|t| t.contains(&format!("Bot Created | Name: {name}")))
                    },
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is created");
            owner.say(&format!("^spawn {name}"));
            owner
                .wait_until(
                    |m| m.spawns.values().any(|s| s.info.name.starts_with(name)),
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is in the zone");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            owner.group_invite(name);
            // the group rows hold the bot (the test client lists a group from the full group update only, which
            // a member's join does not send)
            {
                use mysql_async::prelude::Queryable;
                let mut c = st.conn().await;
                let p = st.prefix.clone();
                let mut found = false;
                for _ in 0..30 {
                    let n: Option<u32> = c
                        .query_first(format!(
                            "SELECT COUNT(*) FROM {p}group_id WHERE name = '{name}'"
                        ))
                        .await
                        .unwrap();
                    if n == Some(1) {
                        found = true;
                        break;
                    }
                    eq_bot::time::sleep(Duration::from_millis(500)).await;
                }
                assert!(found, "{name} joined the group");
            }
        }
        let mut b = st.new_character("botrotateb", "Botrotateb").await;
        st.enter(&mut b, "Botrotateb").await;
        // the rotation: a creator, a member, a target, and it starts
        let said = |owner: &eq_bot::Bot, text: &str| {
            owner.with_model(|m| m.texts.iter().any(|t| t.contains(text)))
        };
        for (cmd, answer) in [
            (
                "^healrotationcreate Healone 2",
                "Successfully added Healone as a current member to a new Heal Rotation",
            ),
            ("^healrotationaddmember Healtwo Healone", "Healtwo"),
            ("^healrotationaddtarget Botrotateb Healone", "Botrotateb"),
        ] {
            owner.say(cmd);
            let a = answer.to_string();
            owner
                .wait_until(
                    move |m| m.texts.iter().any(|t| t.contains(&a)),
                    Duration::from_secs(10),
                )
                .await
                .unwrap_or_else(|e| {
                    panic!("{cmd}: {e:?} {:?}", owner.with_model(|m| m.texts.clone()))
                });
        }
        owner.say("^healrotationstart Healone");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        assert!(
            !said(&owner, "not a current member"),
            "the rotation took its members: {:?}",
            owner.with_model(|m| m.texts.clone())
        );

        // wound the target (about 66 hit points at level 1): the rotation heals it
        let b_id = b.with_model(|m| m.me.id);
        owner.target_id(b_id);
        owner.say("#damage 40");
        b.wait_until(|m| m.me.hp_pct < 50, Duration::from_secs(10))
            .await
            .expect("the target is wounded");
        // the heal is the rotation's: nobody else heals a player outside the group
        b.wait_until(|m| m.me.hp_pct >= 70, Duration::from_secs(90))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the rotation healed the target: {e:?} {:?}",
                    b.with_model(|m| (m.me.hp_pct, m.texts.clone()))
                )
            });
        owner.camp(Duration::from_millis(500)).await.expect("camp");
        b.camp(Duration::from_millis(500)).await.expect("camp");
    });
}
