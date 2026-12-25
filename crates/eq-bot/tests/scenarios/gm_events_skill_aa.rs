//! Quest events of skills and AAs raised by a GM bot: swinging at an NPC (EVENT_USE_SKILL: `skill_id`,
//! `skill_level`; zone/lua_parser_events.cpp handle_player_use_skill) and `#grantaa` on itself (EVENT_AA_BUY of
//! every rank granted: `aa_cost` 0, `aa_id`, `aa_previous_id`, `aa_next_id`; handle_player_aa_buy). The
//! player script records them in data buckets. Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_use_skill(e) eq.set_data("g7k:use_skill", e.skill_id .. " " .. e.skill_level) end
function event_aa_buy(e) eq.set_data("g7k:aa_buy", e.aa_cost .. " " .. (e.aa_id > 0 and "id" or "noid")) end
"#;

#[test]
fn group7_use_skill_and_aa_buy_events() {
    run_with(
        vec![
            "UPDATE {p}npc_types SET mindmg = 0, maxdmg = 0".to_string(),
            // one AA with two ranks: Eyes Wide Open (the AA tables are empty copies)
            "INSERT INTO {p}aa_ability SELECT * FROM aa_ability WHERE id = 938".to_string(),
            "INSERT INTO {p}aa_ranks SELECT * FROM aa_ranks WHERE id IN (12636, 12637)".to_string(),
            "INSERT INTO {p}aa_rank_effects SELECT * FROM aa_rank_effects WHERE rank_id IN (12636, 12637)".to_string(),
            "UPDATE {p}aa_ranks SET expansion = 0".to_string(),
            // (a real prerequisite table must not be empty: the zone then loads no AA at all)
            "INSERT INTO {p}aa_rank_prereqs (rank_id, aa_id, points) VALUES (12637, 938, 1)".to_string(),
        ],
        |st| async move {
            let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
            let global = qdir.join("quests").join("global");
            std::fs::create_dir_all(&global).unwrap();
            std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
            eq_bot::time::sleep(Duration::from_millis(3000)).await;

            let mut gm = st.new_gm("skillaagm", "Skillaagm").await;
            st.enter(&mut gm, "Skillaagm").await;
            let p = st.prefix.clone();
            let mut c = st.conn().await;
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
            // every swing checks the skill (EVENT_USE_SKILL), hit or miss
            eq_bot::time::sleep(Duration::from_secs(8)).await;
            gm.auto_attack(false);
            // the GM grants itself every AA
            let me = gm.with_model(|m| m.me.id);
            gm.target_id(me);
            eq_bot::time::sleep(Duration::from_millis(800)).await;
            gm.say("#grantaa");
        eq_bot::time::sleep(Duration::from_secs(2)).await;

            for (key, check) in [("g7k:use_skill", false), ("g7k:aa_buy", true)] {
                let q = format!(
                    "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%{key}' LIMIT 1"
                );
                let mut v: Option<String> = None;
                for _ in 0..50 {
                    v = c.query_first(q.clone()).await.unwrap();
                    if v.is_some() {
                        break;
                    }
                    eq_bot::time::sleep(Duration::from_millis(200)).await;
                }
                let v = v.unwrap_or_else(|| panic!("no bucket {key}"));
                if check {
                    assert_eq!(v, "0 id", "{key}");
                } else {
                    // the skill of a melee swing and its value: two numbers
                    assert_eq!(
                        v.split(' ').filter(|s| s.parse::<u32>().is_ok()).count(),
                        2,
                        "{key}: {v}"
                    );
                }
            }
            let _ = std::fs::remove_file(global.join("global_player.lua"));
        },
    );
}
