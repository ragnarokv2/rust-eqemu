//! EVENT_FISH_START, EVENT_FISH_SUCCESS and EVENT_FISH_FAILURE: a bot with a pole in its primary slot and bait in
//! its bags casts its line (OP_Fishing) with the fishing skill at 255 (`rint(0, 175) < 177`: always a catch) and
//! at 0 (never one). The start comes at the cast, the result 8 s later (Client::GoFish). The player script
//! records the events (zone/lua_parser_events.cpp: handle_player_fish_forage_success: `e.item`). Runs a real stack
//! (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_fish_start(e) eq.set_data("g7h:fish_start", "1") end
function event_fish_success(e) eq.set_data("g7h:fish_success", e.item:GetID()) end
function event_fish_failure(e) eq.set_data("g7h:fish_failure", "1") end
"#;

fn tweaks() -> Vec<String> {
    vec![
        // the pole, the bait and the common fish of Client::GoFish; no zone fishing table roll
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1755, 12562, 1038, 13019, 13076, 7007)".to_string(),
        // no skill bonus from the pole or the bait: GetSkill adds it, and the failure test needs `rint(0, 175) < skill` to be false
        "UPDATE {p}items SET skillmodvalue = 0, skillmodtype = 0 WHERE id IN (1755, 12562)".to_string(),
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Zone:FishingChance', '100000000')".to_string(),
    ]
}

async fn bucket(st: &Stack, key: &str, tries: u32) -> Option<String> {
    let p = &st.prefix;
    let mut c = st.conn().await;
    let q = format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%{key}' LIMIT 1");
    for _ in 0..tries {
        let v: Option<String> = c.query_first(q.clone()).await.unwrap();
        if v.is_some() {
            return v;
        }
        eq_bot::time::sleep(Duration::from_millis(200)).await;
    }
    None
}

/// Returns the bot: it must stay connected until the line has been worked (8 s after the cast).
async fn cast_line(st: &Stack, user: &str, name: &str, skill: u32) -> eq_bot::Bot {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
    eq_bot::time::sleep(Duration::from_millis(3000)).await;
    let mut bot = st.new_character(user, name).await;
    let p = st.prefix.clone();
    st.conn()
        .await
        .query_drop(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 55, {skill} FROM {p}character_data WHERE name = '{name}'"
        ))
        .await
        .unwrap();
    give(st, name, 13, 1755, 1).await;
    give(st, name, 23, 12562, 5).await;
    st.enter(&mut bot, name).await;
    bot.send_raw(ops::OP_Fishing, vec![]);
    bot
}

/// A sure catch: the start at the cast, the success 8 s later with the fish in `e.item`.
#[test]
fn group7_fish_start_and_success_events() {
    run_with(tweaks(), |st| async move {
        let _bot = cast_line(&st, "fishokbot", "Fishokbot", 255).await;
        assert_eq!(
            bucket(&st, "g7h:fish_start", 50).await.as_deref(),
            Some("1")
        );
        let id: u32 = bucket(&st, "g7h:fish_success", 100)
            .await
            .expect("the catch")
            .parse()
            .unwrap();
        assert!([1038, 13019, 13076, 7007].contains(&id), "{id}");
    });
}

/// No skill, no catch.
#[test]
fn group7_fish_failure_event() {
    run_with(tweaks(), |st| async move {
        let _bot = cast_line(&st, "fishnobot", "Fishnobot", 0).await;
        assert_eq!(
            bucket(&st, "g7h:fish_failure", 100).await.as_deref(),
            Some("1")
        );
    });
}
