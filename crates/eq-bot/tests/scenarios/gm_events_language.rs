//! EVENT_LANGUAGE_SKILL_UP: a bot that knows Barbarian (language 1) at 100 talks in the group chat to a bot that
//! knows none of it: each line has a chance of teaching it (Client::CheckLanguageSkillIncrease: 5 % and a tenth of the
//! difference, 15 % here). The learner's script records the language and its new value
//! (zone/lua_parser_events.cpp: handle_player_language_skill_up: `skill_id`, `skill_value`, `skill_max`). Runs a
//! real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_bot::Event;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_language_skill_up(e) eq.set_data("g7g:language_skill_up", e.skill_id .. " " .. e.skill_value) end
"#;

/// OP_ChannelMessage of the group channel (2) in language 1: the bot's say packet with the language patched in.
fn group_in_language(text: &str) -> Vec<u8> {
    let mut b = eq_bot::wire::channel_message_out(2, "", text);
    // [0][target][0][4 bytes][language u32]
    b[6..10].copy_from_slice(&1u32.to_le_bytes());
    b
}

#[test]
fn group7_language_skill_up_event() {
    run_with(vec![], |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let mut teacher = st.new_character("langteach", "Langteach").await;
        let mut pupil = st.new_character("langpupil", "Langpupil").await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        c.query_drop(format!(
            "REPLACE INTO {p}character_languages (id, lang_id, value) SELECT id, 1, 100 FROM {p}character_data WHERE name = 'Langteach'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "DELETE FROM {p}character_languages WHERE id = (SELECT id FROM {p}character_data WHERE name = 'Langpupil') AND lang_id = 1"
        ))
        .await
        .unwrap();
        st.enter(&mut teacher, "Langteach").await;
        st.enter(&mut pupil, "Langpupil").await;
        let mut pev = pupil.events();
        teacher.group_invite("Langpupil");
        pev.wait_for(
            |e| matches!(e, Event::GroupInvite { .. }),
            Duration::from_secs(5),
        )
        .await
        .expect("group invite");
        pupil.group_accept("Langteach");
        eq_bot::time::sleep(Duration::from_secs(2)).await;

        let q = format!(
            "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7g:language_skill_up' LIMIT 1"
        );
        let mut v: Option<String> = None;
        for _ in 0..80 {
            teacher.send_raw(ops::OP_ChannelMessage, group_in_language("lesson"));
            eq_bot::time::sleep(Duration::from_millis(300)).await;
            v = c.query_first(q.clone()).await.unwrap();
            if v.is_some() {
                break;
            }
        }
        assert_eq!(v.as_deref(), Some("1 1"), "language 1 rose to 1");
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
