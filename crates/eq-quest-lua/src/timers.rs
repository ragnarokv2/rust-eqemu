//! Quest timers.

use super::*;

impl Inner {
    // ---- timers (QuestManager::settimerMS / stoptimer / Process) -----------------------------------------

    fn current_timer_owner(&self) -> Option<TimerOwner> {
        let st = self.st.borrow();
        let r = st.running.last()?;
        if !r.encounter.is_empty() {
            Some(TimerOwner::Encounter(r.encounter.clone()))
        } else {
            r.owner.map(TimerOwner::Mob)
        }
    }

    /// `eq.set_timer(name, ms[, mob])`: a timer with the same owner and name is restarted.
    pub(crate) fn set_timer(&self, name: &str, ms: u32, owner: Option<TimerOwner>) {
        let Some(owner) = owner.or_else(|| self.current_timer_owner()) else {
            return;
        };
        let now = self.host.now_ms();
        {
            let mut st = self.st.borrow_mut();
            if let Some(t) = st
                .timers
                .iter_mut()
                .find(|t| t.owner == owner && t.name == name)
            {
                // `e.Timer_.Start(milliseconds, false)`: this run lasts `ms`, the period after it stays what it was
                t.current = ms as u64;
                t.next = now + ms as u64;
            } else {
                st.next_serial += 1;
                let serial = st.next_serial;
                st.timers.push(QTimer {
                    serial,
                    owner: owner.clone(),
                    name: name.to_string(),
                    interval: ms as u64,
                    current: ms as u64,
                    next: now + ms as u64,
                });
            }
        }
        self.timer_event(&owner, Event::TimerStart, format!("{name} {ms}"));
    }

