//! EVENT_FEIGN_DEATH: a monk bot with the Feign Death skill (255: the roll cannot fail) fights an NPC that lives
//! through it, then feigns (OP_FeignDeath): every NPC that hates it is asked whether to forget it
//! (EntityList::ClearFeignAggro: the player's script and the NPC's get the event). The scripts record who
//! heard it. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_feign_death(e) eq.set_data("g7y:player", e.self:GetName()) end
"#;

const NPC: &str = r#"
function event_feign_death(e) eq.set_data("g7y:npc", e.self:GetName()) end
"#;

#[test]
fn group7_feign_death_event() {
    let tweaks = vec![
        // an NPC that lives through the swings and does no harm
        "UPDATE {p}npc_types SET hp = 100000, mindmg = 0, maxdmg = 0, level = 1, AC = 0"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        std::fs::write(global.join("global_npc.lua"), NPC).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let mut gm = st.new_gm("feigngm", "Feigngm").await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        c.query_drop(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 25, 255 FROM {p}character_data WHERE name = 'Feigngm'"
        ))
        .await
        .unwrap();
        // a monk: Client::HasSkill wants a class with a cap for feign death
        c.query_drop(format!(
            "UPDATE {p}character_data SET class = 7 WHERE name = 'Feigngm'"
        ))
        .await
        .unwrap();
        st.enter(&mut gm, "Feigngm").await;
        let ty: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}npc_types WHERE class = 1 ORDER BY race = 36 DESC, id LIMIT 1"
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
        let (nx, ny, nz) = gm.with_model(|m| {
            let s = m.spawns.get(&npc).unwrap();
            (s.info.x, s.info.y, s.info.z)
        });
        gm.move_to_and_wait(nx - 1.0, ny, nz, Duration::from_secs(10))
            .await
            .expect("walk next to it");
        gm.face(nx, ny);
        gm.auto_attack(true);
        eq_bot::time::sleep(Duration::from_secs(4)).await;
        gm.auto_attack(false);
        gm.send_raw(ops::OP_FeignDeath, vec![]);

        for key in ["g7y:player", "g7y:npc"] {
            let q =
                format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%{key}' LIMIT 1");
            let mut v: Option<String> = None;
            for _ in 0..50 {
                v = c.query_first(q.clone()).await.unwrap();
                if v.is_some() {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(200)).await;
            }
            let v = v.unwrap_or_else(|| panic!("no bucket {key}"));
            if key == "g7y:player" {
                assert_eq!(v, "Feigngm");
            } else {
                assert!(v.starts_with("a_sewer_rat"), "{v}");
            }
        }
        let _ = std::fs::remove_file(global.join("global_player.lua"));
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
    });
}
