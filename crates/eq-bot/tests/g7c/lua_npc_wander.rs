//! The wandering, waypoint and faction calls of `NPC` (gate G7): a global NPC script gives a spawned NPC a grid
//! (`AssignWaypoints`, three entries inserted for the zone before it boots), moves along it (`UpdateWaypoint`,
//! `CalculateNewWaypoint`), pauses, resumes and stops its wandering, sends it somewhere (`MoveTo`) and reads
//! faction allegiance (`CheckNPCFactionAlly`), the raid target flag and a bucket's expiry, one step per second (an
//! action applies after the event that asked for it). Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900131;
/// the grid and the faction the NPC uses; the zone is qcat (45), as every scenario's characters start in
const GRID: u32 = 91001;

/// (phase, statements, check expression, expected text): a phase sets (the statements) and a second later reads
const CASES: &[(u8, &str, &str, &str)] = &[
    // AssignWaypoints: the grid's three entries, the first one is the current waypoint (id 0)
    (
        0,
        "e.self:AssignWaypoints(91001)",
        "e.self:GetGrid() .. ',' .. e.self:GetMaxWp() .. ',' .. e.self:GetWaypointID() .. ',' .. string.format('%.0f,%.0f,%.0f,%.0f,%.0f', e.self:GetWaypointX(), e.self:GetWaypointY(), e.self:GetWaypointZ(), e.self:GetWaypointH(), e.self:GetWaypointPause())",
        "91001,3,0,10,20,30,64,5",
    ),
    // UpdateWaypoint(1) moves the readings to entry 1, not the waypoint id
    (
        1,
        "e.self:UpdateWaypoint(1)",
        "e.self:GetWaypointID() .. ',' .. string.format('%.0f,%.0f,%.0f,%.0f,%.0f', e.self:GetWaypointX(), e.self:GetWaypointY(), e.self:GetWaypointZ(), e.self:GetWaypointH(), e.self:GetWaypointPause())",
        "0,110,120,130,128,6",
    ),
    // a circular grid goes to the next waypoint
    (
        2,
        "e.self:CalculateNewWaypoint()",
        "e.self:GetWaypointID()",
        "1",
    ),
    // PauseWandering(0) makes the grid negative, ResumeWandering makes it positive again, StopWandering clears it
    (3, "e.self:PauseWandering(0)", "e.self:GetGrid()", "-91001"),
    (4, "e.self:ResumeWandering()", "e.self:GetGrid()", "91001"),
    (5, "e.self:StopWandering()", "e.self:GetGrid()", "0"),
    // MoveTo walks: the position stays, the waypoint is the target (id -2 without a grid) and the guard spot too
    (
        6,
        "e.self:MoveTo(500, 600, 70, 32, true)",
        "e.self:GetWaypointID() .. ',' .. string.format('%.0f,%.0f,%.0f,%.0f', e.self:GetWaypointX(), e.self:GetWaypointY(), e.self:GetWaypointZ(), e.self:GetWaypointH()) .. ',' .. string.format('%.0f,%.0f,%.0f', e.self:GetGuardPointX(), e.self:GetGuardPointY(), e.self:GetGuardPointZ())",
        "-2,500,600,70,32,500,600,70",
    ),
    // npc_value of the faction entries: positive allies (1), negative is hated (9), zero indifferent (5); an unlisted
    // faction is an ally only when it is the primary faction
    (
        0,
        "",
        "e.self:CheckNPCFactionAlly(77) .. ',' .. e.self:CheckNPCFactionAlly(78) .. ',' .. e.self:CheckNPCFactionAlly(79) .. ',' .. e.self:CheckNPCFactionAlly(80) .. ',' .. e.self:CheckNPCFactionAlly(70)",
        "1,9,5,5,1",
    ),
    (
        0,
        "",
        "tostring(e.self:IsRaidTarget()) .. ',' .. tostring(e.self:IsResumedFromZoneSuspend())",
        "true,false",
    ),
    // a bucket: its expiry is an absolute unix time, the remaining time is in seconds, the key is ""
    (
        0,
        "e.self:SetBucket('g7c_k', 'v', '60')",
        "e.self:GetBucket('g7c_k') .. ',' .. tostring(tonumber(e.self:GetBucketExpires('g7c_k')) > 1700000000) .. ',' .. tostring(tonumber(e.self:GetBucketRemaining('g7c_k')) >= 50 and tonumber(e.self:GetBucketRemaining('g7c_k')) <= 60) .. ',[' .. e.self:GetBucketKey() .. ']'",
        "v,true,true,[]",
    ),
    // AI spells have no Lua readback (the calls must not break the NPC; ReloadSpells empties the list again), a slow
    // mitigation of 0 is the default, the spawn point has the GM's heading
    (
        0,
        "e.self:AddAISpell(0, 200, 2, 10, 1000, 0); e.self:RemoveAISpell(200); e.self:ReloadSpells()",
        "e.self:GetNPCSpellsID() .. ',' .. e.self:GetSlowMitigation() .. ',' .. tostring(e.self:GetSpawnPointH() >= 0 and e.self:GetSpawnPointH() <= 512)",
        "0,0,true",
    ),
    // a swarm timer does not depop a plain NPC
    (
        1,
        "e.self:StartSwarmTimer(1000)",
        "tostring(eq.get_entity_list():GetNPCByNPCTypeID(1900131).valid)",
        "true",
    ),
    // RecalculateSkills: double attack (skill 20) is level * 5
    (
        2,
        "e.self:RecalculateSkills()",
        "tostring(e.self:GetSkill(20) == e.self:GetLevel() * 5)",
        "true",
    ),
    // a roam box only stores the box (a roamer is an NPC on a grid)
    (
        5,
        "e.self:SetSimpleRoamBox(100, 50, 5000); e.self:AI_SetRoambox(50, 100, -100, 100, -100); e.self:SetSaveWaypoint(1); e.self:SetWaypointPause()",
        "tostring(e.self:IsRoamer())",
        "false",
    ),
    // the chat lines go to the client (the bot checks them below); ScaleNPC sets the level
    (
        7,
        "local gm = eq.get_entity_list():GetClientByName('Wandergm'); e.self:DisplayWaypointInfo(gm); e.self:DescribeSpecialAbilities(gm); e.self:PickPocket(gm); e.self:DoClassAttacks(gm); e.self:NextGuardPosition(); e.self:ScaleNPC(7)",
        "e.self:GetLevel()",
        "7",
    ),
];