    /// EVENT_TIMER_START / _PAUSE / _RESUME / _STOP: the owner's own script hears of its timers
    /// shortcut: a handler that sets a timer from its own timer event more than 8 deep is not run (the C++ has no limit)
    fn timer_event(&self, owner: &TimerOwner, event: Event, data: String) {
        let m = match owner {
            TimerOwner::Mob(m) => m,
            TimerOwner::Zone => {
                // shortcut: the depth limit below is not applied to a zone's timer events
                self.event_zone(event, &data, 0, &ZoneArgs::default());
                return;
            }
            TimerOwner::Encounter(_) => return,
        };
        thread_local! {
            static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        if DEPTH.with(|d| d.get()) >= 8 {
            return;
        }
        struct Leave;
        impl Drop for Leave {
            fn drop(&mut self) {
                DEPTH.with(|d| d.set(d.get() - 1));
            }
        }
        DEPTH.with(|d| d.set(d.get() + 1));
        let _leave = Leave;
        match m.kind {
            EntKind::Npc => {
                self.event_npc_all(&NpcArgs {
                    event,
                    npc: m.id,
                    init: None,
                    data: &data,
                    extra_data: 0,
                    extra_pointers: &[],
                    trade: None,
                });
            }
            EntKind::Client => {
                self.event_player_all(event, m.id, &data);
            }
            _ => {}
        }
    }

    /// EVENT_ENTITY_VARIABLE_SET / UPDATE / DELETE of a mob's own script (`Mob::SetEntityVariable` and
    /// `DeleteEntityVariable` raise them before the change is made)
    pub(crate) fn entity_variable_event(&self, who: EntRef, event: Event, parts: &[&str]) {
        thread_local! {
            static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        // shortcut: a handler that sets its own variable more than 8 deep is not run (the C++ has no limit)
        if DEPTH.with(|d| d.get()) >= 8 {
            return;
        }
        struct Leave;
        impl Drop for Leave {
            fn drop(&mut self) {
                DEPTH.with(|d| d.set(d.get() - 1));
            }
        }
        DEPTH.with(|d| d.set(d.get() + 1));
        let _leave = Leave;
        let data = parts.join("\0");
        match who.kind {
            EntKind::Npc => {
                self.event_npc_all(&NpcArgs {
                    event,
                    npc: who.id,
                    init: None,
                    data: &data,
                    extra_data: 0,
                    extra_pointers: &[],
                    trade: None,
                });
            }
            EntKind::Client => {
                self.event_player_all(event, who.id, &data);
            }
            _ => {}
        }
    }

    /// `Zone::SetTimer(name, ms)`: nothing happens when the zone already has that timer
    pub(crate) fn zone_set_timer(&self, name: &str, ms: u32) {
        if self.timer_of(name, TimerOwner::Zone).is_some() {
            return;
        }
        self.set_timer(name, ms, Some(TimerOwner::Zone));
    }

    /// QuestManager::pausetimer
    pub(crate) fn pause_timer(&self, name: &str, owner: Option<TimerOwner>) {
        let Some(owner) = owner.or_else(|| self.current_timer_owner()) else {
            return;
        };
        let now = self.host.now_ms();
        let left = {
            let mut st = self.st.borrow_mut();
            if st.timers.is_empty() || st.paused.iter().any(|p| p.0 == owner && p.1 == name) {
                return;
            }
            let mut left = 0;
            if let Some(i) = st
                .timers
                .iter()
                .position(|t| t.owner == owner && t.name == name)
            {
                left = st.timers.remove(i).next.saturating_sub(now);
            }
            st.paused.push((owner.clone(), name.to_string(), left));
            left
        };
        self.timer_event(&owner, Event::TimerPause, format!("{name} {left}"));
    }

    /// QuestManager::resumetimer
    pub(crate) fn resume_timer(&self, name: &str, owner: Option<TimerOwner>) {
        let Some(owner) = owner.or_else(|| self.current_timer_owner()) else {
            return;
        };
        let now = self.host.now_ms();
        let ms = {
            let mut st = self.st.borrow_mut();
            let Some(i) = st.paused.iter().position(|p| p.0 == owner && p.1 == name) else {
                return;
            };
            let ms = st.paused.remove(i).2;
            if ms == 0 {
                return;
            }
            if let Some(t) = st
                .timers
                .iter_mut()
                .find(|t| t.owner == owner && t.name == name)
            {
                t.interval = ms;
                t.current = ms;
                t.next = now + ms;
            } else {
                st.next_serial += 1;
                let serial = st.next_serial;
                st.timers.push(QTimer {
                    serial,
                    owner: owner.clone(),
                    name: name.to_string(),
                    interval: ms,
                    current: ms,
                    next: now + ms,
                });
            }
            ms
        };
        self.timer_event(&owner, Event::TimerResume, format!("{name} {ms}"));
    }

    pub(crate) fn is_paused_timer(&self, name: &str, owner: Option<TimerOwner>) -> bool {
        let Some(owner) = owner.or_else(|| self.current_timer_owner()) else {
            return false;
        };
        self.st
            .borrow()
            .paused
            .iter()
            .any(|p| p.0 == owner && p.1 == name)
    }

    /// `Mob:HasTimer`, `GetRemainingTimeMS`, `GetTimerDurationMS`: the running timer of that mob and name
    pub(crate) fn timer_of(&self, name: &str, owner: TimerOwner) -> Option<(u64, u64)> {
        let now = self.host.now_ms();
        self.st
            .borrow()
            .timers
            .iter()
            .find(|t| t.owner == owner && t.name == name)
            .map(|t| (t.next.saturating_sub(now), t.current))
    }

    /// `Mob:GetTimers` (the names of its running timers) and `GetPausedTimers`
    pub(crate) fn timer_names(&self, owner: &TimerOwner, paused: bool) -> Vec<String> {
        let st = self.st.borrow();
        if paused {
            st.paused
                .iter()
                .filter(|p| &p.0 == owner)
                .map(|p| p.1.clone())
                .collect()
        } else {
            st.timers
                .iter()
                .filter(|t| &t.owner == owner)
                .map(|t| t.name.clone())
                .collect()
        }
    }

    /// `Mob:StopAllTimers`: each running timer of the mob is stopped with its EVENT_TIMER_STOP first
    pub(crate) fn stop_all_timers(&self, owner: TimerOwner) {
        for name in self.timer_names(&owner, false) {
            self.timer_event(&owner, Event::TimerStop, name.clone());
            self.st
                .borrow_mut()
                .timers
                .retain(|t| !(t.owner == owner && t.name == name));
        }
    }

    pub(crate) fn stop_timer(&self, name: &str, owner: Option<TimerOwner>) {
        let Some(owner) = owner.or_else(|| self.current_timer_owner()) else {
            return;
        };
        // the event goes out before the timer does, and only for a timer that exists
        let exists = self
            .st
            .borrow()
            .timers
            .iter()
            .any(|t| t.owner == owner && t.name == name);
        if exists {
            self.timer_event(&owner, Event::TimerStop, name.to_string());
        }
        self.st
            .borrow_mut()
            .timers
            .retain(|t| !(t.owner == owner && t.name == name));
    }

    /// Upstream restarts the scan from the start of the list after every fired timer (a script may have
    /// changed the list); each timer fires at most once per call here so a 0 ms timer cannot spin.
    pub(super) fn process_timers(&self) {
        let now = self.host.now_ms();
        let mut fired: Vec<u64> = Vec::new();
        loop {
            let due = {
                let mut st = self.st.borrow_mut();
                match st
                    .timers
                    .iter_mut()
                    .find(|t| t.next <= now && !fired.contains(&t.serial))
                {
                    Some(t) => {
                        // Timer::Check: the run after a firing lasts `set_at_trigger`
                        t.current = t.interval;
                        t.next = now + t.interval;
                        fired.push(t.serial);
                        Some((t.owner.clone(), t.name.clone()))
                    }
                    None => None,
                }
            };
            let Some((owner, name)) = due else { break };
            match owner {
                TimerOwner::Encounter(enc) => {
                    self.event_encounter(Event::Timer, &enc, &name, None);
                }
                TimerOwner::Zone => {
                    self.event_zone(Event::Timer, &name, 0, &ZoneArgs::default());
                }
                TimerOwner::Mob(m) if m.kind == EntKind::Client => {
                    self.event_player_all(Event::Timer, m.id, &name);
                }
                TimerOwner::Mob(m) => {
                    let a = NpcArgs {
                        event: Event::Timer,
                        npc: m.id,
                        init: None,
                        data: &name,
                        extra_data: 0,
                        extra_pointers: &[],
                        trade: None,
                    };
                    self.event_npc_all(&a);
                }
            }
        }
    }
}
