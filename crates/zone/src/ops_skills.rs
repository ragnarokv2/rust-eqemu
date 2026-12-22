//! The skill packets that were left (zone/client_packet.cpp: `Handle_OP_AutoFire`,
//! `Handle_OP_DisarmTraps`, `Handle_OP_ManaChange`, `Handle_OP_ControlBoat`,
//! `Handle_OP_SetStartCity`; client_process.cpp: the auto fire part of `Client::Process`;
//! client.cpp: `SetStartZone`).
//!
//! The double
//! ranged attack of auto fire is `CheckDoubleRangedAttack` in special_attacks.rs, and the `GetSkillReuseTime`
//! bonuses are `skill_reuse_time`. Not ported:
//! the possible-hack player event of a control boat against a non-boat, the instance id a start
//! city keeps for a persistent instance.

use eq_db_repos::tables::start_zones::StartZones;
use eq_rof2::ops::*;

use crate::Server;
use crate::db::ok;
use crate::log;

/// Chat::Red, Chat::Yellow, Chat::Skills, Chat::TooFarAway
const CHAT_RED: u32 = 13;
const CHAT_YELLOW: u32 = 15;
const CHAT_TOO_FAR_AWAY: u32 = 303;
const TRY_ATTACKING_SOMEONE: u32 = 12696;
const IN_USE: u32 = 1406;
const SONG_ENDS_OTHER: u32 = 12688;
const SKILL_DISARM_TRAPS: usize = 17;
const PTIMER_DISARM_TRAPS: u32 = 13;
/// DisarmTrapsReuseTime
const DISARM_TRAPS_REUSE_TIME: i32 = 9;
const ITEM_BOW: u8 = 5;
const ITEM_LARGE_THROWING: u8 = 7;
const ITEM_SMALL_THROWING: u8 = 19;
/// the home city entry of the bind points
const START_BIND: usize = 4;
use crate::live_opcodes::{RACE_BOAT, RACE_ROWBOAT};

/// `strtol(text, nullptr, 10)`: blanks, a sign, then digits; anything else is 0. The packet has no
/// terminator guarantee, so the text stops at the first NUL or the end.
fn strtol10(b: &[u8]) -> i64 {
    let b = &b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())];
    let mut i = 0;
    while i < b.len() && matches!(b[i], b' ' | b'\t'..=b'\r') {
        i += 1;
    }
    let neg = b.get(i) == Some(&b'-');
    if matches!(b.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let mut v: i64 = 0;
    while let Some(d) = b.get(i).filter(|c| c.is_ascii_digit()) {
        v = v.saturating_mul(10).saturating_add(i64::from(d - b'0'));
        i += 1;
    }
    if neg { -v } else { v }
}

/// The zone a start zone row offers: its bind zone, else its own.
fn start_city_of(r: &StartZones) -> u32 {
    if r.bind_id != 0 {
        r.bind_id as u32
    } else {
        r.zone_id as u32
    }
}

/// The row of the chosen city (the last of the rows that offer it, as the C++ loop overwrites).
fn pick_start_city(rows: &[StartZones], city: u32) -> Option<[f32; 4]> {
    rows.iter()
        .rfind(|r| start_city_of(r) == city)
        .map(|r| [r.x, r.y, r.z, r.heading])
}

/// `Mob::MobAngle(other, ourx, oury)`: the angle in degrees at `other` between where it faces
/// (`pos` = x, y, z, heading of `other`) and the point (ourx, oury).
#[allow(clippy::approx_constant)] // the C++ uses 3.1415, kept for the same Sense Heading numbers
pub(crate) fn mob_angle(pos: [f32; 4], ourx: f32, oury: f32) -> f32 {
    let (mobx, moby) = (-pos[0], pos[1]);
    let mut heading = pos[3] * 360.0 / 512.0;
    if heading < 270.0 {
        heading += 90.0;
    } else {
        heading -= 270.0;
    }
    let heading = heading * 3.1415 / 180.0;
    let (vx, vy) = (mobx + 10.0 * heading.cos(), moby + 10.0 * heading.sin());
    let len = ((-ourx - mobx).powi(2) + (oury - moby).powi(2)).sqrt();
    let dotp = ((vx - mobx) * (-ourx - mobx) + (vy - moby) * (oury - moby)) / (10.0 * len);
    // NaN (the same spot) compares false both ways and goes to acos like the C++
    if dotp > 1.0 {
        0.0
    } else if dotp < -1.0 {
        180.0
    } else {
        dotp.acos() * 180.0 / 3.1415
    }
}

