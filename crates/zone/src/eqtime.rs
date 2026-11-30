//! common/eqtime.cpp: EQ time of day (3 real seconds per EQ minute) from a reference point.

use crate::structs::emu::{TimeOfDay_Struct, eqTimeOfDay};

#[derive(Clone, Copy)]
pub struct EqTime {
    pub eq_time: eqTimeOfDay,
    pub timezone: i32,
}

impl EqTime {
    /// EQTime(): 9:00, day 1, month 1, year 3100, from now.
    pub fn new(now: i64) -> EqTime {
        let mut t = EqTime {
            eq_time: crate::pod::zeroed(),
            timezone: 0,
        };
        let start = TimeOfDay_Struct {
            hour: 9,
            minute: 0,
            day: 1,
            month: 1,
            year: 3100,
        };
        t.set_current_eq_time_of_day(start, now);
        t
    }

    /// SetCurrentEQTimeOfDay: ignored when start_real is 0.
    pub fn set_current_eq_time_of_day(&mut self, start_eq: TimeOfDay_Struct, start_real: i64) {
        if start_real == 0 {
            return;
        }
        self.eq_time.start_eqtime = start_eq;
        self.eq_time.start_realtime = start_real;
    }

    /// GetCurrentEQTimeOfDay. `unsigned long` is 32 bits on Windows: the C++ math wraps there.
    pub fn get_current_eq_time_of_day(&self, time_convert: i64) -> Option<TimeOfDay_Struct> {
        let start_real = self.eq_time.start_realtime;
        if start_real == 0 {
            return None;
        }
        let st = self.eq_time.start_eqtime;
        let mut diff = time_convert.wrapping_sub(start_real) as u32;
        diff /= 3;
        let mut ntz = self.timezone;
        diff = diff.wrapping_add((st.minute as i32 + ntz % 60) as u32);
        let minute = (diff % 60) as u8;
        diff /= 60;
        ntz /= 60;
        diff = diff.wrapping_add((st.hour as i32 - 1 + ntz % 24) as u32);
        let hour = (diff % 24 + 1) as u8;
        diff /= 24;
        ntz /= 24;
        diff = diff.wrapping_add((st.day as i32 - 1 + ntz % 28) as u32);
        let day = (diff % 28 + 1) as u8;
        diff /= 28;
        ntz /= 28;
        diff = diff.wrapping_add((st.month as i32 - 1 + ntz % 12) as u32);
        let month = (diff % 12 + 1) as u8;
        diff /= 12;
        ntz /= 12;
        let year = st.year.wrapping_add(diff).wrapping_add(ntz as u32);
        Some(TimeOfDay_Struct {
            hour,
            minute,
            day,
            month,
            year,
        })
    }
}

/// EQTime::IsTimeBefore(base, test): true when `test` is earlier than `base`.
pub fn is_time_before(base: &TimeOfDay_Struct, test: &TimeOfDay_Struct) -> bool {
    let (by, ty) = (base.year, test.year);
    if by != ty {
        return by > ty;
    }
    if base.month != test.month {
        return base.month > test.month;
    }
    if base.day != test.day {
        return base.day > test.day;
    }
    if base.hour != test.hour {
        return base.hour > test.hour;
    }
    base.minute > test.minute
}

/// EQTime::AddMinutes (fields narrowed to uint8 like the C++ assignments).
pub fn add_minutes(minutes: u32, to: &mut TimeOfDay_Struct) {
    let mut cur = (to.minute as u32).wrapping_add(minutes);
    if cur < 60 {
        to.minute = cur as u8;
        return;
    }
    to.minute = (cur % 60) as u8;
    cur /= 60;
    cur += to.hour as u32;
    if cur <= 24 {
        to.hour = cur as u8;
        return;
    }
    to.hour = (((cur - 1) % 24) + 1) as u8;
    cur = (cur - 1) / 24;
    cur += to.day as u32;
    if cur <= 28 {
        to.day = cur as u8;
        return;
    }
    to.day = (((cur - 1) % 28) + 1) as u8;
    cur = (cur - 1) / 28;
    cur += to.month as u32;
    if cur <= 12 {
        to.month = cur as u8;
        return;
    }
    to.month = (((cur - 1) % 12) + 1) as u8;
    to.year = to.year.wrapping_add((cur - 1) / 12);
}

