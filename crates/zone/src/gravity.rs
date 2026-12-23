//! `Mob::DoGravityEffect` (SE_GravityEffect 424): a buff that pulls its holder toward its caster, or pushes
//! it away, a step each second (`gravity_timer`, 1 s; Client::Process and NPC::Process with
//! `spellbonuses.GravityEffect`). The step is the effect's base value over 100, along the line between
//! the two; several effects add up to one move. The new spot is put on the ground and must be in sight
//! (up to 5 units higher, else only the x or only the y part of the move: sliding along a wall); without
//! a map nothing is in sight, so nothing moves, as upstream.

use crate::Server;

/// SE_GravityEffect
const GRAVITY_EFFECT: i32 = 424;

/// The x and y after every effect: `(caster x, caster y, base value)` each. A base value of 0 does nothing,
/// and nothing is moved from within 5 units of the caster ("dont want to be inside the mob"). As upstream,
/// the direction starts as a pull and stays a push from the first positive value on.
pub(crate) fn gravity_pull(at: [f32; 2], effects: &[(f32, f32, i32)]) -> [f32; 2] {
    let [mut x, mut y] = at;
    let mut away = -1.0f32;
    for &(cx, cy, value) in effects {
        if value == 0 {
            continue;
        }
        if value > 0 {
            away = 1.0;
        }
        let amount = (value as f32).abs() / 100.0;
        let (dx, dy) = (x - cx, y - cy);
        let hypot = (dx * dx + dy * dy).sqrt();
        if hypot <= 5.0 {
            continue;
        }
        x += dx / hypot * amount * away;
        y += dy / hypot * amount * away;
    }
    [x, y]
}

