//! Player skill packets (zone/client_packet.cpp: Handle_OP_Assist, AssistGroup, SenseHeading,
//! SenseTraps, SafeFallSuccess, SafePoint, UnderWorld, RandomReq, Track, TrackTarget,
//! TrackUnknown, Begging; client_process.cpp: DoTracking; entity.cpp: MakeTrackPacket).
//!
//! The quest event
//! `EVENT_USE_SKILL` (`check_increase_skill`), the `Assist` exempt flag of the cheat manager and the `GetSkillReuseTime`
//! bonuses (`skill_reuse_time`) are ported. Not ported: `Mob::Attack` of a begging
//! target (it is put on the beggar's hate list: it attacks on its next turn).

use eq_formulas::combat::DamageHitInfo;
use eq_map::position::calculate_heading_angle_between_positions;
use eq_rof2::ops::*;
use eq_rof2::structs::emu::Track_Struct;

use crate::Server;
use crate::chat::clean_mob_name;
use crate::client::Client;
use crate::combat_data::CombatData;
use crate::item_data::ItemDataExt;
use crate::rules::Rules;
use crate::timer::Timer;

/// client.h TARGETING_RANGE
const TARGETING_RANGE: f32 = 200.0;
/// Chat::Red, Chat::Skills
const CHAT_RED: u32 = 13;
const CHAT_SKILLS: u32 = 270;
/// EQ::skills
const SKILL_SAFE_FALL: usize = 39;
const SKILL_SENSE_HEADING: usize = 40;
const SKILL_TRACKING: usize = 53;
const SKILL_SENSE_TRAPS: usize = 62;
const SKILL_BEGGING: usize = 67;
/// ptimer.h
const PTIMER_SENSE_TRAPS: u32 = 12;
const PTIMER_BEGGING_PICKPOCKET: u32 = 27;
/// features.h SenseTrapsReuseTime
const SENSE_TRAPS_REUSE_TIME: i32 = 9;
/// Class::LDoNTreasure
const CLASS_LDON_TREASURE: u8 = 62;

const TRACK_LOST_TARGET: u32 = 12681;
const TRACK_STRAIGHT_AHEAD: u32 = 12676;
const TRACK_AHEAD_AND_TO: u32 = 12677;
const TRACK_TO_THE: u32 = 12678;
const TRACK_BEHIND_AND_TO: u32 = 12679;
const TRACK_BEHIND_YOU: u32 = 12680;

fn dist(a: [f32; 4], b: [f32; 4]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn dist_no_z(a: [f32; 4], b: [f32; 4]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// What a class adds to the tracking range per skill point (`Client::GetClassTrackingDistanceMultiplier`)
fn tracking_multiplier(s: &Server, class_: u8) -> i32 {
    let name = match class_ {
        1 => "Warrior",
        2 => "Cleric",
        3 => "Paladin",
        4 => "Ranger",
        5 => "ShadowKnight",
        6 => "Druid",
        7 => "Monk",
        8 => "Bard",
        9 => "Rogue",
        10 => "Shaman",
        11 => "Necromancer",
        12 => "Wizard",
        13 => "Magician",
        14 => "Enchanter",
        15 => "Beastlord",
        16 => "Berserker",
        _ => return 0,
    };
    s.rules
        .i(&format!("Character:{name}TrackingDistanceMultiplier"))
}

/// The client's tracking state (Client::TrackingID, TrackingTimer)
pub struct TrackingState {
    pub id: u16,
    pub timer: Timer,
    /// Client::rewind_timer (30 s between /rewind)
    pub rewind_timer: Timer,
    /// Client::PendingTranslocate, PendingTranslocateData and TranslocateTime
    pub translocate: Option<PendingTranslocate>,
    pub translocate_time: i64,
    /// Client::PendingSacrifice and sacrifice_caster_id
    pub sacrifice_caster: Option<u16>,
}

impl Default for TrackingState {
    fn default() -> Self {
        TrackingState {
            id: 0,
            timer: Timer::new(2000),
            rewind_timer: Timer::disabled(),
            translocate: None,
            translocate_time: 0,
            sacrifice_caster: None,
        }
    }
}

impl Client {
    /// `Client::HasSkill` (client.cpp:3171-3187): trained, and the class can have it (`CanHaveSkill`: a cap at
    /// `Character:MaxLevel`). A skill set by `#setskill` or a script on a class with no cap is not had.
    pub(crate) fn has_skill(&self, data: &CombatData, rules: &Rules, s: usize) -> bool {
        let max_level = rules.i("Character:MaxLevel").clamp(0, 255) as u8;
        self.pp.skills[s] > 0 && data.client_cap(self.class_, self.class_mask, max_level, s) > 0
    }
}

/// Tests that train a skill: every skill capped for the client's class, as `Client::HasSkill` wants one
#[cfg(test)]
pub(crate) fn cap_every_skill(s: &mut Server, id: u16) {
    let max_level = s.rules.i("Character:MaxLevel").clamp(0, 255) as u8;
    let class = s.entity.clients[&id].class_;
    let caps = &mut std::sync::Arc::make_mut(&mut s.combat_data).caps;
    for skill in 0..=77 {
        caps.insert((class, max_level, skill), 250);
    }
}

impl Server {
    pub(crate) fn has_skill(&self, id: u16, s: usize) -> bool {
        self.entity
            .clients
            .get(&id)
            .is_some_and(|c| c.has_skill(&self.combat_data, &self.rules, s))
    }

    /// Client::Handle_OP_Assist: the client is told what the assistee targets
    pub(crate) fn handle_assist(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            return;
        }
        let eid = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let mut out = eid;
        if self.rules.b("Combat:AssistNoTargetSelf") {
            out = u32::from(id);
        }
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        let (gm, my_pos) = (me.get_gm(), me.position);
        let mut exempt = false;
        if let Some(assistee) = self.entity.mob_ref(eid as u16) {
            let apos = assistee.position;
            out = match assistee.combat.target {
                Some(t)
                    if self.entity.mob_ref(t).is_some()
                        && (gm || dist(my_pos, apos) <= TARGETING_RANGE) =>
                {
                    exempt = true;
                    u32::from(t)
                }
                _ => 0,
            };
        }
        if exempt {
            self.cheat_set_exempt(id, crate::cheat_manager::Exempt::Assist, true);
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_Assist, out.to_le_bytes().to_vec());
        }
    }

    /// Client::Handle_OP_AssistGroup: a group member's /assist names its target to the client
    pub(crate) fn handle_assist_group(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            return;
        }
        let eid = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        let (gm, my_pos) = (me.get_gm(), me.position);
        let Some(m) = self.entity.mob_ref(eid as u16) else {
            return;
        };
        if gm || dist(my_pos, m.position) <= TARGETING_RANGE {
            let new_target = u32::from(m.id);
            self.cheat_set_exempt(id, crate::cheat_manager::Exempt::Assist, true);
            if let Some(c) = self.cl(id) {
                c.queue(OP_Assist, new_target.to_le_bytes().to_vec());
            }
        }
    }

    /// Client::Handle_OP_SenseHeading
    pub(crate) fn handle_sense_heading(&mut self, id: u16) {
        if !self.has_skill(id, SKILL_SENSE_HEADING) {
            return;
        }
        if self.rules.b("Skills:TrainSenseHeading") {
            self.check_increase_skill(id, SKILL_SENSE_HEADING, None, 0);
        }
        // EVENT_USE_SKILL: not raised
    }

    /// Client::Handle_OP_SafeFallSuccess (sent on a success or a failure of safe fall)
    pub(crate) fn handle_safe_fall_success(&mut self, id: u16) {
        if self.has_skill(id, SKILL_SAFE_FALL) {
            self.check_increase_skill(id, SKILL_SAFE_FALL, None, 0);
        }
    }

    /// Client::Handle_OP_SenseTraps
    pub(crate) fn handle_sense_traps(&mut self, id: u16) {
        if !self.has_skill(id, SKILL_SENSE_TRAPS) {
            return;
        }
        let now = crate::unix_now() as u32;
        let reduction = self.skill_reuse_time(id, SKILL_SENSE_TRAPS);
        let Some(c) = self.cl(id) else { return };
        if !c.ptimers.expired(PTIMER_SENSE_TRAPS, false, now) {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
            return;
        }
        let reuse = (SENSE_TRAPS_REUSE_TIME - reduction).max(1);
        c.ptimers.start(PTIMER_SENSE_TRAPS, (reuse - 1) as u32, now);
        self.check_increase_skill(id, SKILL_SENSE_TRAPS, None, 0);
        if self.sense_traps_found(id) {
            return;
        }
        if let Some(c) = self.cl(id) {
            c.message(CHAT_SKILLS, "You did not find any traps nearby.");
        }
    }

    /// Client::Handle_OP_RandomReq: /random, heard by everyone close
    pub(crate) fn handle_random_req(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            return;
        }
        let a = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let b = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        let (mut low, mut high) = if a > b { (b, a) } else { (a, b) };
        if low == 0 && high == 0 {
            (low, high) = (0, 100);
        }
        let result = self.roll_int(low as i32, high as i32) as u32;
        let Some(name) = self.entity.clients.get(&id).map(|c| c.name.clone()) else {
            return;
        };
        let mut p = Vec::with_capacity(76);
        for v in [low, high, result] {
            p.extend(v.to_le_bytes());
        }
        let mut n = [0u8; 64];
        let k = name.len().min(63);
        n[..k].copy_from_slice(&name[..k]);
        p.extend(n);
        self.entity
            .queue_close_clients(id, false, 400.0, OP_RandomReply, &p);
    }

    /// Client::CanThisClassTrack: one of the client's classes tracks (stock: its one class, see
    /// `Client::has_class`), or the fork gives every class some tracking
    /// (`ZoneHooks::tracking_base_skill`).
    pub fn can_track(&self, id: u16) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        self.hooks.tracking_base_skill(self, id) > 0
            || (1..=16u8).any(|class| c.has_class(class) && tracking_multiplier(self, class) > 0)
    }

    /// The tracking range: `Tracking skill x GetClassTrackingDistanceMultiplier` as
    /// EntityList::MakeTrackPacket, taken over every class the client has (a fork's class mask;
    /// stock has the one class), with the fork's extra skill added (`tracking_base_skill`; a
    /// class that does not track gets that skill alone).
    pub fn tracking_distance(&self, id: u16) -> f32 {
        let Some(c) = self.entity.clients.get(&id) else {
            return 0.0;
        };
        let base = self.hooks.tracking_base_skill(self, id);
        let skill = c.skill_value(SKILL_TRACKING, &self.rules) as i32;
        let mut distance = 0.0f32;
        for class in (1..=16u8).filter(|class| c.has_class(*class)) {
            let mult = tracking_multiplier(self, class);
            if mult > 0 {
                distance = distance.max(((base + skill) * mult) as f32);
            } else if base > 0 {
                distance = distance.max(base as f32);
            }
        }
        distance
    }

    /// Client::Handle_OP_Track: the tracking list (the skill starts at 1 for a class that can track)
    pub(crate) async fn handle_track(&mut self, id: u16) {
        if !self.can_track(id) {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if c.pp.skills[SKILL_TRACKING] == 0 {
            Box::pin(self.set_skill(id, SKILL_TRACKING, 1)).await;
        } else {
            self.check_increase_skill(id, SKILL_TRACKING, None, 15);
        }
        if !self.make_track_packet(id) {
            crate::log!(
                Error,
                "Unable to generate OP_Track packet requested by client"
            );
        }
    }

    /// EntityList::MakeTrackPacket
    fn make_track_packet(&mut self, id: u16) -> bool {
        let mut distance = self.tracking_distance(id);
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        if distance <= 0.0 {
            return false;
        }
        if distance < 300.0 {
            distance = 300.0;
        }
        let my_pos = c.position;
        let mut list: Vec<(u16, f32)> = vec![];
        for n in self.entity.npcs.values() {
            if !n.npc_type.trackable || self.is_invisible_to(n.id, id) {
                continue;
            }
            let d = dist_no_z(n.position, my_pos);
            if d > distance {
                continue;
            }
            list.push((n.id, d));
        }
        for o in self.entity.clients.values() {
            // a mob the tracker cannot see (invisible, hidden) is not on the list, nor a GM under
            // #hideme (`IsTrackable`)
            if o.id == id || o.gm_hide_me || self.is_invisible_to(o.id, id) {
                continue;
            }
            let d = dist_no_z(o.position, my_pos);
            if d <= distance {
                list.push((o.id, d));
            }
        }
        // newest first (the spawn time stamp: a later entity id is a later spawn of this zone)
        list.sort_by_key(|e| std::cmp::Reverse(e.0));
        let mut out = Vec::with_capacity(list.len() * 76);
        for (eid, d) in list {
            let Some(m) = self.entity.mob_ref(eid) else {
                continue;
            };
            let is_client = self.entity.clients.contains_key(&eid);
            let mut t: Track_Struct = eq_rof2::pod::zeroed();
            t.entityid = u32::from(eid);
            t.distance = d;
            t.level = m.level;
            t.is_npc = u8::from(!is_client);
            let mut name = [0i8; 64];
            crate::pod::strn0cpy(&mut name, &m.name);
            t.name = name;
            // (`IsPet()`, entity.cpp:3744, is `HasOwner() && !IsMerc()` and a bot's is false (bot.h:325): a swarm pet is none, and so is a
            // pet whose owner is gone)
            // shortcut: `is_merc` (entity.cpp:3745) stays 0 for a merc
            t.is_pet =
                u8::from(self.entity.npcs.get(&eid).is_some_and(|n| {
                    self.mob_has_owner(eid) && n.merc.is_none() && n.bot.is_none()
                }));
            out.extend(eq_rof2::pod::to_vec(&t));
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_Track, out);
        }
        true
    }

    /// Client::Handle_OP_TrackTarget
    pub(crate) fn handle_track_target(&mut self, id: u16, d: &[u8]) {
        if !self.can_track(id) || d.len() != 4 {
            return;
        }
        let eid = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let known = eid <= u32::from(u16::MAX) && self.entity.mob_ref(eid as u16).is_some();
        if let Some(c) = self.cl(id) {
            c.tracking.id = if known { eid as u16 } else { 0 };
        }
    }

    /// Client::DoTracking: every two seconds the way to the tracked mob
    pub(crate) fn do_tracking(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (tid, pos) = (c.tracking.id, c.position);
        if tid == 0 {
            return;
        }
        let Some(m) = self.entity.mob_ref(tid) else {
            self.track_message(id, TRACK_LOST_TARGET, &[]);
            if let Some(c) = self.cl(id) {
                c.tracking.id = 0;
            }
            return;
        };
        let (mpos, mname) = (m.position, clean_mob_name(&m.name));
        if dist_no_z(mpos, pos) < 10.0 {
            if let Some(c) = self.cl(id) {
                c.message(
                    CHAT_SKILLS,
                    &format!("You have found {}.", String::from_utf8_lossy(&mname)),
                );
                c.tracking.id = 0;
            }
            return;
        }
        let mut rel =
            pos[3] - calculate_heading_angle_between_positions(pos[0], pos[1], mpos[0], mpos[1]);
        if rel < 0.0 {
            rel += 512.0;
        }
        let left: &[u8] = b"left";
        let right: &[u8] = b"right";
        let (sid, args): (u32, Vec<&[u8]>) = if rel > 480.0 {
            (TRACK_STRAIGHT_AHEAD, vec![&mname])
        } else if rel > 416.0 {
            (TRACK_AHEAD_AND_TO, vec![&mname, left])
        } else if rel > 352.0 {
            (TRACK_TO_THE, vec![&mname, left])
        } else if rel > 288.0 {
            (TRACK_BEHIND_AND_TO, vec![&mname, left])
        } else if rel > 224.0 {
            (TRACK_BEHIND_YOU, vec![&mname])
        } else if rel > 160.0 {
            (TRACK_BEHIND_AND_TO, vec![&mname, right])
        } else if rel > 96.0 {
            (TRACK_TO_THE, vec![&mname, right])
        } else if rel > 32.0 {
            (TRACK_AHEAD_AND_TO, vec![&mname, right])
        } else {
            (TRACK_STRAIGHT_AHEAD, vec![&mname])
        };
        let args: Vec<&[u8]> = args;
        self.track_message(id, sid, &args);
    }

    fn track_message(&mut self, id: u16, sid: u32, args: &[&[u8]]) {
        if let Some(c) = self.cl(id) {
            c.message_string_args(CHAT_SKILLS, sid, args);
        }
    }

    /// Client::Handle_OP_Begging
    pub(crate) async fn handle_begging(&mut self, id: u16) {
        let now = crate::unix_now() as u32;
        let respond = |c: &mut crate::client::Client, result: u32, amount: u32| {
            let mut b = vec![0u8; 12];
            b.extend(result.to_le_bytes());
            b.extend(amount.to_le_bytes());
            c.queue(OP_Begging, b);
        };
        let Some(c) = self.cl(id) else { return };
        if !c.ptimers.expired(PTIMER_BEGGING_PICKPOCKET, false, now) {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
            respond(c, 0, 0);
            return;
        }
        let target = c.combat.target;
        let my_level = c.level;
        let skill = self.entity.clients[&id].skill_value(SKILL_BEGGING, &self.rules) as i32;
        let Some(t) = target else { return };
        if !self.has_skill(id, SKILL_BEGGING) {
            return;
        }
        let Some(tm) = self.entity.mob_ref(t) else {
            return;
        };
        if tm.class_ == CLASS_LDON_TREASURE {
            return;
        }
        let tlevel = i32::from(tm.level);
        let c = self.cl(id).unwrap();
        c.ptimers.start(PTIMER_BEGGING_PICKPOCKET, 8, now);
        if t == id {
            respond(c, 0, 0);
            return;
        }
        let random_chance = self.roll_int(0, 100);
        let mut chance_to_attack = if i32::from(my_level) > tlevel {
            self.roll_int(0, 15)
        } else {
            self.roll_int(
                (tlevel - i32::from(my_level)) * 10 - 5,
                (tlevel - i32::from(my_level)) * 10,
            )
        };
        if chance_to_attack < 0 {
            chance_to_attack = -chance_to_attack;
        }
        if random_chance < chance_to_attack {
            // GetTarget()->Attack(this): NPC::Attack swings once at the beggar (attack.cpp:2200-2400); it does not put
            // the beggar on its hate list. (Its SetTarget(other) when it has none is left out: a Rust NPC with a target
            // pursues it, a C++ one only with a hate list.)
            if self.entity.npcs.contains_key(&t) && self.attack_allowed(t, id) {
                Box::pin(self.melee_swing(t, id, crate::procs::SLOT_PRIMARY)).await;
            }
            if let Some(c) = self.cl(id) {
                respond(c, 0, 0);
            }
            return;
        }
        let chance_to_beg = (skill as f32 / 700.0 + 0.15) * 100.0;
        let (mut result, mut amount) = (0u32, 0u32);
        if (random_chance as f32) < chance_to_beg {
            amount = self.roll_int(1, 10) as u32;
            // copper under skill 50, silver after
            if skill < 50 {
                result = 4;
                if let Some(c) = self.cl(id) {
                    c.add_money_to_pp(u64::from(amount), false);
                }
            } else {
                result = 3;
                if let Some(c) = self.cl(id) {
                    c.add_money_to_pp(u64::from(amount) * 10, false);
                }
            }
        }
        if let Some(c) = self.cl(id) {
            respond(c, result, amount);
        }
        // AddMoneyToPP's SaveCurrency
        if amount > 0
            && let Some(c) = self.entity.clients.get(&id)
        {
            let (cid, pp) = (c.character_id, c.pp.clone());
            crate::writer::save_currency(&self.writer, cid, &pp).await;
        }
        self.check_increase_skill(id, SKILL_BEGGING, None, -10);
    }
}

