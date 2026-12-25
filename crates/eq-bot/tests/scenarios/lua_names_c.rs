//! questmgr.cpp: quest globals and factions from an NPC's script. A global NPC script (`global/global_npc.lua`) hears
//! the GM say a word beside a standing dummy and calls `eq.target_global` (a quest global of the character, row in
//! `quest_globals`), `eq.delete_global` (the rows of that name the NPC and the character may see go) and
//! `eq.faction_value` (the NPC's faction toward the character on the scale 1 scowls .. 9 ally; 5 for an NPC with no
//! faction). Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use crate::merc_common::{dummy_type, spawn_dummy};
use common::*;
use mysql_async::prelude::Queryable;

const NPC_SCRIPT: &str = r#"
function event_say(e)
  if e.message == "set" then
    eq.target_global("ngvar", "ngvalue", "M10", 0, e.other:CharacterID(), eq.get_zone_id())
  elseif e.message == "del" then
    eq.delete_global("ngvar")
  elseif e.message == "faction" then
    e.other:Message(15, "FACTION " .. eq.faction_value())
  end
end
"#;

#[test]
fn an_npc_script_sets_and_deletes_a_quest_global_and_reads_the_faction() {
    let tweaks = vec![
        dummy_type(1900092, "Dummy_NamesC"),
        dummy_type(1900093, "Raider_NamesC"),
        "INSERT INTO {p}faction_list (id, name, base) VALUES (99002, 'names raiders', -2000)".to_string(),
        "INSERT INTO {p}npc_faction (id, name, primaryfaction, ignore_primary_assist) VALUES (99002, 'names raiders', 99002, 0)".to_string(),
        "UPDATE {p}npc_types SET npc_faction_id = 99002 WHERE id = 1900093".to_string(),
    ];
    run_with_quests(
        tweaks,
        &[("global/global_npc.lua", NPC_SCRIPT.to_string())],
        |st| async move {
            let mut gm = st.new_gm("namescgm", "Namescgm").await;
            st.enter(&mut gm, "Namescgm").await;
            let p = st.prefix.clone();
            let mut c = st.conn().await;
            let char_id: u32 = c
                .query_first(format!(
                    "SELECT id FROM {p}character_data WHERE name = 'Namescgm'"
                ))
                .await
                .unwrap()
                .expect("the character");
            let dummy = spawn_dummy(&mut gm, 1900092, "Dummy_NamesC").await;
            gm.target_id(dummy);
            eq_bot::time::sleep(Duration::from_secs(1)).await;
            // a quest global of the character, with the duration
            gm.say("set");
            let mut row = None;
            for _ in 0..20 {
                row = c
                    .query_first::<(String, u32, u32), _>(format!(
                        "SELECT value, charid, npcid FROM {p}quest_globals WHERE name = 'ngvar'"
                    ))
                    .await
                    .unwrap();
                if row.is_some() {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(500)).await;
            }
            assert_eq!(
                row,
                Some(("ngvalue".to_string(), char_id, 0)),
                "the global is set"
            );
            // and gone again
            gm.say("del");
            let mut left = 1u64;
            for _ in 0..20 {
                left = c
                    .query_first::<u64, _>(format!(
                        "SELECT COUNT(*) FROM {p}quest_globals WHERE name = 'ngvar'"
                    ))
                    .await
                    .unwrap()
                    .unwrap();
                if left == 0 {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(500)).await;
            }
            assert_eq!(left, 0, "the global is deleted");
            // an NPC with no faction is indifferent (5), one of a faction that scowls at everyone is 1
            let ask = |gm: &eq_bot::Bot| {
                let seen =
                    gm.with_model(|m| m.texts.iter().filter(|t| t.starts_with("FACTION ")).count());
                gm.say("faction");
                seen
            };
            let seen = ask(&gm);
            gm.wait_until(
                move |m| m.texts.iter().filter(|t| t.starts_with("FACTION ")).count() > seen,
                Duration::from_secs(10),
            )
            .await
            .expect("the faction of the dummy");
            let neutral = gm
                .with_model(|m| {
                    m.texts
                        .iter()
                        .rev()
                        .find(|t| t.starts_with("FACTION "))
                        .cloned()
                })
                .unwrap();
            assert_eq!(neutral, "FACTION 5");
            let raider = spawn_dummy(&mut gm, 1900093, "Raider_NamesC").await;
            gm.target_id(raider);
            eq_bot::time::sleep(Duration::from_secs(1)).await;
            let seen = ask(&gm);
            gm.wait_until(
                move |m| m.texts.iter().filter(|t| t.starts_with("FACTION ")).count() > seen,
                Duration::from_secs(10),
            )
            .await
            .expect("the faction of the raider");
            let hostile = gm
                .with_model(|m| {
                    m.texts
                        .iter()
                        .rev()
                        .find(|t| t.starts_with("FACTION "))
                        .cloned()
                })
                .unwrap();
            assert_eq!(hostile, "FACTION 1");
            gm.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}
