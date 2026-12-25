//! The `Door` methods of lua_door.cpp (gate G7): a player script gets doors of the zone from the entity list
//! (`GetDoorsByDBID`), reads every getter on some of them and the scenario compares the answers with the door's
//! row in `doors`; the setters are run on two other doors and read back a round later. Runs a real stack
//! (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// (call on a door, column of its `doors` row)
const COLUMN: &[(&str, &str)] = &[
    (":GetClientVersionMask()", "client_version_mask"),
    (":GetDestinationHeading()", "dest_heading"),
    (":GetDestinationInstanceID()", "dest_instance"),
    (":GetDestinationX()", "dest_x"),
    (":GetDestinationY()", "dest_y"),
    (":GetDestinationZ()", "dest_z"),
    (":GetDestinationZoneName()", "dest_zone"),
    (":GetDisableTimer()", "disable_timer"),
    (":GetDoorDBID()", "id"),
    (":GetDoorName()", "name"),
    (":GetDoorParam()", "door_param"),
    (":GetDzSwitchID()", "dz_switch_id"),
    (":GetGuildID()", "guild"),
    (":GetHeading()", "heading"),
    (":GetIncline()", "incline"),
    (":GetInvertState()", "invert_state"),
    (":GetKeyItem()", "keyitem"),
    (":GetLockPick()", "lockpick"),
    (":GetNoKeyring()", "nokeyring"),
    (":GetOpenType()", "opentype"),
    (":GetTriggerDoorID()", "triggerdoor"),
    (":GetTriggerType()", "triggertype"),
    (":IsLDoNDoor()", "is_ldon_door"),
    (":GetSize()", "size"),
];

/// (statements on a door, check, expected): run on the first door
const SET_ONE: &[(&str, &str, &str)] = &[
    (
        "d:SetX(11.5); d:SetY(22.5); d:SetZ(33.5)",
        "d:GetX() .. ',' .. d:GetY() .. ',' .. d:GetZ()",
        "11.5,22.5,33.5",
    ),
    ("d:SetHeading(44.5)", "d:GetHeading()", "44.5"),
    ("d:SetIncline(77)", "d:GetIncline()", "77"),
    ("d:SetOpenType(9)", "d:GetOpenType()", "9"),
    ("d:SetKeyItem(1425)", "d:GetKeyItem()", "1425"),
    ("d:SetLockPick(55)", "d:GetLockPick()", "55"),
    ("d:SetNoKeyring(1)", "d:GetNoKeyring()", "1"),
    ("d:SetInvertState(1)", "d:GetInvertState()", "1"),
    ("d:SetDisableTimer(true)", "d:GetDisableTimer()", "true"),
    ("d:SetDoorName('G7CDOOR')", "d:GetDoorName()", "G7CDOOR"),
];
/// run on the second door
const SET_TWO: &[(&str, &str, &str)] = &[(
    "d:SetLocation(1.5, 2.5, 3.5); d:SetSize(125)",
    "d:GetX() .. ',' .. d:GetY() .. ',' .. d:GetZ() .. ',' .. d:GetSize()",
    "1.5,2.5,3.5,125",
)];