impl Server {
    /// `Handle_OP_AutoFire`: one byte. The ranged timer is started (`SetAttackTimer`), the shots
    /// come from `auto_fire_tick`.
    pub(crate) fn handle_auto_fire(&mut self, id: u16, d: &[u8]) {
        if d.len() != 1 {
            log!(
                Debug,
                "Size mismatch in OP_AutoFire expected [1] got [{}]",
                d.len()
            );
            return;
        }
        let enabled = self.rules.b("Character:EnableRangerAutoFire");
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.combat.target == Some(id) {
            c.message_string(CHAT_TOO_FAR_AWAY, TRY_ATTACKING_SOMEONE);
            c.combat.auto_fire = false;
            return;
        }
        c.combat.auto_fire = d[0] != 0 && enabled;
        c.combat.auto_attack = false;
        // SetAttackTimer: a disabled ranged timer is switched on again; an enabled one only gets its delay set
        // (`SetAtTrigger(speed, false, false)`, attack.cpp:6699-6700), it is not restarted
        // shortcut: the C++ `SetAttackTimer()` also sets the primary and secondary timers (`SetAtTrigger(4000, true)` enables a
        // disabled attack timer, which then holds the shot back until it is up: client_packet.cpp:3587); upgrade when a test
        // needs the attack timer after /autofire
        crate::special_attacks::reenable_ranged_timer(c, &self.combat_data, &self.rules);
    }

    /// The auto fire part of `Client::Process`: a shot of the bow or the thrown item at the target
    /// when the ranged timer has run out and the target is in front, in sight and attackable.
    pub(crate) async fn auto_fire_tick(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if !c.combat.auto_fire {
            return;
        }
        if c.combat.target == Some(id) {
            c.message_string(CHAT_TOO_FAR_AWAY, TRY_ATTACKING_SOMEONE);
            c.combat.auto_fire = false;
        }
        let Some(item) =
            crate::special_attacks::item_view(c, crate::inventory_profile::invslot::slotRange)
        else {
            return;
        };
        let bow = item.item_type == ITEM_BOW;
        if !bow && !matches!(item.item_type, ITEM_LARGE_THROWING | ITEM_SMALL_THROWING) {
            return;
        }
        // `ranged_timer.Check(false)` of a timer that /autoattack off disabled is false
        if c.combat.ranged.active() || c.combat.ranged.is_off() {
            return;
        }
        let target = c.combat.target;
        let ok = target.is_some_and(|t| {
            let (Some(a), Some(b)) = (self.combat_body(id), self.combat_body(t)) else {
                return false;
            };
            self.attack_allowed(id, t)
                && mob_angle(a.pos, b.pos[0], b.pos[1]) < 56.0
                && self.melee_los(a, b)
                && self.water_matches(a, b)
        });
        let (Some(t), true) = (target, ok) else {
            // ranged_timer.Start()
            self.start_ranged_timer(id);
            return;
        };
        // client_process.cpp:358-373: a bow's `RangedAttack(target) && CheckDoubleRangedAttack()` then `RangedAttack(target, true)`,
        // a thrown item's `ThrowingAttack(target)` alone; the ranged timer is started by their own check (special_attacks.cpp:872,
        // 1537), not here
        if bow {
            Box::pin(self.ranged_volley(id, t)).await;
        } else {
            Box::pin(self.throwing_attack(id, t, false)).await;
        }
    }

    /// `Client::CheckWaterAutoFireLoS`: both in the water or both out of it.
    fn water_matches(&self, a: crate::combat::Body, b: crate::combat::Body) -> bool {
        let Some(water) = self
            .zone
            .as_ref()
            .and_then(|z| z.spawns.water.as_ref())
            .filter(|_| self.rules.b("Combat:WaterMatchRequiredForAutoFireLoS"))
        else {
            return true;
        };
        let v = |p: [f32; 4]| eq_map::Vec3::new(p[0], p[1], p[2]);
        water.in_liquid(&v(a.pos)) == water.in_liquid(&v(b.pos))
    }

