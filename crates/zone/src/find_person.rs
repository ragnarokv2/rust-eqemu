//! `Handle_OP_FindPersonRequest`, `Client::SendPath` and `Client::SendPathPacket` (zone/pathing.cpp):
//! /find and the group leadership "Find Path to PC" ability. The route comes from the zone pathfinder
//! (`FindRoute`); without `Pathing:Find` the packet is the straight line.
//!
//! Kept C++ quirk: `CullPoints` returns from the whole function at the first position where fewer than
//! three points are left or the list is under 36 points, so it only ever thins out a list of 36 or more
//! points, and stops as soon as the list drops below 36.
use eq_map::Vec3;
use eq_rof2::ops::*;

use crate::{Server, log};

/// `FindPersonRequest_Struct` {npc_id, FindPerson_Point client_pos}
const REQUEST_SIZE: usize = 16;
/// `FindPerson_Point`, in memory order y, x, z
type Point = [f32; 3];
const ADMIN_STEWARD: i16 = 10;
/// `HEAD_POSITION`
const HEAD_POSITION: f32 = 0.9;
const CHAT_SYSTEM: u32 = 335;
const CHAT_YELLOW: u32 = 15;

impl Server {
    /// `Client::Handle_OP_FindPersonRequest`
    pub(crate) fn handle_find_person_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != REQUEST_SIZE {
            log!(
                Error,
                "Error in FindPersonRequest_Struct. Expected size of: {REQUEST_SIZE}, but got: {}",
                d.len()
            );
            return;
        }
        let npc_id = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let target = u16::try_from(npc_id)
            .ok()
            .filter(|&t| self.entity.mob_ref(t).is_some());
        self.send_path(id, target);
    }

    fn mob_size(&self, id: u16) -> f32 {
        self.entity
            .clients
            .get(&id)
            .map(|c| c.size)
            .or_else(|| self.entity.npcs.get(&id).map(|n| n.size))
            .unwrap_or(0.0)
    }

    fn mob_xyz(&self, id: u16) -> Option<[f32; 4]> {
        self.entity
            .clients
            .get(&id)
            .map(|c| c.position)
            .or_else(|| self.entity.npcs.get(&id).map(|n| n.position))
    }

    fn send_empty_find_reply(&mut self, id: u16) {
        if let Some(c) = self.cl(id) {
            c.queue(OP_FindPersonReply, vec![]);
        }
    }

    /// `Client::SendPath(target)`
    pub(crate) fn send_path(&mut self, id: u16, target: Option<u16>) {
        let Some(target) = target else {
            self.send_empty_find_reply(id);
            return;
        };
        let (Some(me), Some(to)) = (self.mob_xyz(id), self.mob_xyz(target)) else {
            self.send_empty_find_reply(id);
            return;
        };
        let find = self.rules.b("Pathing:Find");
        if !find && self.rules.b("Bazaar:EnableWarpToTrader") {
            let warp = self
                .entity
                .clients
                .get(&target)
                .is_some_and(|c| c.bazaar.trader || c.buyer.active);
            if warp {
                let name = self
                    .entity
                    .clients
                    .get(&target)
                    .map(|c| String::from_utf8_lossy(&c.name).into_owned())
                    .unwrap_or_default();
                let (zone_id, instance) = self
                    .zone
                    .as_ref()
                    .map_or((0, 0), |z| (z.zone_id, z.instance_id));
                if let Some(c) = self.cl(id) {
                    c.message(CHAT_YELLOW, &format!("Moving you to Trader {name}."));
                }
                self.move_pc(id, zone_id, instance, [to[0], to[1], to[2], 0.0]);
                return;
            }
        }
        let mut points: Vec<Point> = vec![];
        if !find || self.zone.is_none() {
            points.push([me[1], me[0], me[2]]);
            points.push([to[1], to[0], to[2]]);
        } else {
            let head = |size: f32| (if size < 6.0 { 6.0 } else { size }) * HEAD_POSITION;
            let start = Vec3::new(me[0], me[1], me[2] + head(self.mob_size(id)));
            let end = Vec3::new(to[0], to[1], to[2] + head(self.mob_size(target)));
            let (mut partial, mut stuck) = (false, false);
            let path = {
                let Some(z) = self.zone.as_mut() else { return };
                z.spawns.pathing.find_route(
                    &start,
                    &end,
                    &mut partial,
                    &mut stuck,
                    eq_map::pathfinder::PATHING_NOT_DISABLED,
                )
            };
            if path.is_empty() || partial {
                self.send_empty_find_reply(id);
                return;
            }
            // Live appears to send the points in this order: the final destination, the current
            // position, then the rest of the points
            let last = path[path.len() - 1].pos;
            points.push([last.y, last.x, last.z]);
            points.push([me[1], me[0], me[2]]);
            let mut leads_to_teleporter = false;
            for n in &path {
                if n.teleport {
                    leads_to_teleporter = true;
                    break;
                }
                points.push([n.pos.y, n.pos.x, n.pos.z]);
            }
            if !leads_to_teleporter {
                points.push([to[1], to[0], to[2]]);
            }
        }
        self.send_path_packet(id, points);
    }

    /// `Client::SendPathPacket` (the cull runs inline here; upstream runs it on a task)
    pub(crate) fn send_path_packet(&mut self, id: u16, mut points: Vec<Point>) {
        self.cull_points(&mut points);
        let admin = self.entity.clients.get(&id).map_or(0, |c| c.admin);
        let gm = admin > ADMIN_STEWARD;
        if points.len() < 2 {
            if gm && let Some(c) = self.cl(id) {
                c.message(CHAT_SYSTEM, "Too few points");
            }
            self.send_empty_find_reply(id);
            return;
        }
        if points.len() > 36 {
            if gm && let Some(c) = self.cl(id) {
                c.message(CHAT_SYSTEM, &format!("Too many points {}", points.len()));
            }
            self.send_empty_find_reply(id);
            return;
        }
        if gm && let Some(c) = self.cl(id) {
            c.message(CHAT_SYSTEM, &format!("Total points {}", points.len()));
        }
        // FindPersonResult_Struct { dest, path[points + 1] }: the last point is the destination too
        let last = points[points.len() - 1];
        let mut b = Vec::with_capacity(12 + (points.len() + 1) * 12);
        let mut put = |p: &Point| {
            for v in p {
                b.extend_from_slice(&v.to_le_bytes());
            }
        };
        put(&last);
        for p in &points {
            put(p);
        }
        put(&last);
        if let Some(c) = self.cl(id) {
            c.queue(OP_FindPersonReply, b);
        }
    }

    /// `CullPoints`
    fn cull_points(&self, points: &mut Vec<Point>) {
        let Some(map) = self.zone.as_ref().and_then(|z| z.spawns.map.as_ref()) else {
            return;
        };
        let mut i = 0;
        while i < points.len() {
            loop {
                if i + 2 >= points.len() || points.len() < 36 {
                    return;
                }
                let (p, p2) = (points[i], points[i + 2]);
                if map.check_los(Vec3::new(p[1], p[0], p[2]), Vec3::new(p2[1], p2[0], p2[2])) {
                    points.remove(i + 1);
                } else {
                    break;
                }
            }
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    fn fixture() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [10.0, 20.0, 30.0, 0.0];
        let id = s.entity.add_client(c);
        let t = NpcType {
            max_hp: 10,
            current_hp: 10,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [100.0, 200.0, 300.0, 0.0], None));
        (s, id, npc)
    }

    fn request(npc: u16) -> Vec<u8> {
        let mut d = vec![0u8; REQUEST_SIZE];
        d[..4].copy_from_slice(&u32::from(npc).to_le_bytes());
        d
    }

    fn reply(s: &mut Server, id: u16) -> Option<Vec<u8>> {
        let c = s.entity.clients.get_mut(&id)?;
        let at = c
            .outbox
            .iter()
            .position(|(o, _)| *o == OP_FindPersonReply)?;
        Some(c.outbox.remove(at).1)
    }

    fn f(b: &[u8], i: usize) -> f32 {
        f32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]])
    }

    /// No such mob: an empty reply. A mob and no nav mesh (the null pathfinder): the packet carries
    /// the destination first, in y, x, z, and the destination again at the end.
    #[test]
    fn find_person_answers_with_the_route() {
        let (mut s, id, npc) = fixture();
        s.handle_find_person_request(id, &request(999));
        assert_eq!(reply(&mut s, id), Some(vec![]));
        s.handle_find_person_request(id, &[0; 3]);
        assert_eq!(reply(&mut s, id), None);
        s.handle_find_person_request(id, &request(npc));
        let b = reply(&mut s, id).expect("a path");
        let n = b.len() / 12;
        assert!(n >= 4, "dest, the points and the closing dest: {n}");
        assert_eq!([f(&b, 0), f(&b, 1), f(&b, 2)], [200.0, 100.0, 300.0]);
        let end = 3 * (n - 1);
        assert_eq!(
            [f(&b, end), f(&b, end + 1), f(&b, end + 2)],
            [200.0, 100.0, 300.0]
        );
    }

    /// Without `Pathing:Find` the packet is the straight line: the destination, the client, the
    /// target and the destination again.
    #[test]
    fn find_person_without_pathing_is_a_straight_line() {
        let (mut s, id, npc) = fixture();
        s.rules.set("Pathing:Find", "false");
        s.handle_find_person_request(id, &request(npc));
        let b = reply(&mut s, id).expect("a path");
        assert_eq!(b.len(), 12 * 4);
        assert_eq!([f(&b, 3), f(&b, 4), f(&b, 5)], [20.0, 10.0, 30.0]);
        assert_eq!([f(&b, 6), f(&b, 7), f(&b, 8)], [200.0, 100.0, 300.0]);
    }
}
