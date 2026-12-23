//! Traps: upstream zone/trap.cpp (`Trap`, `ZoneDatabase::LoadTraps`, `SetTrapData`, `EntityList::FindNearbyTrap`,
//! `GetTrapTrigger`, `SendAlarm`), `Handle_OP_SenseTraps` and `Handle_OP_DisarmTraps` (the skill handlers are in
//! player_skills.rs and ops_skills.rs and call in here).
//!
//! Ported: the `traps` rows of the zone and version with the content filter (a trap whose group already has a
//! member spawned is skipped), the 1 s area check (a client in the radius and z range, not a GM, not already
//! tripped by this trap, with the trap's chance), the five effects (debuff spell cast by the hidden trigger NPC,
//! alarm, mystic and bandit spawns, damage), the 5 s reset, `triggered_number`, `despawn_when_triggered`, respawn
//! (`respawn_time` + variance) and trap groups (the respawning trap rolls one of its group), Sense Traps (finds
//! and flags the trap, turns the client toward it) and Disarm Traps, and the reset of `Zone::Depop` / `Repop`.
//! `CheckGlobalLootTables` of the spawned NPCs is in `npc_add_loot_table`, the `TrapCircumvention` bonus of a
//! failed disarm is below, the `GetTrapInfo` list is `show_traps` (gmcmd_rest23.rs).

use std::sync::Arc;

use eq_db_repos::tables::traps::Traps;
use eq_formulas::combat::DamageHitInfo;
use eq_rof2::ops::*;
use eq_rof2::structs::emu::CombatDamage_Struct;

use crate::Server;
use crate::npc::Npc;
use crate::timer::Timer;

/// `TRAP_NPC_TYPE`'s sibling: the base type the hidden trigger copies
const HIDDEN_TRIGGER_BASE: u32 = 500;
const TRAP_TYPE_DEBUFF: u8 = 0;
const TRAP_TYPE_ALARM: u8 = 1;
const TRAP_TYPE_MYSTIC_SPAWN: u8 = 2;
const TRAP_TYPE_BANDIT_SPAWN: u8 = 3;
const TRAP_TYPE_DAMAGE: u8 = 4;
/// `Chat::Red`: the colour of the MessageClose lines
const RED: u32 = 13;
const CHAT_SKILLS: u32 = 270;
const DISARMED_TRAP: u32 = 305;
const TRAP_TOO_FAR: u32 = 368;
const FAIL_DISARM_DETECTED_TRAP: u32 = 370;
const LDON_SENSE_TRAP2: u32 = 367;
const SKILL_DISARM_TRAPS: usize = 17;
const SKILL_SENSE_TRAPS: usize = 62;

/// One trap (`class Trap`)
pub struct Trap {
    pub trap_id: u32,
    pub db_id: u32,
    pub pos: [f32; 3],
    pub maxzdiff: f32,
    pub radius: f32,
    pub chance: u8,
    pub effect: u8,
    pub effectvalue: i32,
    pub effectvalue2: i32,
    pub skill: u8,
    pub level: u8,
    pub detected: bool,
    pub disarmed: bool,
    pub respawn_time: u32,
    pub respawn_var: u32,
    pub triggered_number: u8,
    pub times_triggered: u8,
    pub group: u8,
    pub despawn_when_triggered: bool,
    /// the character that tripped it, cleared on reset
    pub charid: u32,
    pub undetectable: bool,
    pub message: String,
    pub respawn_timer: Timer,
    pub chkarea_timer: Timer,
    pub reset_timer: Timer,
    /// the entity id of the `a_trap` NPC that casts the debuff
    pub hidden_trigger: Option<u16>,
}

impl Trap {
    fn from_row(e: &Traps) -> Trap {
        let mut t = Trap {
            trap_id: e.id as u32,
            db_id: e.id as u32,
            pos: [e.x as f32, e.y as f32, e.z as f32],
            maxzdiff: 0.0,
            radius: 0.0,
            chance: 0,
            effect: 0,
            effectvalue: 0,
            effectvalue2: 0,
            skill: 0,
            level: 0,
            detected: false,
            disarmed: false,
            respawn_time: 0,
            respawn_var: 0,
            triggered_number: 0,
            times_triggered: 0,
            group: e.group_ as u8,
            despawn_when_triggered: false,
            charid: 0,
            undetectable: false,
            message: String::new(),
            respawn_timer: Timer::disabled(),
            chkarea_timer: Timer::new(1000),
            reset_timer: Timer::disabled(),
            hidden_trigger: None,
        };
        t.set_data(e);
        t
    }

