//! #set bind_point and #set start_zone (zone/gm_commands/set, upstream 1d9cb5c).

use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;

impl Server {
    pub(crate) async fn run_command_rest10(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_worldwide" => self.cmd_worldwide(id, sep),
            _ => return false,
        }
        true
    }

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

    /// #worldwide: a cross world message (min and max status 0: everybody) through the world server
    fn cmd_worldwide(&mut self, id: u16, sep: &Sep) {
        use crate::czww::{Msg, What, Who};
        const USAGE: [&str; 5] = [
            "Usage: #worldwide cast [Spell ID] [Disable Message] - Cast a spell worldwide, use 1 for Disable Message to not send a global message",
            "Usage: #worldwide message [Message] - Send a message worldwide",
            "Usage: #worldwide move [Zone ID|Zone Short Name] - Move all players worldwide to specified zone",
            "Usage: #worldwide moveinstance [Instance ID] - Move all players worldwide to specified instance",
            "Usage: #worldwide remove [Spell ID] - Remove a spell worldwide",
        ];
        let sub = sep.a(1).to_lowercase();
        if sep.argnum == 0
            || !["cast", "remove", "message", "move", "moveinstance"].contains(&sub.as_str())
        {
            for m in USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        let everybody = Who::Status { min: 0, max: 0 };
        let spell_name = |s: &Self, sp: u32| {
            s.spells
                .get(sp as u16)
                .map(|x| x.name.clone())
                .unwrap_or_default()
        };
        match sub.as_str() {
            "cast" | "remove" => {
                let cast = sub == "cast";
                if !sep.is_number(2) {
                    self.gm_msg(id, USAGE[if cast { 0 } else { 4 }]);
                    return;
                }
                let spell_id = to_int(&sep.a(2)) as u32;
                let disable = cast && sep.is_number(3) && to_int(&sep.a(3)) != 0;
                if !self.spells.is_valid(spell_id) {
                    self.gm_msg(id, &format!("Spell ID {spell_id} could not be found."));
                    return;
                }
                let name = spell_name(self, spell_id);
                self.gm_msg(
                    id,
                    &format!(
                        "World Wide {} Spell | Spell: {name} ({spell_id})",
                        if cast { "Cast" } else { "Remove" }
                    ),
                );
                self.send_cz_ww(&Msg {
                    who: everybody.clone(),
                    what: What::Spell { cast, spell_id },
                });
                if cast && !disable {
                    self.send_cz_ww(&Msg {
                        who: everybody,
                        what: What::Message {
                            typ: 15,
                            text: format!("[SYSTEM] A GM has cast [{name}] world-wide!"),
                        },
                    });
                }
            }
            "message" => {
                let text = sep.plus(2);
                if text.is_empty() {
                    self.gm_msg(id, USAGE[1]);
                    return;
                }
                self.send_cz_ww(&Msg {
                    who: everybody,
                    what: What::Message { typ: 0, text },
                });
            }
            "move" => {
                let zone_id = if sep.is_number(2) {
                    to_int(&sep.a(2)) as u16 as u32
                } else {
                    self.store.zone_id(&sep.a(2)) as u16 as u32
                };
                let Some(short) = self
                    .store
                    .zone_name(zone_id)
                    .map(str::to_string)
                    .filter(|_| zone_id != 0)
                else {
                    self.gm_msg(id, &format!("Zone ID {zone_id} could not be found."));
                    return;
                };
                let long = self
                    .store
                    .zone_long_name(zone_id)
                    .unwrap_or_default()
                    .to_string();
                self.gm_msg(
                    id,
                    &format!("World Wide Zone | Zone: {long} ({short}) ID: {zone_id}"),
                );
                self.send_cz_ww(&Msg {
                    who: everybody,
                    what: What::MoveZone {
                        zone: short,
                        pos: [0.0; 4],
                    },
                });
            }
            _ => {
                if !sep.is_number(2) {
                    self.gm_msg(id, USAGE[3]);
                    return;
                }
                let instance_id = to_int(&sep.a(2)) as u16;
                self.gm_msg(
                    id,
                    &format!("World Wide Zone Instance | Instance ID: {instance_id}"),
                );
                self.send_cz_ww(&Msg {
                    who: everybody,
                    what: What::MoveInstance {
                        instance_id,
                        pos: [0.0; 4],
                    },
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn start_zone_and_bind_point() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#set start_zone").await.len(), 2);
        assert_eq!(run(&mut s, a, "#worldwide").await.len(), 5);
        assert_eq!(
            run(&mut s, a, "#worldwide cast 999999").await,
            ["Spell ID 999999 could not be found."]
        );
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
