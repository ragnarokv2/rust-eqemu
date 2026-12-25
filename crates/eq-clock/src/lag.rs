//! A fast run on a machine that cannot keep up gives false results: timers fire late, so fights and
//! recasts take longer in game time. The game loop reports its steps here and the run can be failed.

use crate::Instant;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The zone steps every 32 ms; a mean step of twice that makes a 2 second timer about 1.5% late.
const MEAN_STEP: Duration = Duration::from_millis(64);
/// The window the mean is taken over, in wall time.
const WINDOW: Duration = Duration::from_secs(2);

static LAGGED: AtomicBool = AtomicBool::new(false);

/// Whether any loop of this process fell behind in a fast run since the last call.
pub fn take_lagged() -> bool {
    LAGGED.swap(false, Ordering::Relaxed)
}

#[derive(Default)]
pub struct Lag {
    window: Option<(Instant, u32)>,
}

impl Lag {
    /// One step of the loop; `busy` when somebody is there to notice. Returns the mean step of a window
    /// that was too slow. Does nothing at speed 1.
    pub fn step(&mut self, busy: bool) -> Option<Duration> {
        if crate::speed() == 1 {
            return None;
        }
        self.step_at(Instant::now(), busy, WINDOW * crate::speed())
    }

    fn step_at(&mut self, now: Instant, busy: bool, window: Duration) -> Option<Duration> {
        if !busy {
            self.window = None;
            return None;
        }
        let Some((start, steps)) = &mut self.window else {
            self.window = Some((now, 0));
            return None;
        };
        *steps += 1;
        let elapsed = now.saturating_duration_since(*start);
        if elapsed < window {
            return None;
        }
        let mean = elapsed / *steps;
        self.window = Some((now, 0));
        (mean > MEAN_STEP).then(|| {
            LAGGED.store(true, Ordering::Relaxed);
            mean
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(step_ms: u64, busy: bool) -> Option<Duration> {
        let (mut lag, window) = (Lag::default(), Duration::from_secs(1));
        let mut now = Instant::now();
        (0..100).find_map(|_| {
            now += Duration::from_millis(step_ms);
            lag.step_at(now, busy, window)
        })
    }

    #[test]
    fn only_a_slow_busy_loop_is_late() {
        assert_eq!(run(40, true), None);
        assert_eq!(run(100, false), None);
        assert!(run(100, true).is_some_and(|mean| mean >= Duration::from_millis(100)));
    }
}
