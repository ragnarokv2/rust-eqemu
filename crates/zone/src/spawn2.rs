//! zone/spawn2.cpp: spawn points (Spawn2), their timers, and the spawn condition/event manager.
//! The parts that need the database or the entity list (Process, PopulateZoneSpawnList, the
//! condition change actions) are `Server` methods in zone_npcs.rs; this file is the state and
//! the pure logic.

use std::collections::BTreeMap;

use eq_db_repos::tables::spawn_events::SpawnEvents;

use crate::eqtime::{add_minutes, is_time_before};
use crate::random::ZoneRandom;
use crate::structs::emu::TimeOfDay_Struct;
use crate::timer::Timer;

/// SC_AlwaysEnabled
pub const SC_ALWAYS_ENABLED: u16 = 0;

pub struct Spawn2 {
    pub spawn2_id: u32,
    pub spawngroup_id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
    pub respawn_time: u32,
    pub variance: u32,
    pub grid: u32,
    pub path_when_zone_idle: bool,
    pub condition_id: u16,
    pub condition_min_value: i16,
    pub enabled: bool,
    /// EmuAppearance
    pub anim: u8,
    pub is_despawned: bool,
    pub killcount: u32,
    pub timer: Timer,
    /// npcthis: the entity id of the NPC this point spawned
    pub npc: Option<u16>,
    pub current_npc_id: u32,
    /// zone state restore (zone_state.rs): m_resumed_npc_id, m_resumed_from_zone_suspend,
    /// m_stored_location (None = the C++ {0, 0, -1000, 0}) and m_entity_variables
    pub resumed_npc_id: u32,
    pub resumed: bool,
    pub stored_location: Option<[f32; 4]>,
    pub entity_vars: BTreeMap<String, String>,
}

impl Spawn2 {
    /// Spawn2::Spawn2. `timeleft`: 0 = spawn on the next check, 0xFFFFFFFF = disabled timer,
    /// else that many ms. The reset timer is computed (and the RNG rolled) only for 0.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        spawn2_id: u32,
        spawngroup_id: u32,
        pos: [f32; 4],
        respawn: u32,
        variance: u32,
        timeleft: u32,
        grid: u32,
        path_when_zone_idle: bool,
        cond_id: u16,
        min_value: i16,
        enabled: bool,
        anim: u8,
        rng: &mut dyn ZoneRandom,
    ) -> Spawn2 {
        let mut s = Spawn2 {
            spawn2_id,
            spawngroup_id,
            x: pos[0],
            y: pos[1],
            z: pos[2],
            heading: pos[3],
            respawn_time: respawn,
            variance,
            grid,
            path_when_zone_idle,
            condition_id: cond_id,
            condition_min_value: min_value,
            enabled,
            anim,
            is_despawned: false,
            killcount: 0,
            timer: Timer::new(100000),
            npc: None,
            current_npc_id: 0,
            resumed_npc_id: 0,
            resumed: false,
            stored_location: None,
            entity_vars: BTreeMap::new(),
        };
        if timeleft == 0xFFFF_FFFF {
            s.timer.disable();
        } else if timeleft != 0 {
            s.timer.start(timeleft);
        } else {
            let t = s.reset_timer(rng);
            s.timer.start(t);
            s.timer.trigger();
        }
        s
    }

    /// Spawn2::resetTimer: respawn time +- variance/2 (uint32 math, as the C++), at least 100.
    pub fn reset_timer(&self, rng: &mut dyn ZoneRandom) -> u32 {
        let rspawn = self.respawn_time.wrapping_mul(1000);
        self.vary(rspawn, rng)
    }

    /// Spawn2::despawnTimer
    pub fn despawn_timer(&self, despawn_timer: u32, rng: &mut dyn ZoneRandom) -> u32 {
        self.vary(despawn_timer.wrapping_mul(1000), rng)
    }

    fn vary(&self, mut t: u32, rng: &mut dyn ZoneRandom) -> u32 {
        if self.variance != 0 {
            let var_over_2 = (self.variance.wrapping_mul(1000) / 2) as i32;
            let lo = t.wrapping_sub(var_over_2 as u32) as i32;
            let hi = t.wrapping_add(var_over_2 as u32) as i32;
            t = rng.int(lo, hi) as u32;
            if t < 100 {
                t = 100;
            }
        }
        t
    }

    /// Spawn2::Reset
    pub fn reset(&mut self, rng: &mut dyn ZoneRandom) {
        let t = self.reset_timer(rng);
        self.timer.start(t);
        self.npc = None;
        self.current_npc_id = 0;
    }

    /// Spawn2::Depop
    pub fn depop(&mut self) {
        self.timer.disable();
        self.npc = None;
        self.current_npc_id = 0;
    }

    /// Spawn2::Repop(delay)
    pub fn repop(&mut self, delay: u32) {
        if delay == 0 {
            self.timer.trigger();
        } else {
            self.timer.start(delay);
        }
        self.npc = None;
        self.current_npc_id = 0;
    }

    /// Spawn2::DeathReset: returns the seconds UpdateRespawnTime stores (0 for spawn id 0: none).
    pub fn death_reset(&mut self, realdeath: bool, rng: &mut dyn ZoneRandom) -> Option<u32> {
        let cur = self.reset_timer(rng);
        self.timer.start(cur);
        self.npc = None;
        self.current_npc_id = 0;
        if realdeath {
            self.killcount += 1;
        }
        (self.spawn2_id != 0).then_some(cur / 1000)
    }
}

