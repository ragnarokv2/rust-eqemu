//! `Client:QuestReadBook(text, type)` and `Client:ReadBookByName(name, type)` (lua_client.cpp, gate G7): a player
//! script makes the client read a text and a book of the `books` table; each is an OP_ReadBook packet to the
//! client, which the bot counts. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

async fn wait_key(c: &mut mysql_async::Conn, p: &str, key: &str) -> HashMap<String, String> {
    let mut have: HashMap<String, String> = HashMap::new();
    for _ in 0..100 {
        let rows: Vec<(String, String)> = c
            .query(format!(
                "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
            ))
            .await
            .unwrap();
        have = rows
            .into_iter()
            .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v))
            .collect();
        if have.contains_key(key) {
            break;
        }
        eq_bot::time::sleep(Duration::from_millis(300)).await;
    }
    assert!(have.contains_key(key), "{key} never answered");
    have
}

#[test]
fn group7c_client_books() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks = vec![
        "INSERT INTO {p}books (id, name, txtfile, language) VALUES (9091, 'g7cbook', 'A page of the G7c book.', 0)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let script = r#"function event_command(e)
  local me = e.self
  if e.command == 'g7cbk1' then
    me:QuestReadBook('A page of text.', 1)
  elseif e.command == 'g7cbk2' then
    me:ReadBookByName('g7cbook', 1)
  end
  eq.set_data('g7c:done' .. e.command, '1')
end
"#;
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("bookbot", "Bookbot").await;
        st.enter(&mut bot, "Bookbot").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        let start = bot.op_count(eq_rof2::ops::OP_ReadBook);
        bot.say("#g7cbk1");
        wait_key(&mut c, &p, "doneg7cbk1").await;
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        let after_text = bot.op_count(eq_rof2::ops::OP_ReadBook);
        bot.say("#g7cbk2");
        wait_key(&mut c, &p, "doneg7cbk2").await;
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        let after_book = bot.op_count(eq_rof2::ops::OP_ReadBook);
        assert!(
            after_text > start,
            "QuestReadBook sent no OP_ReadBook ({start} -> {after_text})"
        );
        assert!(
            after_book > after_text,
            "ReadBookByName sent no OP_ReadBook ({after_text} -> {after_book})"
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
