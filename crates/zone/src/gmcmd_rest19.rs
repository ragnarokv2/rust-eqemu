//! #set pvp (zone/gm_commands/set/set_pvp.cpp and Client::SetPVP, upstream 1d9cb5c).

use crate::Server;
use crate::gmcmd::{Sep, to_bool};
use crate::gmcmd_cmds::Tgt;

/// Chat::Shout
const SHOUT: u32 = 262;
/// PVP_ON: "You are now player kill and follow the ways of Discord."
const PVP_ON: u32 = 552;

impl Server {
    pub(crate) async fn run_command_rest19(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_resetaa" => self.cmd_resetaa(id, sep).await,
            _ => return false,
        }
        true
    }

    /// #resetaa aa (Client::ResetAA, which refunds the points) and #resetaa leadership (`reset_leadership_aa`)
    async fn cmd_resetaa(&mut self, id: u16, sep: &Sep) {
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let sub = sep.a(1).to_lowercase();
        if sep.argnum == 0 || (sub != "aa" && sub != "leadership") {
            self.gm_msg(id, "Usage: #resetaa aa - Resets and refunds a player's AAs");
            self.gm_msg(
                id,
                "Usage: #resetaa leadership - Resets a player's Leadership AAs",
            );
            return;
        }
        if sub == "leadership" {
            self.reset_leadership_aa(t).await;
        } else {
            self.reset_aa(t).await;
        }
        let d = self.target_desc(id, Tgt::Client(t), false);
        let kind = if sub == "aa" { "" } else { " Leadership" };
        self.gm_msg(id, &format!("Successfully reset all{kind} AAs for {d}."));
    }

    pub(crate) async fn run_sub_rest19(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "SetPVP" => self.set_pvp_cmd(id, sep).await,
            _ => return false,
        }
        true
    }

    async fn set_pvp_cmd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set pvp [on|off]");
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let on = to_bool(&sep.a(2));
        // Client::SetPVP(toggle, message = true)
        let Some(c) = self.cl(t) else { return };
        c.pp.pvp = u8::from(on);
        if c.get_pvp() {
            c.message_string(SHOUT, PVP_ON);
        } else {
            c.message(SHOUT, "You now follow the ways of Order.");
        }
        let now = u32::from(c.get_pvp());
        // AppearanceType::PVP
        self.send_appearance(t, 4, now, true);
        self.client_save(t, 0).await;
        if id != t {
            let d = self.target_desc(id, Tgt::Client(t), false);
            self.gm_msg(
                id,
                &format!(
                    "{d} now follows the ways of {}.",
                    if on { "Discord" } else { "Order" }
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn pvp_toggles_the_flag() {
        let (mut s, a, b) = gm();
        assert_eq!(run(&mut s, a, "#resetaa").await.len(), 2);
        assert_eq!(
            run(&mut s, a, "#set pvp").await,
            ["Usage: #set pvp [on|off]"]
        );
        run(&mut s, a, "#set pvp on").await;
        let on = s.entity.clients[&a].pp.pvp;
        assert_eq!(on, 1);
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(b);
        assert_eq!(
            run(&mut s, a, "#set pvp on").await,
            ["Other (2) now follows the ways of Discord."]
        );
        let on = s.entity.clients[&b].pp.pvp;
        assert_eq!(on, 1);
    }
}