/// SpawnCondition::OnChange
pub const ON_CHANGE_NOTHING: u8 = 0;
pub const ON_CHANGE_DEPOP: u8 = 1;
pub const ON_CHANGE_REPOP: u8 = 2;
pub const ON_CHANGE_REPOP_IF_READY: u8 = 3;
pub const ON_CHANGE_SIGNAL_MIN: u8 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpawnCondition {
    pub condition_id: u16,
    pub value: i16,
    pub on_change: u8,
}

#[derive(Clone, Copy)]
pub struct SpawnEvent {
    pub id: u32,
    pub condition_id: u16,
    pub enabled: bool,
    pub action: u8,
    pub argument: i16,
    pub strict: bool,
    /// EQ minutes between triggers
    pub period: u32,
    pub next: TimeOfDay_Struct,
}

impl SpawnEvent {
    /// SpawnConditionManager::LoadSpawnEvent's field copy (narrowing like the C++).
    pub fn from_row(e: &SpawnEvents) -> SpawnEvent {
        SpawnEvent {
            id: e.id,
            condition_id: e.cond_id as u16,
            period: e.period,
            next: TimeOfDay_Struct {
                minute: e.next_minute,
                hour: e.next_hour,
                day: e.next_day,
                month: e.next_month,
                year: e.next_year,
            },
            enabled: e.enabled != 0,
            action: e.action,
            argument: e.argument as i16,
            strict: e.strict != 0,
        }
    }
}

/// A condition whose value changed: Zone::SpawnConditionChanged is called with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConditionChange {
    pub cond: SpawnCondition,
    pub old_value: i16,
}

/// What SetCondition asks the server to do besides the in-memory change.
#[derive(Clone)]
pub enum CondEffect {
    /// SpawnConditionValuesRepository::ReplaceOne(zone, instance, id, value)
    SaveValue(String, u32, u16, i16),
    /// Zone::SpawnConditionChanged
    Changed(ConditionChange),
    /// ServerOP_SpawnCondition to world (zone id looked up by the caller)
    ToWorld(String, u32, u16, i16),
    /// SpawnEventsRepository::UpdateOne for this event
    SaveEvent(SpawnEvent),
}

/// SpawnConditionManager
pub struct SpawnConditionManager {
    pub spawn_conditions: BTreeMap<u16, SpawnCondition>,
    pub spawn_events: Vec<SpawnEvent>,
    /// 1 EQ minute
    pub minute_timer: Timer,
    pub next_event: TimeOfDay_Struct,
}

