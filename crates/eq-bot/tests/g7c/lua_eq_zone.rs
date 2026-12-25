//! The `eq.get_zone_*` functions of lua_general.cpp (gate G7): a global player script calls each and leaves the
//! answer in a data bucket; the scenario compares it with the column of the `zone` table row the C++
//! (`ZoneStore::GetZone*`) reads. The getters that take a zone id are asked for three zones; the fog,
//! rain and snow getters for every slot. Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// (function, column, text): `eq.get_zone_x(zone_id)` is the column of the zone's row (`text`: a string column).
const BY_ID: &[(&str, &str, bool)] = &[
    (
        "eq.get_zone_bypass_expansion_check",
        "bypass_expansion_check",
        false,
    ),
    ("eq.get_zone_can_bind", "canbind", false),
    ("eq.get_zone_can_combat", "cancombat", false),
    ("eq.get_zone_can_levitate", "canlevitate", false),
    ("eq.get_zone_cast_outdoor", "castoutdoor", false),
    ("eq.get_zone_content_flags", "content_flags", true),
    (
        "eq.get_zone_content_flags_disabled",
        "content_flags_disabled",
        true,
    ),
    ("eq.get_zone_expansion", "expansion", false),
    (
        "eq.get_zone_experience_multiplier",
        "zone_exp_multiplier",
        false,
    ),
    (
        "eq.get_zone_fast_regen_endurance",
        "fast_regen_endurance",
        false,
    ),
    ("eq.get_zone_fast_regen_hp", "fast_regen_hp", false),
    ("eq.get_zone_fast_regen_mana", "fast_regen_mana", false),
    ("eq.get_zone_flag_needed", "flag_needed", true),
    ("eq.get_zone_fog_density", "fog_density", false),
    ("eq.get_zone_graveyard_id", "graveyard_id", false),
    ("eq.get_zone_gravity", "gravity", false),
    ("eq.get_zone_hotzone", "hotzone", false),
    ("eq.get_zone_idle_when_empty", "idle_when_empty", false),
    ("eq.get_zone_instance_type", "insttype", false),
    ("eq.get_zone_lava_damage", "lava_damage", false),
    ("eq.get_zone_maximum_clip", "maxclip", false),
    ("eq.get_zone_maximum_expansion", "max_expansion", false),
    ("eq.get_zone_maximum_level", "max_level", false),
    ("eq.get_zone_maximum_players", "maxclients", false),
    ("eq.get_zone_minimum_clip", "minclip", false),
    ("eq.get_zone_minimum_expansion", "min_expansion", false),
    ("eq.get_zone_minimum_lava_damage", "min_lava_damage", false),
    ("eq.get_zone_minimum_level", "min_level", false),
    ("eq.get_zone_minimum_status", "min_status", false),
    ("eq.get_zone_note", "note", true),
    (
        "eq.get_zone_npc_maximum_aggro_distance",
        "npc_max_aggro_dist",
        false,
    ),
    ("eq.get_zone_peqzone", "peqzone", false),
    ("eq.get_zone_rule_set", "ruleset", false),
    (
        "eq.get_zone_seconds_before_idle",
        "seconds_before_idle",
        false,
    ),
    ("eq.get_zone_shutdown_delay", "shutdowndelay", false),
    ("eq.get_zone_sky", "sky", false),
    ("eq.get_zone_sky_lock", "skylock", false),
    ("eq.get_zone_suspend_buffs", "suspendbuffs", false),
    ("eq.get_zone_time_type", "time_type", false),
    ("eq.get_zone_time_zone", "timezone", false),
    ("eq.get_zone_type", "type", false),
    ("eq.get_zone_underworld", "underworld", false),
    (
        "eq.get_zone_underworld_teleport_index",
        "underworld_teleport_index",
        false,
    ),
    ("eq.get_zone_walk_speed", "walkspeed", false),
    ("eq.get_zone_ztype", "ztype", false),
    ("eq.get_zone_safe_x", "safe_x", false),
    ("eq.get_zone_safe_y", "safe_y", false),
    ("eq.get_zone_safe_z", "safe_z", false),
    ("eq.get_zone_safe_heading", "safe_heading", false),
];

/// (function, column stem): `eq.get_zone_x(zone_id, slot)`; slot 0 reads the stem, slot n the stem and n
/// (the weather columns start at 1, and slot 0 reads the first).
const BY_SLOT: &[(&str, &str)] = &[
    ("eq.get_zone_fog_blue", "fog_blue"),
    ("eq.get_zone_fog_green", "fog_green"),
    ("eq.get_zone_fog_red", "fog_red"),
    ("eq.get_zone_fog_minimum_clip", "fog_minclip"),
    ("eq.get_zone_fog_maximum_clip", "fog_maxclip"),
    ("eq.get_zone_rain_chance", "rain_chance"),
    ("eq.get_zone_rain_duration", "rain_duration"),
    ("eq.get_zone_snow_chance", "snow_chance"),
    ("eq.get_zone_snow_duration", "snow_duration"),
];

const ZONES: [u32; 3] = [1, 5, 151];

fn column(stem: &str, slot: u32) -> String {
    let weather = stem.starts_with("rain") || stem.starts_with("snow");
    match (slot, weather) {
        (0, true) => format!("{stem}1"),
        (0, false) => stem.to_string(),
        _ => format!("{stem}{slot}"),
    }
}

