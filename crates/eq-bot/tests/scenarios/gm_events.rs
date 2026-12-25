//! Quest events that no scenario names, raised by what a GM bot does: logging in and out, saying a GM command,
//! a level up and the spell book commands. A `global_player.lua` written into the stack's quest directory
//! (the zone's watcher loads it) answers each with a text that carries the event's name. Each runs a real
//! stack (scratch tables) with bots speaking the RoF2 wire; they skip without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_bot::scenario::gm_say;
use mysql_async::prelude::Queryable;

/// The Lua of the global player script: a text for every event the scenario raises, and a data bucket for the
/// one a camping player cannot read.
const SCRIPT: &str = r#"
function event_connect(e)
  e.self:Message(15, "g7 event connect")
end
function event_gm_command(e)
  e.self:Message(15, "g7 event gm_command")
end
function event_level_up(e)
  e.self:Message(15, "g7 event level_up")
end
function event_scribe_spell(e)
  e.self:Message(15, "g7 event scribe_spell")
end
function event_memorize_spell(e)
  e.self:Message(15, "g7 event memorize_spell")
end
function event_unmemorize_spell(e)
  e.self:Message(15, "g7 event unmemorize_spell")
end
function event_unscribe_spell(e)
  e.self:Message(15, "g7 event unscribe_spell")
end
function event_disconnect(e)
  eq.set_data("g7:disconnect", "1")
end
"#;

/// Connect, GM command, level up, the four spell book events and disconnect. Before, `#unscribespell` raised no
/// EVENT_UNSCRIBE_SPELL (only the client's OP_DeleteSpell did).
#[test]
fn group7_player_events_of_a_gm_session() {
    // Song: Aria of Innocence (spell 3681), a bard spell
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id IN (3681)".to_string(),
    ];
    run_with(tweaks, |st| async move {
        // the stack's quest directory (see common: eq-bot-quests-<pid>)
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), SCRIPT).unwrap();
        // the watcher has seen the file
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let name = "Eventgm";
        let mut gm = st.new_gm("eventgm", name).await;
        {
            let p = st.prefix.clone();
            st.conn()
                .await
                .query_drop(format!(
                    "UPDATE {p}character_data SET level = 5, class = 8 WHERE name = '{name}'"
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
        seen("g7 event connect").await;
        // any GM command raises EVENT_GM_COMMAND
        gm_say(&gm, "#loc", "Location for Yourself")
            .await
            .expect("#loc");
        seen("g7 event gm_command").await;
        // the level up of `#set level`
        gm.say("#set level 10");
        seen("g7 event level_up").await;
        // the spell book
        gm.say("#scribespell 3681");
        seen("g7 event scribe_spell").await;
        gm.say("#memspell 3681 1");
        seen("g7 event memorize_spell").await;
        gm.say("#unmemspell 3681");
        seen("g7 event unmemorize_spell").await;
        gm.say("#unscribespell 3681");
        seen("g7 event unscribe_spell").await;
        // EVENT_DISCONNECT leaves a bucket behind
        gm.camp(Duration::from_millis(500)).await.expect("camp");
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut n: u32 = 0;
        for _ in 0..25 {
            n = c
                .query_first(format!(
                    "SELECT COUNT(*) FROM {p}data_buckets WHERE `key` LIKE '%g7:disconnect%'"
                ))
                .await
                .unwrap()
                .unwrap_or(0);
            if n > 0 {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(n, 1, "the disconnect script set its bucket");
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