impl Default for SpawnConditionManager {
    fn default() -> Self {
        SpawnConditionManager {
            spawn_conditions: BTreeMap::new(),
            spawn_events: vec![],
            minute_timer: Timer::new(3000),
            next_event: crate::pod::zeroed(),
        }
    }
}

impl SpawnConditionManager {
    /// SpawnConditionManager::Check
    pub fn check(&self, condition: u16, min_value: i16) -> bool {
        self.spawn_conditions
            .get(&condition)
            .is_some_and(|c| c.value >= min_value)
    }

    /// GetCondition for this zone (the remote case is a query, done by the caller).
    pub fn get_local(&self, condition: u16) -> i16 {
        self.spawn_conditions.get(&condition).map_or(0, |c| c.value)
    }

    /// FindNearestEvent
    pub fn find_nearest_event(&mut self) {
        self.next_event.year = 0xFF_FFFF;
        for e in &self.spawn_events {
            if e.enabled && is_time_before(&self.next_event, &e.next) {
                self.next_event = e.next;
            }
        }
    }

    /// SetCondition(zone, instance, id, value, world_update). `here` is (short name, instance)
    /// of this zone. The effects are returned in the C++ order.
    pub fn set_condition(
        &mut self,
        here: (&str, u32),
        zone_short: &str,
        instance_id: u32,
        condition_id: u16,
        new_value: i16,
        world_update: bool,
    ) -> Vec<CondEffect> {
        let local = zone_short.eq_ignore_ascii_case(here.0) && instance_id == here.1;
        if world_update || local {
            let Some(cond) = self.spawn_conditions.get_mut(&condition_id) else {
                return vec![];
            };
            if cond.value == new_value {
                return vec![];
            }
            let old_value = cond.value;
            cond.value = new_value;
            let c = *cond;
            let mut v = vec![];
            if !world_update {
                v.push(CondEffect::SaveValue(
                    zone_short.to_string(),
                    instance_id,
                    condition_id,
                    new_value,
                ));
            }
            v.push(CondEffect::Changed(ConditionChange { cond: c, old_value }));
            return v;
        }
        vec![
            CondEffect::SaveValue(zone_short.to_string(), instance_id, condition_id, new_value),
            CondEffect::ToWorld(zone_short.to_string(), instance_id, condition_id, new_value),
        ]
    }

    /// ExecEvent: the new value for the event's condition, or None (no condition, a failed
    /// strict check, a bad action). Kept C++ bug: ActionDivide by 0 is integer division by zero
    /// in the C++ (a crash); here it leaves the value unchanged (Fixed vs C++).
    pub fn exec_value(&self, e: &SpawnEvent, tod: &TimeOfDay_Struct) -> Option<(u16, i16)> {
        let cond = self.spawn_conditions.get(&e.condition_id)?;
        if e.strict
            && (e.next.hour != tod.hour
                || e.next.day != tod.day
                || e.next.month != tod.month
                || e.next.year != tod.year)
        {
            return None;
        }
        let v = cond.value;
        let a = e.argument;
        let nv = match e.action {
            0 => a,
            1 => v.wrapping_add(a),
            2 => v.wrapping_sub(a),
            3 => v.wrapping_mul(a),
            4 => v.checked_div(a).unwrap_or(v),
            _ => return None,
        };
        Some((cond.condition_id, nv))
    }

    /// ExecEvent(e, send_update = false): the value change made while loading.
    fn exec_quiet(&mut self, i: usize, tod: &TimeOfDay_Struct) {
        let e = self.spawn_events[i];
        if let Some((id, nv)) = self.exec_value(&e, tod)
            && let Some(c) = self.spawn_conditions.get_mut(&id)
        {
            c.value = nv;
        }
    }

