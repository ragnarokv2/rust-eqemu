//! More quest events that no scenario names, raised by a GM bot and by what the global player script does
//! to it: the experience and level events of `#set level`, a player's timer being started, paused, resumed and
//! stopped, entity variables, crystals and an alternate currency. A `global_player.lua` written into the
//! stack's quest directory (the zone's watcher loads it) answers each with a text that carries the event's
//! name. Each runs a real stack (scratch tables) with bots speaking the RoF2 wire; they skip without
//! `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

/// The Lua of the global player script: a text for each event, and on connect the calls that raise the
/// timer, entity variable, crystal and currency events (each in a `pcall`, one failing call does not stop the
/// rest).
const SCRIPT: &str = r#"
function event_connect(e)
  pcall(function() e.self:SetTimer("g7t", 600000) end)
  pcall(function() e.self:PauseTimer("g7t") end)
  pcall(function() e.self:ResumeTimer("g7t") end)
  pcall(function() e.self:StopTimer("g7t") end)
  pcall(function() e.self:SetEntityVariable("g7v", "1") end)
  pcall(function() e.self:SetEntityVariable("g7v", "2") end)
  pcall(function() e.self:DeleteEntityVariable("g7v") end)
  pcall(function() e.self:AddCrystals(5, 0) end)
  pcall(function() e.self:AddAlternateCurrencyValue(1, 3) end)
end
function event_timer_start(e) e.self:Message(15, "g7b event timer_start") end
function event_timer_pause(e) e.self:Message(15, "g7b event timer_pause") end
function event_timer_resume(e) e.self:Message(15, "g7b event timer_resume") end
function event_timer_stop(e) e.self:Message(15, "g7b event timer_stop") end
function event_entity_variable_set(e) e.self:Message(15, "g7b event entity_variable_set") end
function event_entity_variable_update(e) e.self:Message(15, "g7b event entity_variable_update") end
function event_entity_variable_delete(e) e.self:Message(15, "g7b event entity_variable_delete") end
function event_crystal_gain(e) e.self:Message(15, "g7b event crystal_gain") end
function event_alt_currency_gain(e) e.self:Message(15, "g7b event alt_currency_gain") end
function event_exp_gain(e) e.self:Message(15, "g7b event exp_gain") end
function event_level_up(e) e.self:Message(15, "g7b event level_up") end
function event_level_down(e) e.self:Message(15, "g7b event level_down") end
"#;

/// Timers, entity variables, crystals and a currency on connect; the experience and level events of `#set level`.
#[test]
fn group7_player_events_of_timers_variables_currency_and_experience() {
    run_with(
        // alternate currency 1 is the ration (the table is an empty copy: no currency, no event)
        vec![
            "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1425".to_string(),
            "INSERT INTO {p}alternate_currency (id, item_id) VALUES (1, 1425)".to_string(),
        ],
        |st| async move {
            // the stack's quest directory (see common: eq-bot-quests-<pid>)
            let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
            let global = qdir.join("quests").join("global");
            std::fs::create_dir_all(&global).unwrap();
            std::fs::write(global.join("global_player.lua"), SCRIPT).unwrap();
            // the watcher has seen the file
            eq_bot::time::sleep(Duration::from_millis(3000)).await;

            let name = "Eventgmb";
            let mut gm = st.new_gm("eventgmb", name).await;
            {
                let p = st.prefix.clone();
                st.conn()
                    .await
                    .query_drop(format!(
                        "UPDATE {p}character_data SET level = 5 WHERE name = '{name}'"
                    ))
                    .await
                    .unwrap();
            }
            st.enter(&mut gm, name).await;
            let seen = |text: &'static str| {
                let gm = &gm;
                async move {
                    gm.wait_until(
                        move |m| m.texts.iter().any(|t| t.contains(text)),
                        Duration::from_secs(10),
                    )
                    .await
                    .unwrap_or_else(|_| panic!("the script says {text:?}"));
                }
            };
            for text in [
                "g7b event timer_start",
                "g7b event timer_pause",
                "g7b event timer_resume",
                "g7b event timer_stop",
                "g7b event entity_variable_set",
                "g7b event entity_variable_update",
                "g7b event entity_variable_delete",
                "g7b event crystal_gain",
                "g7b event alt_currency_gain",
            ] {
                seen(text).await;
            }
            gm.say("#set level 9");
            seen("g7b event level_up").await;
            // SetEXP raises EVENT_EXP_GAIN; `#set level` is a SetLevel (it sets the experience without it)
            gm.say("#set exp exp 123456");
            seen("g7b event exp_gain").await;
            gm.say("#set level 3");
            seen("g7b event level_down").await;
            gm.camp(Duration::from_millis(500)).await.expect("camp");
            let _ = std::fs::remove_file(global.join("global_player.lua"));
        },
    );
}
