//! The spawn and grid editors of the GM (zone/gm_commands/spawnfix.cpp, wp.cpp, wpadd.cpp,
//! grid.cpp): they write `spawn2`, `grid` and `grid_entries`.
//!
//! `#grid show` and `#grid hide` (they spawn and despawn the node NPCs) are `grid_nodes_cmd`.

use crate::Server;
use crate::db::cell;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;

impl Server {
    pub(crate) fn zone_id_here(&self) -> u32 {
        self.zone.as_ref().map_or(0, |z| z.zone_id)
    }

    /// The targeted NPC (entity id), else the "You must target an NPC" answer
    pub(crate) fn target_npc(&mut self, id: u16) -> Option<u16> {
        if let Some(Tgt::Npc(n)) = self.gm_npc_target(id) {
            return Some(n);
        }
        self.gm_msg(id, "You must target an NPC to use this command.");
        None
    }

    pub(crate) async fn scalar(&self, sql: String) -> i64 {
        self.db
            .raw(&sql)
            .await
            .first()
            .and_then(|r| cell(r, 0))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    }

    pub(crate) async fn cmd_spawnfix(&mut self, id: u16) {
        let Some(nid) = self.target_npc(id) else {
            return;
        };
        let (spawn2, npc_type_id, name, offset) = {
            let n = &self.entity.npcs[&nid];
            (
                n.spawn2_id,
                n.npc_type.npc_id,
                crate::quest::clean_mob_name(&String::from_utf8_lossy(&n.name)),
                n.z_offset(),
            )
        };
        if spawn2 == 0 {
            self.gm_msg(
                id,
                "Failed to fix spawn, the spawn must not exist in the database.",
            );
            return;
        }
        let Some(p) = self.entity.clients.get(&id).map(|c| c.position) else {
            return;
        };
        // Mob::GetFixedZ of the client's position
        let z = self
            .zone
            .as_ref()
            .and_then(|z| z.spawns.map.as_ref())
            .map_or(p[2], |m| {
                let mut d = eq_map::Vec3::new(p[0], p[1], p[2] + (-offset / 2.0));
                let best = m.find_best_z(&mut d, None);
                if best == eq_map::BEST_Z_INVALID {
                    best
                } else {
                    best + offset
                }
            });
        let sql = format!(
            "UPDATE {} SET x = {:.2}, y = {:.2}, z = {:.2}, heading = {:.2} WHERE id = {spawn2}",
            self.db.t("spawn2"),
            p[0],
            p[1],
            z,
            p[3]
        );
        let changed = self.db.raw_ok(&sql).await.is_some() && self.affected(&sql, spawn2).await;
        if !changed {
            self.gm_msg(id, "Failed to fix spawn.");
            return;
        }
        self.gm_msg(id, &format!("Updated Spawn | NPC: {name}"));
        self.gm_msg(
            id,
            &format!("Updated Spawn | NPC ID: {npc_type_id} Spawn2 ID: {spawn2}"),
        );
        self.gm_msg(
            id,
            &format!(
                "Updated Spawn | Coordinates: {:.2}, {:.2}, {z:.2}, {:.2}",
                p[0], p[1], p[3]
            ),
        );
        self.npc_depop(nid, false).await;
    }

    /// RowsAffected of the update just run: the spawn2 row exists (MySQL says 0 for an unchanged row)
    async fn affected(&self, _sql: &str, spawn2: u32) -> bool {
        self.scalar(format!(
            "SELECT COUNT(*) FROM {} WHERE id = {spawn2}",
            self.db.t("spawn2")
        ))
        .await
            > 0
    }

