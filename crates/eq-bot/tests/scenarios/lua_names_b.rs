//! lua_general.cpp / questmgr.cpp: what an NPC's script does with the zone and the client it talks to. A global NPC
//! script (`global/global_npc.lua`) hears the GM say a word beside a standing dummy and calls `eq.set_sky`
//! (every client gets the new zone data: `OP_NewZone`), `eq.fly_mode` (the initiator's fly mode is sent as an
//! appearance), `eq.voice_tell` (`OP_VoiceMacroOut` to the client named), `eq.do_anim` (the NPC's animation goes
//! out), `eq.track_npc` (the client is told it has found the NPC it is tracking) and `eq.set_next_inc_hp_event`
//! (`EVENT_HP` when the NPC's hit points climb past the mark). Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use crate::merc_common::{dummy_type, spawn_dummy};
use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const NPC_SCRIPT: &str = r#"
function event_say(e)
  if e.message == "sky" then
    eq.set_sky(5)
  elseif e.message == "fly" then
    eq.fly_mode(1)
  elseif e.message == "voice" then
    eq.voice_tell(e.other:GetName(), 2, 1, 0)
  elseif e.message == "anim" then
    eq.do_anim(5, 0, true, 0)
  elseif e.message == "track" then
    eq.track_npc(e.self:GetID())
  elseif e.message == "inc" then
    eq.set_next_inc_hp_event(60)
  end
end
function event_hp(e)
  eq.set_data("names_hpevent", string.format("hp=%d inc=%d", e.hp_event, e.inc_hp_event))
end
"#;

#[test]
fn an_npc_script_changes_the_sky_the_fly_mode_voices_animates_and_tracks() {
    let tweaks = vec![
        dummy_type(1900091, "Dummy_NamesB"),
        "UPDATE {p}npc_types SET hp = 1000 WHERE id = 1900091".to_string(),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 13".to_string(),
    ];
    run_with_quests(
        tweaks,
        &[("global/global_npc.lua", NPC_SCRIPT.to_string())],
        |st| async move {
            let mut gm = st.new_gm("namesbgm", "Namesbgm").await;
            st.enter(&mut gm, "Namesbgm").await;
            let dummy = spawn_dummy(&mut gm, 1900091, "Dummy_NamesB").await;
            gm.target_id(dummy);
            eq_bot::time::sleep(Duration::from_secs(1)).await;
            let count = |gm: &eq_bot::Bot, op: eq_rof2::EmuOp| gm.op_count(op);
            // say a word, wait for the packet it should cause
            for (word, op) in [
                ("sky", ops::OP_NewZone),
                ("fly", ops::OP_SpawnAppearance),
                ("voice", ops::OP_VoiceMacroOut),
                ("anim", ops::OP_Animation),
            ] {
                let before = count(&gm, op);
                gm.say(word);
                assert!(
                    gm.wait_op(op, before, Duration::from_secs(10)).await,
                    "{word}: no {op:?}: {:?}",
                    gm.with_model(|m| m.texts.clone())
                );
            }
            // the dummy stands at the GM's feet: the client has found it
            gm.say("track");
            gm.wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("You have found Dummy NamesB"))
                },
                Duration::from_secs(30),
            )
            .await
            .unwrap_or_else(|_| panic!("tracking: {:?}", gm.with_model(|m| m.texts.clone())));
            // the mark is set while the dummy is still unhurt; then it is wounded and healed fully
            gm.say("inc");
            eq_bot::time::sleep(Duration::from_secs(1)).await;
            gm.target_id(dummy);
            gm.say("#damage 600");
            eq_bot::time::sleep(Duration::from_secs(1)).await;
            gm.say("#castspell 13");
            let p = st.prefix.clone();
            let mut c = st.conn().await;
            let mut value = None;
            for _ in 0..20 {
                value = c
                    .query_first::<String, _>(format!(
                        "SELECT `value` FROM {p}data_buckets WHERE `key` = 'names_hpevent'"
                    ))
                    .await
                    .unwrap();
                if value.is_some() {
                    break;
                }
                eq_bot::time::sleep(Duration::from_secs(1)).await;
            }
            // the mark was 60: the event says which it was, and that it was the rising one
            assert_eq!(value.as_deref(), Some("hp=-1 inc=60"));
            gm.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}
