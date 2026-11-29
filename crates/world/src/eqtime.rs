//! common/eqtime.cpp: the world clock (3 real seconds per EQ minute).

use crate::pod::zeroed;
use crate::structs::emu::{TimeOfDay_Struct, eqTimeOfDay};

#[derive(Clone, Copy)]
pub struct EqTime {
    pub start_eqtime: TimeOfDay_Struct,
    pub start_realtime: i64,
    pub timezone: i32,
}

impl EqTime {
    /// EQTime(): 1/1/3100 9:00 from now
    pub fn new(now: i64) -> Self {
        let mut t: TimeOfDay_Struct = zeroed();
        t.day = 1;
        t.hour = 9;
        t.month = 1;
        t.year = 3100;
        EqTime {
            start_eqtime: t,
            start_realtime: now,
            timezone: 0,
        }
    }

    pub fn set(&mut self, start: TimeOfDay_Struct, real: i64) -> bool {
        if real == 0 {
            return false;
        }
        self.start_eqtime = start;
        self.start_realtime = real;
        true
    }

    /// GetCurrentEQTimeOfDay(time, &tod); None when there is no reference time.
    pub fn at(&self, now: i64) -> Option<TimeOfDay_Struct> {
        if self.start_realtime == 0 {
            return None;
        }
        // unsigned long is 32 bits on Windows
        let s = self.start_eqtime;
        let mut diff = (now.wrapping_sub(self.start_realtime) as u32) / 3;
        let mut ntz = self.timezone;
        let mut t: TimeOfDay_Struct = zeroed();
        diff = diff.wrapping_add((s.minute as i32 + ntz % 60) as u32);
        t.minute = (diff % 60) as u8;
        diff /= 60;
        ntz /= 60;
        diff = diff.wrapping_add((s.hour as i32 - 1 + ntz % 24) as u32);
        t.hour = (diff % 24 + 1) as u8;
        diff /= 24;
        ntz /= 24;
        diff = diff.wrapping_add((s.day as i32 - 1 + ntz % 28) as u32);
        t.day = (diff % 28 + 1) as u8;
        diff /= 28;
        ntz /= 28;
        diff = diff.wrapping_add((s.month as i32 - 1 + ntz % 12) as u32);
        t.month = (diff % 12 + 1) as u8;
        diff /= 12;
        ntz /= 12;
        t.year = s.year.wrapping_add(diff).wrapping_add(ntz as u32);
        Some(t)
    }

    pub fn packet(&self) -> eqTimeOfDay {
        eqTimeOfDay {
            start_eqtime: self.start_eqtime,
            start_realtime: self.start_realtime,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_seconds_per_minute() {
        let c = EqTime::new(1000);
        let t = c.at(1000 + 3 * 61).unwrap();
        let (h, m, d, y) = (t.hour, t.minute, t.day, t.year);
        assert_eq!((h, m, d, y), (10, 1, 1, 3100));
        // a full EQ year (12*28*24*60 minutes) later
        let t = c.at(1000 + 3 * 12 * 28 * 24 * 60).unwrap();
        let (h, y) = (t.hour, t.year);
        assert_eq!((h, y), (9, 3101));
    }
}
