//! EVENT_READ_ITEM: a bot reads a Tattered Note (item 18797, book KiltNote1) in its inventory (OP_ReadBook, the
//! RoF2 BookRequest_Struct: 8216 bytes). The player script records what upstream passes
//! (zone/lua_parser_events.cpp: handle_player_read_item: `text_file` (the book's text, from the books table), `item_id`, `book_text`). Runs a real stack
//! (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_read_item(e)
  eq.set_data("g7r:read_item", e.text_file .. " " .. e.item_id .. " " .. (#e.book_text > 0 and "text" or "empty"))
end
"#;

#[test]
fn group7_read_item_event() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 18797".to_string(),
        "INSERT INTO {p}books SELECT * FROM books WHERE name = 'KiltNote1'".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let name = "Readevbot";
        let mut bot = st.new_character("readevbot", name).await;
        give(&st, name, 23, 18797, 1).await;
        st.enter(&mut bot, name).await;
        let mut b = vec![0u8; 8216];
        // window 0; the item's slot (typeless: slot 23); type 1 (a book); target 0; can_cast 0, can_scribe 0
        b[4..6].copy_from_slice(&23i16.to_le_bytes());
        b[6..8].copy_from_slice(&(-1i16).to_le_bytes());
        b[8..10].copy_from_slice(&(-1i16).to_le_bytes());
        b[12..16].copy_from_slice(&1u32.to_le_bytes());
        b[22..22 + 9].copy_from_slice(b"KiltNote1");
        bot.send_raw(ops::OP_ReadBook, b);

        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let q = format!(
            "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7r:read_item' LIMIT 1"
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
            Some("Reminder for a Shadowed Ball.^ 18797 text")
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
