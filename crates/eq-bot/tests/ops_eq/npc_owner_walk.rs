//! `eq.start`, `eq.pause`, `eq.resume`, `eq.stop` and `eq.move_to` on the NPC owner against
//! `QuestManager::start` / `pause` / `resume` / `stop` / `moveto` (zone/questmgr.cpp): `NPC::AssignWaypoints(grid)`,
//! `PauseWandering(seconds)` (0 pauses for good: the grid goes negative), `ResumeWandering`, `StopWandering` and
//! `NPC::MoveTo(position, save_guard_spot)`. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::npc_harness::{npc_type_sql, phase, run_npc};

const OWNER: u32 = 1900221;
const GRID: u32 = 91011;

#[test]
fn start_pause_resume_stop_and_move_to_of_the_owner() {
    let tweaks = vec![
        npc_type_sql(OWNER, "Oewalker", "", ""),
        format!("INSERT INTO {{p}}grid (id, zoneid, type, type2) VALUES ({GRID}, 45, 0, 0)"),
        format!(
            "INSERT INTO {{p}}grid_entries (gridid, zoneid, number, x, y, z, heading, pause, centerpoint) VALUES ({GRID}, 45, 0, 10, 20, 30, 64, 5, 0), ({GRID}, 45, 1, 110, 120, 130, 128, 6, 0), ({GRID}, 45, 2, 210, 220, 230, 192, 7, 0)"
        ),
    ];
    run_with(tweaks, |st| async move {
        let grid = "e.self:GetGrid()";
        let phases = vec![
            // start(grid): the grid, its three entries, the first waypoint
            phase(
                &[&format!("eq.start({GRID})")],
                &[
                    (grid, "91011"),
                    ("e.self:GetMaxWp()", "3"),
                    ("e.self:GetWaypointID()", "0"),
                ],
            ),
            // pause(0): wandering paused for good, the grid negative
            phase(&["eq.pause(0)"], &[(grid, "-91011")]),
            phase(&["eq.resume()"], &[(grid, "91011")]),
            phase(&["eq.stop()"], &[(grid, "0")]),
            // move_to(x, y, z, heading, save_guard_spot): the waypoint is the target (id -2 without a grid) and
            // the guard spot too
            phase(
                &["eq.move_to(500, 600, 70, 32, true)"],
                &[(
                    "e.self:GetWaypointID() .. ',' .. string.format('%.0f,%.0f,%.0f,%.0f', e.self:GetWaypointX(), e.self:GetWaypointY(), e.self:GetWaypointZ(), e.self:GetWaypointH()) .. ',' .. string.format('%.0f,%.0f,%.0f', e.self:GetGuardPointX(), e.self:GetGuardPointY(), e.self:GetGuardPointZ())",
                    "-2,500,600,70,32,500,600,70",
                )],
            ),
        ];
        run_npc(&st, "Walkgm", &[OWNER], OWNER, &phases).await;
    });
}