    /// The part of LoadSpawnConditions after the three queries: conditions, stored values,
    /// events (period 0 refused), the catch-up of events that fired while the zone was down.
    /// Returns the effects (condition saves/changes, event saves) in C++ order.
    pub fn load(
        &mut self,
        here: (&str, u32),
        conditions: &[(u32, i32, u8)],
        values: &[(u32, u8)],
        events: &[SpawnEvents],
        tod: &TimeOfDay_Struct,
    ) -> Vec<CondEffect> {
        self.spawn_conditions.clear();
        for &(id, value, onchange) in conditions {
            let c = SpawnCondition {
                condition_id: id as u16,
                value: value as i16,
                on_change: onchange,
            };
            self.spawn_conditions.insert(c.condition_id, c);
        }
        for &(id, value) in values {
            if let Some(c) = self.spawn_conditions.get_mut(&(id as u16)) {
                c.value = value as i16;
            }
        }
        // Kept C++ behavior: events are appended, the old list is not cleared (a Repop
        // reloads the conditions and adds the zone's events a second time).
        for e in events {
            let ev = SpawnEvent::from_row(e);
            if ev.period == 0 {
                crate::log!(
                    Error,
                    "Refusing to load spawn event #[{}] because it has a period of 0",
                    ev.id
                );
                continue;
            }
            self.spawn_events.push(ev);
        }
        let mut out = vec![];
        for i in 0..self.spawn_events.len() {
            let e = self.spawn_events[i];
            let is_strict = e.strict
                && e.next.hour == tod.hour
                && e.next.day == tod.day
                && e.next.month == tod.month
                && e.next.year == tod.year;
            if !e.enabled || !is_strict {
                // spawn_conditions[e.condition_id] inserts a default condition when missing
                let v = self
                    .spawn_conditions
                    .entry(e.condition_id)
                    .or_default()
                    .value;
                out.extend(self.set_condition(here, here.0, here.1, e.condition_id, v, false));
            }
            if !e.enabled {
                continue;
            }
            let n = e.next;
            if n.year == 0 && n.month == 0 && n.day == 0 && n.hour == 0 && n.minute == 0 {
                let ev = &mut self.spawn_events[i];
                ev.next = *tod;
                add_minutes(ev.period, &mut ev.next);
                out.push(CondEffect::SaveEvent(*ev));
                continue;
            }
            let mut ran = false;
            while is_time_before(tod, &self.spawn_events[i].next) {
                if !e.strict || is_strict {
                    self.exec_quiet(i, tod);
                }
                let p = self.spawn_events[i].period;
                add_minutes(p, &mut self.spawn_events[i].next);
                ran = true;
            }
            if ran {
                out.push(CondEffect::SaveEvent(self.spawn_events[i]));
            }
        }
        self.find_nearest_event();
        out
    }

    /// SpawnConditionManager::Process (on the 3 s EQ-minute timer). `spawn_event_min` is
    /// RuleI(Zone, SpawnEventMin).
    pub fn process(
        &mut self,
        here: (&str, u32),
        tod: &TimeOfDay_Struct,
        spawn_event_min: i32,
    ) -> Vec<CondEffect> {
        let mut out = vec![];
        if self.spawn_events.is_empty() || !self.minute_timer.check() {
            return out;
        }
        if is_time_before(&self.next_event, tod) {
            return out;
        }
        for i in 0..self.spawn_events.len() {
            let ev = self.spawn_events[i];
            if !ev.enabled || !is_time_before(tod, &ev.next) {
                continue;
            }
            let min = (ev.next.minute as i32 + spawn_event_min) as u8;
            if !ev.strict
                || (tod.minute < min
                    && ev.next.hour == tod.hour
                    && ev.next.day == tod.day
                    && ev.next.month == tod.month
                    && ev.next.year == tod.year)
            {
                // ExecEvent(cevent, true)
                if let Some((id, nv)) = self.exec_value(&ev, tod) {
                    out.extend(self.set_condition(here, here.0, here.1, id, nv, false));
                }
            }
            let p = self.spawn_events[i].period;
            add_minutes(p, &mut self.spawn_events[i].next);
            out.push(CondEffect::SaveEvent(self.spawn_events[i]));
            self.find_nearest_event();
            if is_time_before(&self.next_event, tod) {
                return out;
            }
        }
        out
    }
}

