//! EVENT_FORAGE_SUCCESS and EVENT_FORAGE_FAILURE: a bot sends OP_Forage with the forage skill at 200 (the
//! roll `rint(0, 199) < skill` always passes: a common food on the cursor, `e.item` the food) and at 0 (it never
//! does: the failure). Global player script records them in data buckets; Client::ForageItem is
//! zone/forage.cpp's. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_forage_success(e) eq.set_data("g7f:forage_success", e.item:GetID()) end
function event_discover_item(e) eq.set_data("g7f:discover_item", e.item:GetID()) end
function event_forage_failure(e) eq.set_data("g7f:forage_failure", "1") end
"#;

/// The common foods of Client::ForageItem (items copied from the real table) and no forage table roll.
fn tweaks() -> Vec<String> {
    vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (13046, 13045, 13419, 13048, 13047, 13044, 14905, 13106)".to_string(),
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Zone:ForageChance', '0')".to_string(),
    ]
}

async fn forage_with_skill(
    st: &Stack,
    user: &str,
    name: &str,
    skill: u32,
    key: &str,
) -> Option<String> {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
    eq_bot::time::sleep(Duration::from_millis(3000)).await;
    let mut bot = st.new_character(user, name).await;
    let p = st.prefix.clone();
    let mut c = st.conn().await;
    c.query_drop(format!(
        "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 27, {skill} FROM {p}character_data WHERE name = '{name}'"
    ))
    .await
    .unwrap();
    st.enter(&mut bot, name).await;
    bot.send_raw(ops::OP_Forage, vec![]);
    let q = format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%{key}' LIMIT 1");
    let mut v: Option<String> = None;
    for _ in 0..50 {
        v = c.query_first(q.clone()).await.unwrap();
        if v.is_some() {
            break;
        }
        eq_bot::time::sleep(Duration::from_millis(200)).await;
    }
    let _ = std::fs::remove_file(global.join("global_player.lua"));
    v
}

/// A forager that cannot fail finds a common food. Before, no scenario named the event.
#[test]
fn group7_forage_success_event() {
    run_with(tweaks(), |st| async move {
        let v =
            forage_with_skill(&st, "forageokbot", "Forageokbot", 200, "g7f:forage_success").await;
        let id: u32 = v.expect("the success event").parse().unwrap();
        assert!(
            [13046, 13045, 13419, 13048, 13047, 13044, 14905, 13106].contains(&id),
            "{id}"
        );
    });
}

/// A forager without the skill fails every time.
#[test]
fn group7_forage_failure_event() {
    run_with(tweaks(), |st| async move {
        let v = forage_with_skill(&st, "foragenobot", "Foragenobot", 0, "g7f:forage_failure").await;
        assert_eq!(v.as_deref(), Some("1"));
    });
}
