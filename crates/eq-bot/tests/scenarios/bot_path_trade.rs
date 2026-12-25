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
        eq_bot::time::sleep(Duration::from_millis(100)).await;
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
            eq_bot::time::sleep(Duration::from_millis(100)).await;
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

/// A write of the trade that fails moves nothing: the bot's row refuses the cap (`^inventorygive` and the trade
/// window both leave it with the owner), then the owner's inventory row refuses it (`^inventoryremove` leaves it
/// on the bot: the delete of the bot's row is rolled back). The cap is then still there after the owner zones.
#[test]
fn a_failed_save_neither_loses_nor_doubles_a_bots_item() {
    run_with(tweaks(), |st| async move {
        let mut owner = st.new_character("failowner", "Failowner").await;
        give(&st, "Failowner", 33, CAP, 1).await;
        st.enter(&mut owner, "Failowner").await;
        let texts = |owner: &eq_bot::Bot, needle: &str| {
            owner.with_model(|m| m.texts.iter().filter(|t| t.contains(needle)).count())
        };
        let hear = |needle: &'static str, n: usize| {
            let owner = &owner;
            async move {
                owner
                    .wait_until(
                        |m| m.texts.iter().filter(|t| t.contains(needle)).count() >= n,
                        Duration::from_secs(10),
                    )
                    .await
                    .unwrap_or_else(|_| panic!("never heard {needle:?} {n} times"));
            }
        };
        owner.say("^create Botone 1 1 male");
        hear("Bot Created", 1).await;
        owner.say("^spawn Botone");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let refuse = |table: &str| {
            format!("ALTER TABLE {p}{table} ADD CONSTRAINT {p}{table}_no CHECK (item_id <> {CAP})")
        };
        let allow = |table: &str| format!("ALTER TABLE {p}{table} DROP CONSTRAINT {p}{table}_no");

        c.query_drop(refuse("bot_inventories")).await.unwrap();
        owner.say("^inventorygive byname Botone");
        hear("Failed to save item by slot to slot 2.", 1).await;
        expect_caps(&st, (1, 0)).await;
        assert_eq!(
            owner.with_model(|m| m.inv.get(&33).copied()),
            Some(CAP),
            "still on the cursor"
        );
        assert_eq!(texts(&owner, "I have accepted"), 0);

        // the same through the trade window: the cap comes back into the inventory
        let bot = owner.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.name.starts_with("Botone"))
                .map(|s| s.info.id)
                .unwrap()
        });
        let acks = owner.op_count(ops::OP_TradeRequestAck);
        owner.trade_request(bot);
        assert!(
            owner
                .wait_op(ops::OP_TradeRequestAck, acks, Duration::from_secs(5))
                .await,
            "the bot acks the trade request"
        );
        owner.move_item_slot(33, 3000, 0);
        owner.trade_accept(bot);
        hear("Failed to save item by slot to slot 2.", 2).await;
        expect_caps(&st, (1, 0)).await;
        c.query_drop(allow("bot_inventories")).await.unwrap();

        // back to the cursor, and given: now it saves
        let back = owner
            .item_slot(CAP)
            .expect("the cap came back from the window");
        owner.move_item_slot(back as u32, 33, 0);
        owner.say("^inventorygive byname Botone");
        hear("I have accepted", 1).await;
        expect_caps(&st, (0, 1)).await;

        c.query_drop(refuse("inventory")).await.unwrap();
        owner.say("^inventoryremove 2 byname Botone");
        hear("Failed to delete item by slot from slot 2.", 1).await;
        expect_caps(&st, (0, 1)).await;
        assert_eq!(texts(&owner, "I have unequipped"), 0);
        c.query_drop(allow("inventory")).await.unwrap();

        // the owner zones (a grouped bot comes along, `bot_zoned.rs`; this one is spawned again) and the cap is
        // still the bot's, once
        owner.zone_to(st.zid as u16, 0);
        eq_bot::time::sleep(Duration::from_secs(2)).await;
        owner
            .wait_until(|m| m.zoned_in(), Duration::from_secs(30))
            .await
            .expect("the owner zoned");
        owner.say("^spawn Botone");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(15),
            )
            .await
            .expect("the bot is spawned again");
        owner.say("^inventoryremove 2 byname Botone");
        hear("I have unequipped", 1).await;
        expect_caps(&st, (1, 0)).await;
    });
}

/// An attuneable item given to a bot's worn slot is attuned, in the bot's row and after a camp and a spawn
/// (`BotDatabase::LoadItems`, bot_database.cpp:1033-1039): it comes back attuned. Before, a camp unattuned it,
/// and the owner could trade it away again.
#[test]
fn an_item_a_bot_wore_stays_attuned() {
    /// Magnetic Helm: attuneable, no level needed
    const HELM: u32 = 72110;
    run_with(tweaks(), |st| async move {
        let mut owner = st.new_character("attowner", "Attowner").await;
        give(&st, "Attowner", 33, HELM, 1).await;
        st.enter(&mut owner, "Attowner").await;
        let hear = |needle: &'static str| {
            let owner = &owner;
            async move {
                owner
                    .wait_until(
                        |m| m.texts.iter().any(|t| t.contains(needle)),
                        Duration::from_secs(10),
                    )
                    .await
                    .unwrap_or_else(|_| {
                        panic!(
                            "never heard {needle:?}: {:?}",
                            owner.with_model(|m| m.texts.clone())
                        )
                    });
            }
        };
        let spawned =
            |m: &eq_bot::Model| m.spawns.values().any(|s| s.info.name.starts_with("Botone"));
        owner.say("^create Botone 1 1 male");
        hear("Bot Created").await;
        owner.say("^spawn Botone");
        owner
            .wait_until(spawned, Duration::from_secs(10))
            .await
            .expect("the bot is in the zone");
        owner.say("^inventorygive byname Botone");
        hear("I have accepted").await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let worn: Option<u8> = c
            .query_first(format!(
                "SELECT inst_no_drop FROM {p}bot_inventories WHERE item_id = {HELM}"
            ))
            .await
            .unwrap();
        assert_eq!(worn, Some(1), "the bot's row is attuned");
        owner.say("^camp spawned");
        owner
            .wait_until(move |m| !spawned(m), Duration::from_secs(10))
            .await
            .expect("the bot is camped");
        owner.say("^spawn Botone");
        owner
            .wait_until(spawned, Duration::from_secs(10))
            .await
            .expect("the bot is back");
        owner.say("^inventoryremove 2 byname Botone");
        hear("I have unequipped").await;
        let mut mine = None;
        for _ in 0..50 {
            mine = c
                .query_first::<u8, _>(format!(
                    "SELECT instnodrop FROM {p}inventory WHERE item_id = {HELM}"
                ))
                .await
                .unwrap();
            if mine.is_some() {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(mine, Some(1), "it comes back attuned");
    });
}
