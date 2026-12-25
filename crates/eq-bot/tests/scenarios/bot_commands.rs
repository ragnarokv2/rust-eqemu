//! B3 of docs/bots-mercs-plan.md: the `^` bot commands. A player creates a bot (`^create`), spawns it
//! (`^spawn`), sees it in `^list`, camps it (`^camp`) and deletes it (`^delete`), as zone/bot_command.cpp and
//! zone/bot_commands/bot_bot.cpp do. The scratch copy has the `bot_*` tables (`bot_data`, `bot_stances`,
//! `bot_command_settings` with the aliases `create`, `spawn`, `list`, `camp`, `delete`, and
//! `bot_create_combinations`) and the rule `Bots:Enabled`; the PEQ dump has none of them. In this crate "bot"
//! is the test client: the EQEmu bot is called Botone.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

#[test]
fn bots_are_created_spawned_listed_camped_and_deleted() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    // every race may be every class here
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("botowner", "Botowner").await;
        st.enter(&mut owner, "Botowner").await;
        let say = |owner: &eq_bot::Bot, line: &str| owner.say(line);
        let saw = |owner: &eq_bot::Bot, needle: &str| {
            owner.with_model(|m| m.texts.iter().any(|t| t.contains(needle)))
        };
        let wait = |needle: &'static str| {
            let owner = &owner;
            async move {
                owner
                    .wait_until(
                        |m| m.texts.iter().any(|t| t.contains(needle)),
                        Duration::from_secs(10),
                    )
                    .await
                    .unwrap_or_else(|_| panic!("never heard {needle:?}"));
            }
        };

        say(&owner, "^create Botone 1 1 male");
        wait("Bot Created | Name: Botone ID: 1 Race: Human Class: Warrior").await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let row: Option<(String, u32, u8)> = c
            .query_first(format!(
                "SELECT name, owner_id, class FROM {p}bot_data WHERE name = 'Botone'"
            ))
            .await
            .unwrap();
        let (name, owner_id, class) = row.expect("the bot_data row");
        assert_eq!((name.as_str(), class), ("Botone", 1));
        let cid: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}character_data WHERE name = 'Botowner'"
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(owner_id, cid);
        let stance: Option<u8> = c
            .query_first(format!(
                "SELECT stance_id FROM {p}bot_stances WHERE bot_id = 1"
            ))
            .await
            .unwrap();
        assert_eq!(stance, Some(5), "a warrior is aggressive");

        say(&owner, "^list");
        wait("Bot 1 | ").await;
        wait("1 Of 1 bot shown, 1 is owned by you.").await;

        say(&owner, "^spawn Botone");
        wait("Botone saved.").await;
        wait("Botone tells you, 'A solid weapon is my ally!'").await;
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        say(&owner, "^spawn Botone");
        wait("'Botone' is already spawned.").await;

        say(&owner, "^camp spawned");
        wait("1 of your bots have been camped.").await;
        owner
            .wait_until(
                |m| !m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is gone from the zone");
        assert!(saw(&owner, "1 of your bots have been camped."));

        // a bot that is not spawned cannot be targeted: delete needs its target, so spawn it again
        say(&owner, "^spawn Botone");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is back");
        let bot = owner.with_model(|m| {
            m.spawns
                .iter()
                .find(|(_, s)| s.info.name.starts_with("Botone"))
                .map(|(id, _)| *id)
                .unwrap()
        });
        owner.target_id(bot);
        eq_bot::time::sleep(Duration::from_millis(300)).await;
        say(&owner, "^delete confirm");
        wait("Successfully deleted bot 'Botone' (id: 1)").await;
        let left: Option<u32> = c
            .query_first(format!("SELECT bot_id FROM {p}bot_data"))
            .await
            .unwrap();
        assert_eq!(left, None);
    });
}
