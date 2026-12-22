//! `Mob::DoLosChecks` (mob.cpp:8676) and what it adds to the plain line of sight: the water match
//! (`Mob::CheckWaterLoS`), the exemptions of a zone (`Map:EnableLoSCheatExemptions`, `Mob::CheckLosCheatExempt`)
//! and the door LoS cheat check (`Map:CheckForDoorLoSCheat`, `Mob::CheckDoorLoSCheat`, `Doors::IsDoorBetween`):
//! a closed door that needs a key, a lockpick or is blacklisted, between the two, blocks the line even where the
//! map has no wall. Only the player's pet commands use it here (`Pets:PetsRequireLoS`; the C++ also has bots).

use eq_map::Vec3;
use eq_map::map::check_los_fn;
use eq_map::water::WaterMap;

use crate::Server;
use crate::combat::Body;

/// Zones::POEARTHB, the Plane of Earth
const POEARTHB: u32 = 222;
/// the doors NPCs never open (`Doors::GetIsDoorBlacklisted`)
const BLACKLISTED_DOORS: [&str; 2] = ["TOGGLE", "PNDRESSER101"];

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The closure of `Doors::IsDoorBetween`: do the segments a-b and p1-p2 meet (parallel ones never do).
fn intersects(a: [f32; 3], b: [f32; 3], p1: [f32; 3], p2: [f32; 3]) -> bool {
    let ab = sub(b, a);
    let p1p2 = sub(p2, p1);
    let cross_ab = cross(ab, p1p2);
    let magnitude_squared = dot(cross_ab, cross_ab);
    if magnitude_squared < 1e-6 {
        return false;
    }
    let t = dot(cross(sub(p1, a), p1p2), cross_ab) / magnitude_squared;
    let u = dot(cross(sub(p1, a), ab), cross_ab) / magnitude_squared;
    (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)
}

/// `Doors::IsDoorBetween(loc_a, loc_c, door_size, door_depth = 5)`: does the line from `a` to `c` cross the box of
/// the door at `door` (x, y, z, heading).
pub(crate) fn is_door_between(door: [f32; 4], a: [f32; 3], c: [f32; 3], size: f32) -> bool {
    let depth = 5.0f32;
    let half_depth = depth * 0.5;
    let heading = (door[3] % 512.0) * (std::f32::consts::PI / 256.0);
    // glm::rotate(identity, -heading, z)
    let (s, co) = (-heading).sin_cos();
    let rotate = |v: [f32; 3]| [co * v[0] - s * v[1], s * v[0] + co * v[1], v[2]];
    let offset = rotate([-(size * 0.75), half_depth * 0.5, 0.0]);
    let center = [
        door[0] + offset[0],
        door[1] + offset[1],
        door[2] + offset[2],
    ];
    let corner = |v: [f32; 3]| {
        let r = rotate(v);
        [center[0] + r[0], center[1] + r[1], center[2] + r[2]]
    };
    let c1 = corner([size, -half_depth, 0.0]);
    let c2 = corner([-size, -half_depth, 0.0]);
    let c3 = corner([-size, half_depth, 0.0]);
    let c4 = corner([size, half_depth, 0.0]);
    intersects(a, c, c1, c2)
        || intersects(a, c, c2, c3)
        || intersects(a, c, c3, c4)
        || intersects(a, c, c4, c1)
}

impl Server {
    /// `Mob::CheckWaterLoS(other)`: with `Spells:WaterMatchRequiredForLoS` both stand in liquid or neither does.
    pub(crate) fn check_water_los(&self, a: Body, b: Body) -> bool {
        let water: Option<&WaterMap> = self.zone.as_ref().and_then(|z| z.spawns.water.as_ref());
        match water {
            Some(w) if self.rules.b("Spells:WaterMatchRequiredForLoS") => {
                w.in_liquid(&Vec3::new(a.pos[0], a.pos[1], a.pos[2]))
                    == w.in_liquid(&Vec3::new(b.pos[0], b.pos[1], b.pos[2]))
            }
            _ => true,
        }
    }

    /// `Mob::CheckLosCheatExempt(other)`: the one exemption the source has, inside the Plane of Earth's cove.
    fn check_los_cheat_exempt(&self, a: Body, b: Body) -> bool {
        if self.zone.as_ref().map(|z| z.zone_id) != Some(POEARTHB) {
            return false;
        }
        // the middle of the councilman spawns: nobody can be higher than the cove's ceiling, 800 from the middle
        let (cx, cy) = (2053.0f32, 408.0f32);
        let near = |p: [f32; 4]| ((p[0] - cx).powi(2) + (p[1] - cy).powi(2)).sqrt() <= 800.0;
        a.pos[2] <= -171.0 && b.pos[2] <= -171.0 && near(b.pos) && near(a.pos)
    }

