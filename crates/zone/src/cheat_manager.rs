//! `CheatManager` (zone/cheat_manager.cpp): the MQ detectors. Each client keeps one: the distance moved since the
//! last check, the exemptions (a port, a knock back, a shadow step), and the times of the last position check and
//! the last spell memorization. A position update is checked against the run speed (`Cheat:MQWarpDetectionDistanceFactor`),
//! a zone line request that is not near a zone point is MQZone or MQGate, a memorization in the same millisecond
//! as the last one is MQFastMem. Every detection is a `POSSIBLE_HACK` player event, a log line (category Cheat) and,
//! for a warp, `EVENT_WARP`. Rules: `Cheat:Enable*Detector`, `Cheat:MQ*ExemptStatus` (an account of that status or
//! more is exempt; -1 exempts nobody), `Cheat:MarkMQWarpLT`.
//!
//! Fixed vs C++ (operational): the ghost detector (`MQGhost`, a client that does not send `OP_MovementHistoryList`
//! for 70 s) is not armed: the RoF2 client's opcode table has no such opcode, so upstream would log a possible hack
//! on every position update of every RoF2 player after the first minute. Not ported: the `Sense`
//! exemption of the targeting check of `Handle_OP_TargetCommand` (`target_hack_check`, with the `Assist` one), the
//! `OP_UnderWorld` and boat movement checks.

