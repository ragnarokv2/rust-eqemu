//! `eq.create_door` and `eq.create_npc` against `QuestManager::CreateDoor` / `EntityList::CreateDoor` and
//! `lua_create_npc` (zone/questmgr.cpp, entity.cpp, lua_general.cpp).
//!
//! The door the C++ makes is never written to the database: it takes the entity id the call returns, the default
//! open type 58 and size 100, the name cut to 31 characters, and `RemoveAllDoors` + `LoadZoneDoors` run BEFORE it
//! is added, so a door made by an earlier call (also not in the database) is gone, and the zone has one door more
//! than its table gives. `create_npc` leaves the fields of the table it was not given at 0 (the type is memset) and
//! puts the default of the last missing numeric field (0) into `size`, which `NPC::NPC` turns into the default
//! height of the race and gender; its `npc_id` stays 0 and `current_hp` is ignored (the constructor uses `max_hp`).
//! Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

const DOORS: &str = "#(eq.get_entity_list():GetDoorsList().entries)";

fn door(key: &str, call: &str) -> String {
    format!("eq.get_entity_list():GetDoorsByID(tonumber(eq.get_data('oe:{key}'))):{call}")
}

#[test]
fn create_door_takes_the_defaults() {
    run_with(vec![], |st| async move {
        let setup = [
            &format!("eq.set_data('oe:before', tostring({DOORS}))") as &str,
            "eq.set_data('oe:d1', tostring(eq.create_door('OEDOORA', 11, 22, 33, 44)))",
        ];
        let cases = vec![
            (door("d1", "GetDoorName()"), "OEDOORA".into()),
            (door("d1", "GetOpenType()"), "58".into()),
            (door("d1", "GetSize()"), "100".into()),
            (door("d1", "GetX()"), "11".into()),
            (door("d1", "GetHeading()"), "44".into()),
            (door("d1", "GetDestinationZoneName()"), "NONE".into()),
            (door("d1", "GetClientVersionMask()"), "4294967295".into()),
            ("tonumber(eq.get_data('oe:d1')) > 0".into(), "true".into()),
            (
                format!("{DOORS} - tonumber(eq.get_data('oe:before'))"),
                "1".into(),
            ),
        ];
        run_phased(&st, "Doorone", "", &setup, &cases).await;
    });
}

#[test]
fn create_door_with_open_type_size_and_long_name() {
    run_with(vec![], |st| async move {
        let long = "O".repeat(40);
        let setup = [
            &format!(
                "eq.set_data('oe:d1', tostring(eq.create_door('{long}', 1, 2, 3, 4, 40, 250)))"
            ) as &str,
            "eq.set_data('oe:d2', tostring(eq.create_door('OEDOORC', 1, 2, 3, 4, 40)))",
        ];
        let cases = vec![
            // the second call dropped the first door: it was never in the database
            (door("d1", "GetDoorName()"), "".into()),
            (door("d2", "GetDoorName()"), "OEDOORC".into()),
            (door("d2", "GetOpenType()"), "40".into()),
            (door("d2", "GetSize()"), "100".into()),
        ];
        run_phased(&st, "Doortwo", "", &setup, &cases).await;
    });
}

#[test]
fn create_door_name_is_cut_to_31() {
    run_with(vec![], |st| async move {
        let long = "O".repeat(40);
        let setup = [&format!(
            "eq.set_data('oe:d1', tostring(eq.create_door('{long}', 1, 2, 3, 4, 40, 250)))"
        ) as &str];
        let cases = vec![
            (door("d1", "GetDoorName()"), "O".repeat(31)),
            (door("d1", "GetOpenType()"), "40".into()),
            (door("d1", "GetSize()"), "250".into()),
        ];
        run_phased(&st, "Doorthree", "", &setup, &cases).await;
    });
}

#[test]
fn create_npc_leaves_the_missing_fields_zero_and_size_the_last_default() {
    run_with(vec![], |st| async move {
        let setup = [
            "eq.create_npc({name = 'Oecreated_npc', level = 17, race = 9, class_ = 3, gender = 1, max_hp = 777, current_hp = 700, min_dmg = 5, max_dmg = 9, AC = 55}, e.self:GetX() + 30, e.self:GetY() + 30, e.self:GetZ(), 0)",
            "eq.create_npc('not a table', e.self:GetX(), e.self:GetY(), e.self:GetZ(), 0)",
        ];
        let find = |call: &str| {
            format!(
                "(function() for _, n in ipairs(eq.get_entity_list():GetNPCList().entries) do if n:GetCleanName() == 'Oecreated npc' then return n:{call} end end return 'none' end)()"
            )
        };
        let cases = vec![
            (find("GetLevel()"), "17".into()),
            (find("GetRace()"), "9".into()),
            (find("GetClass()"), "3".into()),
            (find("GetGender()"), "1".into()),
            (find("GetMaxHP()"), "777".into()),
            // the NPC constructor hands max_hp to the Mob as the current hp too: current_hp of the table is not used
            (find("GetHP()"), "777".into()),
            (find("GetMinDMG()"), "5".into()),
            (find("GetMaxDMG()"), "9".into()),
            (find("GetAC()"), "55".into()),
            (find("GetNPCTypeID()"), "0".into()),
            // size 0 (the default of the last missing field) becomes the race and gender default height: race 9
            // female is 8 (GetRaceGenderDefaultHeight)
            (find("GetSize()"), "8".into()),
            // the string that is not a table made nothing
            (
                "(function() local n = 0 for _, v in ipairs(eq.get_entity_list():GetNPCList().entries) do if v:GetCleanName() == 'Oecreated npc' then n = n + 1 end end return n end)()".into(),
                "1".into(),
            ),
        ];
        run_phased(&st, "Npcone", "", &setup, &cases).await;
    });
}
