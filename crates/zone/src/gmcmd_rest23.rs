//! #show traps, #set date and #set time_zone (zone/gm_commands, upstream 1d9cb5c).

use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::zone_time_string;

/// ServerOP_SetWorldTime
const OP_SET_WORLD_TIME: u16 = 0x200B;

impl Server {
    pub(crate) async fn run_sub_rest23(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "ShowTraps" => self.show_traps(id),
            "SetDate" => self.set_date(id, sep),
            "SetTimeZone" => self.set_time_zone(id, sep).await,
            _ => return false,
        }
        true
    }

    /// EntityList::GetTrapInfo
    fn show_traps(&mut self, id: u16) {
        let mut lines = vec![];
        for (i, t) in self.traps.traps.iter().enumerate() {
            let n = i + 1;
            let is_set = t.chkarea_timer.enabled() && !t.reset_timer.enabled();
            lines.push(format!(
                "Trap {n} | ID: {} Active: {} Coordinates: {:.2}, {:.2}, {:.2}",
                t.trap_id,
                if is_set { "Yes" } else { "No" },
                t.pos[0],
                t.pos[1],
                t.pos[2]
            ));
            lines.push(format!(
                "Trap {n} | Times Triggered: {} Group: {}",
                t.times_triggered, t.group
            ));
            if !t.message.is_empty() {
                lines.push(format!("Trap {n} | Message: {}", t.message));
            }
        }
        let count = self.traps.traps.len();
        for l in lines {
            self.gm_msg(id, &l);
        }
        if count == 0 {
            self.gm_msg(id, "No traps were found.");
        } else {
            self.gm_msg(
                id,
                &format!("{count} Trap{} found.", if count != 1 { "s" } else { "" }),
            );
        }
    }

    /// #set date [Year] [Month] [Day] [Hour] [Minute]: Zone::SetDate sends the world time to world
    fn set_date(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) || !sep.is_number(3) || !sep.is_number(4) {
            self.gm_msg(id, "Usage: #date [Year] [Month] [Day] [Hour] [Minute]");
            self.gm_msg(id, "Hour and Minute are optional");
            return;
        }
        let now = crate::unix_now();
        let t = self
            .zone
            .as_ref()
            .and_then(|z| z.zone_time.get_current_eq_time_of_day(now));
        let (cur_hour, cur_minute) = t.map_or((0, 0), |t| (t.hour, t.minute));
        let year = to_int(&sep.a(2)) as u16;
        let month = to_int(&sep.a(3)) as u8;
        let day = to_int(&sep.a(4)) as u8;
        let hour = if sep.is_number(5) {
            (to_int(&sep.a(5)) as u8).wrapping_add(1)
        } else {
            cur_hour
        };
        let minute = if sep.is_number(6) {
            to_int(&sep.a(6)) as u8
        } else {
            cur_minute
        };
        let when = zone_time_string(hour, minute);
        self.gm_msg(
            id,
            &format!("Setting world time to {year}/{month}/{day} {when}."),
        );
        // eqTimeOfDay { TimeOfDay_Struct start_eqtime; uint32 start_realtime }
        let mut p = vec![hour, minute, day, month];
        p.extend_from_slice(&u32::from(year).to_le_bytes());
        p.extend_from_slice(&(now as u32).to_le_bytes());
        self.world.send(OP_SET_WORLD_TIME, &p);
    }

    async fn set_time_zone(&mut self, id: u16, sep: &Sep) {
        let Some(z) = self.zone.as_ref() else { return };
        if sep.argnum < 2 || !sep.is_number(2) {
            let tz = z.zone_time.timezone;
            self.gm_msg(id, "Usage: #set time_zone [Hour] [Minute]");
            self.gm_msg(
                id,
                &format!(
                    "Current time zone is {}.",
                    zone_time_string((tz / 60) as u8, (tz % 60) as u8)
                ),
            );
            return;
        }
        let (zone_id, version) = (z.zone_id, z.instance_version);
        let hours = to_int(&sep.a(2)).clamp(0, 24) as u8;
        let minutes = if sep.is_number(3) {
            to_int(&sep.a(3)).clamp(0, 59) as u8
        } else {
            0
        };
        self.gm_msg(
            id,
            &format!("Setting timezone to {}.", zone_time_string(hours, minutes)),
        );
        let tz = i32::from(hours) * 60 + i32::from(minutes);
        if let Some(z) = self.zone.as_mut() {
            z.zone_time.timezone = tz;
        }
        if !self.gm_write(id, &format!(
                // ZoneDatabase::SetZoneTimezone
                "UPDATE {} SET timezone = {tz} WHERE zoneidnumber = {zone_id} AND version = {version}",
                self.db.t("zone")
            )).await {
            return;
        }
        let now = crate::unix_now();
        if let Some(t) = self
            .zone
            .as_ref()
            .and_then(|z| z.zone_time.get_current_eq_time_of_day(now))
        {
            self.queue_clients_time_of_day(&t);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn traps_date_and_time_zone() {
        let (mut s, a, _b) = gm();
        assert_eq!(
            run(&mut s, a, "#show traps").await,
            ["No traps were found."]
        );
        assert_eq!(
            run(&mut s, a, "#set date 3000 1").await,
            [
                "Usage: #date [Year] [Month] [Day] [Hour] [Minute]",
                "Hour and Minute are optional"
            ]
        );
        assert_eq!(
            run(&mut s, a, "#set date 3000 2 3 13 5").await,
            ["Setting world time to 3000/2/3 02:05 PM."]
        );
        let r = run(&mut s, a, "#set time_zone 30 99").await;
        assert_eq!(r, ["Setting timezone to 12:59 PM."]);
    }
}