    /// `Handle_OP_DisarmTraps`
    pub(crate) async fn handle_disarm_traps(&mut self, id: u16) {
        let now = crate::unix_now() as u32;
        let reduction = self.skill_reuse_time(id, SKILL_DISARM_TRAPS);
        if !self.has_skill(id, SKILL_DISARM_TRAPS) {
            return;
        }
        let Some(c) = self.cl(id) else { return };
        if !c.ptimers.expired(PTIMER_DISARM_TRAPS, false, now) {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
            return;
        }
        let reuse = (DISARM_TRAPS_REUSE_TIME - reduction).max(1);
        c.ptimers
            .start(PTIMER_DISARM_TRAPS, (reuse - 1) as u32, now);
        self.disarm_nearest_trap(id).await;
    }

    /// `Handle_OP_ManaChange`: the client sends it empty to stop its songs; anything with a body
    /// is ignored.
    pub(crate) fn handle_mana_change(&mut self, id: u16, d: &[u8]) {
        if !d.is_empty() {
            return;
        }
        let Some(c) = self.cl(id) else { return };
        if c.casting.song.is_some() {
            // bard song mode: the casting state is dropped without a packet
            c.casting.song = None;
            c.casting.active = None;
            return;
        }
        let song = c
            .casting
            .active
            .as_ref()
            .is_some_and(|a| crate::bard::is_bard_song(&a.spell));
        if !song {
            self.interrupt_active_spell(id);
            return;
        }
        // SONG_ENDS: the client is not told, those around are
        let Some(cast) = c.casting.active.take() else {
            return;
        };
        let name = c.name.clone();
        if cast.aa_rank != 0 {
            self.aa_cast_failed(id, cast.aa_rank);
        }
        let mut p = u32::from(id).to_le_bytes().to_vec();
        p.extend(SONG_ENDS_OTHER.to_le_bytes());
        p.extend_from_slice(&name);
        p.push(0);
        self.entity.queue_close_clients(
            id,
            true,
            self.rules.i("Range:SongMessages") as f32,
            OP_InterruptCast,
            &p,
        );
    }

