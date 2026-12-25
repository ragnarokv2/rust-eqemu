//! `eq.whisper` and `eq.send_channel_message` against `QuestManager::whisper` and `SendChannelMessage`
//! (zone/questmgr.cpp, lua_general.cpp). `whisper` is a Chat::EchoChat1 message to the initiator, "<clean name of the
//! owner> whispers, '<text>'"; `send_channel_message` sends a channel message to world, which hands it to the
//! players of that channel (OOC 5, from nobody, from a player, and a tell to a player by name). Runs a real stack;
//! skips without `EQEMU_SERVER_DIR`.

use std::time::Duration;

use crate::common::*;
use crate::npc_harness::npc_type_sql;

const TYPE: u32 = 1900271;

const NPC: &str = "function event_say(e)\n\
  if e.message == 'oe-whisper' then eq.whisper('psst, a secret') end\n\
end\n";

const PLAYER: &str = "function event_say(e)\n\
  if e.message == 'oe-chan' then\n\
    eq.send_channel_message(5, 0, 0, 100, 'oe-from-world')\n\
    eq.send_channel_message(e.self, 5, 0, 0, 100, 'oe-from-player')\n\
    eq.send_channel_message(e.self, e.self:GetCleanName(), 7, 0, 0, 100, 'oe-tell')\n\
  end\n\
end\n";

#[test]
fn whisper_and_channel_messages() {
    let files = [
        ("global/global_npc.lua", NPC.to_string()),
        ("global/global_player.lua", PLAYER.to_string()),
    ];
    let tweaks = vec![npc_type_sql(TYPE, "Oewhisperer", "", "")];
    run_with_quests(tweaks, &files, |st| async move {
        let mut gm = st.new_gm("chatgm", "Chatgm").await;
        st.enter(&mut gm, "Chatgm").await;
        gm.say(&format!("#npctypespawn {TYPE}"));
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        // talk to the NPC (the player's target hears it)
        for _ in 0..20 {
            if gm.target_name("Oewhisperer") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(500)).await;
        }
        gm.say("oe-whisper");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        gm.say("oe-chan");
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let m = gm.model();
        let said: Vec<String> = m
            .chat
            .iter()
            .map(|c| format!("{}|{}|{}|{}", c.sender, c.target, c.channel, c.text))
            .collect();
        assert!(
            m.texts
                .iter()
                .any(|t| t == "Oewhisperer whispers, 'psst, a secret'"),
            "whisper: {:?}",
            m.texts
        );
        for want in ["oe-from-world", "oe-from-player", "oe-tell"] {
            assert!(
                said.iter().any(|s| s.ends_with(want)),
                "{want} did not arrive: {said:?}"
            );
        }
        // who sent what, on which channel (5 ooc, 7 tell)
        assert!(
            said.iter().any(|s| s == "Chatgm||5|oe-from-player"),
            "{said:?}"
        );
        assert!(
            said.iter()
                .any(|s| s.starts_with("Chatgm|") && s.ends_with("|7|oe-tell")),
            "{said:?}"
        );
        eprintln!("CHATLINES {said:?}");
    });
}
