//! #show peqzone_flags and #set haste (zone/gm_commands, upstream 1d9cb5c).

use crate::Server;
use crate::gmcmd::Sep;
use crate::gmcmd_cmds::Tgt;

impl Server {
    pub(crate) async fn run_sub_rest24(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "ShowPEQZoneFlags" => self.show_peqzone_flags(id).await,
            "SetHaste" => self.set_haste(id, sep).await,
            _ => return false,
        }
        true
    }

    fn client_target_or_self(&self, id: u16) -> u16 {
        match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        }
    }

    async fn show_peqzone_flags(&mut self, id: u16) {
        let t = self.client_target_or_self(id);
        self.send_peq_zone_flag_info(t, id).await;
    }

    /// Client::SendPEQZoneFlagInfo: the PEQ zone flags of client `t`, told to client `id`
    pub(crate) async fn send_peq_zone_flag_info(&mut self, t: u16, id: u16) {
        let cid = self.entity.clients.get(&t).map_or(0, |c| c.character_id);
        let (who, have) = if t == id {
            ("You".to_string(), "have")
        } else {
            (self.gm_name(Tgt::Client(t)), "has")
        };
        let rows = self
            .db
            .raw(&format!(
                "SELECT zone_id FROM `{}` WHERE id = {cid}",
                self.db.t("character_peqzone_flags")
            ))
            .await;
        if rows.is_empty() {
            self.gm_msg(id, &format!("{who} {have} no PEQZone Flags."));
            return;
        }
        self.gm_msg(id, &format!("{who} {have} the following PEQZone Flags:"));
        let mut count = 0;
        for r in &rows {
            let zone_id = crate::db::cell(r, 0)
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0);
            let (Some(short), Some(long)) = (
                self.store.zone_name(zone_id).map(str::to_string),
                self.store.zone_long_name(zone_id).map(str::to_string),
            ) else {
                continue;
            };
            self.gm_msg(
                id,
                &format!("Flag {} | Zone: {long} ({short}) ID: {zone_id}", count + 1),
            );
            count += 1;
        }
        self.gm_msg(id, &format!("{who} {have} {count} PEQZone Flags."));
    }

    /// #set haste [Percentage] [Save]: Mob::SetExtraHaste (a client target of a GM, else the caller), which the
    /// haste calculation adds. Kept C++ quirk: the answer prints `%%` (fmt does not unescape it).
    async fn set_haste(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(
                id,
                "Usage: #set haste [Percentage] [Save] - Set GM Bonus Haste (100 is 100% more Attack Speed) (Save is optional)",
            );
            return;
        }
        let gm = self.entity.clients.get(&id).is_some_and(|c| c.get_gm());
        let t = if gm {
            self.client_target_or_self(id)
        } else {
            id
        };
        let haste = crate::gmcmd::to_int(&sep.a(2)) as i32;
        let save = crate::gmcmd::to_bool(&sep.a(3));
        let cid = self.entity.clients.get(&t).map_or(0, |c| c.character_id);
        if let Some(c) = self.cl(t) {
            c.extra_haste = haste;
        }
        if save {
            if !self
                .gm_write(
                    id,
                    &format!(
                        "UPDATE {} SET extra_haste = {haste} WHERE id = {cid}",
                        self.db.t("character_data")
                    ),
                )
                .await
            {
                return;
            }
        }
        self.refresh_client_attack_timers(t);
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!(
                "GM Haste Bonus set to {}%{} for {d}.",
                crate::gmcmd::commify(i64::from(haste)),
                if save { " and saved" } else { "" }
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn haste_and_peqzone_flags() {
        let (mut s, a, _b) = gm();
        assert_eq!(
            run(&mut s, a, "#set haste 100").await,
            ["GM Haste Bonus set to 100% for yourself."]
        );
        assert_eq!(s.entity.clients[&a].extra_haste, 100);
        assert_eq!(
            run(&mut s, a, "#show peqzone_flags").await,
            ["You have no PEQZone Flags."]
        );
    }
}
