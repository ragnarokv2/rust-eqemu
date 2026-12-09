//! The instance functions of `eq` against `QuestManager::CreateInstance` and friends (zone/questmgr.cpp) and
//! the `instance_list` / `instance_list_player` rows they write: create, assign the player, look the instance up by
//! zone and version and by character, list the characters and ids, read the version, zone and remaining time,
//! remove the player (one, by character id, all) and destroy it (which leaves the row). Each step is a Lua expression run in order on the
//! connecting player. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;
use mysql_async::prelude::Queryable;

#[test]
fn instances_create_assign_look_up_and_destroy() {
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let zone_id: u32 = st
            .conn()
            .await
            .query_first(format!(
                "SELECT zoneidnumber FROM {p}zone WHERE short_name = 'qeytoqrg' LIMIT 1"
            ))
            .await
            .unwrap()
            .expect("qeytoqrg in the zone table");
        let z = zone_id.to_string();
        let steps: Vec<(String, String)> = [
            // created with version 1 and an hour; a zone that does not exist gives 0
            ("(function() I = eq.create_instance(\"qeytoqrg\", 1, 3600) return I > 0 end)()", "true"),
            ("eq.create_instance(\"no_such_zone\", 0, 60)", "0"),
            ("eq.get_instance_version_by_id(I)", "1"),
            ("eq.get_instance_zone_id_by_id(I)", &z),
            ("(function() local t = eq.get_instance_timer_by_id(I) return t > 3500 and t <= 3600 end)()", "true"),
            ("eq.get_instance_timer_by_id(0)", "0"),
            ("eq.get_instance_timer()", "0"),
            // nobody is assigned yet
            ("eq.get_instance_id(\"qeytoqrg\", 1)", "0"),
            ("tostring(eq.check_instance_by_char_id(I, e.self:CharacterID()))", "false"),
            ("#eq.get_instance_ids(\"qeytoqrg\")", "0"),
            ("#eq.get_characters_in_instance(I)", "0"),
            // the connecting player joins
            ("(function() eq.assign_to_instance(I) return eq.get_instance_id(\"qeytoqrg\", 1) == I end)()", "true"),
            ("eq.get_instance_id(\"qeytoqrg\", 0)", "0"),
            ("eq.get_instance_id_by_char_id(\"qeytoqrg\", 1, e.self:CharacterID()) == I", "true"),
            ("eq.check_instance_by_char_id(I, e.self:CharacterID())", "true"),
            ("(function() local t = eq.get_instance_ids(\"qeytoqrg\") return #t == 1 and t[1] == I end)()", "true"),
            ("(function() local t = eq.get_instance_ids_by_char_id(\"qeytoqrg\", e.self:CharacterID()) return #t == 1 and t[1] == I end)()", "true"),
            ("(function() local t = eq.get_characters_in_instance(I) return #t == 1 and t[1] == e.self:CharacterID() end)()", "true"),
            // another character id is not in it
            ("eq.check_instance_by_char_id(I, 987654)", "false"),
            // leaving, by the player and by character id
            ("(function() eq.remove_from_instance(I) return eq.check_instance_by_char_id(I, e.self:CharacterID()) end)()", "false"),
            ("(function() eq.assign_to_instance_by_char_id(I, e.self:CharacterID()) return eq.check_instance_by_char_id(I, e.self:CharacterID()) end)()", "true"),
            ("(function() eq.remove_from_instance_by_char_id(I, e.self:CharacterID()) return eq.check_instance_by_char_id(I, e.self:CharacterID()) end)()", "false"),
            // everybody leaves; a group or raid assignment with no group does nothing
            ("(function() eq.assign_to_instance_by_char_id(I, e.self:CharacterID()) eq.remove_all_from_instance(I) return #eq.get_characters_in_instance(I) end)()", "0"),
            ("(function() eq.assign_group_to_instance(I) eq.assign_raid_to_instance(I) return #eq.get_characters_in_instance(I) end)()", "0"),
            // destroyed: Database::DeleteInstance clears the players, respawn times and buckets and leaves the
            // instance_list row for the purge ("I'm not sure why this isn't in here"), so the row still reads back
            ("(function() eq.assign_to_instance_by_char_id(I, e.self:CharacterID()) eq.destroy_instance(I) return eq.check_instance_by_char_id(I, e.self:CharacterID()) end)()", "false"),
            ("eq.get_instance_zone_id_by_id(I)", &z),
            ("eq.get_instance_version_by_id(I)", "1"),
            ("eq.get_instance_timer_by_id(0)", "0"),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_cases(&st, "Instancer", "local I = 0", &steps).await;
    });
}