#[test]
fn group7c_npc_wander_calls() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let mut script = format!(
        "local function r(k, f)\n  local ok, v = pcall(f)\n  if not ok then eq.set_data('g7c:e' .. k, tostring(v)) end\nend\nlocal function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:v' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_spawn(e)\n  if e.self:GetNPCTypeID() ~= {TYPE} then return end\n"
    );
    let setups = |phase: u8| {
        CASES
            .iter()
            .enumerate()
            .filter(|(_, c)| c.0 == phase && !c.1.is_empty())
            .map(|(i, (_, setup, _, _))| format!("  r({i}, function() {setup} end)\n"))
            .collect::<String>()
    };
    let checks = |phase: u8| {
        CASES
            .iter()
            .enumerate()
            .filter(|(_, c)| c.0 == phase)
            .map(|(i, (_, _, expr, _))| format!("  g({i}, function() return {expr} end)\n"))
            .collect::<String>()
    };
    let last = CASES.iter().map(|c| c.0).max().unwrap();
    script += &setups(0);
    script += "  eq.set_timer('t0', 1000)\nend\nfunction event_timer(e)\n";
    for p in 0..=last {
        script += &format!("  if e.timer == 't{p}' then\n  eq.stop_timer('t{p}')\n");
        script += &checks(p);
        if p < last {
            script += &setups(p + 1);
            script += &format!("  eq.set_timer('t{}', 1000)\n", p + 1);
        } else {
            script += "  eq.set_data('g7c:done', '1')\n";
        }
        script += "  end\n";
    }
    script += "end\n";
    // a human warrior with a faction of three entries and a raid target flag, and a grid of three entries (zone 45)
    let tweaks = vec![
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, npc_faction_id, raid_target) \
             VALUES ({TYPE}, 'WanderNpc', 5, 1, 1, 100000, 1, 1, 0, 1, 9101, 1)"
        ),
        "REPLACE INTO {p}npc_faction (id, name, primaryfaction, ignore_primary_assist) VALUES (9101, 'g7c wander', 70, 0)".to_string(),
        "INSERT INTO {p}npc_faction_entries (npc_faction_id, faction_id, value, npc_value, temp) VALUES (9101, 77, 100, 1, 0), (9101, 78, -100, -1, 0), (9101, 79, 0, 0, 0)".to_string(),
        format!("INSERT INTO {{p}}grid (id, zoneid, type, type2) VALUES ({GRID}, 45, 0, 0)"),
        format!(
            "INSERT INTO {{p}}grid_entries (gridid, zoneid, number, x, y, z, heading, pause, centerpoint) VALUES ({GRID}, 45, 0, 10, 20, 30, 64, 5, 0), ({GRID}, 45, 1, 110, 120, 130, 128, 6, 0), ({GRID}, 45, 2, 210, 220, 230, 192, 7, 0)"
        ),
    ];
    run_with(tweaks, |st| async move {
        std::fs::write(global.join("global_npc.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let p = st.prefix.clone();
        let mut gm = st.new_gm("wandergm", "Wandergm").await;
        st.enter(&mut gm, "Wandergm").await;
        gm.say(&format!("#npctypespawn {TYPE}"));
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
                .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v))
                .collect();
            if have.contains_key("done") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(have.contains_key("done"), "the NPC script never answered");
        let mut bad = Vec::new();
        for (i, (_, setup, expr, want)) in CASES.iter().enumerate() {
            let got = have.get(&format!("v{i}")).cloned().unwrap_or_default();
            // case 0 only records the base size; ChangeSize(9) shows 9 and leaves the base size as it was
            let base = have.get("v0").cloned().unwrap_or_default();
            let want = if want.is_empty() && i > 0 {
                format!("9,{base}")
            } else {
                want.to_string()
            };
            if i == 0 {
                assert!(
                    !got.is_empty() && !got.starts_with("ERR"),
                    "GetBaseSize: {got:?}"
                );
                continue;
            }
            if got != want {
                let err = have.get(&format!("e{i}")).cloned().unwrap_or_default();
                bad.push(format!(
                    "{setup} => {expr}: want {want:?} got {got:?} {err}"
                ));
            }
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        // DisplayWaypointInfo and DescribeSpecialAbilities talk to the client
        for line in ["Waypoint Info for WanderNpc", "has no special abilities."] {
            assert!(
                gm.with_model(|m| m.texts.iter().any(|x| x.contains(line))),
                "the client never got a line with {line:?}"
            );
        }
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
    });
}
