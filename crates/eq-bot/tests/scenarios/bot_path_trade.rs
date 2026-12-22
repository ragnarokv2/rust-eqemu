//! A player equips a bot through the trade window, as the RoF2 client does it: the item onto the cursor, a trade
//! request on the bot, the item into trade slot 3000, Accept (`Handle_OP_TradeAcceptClick`,
//! zone/client_packet.cpp:15428, then `Bot::FinishTrade`, zone/bot.cpp:4266). The cap ends on the bot and nowhere
//! else; `^inventoryremove` gives it back, and it is then in the owner's inventory and nowhere else. Coin put in the
//! same window comes back. In this crate "bot" is the test client: the EQEmu bot is Botone. Skips without
//! EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const CAP: u32 = 1001;

fn tweaks() -> Vec<String> {
    let mut t = eq_db_repos::bot_scratch::statements("{p}");
    t.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    t.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    t
}

/// how many caps the owner's inventory and the bot's hold in the database
async fn caps(st: &Stack) -> (u32, u32) {
    let mut c = st.conn().await;
    let p = &st.prefix;
    let owner: Option<u32> = c
        .query_first(format!(
            "SELECT COUNT(*) FROM {p}inventory WHERE item_id = {CAP}"
        ))
        .await
        .unwrap();
    let bot: Option<u32> = c
        .query_first(format!(
            "SELECT COUNT(*) FROM {p}bot_inventories WHERE item_id = {CAP}"
        ))
        .await
        .unwrap();
    (owner.unwrap(), bot.unwrap())
}

/// the saves of the zone are queued: wait for the two tables to hold `want`
async fn expect_caps(st: &Stack, want: (u32, u32)) {
    for _ in 0..50 {
        if caps(st).await == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(caps(st).await, want, "(owner rows, bot rows) of the cap");
}

#[test]
fn a_bot_is_equipped_through_the_trade_window_and_gives_the_item_back() {
    run_with(tweaks(), |st| async move {
        let mut owner = st.new_character("winowner", "Winowner").await;
        give(&st, "Winowner", 23, CAP, 1).await;
        {
            let mut c = st.conn().await;
            let p = &st.prefix;
            c.query_drop(format!(
                "REPLACE INTO {p}character_currency (id, platinum) SELECT id, 5 FROM {p}character_data WHERE name = 'Winowner'"
            ))
            .await
            .unwrap();
        }
        st.enter(&mut owner, "Winowner").await;
        owner.say("^create Botone 1 1 male");
        owner
            .wait_until(
                |m| m.texts.iter().any(|t| t.contains("Bot Created")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is created");
        owner.say("^spawn Botone");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        let bot = owner.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.name.starts_with("Botone"))
                .map(|s| s.info.id)
                .unwrap()
        });

        // the cap to the cursor, the trade window on the bot, the cap and 2 platinum into it, Accept
        owner.move_item_slot(23, 33, 0);
        let acks = owner.op_count(ops::OP_TradeRequestAck);
        owner.trade_request(bot);
        assert!(
            owner
                .wait_op(ops::OP_TradeRequestAck, acks, Duration::from_secs(5))
                .await,
            "the bot acks the trade request"
        );
        owner.move_item_slot(33, 3000, 0);
        owner.move_coin(1, 3, 3, 2);
        let done = owner.op_count(ops::OP_FinishTrade);
        owner.trade_accept(bot);
        assert!(
            owner
                .wait_op(ops::OP_FinishTrade, done, Duration::from_secs(5))
                .await,
            "the trade ends"
        );
        owner
            .wait_until(
                |m| m.texts.iter().any(|t| t.contains("I have accepted")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot takes the cap");
        expect_caps(&st, (0, 1)).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let mut platinum = 0u32;
        for _ in 0..50 {
            platinum = c
                .query_first(format!(
                    "SELECT platinum FROM {p}character_currency WHERE id = (SELECT id FROM {p}character_data WHERE name = 'Winowner')"
                ))
                .await
                .unwrap()
                .unwrap();
            if platinum == 5 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(platinum, 5, "a bot keeps no coin: it comes back");

        owner.say("^inventoryremove 2 byname Botone");
        owner
            .wait_until(
                |m| m.texts.iter().any(|t| t.contains("I have unequipped")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot takes it off");
        expect_caps(&st, (1, 0)).await;
    });
}