/// EQTime::ToString: "MM/DD/YYYY HH:MM".
pub fn to_string(t: &TimeOfDay_Struct) -> String {
    let y = t.year;
    format!(
        "{:02}/{:02}/{:04} {:02}:{:02}",
        t.month, t.day, y, t.hour, t.minute
    )
}

/// EQTime::IsInbetweenTime(min, max) at the time of day `tod`.
pub fn is_inbetween_time(tod: &TimeOfDay_Struct, min_time: u8, max_time: u8) -> bool {
    if min_time == 0 || max_time == 0 || min_time > 24 || max_time > 24 {
        return true;
    }
    let h = tod.hour;
    if max_time < min_time {
        (h >= min_time && h > max_time) || (h < min_time && h <= max_time)
    } else {
        h >= min_time && h <= max_time
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(year: u32, month: u8, day: u8, hour: u8, minute: u8) -> TimeOfDay_Struct {
        TimeOfDay_Struct {
            hour,
            minute,
            day,
            month,
            year,
        }
    }

    #[test]
    fn eqtime_helpers_match_eqtime_cpp() {
        // AddMinutes carries minute -> hour (1..24) -> day (1..28) -> month (1..12) -> year
        let mut a = t(3100, 12, 28, 24, 59);
        add_minutes(1, &mut a);
        assert_eq!(
            (a.year, a.month, a.day, a.hour, a.minute),
            (3101, 1, 1, 1, 0)
        );
        let mut b = t(3100, 1, 1, 1, 30);
        add_minutes(29, &mut b);
        assert_eq!((b.hour, b.minute), (1, 59));
        add_minutes(60 * 23, &mut b);
        assert_eq!((b.day, b.hour, b.minute), (1, 24, 59));
        assert!(is_time_before(&t(3100, 1, 1, 2, 0), &t(3100, 1, 1, 1, 59)));
        assert!(!is_time_before(&t(3100, 1, 1, 2, 0), &t(3100, 1, 1, 2, 0)));
        assert!(is_time_before(
            &t(3101, 1, 1, 1, 0),
            &t(3100, 12, 28, 24, 59)
        ));
        assert_eq!(to_string(&t(3100, 2, 3, 4, 5)), "02/03/3100 04:05");
        // IsInbetweenTime: 0 or > 24 means always; a wrapping window crosses midnight
        assert!(is_inbetween_time(&t(0, 1, 1, 3, 0), 0, 5));
        assert!(is_inbetween_time(&t(0, 1, 1, 3, 0), 1, 5));
        assert!(!is_inbetween_time(&t(0, 1, 1, 6, 0), 1, 5));
        assert!(is_inbetween_time(&t(0, 1, 1, 23, 0), 20, 4));
        assert!(is_inbetween_time(&t(0, 1, 1, 2, 0), 20, 4));
        assert!(!is_inbetween_time(&t(0, 1, 1, 12, 0), 20, 4));
    }

    fn tod(t: TimeOfDay_Struct) -> (u8, u8, u8, u8, u32) {
        (t.hour, t.minute, t.day, t.month, t.year)
    }

    #[test]
    fn eq_time_advances_one_minute_per_three_seconds() {
        let e = EqTime::new(1000);
        assert_eq!(
            tod(e.get_current_eq_time_of_day(1000).unwrap()),
            (9, 0, 1, 1, 3100)
        );
        assert_eq!(
            tod(e.get_current_eq_time_of_day(1003).unwrap()),
            (9, 1, 1, 1, 3100)
        );
        // 15 hours later (15*60*3 s): 24:00 of day 1; one more EQ hour wraps to 1:00 of day 2
        assert_eq!(
            tod(e.get_current_eq_time_of_day(1000 + 15 * 180).unwrap()),
            (24, 0, 1, 1, 3100)
        );
        assert_eq!(
            tod(e.get_current_eq_time_of_day(1000 + 16 * 180).unwrap()),
            (1, 0, 2, 1, 3100)
        );
        let mut z = e;
        z.timezone = -60; // one hour back
        assert_eq!(
            tod(z.get_current_eq_time_of_day(1000).unwrap()),
            (8, 0, 1, 1, 3100)
        );
    }
}
