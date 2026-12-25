//! The message calls of `Client` (gate G7): a player script sends the bot a coloured text (`SendColoredText`), two
//! string-id messages (`MessageString`, `Message_StringID`) and a dialogue window (`DialogueWindow`, `DiaWind`); the
//! bot's model shows the special message text, the string ids and the popup. Runs a real stack (scratch tables);
//! skips without `EQEMU_SERVER_DIR`.

use std::time::Duration;

use crate::common::*;

#[test]
fn group7c_client_messages() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run(|st| async move {
        let script = r#"function event_command(e)
  local me = e.self
  if e.command == 'g7cms1' then
    me:SendColoredText(15, 'g7c-colored')
    me:MessageString(15, 1234)
    me:Message_StringID(15, 1235)
  elseif e.command == 'g7cms2' then
    me:DialogueWindow('g7c-dialogue')
  elseif e.command == 'g7cms3' then
    me:DiaWind('g7c-diawind')
  end
end
"#;
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("msgbot", "Msgbot").await;
        st.enter(&mut bot, "Msgbot").await;
        let mut ev = bot.events();
        bot.say("#g7cms1");
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        bot.say("#g7cms2");
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        bot.say("#g7cms3");
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut windows: Vec<String> = Vec::new();
        while let Ok(e) = ev
            .wait_for(
                |e| matches!(e, eq_bot::Event::Window(..)),
                Duration::from_millis(500),
            )
            .await
        {
            if let eq_bot::Event::Window(_, text) = e {
                windows.push(text);
            }
        }
        let mut bad: Vec<String> = Vec::new();
        if !bot.with_model(|m| m.texts.iter().any(|t| t.contains("g7c-colored"))) {
            bad.push("SendColoredText: the bot got no special message 'g7c-colored'".into());
        }
        for id in [1234, 1235] {
            if !bot.with_model(|m| m.messages.contains(&id)) {
                bad.push(format!("string id {id} never reached the bot"));
            }
        }
        for want in ["g7c-dialogue", "g7c-diawind"] {
            if !windows.iter().any(|w| w.contains(want)) {
                bad.push(format!("no popup window with {want:?} (got {windows:?})"));
            }
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