impl Server {
    /// The gravity effects on `id`, in buff slot and effect order: where the caster stands and the base
    /// value. A buff of the mob's own, or one whose caster is gone, pulls nothing.
    fn gravity_effects(&self, id: u16) -> Vec<(f32, f32, i32)> {
        let Some(m) = self.entity.mob_ref(id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for b in m.buffs.slots.iter().flatten() {
            let Some(spell) = self.spells.get(b.row.spell_id) else {
                continue;
            };
            let f = &spell.formula;
            for (i, &effect) in f.effect_id.iter().enumerate() {
                if effect != GRAVITY_EFFECT || b.caster == 0 || b.caster == id {
                    continue;
                }
                if let Some(c) = self.entity.mob_ref(b.caster) {
                    out.push((c.position[0], c.position[1], f.base_value[i]));
                }
            }
        }
        out
    }

    /// `Mob::DoGravityEffect`
    fn do_gravity_effect(&mut self, id: u16) {
        let effects = self.gravity_effects(id);
        let Some(m) = self.entity.mob_ref(id) else {
            return;
        };
        let (pos, size) = (m.position, m.size);
        let [mut x, mut y] = gravity_pull([pos[0], pos[1]], &effects);
        if (pos[0] - x).abs() <= 0.01 && (pos[1] - y).abs() <= 0.01 {
            return;
        }
        let mut ground = self.quest_find_ground_z(id, x, y, 0.0);
        let sees = |s: &Self, x: f32, y: f32, z: f32| {
            s.quest_check_los(
                id,
                eq_quest_lua::LosTarget::Loc {
                    pos: [x, y, z],
                    size,
                },
            )
        };
        if !sees(self, x, y, ground) {
            // up to 5 units higher
            let mut up = 0.1f32;
            while up < 5.0 {
                if sees(self, x, y, ground + up) {
                    ground += up;
                    break;
                }
                up += 0.1;
            }
            // then only the x part of the move, then only the y part, else nothing
            if sees(self, x, pos[1], ground) {
                y = pos[1];
            } else if sees(self, pos[0], y, ground) {
                x = pos[0];
            } else {
                return;
            }
        }
        let to = [x, y, ground, pos[3]];
        if self.entity.clients.contains_key(&id) {
            let Some((zone, instance)) = self.zone.as_ref().map(|z| (z.zone_id, z.instance_id))
            else {
                return;
            };
            self.move_pc(id, zone, instance, to);
        } else {
            self.gm_move_npc(id, to);
        }
    }

    /// The `gravity_timer` (1 s) of every mob that has buffs.
    pub(crate) fn process_gravity(&mut self) {
        let mut due = Vec::new();
        for c in self.entity.clients.values_mut() {
            if !c.mob.buffs.slots.is_empty() && !c.combat.dead && c.mob.buffs.gravity.check() {
                due.push(c.mob.id);
            }
        }
        for n in self.entity.npcs.values_mut() {
            if !n.asleep && !n.mob.buffs.slots.is_empty() && n.mob.buffs.gravity.check() {
                due.push(n.mob.id);
            }
        }
        for id in due {
            self.do_gravity_effect(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A negative base value pulls toward the caster, a positive one pushes away, by the value over 100
    /// each second; within 5 units nothing moves; after one push every later effect pushes too
    /// (upstream's `away` is never set back).
    #[test]
    fn the_pull_is_the_base_value_over_a_hundred_along_the_line_to_the_caster() {
        // the caster stands at the origin, the mob 100 units east
        let [x, y] = gravity_pull([100.0, 0.0], &[(0.0, 0.0, -500)]);
        assert!((x - 95.0).abs() < 1e-4 && y.abs() < 1e-4);
        let [x, _] = gravity_pull([100.0, 0.0], &[(0.0, 0.0, 300)]);
        assert!((x - 103.0).abs() < 1e-4);
        // two pulls add up
        let [x, _] = gravity_pull([100.0, 0.0], &[(0.0, 0.0, -500), (0.0, 0.0, -200)]);
        assert!((x - 93.0).abs() < 1e-4);
        // a diagonal: 3-4-5
        let [x, y] = gravity_pull([30.0, 40.0], &[(0.0, 0.0, -1000)]);
        assert!((x - 24.0).abs() < 1e-4 && (y - 32.0).abs() < 1e-4);
        // close to the caster, or a value of 0: nothing
        assert_eq!(gravity_pull([4.0, 0.0], &[(0.0, 0.0, -500)]), [4.0, 0.0]);
        assert_eq!(gravity_pull([100.0, 0.0], &[(0.0, 0.0, 0)]), [100.0, 0.0]);
        // after a push, a pull pushes
        let [x, _] = gravity_pull([100.0, 0.0], &[(0.0, 0.0, 100), (0.0, 0.0, -100)]);
        assert!((x - 102.0).abs() < 1e-4);
    }

    /// A gravity buff on an NPC names its caster's place and the base value; one the mob cast on itself
    /// pulls nothing. Without a map every spot is in sight (CheckLosFN), so the mob moves.
    #[tokio::test]
    async fn a_gravity_buff_pulls_toward_its_caster() {
        let (mut s, caster, npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().mob.position = [10.0, 20.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&npc).unwrap().mob.position = [110.0, 20.0, 0.0, 0.0];
        let pull = std::sync::Arc::new(crate::spell_effects::tests::spell(
            950,
            GRAVITY_EFFECT,
            -500,
            5,
            true,
        ));
        s.spells.insert_for_test((*pull).clone());
        s.spell_finished(caster, npc, &pull).await;
        assert_eq!(s.gravity_effects(npc), vec![(10.0, 20.0, -500)]);
        assert_eq!(
            gravity_pull([110.0, 20.0], &s.gravity_effects(npc)),
            [105.0, 20.0]
        );
        // the caster's own buff does not pull the caster
        s.spell_finished(caster, caster, &pull).await;
        assert!(s.gravity_effects(caster).is_empty());
        // the second's step: no map means everything is in sight, so the mob is pulled
        crate::timer::set_for_test(1001);
        s.process_gravity();
        assert!(s.entity.npcs[&npc].mob.position[0] < 110.0);
        // Mob::GMMove saves the guard spot: the NPC does not walk back (mob.cpp:6970, mob.h:734)
        let n = &s.entity.npcs[&npc];
        assert_eq!(n.guard_point[..3], n.mob.position[..3]);
    }
}
