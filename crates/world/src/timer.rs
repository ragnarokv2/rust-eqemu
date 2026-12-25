//! common/timer.cpp: millisecond timers on a process clock (Timer::SetCurrentTime starts at 0).

use eq_clock::Instant;
use std::sync::OnceLock;

/// Timer::GetCurrentTime: ms since the first call (the C++ sets current_time to 0 on the first
/// SetCurrentTime and counts from there; it wraps at u32 like this).
pub fn now_ms() -> u32 {
    static START: OnceLock<Instant> = OnceLock::new();
    START
        .get_or_init(eq_clock::Instant::now)
        .elapsed()
        .as_millis() as u32
}

#[derive(Clone, Debug)]
pub struct Timer {
    timer_time: u32,
    start_time: u32,
    set_at_trigger: u32,
    enabled: bool,
}

impl Timer {
    /// Timer(t): enabled unless t is 0.
    pub fn new(t: u32) -> Self {
        Timer {
            timer_time: t,
            start_time: now_ms(),
            set_at_trigger: t,
            enabled: t != 0,
        }
    }

    pub fn disabled(t: u32) -> Self {
        let mut x = Self::new(t);
        x.enabled = false;
        x
    }

    pub fn check(&mut self) -> bool {
        self.check_at(true, now_ms())
    }

    pub fn check_no_reset(&mut self) -> bool {
        self.check_at(false, now_ms())
    }

    pub fn check_at(&mut self, reset: bool, now: u32) -> bool {
        if self.enabled && now.wrapping_sub(self.start_time) > self.timer_time {
            if reset {
                self.start_time = now;
                self.timer_time = self.set_at_trigger;
            }
            return true;
        }
        false
    }

    pub fn disable(&mut self) {
        self.enabled = false;
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Start(t, true)
    pub fn start(&mut self, t: u32) {
        self.start_time = now_ms();
        self.enabled = true;
        if t != 0 {
            self.timer_time = t;
            self.set_at_trigger = t;
        }
    }

    pub fn restart(&mut self) {
        self.start(0);
    }

    pub fn set_timer(&mut self, t: u32) {
        if !self.enabled {
            self.start_time = now_ms();
            self.enabled = true;
        }
        if t != 0 {
            self.timer_time = t;
            self.set_at_trigger = t;
        }
    }

    /// SetAtTrigger(t) with the defaults (iEnableIfDisabled = false, ChangeTimerTime = false)
    pub fn set_at_trigger(&mut self, t: u32) {
        self.set_at_trigger = t;
    }

    pub fn remaining(&self) -> u32 {
        let now = now_ms();
        if !self.enabled {
            return u32::MAX;
        }
        if now.wrapping_sub(self.start_time) > self.timer_time {
            0
        } else {
            self.start_time
                .wrapping_add(self.timer_time)
                .wrapping_sub(now)
        }
    }

    pub fn trigger(&mut self) {
        self.enabled = true;
        self.timer_time = self.set_at_trigger;
        self.start_time = now_ms().wrapping_sub(self.timer_time).wrapping_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_semantics() {
        let mut t = Timer::new(100);
        let s = t.start_time;
        assert!(!t.check_at(true, s + 100)); // strictly greater
        assert!(t.check_at(true, s + 101));
        assert!(!t.check_at(true, s + 150));
        t.disable();
        assert!(!t.check_at(true, s + 1000));
        assert_eq!(t.remaining(), u32::MAX);
        let mut z = Timer::new(0);
        assert!(!z.enabled());
        z.trigger();
        assert!(z.check());
    }
}