#[test]
fn group7c_eq_get_zone_functions() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let mut s = String::from("function event_connect(e)\n");
    for z in ZONES {
        for (f, _, _) in BY_ID {
            let k = f.replace('.', "_");
            s += &format!("  eq.set_data(\"g7c:{k}_{z}\", tostring({f}({z})))\n");
        }
        for (f, _) in BY_SLOT {
            let k = f.replace('.', "_");
            for slot in 0..=4 {
                s +=
                    &format!("  eq.set_data(\"g7c:{k}_{z}_{slot}\", tostring({f}({z}, {slot})))\n");
            }
        }
    }
    // the functions of the zone the script runs in
    s += r#"
  eq.set_data("g7c:short", eq.get_zone_short_name())
  eq.set_data("g7c:long", eq.get_zone_long_name())
  eq.set_data("g7c:id", tostring(eq.get_zone_id()))
  eq.set_data("g7c:instance_id", tostring(eq.get_zone_instance_id()))
  eq.set_data("g7c:instance_version", tostring(eq.get_zone_instance_version()))
  eq.set_data("g7c:id_by_name", tostring(eq.get_zone_id_by_name(eq.get_zone_short_name())))
  eq.set_data("g7c:short_by_id", eq.get_zone_short_name_by_id(eq.get_zone_id()))
  eq.set_data("g7c:long_by_id", eq.get_zone_long_name_by_id(eq.get_zone_id()))
  eq.set_data("g7c:long_by_name", eq.get_zone_long_name_by_name(eq.get_zone_short_name()))
  eq.set_data("g7c:id_by_long", tostring(eq.get_zone_id_by_long_name(eq.get_zone_long_name())))
  eq.set_data("g7c:short_by_long", eq.get_zone_short_name_by_long_name(eq.get_zone_long_name()))
  eq.set_data("g7c:weather", tostring(eq.get_zone_weather()))
  eq.set_data("g7c:uptime", tostring(eq.get_zone_uptime()))
  local t = eq.get_zone_time()
  eq.set_data("g7c:time", tostring(t.zone_hour) .. ":" .. tostring(t.zone_minute))
  eq.set_data("g7c:done", "1")
end
"#;
    run(|st| async move {
        std::fs::write(global.join("global_player.lua"), s).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let p = st.prefix.clone();
        let mut bot = st.new_character("zonefnbot", "Zonefnbot").await;
        st.enter(&mut bot, "Zonefnbot").await;
        let mut c = st.conn().await;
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
                .map(|(k, v)| (k.split("g7c:").nth(1).unwrap().to_string(), v))
                .collect();
            if have.contains_key("done") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(have.contains_key("done"), "the script never finished");

        // the columns of the zone's row (version 0), as text
        let mut bad = Vec::new();
        let check = |bad: &mut Vec<String>, key: String, want: Option<String>, text: bool| {
            let got = have.get(&key).cloned().unwrap_or_default();
            let want = want.unwrap_or_default();
            let ok = if text {
                got == want
            } else {
                match (got.parse::<f64>(), want.parse::<f64>()) {
                    (Ok(a), Ok(b)) => (a - b).abs() < 1e-3,
                    _ => false,
                }
            };
            if !ok {
                bad.push(format!("{key}: want {want:?} got {got:?}"));
            }
        };
        for z in ZONES {
            for (f, col, text) in BY_ID {
                let want: Option<Option<String>> = c
                    .query_first(format!(
                        "SELECT CAST(`{col}` AS CHAR) FROM zone WHERE zoneidnumber = {z} AND version = 0"
                    ))
                    .await
                    .unwrap();
                check(
                    &mut bad,
                    format!("{}_{z}", f.replace('.', "_")),
                    want.flatten(),
                    *text,
                );
            }
            for (f, stem) in BY_SLOT {
                for slot in 0..=4u32 {
                    let col = column(stem, slot);
                    let want: Option<Option<String>> = c
                        .query_first(format!(
                            "SELECT CAST(`{col}` AS CHAR) FROM zone WHERE zoneidnumber = {z} AND version = 0"
                        ))
                        .await
                        .unwrap();
                    check(
                        &mut bad,
                        format!("{}_{z}_{slot}", f.replace('.', "_")),
                        want.flatten(),
                        false,
                    );
                }
            }
        }
        assert!(
            bad.is_empty(),
            "{} wrong: {:?}",
            bad.len(),
            &bad[..bad.len().min(30)]
        );

        // the zone the bot is in
        let zid: u32 = c
            .query_first(format!(
                "SELECT zone_id FROM {p}character_data WHERE name = 'Zonefnbot'"
            ))
            .await
            .unwrap()
            .unwrap();
        let (short, long): (String, String) = c
            .query_first(format!(
                "SELECT short_name, long_name FROM zone WHERE zoneidnumber = {zid} AND version = 0"
            ))
            .await
            .unwrap()
            .unwrap();
        let g = |k: &str| have.get(k).cloned().unwrap_or_default();
        assert_eq!(g("short"), short);
        assert_eq!(g("long"), long);
        assert_eq!(g("id"), zid.to_string());
        assert_eq!(g("instance_id"), "0");
        assert_eq!(g("instance_version"), "0");
        assert_eq!(g("id_by_name"), zid.to_string());
        assert_eq!(g("short_by_id"), short);
        assert_eq!(g("long_by_id"), long);
        assert_eq!(g("long_by_name"), long);
        assert_eq!(g("id_by_long"), zid.to_string());
        assert_eq!(g("short_by_long"), short);
        assert!(
            ["0", "1", "2"].contains(&g("weather").as_str()),
            "{}",
            g("weather")
        );
        assert!(g("uptime").parse::<f64>().unwrap() >= 0.0);
        let (h, m) = g("time")
            .split_once(':')
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .unwrap();
        assert!((0..=23).contains(&h.parse::<u32>().unwrap()), "hour {h}");
        assert!((0..60).contains(&m.parse::<u32>().unwrap()), "minute {m}");
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
