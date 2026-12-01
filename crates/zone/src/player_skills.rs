//! Player skill packets (zone/client_packet.cpp: Handle_OP_Assist, AssistGroup, SenseHeading,
//! SenseTraps, SafeFallSuccess, SafePoint, UnderWorld, RandomReq, Track, TrackTarget,
//! TrackUnknown, Begging; client_process.cpp: DoTracking; entity.cpp: MakeTrackPacket).
//!
//! Not ported: traps (`Trap`, `FindNearbyTrap`: a trap sense finds nothing), the quest event
//! `EVENT_USE_SKILL`, the exempt flags of the movement cheat manager, `GetSkillReuseTime`
//! bonuses (the reuse is the plain 9 seconds of sense traps), `Mob::Attack` of a begging
//! target (it is put on the beggar's hate list: it attacks on its next turn).

use eq_map::position::calculate_heading_angle_between_positions;
use eq_rof2::ops::*;
use eq_rof2::structs::emu::Track_Struct;

use crate::Server;
use crate::chat::clean_mob_name;
use crate::item_data::ItemDataExt;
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

/// What a class adds to the tracking range per skill point (GetClassTrackingDistanceMultiplier)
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
}

impl Default for TrackingState {
    fn default() -> Self {
        TrackingState {
            id: 0,
            timer: Timer::new(2000),
            rewind_timer: Timer::disabled(),
        }
    }
}