/// features.h THIEF_PICKPOCKET_OVER
const THIEF_PICKPOCKET_OVER: i32 = 5;
const SKILL_PICK_POCKETS: usize = 48;
const SKILL_INTIMIDATION: usize = 71;
/// ptimer.h pTimerInstillDoubt
const PTIMER_INSTILL_DOUBT: u32 = 7;
/// features.h InstillDoubtReuseTime
const INSTILL_DOUBT_REUSE_TIME: i32 = 9;
const NOT_SCARING: u32 = 164;
const REWIND_WAIT: u32 = 4059;
const CHAT_SYSTEM: u32 = 335;
const CHAT_LIGHT_BLUE: u32 = 4;
const CHAT_WHITE: u32 = 0;
/// the spell Instill Doubt casts on its target (a fear)
const INSTILL_DOUBT_SPELL: u16 = 229;
/// PickPocket result types (PickPocketFailed ... PickPocketItem)
const PP_FAILED: u32 = 0;
const PP_ITEM: u32 = 5;

impl Server {
    /// Client::SendPickPocketResponse (without it the client locks up)
    fn send_pick_pocket_response(
        &mut self,
        thief: u16,
        from: u16,
        amount: u32,
        mut ty: u32,
        item: &str,
    ) {
        let Some(c) = self.entity.clients.get_mut(&thief) else {
            return;
        };
        let skill = c.skill_value(SKILL_PICK_POCKETS, &self.rules);
        if (1..=4).contains(&ty) && amount == 0 {
            ty = PP_FAILED;
        }
        let mut b = Vec::with_capacity(92);
        for v in [u32::from(from), u32::from(thief), skill, ty, amount] {
            b.extend(v.to_le_bytes());
        }
        let mut name = [0u8; 64];
        let n = item.len().min(63);
        name[..n].copy_from_slice(&item.as_bytes()[..n]);
        b.extend(name);
        c.queue(OP_PickPocket, b);
    }

    /// Client::Handle_OP_PickPocket
    pub(crate) async fn handle_pick_pocket(&mut self, id: u16, d: &[u8]) {
        // sizeof(PickPocket_Struct); upstream only logs a mismatch too
        if d.len() != 18 {
            crate::log!(Error, "Size mismatch for Pick Pocket packet");
        }
        if !self.has_skill(id, SKILL_PICK_POCKETS) {
            return;
        }
        let now = crate::unix_now() as u32;
        let Some(c) = self.cl(id) else { return };
        if !c.ptimers.expired(PTIMER_BEGGING_PICKPOCKET, false, now) {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
            self.pe_possible_hack(id, "OP_PickPocket was sent again too quickly.");
            return;
        }
        if d.len() < 4 {
            return;
        }
        let to = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let Some(v) = (to <= u32::from(u16::MAX))
            .then(|| self.entity.mob_ref(to as u16))
            .flatten()
        else {
            return;
        };
        let (vpos, is_pet, is_client, vbody) = (
            v.position,
            self.entity
                .npcs
                .get(&(to as u16))
                .is_some_and(|n| n.pet.is_some()),
            self.entity.clients.contains_key(&(to as u16)),
            v.bodytype,
        );
        let victim = to as u16;
        let c = self.cl(id).unwrap();
        c.ptimers.start(PTIMER_BEGGING_PICKPOCKET, 8, now);
        let my_pos = c.position;
        if victim == id {
            c.message(CHAT_WHITE, "You catch yourself red-handed.");
        } else if is_pet {
            c.message(CHAT_WHITE, "You cannot steal from pets!");
        } else if is_client {
            c.message(CHAT_WHITE, "Stealing from clients not yet supported.");
        } else if dist(my_pos, vpos) > 20.0 {
            c.message(CHAT_RED, "Attempt to pickpocket out of range detected.");
            self.pe_possible_hack(id, "OP_PickPocket was sent from outside combat range");
        } else if matches!(vbody, 1 | 2 | 4 | 23) {
            // Humanoid, Monster, Giant, Lycanthrope
            Box::pin(self.npc_pick_pocket(victim, id)).await;
            return;
        }
        self.send_pick_pocket_response(id, victim, 0, PP_FAILED, "");
    }

    /// NPC::PickPocket
    pub(crate) async fn npc_pick_pocket(&mut self, npc: u16, thief: u16) {
        self.check_increase_skill(thief, SKILL_PICK_POCKETS, None, 5);
        let Some(n) = self.entity.npcs.get(&npc) else {
            return;
        };
        let over_level = i32::from(n.level);
        let thief_level = self
            .entity
            .clients
            .get(&thief)
            .map_or(0, |c| i32::from(c.level));
        if over_level > thief_level + THIEF_PICKPOCKET_OVER {
            if let Some(c) = self.cl(thief) {
                c.message(
                    CHAT_RED,
                    "You are too inexperienced to pick pocket this target",
                );
            }
            self.send_pick_pocket_response(thief, npc, 0, PP_FAILED, "");
            return;
        }
        // noticed: 5 in 100
        if self.roll_int(0, 99) < 5 {
            if self.zone.as_ref().is_some_and(|z| z.can_combat)
                && let Some(n) = self.entity.npcs.get_mut(&npc)
            {
                n.combat.hate.add(thief, 50, 0);
            }
            self.mob_message_close(npc, 200.0, 10, 1032, "Stop thief!");
            if let Some(c) = self.cl(thief) {
                c.message(CHAT_RED, "You are noticed trying to steal!");
            }
            self.send_pick_pocket_response(thief, npc, 0, PP_FAILED, "");
            return;
        }
        let steal_skill = self
            .entity
            .clients
            .get(&thief)
            .map_or(0, |c| c.skill_value(SKILL_PICK_POCKETS, &self.rules) as i32);
        let steal_chance = steal_skill * 100 / (5 * over_level + 5);
        let coin = self.entity.npcs[&npc].loot_coin;
        // platinum, gold, silver, copper: the rich coin only for a skilled thief
        let mut money = [
            if steal_skill >= 125 { coin.platinum } else { 0 },
            if steal_skill >= 60 { coin.gold } else { 0 },
            coin.silver,
            coin.copper,
        ];
        let has_coin = money.iter().any(|&m| m != 0);
        let mut steal_item =
            steal_skill >= steal_chance && (self.roll_int(0, 99) < 50 || !has_coin);

        if steal_item {
            // what could be taken: nothing magic, no-drop, a bag, a lore conflict or worn
            let ids: Vec<u32> = self.entity.npcs[&npc]
                .loot_items
                .iter()
                .map(|i| i.item_id)
                .collect();
            Box::pin(self.load_items(ids)).await;
            let mut selection: Vec<(u32, u16)> = vec![];
            for li in &self.entity.npcs[&npc].loot_items {
                if li.item_id == 0 {
                    continue;
                }
                let Some(it) = self.get_item(li.item_id) else {
                    continue;
                };
                let lore = self
                    .entity
                    .clients
                    .get(&thief)
                    .is_some_and(|c| crate::inventory::check_lore_conflict(&c.items.inv, &it));
                if it.Magic != 0
                    || it.NoDrop == 0
                    || it.is_class_bag()
                    || lore
                    || li.equip_slot != -1
                {
                    continue;
                }
                selection.push((li.item_id, if it.Stackable != 0 { 1 } else { li.charges }));
            }
            if selection.is_empty() {
                steal_item = false;
            } else {
                let pick = self.roll_int(0, selection.len() as i32 - 1) as usize;
                let (item_id, charges) = selection[pick];
                let item = self.get_item(item_id).unwrap();
                let slot = self.entity.clients.get(&thief).map_or(
                    crate::inventory_profile::INVALID_INDEX,
                    |c| {
                        c.items
                            .inv
                            .find_free_slot(false, true, item.Size, item.ItemType == 27)
                    },
                );
                if slot == crate::inventory_profile::INVALID_INDEX {
                    steal_item = false;
                } else {
                    let mut inst = crate::item_instance::ItemInstance::create_base(
                        item.clone(),
                        charges as i16,
                        &mut self.items.serials,
                    );
                    let stacked = inst.is_stackable()
                        && self.rules.b("Character:UseStackablePickPocketing")
                        && Box::pin(self.try_stacking_buy(thief, &mut inst)).await;
                    if !stacked {
                        Box::pin(self.put_item_in_inventory(thief, slot, inst, true)).await;
                    }
                    // RemoveItem(item id): the first of that item
                    if let Some(n) = self.entity.npcs.get_mut(&npc)
                        && let Some(p) = n.loot_items.iter().position(|i| i.item_id == item_id)
                    {
                        n.loot_items.remove(p);
                    }
                    self.send_pick_pocket_response(thief, npc, 0, PP_ITEM, &item.name());
                    return;
                }
            }
        }

        if !steal_item && has_coin {
            let mut coin_amount = self.roll_int(1, steal_skill / 25 + 1) as u32;
            let Some(coin_type) = money.iter().position(|&m| m != 0) else {
                self.send_pick_pocket_response(thief, npc, 0, PP_FAILED, "");
                return;
            };
            if coin_amount > money[coin_type] {
                coin_amount = money[coin_type];
            }
            money = [0; 4];
            money[coin_type] = coin_amount;
            if self.roll_int(0, 99) < steal_chance {
                if let Some(n) = self.entity.npcs.get_mut(&npc) {
                    match coin_type {
                        0 => n.loot_coin.platinum -= coin_amount,
                        1 => n.loot_coin.gold -= coin_amount,
                        2 => n.loot_coin.silver -= coin_amount,
                        _ => n.loot_coin.copper -= coin_amount,
                    }
                }
                // AddMoneyToPP(.., false): the coin is saved with the character
                self.add_money_to_pp_update(
                    thief,
                    crate::loot::Coin {
                        platinum: money[0],
                        gold: money[1],
                        silver: money[2],
                        copper: money[3],
                    },
                    false,
                )
                .await;
                // the response types: platinum 1, gold 2, silver 3, copper 4
                self.send_pick_pocket_response(thief, npc, coin_amount, coin_type as u32 + 1, "");
                return;
            }
            self.send_pick_pocket_response(thief, npc, 0, PP_FAILED, "");
            return;
        }
        if let Some(c) = self.cl(thief) {
            c.message(CHAT_WHITE, "This target's pockets are empty");
        }
        self.send_pick_pocket_response(thief, npc, 0, PP_FAILED, "");
    }

