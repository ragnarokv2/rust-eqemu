//! #chat and #set god_mode (zone/gm_commands, upstream 1d9cb5c).

use crate::Server;
use crate::gmcmd::{Sep, to_bool, to_int};

impl Server {
    pub(crate) async fn run_command_rest15(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_chat" => self.cmd_chat(id, sep),
            _ => return false,
        }
        true
    }

    pub(crate) async fn run_sub_rest15(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "SetGodMode" => self.set_god_mode(id, sep).await,
            _ => return false,
        }
        true
    }

    /// #chat [Channel ID] [Message]: a channel message from "ZServer" through the world server
    fn cmd_chat(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #chat [Channel ID] [Message]");
            return;
        }
        let channel = to_int(&sep.a(1)) as u8;
        let msg = eq_db_repos::latin1_encode(&sep.plus(2));
        // Language::CommonTongue, Language::MaxValue
        if !self.send_channel_message(0, None, channel, 0, 0, 100, &msg) {
            self.gm_msg(id, "World server is disconnected.");
        }
    }

    /// #set god_mode: the caller's account gets flymode, GM speed, invulnerability and hide me; the caller is
    /// invulnerable, flies and hides (upstream applies it to the caller, whatever the target is)
    async fn set_god_mode(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set god_mode [on|off]");
            return;
        }
        let t = match self.gm_target(id) {
            Some(crate::gmcmd_cmds::Tgt::Client(t)) => t,
            _ => id,
        };
        let on = to_bool(&sep.a(2));
        let account = self.entity.clients.get(&id).map_or(0, |c| c.account_id);
        let v = u8::from(on);
        if !self.gm_write(id, &format!(
                "UPDATE `{}` SET `flymode` = {v}, `gmspeed` = {v}, `invulnerable` = {v}, `hideme` = {v} WHERE `id` = {account}",
                self.db.t("account")
            )).await {
            return;
        }
        if let Some(c) = self.cl(id) {
            c.gminvul = on;
        }
        // AppearanceType::FlyMode
        self.send_appearance(id, 19, u32::from(on), true);
        self.set_hide_me(id, on).await;
        let d = self.target_desc(id, crate::gmcmd_cmds::Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!(
                "Turning God Mode {} for {d}, zone for GM Speed to take effect.",
                if on { "on" } else { "off" }
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn chat_and_god_mode() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#chat").await,
            ["Usage: #chat [Channel ID] [Message]"]
        );
        assert_eq!(
            run(&mut s, a, "#chat 5 hello").await,
            ["World server is disconnected."]
        );
        assert_eq!(
            run(&mut s, a, "#set god_mode").await,
            ["Usage: #set god_mode [on|off]"]
        );
        let r = run(&mut s, a, "#set god_mode on").await;
        assert_eq!(
            r.last().unwrap(),
            "Turning God Mode on for yourself, zone for GM Speed to take effect."
        );
        assert!(s.entity.clients[&a].gminvul);
    }
}
