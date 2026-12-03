//! Client opcodes of the gap list, part E (client_packet.cpp) - upstream 1d9cb5c: `OP_Animation`,
//! `OP_Damage`, `OP_Death`, `OP_VoiceMacroIn` (with `Client::VoiceMacroReceived` and
//! `WorldServer::SendVoiceMacro`; the answer of the world is in worldops.rs) and
//! `OP_TaskHistoryRequest` (`ClientTaskState::SendTaskHistory`).
//!
//! `OP_FindPersonRequest` is `Client::SendPath` with pathing.cpp `CullPoints` and
//! `Client::SendPathPacket` (built at once; upstream culls the points on a worker task).
//!
//! Not ported: the mercenary opcodes.

use eq_formulas::combat::DamageHitInfo;
use eq_formulas::mob::HIGHEST_SKILL;
use eq_map::Vec3;
use eq_map::pathfinder::PATHING_NOT_DISABLED;
use eq_rof2::ops::{OP_Damage, OP_FindPersonReply, OP_TaskHistoryReply};

use crate::Server;

/// `ServerVoiceMacro_Struct`: From[64], To[64] (or the group or raid id), Type, Voice, MacroNumber
const SERVER_VOICE_MACRO_SIZE: usize = 140;
/// `VoiceMacroIn_Struct`: 64 unknown bytes, Type, Target[64], 4 unknown bytes, MacroNumber
const VOICE_MACRO_IN_SIZE: usize = 140;
const VOICE_MACRO_TELL: u32 = 1;
const VOICE_MACRO_GROUP: u32 = 2;
const VOICE_MACRO_RAID: u32 = 3;
/// `DamageTypeFalling`
const DAMAGE_TYPE_FALLING: u8 = 0xFC;
/// the completed tasks the client was sent (the newest ones)
const COMPLETED_TASKS_SENT: usize = 50;

/// `HEAD_POSITION`: the part of its size a mob sees from
const HEAD_POSITION: f32 = 0.9;
/// the points the client takes in one path
const MAX_PATH_POINTS: usize = 36;
/// AccountStatus::Steward
const STATUS_STEWARD: i16 = 10;
/// Chat::System
const CHAT_SYSTEM: u32 = 335;

/// CullPoints: while the path has 36 points or more, a point is dropped when the one before it sees
/// the one after it.
pub(crate) fn cull_points(points: &mut Vec<[f32; 3]>, los: impl Fn([f32; 3], [f32; 3]) -> bool) {
    let mut i = 0;
    while i < points.len() {
        loop {
            if i + 2 >= points.len() || points.len() < MAX_PATH_POINTS {
                return;
            }
            if los(points[i], points[i + 2]) {
                points.remove(i + 1);
            } else {
                break;
            }
        }
        i += 1;
    }
}

/// The `FindPersonResult_Struct` of a path: the destination, the points, and the destination again.
/// A `FindPerson_Point` is y, x, z.
pub(crate) fn path_packet(points: &[[f32; 3]]) -> Vec<u8> {
    let Some(last) = points.last() else {
        return vec![];
    };
    let mut p = Vec::with_capacity((points.len() + 2) * 12);
    for [x, y, z] in std::iter::once(last)
        .chain(points)
        .chain(std::iter::once(last))
    {
        p.extend(y.to_le_bytes());
        p.extend(x.to_le_bytes());
        p.extend(z.to_le_bytes());
    }
    p
}