    /// The fields `LoadTraps` and `SetTrapData` both copy from a row
    fn set_data(&mut self, e: &Traps) {
        self.db_id = e.id as u32;
        self.pos = [e.x as f32, e.y as f32, e.z as f32];
        self.effect = e.effect as u8;
        self.effectvalue = e.effectvalue;
        self.effectvalue2 = e.effectvalue2;
        self.skill = e.skill as u8;
        self.maxzdiff = e.maxzdiff;
        self.radius = e.radius;
        self.chance = e.chance as u8;
        self.message = e.message.clone();
        self.respawn_var = e.respawn_var;
        self.level = e.level as u8;
        self.triggered_number = e.triggered_number as u8;
        self.despawn_when_triggered = e.despawn_when_triggered != 0;
        self.undetectable = e.undetectable != 0;
        self.respawn_time = e.respawn_time;
    }
}

/// `EntityList::trap_list`
#[derive(Default)]
pub struct TrapList {
    pub traps: Vec<Trap>,
}

fn dist2_xy(a: [f32; 3], b: [f32; 4]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

impl Server {
    /// `ZoneDatabase::LoadTraps(short_name, version)`
    pub(crate) async fn load_traps(&mut self) {
        let Some(z) = self.zone.as_ref() else { return };
        let w = format!(
            "`zone` = '{}' AND `version` = {} {}",
            eq_db_repos::escape(&z.short_name),
            self.content_version(),
            self.content.filter_criteria()
        );
        let db = self.db.clone();
        let rows: Vec<Traps> = crate::db::ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Traps>().get_where(&mut c, &w).await
            }
            .await,
            "LoadTraps",
        );
        self.traps.traps.clear();
        for e in &rows {
            if e.group_ != 0
                && self
                    .traps
                    .traps
                    .iter()
                    .any(|t| t.group == e.group_ as u8 && t.trap_id != e.id as u32)
            {
                // a member of the group is already spawned
                continue;
            }
            self.traps.traps.push(Trap::from_row(e));
            let i = self.traps.traps.len() - 1;
            self.create_hidden_trigger(i).await;
        }
        crate::log!(
            Info,
            "Loaded [{}] Trap{}",
            self.traps.traps.len(),
            if self.traps.traps.len() != 1 { "s" } else { "" }
        );
    }

    /// `Trap::CreateHiddenTrigger`: the `a_trap` NPC (a copy of npc type 500: invisible race 127, 100000 hp,
    /// the trap's level) that casts the debuff. A zone without that npc type gets the same NPC from a blank type.
    async fn create_hidden_trigger(&mut self, i: usize) {
        if self.traps.traps[i].hidden_trigger.is_some() {
            return;
        }
        let (pos, level) = {
            let t = &self.traps.traps[i];
            (t.pos, t.level)
        };
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let Some(z) = self.zone.as_mut() else { return };
        let mut table = std::mem::take(&mut z.spawns.npctable);
        let base = self
            .db
            .load_npc_types_data(&mut table, HIDDEN_TRIGGER_BASE, None, disable_last)
            .await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.npctable = table;
        }
        let mut t = base.map(|b| (*b).clone()).unwrap_or_default();
        t.max_hp = 100_000;
        t.current_hp = 100_000;
        t.name = "a_trap".to_string();
        t.runspeed = 0.0;
        t.bodytype = 11; // BodyType::Special
        t.race = 127;
        t.gender = 0;
        t.loottable_id = 0;
        t.npc_spells_id = 0;
        t.d_melee_texture1 = 0;
        t.d_melee_texture2 = 0;
        t.trackable = false;
        t.level = level;
        t.special_abilities = "19,1^20,1^24,1^25,1".to_string();
        let npc = Npc::new(Arc::new(t), 0, [pos[0], pos[1], pos[2], 0.0], None);
        let id = self.add_npc(npc);
        self.traps.traps[i].hidden_trigger = Some(id);
    }

    /// `Trap::Process` for every trap, once per zone loop
    pub(crate) async fn trap_process(&mut self) {
        for i in 0..self.traps.traps.len() {
            let t = &mut self.traps.traps[i];
            if t.chkarea_timer.enabled() && t.chkarea_timer.check() && !t.reset_timer.enabled() {
                let trigger = self.trap_trigger_for(i);
                if let Some(c) = trigger {
                    Box::pin(self.trap_trigger(i, c)).await;
                }
            } else if t.reset_timer.enabled() && t.reset_timer.check() {
                t.reset_timer.disable();
                t.charid = 0;
            }
            let t = &mut self.traps.traps[i];
            if t.respawn_timer.enabled() && t.respawn_timer.check() {
                t.detected = false;
                t.disarmed = false;
                t.chkarea_timer.enable();
                t.respawn_timer.disable();
            }
        }
    }

    /// `EntityList::GetTrapTrigger`: the client in reach that trips the trap; a client that left clears its
    /// `trapid`
    fn trap_trigger_for(&mut self, i: usize) -> Option<u16> {
        let (pos, radius, maxz, chance, trap_id) = {
            let t = &self.traps.traps[i];
            (t.pos, t.radius, t.maxzdiff, t.chance, t.trap_id)
        };
        let maxdist = radius * radius;
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for id in ids {
            let Some(c) = self.entity.clients.get_mut(&id) else {
                continue;
            };
            let inside =
                dist2_xy(pos, c.position) <= maxdist && (c.position[2] - pos[2]).abs() <= maxz;
            if !inside {
                if c.trapid == trap_id {
                    c.trapid = 0;
                }
                continue;
            }
            // not while zoning in
            if c.name == b"No name" || !c.connected() {
                continue;
            }
            let (gm, free) = (c.get_gm(), c.trapid == 0);
            if free && !gm && (chance == 0 || self.roll_int(0, 99) < i32::from(chance)) {
                return Some(id);
            }
            if gm && let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(0, "Your GM flag prevents you from triggering a trap.");
            }
        }
        None
    }

    fn trap_message_close(&mut self, at: [f32; 4], range: f32, text: &str) {
        for c in self.entity.clients.values_mut() {
            let d = (c.position[0] - at[0]).powi(2)
                + (c.position[1] - at[1]).powi(2)
                + (c.position[2] - at[2]).powi(2);
            if d <= range * range {
                c.message(RED, text);
            }
        }
    }

    /// `Trap::Trigger(trigger)`
    pub(crate) async fn trap_trigger(&mut self, i: usize, trigger: u16) {
        let Some((at, name)) = self
            .entity
            .clients
            .get(&trigger)
            .map(|c| (c.position, eq_db_repos::latin1_decode(&c.name)))
        else {
            return;
        };
        let (effect, v1, v2, msg, hidden, tpos, tid) = {
            let t = &self.traps.traps[i];
            (
                t.effect,
                t.effectvalue,
                t.effectvalue2,
                t.message.clone(),
                t.hidden_trigger,
                t.pos,
                t.trap_id,
            )
        };
        crate::log!(Debug, "Trap {tid} triggered by {name}");
        let said = |default: String| if msg.is_empty() { default } else { msg.clone() };
        match effect {
            TRAP_TYPE_DEBUFF => {
                self.trap_message_close(at, 100.0, &said(format!("{name} triggers a trap!")));
                if let Some(h) = hidden
                    && (0..=i32::from(u16::MAX)).contains(&v1)
                    && let Some(entry) = self.spells.get(v1 as u16).cloned()
                {
                    Box::pin(self.spell_finished(h, trigger, &entry)).await;
                }
            }
            TRAP_TYPE_ALARM => {
                let text = said("A loud alarm rings out through the air...".to_string());
                self.trap_message_close(at, v1 as f32, &text);
                self.trap_send_alarm(i, trigger, v2 != 0);
            }
            TRAP_TYPE_MYSTIC_SPAWN | TRAP_TYPE_BANDIT_SPAWN => {
                let (default, spread) = if effect == TRAP_TYPE_MYSTIC_SPAWN {
                    ("The air shimmers...", 5)
                } else {
                    ("A bandit leaps out from behind a tree!", 2)
                };
                self.trap_message_close(at, 100.0, &said(default.to_string()));
                for _ in 0..v2 {
                    self.trap_spawn_npc(tpos, v1 as u32, spread, trigger).await;
                }
            }
            TRAP_TYPE_DAMAGE => {
                self.trap_message_close(at, 100.0, &said(format!("{name} triggers a trap!")));
                let dmg = i64::from(self.roll_int(v1, v2));
                self.trap_damage(trigger, hidden, dmg).await;
            }
            _ => {}
        }
        let charid = self.entity.clients.get_mut(&trigger).map(|c| {
            c.trapid = tid;
            c.character_id
        });
        let t = &mut self.traps.traps[i];
        if let Some(cid) = charid {
            t.charid = cid;
        }
        let mut update = false;
        if t.despawn_when_triggered {
            update = true;
        } else {
            t.reset_timer.start(5000);
        }
        if t.triggered_number > 0 {
            t.times_triggered += 1;
        }
        if t.triggered_number > 0 && t.triggered_number <= t.times_triggered {
            update = true;
        }
        if update {
            Box::pin(self.update_trap(i, true, false)).await;
        }
    }

    /// The damage trap: the client loses the hp and gets an `OP_Damage` of type 253 from the hidden trigger
    async fn trap_damage(&mut self, trigger: u16, hidden: Option<u16>, dmg: i64) {
        let Some(c) = self.entity.clients.get_mut(&trigger) else {
            return;
        };
        let hp = c.combat_hp() - dmg;
        c.set_combat_hp(hp);
        let packet = CombatDamage_Struct {
            target: trigger,
            source: hidden.unwrap_or(trigger),
            r#type: 253,
            spellid: 0,
            damage: dmg as u32,
            force: 0.0,
            hit_heading: 0.0,
            hit_pitch: 0.0,
            special: 0,
        };
        c.queue(OP_Damage, eq_rof2::pod::bytes(&packet).to_vec());
        if hp <= 0 {
            // upstream leaves the client at 0 hp or below; it dies here as from any other source
            let hit = DamageHitInfo {
                damage_done: 32000,
                ..Default::default()
            };
            self.client_melee_death(trigger, 0, &hit, None, None).await;
        }
    }

    /// The spawn effects: `LoadNPCTypesData(type)`, a random offset around the trap, loot, and the trigger put on
    /// its hate list
    pub(crate) async fn trap_spawn_npc(
        &mut self,
        pos: [f32; 3],
        npc_type: u32,
        spread: i32,
        trigger: u16,
    ) {
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let Some(z) = self.zone.as_mut() else { return };
        let mut table = std::mem::take(&mut z.spawns.npctable);
        let t = self
            .db
            .load_npc_types_data(&mut table, npc_type, None, disable_last)
            .await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.npctable = table;
        }
        let Some(t) = t else { return };
        let off = [
            self.roll_int(-spread, spread),
            self.roll_int(-spread, spread),
            self.roll_int(-spread, spread),
            self.roll_int(0, 249),
        ];
        let at = [
            pos[0] + off[0] as f32,
            pos[1] + off[1] as f32,
            pos[2] + off[2] as f32,
            off[3] as f32,
        ];
        let (t, level_roll) = self.npc_roll_level(t);
        let mut npc = Npc::new(t, 0, at, level_roll);
        self.npc_add_loot_table(&mut npc).await;
        // the constructor's AI_Start gives the NPC its own spell list (mob_ai.cpp:494-495)
        self.npc_add_spells(&mut npc).await;
        let id = self.add_npc(npc);
        // AddToHateList(trigger, 1): iYellForHelp defaults to true (trap.cpp:177, 202)
        self.npc_add_to_hate_list(id, trigger, 1, true);
    }

    /// `EntityList::SendAlarm`: every NPC in reach that is not a pet and not fighting joins the fight, or, for a
    /// kill-on-sight alarm, the ones that hate the client's faction
    fn trap_send_alarm(&mut self, i: usize, trigger: u16, kos: bool) {
        let (pos, range) = {
            let t = &self.traps.traps[i];
            (t.pos, (t.effectvalue as f32).powi(2))
        };
        let can_combat = self.zone.as_ref().is_some_and(|z| z.can_combat);
        let mut hit = Vec::new();
        for (id, n) in &self.entity.npcs {
            let d = (n.position[0] - pos[0]).powi(2)
                + (n.position[1] - pos[1]).powi(2)
                + (n.position[2] - pos[2]).powi(2);
            if n.pet.is_some() || n.is_engaged() || d > range {
                continue;
            }
            if kos {
                let Some(c) = self.entity.clients.get(&trigger) else {
                    return;
                };
                let faction = self.combat_data.primary_faction(n.npc_type.combat.faction);
                let con = crate::faction::client_reverse_faction_con(
                    c,
                    n,
                    faction,
                    &self.combat_data,
                    &self.rules,
                    can_combat,
                );
                if con != eq_formulas::faction::value::THREATENINGLY
                    && con != eq_formulas::faction::value::SCOWLS
                {
                    continue;
                }
            }
            hit.push(*id);
        }
        for id in hit {
            // AddToHateList(currenttarget, 1): iYellForHelp defaults to true (entity.cpp:3846, 3850)
            self.npc_add_to_hate_list(id, trigger, 1, true);
        }
    }

    /// `Trap::UpdateTrap(respawn, repopnow)`: the trap stops, its trigger NPC goes, and with `respawn` the
    /// row is read again (a group member picked at random) and the respawn timer starts
    pub(crate) async fn update_trap(&mut self, i: usize, respawn: bool, repopnow: bool) {
        let hidden = {
            let t = &mut self.traps.traps[i];
            t.respawn_timer.disable();
            t.chkarea_timer.disable();
            t.reset_timer.disable();
            t.times_triggered = 0;
            let cid = t.charid;
            t.charid = 0;
            (t.hidden_trigger.take(), cid)
        };
        if let Some(h) = hidden.0 {
            self.npc_depop(h, false).await;
        }
        if hidden.1 != 0 {
            for c in self.entity.clients.values_mut() {
                if c.character_id == hidden.1 {
                    c.trapid = 0;
                }
            }
        }
        if respawn {
            self.set_trap_data(i, repopnow).await;
        }
    }

    /// `EntityList::ClearTrapPointers`: the trigger NPCs went with the zone's depop
    pub(crate) fn clear_trap_pointers(&mut self) {
        for t in &mut self.traps.traps {
            t.hidden_trigger = None;
        }
    }

    /// `EntityList::UpdateAllTraps(respawn, repopnow)`
    pub(crate) async fn update_all_traps(&mut self, respawn: bool, repopnow: bool) {
        for i in 0..self.traps.traps.len() {
            Box::pin(self.update_trap(i, respawn, repopnow)).await;
        }
    }

    /// `ZoneDatabase::SetTrapData`
    async fn set_trap_data(&mut self, i: usize, repop: bool) {
        let (zone, db_id, group) = {
            let t = &self.traps.traps[i];
            (
                self.zone.as_ref().map(|z| z.short_name.clone()),
                t.db_id,
                t.group,
            )
        };
        let Some(zone) = zone else { return };
        let w = format!(
            "`zone` = '{}' AND `id` = {db_id}{}",
            eq_db_repos::escape(&zone),
            if group != 0 {
                format!(" AND `group` = {group} ORDER BY RAND() LIMIT 1")
            } else {
                String::new()
            }
        );
        let db = self.db.clone();
        let rows: Vec<Traps> = crate::db::ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Traps>().get_where(&mut c, &w).await
            }
            .await,
            "SetTrapData",
        );
        let Some(e) = rows.first() else { return };
        self.traps.traps[i].set_data(e);
        self.create_hidden_trigger(i).await;
        let var = self.traps.traps[i].respawn_var as i32;
        let wait = self.traps.traps[i].respawn_time as i64 + i64::from(self.roll_int(0, var));
        let t = &mut self.traps.traps[i];
        if repop {
            t.chkarea_timer.enable();
        } else {
            t.respawn_timer.start((wait * 1000) as u32);
        }
    }

    /// `EntityList::FindNearbyTrap(searcher, max_dist, detected)`: the nearest trap in reach (index, squared xy
    /// distance)
    pub(crate) fn find_nearby_trap(
        &self,
        at: [f32; 4],
        max_dist: f32,
        detected: bool,
    ) -> Option<(usize, f32)> {
        let max2 = max_dist * max_dist;
        let mut best: Option<(usize, f32)> = None;
        for (i, t) in self.traps.traps.iter().enumerate() {
            if t.disarmed || (detected && !t.detected) || t.undetectable {
                continue;
            }
            let d = dist2_xy(t.pos, at);
            if d < max2 && best.is_none_or(|(_, b)| d < b) && (at[2] - t.pos[2]).abs() <= t.maxzdiff
            {
                best = Some((i, d));
            }
        }
        best
    }

    /// The success part of `Handle_OP_SenseTraps` (after the timer and the skill-up)
    pub(crate) fn sense_traps_found(&mut self, id: u16) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let (at, uskill) = (
            c.position,
            c.skill_value(SKILL_SENSE_TRAPS, &self.rules) as i32,
        );
        let Some((i, _)) = self.find_nearby_trap(at, 800.0, false) else {
            return false;
        };
        let (pos, skill) = {
            let t = &self.traps.traps[i];
            (t.pos, t.skill)
        };
        if skill == 0 {
            return false;
        }
        let mine = self.roll_int(0, 99) + uskill;
        let theirs = self.roll_int(0, 99) as f64 + f64::from(skill) * 0.75;
        if f64::from(mine) < theirs {
            return false;
        }
        let (dx, dy) = (pos[0] - at[0], pos[1] - at[1]);
        let text = if dx == 0.0 && dy == 0.0 {
            "You sense a trap right under your feet!"
        } else if dx > 10.0 && dy > 10.0 {
            "You sense a trap to the NorthWest."
        } else if dx < -10.0 && dy > 10.0 {
            "You sense a trap to the NorthEast."
        } else if dy > 10.0 {
            "You sense a trap to the North."
        } else if dx > 10.0 && dy < -10.0 {
            "You sense a trap to the SouthWest."
        } else if dx < -10.0 && dy < -10.0 {
            "You sense a trap to the SouthEast."
        } else if dy < -10.0 {
            "You sense a trap to the South."
        } else if dx > 10.0 {
            "You sense a trap to the West."
        } else {
            "You sense a trap to the East."
        };
        if let Some(c) = self.cl(id) {
            c.message(CHAT_SKILLS, text);
        }
        self.traps.traps[i].detected = true;
        let mut angle = eq_map::position::calculate_heading_angle_between_positions(
            at[0], at[1], pos[0], pos[1],
        );
        if angle < 0.0 {
            angle += 256.0;
        }
        angle *= 2.0;
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let instance = self.zone.as_ref().map_or(0, |z| z.instance_id);
        self.move_pc(id, zone_id, instance, [at[0], at[1], at[2], angle]);
        true
    }

    /// `Handle_OP_DisarmTraps` after the timer: the nearest detected trap within twice its radius
    pub(crate) async fn disarm_nearest_trap(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (at, uskill) = (
            c.position,
            c.skill_value(SKILL_DISARM_TRAPS, &self.rules) as i32,
        );
        let Some((i, curdist)) = self.find_nearby_trap(at, 250.0, true) else {
            if let Some(c) = self.cl(id) {
                c.message_string(CHAT_SKILLS, LDON_SENSE_TRAP2);
            }
            return;
        };
        if !self.traps.traps[i].detected {
            if let Some(c) = self.cl(id) {
                c.message_string(CHAT_SKILLS, LDON_SENSE_TRAP2);
            }
            return;
        }
        let (radius, skill) = (self.traps.traps[i].radius, self.traps.traps[i].skill);
        let max_radius = (radius * 2.0) * (radius * 2.0);
        if curdist > max_radius {
            if let Some(c) = self.cl(id) {
                c.message_string(CHAT_SKILLS, TRAP_TOO_FAR);
            }
            return;
        }
        let mine = self.roll_int(0, 49) + uskill;
        let theirs = self.roll_int(0, 49) + i32::from(skill);
        if mine >= theirs {
            if let Some(c) = self.cl(id) {
                c.message_string(CHAT_SKILLS, DISARMED_TRAP);
            }
            self.traps.traps[i].disarmed = true;
            Box::pin(self.update_trap(i, true, false)).await;
        } else {
            if let Some(c) = self.cl(id) {
                c.message_string(CHAT_SKILLS, FAIL_DISARM_DETECTED_TRAP);
            }
            // fail_rate 25 less the TrapCircumvention bonus (SE 245)
            let circumvention = self.bonus_sum_limit(id, 245, None);
            let fail_rate = 25i32.wrapping_sub(25i32.wrapping_mul(circumvention) / 100);
            if self.roll_int(0, 99) < fail_rate {
                Box::pin(self.trap_trigger(i, id)).await;
            }
        }
        self.check_increase_skill(id, SKILL_DISARM_TRAPS, None, 0);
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
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        // every roll is the low end of its range
        z.spawns.random = Box::new(crate::random::Scripted::default());
        s.zone = Some(z);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Tester".to_vec();
        c.character_id = 9;
        c.position = [100.0, 100.0, 0.0, 0.0];
        let id = s.entity.add_client(c);
        crate::player_skills::cap_every_skill(&mut s, id);
        (s, id)
    }

    fn trap(effect: u8, v1: i32, v2: i32) -> Trap {
        let mut t = Trap::from_row(&Traps {
            id: 5,
            x: 100,
            y: 110,
            z: 0,
            radius: 20.0,
            maxzdiff: 10.0,
            effect: i32::from(effect),
            effectvalue: v1,
            effectvalue2: v2,
            skill: 40,
            respawn_time: 30,
            ..Default::default()
        });
        t.chkarea_timer = Timer::new(1000);
        t
    }

    fn sent(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> usize {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .count()
    }

    /// Walking into a damage trap: the damage, the 5 s reset, and no second hit while still standing in it.
    #[tokio::test]
    async fn walking_into_a_damage_trap_hurts_once_and_resets() {
        let (mut s, a) = fixture();
        s.traps.traps.push(trap(TRAP_TYPE_DAMAGE, 10, 10));
        s.cl(a).unwrap().set_combat_hp(100);
        crate::timer::set_for_test(500);
        s.trap_process().await;
        assert_eq!(
            s.cl(a).unwrap().combat_hp(),
            100,
            "the area check runs every second"
        );
        crate::timer::set_for_test(1100);
        s.trap_process().await;
        assert_eq!(s.cl(a).unwrap().combat_hp(), 90);
        assert_eq!(sent(&mut s, a, OP_Damage), 1);
        assert_eq!(s.cl(a).unwrap().trapid, 5);
        assert!(s.traps.traps[0].reset_timer.enabled());
        crate::timer::set_for_test(2200);
        s.trap_process().await;
        assert_eq!(s.cl(a).unwrap().combat_hp(), 90, "the reset timer holds it");
        // walking away clears the client's trap id
        s.cl(a).unwrap().position = [500.0, 500.0, 0.0, 0.0];
        crate::timer::set_for_test(7000);
        s.trap_process().await;
        crate::timer::set_for_test(8200);
        s.trap_process().await;
        assert_eq!(s.cl(a).unwrap().trapid, 0);
    }

    /// A GM does not trip a trap; neither does a client out of the trap's z reach.
    #[tokio::test]
    async fn a_gm_or_a_client_above_the_trap_does_not_trigger_it() {
        let (mut s, a) = fixture();
        s.traps.traps.push(trap(TRAP_TYPE_DAMAGE, 10, 10));
        s.cl(a).unwrap().set_combat_hp(100);
        s.cl(a).unwrap().pp.gm = 1;
        crate::timer::set_for_test(1100);
        s.trap_process().await;
        assert_eq!(s.cl(a).unwrap().combat_hp(), 100);
        s.cl(a).unwrap().pp.gm = 0;
        s.cl(a).unwrap().position[2] = 50.0;
        crate::timer::set_for_test(2200);
        s.trap_process().await;
        assert_eq!(s.cl(a).unwrap().combat_hp(), 100);
    }

    /// A trap that despawns when triggered stops checking its area.
    #[tokio::test]
    async fn a_trap_that_despawns_when_triggered_stops_checking() {
        let (mut s, a) = fixture();
        let mut t = trap(TRAP_TYPE_DAMAGE, 1, 1);
        t.despawn_when_triggered = true;
        s.traps.traps.push(t);
        crate::timer::set_for_test(1100);
        s.trap_process().await;
        assert!(!s.traps.traps[0].chkarea_timer.enabled());
        // UpdateTrap clears the trap id of the character that tripped it
        assert_eq!(s.cl(a).unwrap().trapid, 0);
    }

    /// The alarm calls idle NPCs in reach onto the hate list; one out of reach stays out.
    #[tokio::test]
    async fn an_alarm_trap_draws_the_npcs_near_it() {
        let (mut s, a) = fixture();
        s.traps.traps.push(trap(TRAP_TYPE_ALARM, 50, 0));
        let new =
            |at: [f32; 4]| Npc::new(Arc::new(crate::npc_types::NpcType::default()), 0, at, None);
        let near = s.add_npc(new([100.0, 120.0, 0.0, 0.0]));
        let far = s.add_npc(new([900.0, 900.0, 0.0, 0.0]));
        crate::timer::set_for_test(1100);
        s.trap_process().await;
        assert!(s.entity.npcs[&near].combat.hate.contains(a));
        assert!(!s.entity.npcs[&far].combat.hate.contains(a));
        // AddToHateList's iYellForHelp defaults to true: primary aggro, not assist aggro (entity.cpp:3846-3850)
        assert!(s.entity.npcs[&near].ai.primary_aggro);
        assert!(!s.entity.npcs[&near].ai.assist_aggro);
    }

    /// A spawn trap's NPC joins the fight with `AddToHateList(trigger, 1)` and its default iYellForHelp (trap.cpp:177, :202).
    #[tokio::test]
    async fn a_spawn_trap_npc_hates_whoever_tripped_it_and_yells_for_help() {
        let (mut s, a) = fixture();
        s.zone.as_mut().unwrap().spawns.npctable.insert(
            700,
            Arc::new(crate::npc_types::NpcType {
                npc_id: 700,
                max_hp: 100,
                current_hp: 100,
                level: 10,
                ..Default::default()
            }),
        );
        s.traps.traps.push(trap(TRAP_TYPE_BANDIT_SPAWN, 700, 1));
        crate::timer::set_for_test(1100);
        s.trap_process().await;
        let spawned: Vec<_> = s
            .entity
            .npcs
            .values()
            .filter(|n| n.npc_type.npc_id == 700)
            .collect();
        assert_eq!(spawned.len(), 1);
        assert!(spawned[0].combat.hate.contains(a));
        assert!(spawned[0].ai.primary_aggro, "it yelled for help");
    }

    /// Sense Traps finds a trap in reach and turns the player toward it; Disarm Traps needs it detected, then
    /// takes it away.
    #[tokio::test]
    async fn sense_then_disarm_a_trap() {
        let (mut s, a) = fixture();
        s.traps.traps.push(trap(TRAP_TYPE_DAMAGE, 10, 10));
        s.cl(a).unwrap().pp.skills[SKILL_SENSE_TRAPS] = 200;
        s.cl(a).unwrap().pp.skills[SKILL_DISARM_TRAPS] = 200;
        // not detected yet: disarm finds nothing
        s.handle_disarm_traps(a).await;
        assert!(!s.traps.traps[0].disarmed);
        s.cl(a).unwrap().ptimers = Default::default();
        s.handle_sense_traps(a);
        assert!(s.traps.traps[0].detected);
        let said = s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .any(|(_, b)| String::from_utf8_lossy(b).contains("You sense a trap to the"));
        assert!(said);
        s.cl(a).unwrap().ptimers = Default::default();
        s.handle_disarm_traps(a).await;
        assert!(s.traps.traps[0].disarmed);
        assert!(!s.traps.traps[0].chkarea_timer.enabled());
        // a disarmed trap is not found again
        assert!(
            s.find_nearby_trap([100.0, 100.0, 0.0, 0.0], 800.0, false)
                .is_none()
        );
    }

    /// An undetectable trap is never sensed.
    #[tokio::test]
    async fn an_undetectable_trap_is_not_sensed() {
        let (mut s, a) = fixture();
        let mut t = trap(TRAP_TYPE_DAMAGE, 10, 10);
        t.undetectable = true;
        s.traps.traps.push(t);
        s.cl(a).unwrap().pp.skills[SKILL_SENSE_TRAPS] = 200;
        s.handle_sense_traps(a);
        assert!(!s.traps.traps[0].detected);
    }

    /// LoadTraps: the zone's rows, and only one member of a group.
    /// `Zone::Depop`: the trigger NPC goes with the other NPCs and the trap stops (`ClearTrapPointers`,
    /// `UpdateAllTraps(false)`) until a repop sets it again.
    #[tokio::test]
    async fn a_depop_takes_the_trap_trigger_and_stops_the_trap() {
        let (mut s, _) = fixture();
        s.traps.traps.push(trap(TRAP_TYPE_DEBUFF, 1, 0));
        s.create_hidden_trigger(0).await;
        let old = s.traps.traps[0].hidden_trigger.unwrap();
        s.traps.traps[0].times_triggered = 2;
        s.zone_depop(false).await;
        let t = &s.traps.traps[0];
        assert_eq!((t.hidden_trigger, t.times_triggered), (None, 0));
        assert!(!t.chkarea_timer.enabled() && !t.respawn_timer.enabled());
        assert!(s.entity.npcs[&old].p_depop);
    }

    /// `Zone::Repop` (`#repop`): the trap reads its row again and gets a new trigger NPC, which casts the debuff.
    #[tokio::test]
    async fn a_debuff_trap_still_casts_after_a_repop() {
        crate::itest::with_scratch(&[("traps", "")], |db| async move {
            crate::timer::set_for_test(0);
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            let mut nuke = crate::spell_effects::tests::spell(9000, 0, -10, 0, true);
            nuke.formula.no_resist = 1;
            s.spells.insert_for_test(nuke);
            db.raw(&format!(
                "INSERT INTO {} (id, zone, version, x, y, z, `group`, radius, maxzdiff, effect, effectvalue, chance, level) VALUES (1, 'qeynos2', 0, 100, 110, 0, 0, 20, 10, 0, 9000, 100, 10)",
                db.t("traps")
            ))
            .await;
            s.load_traps().await;
            let old = s.traps.traps[0].hidden_trigger.unwrap();
            s.zone_repop(false).await;
            let new = s.traps.traps[0].hidden_trigger.expect("a new trigger NPC");
            assert!(s.entity.npcs[&old].p_depop);
            assert!(!s.entity.npcs[&new].p_depop);
            assert!(s.traps.traps[0].chkarea_timer.enabled());
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.position = [100.0, 110.0, 0.0, 0.0];
            c.current_hp = 50;
            let id = s.entity.add_client(c);
            s.trap_trigger(0, id).await;
            assert!(s.entity.clients[&id].current_hp < 50, "the new trigger cast the debuff");
        })
        .await;
    }

    #[tokio::test]
    async fn load_traps_reads_the_zone_and_skips_a_second_group_member() {
        crate::itest::with_scratch(&[("traps", "")], |db| async move {
            crate::timer::set_for_test(0);
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            for (id, zone, group) in [
                (1, "qeynos2", 0),
                (2, "qeynos2", 3),
                (3, "qeynos2", 3),
                (4, "other", 0),
            ] {
                db.raw(&format!(
                    "INSERT INTO {} (id, zone, version, x, y, z, `group`, radius, maxzdiff) VALUES ({id}, '{zone}', 0, 1, 2, 3, {group}, 10, 5)",
                    db.t("traps")
                ))
                .await;
            }
            s.load_traps().await;
            let ids: Vec<u32> = s.traps.traps.iter().map(|t| t.trap_id).collect();
            assert_eq!(ids, vec![1, 2]);
            assert_eq!(s.traps.traps[0].pos, [1.0, 2.0, 3.0]);
            assert!(s.traps.traps[0].hidden_trigger.is_some());
        })
        .await;
    }
}
