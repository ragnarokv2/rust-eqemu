//! common/server_event_scheduler.cpp: the part world and zone share. `ServerEventScheduler` keeps the rows of
//! `server_scheduled_events` (`events`) and the ones a zone has switched on (`active`), and decides
//! (`ready`) whether an event is due. The processes load the rows themselves (their own database handles)
//! and give them to `set_events` / `changed`.
//!
//! Times are the server's local time as broken-down fields, compared as seconds of that local calendar (what
//! `mktime` of the C++ gives, without a time zone lookup). Cron expressions are the five standard fields
//! (`minute hour day-of-month month day-of-week`, with `*`, `a-b`, `*/n`, `a-b/n`, lists and the month and
//! day names); the C++ pads its "now" window by 10 seconds, kept here.
use crate::tables::server_scheduled_events::ServerScheduledEvents as Event;

pub const EVENT_TYPE_HOT_ZONE_ACTIVE: &str = "hot_zone_activate";
pub const EVENT_TYPE_BROADCAST: &str = "broadcast";
pub const EVENT_TYPE_RELOAD_WORLD: &str = "reload_world";
pub const EVENT_TYPE_RULE_CHANGE: &str = "rule_change";
pub const EVENT_TYPE_CONTENT_FLAG_CHANGE: &str = "content_flag_change";

/// `struct tm` of local time (month 1 to 12, `wday` 0 = Sunday)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tm {
    pub year: i64,
    pub mon: i64,
    pub mday: i64,
    pub hour: i64,
    pub min: i64,
    pub sec: i64,
    pub wday: i64,
}

#[cfg(windows)]
pub fn local_now() -> Tm {
    unsafe extern "system" {
        fn GetLocalTime(t: *mut [u16; 8]);
    }
    let mut t = [0u16; 8];
    // SAFETY: GetLocalTime only writes the 16-byte SYSTEMTIME it is given.
    unsafe { GetLocalTime(&mut t) };
    Tm {
        year: t[0] as i64,
        mon: t[1] as i64,
        wday: t[2] as i64,
        mday: t[3] as i64,
        hour: t[4] as i64,
        min: t[5] as i64,
        sec: t[6] as i64,
    }
}

/// Off Windows: UTC (no time zone lookup without a dependency).
#[cfg(not(windows))]
pub fn local_now() -> Tm {
    from_naive_secs(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64),
    )
}

/// Days since 1970-01-01 of a civil date (the month and day may be out of range: they carry over)
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let (y, m) = (y + (m - 1).div_euclid(12), (m - 1).rem_euclid(12) + 1);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468 + (d - 1)
}

/// `mktime` of a broken-down time, as seconds of the local calendar
pub fn naive_secs(t: &Tm) -> i64 {
    days_from_civil(t.year, t.mon, t.mday) * 86400 + t.hour * 3600 + t.min * 60 + t.sec
}

pub fn from_naive_secs(s: i64) -> Tm {
    let (days, rem) = (s.div_euclid(86400), s.rem_euclid(86400));
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    Tm {
        year: y,
        mon: m,
        mday: d,
        hour: rem / 3600,
        min: rem / 60 % 60,
        sec: rem % 60,
        wday: (days + 4).rem_euclid(7),
    }
}

/// `BuildStartTimeFromEvent`: a field of 0 is the current one
pub fn start_time(e: &Event, now: &Tm) -> Tm {
    let f = |v: i32, now: i64, add: i64| if v > 0 { i64::from(v) + add } else { now };
    Tm {
        year: f(e.year_start, now.year, 0),
        mon: f(e.month_start, now.mon, 0),
        mday: f(e.day_start, now.mday, 0),
        hour: f(e.hour_start, now.hour, 0),
        min: f(e.minute_start, now.min, 0),
        sec: 0,
        wday: 0,
    }
}

/// `BuildEndTimeFromEvent`
pub fn end_time(e: &Event, now: &Tm) -> Tm {
    let f = |v: i32, now: i64| if v > 0 { i64::from(v) } else { now };
    Tm {
        year: f(e.year_end, now.year),
        mon: f(e.month_end, now.mon),
        mday: f(e.day_end, now.mday),
        hour: f(e.hour_end, now.hour),
        min: f(e.minute_end, now.min),
        sec: 0,
        wday: 0,
    }
}

