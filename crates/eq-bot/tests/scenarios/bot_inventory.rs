//! Bot trade and equipment through the real stack (zone/bot_commands/bot_inventory.cpp, Bot::PerformTradeWithClient):
//! the owner puts a Cloth Cap (1001) on the cursor and gives it to the bot with `^inventorygive`, which equips it
//! (a `bot_inventories` row, slot 2); `^inventorylist` shows it with its Remove link; `^inventoryremove 2` takes it
//! off and returns it to the owner's cursor (the row is gone); it is given again, the bot is camped and spawned
//! again, and it still wears the cap. The rules and tables are those of `bot_commands.rs`. In this crate "bot" is
//! the test client: the EQEmu bot is Botone. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const CAP: u32 = 1001;

async fn rows(c: &mut mysql_async::Conn, p: &str) -> Vec<(u32, u32)> {
    c.query(format!(
        "SELECT slot_id, item_id FROM {p}bot_inventories ORDER BY slot_id"
    ))
    .await
    .unwrap()
}

#[test]
fn a_bot_is_given_an_item_lists_and_removes_it_and_keeps_it_through_a_camp() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("invowner", "Invowner").await;
        // the cap on the cursor (slot 33) when the owner enters
        give(&st, "Invowner", 33, CAP, 1).await;
        st.enter(&mut owner, "Invowner").await;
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
        let in_zone = |owner: &eq_bot::Bot| {
            owner.with_model(|m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")))
        };
        let spawn = || async {
            owner.say("^spawn Botone");
            owner
                .wait_until(
                    |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is in the zone");
        };

        owner.say("^create Botone 1 1 male");
        wait("Bot Created | Name: Botone").await;
        spawn().await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        assert!(rows(&mut c, &p).await.is_empty());

        // the cursor item to the bot: equipped in the head slot and saved
        owner.say("^inventorygive byname Botone");
        wait("I have accepted").await;
        assert_eq!(rows(&mut c, &p).await, vec![(2, CAP)]);

        owner.say("^inventorylist byname Botone");
        wait("Slot 2 (").await;
        wait("Remove").await;
        owner.with_model(|m| {
            assert!(
                !m.texts.iter().any(|t| t.contains("count mismatch")),
                "the list and the database agree"
            );
        });

        // take it off: back on the owner's cursor, the row gone
        let packets = owner.op_count(ops::OP_ItemPacket);
        owner.say("^inventoryremove 2 byname Botone");
        wait("I have unequipped").await;
        assert!(rows(&mut c, &p).await.is_empty());
        assert!(
            owner
                .wait_op(ops::OP_ItemPacket, packets, Duration::from_secs(10))
                .await,
            "the cap is sent to the owner's cursor again"
        );
        assert_eq!(owner.with_model(|m| m.inv.get(&33).copied()), Some(CAP));

        // give it again; a camp and a respawn keep it
        owner.say("^inventorygive byname Botone");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .filter(|t| t.contains("I have accepted"))
                        .count()
                        == 2
                },
                Duration::from_secs(10),
            )
            .await
            .expect("accepted again");
        owner.say("^camp spawned");
        owner
            .wait_until(
                |m| !m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is camped");
        assert!(!in_zone(&owner));
        assert_eq!(
            rows(&mut c, &p).await,
            vec![(2, CAP)],
            "the camp keeps the row"
        );
        spawn().await;
        let before = owner.with_model(|m| m.texts.len());
        owner.say("^inventorylist byname Botone");
        owner
            .wait_until(
                |m| m.texts[before..].iter().any(|t| t.contains("Slot 2 (")),
                Duration::from_secs(10),
            )
            .await
            .expect("the respawned bot lists the cap");
        owner.with_model(|m| {
            assert!(
                !m.texts[before..]
                    .iter()
                    .any(|t| t.contains("| Empty") && t.contains("Slot 2 (")),
                "slot 2 is not empty after the respawn"
            );
        });
    });
}
