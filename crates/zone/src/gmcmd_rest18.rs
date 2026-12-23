//! #path (zone/gm_commands/path.cpp and PathfinderNavmesh::DebugCommand, upstream 1d9cb5c): `#path show` plots
//! the route from the caller to the target with "PathNode" NPCs. The route is not smoothed (no step size).

use std::sync::Arc;

use eq_map::Vec3;

use crate::Server;
use crate::gmcmd::Sep;
use crate::npc::Npc;

impl Server {
    pub(crate) async fn run_command_rest18(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_path" => self.cmd_path(id, sep),
            _ => return false,
        }
        true
    }

    fn cmd_path(&mut self, id: u16, sep: &Sep) {
        // `zone->pathing`: without a loaded zone the command does nothing
        if self.zone.is_none() {
            return;
        }
        let sub = sep.a(1).to_lowercase();
        if sep.a(1).is_empty() || sub == "help" {
            self.gm_msg(
                id,
                "#path show: Plots a path from the user to their target.",
            );
            return;
        }
        if sub != "show" {
            return;
        }
        let Some(target) = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.combat.target)
            .filter(|t| self.entity.mob_ref(*t).is_some())
        else {
            return;
        };
        let (Some(me), Some(to)) = (self.path_pos(id), self.path_pos(target)) else {
            return;
        };
        // ShowPath: the old nodes go first
        let old: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| n.name.windows(8).any(|w| w == b"PathNode"))
            .map(|(&i, _)| i)
            .collect();
        for i in old {
            self.remove_npc(i);
        }
        let (mut partial, mut stuck) = (false, false);
        let path = {
            let Some(z) = self.zone.as_mut() else { return };
            z.spawns.pathing.find_route(
                &Vec3::new(me[0], me[1], me[2]),
                &Vec3::new(to[0], to[1], to[2]),
                &mut partial,
                &mut stuck,
                eq_map::pathfinder::PATHING_NOT_DISABLED,
            )
        };
        for node in path.iter().filter(|n| !n.teleport) {
            // NPC::SpawnNPC("PathNode 2253 1 0 1 2 1"): race 2253, level 1, texture 0, 1 hp, gender 2, class 1
            let t = crate::npc_types::NpcType {
                name: "PathNode".into(),
                current_hp: 1,
                max_hp: 1,
                race: 2253,
                gender: 2,
                class_: 1,
                level: 1,
                texture: 0,
                runspeed: 1.25,
                ..Default::default()
            };
            let mut npc = Npc::new(
                Arc::new(t),
                0,
                [node.pos.x, node.pos.y, node.pos.z, 1.0],
                None,
            );
            npc.save_guard_spot(npc.position);
            self.add_npc(npc);
        }
    }

    fn path_pos(&self, id: u16) -> Option<[f32; 3]> {
        self.entity
            .clients
            .get(&id)
            .map(|c| [c.position[0], c.position[1], c.position[2]])
            .or_else(|| {
                self.entity
                    .npcs
                    .get(&id)
                    .map(|n| [n.position[0], n.position[1], n.position[2]])
            })
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn path_help_and_show_without_a_target() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#path").await,
            ["#path show: Plots a path from the user to their target."]
        );
        assert!(run(&mut s, a, "#path show").await.is_empty());
    }
}
