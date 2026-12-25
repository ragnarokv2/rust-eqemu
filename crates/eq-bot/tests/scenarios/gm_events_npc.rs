//! Quest events of an NPC that a GM bot raises: the GM targets an NPC (EVENT_TARGET_CHANGE of the player) and
//! sends it away with `#depop` (EVENT_DESPAWN of the NPC, EVENT_DESPAWN_ZONE to the zone script). The
//! global scripts written into the stack's quest directory (the zone's watcher loads them) leave data buckets
//! behind. Runs a real stack (scratch tables) with a bot speaking the RoF2 wire; skips without
//! `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_target_change(e)
  e.self:Message(15, "g7c event target_change")
end
"#;

/// EVENT_DESPAWN_ZONE goes to the zone script (`global_zone.lua`), not to the player's.
const ZONE: &str = r#"
function event_despawn_zone(e)
  eq.set_data("g7c:despawn_zone", "1")
end
"#;

const NPC: &str = r#"
function event_despawn(e)
  eq.set_data("g7c:despawn", "1")
end
"#;

/// Target an NPC, then `#depop` it.
#[test]
fn group7_target_change_and_despawn_events() {
    run_with(vec![], |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        std::fs::write(global.join("global_npc.lua"), NPC).unwrap();
        std::fs::write(global.join("global_zone.lua"), ZONE).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let mut gm = st.new_gm("npceventgm", "Npceventgm").await;
        st.enter(&mut gm, "Npceventgm").await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let ty: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}npc_types WHERE class = 1 ORDER BY id LIMIT 1"
            ))
            .await
            .unwrap()
            .expect("an npc type");
        let known: std::collections::HashSet<u16> =
            gm.with_model(|m| m.spawns.keys().copied().collect());
        gm.say(&format!("#npctypespawn {ty}"));
        gm.wait_until(
            |m| m.spawns.keys().any(|k| !known.contains(k)),
            Duration::from_secs(10),
        )
        .await
        .expect("the NPC spawns");
        let npc = gm
            .with_model(|m| m.spawns.keys().copied().find(|k| !known.contains(k)))
            .unwrap();
        gm.target_id(npc);
        gm.wait_until(
            |m| {
                m.texts
                    .iter()
                    .any(|t| t.contains("g7c event target_change"))
            },
            Duration::from_secs(10),
        )
        .await
        .expect("the player script says the target changed");
        gm.say("#depop");
        let mut n: u32 = 0;
        for _ in 0..50 {
            n = c
                .query_first(format!(
                    "SELECT COUNT(*) FROM {p}data_buckets WHERE `key` LIKE '%g7c:despawn%'"
                ))
                .await
                .unwrap()
                .unwrap_or(0);
            if n >= 2 {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(
            n, 2,
            "EVENT_DESPAWN and EVENT_DESPAWN_ZONE set their buckets"
        );
        gm.camp(Duration::from_millis(500)).await.expect("camp");
        let _ = std::fs::remove_file(global.join("global_player.lua"));
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
        let _ = std::fs::remove_file(global.join("global_zone.lua"));
    });
}
