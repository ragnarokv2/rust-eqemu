//! Quest events of skills and AAs raised by a GM bot: swinging at an NPC (EVENT_USE_SKILL: `skill_id`,
//! `skill_level`; zone/lua_parser_events.cpp handle_player_use_skill) and `#grantaa` on itself (EVENT_AA_BUY of
//! every rank granted: `aa_cost` 0, `aa_id`, `aa_previous_id`, `aa_next_id`; handle_player_aa_buy). The
//! player script records them in data buckets. Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
mod common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_use_skill(e) eq.set_data("g7k:use_skill", e.skill_id .. " " .. e.skill_level) end
function event_aa_buy(e) eq.set_data("g7k:aa_buy", e.aa_cost .. " " .. (e.aa_id > 0 and "id" or "noid")) end
"#;

#[test]
fn group7_use_skill_and_aa_buy_events() {
    run_with(vec![], |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;

        let mut gm = st.new_gm("skillaagm", "Skillaagm").await;
        st.enter(&mut gm, "Skillaagm").await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let ty: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}npc_types WHERE class = 1 AND level BETWEEN 1 AND 10 ORDER BY id LIMIT 1"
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
        gm.auto_attack(true);
        tokio::time::sleep(Duration::from_secs(6)).await;
        gm.auto_attack(false);
        gm.say("#damage 99999");
        // the GM grants itself every AA
        let me = gm.with_model(|m| m.me.id);
        gm.target_id(me);
        tokio::time::sleep(Duration::from_millis(800)).await;
        gm.say("#grantaa");

        for (key, check) in [("g7k:use_skill", false), ("g7k:aa_buy", true)] {
            let q =
                format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%{key}' LIMIT 1");
            let mut v: Option<String> = None;
            for _ in 0..50 {
                v = c.query_first(q.clone()).await.unwrap();
                if v.is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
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
    });
}
