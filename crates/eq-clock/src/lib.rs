//! The clock of the servers and the bots. A normal build is the system clock. A `fast` test build runs
//! it `EQ_CLOCK=<speed>@<anchor, unix seconds>` times faster (docs/adr/0005-test-clock.md).
//!
//! [`Instant`], [`system_now`], [`sleep`] and friends are game time. [`real`] is the wall clock, for the
//! network, database and lock limits, log stamps and measurements. clippy.toml refuses the std and tokio
//! calls everywhere else.
#![allow(clippy::disallowed_methods)] // the one place that reads the system clock

use std::borrow::Cow;
use std::future::Future;
use std::ops::{Add, AddAssign, Sub, SubAssign};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

mod lag;
mod rate;

pub use lag::{Lag, take_lagged};
pub use rate::{speed, sql_now, sql_unix_time};

/// A point in game time: `std::time::Instant` whose differences count [`speed`] times.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instant(std::time::Instant);

impl Instant {
    #[inline]
    pub fn now() -> Self {
        Self(std::time::Instant::now())
    }
    #[inline]
    pub fn elapsed(&self) -> Duration {
        rate::game(self.0.elapsed())
    }
    #[inline]
    pub fn duration_since(&self, earlier: Self) -> Duration {
        rate::game(self.0.duration_since(earlier.0))
    }
    #[inline]
    pub fn saturating_duration_since(&self, earlier: Self) -> Duration {
        rate::game(self.0.saturating_duration_since(earlier.0))
    }
    #[inline]
    pub fn checked_duration_since(&self, earlier: Self) -> Option<Duration> {
        self.0.checked_duration_since(earlier.0).map(rate::game)
    }
    #[inline]
    pub fn checked_add(&self, d: Duration) -> Option<Self> {
        self.0.checked_add(rate::real(d)).map(Self)
    }
    #[inline]
    pub fn checked_sub(&self, d: Duration) -> Option<Self> {
        self.0.checked_sub(rate::real(d)).map(Self)
    }
}

impl Add<Duration> for Instant {
    type Output = Self;
    #[inline]
    fn add(self, d: Duration) -> Self {
        Self(self.0 + rate::real(d))
    }
}

impl Sub<Duration> for Instant {
    type Output = Self;
    #[inline]
    fn sub(self, d: Duration) -> Self {
        Self(self.0 - rate::real(d))
    }
}

impl Sub for Instant {
    type Output = Duration;
    #[inline]
    fn sub(self, earlier: Self) -> Duration {
        self.duration_since(earlier)
    }
}

impl AddAssign<Duration> for Instant {
    #[inline]
    fn add_assign(&mut self, d: Duration) {
        *self = *self + d;
    }
}

impl SubAssign<Duration> for Instant {
    #[inline]
    fn sub_assign(&mut self, d: Duration) {
        *self = *self - d;
    }
}

/// The game's date. Do not call `.elapsed()` on it (it compares with the wall clock): subtract two of these.
#[inline]
pub fn system_now() -> SystemTime {
    rate::date(SystemTime::now())
}

#[inline]
pub fn sleep(d: Duration) -> tokio::time::Sleep {
    tokio::time::sleep(rate::real(d))
}

#[inline]
pub fn sleep_until(deadline: Instant) -> tokio::time::Sleep {
    tokio::time::sleep_until(deadline.0.into())
}

#[inline]
pub fn timeout<F: Future>(d: Duration, f: F) -> tokio::time::Timeout<F> {
    tokio::time::timeout(rate::real(d), f)
}

#[inline]
pub fn timeout_at<F: Future>(deadline: Instant, f: F) -> tokio::time::Timeout<F> {
    tokio::time::timeout_at(deadline.0.into(), f)
}

/// A tokio interval of `period` game time. Its `tick()` returns wall-clock instants.
#[inline]
pub fn interval(period: Duration) -> tokio::time::Interval {
    tokio::time::interval(rate::real(period))
}

#[inline]
pub fn thread_sleep(d: Duration) {
    std::thread::sleep(rate::real(d));
}

/// The wall clock, never scaled.
pub mod real {
    use std::future::Future;
    use std::time::{Duration, Instant, SystemTime};

    #[inline]
    pub fn now() -> Instant {
        Instant::now()
    }
    #[inline]
    pub fn system_now() -> SystemTime {
        SystemTime::now()
    }
    #[inline]
    pub fn sleep(d: Duration) -> tokio::time::Sleep {
        tokio::time::sleep(d)
    }
    #[inline]
    pub fn sleep_until(deadline: Instant) -> tokio::time::Sleep {
        tokio::time::sleep_until(deadline.into())
    }
    #[inline]
    pub fn timeout<F: Future>(d: Duration, f: F) -> tokio::time::Timeout<F> {
        tokio::time::timeout(d, f)
    }
    #[inline]
    pub fn timeout_at<F: Future>(deadline: Instant, f: F) -> tokio::time::Timeout<F> {
        tokio::time::timeout_at(deadline.into(), f)
    }
    #[inline]
    pub fn interval(period: Duration) -> tokio::time::Interval {
        tokio::time::interval(period)
    }
    #[inline]
    pub fn thread_sleep(d: Duration) {
        std::thread::sleep(d);
    }
}

/// What a server says at boot, once a process: that its clock is fast, or that it ignores `EQ_CLOCK`.
pub fn boot_notice() -> Option<String> {
    static SAID: AtomicBool = AtomicBool::new(false);
    let notice = notice(speed(), std::env::var_os("EQ_CLOCK").is_some())?;
    (!SAID.swap(true, Ordering::Relaxed)).then_some(notice)
}

fn notice(speed: u32, set: bool) -> Option<String> {
    if speed > 1 {
        Some(format!(
            "*** FAST CLOCK: game time runs {speed}x real time (EQ_CLOCK). A test build: never for a real server. ***"
        ))
    } else if set && !cfg!(feature = "fast") {
        Some("EQ_CLOCK is set and ignored: this build runs in real time".into())
    } else {
        None
    }
}

/// Text of an SQL expression, `Cow` so that a normal build allocates nothing.
pub type Sql = Cow<'static, str>;

#[cfg(test)]
mod tests {
    #[test]
    fn notice_says_fast_or_ignored() {
        assert!(super::notice(10, true).unwrap().contains("10x"));
        assert_eq!(super::notice(1, false), None);
        assert_eq!(super::notice(1, true).is_some(), !cfg!(feature = "fast"));
    }
}