/// GetPlayerRaceValue: the index of a player race (1 to 16), 0 for any other race
pub(crate) fn player_race_value(race: u16) -> u32 {
    match race {
        1..=12 => u32::from(race),
        128 => 13,
        130 => 14,
        330 => 15,
        522 => 16,
        _ => 0,
    }
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

/// The bytes of a NUL-terminated string in a fixed field
fn field(d: &[u8]) -> &[u8] {
    &d[..d.iter().position(|&b| b == 0).unwrap_or(d.len())]
}

impl Server {
    /// Handle_OP_Animation: `Animation_Struct` (spawn id, speed, action)
    pub(crate) fn handle_animation(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            crate::log!(
                Error,
                "Received invalid sized OP_Animation: got [{}], expected [4]",
                d.len()
            );
            return;
        }
        self.do_anim_speed(id, d[3], d[2]);
    }

    /// Handle_OP_Damage: the client's `CombatDamage_Struct` goes to the other clients, and back to
    /// the sender unless it is falling damage.
    pub(crate) fn handle_damage(&mut self, id: u16, d: &[u8]) {
        const SIZE: usize = std::mem::size_of::<eq_rof2::structs::emu::CombatDamage_Struct>();
        if d.len() != SIZE {
            crate::log!(
                Error,
                "Received invalid sized OP_Damage: got [{}], expected [{SIZE}]",
                d.len()
            );
            return;
        }
        self.entity
            .queue_clients(Some(id), d[4] == DAMAGE_TYPE_FALLING, OP_Damage, d);
    }

    /// Handle_OP_Death: the client says it died (`Death_Struct`); believed only when it has no hit
    /// points left.
    pub(crate) async fn handle_death(&mut self, id: u16, d: &[u8]) {
        if d.len() != 32 {
            return;
        }
        let (killer, spell, skill, damage) =
            (u32_at(d, 4), u32_at(d, 16), u32_at(d, 20), u32_at(d, 24));
        if skill as usize > HIGHEST_SKILL {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if c.combat_hp() > 0 {
            return;
        }
        // entity_list.GetMob(killer_id): nobody when there is no such mob
        let killer = u16::try_from(killer)
            .ok()
            .filter(|k| self.entity.clients.contains_key(k) || self.entity.npcs.contains_key(k))
            .unwrap_or(0);
        let hit = DamageHitInfo {
            damage_done: i64::from(damage),
            skill: skill as usize,
            ..Default::default()
        };
        let spell = u16::try_from(spell).ok().filter(|s| *s != 0xFFFF);
        self.client_melee_death(id, killer, &hit, spell).await;
    }

    /// Handle_OP_VoiceMacroIn, Client::VoiceMacroReceived and WorldServer::SendVoiceMacro: the macro
    /// goes to the world with the sender's voice (player race index * 2 + gender); a group or raid
    /// macro needs the sender in one.
    pub(crate) fn handle_voice_macro_in(&mut self, id: u16, d: &[u8]) {
        if d.len() != VOICE_MACRO_IN_SIZE {
            crate::log!(
                Debug,
                "Size mismatch in OP_VoiceMacroIn expected [{VOICE_MACRO_IN_SIZE}] got [{}]",
                d.len()
            );
            return;
        }
        if !self.rules.b("Chat:EnableVoiceMacros") {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (typ, number) = (u32_at(d, 64), u32_at(d, 136));
        let name = eq_db_repos::latin1_decode(&c.name);
        let mut p = vec![0u8; SERVER_VOICE_MACRO_SIZE];
        let n = c.name.len().min(63);
        p[..n].copy_from_slice(&c.name[..n]);
        match typ {
            VOICE_MACRO_TELL => {
                let to = field(&d[68..132]);
                let n = to.len().min(63);
                p[64..64 + n].copy_from_slice(&to[..n]);
            }
            VOICE_MACRO_GROUP => {
                let Some(g) = self.groups.get_group_by_client_name(&name) else {
                    return;
                };
                p[64..68].copy_from_slice(&g.id.to_le_bytes());
            }
            VOICE_MACRO_RAID => {
                let Some(r) = self
                    .raids
                    .raids
                    .values()
                    .find(|r| r.member(&name).is_some())
                else {
                    return;
                };
                p[64..68].copy_from_slice(&r.id.to_le_bytes());
            }
            _ => {}
        }
        let mut race = player_race_value(c.race);
        if race == 0 {
            race = c.pp.race;
        }
        let voice = race * 2 + u32::from(c.gender);
        p[128..132].copy_from_slice(&typ.to_le_bytes());
        p[132..136].copy_from_slice(&voice.to_le_bytes());
        p[136..140].copy_from_slice(&number.to_le_bytes());
        if !self.world.send(crate::worldops::OP_VOICE_MACRO, &p)
            && let Some(c) = self.cl(id)
        {
            c.message(0, "Error: World server disconnected");
        }
    }

    /// Handle_OP_FindPersonRequest: `FindPersonRequest_Struct` (the spawn id, the client's position)
    pub(crate) fn handle_find_person_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            crate::log!(
                Error,
                "Error in FindPersonRequest_Struct. Expected size of: 16, but got: {}",
                d.len()
            );
            return;
        }
        let target = u16::try_from(u32_at(d, 0)).ok();
        self.send_path(id, target);
    }

    /// Client::SendPath: the path to a mob for /find. An empty reply when there is no such mob, or
    /// no whole path to it.
    pub(crate) fn send_path(&mut self, id: u16, target: Option<u16>) {
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        let (from, my_size) = (me.position, me.size);
        // entity_list.GetMob
        let found = target.and_then(|t| {
            if let Some(c) = self.entity.clients.get(&t) {
                Some((
                    c.position,
                    c.size,
                    Some((c.bazaar.trader || c.buyer.active, c.name.clone())),
                ))
            } else {
                self.entity.npcs.get(&t).map(|n| (n.position, n.size, None))
            }
        });
        let Some((to, size, client)) = found else {
            if let Some(c) = self.cl(id) {
                c.queue(OP_FindPersonReply, vec![]);
            }
            return;
        };
        let find = self.rules.b("Pathing:Find");
        if !find
            && self.rules.b("Bazaar:EnableWarpToTrader")
            && let Some((true, name)) = &client
        {
            let Some((zone_id, instance_id)) =
                self.zone.as_ref().map(|z| (z.zone_id, z.instance_id))
            else {
                return;
            };
            if let Some(c) = self.cl(id) {
                c.message(
                    crate::inventory::chat_color::YELLOW,
                    &format!("Moving you to Trader {}.", eq_db_repos::latin1_decode(name)),
                );
            }
            self.move_pc(id, zone_id, instance_id, [to[0], to[1], to[2], 0.0]);
            return;
        }
        let here = [from[0], from[1], from[2]];
        let there = [to[0], to[1], to[2]];
        let mut points = vec![];
        if !find {
            points.extend([here, there]);
        } else {
            let head =
                |z: f32, size: f32| z + (if size < 6.0 { 6.0 } else { size }) * HEAD_POSITION;
            let start = Vec3::new(here[0], here[1], head(here[2], my_size));
            let end = Vec3::new(there[0], there[1], head(there[2], size));
            let (mut partial, mut stuck) = (false, false);
            let route = match self.zone.as_mut() {
                Some(z) => z.spawns.pathing.find_route(
                    &start,
                    &end,
                    &mut partial,
                    &mut stuck,
                    PATHING_NOT_DISABLED,
                ),
                None => vec![],
            };
            let Some(last) = route.last().filter(|_| !partial) else {
                if let Some(c) = self.cl(id) {
                    c.queue(OP_FindPersonReply, vec![]);
                }
                return;
            };
            // the order of live: the end of the route, where the client is, then the route
            points.push([last.pos.x, last.pos.y, last.pos.z]);
            points.push(here);
            let mut leads_to_teleporter = false;
            for n in &route {
                if n.teleport {
                    leads_to_teleporter = true;
                    break;
                }
                points.push([n.pos.x, n.pos.y, n.pos.z]);
            }
            if !leads_to_teleporter {
                points.push(there);
            }
        }
        self.send_path_packet(id, points);
    }

    /// Client::SendPathPacket: the culled points, when they are between 2 and 36.
    pub(crate) fn send_path_packet(&mut self, id: u16, mut points: Vec<[f32; 3]>) {
        if let Some(map) = self.zone.as_ref().and_then(|z| z.spawns.map.as_ref()) {
            cull_points(&mut points, |a, b| {
                map.check_los(Vec3::new(a[0], a[1], a[2]), Vec3::new(b[0], b[1], b[2]))
            });
        }
        let Some(c) = self.cl(id) else { return };
        let gm = c.admin > STATUS_STEWARD;
        let n = points.len();
        if !(2..=MAX_PATH_POINTS).contains(&n) {
            if gm {
                let m = if n < 2 {
                    "Too few points".to_string()
                } else {
                    format!("Too many points {n}")
                };
                c.message(CHAT_SYSTEM, &m);
            }
            c.queue(OP_FindPersonReply, vec![]);
            return;
        }
        if gm {
            c.message(CHAT_SYSTEM, &format!("Total points {n}"));
        }
        c.queue(OP_FindPersonReply, path_packet(&points));
    }

    /// Handle_OP_TaskHistoryRequest and ClientTaskState::SendTaskHistory: the activities that were
    /// done of a completed task. The client counts within the newest 50 it was sent.
    pub(crate) fn handle_task_history_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            crate::log!(
                Debug,
                "Size mismatch in OP_TaskHistoryRequest expected [4] got [{}]",
                d.len()
            );
            return;
        }
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            return;
        }
        let index = u32_at(d, 0);
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let done = &c.tasks.completed_tasks;
        let adjusted =
            i64::from(index as i32) + done.len().saturating_sub(COMPLETED_TASKS_SENT) as i64;
        let Some(completed) = usize::try_from(adjusted).ok().and_then(|i| done.get(i)) else {
            return;
        };
        if completed.task_id as i32 <= -1 {
            return;
        }
        let Some(task) = self.tasks.get_task(completed.task_id) else {
            return;
        };
        let activities: Vec<_> = task
            .activities
            .iter()
            .take(task.activity_count)
            .enumerate()
            .filter(|(i, _)| completed.activity_done.get(*i).copied().unwrap_or(false))
            .map(|(_, a)| a)
            .collect();
        // the index the client sent, then the count
        let mut p = index.to_le_bytes().to_vec();
        p.extend((activities.len() as u32).to_le_bytes());
        for a in activities {
            p.extend((a.activity_type as i32 as u32).to_le_bytes());
            p.extend(eq_db_repos::latin1_encode(&a.target_name));
            p.push(0);
            p.extend(eq_db_repos::latin1_encode(&a.item_list));
            p.push(0);
            p.extend((a.goal_count as u32).to_le_bytes());
            p.extend(0xffff_ffffu32.to_le_bytes());
            p.extend(0xffff_ffffu32.to_le_bytes());
            p.extend((a.zone_ids.first().copied().unwrap_or(0) as u32).to_le_bytes());
            p.extend(0u32.to_le_bytes());
            p.extend(eq_db_repos::latin1_encode(&a.description_override));
            p.push(0);
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_TaskHistoryReply, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest;
    use eq_rof2::ops::{OP_Animation, OP_VoiceMacroOut};

    fn client(s: &mut Server, name: &str) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        c.current_hp = 100;
        let id = s.entity.add_client(c);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        id
    }

    fn got(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
        s.cl(id)
            .unwrap()
            .outbox
            .drain(..)
            .filter(|(o, _)| *o == op)
            .map(|(_, p)| p)
            .collect()
    }

    #[test]
    fn the_player_race_value_is_the_index_of_the_sixteen_player_races() {
        assert_eq!(player_race_value(1), 1);
        assert_eq!(player_race_value(12), 12);
        assert_eq!(player_race_value(128), 13);
        assert_eq!(player_race_value(130), 14);
        assert_eq!(player_race_value(330), 15);
        assert_eq!(player_race_value(522), 16);
        assert_eq!(player_race_value(13), 0);
        assert_eq!(player_race_value(0), 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn damage_goes_to_the_others_and_falling_damage_not_back_to_the_sender() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let me = client(&mut s, "Me");
        let other = client(&mut s, "Other");
        let mut d = vec![0u8; 27];
        d[4] = 1;
        s.handle_damage(me, &d);
        assert_eq!(got(&mut s, me, OP_Damage), [d.clone()]);
        assert_eq!(got(&mut s, other, OP_Damage), [d.clone()]);
        d[4] = DAMAGE_TYPE_FALLING;
        s.handle_damage(me, &d);
        assert!(got(&mut s, me, OP_Damage).is_empty());
        assert_eq!(got(&mut s, other, OP_Damage), [d.clone()]);
        // a wrong size is dropped
        s.handle_damage(me, &d[..26]);
        assert!(got(&mut s, other, OP_Damage).is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_animation_is_shown_to_the_others() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let me = client(&mut s, "Me");
        let other = client(&mut s, "Other");
        s.handle_animation(me, &[0, 0, 0]);
        assert!(got(&mut s, other, OP_Animation).is_empty());
        // DoAnim is held back by the animation timer
        s.cl(me).unwrap().combat.timers.animation.trigger();
        s.handle_animation(me, &[0, 0, 10, 5]);
        let l = got(&mut s, other, OP_Animation);
        assert_eq!(l.len(), 1);
        assert_eq!(&l[0][2..4], [10, 5], "speed and action");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_death_report_is_ignored_while_the_client_has_hit_points() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let me = client(&mut s, "Me");
        let mut d = vec![0u8; 32];
        d[24..28].copy_from_slice(&50u32.to_le_bytes());
        s.handle_death(me, &d).await;
        assert!(!s.entity.clients[&me].combat.dead);
        // a skill that does not exist is dropped before the hit points are looked at
        s.cl(me).unwrap().set_combat_hp(0);
        d[20..24].copy_from_slice(&200u32.to_le_bytes());
        s.handle_death(me, &d).await;
        assert!(!s.entity.clients[&me].combat.dead);
        s.handle_death(me, &d[..31]).await;
        assert!(!s.entity.clients[&me].combat.dead);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_voice_macro_from_the_world_reaches_the_named_client_and_the_group() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let me = client(&mut s, "Me");
        let mate = client(&mut s, "Mate");
        let other = client(&mut s, "Other");
        let mut g = crate::groups::Group::new(7, "Me".into());
        g.add_member("Me".into(), 1, false);
        g.add_member("Mate".into(), 2, false);
        s.groups.groups.insert(7, g);

        let mut d = vec![0u8; SERVER_VOICE_MACRO_SIZE];
        d[..5].copy_from_slice(b"Other");
        d[64..66].copy_from_slice(b"Me");
        d[128..132].copy_from_slice(&VOICE_MACRO_TELL.to_le_bytes());
        d[132..136].copy_from_slice(&3u32.to_le_bytes());
        d[136..140].copy_from_slice(&12u32.to_le_bytes());
        s.world_voice_macro(&d);
        let l = got(&mut s, me, OP_VoiceMacroOut);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].len(), 140, "VoiceMacroOut_Struct");
        assert_eq!(field(&l[0][..64]), b"Other");
        assert_eq!(u32_at(&l[0], 64), VOICE_MACRO_TELL);
        assert_eq!(u32_at(&l[0], 72), 3);
        assert_eq!(u32_at(&l[0], 76), 12);
        assert!(got(&mut s, mate, OP_VoiceMacroOut).is_empty());

        d[64..128].fill(0);
        d[64..68].copy_from_slice(&7u32.to_le_bytes());
        d[128..132].copy_from_slice(&VOICE_MACRO_GROUP.to_le_bytes());
        s.world_voice_macro(&d);
        assert_eq!(got(&mut s, me, OP_VoiceMacroOut).len(), 1);
        assert_eq!(got(&mut s, mate, OP_VoiceMacroOut).len(), 1);
        assert!(got(&mut s, other, OP_VoiceMacroOut).is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_voice_macro_needs_the_rule_the_size_and_a_group_for_a_group_macro() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let me = client(&mut s, "Me");
        let mut d = vec![0u8; VOICE_MACRO_IN_SIZE];
        d[64..68].copy_from_slice(&VOICE_MACRO_GROUP.to_le_bytes());
        // no group: nothing is sent, so nothing is said about the world either
        s.handle_voice_macro_in(me, &d);
        assert!(s.cl(me).unwrap().outbox.is_empty());
        s.handle_voice_macro_in(me, &d[..100]);
        assert!(s.cl(me).unwrap().outbox.is_empty());
        s.rules.set("Chat:EnableVoiceMacros", "false");
        d[64..68].copy_from_slice(&VOICE_MACRO_TELL.to_le_bytes());
        s.handle_voice_macro_in(me, &d);
        assert!(s.cl(me).unwrap().outbox.is_empty());
    }

    #[test]
    fn points_are_culled_only_from_a_path_of_36_or_more() {
        let line = |n: usize| (0..n).map(|i| [i as f32, 0.0, 0.0]).collect::<Vec<_>>();
        let mut short = line(35);
        cull_points(&mut short, |_, _| true);
        assert_eq!(short.len(), 35);
        // everything sees everything: points go until 35 are left
        let mut long = line(40);
        cull_points(&mut long, |_, _| true);
        assert_eq!(long.len(), 35);
        assert_eq!(long[0], [0.0, 0.0, 0.0]);
        assert_eq!(long[34], [39.0, 0.0, 0.0]);
        // nothing sees anything: nothing goes
        let mut blind = line(40);
        cull_points(&mut blind, |_, _| false);
        assert_eq!(blind.len(), 40);
        // the packet: the last point, the points, the last point again; a point is y, x, z
        let p = path_packet(&[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]);
        assert_eq!(p.len(), 48);
        let f = |i: usize| f32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!([f(0), f(1), f(2)], [5.0, 4.0, 6.0]);
        assert_eq!([f(3), f(4), f(5)], [2.0, 1.0, 3.0]);
        assert_eq!([f(9), f(10), f(11)], [5.0, 4.0, 6.0]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn find_sends_the_path_or_an_empty_reply_and_warps_to_a_trader() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let me = client(&mut s, "Me");
        let other = client(&mut s, "Other");
        s.cl(me).unwrap().position = [1.0, 2.0, 3.0, 0.0];
        s.cl(other).unwrap().position = [10.0, 20.0, 30.0, 0.0];
        // nobody with that id: an empty reply
        let mut d = 999u32.to_le_bytes().to_vec();
        d.extend([0u8; 12]);
        s.handle_find_person_request(me, &d);
        assert_eq!(got(&mut s, me, OP_FindPersonReply), [Vec::<u8>::new()]);
        // without a navmesh the route is the straight line: its end, where we are, both ends of
        // the route and the target
        d[..4].copy_from_slice(&u32::from(other).to_le_bytes());
        s.handle_find_person_request(me, &d);
        let l = got(&mut s, me, OP_FindPersonReply);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].len(), (5 + 2) * 12);
        let f = |i: usize| f32::from_le_bytes(l[0][i * 4..i * 4 + 4].try_into().unwrap());
        // the destination field is the last point: the target (y, x, z)
        assert_eq!([f(0), f(1), f(2)], [20.0, 10.0, 30.0]);
        // the second point of the path is the client's position
        assert_eq!([f(6), f(7), f(8)], [2.0, 1.0, 3.0]);
        // a wrong size is dropped
        s.handle_find_person_request(me, &d[..12]);
        assert!(got(&mut s, me, OP_FindPersonReply).is_empty());

        // with Pathing:Find off the path is the two ends
        s.rules.set("Pathing:Find", "false");
        s.handle_find_person_request(me, &d);
        let l = got(&mut s, me, OP_FindPersonReply);
        assert_eq!(l[0].len(), (2 + 2) * 12);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_task_history_lists_the_activities_that_were_done() {
        use crate::tasks::{ActivityInformation, CompletedTaskInformation, TaskInformation};
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let me = client(&mut s, "Me");
        let activity = |target: &str, zone: i32| ActivityInformation {
            target_name: target.into(),
            item_list: "items".into(),
            description_override: "text".into(),
            goal_count: 4,
            zone_ids: vec![zone],
            ..Default::default()
        };
        let task = TaskInformation {
            activity_count: 2,
            activities: vec![activity("a_rat", 22), activity("a_bat", 23)],
            ..Default::default()
        };
        s.tasks.tasks.insert(9, task);
        let mut done = CompletedTaskInformation {
            task_id: 9,
            completed_time: 0,
            activity_done: [false; crate::tasks::MAXACTIVITIESPERTASK],
        };
        done.activity_done[1] = true;
        s.cl(me).unwrap().tasks.completed_tasks.push(done);

        s.handle_task_history_request(me, &0u32.to_le_bytes());
        let l = got(&mut s, me, OP_TaskHistoryReply);
        assert_eq!(l.len(), 1);
        let p = &l[0];
        assert_eq!(u32_at(p, 0), 0, "the index the client sent");
        assert_eq!(u32_at(p, 4), 1, "one activity was done");
        assert_eq!(&p[12..18], b"a_bat\0");
        assert_eq!(&p[18..24], b"items\0");
        assert_eq!(u32_at(p, 24), 4);
        assert_eq!(u32_at(p, 28), 0xffff_ffff);
        assert_eq!(u32_at(p, 36), 23);
        assert_eq!(&p[44..], b"text\0");

        // an index past the list, and a task that is gone
        s.handle_task_history_request(me, &1u32.to_le_bytes());
        s.tasks.tasks.clear();
        s.handle_task_history_request(me, &0u32.to_le_bytes());
        assert!(got(&mut s, me, OP_TaskHistoryReply).is_empty());
    }
}