    /// Client::Handle_OP_InstillDoubt (Mob::InstillDoubt)
    pub(crate) async fn handle_instill_doubt(&mut self, id: u16) {
        let now = crate::unix_now() as u32;
        let Some(c) = self.cl(id) else { return };
        if !c.ptimers.expired(PTIMER_INSTILL_DOUBT, false, now) {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
            return;
        }
        c.ptimers.start(
            PTIMER_INSTILL_DOUBT,
            (INSTILL_DOUBT_REUSE_TIME - 1) as u32,
            now,
        );
        let Some(who) = c.combat.target else { return };
        // the target is an NPC; (Divine Aura is not checked)
        if !self.entity.npcs.contains_key(&who) {
            return;
        }
        let (Some(a), Some(b)) = (self.combat_body(id), self.combat_body(who)) else {
            return;
        };
        if !crate::combat::in_range(a, b, self.rules.r("Combat:HitBoxMod"), true) {
            return;
        }
        self.check_increase_skill(id, SKILL_INTIMIDATION, Some(who), 10);
        let (skill, level, wis) = {
            let c = &self.entity.clients[&id];
            let n = &self.entity.npcs[&who];
            (
                c.pp.skills[SKILL_INTIMIDATION] as i32,
                i32::from(n.level),
                // NPC::GetWIS: the type's wisdom and its spell bonuses
                n.npc_type.combat.wisdom + n.mob.buffs.stats.wis,
            )
        };
        // GetCHA: the client's charisma with its bonuses
        let cha = self.spell_mob(id).map_or(0, |m| m.cha);
        // user's bonus, less the target's counters
        let value = skill + cha / 4 - (level * 4 + wis / 4);
        if value > 0 && self.roll_int(0, 99) < value {
            // a fear, unresistable (the C++ calls it a temporary hack)
            if let (Some(entry), Some(m)) = (
                self.spells.get(INSTILL_DOUBT_SPELL).cloned(),
                self.spell_mob(id),
            ) {
                Box::pin(self.land_spell_with(id, who, &m, &entry, Some(-2000))).await;
            }
        } else if let Some(c) = self.cl(id) {
            c.message_string(CHAT_LIGHT_BLUE, NOT_SCARING);
        }
    }

    /// Client::Handle_OP_Rewind
    pub(crate) fn handle_rewind(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        if c.tracking.rewind_timer.remaining() > 1 && c.tracking.rewind_timer.enabled() {
            c.message_string(CHAT_SYSTEM, REWIND_WAIT);
            return;
        }
        let r = c.rewind;
        c.tracking.rewind_timer.start_change(30000, true);
        let instance = self.zone.as_ref().map_or(0, |z| z.instance_id);
        self.zone_pc(
            id,
            0,
            instance,
            [r[0], r[1], r[2], 0.0],
            2,
            crate::client::ZoneMode::Rewind,
        );
    }
}

/// ptimer.h pTimerShieldAbility
const PTIMER_SHIELD_ABILITY: u32 = 86;
/// common.h SHIELD_ABILITY_RECAST_TIME
const SHIELD_ABILITY_RECAST_TIME: u32 = 180;
const CHAT_BLUE: u32 = 16;
const SHIELD_TARGET_NPC: u32 = 3278;
const ALREADY_SHIELDED: u32 = 3279;
const ALREADY_SHIELDING: u32 = 3280;
const START_SHIELDING: u32 = 3281;
const END_SHIELDING: u32 = 3282;
const TARGET_TOO_FAR: u32 = 124;
/// the item type of a shield
const ITEM_TYPE_SHIELD: u8 = 8;

/// The /shield state of a mob (Mob::m_shielder_id, m_shield_target_id and the mitigations)
pub struct ShieldState {
    /// who shields this mob
    pub shielder_id: u16,
    /// who this mob shields
    pub shield_target_id: u16,
    /// the percent of a hit the shielded mob does not take
    pub shield_target_mitigation: i32,
    /// the percent of the shielded mob's hit the shielder does not take
    pub shielder_mitigation: i32,
    pub shielder_max_distance: i32,
    pub timer: Timer,
}

impl Default for ShieldState {
    fn default() -> Self {
        ShieldState {
            shielder_id: 0,
            shield_target_id: 0,
            shield_target_mitigation: 0,
            shielder_mitigation: 0,
            shielder_max_distance: 0,
            timer: Timer::disabled(),
        }
    }
}