    pub(crate) async fn cmd_wp(&mut self, id: u16, sep: &Sep) {
        let kind = sep.a(1);
        let grid = to_int(&sep.a(2));
        if grid == 0 {
            self.gm_msg(
                id,
                "Usage: #wp [add|delete] [grid_id] [pause] [waypoint_id] [-h]",
            );
            return;
        }
        let pause = to_int(&sep.a(3));
        let mut waypoint = to_int(&sep.a(4));
        let zone = self.zone_id_here();
        let t = self.db.t("grid_entries");
        if kind.eq_ignore_ascii_case("add") {
            if waypoint == 0 {
                // the highest waypoint of the grid, plus one
                waypoint = self
                    .scalar(format!(
                        "SELECT COALESCE(MAX(`number`), 0) FROM {t} WHERE `zoneid` = {zone} AND `gridid` = {grid}"
                    ))
                    .await
                    + 1;
            }
            let Some(p) = self.entity.clients.get(&id).map(|c| c.position) else {
                return;
            };
            let heading = if sep.a(5).eq_ignore_ascii_case("-h") {
                p[3]
            } else {
                -1.0
            };
            if !self.gm_write(id, &format!(
                    "INSERT INTO {t} (gridid, zoneid, `number`, x, y, z, heading, pause) VALUES ({grid}, {zone}, {waypoint}, {}, {}, {}, {heading}, {pause})",
                    p[0], p[1], p[2]
                )).await {
                return;
            }
            self.gm_msg(
                id,
                &format!(
                    "Waypoint {waypoint} added to grid {grid} with a pause of {pause} {}.",
                    if pause == 1 { "second" } else { "seconds" }
                ),
            );
        } else if kind.eq_ignore_ascii_case("delete") {
            if !self.gm_write(id, &format!(
                    "DELETE FROM {t} WHERE `gridid` = {grid} AND `zoneid` = {zone} AND `number` = {waypoint}"
                )).await {
                return;
            }
            self.gm_msg(
                id,
                &format!("Waypoint {waypoint} deleted from grid {grid}."),
            );
        }
    }