/// One cron field: the set of values it allows, or None for a bad expression
fn cron_field(s: &str, lo: i64, hi: i64, names: &[&str], base: i64) -> Option<Vec<bool>> {
    let mut set = vec![false; (hi + 1) as usize];
    let value = |v: &str| -> Option<i64> {
        if let Ok(n) = v.parse::<i64>() {
            return Some(n);
        }
        let lower = v.to_ascii_lowercase();
        names
            .iter()
            .position(|n| lower == *n)
            .map(|i| i as i64 + base)
    };
    for part in s.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, st)) => (r, st.parse::<i64>().ok().filter(|&n| n > 0)?),
            None => (part, 1),
        };
        let (a, b) = if range == "*" || range == "?" {
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            (value(a)?, value(b)?)
        } else {
            let v = value(range)?;
            (v, if part.contains('/') { hi } else { v })
        };
        if a < lo || b > hi || a > b {
            return None;
        }
        let mut v = a;
        while v <= b {
            set[v as usize] = true;
            v += step;
        }
    }
    Some(set)
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// The five fields of a cron expression as the values they allow
pub struct Cron {
    min: Vec<bool>,
    hour: Vec<bool>,
    mday: Vec<bool>,
    mon: Vec<bool>,
    wday: Vec<bool>,
}

impl Cron {
    pub fn parse(s: &str) -> Option<Cron> {
        let f: Vec<&str> = s.split_whitespace().collect();
        if f.len() != 5 {
            return None;
        }
        Some(Cron {
            min: cron_field(f[0], 0, 59, &[], 0)?,
            hour: cron_field(f[1], 0, 23, &[], 0)?,
            mday: cron_field(f[2], 1, 31, &[], 1)?,
            mon: cron_field(f[3], 1, 12, &MONTHS, 1)?,
            wday: cron_field(f[4], 0, 6, &DAYS, 0)?,
        })
    }

    /// Does the minute of `t` match (all fields must)
    pub fn matches(&self, t: &Tm) -> bool {
        self.min[t.min as usize]
            && self.hour[t.hour as usize]
            && self.mday[t.mday as usize]
            && self.mon[t.mon as usize]
            && self.wday[t.wday as usize]
    }

    /// `(now + 10) >= cron_next(now)`: the next run (the second 0 of a matching minute, `now` itself when it is
    /// one) is at most 10 seconds away
    pub fn due(&self, now: &Tm) -> bool {
        if now.sec == 0 && self.matches(now) {
            return true;
        }
        let next_minute = naive_secs(now) - now.sec + 60;
        next_minute - naive_secs(now) <= 10 && self.matches(&from_naive_secs(next_minute))
    }
}

/// `ValidateEventReadyToActivate`
pub fn ready(e: &Event, now: &Tm) -> bool {
    // a cron expression is tried first; one that does not parse never fires
    if !e.cron_expression.is_empty() {
        return Cron::parse(&e.cron_expression).is_some_and(|c| c.due(now));
    }
    let start = naive_secs(&start_time(e, now));
    let doesnt_end = e.year_end == 0
        && e.month_end == 0
        && e.day_end == 0
        && e.hour_end == 0
        && e.minute_end == 0;
    let n = naive_secs(now);
    n >= start && (doesnt_end || n < naive_secs(&end_time(e, now)))
}

#[derive(Debug, Default)]
pub struct Scheduler {
    /// the rows of the table (`deleted_at is null`)
    pub events: Vec<Event>,
    /// what a zone has switched on
    pub active: Vec<Event>,
    /// the minute of the last poll (-1: never)
    pub last_polled_minute: i64,
}

fn same(a: &Event, b: &Event) -> bool {
    a == b
}

impl Scheduler {
    pub fn new() -> Self {
        Scheduler {
            events: vec![],
            active: vec![],
            last_polled_minute: -1,
        }
    }

