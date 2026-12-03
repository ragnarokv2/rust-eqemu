//! #set bind_point and #set start_zone (zone/gm_commands/set, upstream 1d9cb5c).

use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;

impl Server {
    pub(crate) async fn run_sub_rest10(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "SetBindPoint" => self.set_bind_point_cmd(id).await,
            "SetStartZone" => self.set_start_zone_cmd(id, sep),
            _ => return false,
        }
        true
    }

    fn who_self(&self, id: u16, t: u16) -> String {
        if id == t {
            "Yourself".to_string()
        } else {
            self.target_desc(id, Tgt::Client(t), false)
        }
    }

    async fn set_bind_point_cmd(&mut self, id: u16) {
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let Some(z) = self.zone.as_ref() else { return };
        // a persistent instance (no expiry timer of its own) may be bound in
        let allowed = z.instance_id == 0 || z.instance_timer.is_none();
        let desc = z.description();
        if !allowed {
            self.gm_msg(id, "You cannot bind here.");
            return;
        }
        self.set_bind_point(t, 0).await;
        let who = self.who_self(id, t);
        let p = self.gm_position(Tgt::Client(t));
        self.gm_msg(id, &format!("Set Bind Point for {who} | Zone: {desc}"));
        self.gm_msg(
            id,
            &format!(
                "Set Bind Point for {who} | XYZH: {:.2}, {:.2}, {:.2}, {:.2}",
                p[0], p[1], p[2], p[3]
            ),
        );
    }

    fn set_start_zone_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set start_zone [Zone ID|Zone Short Name]");
            self.gm_msg(
                id,
                "Optional Usage: Use '#set start_zone reset' or '#set start_zone 0' to clear a starting zone. Player can select a starting zone using /setstartcity",
            );
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let zone_id = if sep.is_number(2) {
            to_int(&sep.a(2)) as u32
        } else {
            self.store.zone_id(&sep.a(2))
        };
        // Client::SetStartZone
        if zone_id == 0 {
            if let Some(c) = self.cl(t) {
                c.pp.binds[4].zone_id = 0;
                c.message(
                    crate::inventory::chat_color::YELLOW,
                    "Your starting city has been reset. Use /setstartcity to choose a new one",
                );
            }
        } else if self.store.zone_name(zone_id).is_some() {
            let instance = self
                .zone
                .as_ref()
                .filter(|z| z.instance_id != 0 && z.instance_timer.is_none())
                .map_or(0, |z| z.instance_id);
            let safe = self
                .store
                .zone_with_fallback(&self.rules, zone_id, 0)
                .map(|z| (z.safe_x, z.safe_y, z.safe_z, z.safe_heading));
            if let Some(c) = self.cl(t) {
                let b = &mut c.pp.binds[4];
                b.zone_id = zone_id;
                if instance != 0 {
                    b.instance_id = instance;
                }
                if let Some((x, y, z, h)) = safe {
                    (b.x, b.y, b.z, b.heading) = (x, y, z, h);
                }
            }
        }
        let is_reset = sep.a(2).eq_ignore_ascii_case("reset") || zone_id == 0;
        let who = self.who_self(id, t);
        let tail = if zone_id != 0 {
            format!(
                " {} ({}) ID: {zone_id}",
                self.store.zone_long_name(zone_id).unwrap_or_default(),
                self.store.zone_name(zone_id).unwrap_or_default()
            )
        } else {
            String::new()
        };
        self.gm_msg(
            id,
            &format!(
                "Start Zone {} for {who} |{tail}",
                if is_reset { "Reset" } else { "Changed" }
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn start_zone_and_bind_point() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#set start_zone").await.len(), 2);
        let r = run(&mut s, a, "#set start_zone reset").await;
        assert_eq!(r.len(), 2, "{r:?}");
        assert_eq!(r[1], "Start Zone Reset for Yourself |");
        let b = s.entity.clients[&a].pp.binds[4].zone_id;
        assert_eq!(b, 0);
        let r = run(&mut s, a, "#set bind_point").await;
        assert_eq!(r.len(), 2, "{r:?}");
        assert!(
            r[0].starts_with("Set Bind Point for Yourself | Zone: "),
            "{r:?}"
        );
    }
}
