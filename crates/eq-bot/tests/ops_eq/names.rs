//! `eq.*` name and text helpers that no other scenario names, against the C++ tables of `common/emu_constants.cpp`
//! and `common/strings.cpp`: the consider level, environmental damage, LDoN theme, pet command and pet type names
//! (and the strings the C++ gives for a value outside the table), `eq.seconds_to_time` and `eq.time_to_seconds`
//! (`Strings::SecondsToTime` / `TimeToSeconds`), `eq.convert_money_to_string` (`Strings::Money`) and
//! `eq.get_hex_color_code` (the `html_colors` map of `zone/dialogue_window.h`). Runs a real stack; skips without
//! `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;

const CONSIDER: &[&str] = &[
    "Ally",
    "Warmly",
    "Kindly",
    "Amiably",
    "Indifferently",
    "Apprehensively",
    "Dubiously",
    "Threateningly",
    "Scowls",
];
const ENVIRONMENTAL: &[&str] = &["Lava", "Drowning", "Falling", "Trap"];
const LDON: &[&str] = &[
    "Unused",
    "Deepest Guk",
    "Miragul's Menagerie",
    "Mistmoore Catacombs",
    "Rujarkian Hills",
    "Takish-Hiz",
];
const PET_COMMANDS: &[&str] = &[
    "Health Report",
    "Leader",
    "Attack",
    "QAttack",
    "Follow Me",
    "Guard Here",
    "Sit",
    "Sit Down",
    "Stand Up",
    "Stop",
    "Stop On",
    "Stop Off",
    "Taunt",
    "Taunt On",
    "Taunt Off",
    "Hold",
    "Hold On",
    "Hold Off",
    "Greater Hold",
    "Greater Hold On",
    "Greater Hold Off",
    "Spell Hold",
    "Spell Hold On",
    "Spell Hold Off",
    "Focus",
    "Focus On",
    "Focus Off",
    "Feign",
    "Back Off",
    "Get Lost",
    "Guard Me",
    "Regroup",
    "Regroup On",
    "Regroup Off",
    "Max",
];
const PET_TYPES: &[(u32, &str)] = &[
    (0, "Familiar"),
    (1, "Animation"),
    (2, "Normal"),
    (3, "Charmed"),
    (4, "Follow"),
    (5, "Target Lock"),
    (255, "None"),
];

/// `Strings::SecondsToTime(duration)`
fn seconds_to_time(d: i64) -> String {
    if d <= 0 {
        return "Unknown".into();
    }
    let parts = [
        (d / 86400, "Day"),
        ((d % 86400) / 3600, "Hour"),
        ((d % 3600) / 60, "Minute"),
        (d % 60, "Second"),
    ];
    let v: Vec<String> = parts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, u)| format!("{n} {u}{}", if *n == 1 { "" } else { "s" }))
        .collect();
    match v.len() {
        1 => v[0].clone(),
        2 => format!("{} and {}", v[0], v[1]),
        n => format!("{}, and {}", v[..n - 1].join(", "), v[n - 1]),
    }
}

/// `Strings::TimeToSeconds(text)`
fn time_to_seconds(t: &str) -> u64 {
    let t = t.to_lowercase();
    if t.is_empty() || t == "f" {
        return 0;
    }
    let n: u64 = t
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap_or(0);
    if t.contains('s') {
        n
    } else if t.contains('m') {
        n * 60
    } else if t.contains('h') {
        n * 3600
    } else if t.contains('d') {
        n * 86400
    } else if t.contains('y') {
        n * 31556926
    } else {
        0
    }
}

#[test]
fn name_tables_time_and_money_helpers() {
    run_with(vec![], |st| async move {
        let mut cases: Vec<(String, String)> = Vec::new();
        let mut add = |e: String, w: &str| cases.push((e, w.to_string()));
        for v in 0..=11u32 {
            let want = if (1..=9).contains(&v) {
                CONSIDER[v as usize - 1]
            } else {
                ""
            };
            add(format!("eq.get_consider_level_name({v})"), want);
        }
        for v in 248..=255u32 {
            let want = if (250..=253).contains(&v) {
                ENVIRONMENTAL[v as usize - 250]
            } else {
                ""
            };
            add(format!("eq.get_environmental_damage_name({v})"), want);
        }
        for v in 0..=7u32 {
            let want = LDON
                .get(v as usize)
                .copied()
                .unwrap_or("UNKNOWN LDON THEME");
            add(format!("eq.get_ldon_theme_name({v})"), want);
        }
        for v in 0..=36u32 {
            let want = PET_COMMANDS
                .get(v as usize)
                .copied()
                .unwrap_or("UNKNOWN PET COMMAND");
            add(format!("eq.get_pet_command_name({v})"), want);
        }
        for v in [0u32, 1, 2, 3, 4, 5, 6, 100, 255] {
            let want = PET_TYPES
                .iter()
                .find(|(k, _)| *k == v)
                .map_or("UNKNOWN PET TYPE", |(_, n)| n);
            add(format!("eq.get_pet_type_name({v})"), want);
        }
        for d in [
            -5i64, 0, 1, 2, 59, 60, 61, 3599, 3600, 3601, 3661, 86400, 86401, 90000, 90061, 172800,
            266401, 1000000,
        ] {
            add(format!("eq.seconds_to_time({d})"), &seconds_to_time(d));
        }
        for t in [
            "",
            "f",
            "F",
            "30",
            "10s",
            "5m",
            "2h",
            "3d",
            "1y",
            "90M",
            "1hour",
            "10 seconds",
            "7x",
            "2d",
        ] {
            add(
                format!("eq.time_to_seconds(\"{t}\")"),
                &time_to_seconds(t).to_string(),
            );
        }
        // Strings::Money with commas, and "" when every part is zero
        for (t, want) in [
            ("{platinum = 1}", "1 platinum"),
            ("{copper = 5}", "5 copper"),
            ("{platinum = 1, gold = 2}", "1 platinum and 2 gold"),
            (
                "{platinum = 1, gold = 2, silver = 3}",
                "1 platinum, 2 gold, and 3 silver",
            ),
            (
                "{platinum = 1234567, gold = 2, silver = 3, copper = 4}",
                "1,234,567 platinum, 2 gold, 3 silver, and 4 copper",
            ),
            ("{gold = 1, copper = 9}", "1 gold and 9 copper"),
            ("{}", ""),
            ("{platinum = 0}", ""),
        ] {
            add(format!("eq.convert_money_to_string({t})"), want);
        }
        add("eq.convert_money_to_string(5)".into(), "");
        for (n, want) in [
            ("black", "#000000"),
            ("BROWN", "#804000"),
            ("burgundy", "#800000"),
            ("cadet_blue_1", "#4C787E"),
            ("chartreuse", "#8AFB17"),
            ("no_such_colour", ""),
        ] {
            add(format!("eq.get_hex_color_code(\"{n}\")"), want);
        }
        run_cases(&st, "Namesone", "", &cases).await;
    });
}
