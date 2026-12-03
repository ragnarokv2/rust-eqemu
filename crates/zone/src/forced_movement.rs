//! `Mob::ProcessForcedMovement` for an NPC: a push (a spell with `pushback` / `pushup` under
//! `Spells:NPCSpellPush`, a melee hit's force) moves the NPC by `m_Delta` on its movement timer, sliding along
//! a wall it would hit for `ForcedMovement` passes. Not ported: `IsPermaRooted` / `IsPseudoRooted` (no such
//! state: a pushed NPC is always moved).

use eq_map::Vec3;

use crate::movement::{self, Ctx};
use crate::npc::Npc;

pub fn process_forced_movement(ctx: &mut Ctx, n: &mut Npc) {
    if !n.ai_movement_timer.check() {
        return;
    }
    let delta = Vec3::new(n.forced_delta[0], n.forced_delta[1], n.forced_delta[2]);
    let here = Vec3::new(n.position[0], n.position[1], n.position[2]);
    let mut passed = true;
    let mut normal = Vec3::ZERO;
    if let Some(map) = ctx.map {
        // eight points 3 units around the NPC (heading units: 0, 64 .. 448 of 512)
        let mut shortest = f32::INFINITY;
        for i in 0..8 {
            let a = (i * 64) as f32 * std::f32::consts::TAU / 512.0;
            let p = Vec3::new(here.x + 3.0 * a.sin(), here.y + 3.0 * a.cos(), here.z);
            let (mut nrm, mut dist) = (Vec3::ZERO, 0.0);
            if map.do_collision_check(p, p + delta, &mut nrm, &mut dist) {
                passed = false;
                if dist < shortest {
                    normal = nrm;
                    shortest = dist;
                }
            }
        }
    }
    if passed {
        n.forced_movement = 0;
        let to = here + delta;
        n.forced_delta = [0.0; 3];
        n.position[0] = to.x;
        n.position[1] = to.y;
        n.position[2] = to.z;
        movement::fix_z(ctx, n);
        let h = n.position;
        movement::teleport(n, h[0], h[1], h[2], h[3]);
    } else {
        n.forced_movement -= 1;
        if n.forced_movement > 0 {
            // prevent too much wall climbing
            if normal.z < -0.15 {
                normal.z = 0.0;
            }
            let d = normal.dot(normal);
            if d > 0.0 {
                let proj = normal * (delta.dot(normal) / d);
                n.forced_delta = [delta.x - proj.x, delta.y - proj.y, delta.z - proj.z];
            }
        } else {
            n.forced_delta = [0.0; 3];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    #[test]
    fn a_pushed_npc_moves_by_the_delta_once_the_timer_fires() {
        let mut n = Npc::new(
            Arc::new(NpcType::default()),
            0,
            [10.0, 20.0, 0.0, 0.0],
            None,
        );
        n.id = 5;
        n.forced_movement = 6;
        n.forced_delta = [3.0, 4.0, 0.0];
        n.ai_movement_timer.trigger();
        let rules = crate::rules::Rules::default();
        let mut path = eq_map::pathfinder::PathfinderNull;
        let mut out = vec![];
        let mut ctx = Ctx {
            map: None,
            water: None,
            pathing: &mut path,
            rules: &rules,
            frame_time: 0.1,
            now: 0,
            out: &mut out,
        };
        process_forced_movement(&mut ctx, &mut n);
        assert_eq!(&n.position[..2], &[13.0, 24.0]);
        assert_eq!((n.forced_movement, n.forced_delta), (0, [0.0; 3]));
    }
}
