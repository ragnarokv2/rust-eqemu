//! common/timer.cpp: millisecond timers on a process-wide clock that advances once per loop
//! (Timer::SetCurrentTime), so every timer checked in one frame sees the same time.

use std::cell::Cell;
use std::time::Instant;

// Per thread: rust-zone runs on one current_thread runtime, and each #[tokio::test] zone (its own
// thread) keeps its own clock instead of moving the others' back and forth.
// u64 so a time stored for later never wraps (u32 ms does after 49.7 days). `Timer` and the packets keep the C++
// u32; anything that stores an absolute time and compares it with `<` / `>` takes `current_time64`.
thread_local!(static CURRENT: Cell<u64> = const { Cell::new(0) });

/// Timer::SetCurrentTime: elapsed ms since `start` (the C++ starts at 0 on the first call).
pub fn set_current_time(start: Instant) -> u32 {
    CURRENT.set(start.elapsed().as_millis() as u64);
    current_time()
}

/// Timer::GetCurrentTime
pub fn current_time() -> u32 {
    CURRENT.get() as u32
}

/// The same clock unwrapped: for a deadline that is kept and compared.
pub fn current_time64() -> u64 {
    CURRENT.get()
}

#[cfg(test)]
pub fn set_for_test(t: u32) {
    set_for_test64(u64::from(t));
}

#[cfg(test)]
pub fn set_for_test64(t: u64) {
    CURRENT.set(t);
}

#[derive(Clone, Debug)]
pub struct Timer {
    timer_time: u32,
    start_time: u32,
    set_at_trigger: u32,
    accurate: bool,
    enabled: bool,
}

impl Timer {
    /// Timer(in_timer_time, iUseAcurateTiming): enabled unless the time is 0.
    pub fn new(ms: u32) -> Timer {
        Timer {
            timer_time: ms,
            start_time: current_time(),
            set_at_trigger: ms,
            accurate: false,
            enabled: ms != 0,
        }
    }

    pub fn new_accurate(ms: u32) -> Timer {
        Timer {
            accurate: true,
            ..Timer::new(ms)
        }
    }

    /// Timer(): disabled, time 0.
    pub fn disabled() -> Timer {
        Timer {
            enabled: false,
            ..Timer::new(0)
        }
    }

    /// The timer disabled, its clock and time as they were made.
    pub fn off(mut self) -> Timer {
        self.enabled = false;
        self
    }

    /// Check(true)
    pub fn check(&mut self) -> bool {
        self.check_reset(true)
    }

    pub fn check_reset(&mut self, reset: bool) -> bool {
        let now = current_time();
        if self.enabled && now.wrapping_sub(self.start_time) > self.timer_time {
            if reset {
                if self.accurate {
                    self.start_time = self.start_time.wrapping_add(self.timer_time);
                } else {
                    self.start_time = now;
                }
                self.timer_time = self.set_at_trigger;
            }
            return true;
        }
        false
    }

    pub fn disable(&mut self) {
        self.enabled = false;
    }

    /// Enable: on again, the clock not restarted
    pub fn enable(&mut self) {
        self.enabled = true;
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// `Enabled() && !Check(false)`: running and not yet up (the C++ test of a timer that holds an attack back)
    pub fn waiting(&mut self) -> bool {
        self.enabled && !self.check_reset(false)
    }

    /// Start(set_timer_time = 0, ChangeResetTimer = true)
    pub fn start(&mut self, ms: u32) {
        self.start_change(ms, true)
    }

    pub fn start_change(&mut self, ms: u32, change_reset_timer: bool) {
        self.start_time = current_time();
        self.enabled = true;
        if ms != 0 {
            self.timer_time = ms;
            if change_reset_timer {
                self.set_at_trigger = ms;
            }
        }
    }

    /// SetTimer: change the time without restarting (restarts only when disabled).
    pub fn set_timer(&mut self, ms: u32) {
        if !self.enabled {
            self.start_time = current_time();
            self.enabled = true;
        }
        if ms != 0 {
            self.timer_time = ms;
            self.set_at_trigger = ms;
        }
    }

    /// `Timer::SetAtTrigger(trigger, iEnableIfDisabled, ChangeTimerTime)` (timer.cpp:147): the interval of the rounds
    /// after the next one; a disabled timer is enabled when asked to, without restarting its clock (a timer that is
    /// switched on has run since it was started, so it is due at once when its time is up); the time of the current
    /// round changes only when asked to.
    pub fn set_trigger(&mut self, trigger: u32, enable_if_disabled: bool, change_timer_time: bool) {
        self.set_at_trigger = trigger;
        if !self.enabled && enable_if_disabled {
            self.enabled = true;
        }
        if change_timer_time {
            self.timer_time = trigger;
        }
    }

    /// Set the interval for the next round and initialize a disabled attack timer.
    pub(crate) fn set_attack_delay(&mut self, ms: u32) {
        if self.enabled {
            self.set_at_trigger = ms;
        } else {
            self.start(ms);
        }
    }

    /// The interval set for the rounds after the next one (what `SetAtTrigger` was given); a test's "the delay"
    #[cfg(test)]
    pub(crate) fn at_trigger(&self) -> u32 {
        self.set_at_trigger
    }

    pub fn duration(&self) -> u32 {
        self.timer_time
    }

    pub fn remaining(&self) -> u32 {
        let now = current_time();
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

    /// Trigger: fire on the next Check.
    pub fn trigger(&mut self) {
        self.enabled = true;
        self.timer_time = self.set_at_trigger;
        self.start_time = current_time().wrapping_sub(self.timer_time).wrapping_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_fires_after_strictly_more_than_the_time() {
        set_for_test(1000);
        let mut t = Timer::new(100);
        set_for_test(1100);
        assert!(!t.check());
        set_for_test(1101);
        assert!(t.check());
        assert!(!t.check());
        assert_eq!(t.remaining(), 100);
        t.disable();
        assert_eq!(t.remaining(), u32::MAX);
        assert!(!Timer::new(0).enabled());
        t.trigger();
        assert!(t.check());
    }

    /// `Enabled() && !Check(false)` leaves the timer as it is: a timer that is up stays up for the `Check()` that follows
    #[test]
    fn waiting_does_not_restart_the_timer() {
        set_for_test(1000);
        let mut t = Timer::new(100);
        assert!(t.waiting());
        set_for_test(1101);
        assert!(!t.waiting());
        assert!(!t.waiting(), "not restarted by being asked");
        assert!(t.check(), "still up");
        assert!(t.waiting(), "now Check() started it again");
        t.disable();
        assert!(!t.waiting(), "a disabled timer holds nothing back");
    }
}
