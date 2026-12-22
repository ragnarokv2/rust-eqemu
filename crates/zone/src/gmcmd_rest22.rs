//! #set motd / server_locked / auto_login and #show ip_lookup / client_version_summary / auto_login
//! (zone/gm_commands/set and show, upstream 1d9cb5c). The world packets are built by hand.
//! Not ported: the `old_command` entity variable of `#set server_locked` (the old #lock and #unlock aliases
//! set it; the port has no entity variables on a client).

use crate::Server;
use crate::gmcmd::{Sep, to_bool};
use crate::gmcmd_cmds::{Tgt, escape};

/// ServerOP_Motd, ServerOP_Lock, ServerOP_IPLookup, ServerOP_ClientVersionSummary
const OP_MOTD: u16 = 0x001C;
const OP_LOCK: u16 = 0x001B;
const OP_IP_LOOKUP: u16 = 0x002A;
const OP_CLIENT_VERSION_SUMMARY: u16 = 0x0215;

/// strn0cpy into a zero filled field
fn put(buf: &mut [u8], at: usize, len: usize, s: &[u8]) {
    let n = s.len().min(len - 1);
    buf[at..at + n].copy_from_slice(&s[..n]);
}

impl Server {
    pub(crate) async fn run_sub_rest22(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "SetMOTD" => self.set_motd(id, sep),
            "SetServerLocked" => self.set_server_locked(id, sep),
            "SetAutoLogin" => self.set_auto_login(id, sep).await,
            "ShowIPLookup" => self.show_ip_lookup(id, sep),
            "ShowClientVersionSummary" => self.show_client_version_summary(id),
            "ShowAutoLogin" => self.show_auto_login(id).await,
            _ => return false,
        }
        true
    }

    fn caller_name(&self, id: u16) -> Vec<u8> {
        self.entity
            .clients
            .get(&id)
            .map(|c| c.name.clone())
            .unwrap_or_default()
    }

    fn set_motd(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set motd [Message]");
            return;
        }
        let mut p = vec![0u8; 576];
        put(&mut p, 0, 64, &self.caller_name(id));
        put(&mut p, 64, 512, &eq_db_repos::latin1_encode(&sep.plus(2)));
        self.world.send(OP_MOTD, &p);
    }

    fn set_server_locked(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 {
            self.gm_msg(id, "Usage: #set server_locked [on|off]");
            return;
        }
        let mut p = vec![0u8; 65];
        put(
            &mut p,
            0,
            64,
            &crate::chat::clean_mob_name(&self.caller_name(id)),
        );
        p[64] = u8::from(to_bool(&sep.a(2)));
        self.world.send(OP_LOCK, &p);
    }

    fn show_ip_lookup(&mut self, id: u16, sep: &Sep) {
        let query = eq_db_repos::latin1_encode(&sep.plus(2));
        let admin = self.entity.clients.get(&id).map_or(0, |c| c.admin);
        let mut p = vec![0u8; 66];
        put(&mut p, 0, 64, &self.caller_name(id));
        p[64..66].copy_from_slice(&admin.to_le_bytes());
        if !query.is_empty() {
            p.extend_from_slice(&query);
            p.push(0);
        }
        self.world.send(OP_IP_LOOKUP, &p);
    }

    fn show_client_version_summary(&mut self, id: u16) {
        let mut p = vec![0u8; 64];
        put(&mut p, 0, 64, &self.caller_name(id));
        self.world.send(OP_CLIENT_VERSION_SUMMARY, &p);
    }

    /// the account of the target (a GM's client target, else the caller)
    fn auto_login_target(&self, id: u16) -> u16 {
        let gm = self.entity.clients.get(&id).is_some_and(|c| c.get_gm());
        match self.gm_target(id) {
            Some(Tgt::Client(t)) if gm => t,
            _ => id,
        }
    }

    async fn set_auto_login(&mut self, id: u16, sep: &Sep) {
        if !self.rules.b("World:EnableAutoLogin") {
            self.gm_msg(id, "Auto login is disabled.");
            return;
        }
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #set auto_login [0|1]");
            self.gm_msg(id, "0 = Disable auto login for your account");
            self.gm_msg(id, "1 = Set auto login character to your current character");
            return;
        }
        let t = self.auto_login_target(id);
        let d = self.target_desc(id, Tgt::Client(t), false);
        let (account, name) = self.entity.clients.get(&t).map_or((0, String::new()), |c| {
            (c.account_id, eq_db_repos::latin1_decode(&c.name))
        });
        let found = !self
            .db
            .raw(&format!(
                "SELECT id FROM {} WHERE id = {account}",
                self.db.t("account")
            ))
            .await
            .is_empty();
        if !found {
            self.gm_msg(id, &format!("Failed to find an account entry for {d}."));
            return;
        }
        let name = if to_bool(&sep.a(2)) {
            name
        } else {
            String::new()
        };
        if !self
            .gm_write(
                id,
                &format!(
                    "UPDATE {} SET auto_login_charname = '{}' WHERE id = {account}",
                    self.db.t("account"),
                    escape(&name)
                ),
            )
            .await
        {
            return;
        }
        self.gm_msg(
            id,
            &format!("Auto login character has been set to '{name}' for {d}."),
        );
    }

    async fn show_auto_login(&mut self, id: u16) {
        if !self.rules.b("World:EnableAutoLogin") {
            self.gm_msg(id, "Auto login is disabled.");
            return;
        }
        let t = self.auto_login_target(id);
        let d = self.target_desc(id, Tgt::Client(t), false);
        let account = self.entity.clients.get(&t).map_or(0, |c| c.account_id);
        let rows = self
            .db
            .raw(&format!(
                "SELECT auto_login_charname FROM {} WHERE id = {account}",
                self.db.t("account")
            ))
            .await;
        let Some(r) = rows.first() else {
            self.gm_msg(id, &format!("Failed to find an account entry for {d}."));
            return;
        };
        let n = crate::db::cell(r, 0).unwrap_or_default();
        self.gm_msg(
            id,
            &format!("Auto login character for {d} is set to '{n}'."),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn usage_and_disabled_answers() {
        let (mut s, a, _b) = gm();
        assert_eq!(
            run(&mut s, a, "#set motd").await,
            ["Usage: #set motd [Message]"]
        );
        assert_eq!(
            run(&mut s, a, "#set server_locked").await,
            ["Usage: #set server_locked [on|off]"]
        );
        assert_eq!(
            run(&mut s, a, "#show auto_login").await,
            ["Auto login is disabled."]
        );
        assert_eq!(
            run(&mut s, a, "#set auto_login 1").await,
            ["Auto login is disabled."]
        );
        // the world packets leave without a link and without an answer
        assert!(run(&mut s, a, "#set motd hello").await.is_empty());
        assert!(run(&mut s, a, "#show ip_lookup 127.0.0.1").await.is_empty());
        assert!(
            run(&mut s, a, "#show client_version_summary")
                .await
                .is_empty()
        );
    }
}