    /// `Mob::CheckDoorLoSCheat(other)`: false when a closed door that needs a key or a lockpick (or that NPCs never
    /// open) is between `id` and `other` in one of `Map:ZonesToCheckDoorCheat`.
    fn check_door_los_cheat(&self, id: u16, other: u16, a: Body, b: Body) -> bool {
        // an NPC (not a merc: `!other->IsOfClientBotMerc()`) that has this mob on its hate list needs no door between them
        if self
            .entity
            .npcs
            .get(&other)
            .is_some_and(|n| n.merc.is_none() && n.combat.hate.contains(id))
        {
            return true;
        }
        let zones = self.rules.s("Map:ZonesToCheckDoorCheat");
        if zones.is_empty() {
            return true;
        }
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id).to_string();
        if zones != "all" && !zones.split(',').any(|z| z == zone_id.as_str()) {
            return true;
        }
        let range = self.rules.r("Map:RangeCheckForDoorLoSCheat");
        let map = self.zone.as_ref().and_then(|z| z.spawns.map.as_ref());
        let (from, to) = (
            [a.pos[0], a.pos[1], a.pos[2]],
            [b.pos[0], b.pos[1], b.pos[2]],
        );
        for d in self.entity.doors.values() {
            let r = &d.row;
            if d.open
                || !(r.keyitem != 0
                    || r.lockpick != 0
                    || BLACKLISTED_DOORS.contains(&r.name.as_str())
                    || r.nokeyring != 0)
            {
                continue;
            }
            let door = [r.pos_x, r.pos_y, r.pos_z];
            let distance = sub(from, door);
            let distance = dot(distance, distance).sqrt();
            // `CheckLosFN(x, y, z, GetSize())`: this mob's line to the door
            let sees_door = map.is_none_or(|m| {
                check_los_fn(
                    m,
                    Vec3::new(from[0], from[1], from[2]),
                    a.size,
                    Vec3::new(door[0], door[1], door[2]),
                    a.size,
                )
            });
            if distance > range || !sees_door {
                continue;
            }
            if is_door_between(
                [r.pos_x, r.pos_y, r.pos_z, r.heading],
                from,
                to,
                r.size as f32,
            ) {
                return false;
            }
        }
        true
    }

    /// `Mob::DoLosChecks(other)`: the map's line of sight and the water match, the zone's exemptions, then the door
    /// cheat check.
    pub(crate) fn do_los_checks(&self, id: u16, other: u16) -> bool {
        // a corpse is a mob of the entity list too (a resurrection is cast at it)
        let (Some(a), Some(b)) = (
            self.combat_body_or_corpse(id),
            self.combat_body_or_corpse(other),
        ) else {
            return false;
        };
        if !self.melee_los(a, b) || !self.check_water_los(a, b) {
            return self.rules.b("Map:EnableLoSCheatExemptions")
                && self.check_los_cheat_exempt(a, b);
        }
        !self.rules.b("Map:CheckForDoorLoSCheat") || self.check_door_los_cheat(id, other, a, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A door 100 wide at the origin facing east-west: a line through it crosses, one beside it does not.
    #[test]
    fn a_line_through_the_door_box_is_between() {
        let door = [0.0, 0.0, 0.0, 0.0];
        // the box spans the x range of the door size, 5 deep in y, around its offset center
        assert!(is_door_between(
            door,
            [-50.0, -30.0, 0.0],
            [-50.0, 30.0, 0.0],
            100.0
        ));
        // a line that stays on one side of the box
        assert!(!is_door_between(
            door,
            [-50.0, 30.0, 0.0],
            [50.0, 30.0, 0.0],
            100.0
        ));
        // parallel to a side and far away: nothing
        assert!(!is_door_between(
            door,
            [500.0, 0.0, 0.0],
            [600.0, 0.0, 0.0],
            100.0
        ));
    }

    /// Map:CheckForDoorLoSCheat: a closed, locked door between the player and the target blocks the line in the
    /// zones of `Map:ZonesToCheckDoorCheat`; an open one, no lock, another zone or a target that already hates the
    /// player does not.
    #[test]
    fn a_locked_door_between_blocks_the_line_in_the_listed_zones() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().position = [-50.0, -30.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&npc).unwrap().position = [-50.0, 30.0, 0.0, 0.0];
        let row = eq_db_repos::tables::doors::Doors {
            name: "DOOR1".into(),
            size: 100,
            keyitem: 5,
            ..Default::default()
        };
        let id = s.entity.doors.len() as u16 + 1;
        s.entity.doors.insert(id, crate::doors::Door::new(row));
        // not a zone of the list (the test zone is 2)
        assert!(s.do_los_checks(client, npc));
        s.rules.set("Map:ZonesToCheckDoorCheat", "all");
        assert!(!s.do_los_checks(client, npc));
        s.rules.set("Map:ZonesToCheckDoorCheat", "2");
        assert!(!s.do_los_checks(client, npc));
        s.rules.set("Map:CheckForDoorLoSCheat", "false");
        assert!(s.do_los_checks(client, npc));
        s.rules.set("Map:CheckForDoorLoSCheat", "true");
        // out of the door's range
        s.rules.set("Map:RangeCheckForDoorLoSCheat", "1");
        assert!(s.do_los_checks(client, npc));
        s.rules.set("Map:RangeCheckForDoorLoSCheat", "250");
        // an open door, or one without a lock
        s.entity.doors.get_mut(&id).unwrap().open = true;
        assert!(s.do_los_checks(client, npc));
        s.entity.doors.get_mut(&id).unwrap().open = false;
        s.entity.doors.get_mut(&id).unwrap().row.keyitem = 0;
        assert!(s.do_los_checks(client, npc));
        s.entity.doors.get_mut(&id).unwrap().row.keyitem = 5;
        assert!(!s.do_los_checks(client, npc));
        // the NPC hates the player already
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(client, 1, 1);
        assert!(s.do_los_checks(client, npc));
    }
}
