//! EVENT_CAST_BEGIN: a bot casts a spell from its gem (OP_CastSpell: the memorised Courage, cut to no mana and a
//! short cast, on itself). The player script records the spell and the caster
//! (zone/lua_parser_events.cpp: handle_player_cast: `spell`, `caster_id`, `caster_level`, `target_id`). Runs a
//! real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_cast_begin(e)
  eq.set_data("g7b2:cast_begin", e.spell:ID() .. " " .. e.caster_id .. " " .. e.target_id)
end
"#;

#[test]
fn group7_cast_begin_event() {
    let classes: Vec<String> = (1..=16).map(|i| format!("classes{i} = 1")).collect();
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 202".to_string(),
        format!(
            "UPDATE {{p}}spells_new SET mana = 0, cast_time = 500, recovery_time = 0, recast_time = 0, {} WHERE id = 202",
            classes.join(", ")
        ),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let name = "Castbegbot";
        let mut bot = st.new_character("castbegbot", name).await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        for t in ["character_spells", "character_memmed_spells"] {
            c.query_drop(format!(
                "INSERT INTO {p}{t} (id, slot_id, spell_id) SELECT id, 0, 202 FROM {p}character_data WHERE name = '{name}'"
            ))
            .await
            .unwrap();
        }
        st.enter(&mut bot, name).await;
        let me = u32::from(bot.with_model(|m| m.me.id));
        bot.target_id(bot.with_model(|m| m.me.id));
        eq_bot::time::sleep(Duration::from_millis(800)).await;
        bot.cast_spell(202, me, 0);

        let q = format!(
            "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7b2:cast_begin' LIMIT 1"
        );
        let mut v: Option<String> = None;
        for _ in 0..50 {
            v = c.query_first(q.clone()).await.unwrap();
            if v.is_some() {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(v, Some(format!("202 {me} {me}")));
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