/// Spawn2::SpawnConditionChanged: what the spawn point does when its condition crosses its
/// threshold. The caller performs it (it needs the entity list and the database).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CondAction {
    None,
    /// depop the NPC (if any), Reset()
    DepopReset,
    /// depop the NPC (if any), Repop()
    DepopRepop,
    /// depop the NPC (if any); when enabled, Repop if no respawn time is left
    DepopRepopIfReady(bool),
    /// SignalNPC(id): EVENT_SIGNAL of the spawn point's NPC
    Signal(u8),
}

pub fn condition_action(s: &Spawn2, c: &SpawnCondition, old_value: i16) -> CondAction {
    if s.condition_id != c.condition_id {
        return CondAction::None;
    }
    let old_state = old_value >= s.condition_min_value;
    let new_state = c.value >= s.condition_min_value;
    if old_state == new_state {
        return CondAction::None;
    }
    match c.on_change {
        ON_CHANGE_NOTHING => CondAction::None,
        ON_CHANGE_DEPOP => CondAction::DepopReset,
        ON_CHANGE_REPOP => CondAction::DepopRepop,
        ON_CHANGE_REPOP_IF_READY => CondAction::DepopRepopIfReady(new_state),
        x if x < ON_CHANGE_SIGNAL_MIN => CondAction::None,
        x => CondAction::Signal(x - ON_CHANGE_SIGNAL_MIN),
    }
}

