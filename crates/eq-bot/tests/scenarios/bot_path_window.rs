//! What a player does to a bot's gear through the trade window (`Bot::PerformTradeWithClient`, zone/bot.cpp:4298):
//! a sword and a shield, a two-hander that replaces both, a sword and a shield that replace it, a NO DROP item and
//! a bag, which the window refuses. After each trade every item is in exactly one place. In this crate "bot" is the
//! test client: the EQEmu bot is Botone. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const SHORT: u32 = 5013;
const BUCKLER: u32 = 9001;
const TWO_HANDER: u32 = 2894;
const LONG: u32 = 5019;
const NO_DROP: u32 = 1159;
const BACKPACK: u32 = 17005;
const CAP: u32 = 1001;
const ALL: [u32; 7] = [SHORT, BUCKLER, TWO_HANDER, LONG, NO_DROP, BACKPACK, CAP];
/// the first slot inside a bag in general slot 23 (invbag::GENERAL_BAGS_BEGIN)
const IN_BAG: u32 = 4010;

/// (the bot's items, the owner's items), each sorted
async fn held(st: &Stack) -> (Vec<u32>, Vec<u32>) {
    let mut c = st.conn().await;
    let p = &st.prefix;
    let bot = c
        .query(format!(
            "SELECT item_id FROM {p}bot_inventories ORDER BY item_id"
        ))
        .await
        .unwrap();
    let owner = c
        .query(format!("SELECT item_id FROM {p}inventory ORDER BY item_id"))
        .await
        .unwrap();
    (bot, owner)
}

/// The bot holds `worn` and the owner the rest of the items, each once (the saves are queued: wait).
async fn expect(st: &Stack, worn: &[u32], step: &str) {
    let mut bot = worn.to_vec();
    bot.sort();
    let mut owner: Vec<u32> = ALL.into_iter().filter(|i| !worn.contains(i)).collect();
    owner.sort();
    let mine = |v: Vec<u32>| {
        v.into_iter()
            .filter(|i| ALL.contains(i))
            .collect::<Vec<_>>()
    };
    for _ in 0..50 {
        let (b, o) = held(st).await;
        if b == bot && mine(o) == owner {
            return;
        }
        eq_bot::time::sleep(Duration::from_millis(100)).await;
    }
    let (b, o) = held(st).await;
    assert_eq!((b, mine(o)), (bot, owner), "{step}: (bot, owner)");
}

/// The owner puts `items` into the trade window with the bot and accepts.
async fn trade(st: &Stack, owner: &eq_bot::Bot, bot: u32, items: &[u32]) {
    let acks = owner.op_count(ops::OP_TradeRequestAck);
    owner.trade_request(bot);
    assert!(
        owner
            .wait_op(ops::OP_TradeRequestAck, acks, Duration::from_secs(5))
            .await,
        "the bot acks the trade request"
    );
    let mut c = st.conn().await;
    let p = &st.prefix;
    for (n, item) in items.iter().enumerate() {
        let slot: u32 = c
            .query_first(format!(
                "SELECT slot_id FROM {p}inventory WHERE item_id = {item}"
            ))
            .await
            .unwrap()
            .unwrap_or_else(|| panic!("the owner has {item}"));
        owner.move_item_slot(slot, 33, 0);
        owner.move_item_slot(33, 3000 + n as u32, 0);
        eq_bot::time::sleep(Duration::from_millis(500)).await;
    }
    let done = owner.op_count(ops::OP_FinishTrade);
    owner.trade_accept(bot);
    assert!(
        owner
            .wait_op(ops::OP_FinishTrade, done, Duration::from_secs(5))
            .await,
        "the trade ends"
    );
}

#[test]
fn a_bots_gear_is_swapped_and_refused_through_the_trade_window() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("swapowner", "Swapowner").await;
        for (slot, item) in [
            (24, SHORT),
            (25, BUCKLER),
            (26, TWO_HANDER),
            (27, LONG),
            (28, NO_DROP),
            (23, BACKPACK),
            (IN_BAG, CAP),
        ] {
            give(&st, "Swapowner", slot, item, 1).await;
        }
        // only what the scenario gave is counted
        {
            let mut c = st.conn().await;
            let p = &st.prefix;
            c.query_drop(format!(
                "DELETE FROM {p}inventory WHERE slot_id NOT IN (23, 24, 25, 26, 27, 28, {IN_BAG})"
            ))
            .await
            .unwrap();
        }
        st.enter(&mut owner, "Swapowner").await;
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

        trade(&st, &owner, bot, &[SHORT, BUCKLER]).await;
        expect(&st, &[SHORT, BUCKLER], "sword and shield").await;
        trade(&st, &owner, bot, &[TWO_HANDER]).await;
        expect(&st, &[TWO_HANDER], "the two-hander replaces both").await;
        trade(&st, &owner, bot, &[LONG, BUCKLER]).await;
        expect(&st, &[LONG, BUCKLER], "sword and shield replace it").await;
        trade(&st, &owner, bot, &[NO_DROP]).await;
        owner
            .wait_until(
                |m| m.texts.iter().any(|t| t.contains("Trade hack detected")),
                Duration::from_secs(10),
            )
            .await
            .expect("a NO DROP item is refused");
        expect(&st, &[LONG, BUCKLER], "NO DROP").await;
        trade(&st, &owner, bot, &[BACKPACK]).await;
        expect(&st, &[LONG, BUCKLER], "a bag").await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let cap: Option<u32> = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}inventory WHERE item_id = {CAP} AND slot_id >= {IN_BAG}"
            ))
            .await
            .unwrap();
        assert_eq!(cap, Some(1), "the cap is still in the bag");
    });
}