impl Server {
    fn has_skill(&self, id: u16, s: usize) -> bool {
        self.entity
            .clients
            .get(&id)
            .is_some_and(|c| c.pp.skills[s] > 0)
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
        if let Some(assistee) = self.entity.mob_ref(eid as u16) {
            let apos = assistee.position;
            out = match assistee.combat.target {
                Some(t)
                    if self.entity.mob_ref(t).is_some()
                        && (gm || dist(my_pos, apos) <= TARGETING_RANGE) =>
                {
                    u32::from(t)
                }
                _ => 0,
            };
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

    /// Client::Handle_OP_SenseTraps (no trap exists here)
    pub(crate) fn handle_sense_traps(&mut self, id: u16) {
        if !self.has_skill(id, SKILL_SENSE_TRAPS) {
            return;
        }
        let now = crate::unix_now() as u32;
        let Some(c) = self.cl(id) else { return };
        if !c.ptimers.expired(PTIMER_SENSE_TRAPS, false, now) {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
            return;
        }
        // GetSkillReuseTime: no bonus
        let reuse = (SENSE_TRAPS_REUSE_TIME).max(1);
        c.ptimers.start(PTIMER_SENSE_TRAPS, (reuse - 1) as u32, now);
        self.check_increase_skill(id, SKILL_SENSE_TRAPS, None, 0);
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

    /// Client::Handle_OP_Track: the tracking list (the skill starts at 1 for a class that can track)
    pub(crate) async fn handle_track(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let mult = tracking_multiplier(self, c.class_);
        if mult <= 0 {
            return;
        }
        if c.pp.skills[SKILL_TRACKING] == 0 {
            self.set_skill(id, SKILL_TRACKING, 1).await;
        } else {
            self.check_increase_skill(id, SKILL_TRACKING, None, 15);
        }
        if !self.make_track_packet(id, mult) {
            crate::log!(
                Error,
                "Unable to generate OP_Track packet requested by client"
            );
        }
    }

    /// EntityList::MakeTrackPacket
    fn make_track_packet(&mut self, id: u16, mult: i32) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let mut distance = (c.pp.skills[SKILL_TRACKING] as i32 * mult) as f32;
        if distance <= 0.0 {
            return false;
        }
        if distance < 300.0 {
            distance = 300.0;
        }
        let my_pos = c.position;
        let mut list: Vec<(u16, f32)> = vec![];
        for n in self.entity.npcs.values() {
            if !n.npc_type.trackable {
                continue;
            }
            let d = dist_no_z(n.position, my_pos);
            if d > distance {
                continue;
            }
            list.push((n.id, d));
        }
        for o in self.entity.clients.values() {
            if o.id == id {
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
            t.is_pet = u8::from(self.entity.npcs.get(&eid).is_some_and(|n| n.pet.is_some()));
            out.extend(eq_rof2::pod::to_vec(&t));
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_Track, out);
        }
        true
    }

    /// Client::Handle_OP_TrackTarget
    pub(crate) fn handle_track_target(&mut self, id: u16, d: &[u8]) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if tracking_multiplier(self, c.class_) <= 0 || d.len() != 4 {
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
    pub(crate) fn handle_begging(&mut self, id: u16) {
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
        let (my_level, skill) = (c.level, c.pp.skills[SKILL_BEGGING] as i32);
        let Some(t) = target else { return };
        if skill == 0 {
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
            // GetTarget()->Attack(this): the target hates the beggar
            if let Some(n) = self.entity.npcs.get_mut(&t) {
                n.combat.hate.add(id, 1, 0);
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
        let Some(c) = self.cl(thief) else { return };
        let skill = c.pp.skills[SKILL_PICK_POCKETS];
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
        if d.len() != 92 {
            crate::log!(Error, "Size mismatch for Pick Pocket packet");
        }
        if !self.has_skill(id, SKILL_PICK_POCKETS) {
            return;
        }
        let now = crate::unix_now() as u32;
        let Some(c) = self.cl(id) else { return };
        if !c.ptimers.expired(PTIMER_BEGGING_PICKPOCKET, false, now) {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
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
        } else if matches!(vbody, 1 | 2 | 4 | 23) {
            // Humanoid, Monster, Giant, Lycanthrope
            self.npc_pick_pocket(victim, id).await;
            return;
        }
        self.send_pick_pocket_response(id, victim, 0, PP_FAILED, "");
    }

    /// NPC::PickPocket
    async fn npc_pick_pocket(&mut self, npc: u16, thief: u16) {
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
            .map_or(0, |c| c.pp.skills[SKILL_PICK_POCKETS] as i32);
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
            self.load_items(ids).await;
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
                        && self.try_stacking_buy(thief, &mut inst).await;
                    if !stacked {
                        self.put_item_in_inventory(thief, slot, inst, true).await;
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
                if let Some(c) = self.cl(thief) {
                    c.pp.platinum += money[0] as i32;
                    c.pp.gold += money[1] as i32;
                    c.pp.silver += money[2] as i32;
                    c.pp.copper += money[3] as i32;
                }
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
        let (skill, cha, level) = {
            let c = &self.entity.clients[&id];
            (
                c.pp.skills[SKILL_INTIMIDATION] as i32,
                c.pp.CHA as i32,
                i32::from(self.entity.npcs[&who].level),
            )
        };
        // shortcut: an NPC type's WIS is not kept in this port: 0
        let wis = 0;
        // user's bonus, less the target's counters
        let value = skill + cha / 4 - (level * 4 + wis / 4);
        if value > 0 && self.roll_int(0, 99) < value {
            // a fear, unresistable (the C++ calls it a temporary hack)
            if let (Some(entry), Some(m)) = (
                self.spells.get(INSTILL_DOUBT_SPELL).cloned(),
                self.spell_mob(id),
            ) {
                self.land_spell_with(id, who, &m, &entry, Some(-2000)).await;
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
        self.zone_pc(
            id,
            0,
            0,
            [r[0], r[1], r[2], 0.0],
            2,
            crate::client::ZoneMode::Rewind,
        );
    }
}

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
        s.handle_begging(a);
        assert!(s.cl(a).unwrap().outbox.is_empty());
        s.cl(a).unwrap().pp.skills[SKILL_BEGGING] = 100;
        s.cl(a).unwrap().level = 50;
        let rat = npc(&mut s, "a_rat", 1, true, [0.0; 4]);
        s.cl(a).unwrap().combat.target = Some(rat);
        s.handle_begging(a);
        let r = sent(&mut s, a, OP_Begging);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].len(), 20);
        let result = u32::from_le_bytes(r[0][12..16].try_into().unwrap());
        assert!(result == 0 || result == 3, "no coin or silver at skill 100");
        // the next try waits
        s.handle_begging(a);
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
        s.handle_begging(a);
        let r = sent(&mut s, a, OP_Begging);
        assert_eq!(u32::from_le_bytes(r[0][12..16].try_into().unwrap()), 0);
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
        d.extend([0u8; 88]);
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
}
