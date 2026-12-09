//! `eq.modify_npc_stat(stat, value)` on the NPC owner against `NPC::ModifyNPCStat` and `GetNPCStat` (zone/npc.cpp):
//! the stat name is lower-cased, the value goes through `Strings::ToInt` / `ToFloat`, every call leaves the entity
//! variable `modify_stat_<lower-case name>`, `attack_delay` is multiplied by 100, `min_hit` / `max_hit` pull each
//! other along, `level` changes the live level and not the original one `GetNPCStat` reads, the charm and default
//! names of the setter and the getter differ (`charm_min_dmg` / `charm_min_hit`), and an unknown name only leaves
//! the entity variable. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::npc_harness::{npc_type_sql, phase, run_npc};

const OWNER: u32 = 1900211;

/// (stat as given, value, `GetNPCStat` name, what it reads)
const STATS: &[(&str, &str, &str, &str)] = &[
    ("AC", "112", "ac", "112"),
    ("str", "77", "str", "77"),
    ("sta", "78", "sta", "78"),
    ("agi", "79", "agi", "79"),
    ("dex", "80", "dex", "80"),
    ("wis", "81", "wis", "81"),
    ("int", "82", "int", "82"),
    ("cha", "84", "cha", "84"),
    ("max_hp", "5000", "max_hp", "5000"),
    ("max_mana", "900", "max_mana", "900"),
    ("mr", "11", "mr", "11"),
    ("fr", "12", "fr", "12"),
    ("cr", "13", "cr", "13"),
    ("cor", "14", "cor", "14"),
    ("pr", "15", "pr", "15"),
    ("dr", "16", "dr", "16"),
    ("phr", "17", "phr", "17"),
    ("runspeed", "2.5", "runspeed", "2.5"),
    ("attack_speed", "1.5", "attack_speed", "1.5"),
    // the value is in tenths of a second: x 100
    ("attack_delay", "31", "attack_delay", "3100"),
    ("atk", "90", "atk", "90"),
    ("accuracy", "91", "accuracy", "91"),
    ("avoidance", "92", "avoidance", "92"),
    ("trackable", "1", "trackable", "1"),
    ("attack_count", "3", "attack_count", "3"),
    ("see_invis", "5", "see_invis", "5"),
    ("see_invis_undead", "6", "see_invis_undead", "6"),
    ("see_hide", "1", "see_hide", "1"),
    ("see_improved_hide", "1", "see_improved_hide", "1"),
    ("hp_regen", "9", "hp_regen", "9"),
    ("hp_regen_per_second", "8", "hp_regen_per_second", "8"),
    ("mana_regen", "7", "mana_regen", "7"),
    ("aggro", "150", "aggro", "150"),
    ("assist", "160", "assist", "160"),
    ("slow_mitigation", "33", "slow_mitigation", "33"),
    ("healscale", "1.25", "healscale", "1.25"),
    ("spellscale", "1.75", "spellscale", "1.75"),
    ("heroic_strikethrough", "4", "heroic_strikethrough", "4"),
    ("keeps_sold_items", "true", "keeps_sold_items", "1"),
    // the setters are named `charm_min_dmg` ... and the getters `charm_min_hit` ...
    ("charm_ac", "21", "charm_ac", "21"),
    ("charm_min_dmg", "22", "charm_min_hit", "22"),
    ("charm_max_dmg", "23", "charm_max_hit", "23"),
    ("charm_attack_delay", "24", "charm_attack_delay", "24"),
    ("charm_accuracy_rating", "25", "charm_accuracy", "25"),
    ("charm_avoidance_rating", "26", "charm_avoidance", "26"),
    ("charm_atk", "27", "charm_atk", "27"),
    // not a stat: only the entity variable
    ("bogus", "5", "bogus", "0"),
];

#[test]
fn modify_npc_stat_of_the_owner() {
    let tweaks = vec![npc_type_sql(OWNER, "Oestat", "", "")];
    run_with(tweaks, |st| async move {
        let mut setup: Vec<String> = STATS
            .iter()
            .map(|(s, v, _, _)| format!("eq.modify_npc_stat('{s}', '{v}')"))
            .collect();
        // `_int` is `int` again; min_hit then max_hit pull each other; level is the live level only
        setup.extend(
            [
                "eq.modify_npc_stat('_int', '83')",
                "eq.modify_npc_stat('min_hit', '40')",
                "eq.modify_npc_stat('max_hit', '60')",
                "eq.modify_npc_stat('level', '30')",
            ]
            .map(String::from),
        );
        let mut cases: Vec<(String, String)> = STATS
            .iter()
            .filter(|(s, ..)| !["int"].contains(s))
            .map(|(_, _, g, w)| (format!("e.self:GetNPCStat('{g}')"), (*w).to_string()))
            .collect();
        cases.extend(
            [
                ("e.self:GetNPCStat('int')", "83"),
                ("e.self:GetNPCStat('min_hit')", "40"),
                ("e.self:GetNPCStat('max_hit')", "60"),
                // the live level changes, the original one (GetNPCStat) does not
                ("e.self:GetLevel()", "30"),
                ("e.self:GetNPCStat('level')", "5"),
                // the stat name is lower-cased for the variable, the value kept as given
                ("e.self:GetEntityVariable('modify_stat_ac')", "112"),
                (
                    "e.self:GetEntityVariable('modify_stat_keeps_sold_items')",
                    "true",
                ),
                ("e.self:GetEntityVariable('modify_stat_bogus')", "5"),
                ("e.self:GetMaxHP()", "5000"),
            ]
            .map(|(e, w)| (e.to_string(), w.to_string())),
        );
        let phases = vec![crate::npc_harness::Phase { setup, cases }];
        let _ = phase;
        run_npc(&st, "Statgm", &[OWNER], OWNER, &phases).await;
    });
}