#[test]
fn group7c_door_methods() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run(|st| async move {
        let p = st.prefix.clone();
        let mut bot = st.new_character("doorbot", "Doorbot").await;
        let mut c = st.conn().await;
        let zid: u32 = c
            .query_first(format!(
                "SELECT zone_id FROM {p}character_data WHERE name = 'Doorbot'"
            ))
            .await
            .unwrap()
            .unwrap();
        let short: String = c
            .query_first(format!(
                "SELECT short_name FROM zone WHERE zoneidnumber = {zid} AND version = 0"
            ))
            .await
            .unwrap()
            .unwrap();
        // doors of the zone (version 0): the first three plain ones to read and to change, and any that has a
        // destination or is a LDoN door
        let mut ids: Vec<u32> = c
            .query(format!(
                "SELECT id FROM {p}doors WHERE zone = '{short}' AND version = 0 ORDER BY id LIMIT 3"
            ))
            .await
            .unwrap();
        assert!(ids.len() >= 2, "the zone has too few doors: {ids:?}");
        // the zone has two plain doors only: the second one is the door that is saved too
        let (changed_a, changed_b, saved) = (ids[0], ids[1], ids[1]);
        let extra: Vec<u32> = c
            .query(format!(
                "(SELECT id FROM {p}doors WHERE zone = '{short}' AND version = 0 AND dest_zone NOT IN ('NONE', '') ORDER BY id LIMIT 2) \
                 UNION (SELECT id FROM {p}doors WHERE zone = '{short}' AND version = 0 AND keyitem > 0 ORDER BY id LIMIT 1)"
            ))
            .await
            .unwrap();
        for i in extra {
            if !ids.contains(&i) {
                ids.push(i);
            }
        }
        let read: Vec<u32> = ids.clone();
        let mut cases: Vec<(u32, String, String)> = Vec::new();
        for id in &read {
            for (call, col) in COLUMN {
                let v: Option<Option<String>> = c
                    .query_first(format!(
                        "SELECT CAST(`{col}` AS CHAR) FROM {p}doors WHERE id = {id}"
                    ))
                    .await
                    .unwrap();
                cases.push((*id, format!("d{call}"), v.flatten().unwrap_or_default()));
            }
            let dest: String = c
                .query_first(format!("SELECT dest_zone FROM {p}doors WHERE id = {id}"))
                .await
                .unwrap()
                .unwrap_or_default();
            let has = !dest.is_empty() && dest != "NONE";
            cases.push((*id, "d:HasDestinationZone()".into(), has.to_string()));
            cases.push((
                *id,
                "d:IsDestinationZoneSame()".into(),
                (has && dest == short).to_string(),
            ));
            cases.push((*id, "d:IsDoorBlacklisted()".into(), "false".into()));
        }
        let mut script = String::from(
            "local function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:d' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nlocal function r(k, f)\n  local ok, v = pcall(f)\n  if not ok then eq.set_data('g7c:de' .. k, tostring(v)) end\nend\nfunction event_command(e)\n  local el = eq.get_entity_list()\n",
        );
        script += &format!(
            "  local da = el:GetDoorsByDBID({changed_a})\n  local db = el:GetDoorsByDBID({changed_b})\n  local d\n  if e.command == 'g7cds' then\n    d = da\n"
        );
        for (i, (set, _, _)) in SET_ONE.iter().enumerate() {
            script += &format!("    r('a{i}', function() {set} end)\n");
        }
        script += "    d = db\n";
        for (i, (set, _, _)) in SET_TWO.iter().enumerate() {
            script += &format!("    r('b{i}', function() {set} end)\n");
        }
        script += "  elseif e.command == 'g7cdr' then\n    d = da\n";
        for (i, (_, check, _)) in SET_ONE.iter().enumerate() {
            script += &format!("    g('a{i}', function() return {check} end)\n");
        }
        script += "    d = db\n";
        for (i, (_, check, _)) in SET_TWO.iter().enumerate() {
            script += &format!("    g('b{i}', function() return {check} end)\n");
        }
        script += "    eq.set_data('g7c:done2', '1')\n  elseif e.command == 'g7cdg' then\n";
        for id in read.iter() {
            script += &format!("    d = el:GetDoorsByDBID({id})\n");
            for (i, (call_id, call, _)) in cases.iter().enumerate() {
                if call_id == id {
                    script += &format!("    g('c{i}', function() return {call} end)\n");
                }
            }
        }
        // the entity list's door lookups: the whole list, by door id (FindDoor, GetDoorsByDoorID)
        let doorid: u32 = c
            .query_first(format!(
                "SELECT doorid FROM {p}doors WHERE id = {changed_a}"
            ))
            .await
            .unwrap()
            .unwrap();
        let first_with_doorid: u32 = c
            .query_first(format!(
                "SELECT MIN(id) FROM {p}doors WHERE zone = '{short}' AND doorid = {doorid} AND version IN (0, -1)"
            ))
            .await
            .unwrap()
            .unwrap();
        let door_count: u32 = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}doors WHERE zone = '{short}' AND version IN (0, -1)"
            ))
            .await
            .unwrap()
            .unwrap();
        script += &format!(
            "    g('xl', function() return #el:GetDoorsList().entries end)\n    g('xf', function() return el:FindDoor({doorid}):GetDoorDBID() end)\n    g('xd', function() return el:GetDoorsByDoorID({doorid}):GetDoorDBID() end)\n"
        );
        script += "    eq.set_data('g7c:done1', '1')\n";
        // ForceOpen / ForceClose send the door's movement to the client they are given (plain and alt forms);
        // CreateDatabaseEntry saves the door's row: two changed columns are read back from the table
        script += &format!(
            "  elseif e.command == 'g7cdo' then\n    d = el:GetDoorsByDBID({changed_a})\n    d:ForceOpen(e.self)\n  elseif e.command == 'g7cdq' then\n    d = el:GetDoorsByDBID({changed_a})\n    d:ForceClose(e.self)\n  elseif e.command == 'g7cdp' then\n    d = el:GetDoorsByDBID({changed_a})\n    d:ForceOpen(e.self, true)\n    d:ForceClose(e.self, true)\n  elseif e.command == 'g7cdd' then\n    d = el:GetDoorsByDBID({saved})\n    d:SetLockPick(77)\n    d:SetKeyItem(1426)\n    d:CreateDatabaseEntry()\n    eq.set_data('g7c:done3', '1')\n  end\nend\n"
        );
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        st.enter(&mut bot, "Doorbot").await;
        let mut have: HashMap<String, String> = HashMap::new();
        for (cmd, done) in [("#g7cdg", "done1"), ("#g7cds", ""), ("#g7cdr", "done2")] {
            bot.say(cmd);
            eq_bot::time::sleep(Duration::from_millis(3000)).await;
            if done.is_empty() {
                continue;
            }
            for _ in 0..100 {
                let rows: Vec<(String, String)> = c
                    .query(format!(
                        "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
                    ))
                    .await
                    .unwrap();
                have.extend(
                    rows.into_iter()
                        .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v)),
                );
                if have.contains_key(done) {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(300)).await;
            }
            assert!(have.contains_key(done), "{cmd} never answered");
        }
        // the movement packets of ForceOpen / ForceClose reach the bot
        for cmd in ["#g7cdo", "#g7cdq", "#g7cdp"] {
            let moved = bot.op_count(eq_rof2::ops::OP_MoveDoor);
            bot.say(cmd);
            eq_bot::time::sleep(Duration::from_millis(3000)).await;
            assert!(
                bot.op_count(eq_rof2::ops::OP_MoveDoor) > moved,
                "{cmd}: no OP_MoveDoor reached the client"
            );
        }
        // CreateDatabaseEntry: the row of the door has the two changed values
        bot.say("#g7cdd");
        eq_bot::time::sleep(Duration::from_millis(4000)).await;
        let saved_row: Option<(i32, i32)> = c
            .query_first(format!(
                "SELECT lockpick, keyitem FROM {p}doors WHERE id = {saved}"
            ))
            .await
            .unwrap();
        assert_eq!(
            saved_row,
            Some((77, 1426)),
            "CreateDatabaseEntry did not save the door"
        );
        let norm = |s: &str| -> String {
            let s = match s {
                "true" => "1",
                "false" => "0",
                s => s,
            };
            match s.parse::<f64>() {
                Ok(f) => format!("{f:.3}"),
                Err(_) => s.to_string(),
            }
        };
        let mut bad = Vec::new();
        for (k, want) in [
            ("dxl", door_count),
            ("dxf", first_with_doorid),
            ("dxd", first_with_doorid),
        ] {
            let got = have.get(k).cloned().unwrap_or_default();
            if got != want.to_string() {
                bad.push(format!(
                    "entity list door lookup {k}: want {want} got {got:?}"
                ));
            }
        }
        for (i, (id, call, want)) in cases.iter().enumerate() {
            let got = have.get(&format!("dc{i}")).cloned().unwrap_or_default();
            if norm(&got) != norm(want) {
                bad.push(format!("door {id} {call}: want {want:?} got {got:?}"));
            }
        }
        for (name, list) in [("a", SET_ONE), ("b", SET_TWO)] {
            for (i, (set, check, want)) in list.iter().enumerate() {
                let got = have
                    .get(&format!("d{name}{i}"))
                    .cloned()
                    .unwrap_or_default();
                let same = got.split(',').map(norm).collect::<Vec<_>>()
                    == want.split(',').map(norm).collect::<Vec<_>>();
                if !same {
                    let err = have
                        .get(&format!("de{name}{i}"))
                        .cloned()
                        .unwrap_or_default();
                    bad.push(format!("{set} => {check}: want {want:?} got {got:?} {err}"));
                }
            }
        }
        assert!(
            bad.is_empty(),
            "{} wrong: {:#?}",
            bad.len(),
            &bad[..bad.len().min(100)]
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
