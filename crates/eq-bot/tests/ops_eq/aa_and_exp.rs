//! `eq.get_aa_name` against `Zone::GetAAName` (zone/zone.cpp: the name of the ability a rank belongs to, "" for
//! rank 0 or an unknown rank) with a real ability of two ranks (Eyes Wide Open), and the experience modifier writes of a character
//! (`eq.set_exp_modifier_by_char_id` / `set_aa_exp_modifier_by_char_id`), read back with the getters of the same
//! scope. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

#[test]
fn aa_names_and_exp_modifiers() {
    // one real ability with two ranks: Eyes Wide Open (the AA tables are empty copies)
    let tweaks = vec![
        "INSERT INTO {p}aa_ability SELECT * FROM aa_ability WHERE id = 938".to_string(),
        "INSERT INTO {p}aa_ranks SELECT * FROM aa_ranks WHERE id IN (12636, 12637)".to_string(),
        "INSERT INTO {p}aa_rank_effects SELECT * FROM aa_rank_effects WHERE rank_id IN (12636, 12637)".to_string(),
        "UPDATE {p}aa_ranks SET expansion = 0".to_string(),
        // the zone loads no AA at all when the prerequisite table is empty
        "INSERT INTO {p}aa_rank_prereqs (rank_id, aa_id, points) VALUES (12637, 938, 1)".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let setup = [
            "local c, z = e.self:CharacterID(), eq.get_zone_id()",
            "eq.set_exp_modifier_by_char_id(c, z, 0.5)",
            "eq.set_aa_exp_modifier_by_char_id(c, z, 0.25)",
        ];
        let cases: Vec<(String, String)> = [
            ("eq.get_aa_name(12636)", "Eyes Wide Open"),
            ("eq.get_aa_name(12637)", "Eyes Wide Open"),
            ("eq.get_aa_name(9999)", ""),
            ("eq.get_aa_name(0)", ""),
            // ZoneDatabase::SetAAEXPModifierByCharID writes the zone cache (1) next to the new aa value, so the second call undid the first
            (
                "eq.get_exp_modifier_by_char_id(e.self:CharacterID(), eq.get_zone_id())",
                "1",
            ),
            (
                "eq.get_aa_exp_modifier_by_char_id(e.self:CharacterID(), eq.get_zone_id())",
                "0.25",
            ),
            // another zone keeps the default of 1
            (
                "eq.get_exp_modifier_by_char_id(e.self:CharacterID(), 1)",
                "1",
            ),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_phased(&st, "Aaexpone", "", &setup, &cases).await;
    });
}
