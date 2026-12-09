//! `eq.*` lookups of seeded rows, against `Zone::GetCurrencyID` / `GetCurrencyItemID` (zone/zone.cpp),
//! `ZoneDatabase::GetFactionName` (zone/zonedb.cpp: "" for an id outside 1..max or with no row),
//! `ZoneDatabase::CountCharacterCorpsesByZoneID` and `QuestManager::getguildnamebyid` ("" for an id of 0 or less).
//! Rows are written into the scratch tables before the zone boots. Runs a real stack; skips without
//! `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;

#[test]
fn lookups_of_seeded_rows() {
    let tweaks = vec![
        "INSERT INTO {p}alternate_currency (id, item_id) VALUES (9101, 1001), (9102, 1002)".to_string(),
        "INSERT INTO {p}faction_list (id, name, base) VALUES (9201, 'Seeded Faction', 0), (9203, 'Third Faction', 0)"
            .to_string(),
        "INSERT INTO {p}character_corpses (id, charid, charname, zone_id) VALUES (91001, 777001, 'Corpseone', 2), (91002, 777001, 'Corpseone', 2), (91003, 777001, 'Corpseone', 3), (91004, 777002, 'Corpsetwo', 2)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let cases: Vec<(String, String)> = [
            ("eq.get_currency_id(1001)", "9101"),
            ("eq.get_currency_id(1002)", "9102"),
            ("eq.get_currency_id(1003)", "0"),
            ("eq.get_currency_id(0)", "0"),
            ("eq.get_currency_item_id(9101)", "1001"),
            ("eq.get_currency_item_id(9102)", "1002"),
            ("eq.get_currency_item_id(9999)", "0"),
            ("eq.get_currency_item_id(0)", "0"),
            ("eq.get_faction_name(9201)", "Seeded Faction"),
            ("eq.get_faction_name(9203)", "Third Faction"),
            // inside the range, no row
            ("eq.get_faction_name(9202)", ""),
            ("eq.get_faction_name(0)", ""),
            ("eq.get_faction_name(-4)", ""),
            ("eq.get_faction_name(99999)", ""),
            ("eq.get_player_corpse_count_by_zone_id(777001, 2)", "2"),
            ("eq.get_player_corpse_count_by_zone_id(777001, 3)", "1"),
            ("eq.get_player_corpse_count_by_zone_id(777002, 2)", "1"),
            ("eq.get_player_corpse_count_by_zone_id(777002, 3)", "0"),
            ("eq.get_player_corpse_count_by_zone_id(0, 2)", "0"),
            ("eq.get_guild_name_by_id(0)", ""),
            ("eq.get_guild_name_by_id(-1)", ""),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_cases(&st, "Lookseed", "", &cases).await;
    });
}
