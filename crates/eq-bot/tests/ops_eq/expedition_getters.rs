//! The expedition getters of `eq` (zone/lua_general.cpp lua_get_expedition, lua_get_expedition_by_dz_id,
//! lua_get_expedition_by_zone_instance) and the dynamic zone task calls (`get_dz_task_id`, `end_dz_task`): an
//! expedition made for the player is found by its dynamic zone id and by its zone and instance; an unknown id
//! and the current zone (not an instance) give a null expedition (`GetID` 0, empty name); outside a dynamic zone
//! there is no dz task. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

#[test]
fn expedition_getters_find_by_dz_id_and_by_zone_instance() {
    run_with(vec![], |st| async move {
        let setup = [
            "local exp = eq.create_expedition(eq.get_zone_short_name(), 0, 3600, 'Getter Expedition', 1, 6)",
            "eq.end_dz_task()",
            "eq.end_dz_task(true)",
        ];
        let by_char = "eq.get_expedition_by_char_id(e.self:CharacterID())";
        let cases: Vec<(String, String)> = [
            (format!("{by_char}:GetName()"), "Getter Expedition"),
            (format!("eq.get_expedition_by_dz_id({by_char}:GetID()):GetName()"), "Getter Expedition"),
            (format!("eq.get_expedition_by_dz_id({by_char}:GetID()):GetID() == {by_char}:GetID()"), "true"),
            (format!("(function() local x = {by_char} local y = eq.get_expedition_by_zone_instance(x:GetZoneID(), x:GetInstanceID()) return y:GetID() == x:GetID() and y:GetName() end)()"), "Getter Expedition"),
            // unknown ids are null objects
            ("eq.get_expedition_by_dz_id(4000000000):GetID()".into(), "0"),
            ("eq.get_expedition_by_dz_id(4000000000):GetName()".into(), ""),
            ("eq.get_expedition_by_zone_instance(1, 4000000000):GetID()".into(), "0"),
            // this zone is not an instance
            ("eq.get_expedition():GetID()".into(), "0"),
            // outside a dynamic zone there is no dz task
            ("eq.get_dz_task_id()".into(), "0"),
        ]
        .into_iter()
        .map(|(e, w)| (e, w.to_string()))
        .collect();
        run_phased(&st, "Getterone", "", &setup, &cases).await;
    });
}