    pub(crate) async fn cmd_wpadd(&mut self, id: u16, sep: &Sep) {
        let Some(Tgt::Npc(nid)) = self.gm_npc_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this.");
            return;
        };
        let spawn2 = self.entity.npcs[&nid].spawn2_id;
        if spawn2 == 0 {
            self.gm_msg(id, "#wpadd Failed, you must target a valid spawn.");
            return;
        }
        let mut pause = 0;
        if !sep.a(1).is_empty() {
            if to_int(&sep.a(1)) >= 0 {
                pause = to_int(&sep.a(1));
            } else {
                self.gm_msg(id, "Usage: #wpadd [pause] [-h]");
                return;
            }
        }
        let Some(p) = self.entity.clients.get(&id).map(|c| c.position) else {
            return;
        };
        let heading = if sep.a(2) == "-h" { p[3] } else { -1.0 };
        let zone = self.zone_id_here();
        let spawn_t = self.db.t("spawn2");
        let grid_t = self.db.t("grid");
        let entries = self.db.t("grid_entries");
        // AddWaypointForSpawn: the spawn's grid, or a new one (the highest + 1, at least 1)
        let mut grid = self
            .scalar(format!(
                "SELECT `pathgrid` FROM {spawn_t} WHERE `id` = {spawn2}"
            ))
            .await;
        let created = grid == 0;
        if created {
            grid = self
                .scalar(format!(
                    "SELECT COALESCE(MAX(`id`), 0) FROM {grid_t} WHERE `zoneid` = {zone}"
                ))
                .await
                + 1;
            if !self.gm_write(id, &format!(
                    "INSERT INTO {grid_t} (id, zoneid, type, type2) VALUES ({grid}, {zone}, 0, 0)"
                )).await {
                return;
            }
            if !self
                .gm_write(
                    id,
                    &format!("UPDATE {spawn_t} SET `pathgrid` = {grid} WHERE `id` = {spawn2}"),
                )
                .await
            {
                return;
            }
        }
        let next = self
            .scalar(format!(
                "SELECT COALESCE(MAX(`number`), 0) FROM {entries} WHERE `zoneid` = {zone} AND `gridid` = {grid}"
            ))
            .await
            + 1;
        if !self.gm_write(id, &format!(
                "INSERT INTO {entries} (gridid, zoneid, `number`, x, y, z, heading, pause) VALUES ({grid}, {zone}, {next}, {}, {}, {}, {heading}, {pause})",
                p[0], p[1], p[2]
            )).await {
            return;
        }
        // the NPC takes the grid (the zone's copy of the grids is read again first)
        self.load_grids().await;
        let grid_id = if created {
            grid as i32
        } else {
            self.entity.npcs[&nid].wp.grid
        };
        if let Some(z) = self.zone.as_mut() {
            let sp = &mut z.spawns;
            if let Some(n) = self.entity.npcs.get_mut(&nid) {
                n.wp.grid = grid_id;
                crate::movement::assign_waypoints(
                    n,
                    grid_id,
                    1,
                    &sp.grids,
                    &sp.grid_entries,
                    sp.map.as_ref(),
                    sp.random.as_mut(),
                );
            }
        }
        self.gm_msg(
            id,
            &format!(
                "Waypoint added to grid {grid_id} in zone ID {zone}. Use #wpinfo to see waypoints for this NPC (may need to #repop first)."
            ),
        );
    }

    pub(crate) async fn cmd_grid(&mut self, id: u16, sep: &Sep) {
        const USAGE: [&str; 5] = [
            "Usage: #grid add [Grid ID] [Wander Type] [Pause Type] - Add a grid with the specified wander and pause type",
            "Usage: #grid delete [Grid ID] - Delete a grid",
            "Usage: #grid hide - Hides waypoint nodes from targeted NPC's grid",
            "Usage: #grid max - Displays the highest grid ID used in this zone (for add)",
            "Usage: #grid show - Displays waypoint nodes for targeted NPC's grid",
        ];
        let sub = sep.a(1).to_ascii_lowercase();
        if sep.argnum == 0 || !matches!(sub.as_str(), "add" | "delete" | "hide" | "max" | "show") {
            for l in USAGE {
                self.gm_msg(id, l);
            }
            return;
        }
        let zone = self.zone_id_here();
        let (grid_t, entries) = (self.db.t("grid"), self.db.t("grid_entries"));
        match sub.as_str() {
            "add" => {
                let grid = u32::try_from(to_int(&sep.a(2)).max(0)).unwrap_or(0);
                let wander = to_int(&sep.a(3)) as u8;
                let pause = to_int(&sep.a(4)) as u8;
                if grid == 0 {
                    self.gm_msg(id, "You must specify a valid grid ID.");
                    return;
                }
                let exists = self
                    .scalar(format!(
                        "SELECT COUNT(*) FROM {grid_t} WHERE `id` = {grid} AND `zoneid` = {zone}"
                    ))
                    .await
                    > 0;
                if exists {
                    self.gm_msg(
                        id,
                        &format!("Grid {grid} already exists in zone ID {zone}."),
                    );
                    return;
                }
                if !self.gm_write(id, &format!(
                        "INSERT INTO {grid_t} (id, zoneid, type, type2) VALUES ({grid}, {zone}, {wander}, {pause})"
                    )).await {
                    return;
                }
                self.gm_msg(
                    id,
                    &format!(
                        "Grid {grid} added to zone ID {zone} with wander type {wander} and pause type {pause}."
                    ),
                );
            }
            "delete" => {
                let grid = u32::try_from(to_int(&sep.a(2)).max(0)).unwrap_or(0);
                if !self
                    .gm_write(
                        id,
                        &format!("DELETE FROM {grid_t} WHERE `id` = {grid} AND `zoneid` = {zone}"),
                    )
                    .await
                {
                    return;
                }
                if !self
                    .gm_write(
                        id,
                        &format!(
                            "DELETE FROM {entries} WHERE `gridid` = {grid} AND `zoneid` = {zone}"
                        ),
                    )
                    .await
                {
                    return;
                }
                self.gm_msg(id, &format!("Grid {grid} deleted from zone ID {zone}."));
            }
            "max" => {
                let max = self
                    .scalar(format!(
                        "SELECT COALESCE(MAX(`id`), 0) FROM {grid_t} WHERE `zoneid` = {zone}"
                    ))
                    .await;
                self.gm_msg(id, &format!("Highest grid ID in this zone is {max}."));
            }
            _ => self.grid_nodes_cmd(id, sub == "show").await,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};

    fn gm() -> (Server, u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Admin".to_vec();
        c.admin = 255;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn said(s: &mut Server, id: u16) -> Vec<String> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .drain(..)
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg)
            .map(|(_, d)| {
                let text = &d[d.len().min(24)..];
                String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default())
                    .into_owned()
            })
            .collect()
    }

    async fn run(s: &mut Server, id: u16, cmd: &str) -> Vec<String> {
        s.command_dispatch(id, cmd.as_bytes(), false).await;
        said(s, id)
    }

    #[tokio::test(flavor = "current_thread")]
    async fn usage_and_target_checks() {
        let (mut s, id) = gm();
        assert_eq!(run(&mut s, id, "#grid").await.len(), 5);
        assert_eq!(run(&mut s, id, "#grid nope").await.len(), 5);
        assert_eq!(
            run(&mut s, id, "#grid add 0").await,
            ["You must specify a valid grid ID."]
        );
        assert_eq!(
            run(&mut s, id, "#grid show").await,
            ["You must target an NPC to use this command."]
        );
        assert_eq!(
            run(&mut s, id, "#wp").await,
            ["Usage: #wp [add|delete] [grid_id] [pause] [waypoint_id] [-h]"]
        );
        assert_eq!(
            run(&mut s, id, "#wp delete 5 0 3").await,
            ["Waypoint 3 deleted from grid 5."]
        );
        assert_eq!(
            run(&mut s, id, "#wpadd").await,
            ["You must target an NPC to use this."]
        );
        assert_eq!(
            run(&mut s, id, "#spawnfix").await,
            ["You must target an NPC to use this command."]
        );
    }
}