impl Server {
    /// MessageCloseString(this, false, 100, 0, string_id, args): to everyone within 100
    fn shield_message_close(&mut self, sender: u16, string_id: u32, args: &[&[u8]]) {
        let mut b = 0i32.to_le_bytes().to_vec();
        b.extend(string_id.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        for a in args {
            b.extend_from_slice(a);
            b.push(0);
        }
        b.push(0);
        self.entity
            .queue_close_clients(sender, false, 100.0, OP_FormattedMessage, &b);
    }

    fn shield_mob_name(&self, id: u16) -> Vec<u8> {
        self.entity
            .mob_ref(id)
            .map(|m| clean_mob_name(&m.name))
            .unwrap_or_default()
    }

    /// Client::Handle_OP_Shielding (a warrior's /shield)
    pub(crate) fn handle_shielding(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            crate::log!(
                Error,
                "OP size error: OP_Shielding expected:[4] got:[{}]",
                d.len()
            );
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if c.level < 30 || !c.has_class(1) {
            return;
        }
        if !self.rules.b("Combat:EnableWarriorShielding") {
            if let Some(c) = self.cl(id) {
                c.message(CHAT_WHITE, "/shield is disabled.");
            }
            return;
        }
        let now = crate::unix_now() as u32;
        let c = self.cl(id).unwrap();
        if !c.ptimers.expired(PTIMER_SHIELD_ABILITY, false, now) {
            let remaining = c.ptimers.remaining(PTIMER_SHIELD_ABILITY, now);
            c.message(
                CHAT_WHITE,
                &format!(
                    "You can use the ability /shield in {}.",
                    crate::strings::seconds_to_time(i64::from(remaining))
                ),
            );
            return;
        }
        let target = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        if self.shield_ability(id, target, 15, 12000, 50, 25, true, false)
            && let Some(c) = self.cl(id)
        {
            c.ptimers
                .start(PTIMER_SHIELD_ABILITY, SHIELD_ABILITY_RECAST_TIME, now);
        }
    }

    /// Mob::ShieldAbility (the item bonuses are not computed)
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn shield_ability(
        &mut self,
        id: u16,
        target_id: u32,
        max_distance: i32,
        duration_ms: i32,
        target_mitigation: i32,
        shielder_mitigation: i32,
        use_aa: bool,
        can_shield_npc: bool,
    ) -> bool {
        let is_client = self.entity.clients.contains_key(&id);
        let tid = if target_id <= u32::from(u16::MAX) {
            target_id as u16
        } else {
            0
        };
        let Some(t) = self.entity.mob_ref(tid) else {
            return false;
        };
        let tpos = t.position;
        let target_is_npc = self.entity.npcs.contains_key(&tid);
        if !can_shield_npc && target_is_npc {
            if is_client && let Some(c) = self.cl(id) {
                c.message_string(CHAT_WHITE, SHIELD_TARGET_NPC);
            }
            return false;
        }
        // the client says "You can not shield yourself"
        if tid == id {
            return false;
        }
        // a shielder or target that left the zone is forgotten
        for m in [tid, id] {
            let sh = self
                .entity
                .mob_ref(m)
                .map_or(0, |x| x.combat.shield.shielder_id);
            if sh != 0
                && self.entity.mob_ref(sh).is_none()
                && let Some(x) = self.entity.mob_mut(m)
            {
                x.combat.shield.shielder_id = 0;
            }
        }
        let (my_shielder, my_target, mypos) = {
            let m = self.entity.mob_ref(id).unwrap();
            (
                m.combat.shield.shielder_id,
                m.combat.shield.shield_target_id,
                m.position,
            )
        };
        let (t_shielder, t_target) = {
            let m = self.entity.mob_ref(tid).unwrap();
            (
                m.combat.shield.shielder_id,
                m.combat.shield.shield_target_id,
            )
        };
        if my_shielder != 0 || t_shielder != 0 {
            if is_client && let Some(c) = self.cl(id) {
                c.message_string(CHAT_WHITE, ALREADY_SHIELDED);
            }
            return false;
        }
        if my_target != 0 || t_target != 0 {
            if is_client && let Some(c) = self.cl(id) {
                c.message_string(CHAT_WHITE, ALREADY_SHIELDING);
            }
            return false;
        }
        // SPA 230 ExtendedShielding (AA, spell) adds to the 15 units of the AA
        let max_distance = if use_aa {
            max_distance.wrapping_add(self.bonus_max(id, 230)).max(0)
        } else {
            max_distance.max(0)
        };
        if dist(tpos, mypos) > max_distance as f32 {
            if let Some(c) = self.cl(id) {
                c.message_string(CHAT_BLUE, TARGET_TOO_FAR);
            }
            return false;
        }
        // SPA 255 ShieldDuration extends the (12 s) ability, at least 1 ms
        let duration_ms = if use_aa {
            duration_ms
                .wrapping_add(self.bonus_max(id, 255).wrapping_mul(1000))
                .max(1)
        } else {
            duration_ms.max(1)
        };
        let (me, them) = (self.shield_mob_name(id), self.shield_mob_name(tid));
        self.shield_message_close(id, START_SHIELDING, &[&me, &them]);
        if let Some(m) = self.entity.mob_mut(id) {
            m.combat.shield.shield_target_id = tid;
            m.combat.shield.shielder_mitigation = shielder_mitigation;
            m.combat.shield.shielder_max_distance = max_distance;
            m.combat.shield.timer.start(duration_ms as u32);
        }
        if let Some(m) = self.entity.mob_mut(tid) {
            m.combat.shield.shielder_id = id;
            m.combat.shield.shield_target_mitigation = target_mitigation;
        }
        true
    }

    /// Mob::ShieldAbilityFinish: the time ran out
    pub(crate) fn shield_ability_finish(&mut self, id: u16) {
        let tid = self
            .entity
            .mob_ref(id)
            .map_or(0, |m| m.combat.shield.shield_target_id);
        if self.entity.mob_ref(tid).is_some() {
            let (me, them) = (self.shield_mob_name(id), self.shield_mob_name(tid));
            self.shield_message_close(id, END_SHIELDING, &[&me, &them]);
            if let Some(t) = self.entity.mob_mut(tid) {
                t.combat.shield.shielder_id = 0;
                t.combat.shield.shield_target_mitigation = 0;
            }
        }
        if let Some(m) = self.entity.mob_mut(id) {
            m.combat.shield = ShieldState::default();
        }
    }

    /// Mob::ShieldAbilityClearVariables: a mob that dies or leaves ends the shielding on both sides
    pub(crate) fn shield_clear_variables(&mut self, id: u16) {
        let Some(m) = self.entity.mob_ref(id) else {
            return;
        };
        let (shielder, target) = (
            m.combat.shield.shielder_id,
            m.combat.shield.shield_target_id,
        );
        if shielder != 0
            && let Some(s) = self.entity.mob_mut(shielder)
        {
            s.combat.shield = ShieldState::default();
        }
        if target != 0
            && let Some(t) = self.entity.mob_mut(target)
        {
            t.combat.shield.shielder_id = 0;
            t.combat.shield.shield_target_mitigation = 0;
        }
        if let Some(m) = self.entity.mob_mut(id) {
            m.combat.shield = ShieldState::default();
        }
    }

    /// `Mob::DoShieldDamageOnShielderSpellEffect` (SE 463 Shield_Target): a buff on the target makes its caster take
    /// the rest of every hit; the buff fades when the caster is gone or farther than the spell's range (plus 5).
    fn spell_shield_plan(
        &mut self,
        target: u16,
        hit: &DamageHitInfo,
    ) -> Option<(u16, DamageHitInfo, DamageHitInfo)> {
        let m = self.entity.mob_ref(target)?;
        let [percent, slot] = m.buffs.stats.more.shield_target_spa;
        let tpos = m.position;
        if percent == 0 || slot < 0 {
            return None;
        }
        let slot = slot as usize;
        let buff = m.buffs.slots.get(slot)?.as_ref()?;
        let (shielder, spell_id) = (buff.caster, buff.row.spell_id);
        let Some(sm) = self.entity.mob_ref(shielder) else {
            self.fade_spell_buff(target, slot);
            return None;
        };
        let spos = sm.position;
        let entry = self.spells.get(spell_id)?;
        let range = entry.range.max(entry.aoe_range) + 5.0;
        if dist(tpos, spos) > range {
            self.fade_spell_buff(target, slot);
            return None;
        }
        let mut taken = hit.clone();
        taken.damage_done -= hit.damage_done * i64::from(100 - percent) / 100;
        let mut rest = hit.clone();
        rest.damage_done -= hit.damage_done * i64::from(percent) / 100;
        Some((shielder, taken, rest))
    }

    /// The shield part of a hit on `target` (Mob::DoShieldDamageOnShielder and the target's own
    /// reduction): who takes which share. None = not shielded. (Sync, so the damage path's future
    /// stays small: the caller applies the shielder's share.)
    pub(crate) fn shield_plan(
        &mut self,
        target: u16,
        hit: &DamageHitInfo,
    ) -> Option<(u16, DamageHitInfo, DamageHitInfo)> {
        let m = self.entity.mob_ref(target)?;
        let (shielder, tmit, tpos) = (
            m.combat.shield.shielder_id,
            m.combat.shield.shield_target_mitigation,
            m.position,
        );
        if hit.damage_done <= 0 {
            return None;
        }
        if shielder == 0 {
            return self.spell_shield_plan(target, hit);
        }
        let Some(sm) = self.entity.mob_ref(shielder) else {
            if let Some(t) = self.entity.mob_mut(target) {
                t.combat.shield.shielder_id = 0;
                t.combat.shield.shield_target_mitigation = 0;
            }
            return None;
        };
        let (spos, maxd, mut mitigation) = (
            sm.position,
            sm.combat.shield.shielder_max_distance,
            sm.combat.shield.shielder_mitigation,
        );
        if dist(tpos, spos) > maxd as f32 {
            // too far away: the shielding ends, no message
            if let Some(s) = self.entity.mob_mut(shielder) {
                s.combat.shield = ShieldState::default();
            }
            if let Some(t) = self.entity.mob_mut(target) {
                t.combat.shield.shielder_id = 0;
                t.combat.shield.shield_target_mitigation = 0;
            }
            return None;
        }
        // 25% by default, up to 50 with a shield: 1% per 2 AC of it
        if let Some(c) = self.entity.clients.get(&shielder)
            && let Some(sh) = c
                .items
                .inv
                .get(crate::inventory_profile::invslot::slotSecondary)
            && sh.item.ItemType == ITEM_TYPE_SHIELD
        {
            mitigation += sh.item.AC * 50 / 100;
            mitigation = mitigation.min(50);
        }
        let mut taken = hit.clone();
        taken.damage_done -= hit.damage_done * i64::from(mitigation) / 100;
        let mut rest = hit.clone();
        rest.damage_done -= hit.damage_done * i64::from(tmit) / 100;
        Some((shielder, taken, rest))
    }
}

const SAC_TOO_LOW: u32 = 203;
const SAC_TOO_HIGH: u32 = 204;
const CHAT_RED2: u32 = 13;
/// SPELL_UNKNOWN
const SPELL_UNKNOWN: u32 = 0xFFFF;

/// Client::PendingTranslocateData
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PendingTranslocate {
    pub spell_id: u16,
    pub zone_id: u32,
    pub instance_id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
}

impl Server {
    /// Client::SendOPTranslocateConfirm: the client is asked to accept a translocate
    pub(crate) fn send_translocate_confirm(&mut self, id: u16, caster: u16, spell_id: u16) {
        // the three bind-point translocates need no spell row: only the others read the zone and place from it
        let bind_spell = matches!(spell_id, 1422 | 1334 | 3243);
        let Some((teleport_zone, base)) = self
            .spells
            .get(spell_id)
            .map(|e| (e.teleport_zone.clone(), e.formula.base_value))
            .or_else(|| bind_spell.then(Default::default))
        else {
            return;
        };
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if c.tracking.translocate.is_some() {
            return;
        }
        let Some(caster_name) = self.entity.mob_ref(caster).map(|m| m.name.clone()) else {
            return;
        };
        let bind = c.pp.binds[0];
        let mut p = PendingTranslocate {
            spell_id,
            ..Default::default()
        };
        // the three bind-point translocates; the others name a zone and a place
        if matches!(spell_id, 1422 | 1334 | 3243) {
            p.zone_id = bind.zone_id;
            p.instance_id = bind.instance_id;
            (p.x, p.y, p.z, p.heading) = (bind.x, bind.y, bind.z, bind.heading);
        } else {
            p.zone_id = self.store.zone_id(&teleport_zone);
            p.instance_id = 0;
            (p.y, p.x, p.z, p.heading) = (base[0] as f32, base[1] as f32, base[2] as f32, 0.0);
        }
        // Translocate_Struct {ZoneID, SpellID, unknown008, Caster[64], y, x, z, Complete}
        let mut b = Vec::with_capacity(92);
        b.extend(p.zone_id.to_le_bytes());
        b.extend(u32::from(spell_id).to_le_bytes());
        b.extend(0u32.to_le_bytes());
        let mut name = [0u8; 64];
        let n = caster_name.len().min(63);
        name[..n].copy_from_slice(&caster_name[..n]);
        b.extend(name);
        for v in [p.y, p.x, p.z] {
            b.extend(v.to_le_bytes());
        }
        b.extend(0u32.to_le_bytes());
        let c = self.cl(id).unwrap();
        c.tracking.translocate = Some(p);
        c.tracking.translocate_time = crate::unix_now();
        c.queue(OP_Translocate, b);
    }

    /// Client::Handle_OP_Translocate: the answer to the confirmation
    pub(crate) fn handle_translocate(&mut self, id: u16, d: &[u8]) {
        if d.len() != 92 {
            crate::log!(
                Debug,
                "Size mismatch in OP_Translocate expected 92 got [{}]",
                d.len()
            );
            return;
        }
        let complete = u32::from_le_bytes([d[88], d[89], d[90], d[91]]);
        let limit = self.rules.i("Spells:TranslocateTimeLimit");
        let Some(c) = self.cl(id) else { return };
        let Some(p) = c.tracking.translocate.clone() else {
            return;
        };
        if limit != 0 && crate::unix_now() > c.tracking.translocate_time + i64::from(limit) {
            c.message(
                CHAT_RED2,
                "You did not accept the Translocate within the required time limit.",
            );
            c.tracking.translocate = None;
            return;
        }
        if complete == 1 {
            let (zone, instance) = self
                .zone
                .as_ref()
                .map_or((0, 0), |z| (z.zone_id, z.instance_id));
            let in_zone = zone == p.zone_id && instance == p.instance_id;
            // EVENT_SPELL_EFFECT_TRANSLOCATE_COMPLETE: a non-zero return keeps the client where it is
            let event = crate::quest::Event::SpellEffectTranslocateComplete;
            let spell = p.spell_id;
            if self.quest_spell_has_sub(spell, event)
                && self.quest_event_spell(event, id, spell, "") != 0
            {
                if let Some(c) = self.cl(id) {
                    c.tracking.translocate = None;
                }
                return;
            }
            let is_translocate = self
                .spells
                .get(p.spell_id)
                .is_some_and(|s| s.formula.effect_id.contains(&TRANSLOCATE_EFFECT));
            // an already-there translocate to the bind goes through GoToBind (the client would
            // otherwise move itself with x and y swapped)
            if is_translocate && in_zone {
                if let Some(c) = self.cl(id) {
                    c.tracking.translocate = None;
                }
                self.go_to_bind(id);
                return;
            }
            // ClearAggro(this)
            for n in self.entity.npcs.values_mut() {
                n.combat.hate.remove(id);
            }
            self.move_pc_mode(
                id,
                p.zone_id,
                p.instance_id,
                [p.x, p.y, p.z, p.heading],
                crate::client::ZoneMode::ZoneSolicited,
            );
        }
        if let Some(c) = self.cl(id) {
            c.tracking.translocate = None;
        }
    }

    /// Client::SacrificeConfirm: the victim is asked to accept
    pub(crate) fn sacrifice_confirm(&mut self, id: u16, caster: u16) {
        let min = self.rules.i("Spells:SacrificeMinLevel");
        let max = self.rules.i("Spells:SacrificeMaxLevel");
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if c.tracking.sacrifice_caster.is_some() {
            return;
        }
        let level = i32::from(c.level);
        if level < min {
            if let Some(m) = self.cl(caster) {
                m.message_string(CHAT_RED2, SAC_TOO_LOW);
            }
            return;
        }
        if level > max {
            if let Some(m) = self.cl(caster) {
                m.message_string(CHAT_RED2, SAC_TOO_HIGH);
            }
            return;
        }
        // Sacrifice_Struct {CasterID, TargetID, Confirm}; the answer carries only the victim
        let mut b = u32::from(caster).to_le_bytes().to_vec();
        b.extend(u32::from(id).to_le_bytes());
        b.extend(0u32.to_le_bytes());
        let c = self.cl(id).unwrap();
        c.queue(OP_Sacrifice, b);
        c.tracking.sacrifice_caster = Some(caster);
    }

    /// Client::Handle_OP_Sacrifice
    pub(crate) async fn handle_sacrifice(&mut self, id: u16, d: &[u8]) {
        if d.len() != 12 {
            crate::log!(
                Debug,
                "Size mismatch in OP_Sacrifice expected 12 got [{}]",
                d.len()
            );
            return;
        }
        let confirm = u32::from_le_bytes([d[8], d[9], d[10], d[11]]);
        let Some(c) = self.cl(id) else { return };
        let Some(caster) = c.tracking.sacrifice_caster else {
            crate::log!(Error, "Unexpected OP_Sacrifice reply");
            return;
        };
        if confirm != 0 && self.entity.mob_ref(caster).is_some() {
            Box::pin(self.sacrifice(id, caster)).await;
        }
        if let Some(c) = self.cl(id) {
            c.tracking.sacrifice_caster = None;
        }
    }

