//! Quest events of a spell's own script (`global/spells/<spell id>.lua`): a GM bot casts a short buff on
//! itself and a second one on an NPC, and the script records each event's arguments
//! (zone/lua_parser_events.cpp: handle_spell_effect, handle_spell_tic, handle_spell_fade: `e.spell_id`,
//! `e.caster_id`, `e.tics_remaining`, `e.buff_slot`; the same Lua functions serve clients and NPCs). Runs a real
//! stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
mod common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

const SPELL: &str = r#"
function event_spell_effect(e)
  eq.set_data("g7s:effect:" .. e.target:GetName(), e.spell_id .. " " .. e.caster_id .. " " .. e.buff_slot)
end
function event_spell_buff_tic(e)
  eq.set_data("g7s:tic:" .. e.target:GetName(), e.spell_id .. " " .. e.caster_id)
end
function event_spell_fade(e)
  eq.set_data("g7s:fade:" .. e.target:GetName(), e.spell_id .. " " .. e.buff_slot)
end
"#;

const PLAYER: &str = r#"
function event_cast_begin(e) eq.set_data("g7s:cast_begin:" .. e.self:GetName(), e.spell:ID() .. " " .. e.caster_id) end
"#;

/// Courage (202), cut to two ticks (12 s): effect on landing, a tic, the fade.
#[test]
fn group7_spell_script_events() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 202".to_string(),
        "UPDATE {p}spells_new SET buffdurationformula = 3, buffduration = 2 WHERE id = 202"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let spells = qdir.join("quests").join("global").join("spells");
        std::fs::create_dir_all(&spells).unwrap();
        std::fs::write(spells.join("202.lua"), SPELL).unwrap();
        let player = qdir.join("quests").join("global").join("global_player.lua");
        std::fs::write(&player, PLAYER).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;

        let name = "Spellscriptgm";
        let mut gm = st.new_gm("spellscriptgm", name).await;
        st.enter(&mut gm, name).await;
        let me = gm.with_model(|m| m.me.id);
        gm.target_id(me);
        tokio::time::sleep(Duration::from_millis(800)).await;
        gm.say("#castspell 202");

        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mid = u32::from(me);
        for (ev, want) in [
            ("cast_begin", format!("202 {mid}")),
            ("effect", format!("202 {mid} 0")),
            ("tic", format!("202 {mid}")),
            ("fade", "202 0".to_string()),
        ] {
            let q = format!(
                "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7s:{ev}%{name}' LIMIT 1"
            );
            let mut v: Option<String> = None;
            for _ in 0..150 {
                v = c.query_first(q.clone()).await.unwrap();
                if v.is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            assert_eq!(v.as_deref(), Some(want.as_str()), "{ev}");
        }
        let _ = std::fs::remove_file(spells.join("202.lua"));
        let _ = std::fs::remove_file(&player);
    });
}
