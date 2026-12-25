//! EVENT_SPELL_BLOCKED: a GM bot casts Courage (202, +10 AC) on itself and then a weaker copy of it (20202, +1 AC):
//! the stronger buff blocks the weaker (Mob::AddBuff: the stack check rejects it). The player script records what
//! upstream passes (zone/lua_parser_events.cpp: handle_player_spell_blocked: `blocking_spell_id`,
//! `cast_spell_id`). Runs a real stack (scratch tables);
//! skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_spell_blocked(e)
  eq.set_data("g7s2:spell_blocked", e.blocking_spell_id .. " " .. e.cast_spell_id)
end
"#;

#[test]
fn group7_spell_blocked_event() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 202".to_string(),
        "UPDATE {p}spells_new SET resisttype = 0 WHERE id = 202".to_string(),
        // a weaker copy of Courage under another id
        "CREATE TEMPORARY TABLE zz_g7s2 SELECT * FROM {p}spells_new WHERE id = 202".to_string(),
        "UPDATE zz_g7s2 SET id = 20202, name = 'Weak Courage', effect_base_value1 = 1".to_string(),
        "INSERT INTO {p}spells_new SELECT * FROM zz_g7s2".to_string(),
        "DROP TEMPORARY TABLE zz_g7s2".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let mut gm = st.new_gm("blockedgm", "Blockedgm").await;
        st.enter(&mut gm, "Blockedgm").await;
        let me = gm.with_model(|m| m.me.id);
        gm.target_id(me);
        eq_bot::time::sleep(Duration::from_millis(800)).await;
        gm.say("#castspell 202");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        gm.say("#castspell 20202");

        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let q = format!(
            "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7s2:spell_blocked' LIMIT 1"
        );
        let mut v: Option<String> = None;
        for _ in 0..50 {
            v = c.query_first(q.clone()).await.unwrap();
            if v.is_some() {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(
            v.as_deref(),
            Some("202 20202"),
            "the blocking spell and the blocked one"
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