/// PopulateZoneSpawnList's respawn_times read: ms left per spawn id (0 = expired). `start` is a bigint column: a
/// start too far ahead wraps in the milliseconds, as the C++ does (its uint32), and must not stop the zone.
pub fn spawn_times(rows: &[(i32, i64, i32)], now: i64) -> BTreeMap<u32, u32> {
    let mut m = BTreeMap::new();
    for &(id, start, duration) in rows {
        let start = start.max(0);
        let duration = duration.max(0) as i64;
        let expires = start.saturating_add(duration);
        let v = if expires <= now {
            0
        } else {
            (expires - now).wrapping_mul(1000) as u32
        };
        m.insert(id as u32, v);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::Scripted;

    fn tod(year: u32, month: u8, day: u8, hour: u8, minute: u8) -> TimeOfDay_Struct {
        TimeOfDay_Struct {
            hour,
            minute,
            day,
            month,
            year,
        }
    }

    fn sp(respawn: u32, variance: u32, timeleft: u32, r: &mut Scripted) -> Spawn2 {
        Spawn2::new(
            1, 2, [0.0; 4], respawn, variance, timeleft, 0, false, 0, 0, true, 0, r,
        )
    }

    #[test]
    fn reset_timer_variance_is_uint32_math() {
        crate::timer::set_for_test(1000);
        let mut r = Scripted::new(&[]);
        let s = sp(10, 0, 5000, &mut r);
        assert!(r.calls.is_empty(), "a stored time left rolls nothing");
        assert_eq!(s.timer.duration(), 5000);
        assert_eq!(s.reset_timer(&mut r), 10_000);
        let s = sp(10, 4, 5000, &mut r);
        let mut r = Scripted::new(&[9000.0]);
        assert_eq!(s.reset_timer(&mut r), 9000);
        assert_eq!(r.calls, vec![("int", 8000.0, 12000.0, 9000.0)]);
        // a variance bigger than the respawn time wraps below 0: the C++ passes the uint32
        // difference as an int, so the range is negative, and the floor is 100
        let s = sp(1, 10, 5000, &mut r);
        let mut r = Scripted::new(&[-4000.0]);
        assert_eq!(s.reset_timer(&mut r), 100.max((-4000i32) as u32));
        assert_eq!(r.calls[0].1, -4000.0);
        // timeleft 0: start(resetTimer) then Trigger (fires on the next check)
        let mut r = Scripted::new(&[]);
        let mut s = sp(10, 0, 0, &mut r);
        crate::timer::set_for_test(1001);
        assert!(s.timer.check());
        let s = sp(10, 0, 0xFFFF_FFFF, &mut r);
        assert!(!s.timer.enabled());
    }

    #[test]
    fn conditions_and_events() {
        let mut m = SpawnConditionManager::default();
        let here = ("qeynos", 0);
        let ev = SpawnEvents {
            id: 3,
            zone: "qeynos".into(),
            cond_id: 1,
            period: 60,
            next_hour: 9,
            next_day: 1,
            next_month: 1,
            next_year: 3100,
            enabled: 1,
            action: 1,
            argument: 2,
            ..SpawnEvents::default()
        };
        // stored value 5 replaces the default 0; the event (not strict) resets it to the
        // condition's value first (a no-op: already 5), then catches up 2 periods (+2 each)
        let now = tod(3100, 1, 1, 10, 30);
        let fx = m.load(
            here,
            &[(1, 0, ON_CHANGE_DEPOP)],
            &[(1, 5)],
            std::slice::from_ref(&ev),
            &now,
        );
        assert_eq!(m.spawn_conditions[&1].value, 9);
        assert!(matches!(fx.last(), Some(CondEffect::SaveEvent(e)) if e.next.hour == 11));
        assert_eq!(m.next_event.hour, 11);
        assert!(m.check(1, 9) && !m.check(1, 10) && !m.check(2, 0));
        // a local change saves the value and notifies the spawn points
        let fx = m.set_condition(here, "QEYNOS", 0, 1, 1, false);
        assert_eq!(fx.len(), 2);
        let CondEffect::Changed(ch) = fx[1] else {
            panic!()
        };
        assert_eq!((ch.old_value, ch.cond.value), (9, 1));
        // another zone's condition goes to the database and world
        let fx = m.set_condition(here, "freport", 0, 1, 1, false);
        assert!(matches!(fx[1], CondEffect::ToWorld(..)));
        // ActionDivide by zero keeps the value (the C++ divides by zero)
        let mut e = SpawnEvent::from_row(&ev);
        e.action = 4;
        e.argument = 0;
        assert_eq!(m.exec_value(&e, &now), Some((1, 1)));
    }

    #[test]
    fn spawn_condition_change_actions() {
        let mut r = Scripted::new(&[]);
        let mut s = sp(10, 0, 1, &mut r);
        s.condition_id = 4;
        s.condition_min_value = 2;
        let c = |value, on_change| SpawnCondition {
            condition_id: 4,
            value,
            on_change,
        };
        assert_eq!(
            condition_action(&s, &c(3, ON_CHANGE_DEPOP), 2),
            CondAction::None
        );
        assert_eq!(
            condition_action(&s, &c(1, ON_CHANGE_DEPOP), 2),
            CondAction::DepopReset
        );
        assert_eq!(
            condition_action(&s, &c(2, ON_CHANGE_REPOP), 0),
            CondAction::DepopRepop
        );
        assert_eq!(
            condition_action(&s, &c(2, ON_CHANGE_REPOP_IF_READY), 0),
            CondAction::DepopRepopIfReady(true)
        );
        assert_eq!(condition_action(&s, &c(2, 12), 0), CondAction::Signal(2));
        assert_eq!(condition_action(&s, &c(2, 5), 0), CondAction::None);
    }

    #[test]
    fn respawn_times_left() {
        let m = spawn_times(&[(1, 100, 50), (2, 100, 10), (3, -5, 200)], 120);
        assert_eq!((m[&1], m[&2], m[&3]), (30_000, 0, 80_000));
        // a start no clock reaches does not stop the zone
        let m = spawn_times(&[(1, i64::MAX, i32::MAX), (2, i64::MAX / 2, 1)], 120);
        assert_eq!(m.len(), 2);
    }
}