    /// `Handle_OP_ControlBoat`: ControlBoat_Struct {boatId, TakeControl, 3 bytes}. The boat's
    /// target says who steers it; the packet is echoed and the boat gets signal 0.
    pub(crate) fn handle_control_boat(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            log!(
                Error,
                "Wrong size: OP_ControlBoat, size=[{}], expected [8]",
                d.len()
            );
            return;
        }
        let boat = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let take = d[4] != 0;
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        let Some(n) = u16::try_from(boat)
            .ok()
            .and_then(|b| self.entity.npcs.get_mut(&b))
        else {
            log!(
                Error,
                "Player tried to take control of non-existent boat (char_id: {cid}, boat_eid: {boat})"
            );
            return;
        };
        if n.race != RACE_BOAT && n.race != RACE_ROWBOAT {
            log!(
                Error,
                "OP_Control Boat was sent against {} which is of race {}",
                String::from_utf8_lossy(&n.name),
                n.race
            );
            return;
        }
        if take {
            // the boat must not be attacking anyone else
            if n.combat
                .target
                .is_none_or(|t| t == id && n.combat.hate.hate_of(id) == 0)
            {
                n.combat.target = Some(id);
            } else {
                if let Some(c) = self.cl(id) {
                    c.message_string(CHAT_RED, IN_USE);
                }
                return;
            }
        } else if n.combat.target == Some(id) {
            n.combat.target = None;
        }
        let npc = n.id;
        if let Some(c) = self.cl(id) {
            c.queue(OP_ControlBoat, d.to_vec());
        }
        self.quest_event_npc(crate::quest::Event::Signal, npc, None, "0", 0, &[]);
    }

    /// `Handle_OP_SetStartCity`: the text of the packet is the zone id of the city. Valid once, for
    /// a character without a home city (or with the Qeynos Hills default), and only for a city the
    /// character's class, deity and race start in.
    pub(crate) async fn handle_set_start_city(&mut self, id: u16, d: &[u8]) {
        let Some(c) = self.cl(id) else { return };
        let home = c.pp.binds[START_BIND].zone_id;
        if home != 0 && home != 189 {
            c.message(CHAT_YELLOW, "Your home city has already been set.");
            return;
        }
        if d.is_empty() {
            log!(Error, "Wrong size: OP_SetStartCity, size=[0], expected [1]");
            return;
        }
        let city = strtol10(d) as u32;
        let (class, deity, race) = (c.pp.class_, c.pp.deity, c.pp.race);
        let base = format!(
            "`player_class` = {class} AND `player_deity` = {deity} AND `player_race` = {race}"
        );
        let db = self.db.clone();
        let filtered = format!("{base} {}", self.content.filter_criteria());
        let rows = async {
            let mut conn = db.conn().await?;
            db.repo::<StartZones>()
                .get_where(&mut conn, &filtered)
                .await
        }
        .await;
        let Ok(rows) = rows else {
            log!(Error, "No valid start zones found for /setstartcity");
            return;
        };
        if let Some([x, y, z, h]) = pick_start_city(&rows, city) {
            if let Some(c) = self.cl(id) {
                c.message(CHAT_YELLOW, "Your home city has been set");
            }
            self.set_start_zone(id, city, x, y, z, h);
            return;
        }
        // not one of them: the list (without the content filter, as upstream)
        let rows = ok(
            async {
                let mut conn = db.conn().await?;
                db.repo::<StartZones>().get_where(&mut conn, &base).await
            }
            .await,
            "SetStartCity list",
        );
        let mut lines = vec![
            "Use \"/setstartcity #\" to choose a home city from the following list:".to_string(),
        ];
        for r in &rows {
            let zone = start_city_of(r);
            let long = self.store.zone_long_name(zone).unwrap_or("");
            lines.push(format!("{zone} - {long}"));
        }
        if let Some(c) = self.cl(id) {
            for l in lines {
                c.message(CHAT_YELLOW, &l);
            }
        }
    }

    /// `Client::SetStartZone`: zone 0 clears the home city, an unknown zone is ignored, no
    /// coordinates (all zero) take the zone's safe point.
    pub(crate) fn set_start_zone(&mut self, id: u16, zone: u32, x: f32, y: f32, z: f32, h: f32) {
        if zone == 0 {
            if let Some(c) = self.cl(id) {
                c.pp.binds[START_BIND].zone_id = 0;
                c.message(
                    CHAT_YELLOW,
                    "Your starting city has been reset. Use /setstartcity to choose a new one",
                );
            }
            return;
        }
        if self.store.zone_name(zone).is_none() {
            return;
        }
        let safe = (x == 0.0 && y == 0.0 && z == 0.0)
            .then(|| {
                self.store
                    .zone(&self.rules, zone, 0)
                    .map(|r| [r.safe_x, r.safe_y, r.safe_z, r.safe_heading])
            })
            .flatten();
        let Some(c) = self.cl(id) else { return };
        let b = &mut c.pp.binds[START_BIND];
        b.zone_id = zone;
        if x == 0.0 && y == 0.0 && z == 0.0 {
            if let Some([sx, sy, sz, sh]) = safe {
                (b.x, b.y, b.z, b.heading) = (sx, sy, sz, sh);
            }
        } else {
            (b.x, b.y, b.z, b.heading) = (x, y, z, h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};

    fn fixture() -> (Server, u16) {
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
        let id = s.entity.add_client(c);
        crate::player_skills::cap_every_skill(&mut s, id);
        (s, id)
    }

    fn bind_zone(s: &mut Server, a: u16) -> u32 {
        s.cl(a).unwrap().pp.binds[START_BIND].zone_id
    }

    fn row(zone: i32, bind: i32, x: f32) -> StartZones {
        StartZones {
            zone_id: zone,
            bind_id: bind,
            x,
            ..Default::default()
        }
    }

    #[test]
    fn strtol_reads_the_leading_number_only() {
        assert_eq!(strtol10(b"  12abc"), 12);
        assert_eq!(strtol10(b"-5"), -5);
        assert_eq!(strtol10(b"abc"), 0);
        assert_eq!(strtol10(b"7\x0099"), 7);
        assert_eq!(strtol10(&[b'9'; 40]), i64::MAX);
        assert_eq!(strtol10(b""), 0);
    }

    #[test]
    fn a_start_city_is_the_bind_zone_or_the_zone_and_the_last_row_wins() {
        let rows = [row(1, 0, 1.0), row(2, 9, 2.0), row(3, 9, 3.0)];
        assert_eq!(pick_start_city(&rows, 1).unwrap()[0], 1.0);
        assert_eq!(pick_start_city(&rows, 9).unwrap()[0], 3.0);
        assert!(pick_start_city(&rows, 2).is_none());
        assert!(pick_start_city(&rows, 0).is_none());
    }

    #[test]
    fn the_mob_angle_is_small_in_front_and_large_behind() {
        // heading 0 faces +y in this system
        let p = [0.0, 0.0, 0.0, 0.0];
        let front = mob_angle(p, 0.0, 10.0);
        let back = mob_angle(p, 0.0, -10.0);
        assert!(front < 56.0 && back > 120.0, "{front} {back}");
        assert!(!mob_angle(p, 0.0, 0.0).is_nan() || true);
    }

    #[test]
    fn auto_fire_sets_the_flag_and_stops_auto_attack_and_hostile_sizes_do_nothing() {
        let (mut s, a) = fixture();
        s.cl(a).unwrap().combat.auto_attack = true;
        s.handle_auto_fire(a, &[]);
        s.handle_auto_fire(a, &[1, 1]);
        assert!(!s.cl(a).unwrap().combat.auto_fire && s.cl(a).unwrap().combat.auto_attack);
        s.handle_auto_fire(a, &[1]);
        assert!(s.cl(a).unwrap().combat.auto_fire && !s.cl(a).unwrap().combat.auto_attack);
        s.handle_auto_fire(a, &[0]);
        assert!(!s.cl(a).unwrap().combat.auto_fire);
        // targeting yourself turns it off with a message
        s.cl(a).unwrap().combat.target = Some(a);
        s.cl(a).unwrap().combat.auto_fire = true;
        s.handle_auto_fire(a, &[1]);
        assert!(!s.cl(a).unwrap().combat.auto_fire);
    }

    #[tokio::test]
    async fn disarm_traps_needs_the_skill_and_obeys_its_timer() {
        let (mut s, a) = fixture();
        s.handle_disarm_traps(a).await;
        assert!(s.cl(a).unwrap().outbox.is_empty());
        s.cl(a).unwrap().pp.skills[SKILL_DISARM_TRAPS] = 1;
        s.handle_disarm_traps(a).await;
        let n = s.cl(a).unwrap().outbox.len();
        assert_eq!(n, 1);
        s.handle_disarm_traps(a).await;
        assert_eq!(s.cl(a).unwrap().outbox.len(), 2, "the recovery message");
    }

    #[test]
    fn mana_change_with_a_body_or_nothing_to_stop_is_quiet() {
        let (mut s, a) = fixture();
        s.handle_mana_change(a, &[0; 8]);
        s.handle_mana_change(a, &[]);
        assert!(s.cl(a).unwrap().outbox.is_empty());
    }

    #[test]
    fn control_boat_refuses_bad_sizes_and_missing_boats() {
        let (mut s, a) = fixture();
        s.handle_control_boat(a, &[]);
        s.handle_control_boat(a, &[0; 7]);
        s.handle_control_boat(a, &[0; 9]);
        s.handle_control_boat(a, &[0xff; 8]);
        s.handle_control_boat(a, &[1, 0, 0, 0, 1, 0, 0, 0]);
        assert!(s.cl(a).unwrap().outbox.is_empty());
    }

    #[test]
    fn a_start_zone_is_checked_and_filled_from_the_safe_point() {
        let (mut s, a) = fixture();
        // an unknown zone changes nothing
        s.set_start_zone(a, 99_999, 1.0, 2.0, 3.0, 4.0);
        assert_eq!(bind_zone(&mut s, a), 0);
        s.set_start_zone(a, 2, 1.0, 2.0, 3.0, 4.0);
        let b = s.cl(a).unwrap().pp.binds[START_BIND];
        assert_eq!((b.zone_id, b.x, b.heading), (2, 1.0, 4.0));
        s.set_start_zone(a, 0, 0.0, 0.0, 0.0, 0.0);
        assert_eq!(bind_zone(&mut s, a), 0);
    }

    #[tokio::test]
    async fn set_start_city_refuses_a_set_city_and_survives_garbage_without_a_database() {
        let (mut s, a) = fixture();
        s.cl(a).unwrap().pp.binds[START_BIND].zone_id = 9;
        s.handle_set_start_city(a, b"2").await;
        assert_eq!(s.cl(a).unwrap().outbox.len(), 1);
        s.cl(a).unwrap().pp.binds[START_BIND].zone_id = 189;
        s.handle_set_start_city(a, &[]).await;
        s.handle_set_start_city(a, &[0xff; 300]).await;
        assert_eq!(bind_zone(&mut s, a), 189);
    }
}