    /// Client::Sacrifice: a special case of dying
    async fn sacrifice(&mut self, id: u16, caster: u16) {
        let min = self.rules.i("Spells:SacrificeMinLevel");
        let max = self.rules.i("Spells:SacrificeMaxLevel");
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let level = i32::from(c.level);
        if level < min || level > max {
            if let Some(m) = self.cl(caster) {
                m.message_string(CHAT_RED2, SAC_TOO_LOW);
            }
            return;
        }
        let exploss = (f64::from(level) * (f64::from(level) / 18.0) * 12000.0) as i64;
        if exploss >= i64::from(c.pp.exp) {
            return;
        }
        let left = u64::from(c.pp.exp) - exploss as u64;
        {
            let c = self.entity.clients.get_mut(&id).unwrap();
            let (old_level, old_exp) = (c.level, c.pp.exp);
            crate::death::set_exp(
                c,
                &self.combat_data,
                &self.rules,
                left,
                crate::death::EXP_SOURCE_SACRIFICE,
            );
            self.client_exp_changed(id, old_level, old_exp).await;
        }
        let c = self.entity.clients.get_mut(&id).unwrap();
        c.send_logout_packets();
        // the become corpse packet to the client, then the death
        let [x, y, z, _] = c.position;
        let mut become_packet = u32::from(id).to_le_bytes().to_vec();
        become_packet.extend([y, x, z].into_iter().flat_map(f32::to_le_bytes));
        c.queue(OP_BecomeCorpse, become_packet.clone());
        let bind = c.pp.binds[0];
        let mut death = Vec::with_capacity(32);
        for v in [
            u32::from(id),
            u32::from(caster),
            u32::from(id),
            bind.zone_id,
            SPELL_UNKNOWN,
            0xe7,
            0,
            0,
        ] {
            death.extend(v.to_le_bytes());
        }
        self.entity.queue_clients(None, false, OP_Death, &death);
        // BuffFadeAll
        let slots = self.entity.mob_ref(id).map_or(0, |m| m.buffs.slots.len());
        for i in 0..slots {
            self.fade_spell_buff(id, i);
        }
        // UnmemSpellAll: nothing memorized
        if let Some(c) = self.cl(id) {
            c.pp.mem_spells = [0xFFFF_FFFF; 12];
        }
        self.quest_clear_all_proximities(id);
        // here before a corpse takes this id, which the merc's owner is (the C++ merc knows its owner by character)
        if let Some(merc) = self.get_merc(id) {
            crate::client_packet::heap(|| self.merc_suspend(merc)).await;
        }
        // the corpse takes the old id
        let mut id = id;
        if self.rules.b("Character:LeaveCorpses") {
            let old = id;
            if let Some(new_id) = self.entity.rekey_client(old) {
                id = new_id;
                self.container_rekey(old, new_id);
                // deviation: `Client::Sacrifice` has no `RemoveFromTargets`, so upstream does not touch the targets of
                // whoever had the sacrificed player targeted (no EVENT_TARGET_CHANGE, no raid assist refresh); here the
                // common removal path does both
                self.clear_combat_target(old);
                if let Some(corpse) = self
                    .make_player_corpse(id, old, 0, crate::player_corpse::killed_by::NPC)
                    .await
                {
                    self.add_player_corpse(corpse, Some(old));
                    Box::pin(self.save_player_corpse(old)).await;
                    self.entity
                        .queue_clients(Some(id), true, OP_BecomeCorpse, &become_packet);
                } else {
                    self.entity.release_id(old);
                }
            }
        }
        Box::pin(self.client_save(id, 0)).await;
        // GoToDeath: to the bind point
        self.move_pc_mode(
            id,
            bind.zone_id,
            bind.instance_id,
            [bind.x, bind.y, bind.z, bind.heading],
            crate::client::ZoneMode::ZoneToBindPoint,
        );
        // the caster gets the sacrifice item
        let item = self.rules.i("Spells:SacrificeItemID") as u32;
        if self.entity.clients.contains_key(&caster) {
            Box::pin(self.summon_item(caster, item, -1, [0; 6], false, 33, (0, 0, 0))).await;
        } else if let Some(n) = self.entity.npcs.get_mut(&caster) {
            let mut li = crate::loot::LootItem::new(item);
            li.charges = 1;
            n.loot_items.push(li);
        }
    }
}

/// SpellEffect::Translocate
const TRANSLOCATE_EFFECT: i32 = 104;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::ClientState;
    use crate::itest::{dead_db, server};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn setup() -> (Server, u16) {
        let (mut s, _rx) = server(0, dead_db(), vec![crate::itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeytoqrg", 0, 0,
        ));
        let a = s.client_new("127.0.0.1:1".parse().unwrap());
        s.cl(a).unwrap().client_state = ClientState::Connected;
        cap_every_skill(&mut s, a);
        (s, a)
    }

    fn npc(s: &mut Server, name: &str, level: u8, trackable: bool, at: [f32; 4]) -> u16 {
        let t = NpcType {
            name: name.into(),
            level,
            max_hp: 10,
            current_hp: 10,
            trackable,
            ..Default::default()
        };
        let id = s.add_npc(Npc::new(Arc::new(t), 0, at, None));
        s.entity.npcs.get_mut(&id).unwrap().position = at;
        id
    }