    /// `LoadScheduledEvents`
    pub fn set_events(&mut self, events: Vec<Event>) {
        self.events = events;
    }

    /// `CheckIfEventsChanged`: true (and the new rows kept) when the count or a field differs
    pub fn changed(&mut self, events: Vec<Event>) -> bool {
        if self.events.len() != events.len() {
            self.events = events;
            return true;
        }
        for e in &self.events {
            for d in &events {
                if d.id == e.id && !same(d, e) {
                    self.events = events;
                    return true;
                }
            }
        }
        false
    }

    pub fn is_active(&self, e: &Event) -> bool {
        self.active.iter().any(|a| a.id == e.id)
    }

    pub fn remove_active(&mut self, e: &Event) {
        self.active.retain(|a| a.id != e.id);
    }

    /// `SyncEventDataWithActiveEvents`
    pub fn sync_active(&mut self) {
        for a in &mut self.active {
            if let Some(e) = self.events.iter().find(|e| e.id == a.id) {
                *a = e.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> Tm {
        let mut t = from_naive_secs(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + s);
        t.sec = s;
        t
    }

    #[test]
    fn calendar_round_trips_and_weekdays() {
        let t = at(2026, 12, 3, 8, 30, 15);
        assert_eq!(
            (t.year, t.mon, t.mday, t.hour, t.min, t.sec),
            (2026, 12, 3, 8, 30, 15)
        );
        // 2026-12-03 is a Thursday
        assert_eq!(t.wday, 4);
        assert_eq!(from_naive_secs(naive_secs(&t)), t);
    }

    #[test]
    fn cron_expressions() {
        let c = Cron::parse("*/15 8-10 * * mon-fri").unwrap();
        assert!(c.matches(&at(2026, 12, 3, 9, 30, 0)));
        assert!(!c.matches(&at(2026, 12, 3, 9, 31, 0)));
        assert!(!c.matches(&at(2026, 12, 5, 9, 30, 0)), "a Saturday");
        assert!(Cron::parse("61 * * * *").is_none());
        assert!(Cron::parse("* * *").is_none());
        // due at the second 0 of the minute, or 10 seconds ahead of it
        assert!(c.due(&at(2026, 12, 3, 9, 30, 0)));
        assert!(!c.due(&at(2026, 12, 3, 9, 30, 1)));
        assert!(c.due(&at(2026, 12, 3, 9, 29, 55)));
        assert!(!c.due(&at(2026, 12, 3, 9, 29, 40)));
    }

    #[test]
    fn time_windows() {
        let e = Event {
            hour_start: 20,
            hour_end: 22,
            ..Default::default()
        };
        // the other fields are the current ones
        assert!(ready(&e, &at(2026, 12, 3, 21, 5, 0)));
        assert!(!ready(&e, &at(2026, 12, 3, 19, 59, 0)));
        assert!(!ready(&e, &at(2026, 12, 3, 22, 0, 0)));
        // no end at all: on from the start on
        let open = Event {
            year_start: 2026,
            month_start: 12,
            day_start: 4,
            ..Default::default()
        };
        assert!(!ready(&open, &at(2026, 12, 3, 12, 0, 0)));
        assert!(ready(&open, &at(2026, 12, 5, 0, 0, 0)));
        // a cron expression that does not parse never fires
        let bad = Event {
            cron_expression: "nonsense".into(),
            ..Default::default()
        };
        assert!(!ready(&bad, &at(2026, 12, 3, 12, 0, 0)));
    }

    #[test]
    fn changes_are_noticed_by_count_and_field() {
        let a = Event {
            id: 1,
            event_data: "x".into(),
            ..Default::default()
        };
        let mut s = Scheduler::new();
        assert!(s.changed(vec![a.clone()]), "the count differs");
        assert!(!s.changed(vec![a.clone()]));
        let mut b = a.clone();
        b.event_data = "y".into();
        assert!(s.changed(vec![b.clone()]));
        s.active.push(a);
        s.sync_active();
        assert_eq!(s.active[0].event_data, "y");
        s.remove_active(&b);
        assert!(s.active.is_empty());
    }
}
