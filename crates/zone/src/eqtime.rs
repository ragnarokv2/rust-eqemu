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

#[cfg(test)]
mod tests {
    use super::*;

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
