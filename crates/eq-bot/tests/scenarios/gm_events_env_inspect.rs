//! EVENT_ENVIRONMENTAL_DAMAGE and EVENT_INSPECT: a bot tells the zone it stands in lava (OP_EnvDamage, 31 bytes:
//! RoF2 EnvDamage2_Struct, 39 bytes: the damage at 6, the type at 26) and a GM bot inspects a treasure chest (an NPC of class 62, OP_LDoNInspect).
//! The player script records what upstream passes (zone/lua_parser_events.cpp:
//! handle_player_environmental_damage: `env_damage`, `env_damage_type`, `env_final_damage`;
//! handle_player_inspect: `other`, the chest). Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_environmental_damage(e)
  eq.set_data("g7e:env_damage", e.env_damage .. " " .. e.env_damage_type .. " " .. e.env_final_damage)
end
function event_inspect(e) eq.set_data("g7e:inspect", e.other:GetName()) end
"#;

async fn bucket(st: &Stack, key: &str) -> Option<String> {
    let p = &st.prefix;
    let mut c = st.conn().await;
    let q = format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%{key}' LIMIT 1");
    for _ in 0..50 {
        let v: Option<String> = c.query_first(q.clone()).await.unwrap();
        if v.is_some() {
            return v;
        }
        eq_bot::time::sleep(Duration::from_millis(200)).await;
    }
    None
}

fn write_player() -> std::path::PathBuf {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
    global
}

/// Lava for 7 points: the character takes them (Character:EnvironmentDamageMulipliter 1).
#[test]
fn group7_environmental_damage_event() {
    run_with(vec![], |st| async move {
        let global = write_player();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("envevbot", "Envevbot").await;
        st.enter(&mut bot, "Envevbot").await;
        let mut b = vec![0u8; 39];
        b[6..10].copy_from_slice(&7u32.to_le_bytes());
        b[26] = 250;
        bot.send_raw(ops::OP_EnvDamage, b);
        assert_eq!(
            bucket(&st, "g7e:env_damage").await.as_deref(),
            Some("7 250 7")
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}

/// A treasure chest (class 62) inspected by a GM.
#[test]
fn group7_inspect_event() {
    let tweaks = vec![
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype) VALUES (1900071, 'a_g7_chest', 1, 1, 62, 10, 0, 1)".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let global = write_player();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut gm = st.new_gm("inspectgm", "Inspectgm").await;
        st.enter(&mut gm, "Inspectgm").await;
        let known: std::collections::HashSet<u16> =
            gm.with_model(|m| m.spawns.keys().copied().collect());
        gm.say("#npctypespawn 1900071");
        gm.wait_until(
            |m| m.spawns.keys().any(|k| !known.contains(k)),
            Duration::from_secs(10),
        )
        .await
        .expect("the chest spawns");
        let chest = gm
            .with_model(|m| m.spawns.keys().copied().find(|k| !known.contains(k)))
            .unwrap();
        gm.target_id(chest);
        eq_bot::time::sleep(Duration::from_millis(800)).await;
        gm.send_raw(ops::OP_LDoNInspect, vec![]);
        let v = bucket(&st, "g7e:inspect").await.expect("the inspect event");
        assert!(v.starts_with("a_g_chest"), "{v}");
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
