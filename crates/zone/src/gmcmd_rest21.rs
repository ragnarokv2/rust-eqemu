//! #push, #movement and #set animation (zone/gm_commands/push.cpp, movement.cpp, set/set_animation.cpp,
//! upstream 1d9cb5c). `#movement stats` and `#movement clear` read the counters `deliver_updates` keeps (what
//! SendCommandToClients counts per client the update reaches by range, before the already-seen check).

use crate::Server;
use crate::gmcmd::{Sep, to_float, to_int};
use crate::gmcmd_cmds::Tgt;
use crate::movement::{self, Mode};

const ANIMATIONS: [&str; 5] = ["Standing", "Sitting", "Crouching", "Laying", "Looting"];

impl Server {
    pub(crate) async fn run_command_rest21(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_push" => self.cmd_push(id, sep),
            "command_movement" => self.cmd_movement(id, sep),
            _ => return false,
        }
        true
    }

    pub(crate) async fn run_sub_rest21(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "SetAnimation" => self.set_animation(id, sep),
            _ => return false,
        }
        true
    }

    fn cmd_push(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #push [Back Push] [Up Push]");
            return;
        }
        let Some(Tgt::Npc(t)) = self.gm_npc_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let back = to_float(&sep.a(1));
        let up = if sep.argnum == 2 && sep.is_number(2) {
            to_float(&sep.a(2))
        } else {
            0.0
        };
        let d = self.target_desc(id, Tgt::Npc(t), false);
        self.gm_msg(
            id,
            &format!("Pushing {d} with a push back of {back:.2} and a push up of {up:.2}."),
        );
        let h = self.gm_position(Tgt::Client(id))[3] * std::f32::consts::TAU / 512.0;
        if let Some(n) = self.entity.npcs.get_mut(&t) {
            n.forced_delta[0] += back * h.sin();
            n.forced_delta[1] += back * h.cos();
            n.forced_delta[2] += up;
            n.forced_movement = 6;
        }
    }

    fn cmd_movement(&mut self, id: u16, sep: &Sep) {
        const USAGE: &str = "Usage: #movement [clear|packet|rotate|run|stats|stop|walk]";
        let sub = sep.a(1).to_lowercase();
        if sep.argnum == 0
            || !["clear", "packet", "rotate", "run", "stats", "stop", "walk"]
                .contains(&sub.as_str())
        {
            self.gm_msg(id, USAGE);
            return;
        }
        // MobMovementManager::ClearStats
        if sub == "clear" {
            self.movement_stats = crate::movement::MovementStats {
                last_reset_s: crate::timer::current_time64() as f64 / 1000.0,
                ..Default::default()
            };
            return;
        }
        // MobMovementManager::DumpStats
        if sub == "stats" {
            let st = self.movement_stats;
            let total_time = crate::timer::current_time64() as f64 / 1000.0 - st.last_reset_s;
            let per = |v: u64| format!("{v} ({:.2} / sec)", v as f64 / total_time);
            for l in [
                "Dumping Movement Stats:".to_string(),
                format!("Total Sent: {}", per(st.total)),
                format!("Total Heading: {}", per(st.heading)),
                format!("Total Movement: {}", per(st.movement)),
                format!("Total Position: {}", per(st.position)),
            ] {
                if let Some(c) = self.cl(id) {
                    c.message(335, &l);
                }
            }
            return;
        }
        let Some(t) = self.gm_target(id) else {
            self.gm_msg(id, "You must have a target to use this command.");
            return;
        };
        let here = self.gm_position(Tgt::Client(id));
        let num = |i: usize| {
            if sep.is_number(i) {
                to_float(&sep.a(i))
            } else {
                0.0
            }
        };
        let Tgt::Npc(nid) = t else {
            // a player's movement is its client's own
            return;
        };
        let mut updates = vec![];
        {
            let Some(zone) = self.zone.as_mut() else {
                return;
            };
            let sp = &mut zone.spawns;
            let mut ctx = movement::Ctx {
                map: sp.map.as_ref(),
                water: sp.water.as_ref(),
                pathing: sp.pathing.as_mut(),
                rules: &self.rules,
                frame_time: sp.frame_time,
                now: crate::timer::current_time64(),
                out: &mut updates,
            };
            let Some(n) = self.entity.npcs.get_mut(&nid) else {
                return;
            };
            match sub.as_str() {
                "packet" => {
                    // SendCommandToClients(mob, x, y, z, heading, animation, ClientRangeAny)
                    let anim = if sep.is_number(6) {
                        to_int(&sep.a(6)) as i32
                    } else {
                        0
                    };
                    ctx.out.push(movement::Update {
                        packet: movement::fill_command_struct(
                            n,
                            num(2),
                            num(3),
                            num(4),
                            num(5),
                            anim,
                        ),
                        range: movement::RANGE_ANY,
                        mob_id: n.id,
                        position: n.position,
                        anim,
                    });
                }
                "rotate" => {
                    let h = eq_map::position::calculate_heading_angle_between_positions(
                        n.position[0],
                        n.position[1],
                        here[0],
                        here[1],
                    );
                    movement::rotate_to(n, h, Mode::Walking);
                }
                "run" => {
                    movement::navigate_to(&mut ctx, n, here[0], here[1], here[2], Mode::Running)
                }
                "walk" => {
                    movement::navigate_to(&mut ctx, n, here[0], here[1], here[2], Mode::Walking)
                }
                _ => movement::stop_navigation(n),
            }
        }
        self.deliver_updates(updates);
    }

    fn set_animation(&mut self, id: u16, sep: &Sep) {
        let list = |s: &mut Self| {
            for (i, n) in ANIMATIONS.iter().enumerate() {
                s.gm_msg(id, &format!("Animation {i} | {n}"));
            }
        };
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set animation [Animation ID]");
            list(self);
            return;
        }
        let t = self.gm_target(id).unwrap_or(Tgt::Client(id));
        // static_cast<uint8>
        let anim = to_int(&sep.a(2)) as u32 as u8;
        if usize::from(anim) >= ANIMATIONS.len() {
            self.gm_msg(id, "Usage: #set animation [Animation ID]");
            list(self);
            return;
        }
        self.quest_set_appearance(t.id(), u32::from(anim), false);
        let d = self.target_desc(id, t, false);
        self.gm_msg(
            id,
            &format!(
                "Set animation to {} ({anim}) for {d}.",
                ANIMATIONS[usize::from(anim)]
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn movement_stats_count_the_updates_clients_get() {
        let (mut s, a, _b) = gm();
        let r = run(&mut s, a, "#movement stats").await;
        assert_eq!(r[0], "Dumping Movement Stats:");
        assert!(r[1].starts_with("Total Sent: 0 ("), "{r:?}");
        s.movement_stats.total = 5;
        s.movement_stats.position = 5;
        assert!(run(&mut s, a, "#movement stats").await[1].starts_with("Total Sent: 5 ("));
        assert!(run(&mut s, a, "#movement clear").await.is_empty());
        assert_eq!(s.movement_stats.total, 0);
    }

    #[tokio::test]
    async fn animation_and_usage() {
        let (mut s, a, _b) = gm();
        assert_eq!(
            run(&mut s, a, "#push").await,
            ["Usage: #push [Back Push] [Up Push]"]
        );
        assert_eq!(
            run(&mut s, a, "#push 5").await,
            ["You must target an NPC to use this command."]
        );
        assert_eq!(
            run(&mut s, a, "#movement").await,
            ["Usage: #movement [clear|packet|rotate|run|stats|stop|walk]"]
        );
        assert_eq!(
            run(&mut s, a, "#movement stop").await,
            ["You must have a target to use this command."]
        );
        assert_eq!(run(&mut s, a, "#set animation").await.len(), 6);
        assert_eq!(
            run(&mut s, a, "#set animation 1").await,
            ["Set animation to Sitting (1) for yourself."]
        );
        assert_eq!(s.entity.clients[&a].combat.appearance, 1);
        assert_eq!(run(&mut s, a, "#set animation 9").await.len(), 6);
    }

    #[tokio::test]
    async fn push_sets_the_forced_movement_of_an_npc() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        let (mut s, a, _b) = gm();
        let n = s.add_npc(Npc::new(
            std::sync::Arc::new(NpcType::default()),
            0,
            [0.0; 4],
            None,
        ));
        s.entity.clients.get_mut(&a).unwrap().position[3] = 128.0;
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(n);
        let r = run(&mut s, a, "#push 10 2").await;
        assert!(
            r[0].ends_with("with a push back of 10.00 and a push up of 2.00."),
            "{r:?}"
        );
        let npc = &s.entity.npcs[&n];
        assert_eq!(npc.forced_movement, 6);
        assert!((npc.forced_delta[0] - 10.0).abs() < 0.01 && npc.forced_delta[2] == 2.0);
        run(&mut s, a, "#movement stop").await;
        assert!(!s.entity.npcs[&n].mv.commands.is_empty());
    }
}