use crate::Server;
use crate::timer::{current_time, current_time64};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exempt {
    ShadowStep = 0,
    KnockBack = 1,
    Port = 2,
    Assist = 3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cheat {
    Warp,
    WarpShadowStep,
    WarpKnockBack,
    WarpLight,
    Zone,
    ZoneUnknownDest,
    Gate,
    FastMem,
    WarpAbsolute,
}

#[derive(Clone, Debug, Default)]
pub struct CheatManager {
    exempt: [bool; 4],
    distance_since_last_check: f32,
    moved: bool,
    time_since_last_position_check: u32,
    time_since_last_memorization: u32,
    /// `m_time_since_last_warp_detection`: no big-warp report before this time (ms)
    warp_quiet_until: u64,
    pub warp_counter: u32,
}

impl CheatManager {
    pub fn exempt(&self, t: Exempt) -> bool {
        self.exempt[t as usize]
    }

    /// `OP_SpawnAppearance` about the client itself: sitting down restarts the memorization clock
    pub fn process_spawn_appearance(&mut self, appearance_type: u16, parameter: u32, now: u32) {
        // AppearanceType::Animation (14), Animation::Sitting (110)
        if appearance_type == 14 && parameter == 110 {
            self.time_since_last_memorization = now;
        }
    }

    /// `ProcessItemVerifyRequest`
    pub fn process_item_verify_request(&mut self, slot: i32, target: u32) {
        if slot == -1 && self.warp_counter != target {
            self.warp_counter = target;
        }
    }

    /// `ClientProcess`: nothing moved, so the clock does not run
    pub fn client_process(&mut self, now: u32) {
        if !self.moved {
            self.time_since_last_position_check = now;
        }
    }
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn dist_no_z(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

impl Server {
    fn cheat_exempt_status(&self, id: u16, rule: &str) -> bool {
        let st = self.rules.i(rule);
        self.entity
            .clients
            .get(&id)
            .is_some_and(|c| i32::from(c.admin) < st || st == -1)
    }

    /// `SetExemptStatus`: turning one on checks the movement so far first
    pub fn cheat_set_exempt(&mut self, id: u16, t: Exempt, v: bool) {
        if v {
            self.cheat_movement_check_timed(id, 1000);
        }
        if let Some(c) = self.cl(id) {
            c.cheat.exempt[t as usize] = v;
        }
    }

    /// `CheatDetected`
    pub fn cheat_detected(&mut self, id: u16, t: Cheat, p1: [f32; 3], p2: [f32; 3]) {
        let rule = |s: &Self, r: &str| s.rules.b(r);
        let now = current_time64();
        let (msg, enabled): (String, bool) = match t {
            Cheat::Warp => {
                let quiet = self
                    .entity
                    .clients
                    .get(&id)
                    .is_none_or(|c| now < c.cheat.warp_quiet_until);
                let on = !quiet
                    && rule(self, "Cheat:EnableMQWarpDetector")
                    && self.cheat_exempt_status(id, "Cheat:MQWarpExemptStatus");
                (
                    format!(
                        "/MQWarp (large warp detection) with location from x [{:.2}] y [{:.2}] z [{:.2}] to x [{:.2}] y [{:.2}] z [{:.2}] Distance [{:.2}]",
                        p1[0],
                        p1[1],
                        p1[2],
                        p2[0],
                        p2[1],
                        p2[2],
                        dist(p1, p2)
                    ),
                    on,
                )
            }
            Cheat::WarpAbsolute => (
                format!(
                    "/MQWarp (Absolute) with location from x [{:.2}] y [{:.2}] z [{:.2}] to x [{:.2}] y [{:.2}] z [{:.2}] Distance [{:.2}]",
                    p1[0],
                    p1[1],
                    p1[2],
                    p2[0],
                    p2[1],
                    p2[2],
                    dist(p1, p2)
                ),
                rule(self, "Cheat:EnableMQWarpDetector")
                    && self.cheat_exempt_status(id, "Cheat:MQWarpExemptStatus"),
            ),
            Cheat::WarpShadowStep => (
                format!(
                    "/MQWarp (ShadowStep) with location from x [{:.2}] y [{:.2}] z [{:.2}] the target was shadow step exempt but we still found this suspicious.",
                    p1[0], p1[1], p1[2]
                ),
                rule(self, "Cheat:EnableMQWarpDetector")
                    && self.cheat_exempt_status(id, "Cheat:MQWarpExemptStatus"),
            ),
            Cheat::WarpKnockBack => (
                format!(
                    "/MQWarp (Knockback) with location from x [{:.2}] y [{:.2}] z [{:.2}] the target was Knock Back exempt but we still found this suspicious.",
                    p1[0], p1[1], p1[2]
                ),
                rule(self, "Cheat:EnableMQWarpDetector")
                    && self.cheat_exempt_status(id, "Cheat:MQWarpExemptStatus"),
            ),
            Cheat::WarpLight => (
                format!(
                    "/MQWarp(Knockback) with location from x [{:.2}] y [{:.2}] z [{:.2}] running fast but not fast enough to get killed, possibly: small warp, speed hack, excessive lag, marked as suspicious.",
                    p1[0], p1[1], p1[2]
                ),
                rule(self, "Cheat:EnableMQWarpDetector")
                    && self.cheat_exempt_status(id, "Cheat:MQWarpExemptStatus")
                    && rule(self, "Cheat:MarkMQWarpLT"),
            ),
            Cheat::Zone => (
                format!(
                    "/MQZone used at x [{:.2}] y [{:.2}] z [{:.2}]",
                    p1[0], p1[1], p1[2]
                ),
                rule(self, "Cheat:EnableMQZoneDetector")
                    && self.cheat_exempt_status(id, "Cheat:MQZoneExemptStatus"),
            ),
            Cheat::ZoneUnknownDest => (
                format!(
                    "/MQZone used at x [{:.2}] y [{:.2}] z [{:.2}] with Unknown Destination",
                    p1[0], p1[1], p1[2]
                ),
                rule(self, "Cheat:EnableMQZoneDetector")
                    && self.cheat_exempt_status(id, "Cheat:MQZoneExemptStatus"),
            ),
            Cheat::Gate => (
                format!(
                    "/MQGate used at x [{:.2}] y [{:.2}] z [{:.2}]",
                    p1[0], p1[1], p1[2]
                ),
                rule(self, "Cheat:EnableMQGateDetector")
                    && self.cheat_exempt_status(id, "Cheat:MQGateExemptStatus"),
            ),
            Cheat::FastMem => (
                format!(
                    "/MQFastMem used at x [{:.2}] y [{:.2}] z [{:.2}]",
                    p1[0], p1[1], p1[2]
                ),
                rule(self, "Cheat:EnableMQFastMemDetector")
                    && self.cheat_exempt_status(id, "Cheat:MQFastMemExemptStatus"),
            ),
        };
        if !enabled {
            return;
        }
        self.pe_possible_hack(id, &msg);
        crate::log!(Cheat, "{msg}");
        if matches!(t, Cheat::Warp | Cheat::WarpAbsolute) {
            self.quest_event_player(
                crate::quest::Event::Warp,
                id,
                &format!("{} {} {}", p1[0], p1[1], p1[2]),
            );
        }
        if t == Cheat::WarpAbsolute
            && let Some(c) = self.cl(id)
        {
            c.cheat.warp_quiet_until = now.wrapping_add(2500);
        }
    }

    /// `MovementCheck(updated_position)`: called with the position of an update before it is applied.
    pub fn cheat_movement_check(&mut self, id: u16, new_pos: [f32; 3]) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let d = dist_no_z([c.position[0], c.position[1], c.position[2]], new_pos);
        let now = current_time();
        let (acc, last) = (
            c.cheat.distance_since_last_check,
            c.cheat.time_since_last_position_check,
        );
        let Some(c) = self.cl(id) else { return };
        if d == 0.0 {
            if acc > 0.0 {
                self.cheat_movement_check_timed(id, 0);
            } else {
                c.cheat.time_since_last_position_check = now;
                c.cheat.moved = false;
            }
        } else {
            c.cheat.distance_since_last_check += d;
            c.cheat.moved = true;
            if last == 0 {
                c.cheat.time_since_last_position_check = now;
            } else {
                self.cheat_movement_check_timed(id, 2500);
            }
        }
    }

    /// `MovementCheck(time_between_checks)`
    pub fn cheat_movement_check_timed(&mut self, id: u16, between: u32) {
        let now = current_time();
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (last, dist_acc) = (
            c.cheat.time_since_last_position_check,
            c.cheat.distance_since_last_check,
        );
        if now.wrapping_sub(last) > between {
            let estimated = dist_acc * 100.0 / now.wrapping_sub(last) as f32;
            // the factor is never below 1.0 in the C++ (std::min with 1.0f: it always divides by at most 1)
            // Client::GetRunspeed(): 0 while rooted, stunned or mezzed
            let speed = self.client_run_speed(id).unwrap_or(0);
            let run_speed =
                speed as f32 / self.rules.r("Cheat:MQWarpDetectionDistanceFactor").min(1.0);
            let c = &self.entity.clients[&id];
            let pos = [c.position[0], c.position[1], c.position[2]];
            let (gm_speed, immobile) = (c.gmspeed, speed == 0);
            let (shadow, knock, port) = (
                c.cheat.exempt(Exempt::ShadowStep),
                c.cheat.exempt(Exempt::KnockBack),
                c.cheat.exempt(Exempt::Port),
            );
            if estimated > run_speed && !gm_speed && !immobile {
                if shadow {
                    if dist_acc > 800.0 {
                        self.cheat_detected(id, Cheat::WarpShadowStep, pos, [0.0; 3]);
                    }
                } else if knock {
                    if estimated > 30.0 {
                        self.cheat_detected(id, Cheat::WarpKnockBack, pos, [0.0; 3]);
                    }
                } else if !port {
                    if estimated > run_speed * 1.5 {
                        self.cheat_detected(id, Cheat::Warp, pos, [0.0; 3]);
                        if let Some(c) = self.cl(id) {
                            c.cheat.time_since_last_position_check = now;
                            c.cheat.distance_since_last_check = 0.0;
                        }
                    } else {
                        self.cheat_detected(id, Cheat::WarpLight, pos, [0.0; 3]);
                    }
                }
            }
            if between != 1000 {
                for t in [Exempt::ShadowStep, Exempt::KnockBack, Exempt::Port] {
                    self.cheat_set_exempt(id, t, false);
                }
            }
            if let Some(c) = self.cl(id) {
                c.cheat.time_since_last_position_check = now;
                c.cheat.distance_since_last_check = 0.0;
            }
        }
    }

    /// `CheckMemTimer` (OP_MemorizeSpell). Kept: the C++ subtracts as unsigned, so only a memorization in the
    /// very millisecond of the last one (or the one before) counts.
    pub fn cheat_check_mem_timer(&mut self, id: u16) {
        let now = current_time();
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let pos = [c.position[0], c.position[1], c.position[2]];
        if c.cheat.time_since_last_memorization.wrapping_sub(now) <= 1 {
            self.cheat_detected(id, Cheat::FastMem, pos, [0.0; 3]);
        }
        if let Some(c) = self.cl(id) {
            c.cheat.time_since_last_memorization = now;
        }
    }

    /// The checks of `Handle_OP_TargetCommand` after a target is set: a GM, `Character:AllowMQTarget`, an assist
    /// that was just allowed, a client, a port, or an extended target may target anything; an untargetable body
    /// type, or a mob beyond the zone's clip plane, is a possible hack and the target is dropped.
    /// shortcut: a zone with no clip plane (0) is not checked (the C++ would drop every target); the Sense
    /// exemption and a bot's pet are not ported.
    pub fn target_hack_check(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let Some(t) = c.combat.target else { return };
        if c.get_gm() || self.rules.b("Character:AllowMQTarget") {
            return;
        }
        if c.cheat.exempt(Exempt::Assist) {
            if let Some(c) = self.cl(id) {
                c.cheat.exempt[Exempt::Assist as usize] = false;
            }
            return;
        }
        if self.entity.clients.contains_key(&t) {
            return;
        }
        let Some(m) = self.entity.mob_ref(t) else {
            return;
        };
        let (tname, tpos, body) = (eq_db_repos::latin1_decode(&m.name), m.position, m.bodytype);
        let who = eq_db_repos::latin1_decode(&c.name);
        let (pos, port, xt) = (c.position, c.cheat.exempt(Exempt::Port), c.xt.has(t));
        if matches!(body, 11 | 60 | 67) {
            let msg = format!(
                "[{who}] attempting to target something untargetable [{tname}] bodytype [{body}]"
            );
            self.pe_possible_hack(id, &msg);
            if let Some(c) = self.cl(id) {
                c.combat.target = None;
            }
            return;
        }
        if port || xt {
            return;
        }
        let clip = self.zone.as_ref().map_or(0.0, |z| z.newzone_data.maxclip);
        let dist2 = |a: [f32; 4]| {
            (a[0] - tpos[0]).powi(2) + (a[1] - tpos[1]).powi(2) + (a[2] - tpos[2]).powi(2)
        };
        // SE_BindSight: a client that sees through another mob may target what that mob can see (the
        // check is only made when the target is out of the bind sight's clip distance)
        let bound = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.combat.bind_sight)
            .and_then(|b| self.entity.mob_ref(b).map(|m| m.position));
        let d2 = dist2(pos);
        if clip > 0.0 && d2 > clip * clip && bound.is_none_or(|b| dist2(b) > clip * clip) {
            let msg = format!(
                "{who} attempting to target something beyond the clip plane of {:.2} units, from ({:.2}, {:.2}, {:.2}) to {tname} ({:.2}, {:.2}, {:.2})",
                clip * clip,
                pos[0],
                pos[1],
                pos[2],
                tpos[0],
                tpos[1],
                tpos[2]
            );
            self.pe_possible_hack(id, &msg);
            if let Some(c) = self.cl(id) {
                c.combat.target = None;
            }
        }
    }

    /// Zone line requests that no zone point explains: MQGate when the destination is the bind zone, else MQZone.
    pub fn cheat_bad_zone_request(&mut self, id: u16, target_zone: u32, at: [f32; 3]) {
        let bind = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.pp.binds[0].zone_id);
        let t = if bind == target_zone {
            Cheat::Gate
        } else {
            Cheat::Zone
        };
        self.cheat_detected(id, t, at, [0.0; 3]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Client;

    fn setup() -> (Server, u16, tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        s.world
            .on_event(&crate::servertalk::LinkEvent::Connected(tx));
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.runspeed = 0.7;
        c.name = b"Tester".to_vec();
        c.character_id = 4;
        c.position = [0.0; 4];
        let id = s.entity.add_client(c);
        (s, id, rx)
    }

    fn hacks(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) -> Vec<String> {
        let mut out = vec![];
        while let Ok(f) = rx.try_recv() {
            if let Some((op, d)) = eq_servertalk::parse_message(&f[5..])
                && op == crate::servertalk::OP_PLAYER_EVENT
                && let Some(e) = rust_queryserv::events::decode_player_event(d)
            {
                out.push(String::from_utf8_lossy(&e.event_data).to_string());
            }
        }
        out
    }

    /// zone.cpp:2066-2074: an unsolicited zone request far from every zone line, with no water map.
    #[tokio::test]
    async fn a_zone_request_far_from_the_line_is_an_unknown_destination() {
        let (mut s, id, mut rx) = setup();
        s.zone.as_mut().unwrap().zone_point_list = vec![crate::zone::ZonePoint {
            x: 1000.0,
            target_zone_id: 4,
            client_version_mask: u32::MAX,
            ..Default::default()
        }];
        let mut zc: crate::structs::emu::ZoneChange_Struct = crate::pod::zeroed();
        zc.zoneID = 4;
        for exempt in [false, true] {
            s.cl(id).unwrap().cheat.exempt[Exempt::Port as usize] = exempt;
            s.handle_zone_change(id, crate::pod::bytes(&zc)).await;
            let unknown = hacks(&mut rx)
                .iter()
                .any(|h| h.contains("with Unknown Destination"));
            assert_eq!(unknown, !exempt);
        }
    }

    #[tokio::test]
    async fn a_big_jump_is_a_warp_and_a_slow_walk_is_not() {
        let (mut s, id, mut rx) = setup();
        // the MQ warp check is armed by default; POSSIBLE_HACK is on by default
        s.cheat_movement_check(id, [0.0, 0.0, 0.0]);
        // 2000 units in 3 s of the clock: 2000 * 100 / 3000 = 66.7 > run speed (28, the int GetRunspeed) * 1.5
        s.cl(id).unwrap().cheat.time_since_last_position_check = 7_000;
        s.cl(id).unwrap().cheat.moved = true;
        s.cl(id).unwrap().cheat.distance_since_last_check = 2000.0;
        s.cheat_movement_check(id, [0.0, 0.0, 0.0]);
        // d == 0 with a distance gathered: the timed check runs
        let h = hacks(&mut rx);
        assert_eq!(h.len(), 1, "{h:?}");
        assert!(h[0].contains("/MQWarp (large warp detection)"), "{h:?}");
        // a GM speed or an exemption (a port) is not reported
        s.cl(id).unwrap().cheat.time_since_last_position_check = 7_000;
        s.cl(id).unwrap().cheat.distance_since_last_check = 2000.0;
        s.cl(id).unwrap().cheat.exempt[Exempt::Port as usize] = true;
        s.cheat_movement_check_timed(id, 0);
        assert!(hacks(&mut rx).is_empty());
    }

    #[tokio::test]
    async fn the_exempt_status_rule_and_the_detector_rules_switch_a_detection_off() {
        let (mut s, id, mut rx) = setup();
        s.cheat_bad_zone_request(id, 99, [1.0, 2.0, 3.0]);
        assert_eq!(
            hacks(&mut rx),
            [r#"{"message":"/MQZone used at x [1.00] y [2.00] z [3.00]"}"#]
        );
        s.cl(id).unwrap().pp.binds[0].zone_id = 99;
        s.cheat_bad_zone_request(id, 99, [1.0, 2.0, 3.0]);
        assert!(hacks(&mut rx)[0].contains("/MQGate"));
        // an account at or above the exempt status is not reported (-1 exempts nobody)
        s.rules.set("Cheat:MQGateExemptStatus", "0");
        s.cheat_bad_zone_request(id, 99, [1.0, 2.0, 3.0]);
        assert!(hacks(&mut rx).is_empty());
        s.rules.set("Cheat:EnableMQZoneDetector", "false");
        s.cheat_bad_zone_request(id, 5, [1.0, 2.0, 3.0]);
        assert!(hacks(&mut rx).is_empty());
    }

    #[tokio::test]
    async fn fast_memorization_is_only_the_same_millisecond_as_upstream_computes_it() {
        let (mut s, id, mut rx) = setup();
        s.cl(id).unwrap().cheat.time_since_last_memorization = 0;
        // last (0) - now (10000) wraps: not reported
        s.cheat_check_mem_timer(id);
        assert!(hacks(&mut rx).is_empty());
        // the same ms again: reported
        s.cheat_check_mem_timer(id);
        assert!(hacks(&mut rx)[0].contains("/MQFastMem"));
    }

    /// The quiet time after a warp report ends also when it runs over the u32 clock's wrap.
    #[tokio::test]
    async fn the_warp_quiet_time_ends_after_the_clock_wrap() {
        let (mut s, id, mut rx) = setup();
        let start = u64::from(u32::MAX) - 1_000;
        crate::timer::set_for_test64(start);
        s.cheat_detected(id, Cheat::WarpAbsolute, [0.0; 3], [0.0; 3]);
        hacks(&mut rx);
        // quiet for 2.5 s, over the wrap
        for (at, reports) in [(start + 2000, 0), (start + 60_000, 1)] {
            crate::timer::set_for_test64(at);
            s.cheat_detected(id, Cheat::Warp, [0.0; 3], [0.0; 3]);
            assert_eq!(hacks(&mut rx).len(), reports, "at {at}");
        }
    }
}