    fn sent(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
        let c = s.cl(id).unwrap();
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut c.outbox)
            .into_iter()
            .partition(|(o, _)| *o == op);
        c.outbox = rest;
        mine.into_iter().map(|(_, d)| d).collect()
    }

    fn has(m: &[Vec<u8>], what: &[u8]) -> bool {
        m.iter().any(|b| b.windows(what.len()).any(|w| w == what))
    }

    /// `EntityList::MakeTrackPacket` reads `GetSkill`: a worn Tracking modifier widens the range. Before,
    /// it changed nothing.
    #[test]
    fn a_tracking_modifier_widens_the_range() {
        let (mut s, a) = setup();
        let c = s.cl(a).unwrap();
        c.class_ = 4; // ranger
        c.level = 50;
        c.pp.skills[SKILL_TRACKING] = 100;
        let before = s.tracking_distance(a);
        crate::bonuses::wear_skill_mod(&mut s, a, SKILL_TRACKING, 50);
        assert_eq!(s.tracking_distance(a), before * 1.5);
    }

    /// `Client::SetHideMe` clears `trackable`: a GM under #hideme is on nobody's tracking list. Before, the
    /// name was listed.
    #[tokio::test]
    async fn a_hidden_gm_is_not_tracked() {
        let (mut s, a) = setup();
        let c = s.cl(a).unwrap();
        c.class_ = 4; // ranger
        c.level = 50;
        c.pp.skills[SKILL_TRACKING] = 100;
        let gm = s.client_new("127.0.0.1:2".parse().unwrap());
        s.cl(gm).unwrap().client_state = ClientState::Connected;
        s.cl(gm).unwrap().name = b"Hidden".to_vec();
        s.handle_track(a).await;
        assert!(has(&sent(&mut s, a, OP_Track), b"Hidden"), "seen");
        s.cl(gm).unwrap().gm_hide_me = true;
        s.handle_track(a).await;
        assert!(!has(&sent(&mut s, a, OP_Track), b"Hidden"));
    }

    /// `NPC::PickPocket`: stolen coin goes through `AddMoneyToPP`, which saves the thief's currency. Before, the
    /// coin was added to the purse and saved only with the next character save.
    #[tokio::test]
    async fn stolen_coin_is_saved_with_the_thief() {
        let (mut s, a) = setup();
        let n = npc(&mut s, "mark", 1, false, [0.0; 4]);
        s.entity.npcs.get_mut(&n).unwrap().loot_coin.copper = 1000;
        {
            let c = s.cl(a).unwrap();
            c.level = 10;
            c.currency_loaded = true;
            c.pp.skills[SKILL_PICK_POCKETS] = 200;
        }
        let cid = s.entity.clients[&a].character_id;
        let before = s.writer.submitted(cid);
        for _ in 0..200 {
            s.npc_pick_pocket(n, a).await;
            if s.entity.clients[&a].pp.copper > 0 {
                break;
            }
        }
        let copper = s.entity.clients[&a].pp.copper;
        assert!(copper > 0, "some copper was taken");
        assert!(s.writer.submitted(cid) > before, "the currency save");
    }

    #[tokio::test]
    async fn assist_names_the_target_of_a_mob_in_range_and_nothing_out_of_range() {
        let (mut s, a) = setup();
        let rat = npc(&mut s, "a_rat", 1, true, [0.0; 4]);
        let orc = npc(&mut s, "an_orc", 1, true, [0.0; 4]);
        s.entity.npcs.get_mut(&rat).unwrap().combat.target = Some(orc);
        s.cl(a).unwrap().position = [10.0, 0.0, 0.0, 0.0];
        s.handle_assist(a, &u32::from(rat).to_le_bytes());
        assert_eq!(
            sent(&mut s, a, OP_Assist),
            vec![u32::from(orc).to_le_bytes().to_vec()]
        );
        // out of the 200 range
        s.cl(a).unwrap().position = [500.0, 0.0, 0.0, 0.0];
        s.handle_assist(a, &u32::from(rat).to_le_bytes());
        assert_eq!(
            sent(&mut s, a, OP_Assist),
            vec![0u32.to_le_bytes().to_vec()]
        );
        // a GM reaches
        s.cl(a).unwrap().pp.gm = 1;
        s.handle_assist(a, &u32::from(rat).to_le_bytes());
        assert_eq!(
            sent(&mut s, a, OP_Assist),
            vec![u32::from(orc).to_le_bytes().to_vec()]
        );
        // an assistee with no target
        s.entity.npcs.get_mut(&rat).unwrap().combat.target = None;
        s.handle_assist(a, &u32::from(rat).to_le_bytes());
        assert_eq!(
            sent(&mut s, a, OP_Assist),
            vec![0u32.to_le_bytes().to_vec()]
        );
        // a wrong size is ignored; an entity that is not there: AssistNoTargetSelf answers the
        // client's own id
        s.handle_assist(a, &[1, 2]);
        s.handle_assist(a, &999u32.to_le_bytes());
        assert_eq!(
            sent(&mut s, a, OP_Assist),
            vec![u32::from(a).to_le_bytes().to_vec()]
        );
        // a group assist only answers a mob in range
        s.cl(a).unwrap().pp.gm = 0;
        s.handle_assist_group(a, &u32::from(rat).to_le_bytes());
        assert!(sent(&mut s, a, OP_Assist).is_empty(), "the rat is 500 away");
        s.cl(a).unwrap().position = [0.0; 4];
        s.handle_assist_group(a, &u32::from(rat).to_le_bytes());
        assert_eq!(
            sent(&mut s, a, OP_Assist),
            vec![u32::from(rat).to_le_bytes().to_vec()]
        );
    }

    #[tokio::test]
    async fn random_is_swapped_defaulted_and_heard_by_the_sender() {
        let (mut s, a) = setup();
        s.cl(a).unwrap().name = b"Tester".to_vec();
        let ask = |s: &mut Server, lo: u32, hi: u32| {
            let mut d = lo.to_le_bytes().to_vec();
            d.extend(hi.to_le_bytes());
            s.handle_random_req(a, &d);
            let r = sent(s, a, OP_RandomReply);
            assert_eq!(r.len(), 1);
            let r = &r[0];
            assert_eq!(r.len(), 76);
            (
                u32::from_le_bytes(r[0..4].try_into().unwrap()),
                u32::from_le_bytes(r[4..8].try_into().unwrap()),
                u32::from_le_bytes(r[8..12].try_into().unwrap()),
                r[12..18].to_vec(),
            )
        };
        for _ in 0..20 {
            let (lo, hi, res, name) = ask(&mut s, 50, 10);
            assert_eq!((lo, hi), (10, 50));
            assert!((10..=50).contains(&res));
            assert_eq!(name, b"Tester");
            let (lo, hi, res, _) = ask(&mut s, 0, 0);
            assert_eq!((lo, hi), (0, 100));
            assert!(res <= 100);
        }
        s.handle_random_req(a, &[1, 2, 3]);
        assert!(sent(&mut s, a, OP_RandomReply).is_empty());
    }

    /// `Client::HasSkill` (client.cpp:3171-3187): `GetSkill > 0 && CanHaveSkill`, the cap read at
    /// `Character:MaxLevel`
    #[tokio::test]
    async fn a_skill_the_class_has_no_cap_for_is_not_had() {
        let (mut s, a) = setup();
        let class = s.cl(a).unwrap().class_;
        let max_level = s.rules.i("Character:MaxLevel").clamp(0, 255) as u8;
        s.cl(a).unwrap().pp.skills[SKILL_SENSE_HEADING] = 10;
        assert!(s.has_skill(a, SKILL_SENSE_HEADING));
        std::sync::Arc::make_mut(&mut s.combat_data).caps.remove(&(
            class,
            max_level,
            SKILL_SENSE_HEADING as u8,
        ));
        assert!(!s.has_skill(a, SKILL_SENSE_HEADING));
    }

    /// The handlers that ask `Client::HasSkill` (client_packet.cpp:3951, 5752, 5865, 6418, 9877, 10377, 15345;
    /// client_mods.cpp:642): a trained value does nothing without a cap for the class, and a cap nothing without a value.
    /// `Handle_OP_Hide` and `Handle_OP_Sneak` ask for the value alone (client_packet.cpp:8885, 14712).
    #[tokio::test]
    async fn the_skill_handlers_want_a_value_and_a_cap() {
        use crate::spell_effects::tests::zone_fixture;
        const WHAT: [(&str, usize); 12] = [
            ("mend", 32),
            ("feign death", 25),
            ("disarm", 16),
            ("disarm traps", 17),
            ("begging", 67),
            ("taunt", 73),
            ("ldon pick lock", 35),
            ("ldon sense traps", 62),
            ("ldon disarm traps", 17),
            ("meditate regen", 31),
            ("hide", 29),
            ("sneak", 42),
        ];
        for (value, cap) in [(100, true), (100, false), (0, true)] {
            for (what, skill) in WHAT {
                let (mut s, c, npc) = zone_fixture();
                if cap {
                    let max = s.rules.i("Character:MaxLevel").clamp(0, 255) as u8;
                    // at the max level (`CanHaveSkill`) and at its own (`GetSkill` of 0 with a cap: hide and sneak)
                    let level = s.entity.clients[&c].level;
                    let caps = &mut std::sync::Arc::make_mut(&mut s.combat_data).caps;
                    caps.insert((6, max, skill as u8), 250);
                    caps.insert((6, level, skill as u8), 250);
                }
                let client = s.entity.clients.get_mut(&c).unwrap();
                client.pp.skills[skill] = value;
                client.combat.target = Some(npc);
                client.combat.client_action(crate::npc::EA_SITTING);
                let now = crate::unix_now() as u32;
                let allowed = match what {
                    "hide" | "sneak" => value > 0,
                    _ => value > 0 && cap,
                };
                let said = |s: &mut crate::Server, text: &[u8]| {
                    let out = &s.entity.clients[&c].outbox;
                    out.iter()
                        .any(|(_, b)| b.windows(text.len()).any(|w| w == text))
                };
                let timer = |s: &mut crate::Server, t: u32| {
                    let client = s.entity.clients.get_mut(&c).unwrap();
                    !client.ptimers.expired(t, false, now)
                };
                let did = match what {
                    "mend" => {
                        s.handle_mend(c);
                        timer(&mut s, crate::ptimer::MEND)
                    }
                    "feign death" => {
                        s.handle_feign_death(c);
                        s.entity.clients.get_mut(&c).unwrap().combat.feign.active()
                    }
                    "disarm" => {
                        let d = [u32::from(c), u32::from(npc), 16, 0];
                        s.handle_disarm(c, &d.map(u32::to_le_bytes).concat());
                        s.entity
                            .clients
                            .get_mut(&c)
                            .unwrap()
                            .combat
                            .ability2
                            .active()
                    }
                    "disarm traps" => {
                        s.handle_disarm_traps(c).await;
                        timer(&mut s, 13)
                    }
                    "begging" => {
                        s.handle_begging(c).await;
                        s.entity.clients[&c]
                            .outbox
                            .iter()
                            .any(|(op, _)| *op == OP_Begging)
                    }
                    "taunt" => {
                        s.handle_taunt(c, &u32::from(npc).to_le_bytes()).await;
                        s.entity.clients.get_mut(&c).unwrap().combat.taunt.active()
                    }
                    "ldon pick lock" => {
                        s.handle_ldon_pick_lock(c).await;
                        !said(&mut s, b"do not have")
                    }
                    "ldon sense traps" => {
                        s.handle_ldon_sense_traps(c);
                        !said(&mut s, b"do not have")
                    }
                    "ldon disarm traps" => {
                        s.handle_ldon_disarm_traps(c).await;
                        !said(&mut s, b"do not have")
                    }
                    "meditate regen" => {
                        let client = &s.entity.clients[&c];
                        client.calc_base_mana_regen(&s.combat_data, &s.rules) > 2
                    }
                    _ => {
                        s.handle_hide_sneak(c, what == "sneak", &[]).await;
                        let client = s.entity.clients.get_mut(&c).unwrap();
                        if what == "sneak" {
                            client.combat.sneak.active()
                        } else {
                            client.combat.hide.active()
                        }
                    }
                };
                assert_eq!(did, allowed, "{what}: value {value}, cap {cap}");
            }
        }
    }

    #[tokio::test]
    async fn sense_traps_needs_the_skill_and_waits_for_the_timer() {
        let (mut s, a) = setup();
        s.handle_sense_traps(a);
        assert!(s.cl(a).unwrap().outbox.is_empty(), "no skill: nothing");
        s.cl(a).unwrap().pp.skills[SKILL_SENSE_TRAPS] = 50;
        s.handle_sense_traps(a);
        let m = sent(&mut s, a, OP_SpecialMesg);
        assert!(has(&m, b"You did not find any traps nearby."));
        s.handle_sense_traps(a);
        let m = sent(&mut s, a, OP_SpecialMesg);
        assert!(has(&m, b"Ability recovery time not yet met."));
        // sense heading and safe fall only train
        s.cl(a).unwrap().pp.skills[SKILL_SENSE_HEADING] = 10;
        s.handle_sense_heading(a);
        s.handle_safe_fall_success(a);
    }

    #[tokio::test]
    async fn track_lists_trackable_mobs_in_range_and_the_skill_starts_at_one() {
        let (mut s, a) = setup();
        s.rules
            .set("Character:RangerTrackingDistanceMultiplier", "10");
        s.cl(a).unwrap().class_ = 4;
        let near = npc(&mut s, "a_deer", 3, true, [100.0, 0.0, 0.0, 0.0]);
        let _hidden = npc(&mut s, "a_ghost", 3, false, [100.0, 0.0, 0.0, 0.0]);
        let _far = npc(&mut s, "a_wolf", 3, true, [5000.0, 0.0, 0.0, 0.0]);
        s.handle_track(a).await;
        let skill = s.cl(a).unwrap().pp.skills[SKILL_TRACKING];
        assert_eq!(skill, 1, "the skill starts at 1");
        let t = sent(&mut s, a, OP_Track);
        assert_eq!(t.len(), 1);
        // skill 1 x 10 is under 300: the range is 300
        assert_eq!(t[0].len(), 76, "only the deer");
        assert_eq!(
            u32::from_le_bytes(t[0][0..4].try_into().unwrap()),
            u32::from(near)
        );
        // a class that cannot track gets nothing
        s.cl(a).unwrap().class_ = 1;
        s.handle_track(a).await;
        assert!(sent(&mut s, a, OP_Track).is_empty());
    }

    /// `EntityList::MakeTrackPacket` says `IsPet()` of each mob (entity.cpp:3744): a pet is one, a client's swarm pet is not.
    #[tokio::test]
    async fn tracking_says_a_pet_is_a_pet_and_a_swarm_pet_is_not() {
        let (mut s, a) = setup();
        s.rules
            .set("Character:RangerTrackingDistanceMultiplier", "10");
        s.cl(a).unwrap().class_ = 4;
        let pet = npc(&mut s, "a_pet", 3, true, [100.0, 0.0, 0.0, 0.0]);
        let swarm = npc(&mut s, "a_swarm", 3, true, [100.0, 0.0, 0.0, 0.0]);
        let orphan = npc(&mut s, "an_orphan", 3, true, [100.0, 0.0, 0.0, 0.0]);
        for (id, owner, kind) in [
            (pet, a, crate::pets::pet_type::NORMAL),
            (swarm, a, crate::pets::pet_type::SWARM),
            // (the owner is gone: `HasOwner()` is false)
            (orphan, 4000, crate::pets::pet_type::NORMAL),
        ] {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.pet = Some(crate::pets::PetState::new(
                owner,
                b"Owner".to_vec(),
                kind,
                0,
                0,
            ));
        }
        s.entity.npcs.get_mut(&swarm).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
            owner: a,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        s.handle_track(a).await;
        let t = sent(&mut s, a, OP_Track);
        let is_pet_of = |id: u16| {
            t[0].chunks(76)
                .find(|e| u32::from_le_bytes(e[0..4].try_into().unwrap()) == u32::from(id))
                .map(|e| e[74])
        };
        assert_eq!(is_pet_of(pet), Some(1));
        assert_eq!(is_pet_of(swarm), Some(0));
        assert_eq!(is_pet_of(orphan), Some(0));
    }

    /// `EntityList::MakeTrackPacket`: a mob the tracker cannot see (`IsInvisible`) is not on the tracking list.
    /// Before, an invisible mob showed up.
    #[tokio::test]
    async fn tracking_leaves_out_an_invisible_mob() {
        let (mut s, a) = setup();
        s.rules
            .set("Character:RangerTrackingDistanceMultiplier", "10");
        s.cl(a).unwrap().class_ = 4;
        let deer = npc(&mut s, "a_deer", 3, true, [100.0, 0.0, 0.0, 0.0]);
        let ghost = npc(&mut s, "a_ghost", 3, true, [100.0, 0.0, 0.0, 0.0]);
        s.entity.npcs.get_mut(&ghost).unwrap().mob.invisible = 1;
        s.handle_track(a).await;
        let t = sent(&mut s, a, OP_Track);
        assert_eq!(t[0].len(), 76, "only the visible one");
        assert_eq!(
            u32::from_le_bytes(t[0][0..4].try_into().unwrap()),
            u32::from(deer)
        );
    }

    #[tokio::test]
    async fn a_class_mask_tracks_with_its_best_tracking_class() {
        let (mut s, a) = setup();
        s.rules
            .set("Character:RangerTrackingDistanceMultiplier", "12");
        s.rules
            .set("Character:DruidTrackingDistanceMultiplier", "10");
        let c = s.cl(a).unwrap();
        // a warrior: no tracking
        c.class_ = 1;
        c.pp.skills[SKILL_TRACKING] = 200;
        assert!(!s.can_track(a));
        assert_eq!(s.tracking_distance(a), 0.0);
        // a warrior who is also a druid and a ranger (a fork's class mask): the ranger's range
        s.cl(a).unwrap().class_mask = (1 << 1) | (1 << 6) | (1 << 4);
        assert!(s.can_track(a));
        assert_eq!(s.tracking_distance(a), 2400.0);
        s.handle_track(a).await;
        assert_eq!(sent(&mut s, a, OP_Track).len(), 1);
    }

    #[tokio::test]
    async fn tracking_a_target_points_the_way_then_finds_it_or_loses_it() {
        let (mut s, a) = setup();
        s.rules
            .set("Character:RangerTrackingDistanceMultiplier", "10");
        s.cl(a).unwrap().class_ = 4;
        let deer = npc(&mut s, "a_deer", 3, true, [0.0, 100.0, 0.0, 0.0]);
        s.handle_track_target(a, &u32::from(deer).to_le_bytes());
        assert_eq!(s.cl(a).unwrap().tracking.id, deer);
        s.do_tracking(a);
        assert_eq!(
            sent(&mut s, a, OP_FormattedMessage).len(),
            1,
            "a direction is told"
        );
        // close by: found
        s.entity.npcs.get_mut(&deer).unwrap().position = [1.0, 1.0, 0.0, 0.0];
        s.do_tracking(a);
        let m = sent(&mut s, a, OP_SpecialMesg);
        assert!(has(&m, b"You have found"));
        assert_eq!(s.cl(a).unwrap().tracking.id, 0);
        // an entity that is not there is no target; a gone target is lost
        s.handle_track_target(a, &999u32.to_le_bytes());
        assert_eq!(s.cl(a).unwrap().tracking.id, 0);
        s.handle_track_target(a, &u32::from(deer).to_le_bytes());
        s.remove_entity(deer, Some(1));
        s.do_tracking(a);
        assert_eq!(
            sent(&mut s, a, OP_SimpleMessage).len(),
            1,
            "the target is lost"
        );
        assert_eq!(s.cl(a).unwrap().tracking.id, 0);
    }

    #[tokio::test]
    async fn begging_needs_skill_and_a_target_and_waits() {
        let (mut s, a) = setup();
        s.handle_begging(a).await;
        assert!(s.cl(a).unwrap().outbox.is_empty());
        s.cl(a).unwrap().pp.skills[SKILL_BEGGING] = 100;
        s.cl(a).unwrap().level = 50;
        let rat = npc(&mut s, "a_rat", 1, true, [0.0; 4]);
        s.cl(a).unwrap().combat.target = Some(rat);
        let cid = s.cl(a).unwrap().character_id;
        let n0 = s.writer.submitted(cid);
        s.handle_begging(a).await;
        let r = sent(&mut s, a, OP_Begging);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].len(), 20);
        let result = u32::from_le_bytes(r[0][12..16].try_into().unwrap());
        assert!(result == 0 || result == 3, "no coin or silver at skill 100");
        // silver begged is saved (AddMoneyToPP's SaveCurrency); before, only at the next autosave
        if result == 3 {
            assert!(s.writer.submitted(cid) > n0, "the silver was saved");
        }
        // the next try waits
        s.handle_begging(a).await;
        let r = sent(&mut s, a, OP_Begging);
        assert_eq!(u32::from_le_bytes(r[0][12..16].try_into().unwrap()), 0);
        assert!(
            has(
                &sent(&mut s, a, OP_SpecialMesg),
                b"Ability recovery time not yet met."
            ),
            "the wait is told"
        );
        // begging from yourself fails at once
        s.cl(a).unwrap().ptimers.clear(PTIMER_BEGGING_PICKPOCKET);
        s.cl(a).unwrap().combat.target = Some(a);
        s.handle_begging(a).await;
        let r = sent(&mut s, a, OP_Begging);
        assert_eq!(u32::from_le_bytes(r[0][12..16].try_into().unwrap()), 0);
    }

    /// `Handle_OP_Begging` reads `GetSkill`: a modifier that lifts the skill to 50 begs silver. Before, the
    /// trained value kept it at copper.
    #[tokio::test]
    async fn a_begging_modifier_begs_silver() {
        let (mut s, a) = setup();
        s.cl(a).unwrap().pp.skills[SKILL_BEGGING] = 40;
        s.cl(a).unwrap().level = 50;
        crate::bonuses::wear_skill_mod(&mut s, a, SKILL_BEGGING, 100);
        let rat = npc(&mut s, "a_rat", 1, true, [0.0; 4]);
        s.cl(a).unwrap().combat.target = Some(rat);
        for _ in 0..400 {
            s.cl(a).unwrap().ptimers.clear(PTIMER_BEGGING_PICKPOCKET);
            s.handle_begging(a).await;
            let r = sent(&mut s, a, OP_Begging);
            let result = u32::from_le_bytes(r[0][12..16].try_into().unwrap());
            if result != 0 {
                assert_eq!(result, 3, "silver");
                return;
            }
        }
        panic!("never begged anything");
    }

    /// An NPC far above the beggar always takes offence (ChanceToAttack 195..200): it swings once
    /// (`GetTarget()->Attack(this)`) and the beggar is not on its hate list, so it does not fight on.
    #[tokio::test]
    async fn an_offended_npc_swings_once_and_does_not_hate_the_beggar() {
        let (mut s, a) = setup();
        s.cl(a).unwrap().pp.skills[SKILL_BEGGING] = 100;
        s.cl(a).unwrap().level = 1;
        let giant = npc(&mut s, "a_giant", 21, true, [0.0; 4]);
        s.cl(a).unwrap().combat.target = Some(giant);
        s.handle_begging(a).await;
        let r = sent(&mut s, a, OP_Begging);
        assert_eq!(u32::from_le_bytes(r[0][12..16].try_into().unwrap()), 0);
        assert!(!s.entity.npcs[&giant].combat.hate.contains(a));
    }

    fn with_items(s: &mut Server, items: &[(u32, u8)]) {
        let mut src = crate::item_data::DbItems::default();
        for &(id, no_drop) in items {
            let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            d.ID = id;
            d.NoDrop = no_drop;
            d.Size = 1;
            src.insert(d);
        }
        s.items.source = Box::new(src);
    }

    fn pickpocket_packet(to: u16) -> Vec<u8> {
        let mut d = u32::from(to).to_le_bytes().to_vec();
        d.extend([0u8; 14]);
        d
    }

    fn reply(s: &mut Server, id: u16) -> Option<(u32, u32, String)> {
        sent(s, id, OP_PickPocket).pop().map(|r| {
            (
                u32::from_le_bytes(r[12..16].try_into().unwrap()),
                u32::from_le_bytes(r[16..20].try_into().unwrap()),
                String::from_utf8_lossy(&r[20..])
                    .trim_end_matches('\0')
                    .to_string(),
            )
        })
    }

    #[tokio::test]
    async fn pickpocket_refuses_what_upstream_refuses_and_always_answers() {
        let (mut s, a) = setup();
        s.cl(a).unwrap().level = 50;
        s.cl(a).unwrap().outbox.clear();
        // no skill: nothing at all
        let orc = npc(&mut s, "an_orc", 10, true, [5.0, 0.0, 0.0, 0.0]);
        s.entity.npcs.get_mut(&orc).unwrap().bodytype = 1;
        s.cl(a).unwrap().outbox.clear();
        s.handle_pick_pocket(a, &pickpocket_packet(orc)).await;
        assert!(s.cl(a).unwrap().outbox.is_empty());
        s.cl(a).unwrap().pp.skills[SKILL_PICK_POCKETS] = 100;
        // yourself
        s.handle_pick_pocket(a, &pickpocket_packet(a)).await;
        assert!(has(
            &sent(&mut s, a, OP_SpecialMesg),
            b"You catch yourself red-handed."
        ));
        assert_eq!(reply(&mut s, a).map(|r| r.0), Some(0));
        // the timer
        s.handle_pick_pocket(a, &pickpocket_packet(orc)).await;
        assert!(has(
            &sent(&mut s, a, OP_SpecialMesg),
            b"Ability recovery time not yet met."
        ));
        assert!(
            reply(&mut s, a).is_none(),
            "a refused attempt sends nothing"
        );
        // out of range
        s.cl(a).unwrap().ptimers.clear(PTIMER_BEGGING_PICKPOCKET);
        s.entity.npcs.get_mut(&orc).unwrap().position = [50.0, 0.0, 0.0, 0.0];
        s.handle_pick_pocket(a, &pickpocket_packet(orc)).await;
        assert!(has(
            &sent(&mut s, a, OP_SpecialMesg),
            b"out of range detected"
        ));
        assert_eq!(reply(&mut s, a).map(|r| r.0), Some(0));
        // an NPC of the wrong body (undead)
        s.cl(a).unwrap().ptimers.clear(PTIMER_BEGGING_PICKPOCKET);
        s.entity.npcs.get_mut(&orc).unwrap().position = [5.0, 0.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&orc).unwrap().bodytype = 3;
        s.handle_pick_pocket(a, &pickpocket_packet(orc)).await;
        assert_eq!(reply(&mut s, a).map(|r| r.0), Some(0));
        // too high a level: told so
        s.cl(a).unwrap().ptimers.clear(PTIMER_BEGGING_PICKPOCKET);
        let giant = npc(&mut s, "a_giant", 60, true, [5.0, 0.0, 0.0, 0.0]);
        s.entity.npcs.get_mut(&giant).unwrap().bodytype = 1;
        s.handle_pick_pocket(a, &pickpocket_packet(giant)).await;
        assert!(has(&sent(&mut s, a, OP_SpecialMesg), b"too inexperienced"));
        assert_eq!(reply(&mut s, a).map(|r| r.0), Some(0));
    }

    #[tokio::test]
    async fn pickpocket_takes_coin_or_an_item_and_empty_pockets_fail() {
        let (mut s, a) = setup();
        with_items(&mut s, &[(500, 1), (501, 0)]);
        s.cl(a).unwrap().level = 50;
        s.cl(a).unwrap().pp.skills[SKILL_PICK_POCKETS] = 200;
        let orc = npc(&mut s, "an_orc", 25, true, [5.0, 0.0, 0.0, 0.0]);
        {
            let n = s.entity.npcs.get_mut(&orc).unwrap();
            n.bodytype = 1;
            n.loot_coin.copper = 7;
            n.loot_items.push({
                let mut l = crate::loot::LootItem::new(500);
                l.charges = 1;
                l
            });
            // a no-drop item is never taken
            n.loot_items.push({
                let mut l = crate::loot::LootItem::new(501);
                l.charges = 1;
                l
            });
        }
        let mut got_item = false;
        let mut got_coin = false;
        for _ in 0..200 {
            s.cl(a).unwrap().ptimers.clear(PTIMER_BEGGING_PICKPOCKET);
            s.handle_pick_pocket(a, &pickpocket_packet(orc)).await;
            let Some((ty, coin, name)) = reply(&mut s, a) else {
                panic!("the client must always be answered");
            };
            match ty {
                5 => {
                    assert_eq!(name, "");
                    got_item = true;
                }
                4 => {
                    assert!(coin >= 1);
                    got_coin = true;
                }
                _ => {}
            }
            if got_item && got_coin {
                break;
            }
            s.cl(a).unwrap().outbox.clear();
        }
        assert!(got_item, "the item was stolen at some point");
        let held = {
            let c = s.cl(a).unwrap();
            (23..=32).any(|slot| c.items.inv.get(slot).is_some_and(|i| i.id() == 500))
        };
        assert!(held, "the item is in the thief's inventory");
        assert!(
            !s.entity.npcs[&orc]
                .loot_items
                .iter()
                .any(|i| i.item_id == 500),
            "and gone from the NPC"
        );
        assert!(
            s.entity.npcs[&orc]
                .loot_items
                .iter()
                .any(|i| i.item_id == 501),
            "the no-drop item stays"
        );
        assert!(got_coin || s.entity.npcs[&orc].loot_coin.copper < 7 || !got_coin);
        // nothing left but the no-drop item: the pockets are empty
        s.entity.npcs.get_mut(&orc).unwrap().loot_coin.copper = 0;
        s.cl(a).unwrap().ptimers.clear(PTIMER_BEGGING_PICKPOCKET);
        let mut empty = false;
        for _ in 0..50 {
            s.cl(a).unwrap().ptimers.clear(PTIMER_BEGGING_PICKPOCKET);
            s.handle_pick_pocket(a, &pickpocket_packet(orc)).await;
            if has(&sent(&mut s, a, OP_SpecialMesg), b"pockets are empty") {
                empty = true;
                break;
            }
            s.cl(a).unwrap().outbox.clear();
        }
        assert!(empty);
    }

    #[tokio::test]
    async fn instill_doubt_needs_a_target_in_reach_and_waits() {
        let (mut s, a) = setup();
        s.cl(a).unwrap().outbox.clear();
        s.handle_instill_doubt(a).await;
        s.cl(a).unwrap().outbox.clear();
        // the timer was started by the first try: the second is told to wait
        s.handle_instill_doubt(a).await;
        assert!(has(
            &sent(&mut s, a, OP_SpecialMesg),
            b"Ability recovery time not yet met."
        ));
        s.cl(a).unwrap().ptimers.clear(PTIMER_INSTILL_DOUBT);
        // a target far away: nothing happens, no message
        let orc = npc(&mut s, "an_orc", 5, true, [500.0, 0.0, 0.0, 0.0]);
        s.cl(a).unwrap().combat.target = Some(orc);
        s.cl(a).unwrap().outbox.clear();
        s.handle_instill_doubt(a).await;
        assert!(s.cl(a).unwrap().outbox.is_empty());
        // in reach with no chance (a high-level target): "You're not scaring anyone."
        s.cl(a).unwrap().ptimers.clear(PTIMER_INSTILL_DOUBT);
        s.entity.npcs.get_mut(&orc).unwrap().position = [1.0, 0.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&orc).unwrap().level = 200;
        s.handle_instill_doubt(a).await;
        assert_eq!(sent(&mut s, a, OP_SimpleMessage).len(), 1);
        // a low level target with a great wisdom (NPC::GetWIS) is not scared either
        s.cl(a).unwrap().ptimers.clear(PTIMER_INSTILL_DOUBT);
        s.cl(a).unwrap().outbox.clear();
        let n = s.entity.npcs.get_mut(&orc).unwrap();
        n.level = 1;
        let mut t = (*n.npc_type).clone();
        t.combat.wisdom = 4000;
        n.npc_type = std::sync::Arc::new(t);
        s.handle_instill_doubt(a).await;
        assert_eq!(sent(&mut s, a, OP_SimpleMessage).len(), 1);
    }

    #[tokio::test]
    async fn rewind_goes_to_the_rewind_point_and_waits_30_seconds() {
        let (mut s, a) = setup();
        s.cl(a).unwrap().rewind = [10.0, 20.0, 30.0];
        s.handle_rewind(a);
        let z = sent(&mut s, a, OP_RequestClientZoneChange);
        assert_eq!(z.len(), 1, "the client is moved");
        assert_eq!(
            f32::from_le_bytes(z[0][4..8].try_into().unwrap()),
            20.0,
            "y then x"
        );
        assert_eq!(f32::from_le_bytes(z[0][8..12].try_into().unwrap()), 10.0);
        assert!(has(
            &sent(&mut s, a, OP_SpecialMesg),
            b"Rewinding to previous location."
        ));
        // the second /rewind has to wait
        s.handle_rewind(a);
        assert!(sent(&mut s, a, OP_RequestClientZoneChange).is_empty());
        assert_eq!(sent(&mut s, a, OP_SimpleMessage).len(), 1, "REWIND_WAIT");
    }

    fn warrior_and_friend() -> (Server, u16, u16) {
        let (mut s, a) = setup();
        let b = s.client_new("127.0.0.1:2".parse().unwrap());
        s.cl(b).unwrap().client_state = ClientState::Connected;
        for (id, pos) in [(a, [0.0; 4]), (b, [5.0, 0.0, 0.0, 0.0])] {
            let c = s.cl(id).unwrap();
            c.position = pos;
            c.level = 50;
            c.mob.current_hp = 1000;
            c.mob.max_hp = 1000;
            c.outbox.clear();
        }
        s.cl(a).unwrap().class_ = 1;
        (s, a, b)
    }

    fn hp(s: &mut Server, id: u16) -> i64 {
        s.cl(id).unwrap().mob.current_hp
    }

    fn hit(damage: i64) -> DamageHitInfo {
        DamageHitInfo {
            damage_done: damage,
            skill: 1,
            ..Default::default()
        }
    }

    /// Mob::ApplyAABonuses / ApplySpellsBonuses keep the highest SE_ShieldDuration (255) of the buffs, not their sum.
    /// Before, two buffs of 3 and 5 gave 8 extra seconds.
    #[tokio::test]
    async fn shield_duration_takes_the_best_buff_not_the_sum() {
        let (mut s, a, b) = warrior_and_friend();
        for (i, (id, v)) in [(9501u16, 3), (9502, 5)].into_iter().enumerate() {
            s.spells
                .insert_for_test(crate::spell_effects::tests::spell(id, 255, v, 100, false));
            crate::bonus_consumers::tests::put(&mut s, a, i, id);
        }
        s.handle_shielding(a, &u32::from(b).to_le_bytes());
        assert_eq!(s.cl(a).unwrap().combat.shield.timer.duration(), 17_000);
    }

    #[tokio::test]
    async fn shield_splits_a_hit_between_the_shielded_and_the_shielder() {
        let (mut s, a, b) = warrior_and_friend();
        s.handle_shielding(a, &u32::from(b).to_le_bytes());
        assert_eq!(s.cl(a).unwrap().combat.shield.shield_target_id, b);
        assert_eq!(s.cl(b).unwrap().combat.shield.shielder_id, a);
        assert!(
            !sent(&mut s, b, OP_FormattedMessage).is_empty(),
            "START_SHIELDING is heard"
        );
        // 100 damage on B: B takes 50%, A takes 75% of the 100
        let npc = npc(&mut s, "an_orc", 5, true, [5.0, 1.0, 0.0, 0.0]);
        s.apply_melee_damage(npc, b, &hit(100)).await;
        assert_eq!(hp(&mut s, b), 950);
        assert_eq!(hp(&mut s, a), 925);
        // B hurts itself: no swing, so no split
        s.self_damage(b, 100).await;
        assert_eq!(hp(&mut s, b), 850);
        assert_eq!(hp(&mut s, a), 925);
        // a warrior is out of /shield for 3 minutes
        s.shield_ability_finish(a);
        assert_eq!(s.cl(b).unwrap().combat.shield.shielder_id, 0);
        s.handle_shielding(a, &u32::from(b).to_le_bytes());
        assert!(has(
            &sent(&mut s, a, OP_SpecialMesg),
            b"You can use the ability /shield in"
        ));
        // no more split after the end
        s.apply_melee_damage(npc, b, &hit(100)).await;
        assert_eq!(hp(&mut s, b), 750);
        assert_eq!(hp(&mut s, a), 925);
    }

    #[tokio::test]
    async fn shield_is_refused_for_the_wrong_class_level_target_or_state() {
        let (mut s, a, b) = warrior_and_friend();
        let bytes = u32::from(b).to_le_bytes();
        // under level 30, not a warrior, a wrong size: nothing
        s.cl(a).unwrap().level = 29;
        s.handle_shielding(a, &bytes);
        s.cl(a).unwrap().level = 50;
        s.cl(a).unwrap().class_ = 2;
        s.handle_shielding(a, &bytes);
        s.cl(a).unwrap().class_ = 1;
        s.handle_shielding(a, &[1]);
        assert_eq!(s.cl(b).unwrap().combat.shield.shielder_id, 0);
        // yourself, an NPC
        s.handle_shielding(a, &u32::from(a).to_le_bytes());
        assert_eq!(s.cl(a).unwrap().combat.shield.shield_target_id, 0);
        let orc = npc(&mut s, "an_orc", 5, true, [5.0, 0.0, 0.0, 0.0]);
        s.cl(a).unwrap().outbox.clear();
        s.handle_shielding(a, &u32::from(orc).to_le_bytes());
        assert_eq!(
            sent(&mut s, a, OP_SimpleMessage).len(),
            1,
            "SHIELD_TARGET_NPC"
        );
        // too far
        s.cl(b).unwrap().position = [50.0, 0.0, 0.0, 0.0];
        s.handle_shielding(a, &bytes);
        assert_eq!(sent(&mut s, a, OP_SimpleMessage).len(), 1, "TARGET_TOO_FAR");
        assert_eq!(s.cl(a).unwrap().combat.shield.shield_target_id, 0);
        // a target that already has a shielder
        s.cl(b).unwrap().position = [5.0, 0.0, 0.0, 0.0];
        s.cl(b).unwrap().combat.shield.shielder_id = 77;
        s.entity.mob_mut(b).unwrap().combat.shield.shielder_id = orc;
        s.handle_shielding(a, &bytes);
        assert_eq!(
            sent(&mut s, a, OP_SimpleMessage).len(),
            1,
            "ALREADY_SHIELDED"
        );
        // the rule off
        s.cl(b).unwrap().combat.shield = ShieldState::default();
        s.rules.set("Combat:EnableWarriorShielding", "false");
        s.handle_shielding(a, &bytes);
        assert!(has(
            &sent(&mut s, a, OP_SpecialMesg),
            b"/shield is disabled."
        ));
    }

    #[tokio::test]
    async fn shield_ends_when_the_shielded_moves_away_or_either_dies_or_leaves() {
        let (mut s, a, b) = warrior_and_friend();
        s.handle_shielding(a, &u32::from(b).to_le_bytes());
        // the shielded walks past the 15 units: the next hit is all theirs and the shield is gone
        s.cl(b).unwrap().position = [40.0, 0.0, 0.0, 0.0];
        let orc = npc(&mut s, "an_orc", 5, true, [40.0, 1.0, 0.0, 0.0]);
        s.apply_melee_damage(orc, b, &hit(100)).await;
        assert_eq!(hp(&mut s, b), 900);
        assert_eq!(hp(&mut s, a), 1000);
        assert_eq!(s.cl(a).unwrap().combat.shield.shield_target_id, 0);
        // a leaving shielder frees the shielded
        s.cl(b).unwrap().position = [5.0, 0.0, 0.0, 0.0];
        s.cl(a).unwrap().ptimers.clear(PTIMER_SHIELD_ABILITY);
        s.handle_shielding(a, &u32::from(b).to_le_bytes());
        assert_eq!(s.cl(b).unwrap().combat.shield.shielder_id, a);
        s.remove_entity(a, Some(1));
        assert_eq!(s.cl(b).unwrap().combat.shield.shielder_id, 0);
        assert_eq!(s.cl(b).unwrap().combat.shield.shield_target_mitigation, 0);
    }

    fn translocate_spell(
        id: u16,
        zone: &str,
        y: i32,
        x: i32,
        z: i32,
    ) -> crate::spell_data::SpellData {
        let mut e = crate::spell_data::SpellData::from_row(
            eq_db_repos::tables::spells_new::SpellsNew::default(),
            id,
        );
        e.formula.effect_id = [254; 12];
        e.formula.effect_id[0] = TRANSLOCATE_EFFECT;
        e.formula.base_value = [0; 12];
        e.formula.base_value[0] = y;
        e.formula.base_value[1] = x;
        e.formula.base_value[2] = z;
        e.teleport_zone = zone.into();
        e
    }

    fn answer(complete: u32) -> Vec<u8> {
        let mut d = vec![0u8; 92];
        d[88..92].copy_from_slice(&complete.to_le_bytes());
        d
    }

    /// Client:SendOPTranslocateConfirm asks the client like the spell does. Before, the method was missing.
    #[tokio::test]
    async fn a_script_sends_the_translocate_confirm() {
        let (mut s, a) = setup();
        let caster = npc(&mut s, "a_wizard", 50, true, [0.0; 4]);
        s.spells
            .insert_for_test(translocate_spell(2000, "qeytoqrg", 11, 22, 33));
        s.quest_mob_op(
            a,
            eq_quest_lua::MobOp::TranslocateConfirm {
                caster: u32::from(caster),
                spell_id: 2000,
            },
        );
        assert_eq!(sent(&mut s, a, OP_Translocate).len(), 1);
    }

    /// The three bind-point translocates (1422, 1334, 3243) ask the client with no spell row loaded: the zone and place
    /// are the bind point's, the spell is not read.
    #[tokio::test]
    async fn a_bind_point_translocate_needs_no_spell_row() {
        let (mut s, a) = setup();
        let caster = npc(&mut s, "a_wizard", 50, true, [0.0; 4]);
        s.send_translocate_confirm(a, caster, 1422);
        assert_eq!(sent(&mut s, a, OP_Translocate).len(), 1);
        // any other spell without a row is dropped
        s.cl(a).unwrap().tracking.translocate = None;
        s.send_translocate_confirm(a, caster, 2001);
        assert!(sent(&mut s, a, OP_Translocate).is_empty());
    }

    #[tokio::test]
    async fn translocate_asks_waits_for_the_answer_and_moves_the_client() {
        let (mut s, a) = setup();
        let caster = npc(&mut s, "a_wizard", 50, true, [0.0; 4]);
        s.spells
            .insert_for_test(translocate_spell(2000, "qeytoqrg", 11, 22, 33));
        s.cl(a).unwrap().outbox.clear();
        // an answer with nothing pending does nothing
        s.handle_translocate(a, &answer(1));
        assert!(s.cl(a).unwrap().outbox.is_empty());
        s.send_translocate_confirm(a, caster, 2000);
        let q = sent(&mut s, a, OP_Translocate);
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].len(), 92);
        assert_eq!(
            u32::from_le_bytes(q[0][4..8].try_into().unwrap()),
            2000,
            "the spell"
        );
        assert!(
            has(&q, b"a wizard")
                || has(&q, b"a_wizard")
                || has(&q, b"awizard")
                || has(&q, b"wizard")
        );
        // a second confirmation while one is pending is dropped
        s.send_translocate_confirm(a, caster, 2000);
        assert!(sent(&mut s, a, OP_Translocate).is_empty());
        // refusing forgets it
        s.handle_translocate(a, &answer(0));
        assert!(s.cl(a).unwrap().tracking.translocate.is_none());
        assert!(sent(&mut s, a, OP_RequestClientZoneChange).is_empty());
        // accepting moves the client to the spell's zone and place; the mob that hated it forgets
        s.entity
            .npcs
            .get_mut(&caster)
            .unwrap()
            .combat
            .hate
            .add(a, 5, 0);
        s.send_translocate_confirm(a, caster, 2000);
        sent(&mut s, a, OP_Translocate);
        s.handle_translocate(a, &answer(1));
        let z = sent(&mut s, a, OP_RequestClientZoneChange);
        assert_eq!(z.len(), 1);
        assert_eq!(
            f32::from_le_bytes(z[0][4..8].try_into().unwrap()),
            11.0,
            "y"
        );
        assert_eq!(
            f32::from_le_bytes(z[0][8..12].try_into().unwrap()),
            22.0,
            "x"
        );
        assert!(s.entity.npcs[&caster].combat.hate.is_empty(), "ClearAggro");
        assert!(s.cl(a).unwrap().tracking.translocate.is_none());
        // a wrong size is ignored
        s.handle_translocate(a, &[0; 4]);
    }

    #[tokio::test]
    async fn translocate_has_a_time_limit_when_the_rule_says() {
        let (mut s, a) = setup();
        let caster = npc(&mut s, "a_wizard", 50, true, [0.0; 4]);
        s.spells
            .insert_for_test(translocate_spell(2000, "qeytoqrg", 1, 2, 3));
        s.rules.set("Spells:TranslocateTimeLimit", "30");
        s.send_translocate_confirm(a, caster, 2000);
        s.cl(a).unwrap().tracking.translocate_time -= 31;
        s.cl(a).unwrap().outbox.clear();
        s.handle_translocate(a, &answer(1));
        assert!(has(
            &sent(&mut s, a, OP_SpecialMesg),
            b"within the required time limit"
        ));
        assert!(sent(&mut s, a, OP_RequestClientZoneChange).is_empty());
        assert!(s.cl(a).unwrap().tracking.translocate.is_none());
    }

    /// client.cpp:4372-4380: only a victim within Spells:SacrificeMinLevel..=SacrificeMaxLevel is asked.
    #[tokio::test]
    async fn the_sacrifice_level_rules_bound_the_victim() {
        for (min, max, asked) in [
            ("46", "69", true),
            ("50", "50", true),
            ("51", "69", false),
            ("46", "49", false),
        ] {
            let (mut s, a) = setup();
            let caster = npc(&mut s, "a_necro", 60, true, [0.0; 4]);
            s.rules.set("Spells:SacrificeMinLevel", min);
            s.rules.set("Spells:SacrificeMaxLevel", max);
            s.cl(a).unwrap().level = 50;
            s.cl(a).unwrap().outbox.clear();
            s.sacrifice_confirm(a, caster);
            let got = !sent(&mut s, a, OP_Sacrifice).is_empty();
            assert_eq!(got, asked, "{min}..={max}");
        }
    }

    #[tokio::test]
    async fn sacrifice_needs_a_level_in_range_and_the_victims_yes() {
        let (mut s, a) = setup();
        let caster = npc(&mut s, "a_necro", 60, true, [0.0; 4]);
        s.cl(a).unwrap().outbox.clear();
        // too low: the caster is told (an NPC caster has no client to tell), nothing is asked
        s.cl(a).unwrap().level = 40;
        s.sacrifice_confirm(a, caster);
        assert!(sent(&mut s, a, OP_Sacrifice).is_empty());
        s.cl(a).unwrap().level = 50;
        s.sacrifice_confirm(a, caster);
        let q = sent(&mut s, a, OP_Sacrifice);
        assert_eq!(q.len(), 1);
        assert_eq!(
            u32::from_le_bytes(q[0][0..4].try_into().unwrap()),
            u32::from(caster)
        );
        assert_eq!(
            u32::from_le_bytes(q[0][4..8].try_into().unwrap()),
            u32::from(a)
        );
        assert_eq!(s.cl(a).unwrap().tracking.sacrifice_caster, Some(caster));
        // a no: nothing happens, the pending state is gone
        let mut no = vec![0u8; 12];
        s.handle_sacrifice(a, &no).await;
        assert!(s.cl(a).unwrap().tracking.sacrifice_caster.is_none());
        assert!(!s.cl(a).unwrap().combat.dead);
        // an answer nobody asked for
        no[8] = 1;
        s.handle_sacrifice(a, &no).await;
        assert!(!s.cl(a).unwrap().combat.dead);
        // a yes: the experience goes and the client dies
        s.sacrifice_confirm(a, caster);
        s.cl(a).unwrap().pp.exp = 5_000_000;
        s.cl(a).unwrap().outbox.clear();
        s.handle_sacrifice(a, &no).await;
        // the corpse took the old id: the client has a new one
        let me = *s.entity.clients.keys().next().unwrap();
        let death = sent(&mut s, me, OP_Death);
        assert_eq!(death.len(), 1, "the death goes out");
        assert_eq!(
            u32::from_le_bytes(death[0][4..8].try_into().unwrap()),
            u32::from(caster)
        );
        let exp = s.entity.clients.values().next().map(|c| c.pp.exp);
        // level 50 loses 50 * 50/18 * 12000 = 1,666,666
        assert!(
            exp.is_some_and(|e| e <= 5_000_000 - 1_666_000),
            "the experience is lost: {exp:?}"
        );
    }

    /// `GetSkill`: a worn skill modifier counts, in the reply and in what may be stolen.
    #[tokio::test]
    async fn a_pick_pocket_modifier_counts() {
        let (mut s, a) = setup();
        let orc = npc(&mut s, "an_orc", 1, true, [0.0; 4]);
        s.cl(a).unwrap().level = 30;
        s.cl(a).unwrap().pp.skills[SKILL_PICK_POCKETS] = 100;
        crate::bonuses::wear_skill_mod(&mut s, a, SKILL_PICK_POCKETS, 50);
        sent(&mut s, a, OP_PickPocket);
        let mut got = vec![];
        for _ in 0..40 {
            s.entity.npcs.get_mut(&orc).unwrap().loot_coin.platinum = 1000;
            s.npc_pick_pocket(orc, a).await;
            got.extend(sent(&mut s, a, OP_PickPocket));
        }
        assert!(got.iter().all(|r| r[8..12] == 150u32.to_le_bytes()));
        assert!(
            got.iter().any(|r| r[12..16] == 1u32.to_le_bytes()),
            "platinum from a skill of 125 up"
        );
    }
}
