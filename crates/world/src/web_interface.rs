//! `WebInterface` (world/web_interface.cpp, web_interface_eqw.cpp): the JSON calls of a servertalk
//! connection that identified as "WebInterface" (ServerOP_WebInterfaceCall), answered on the same opcode.
//!
//! The C++ keeps a WebInterfaceList (WebInterfaceList::AddConnection /
//! WebInterfaceList::RemoveConnection, at the
//! handshake and the disconnect) of WebInterface objects (WebInterface::WebInterface), each with a
//! method table filled by RegisterEQW (WebInterface::AddCall). Here the connection's ident is the
//! list, the `match` in `web_interface_call` is the table (EQW__GetConfig, EQW__IsLocked, EQW__Lock,
//! EQW__Unlock, EQW__GetPlayerCount, EQW__GetZoneCount, EQW__GetLauncherCount,
//! EQW__GetLoginServerCount), and the answer goes to the calling connection
//! (WebInterface::SendResponse / WebInterface::SendError; WebInterfaceList::SendResponse /
//! WebInterfaceList::SendError find it by its uuid).

use serde_json::{Value, json};

use crate::ops;
use crate::world::{ConnId, World};

impl World {
    /// `WebInterface::OnCall`: `{"method": .., "params": .., "id": ..}`; an unknown method is an error.
    pub(crate) fn web_interface_call(&mut self, id: ConnId, data: &[u8]) {
        // p.GetCString(0)
        let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
        let Ok(root) = serde_json::from_slice::<Value>(&data[..end]) else {
            return self.web_send(id, json!({"error": {"message": "Could not parse request"}}));
        };
        let method = root["method"].as_str().unwrap_or_default().to_string();
        if method.is_empty() {
            let msg = "Invalid request: method not supplied";
            return self.web_send(id, json!({"error": {"message": msg}}));
        }
        let call_id = match &root["id"] {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        let params = &root["params"];
        let response = match method.as_str() {
            "EQW::GetConfig" => match params.as_array().map(Vec::as_slice) {
                Some([Value::String(name)]) => Value::String(self.config_by_name(name)),
                _ => return self.web_error(id, "EBADPARAMS", &call_id),
            },
            "EQW::IsLocked" => Value::Bool(self.cfg.locked),
            "EQW::Lock" | "EQW::Unlock" => {
                self.cfg.locked = method == "EQW::Lock";
                self.ls_send_status_all();
                json!({"status": "complete"})
            }
            "EQW::GetPlayerCount" => json!(self.numplayers),
            "EQW::GetZoneCount" => json!(self.zs.len()),
            "EQW::GetLauncherCount" => json!(self.launchers.active.len()),
            "EQW::GetLoginServerCount" => json!(self.ls.len()),
            _ => return self.web_error(id, "Invalid request: method not found", &call_id),
        };
        let mut out = json!({ "response": response });
        if !call_id.is_empty() {
            out["id"] = Value::String(call_id);
        }
        self.web_send(id, out);
    }

    fn web_error(&self, id: ConnId, message: &str, call_id: &str) {
        self.web_send(id, json!({"id": call_id, "error": {"message": message}}));
    }

    /// `WebInterface::Send`: the JSON text, NUL ended (PutString of a DynamicPacket)
    fn web_send(&self, id: ConnId, v: Value) {
        let mut b = v.to_string().into_bytes();
        b.push(0);
        self.conn_send(id, ops::WebInterfaceCall, &b);
    }

    /// `WorldConfig::GetByName` / `EQEmuConfig::GetByName` for the keys this world reads ("" for others).
    /// The passwords are not handed out (upstream answers them to any web interface connection).
    fn config_by_name(&self, name: &str) -> String {
        let c = &self.cfg;
        let login = c.logins.first();
        match name {
            "ShortName" => c.short_name.clone(),
            "LongName" => c.long_name.clone(),
            "WorldAddress" => c.world_address.clone(),
            "LoginHost" => login.map(|l| l.host.clone()).unwrap_or_default(),
            "LoginAccount" => login.map(|l| l.account.clone()).unwrap_or_default(),
            "LoginPort" => login.map(|l| l.port.to_string()).unwrap_or_default(),
            "LoginLegacy" => login
                .map(|l| i32::from(l.legacy).to_string())
                .unwrap_or_default(),
            "Locked" => if c.locked { "true" } else { "false" }.into(),
            "WorldTCPPort" => c.world_tcp_port.to_string(),
            "WorldIP" => c.world_ip.clone(),
            "TelnetTCPPort" => c.telnet_port.to_string(),
            "TelnetIP" => c.telnet_ip.clone(),
            "TelnetEnabled" => if c.telnet_enabled { "true" } else { "false" }.into(),
            "ChatHost" | "MailHost" => c.ucs_host.clone(),
            "ChatPort" | "MailPort" => c.ucs_port.to_string(),
            "DatabaseHost" => c.db_host.clone(),
            "DatabaseUsername" => c.db_user.clone(),
            "DatabaseDB" => c.db_name.clone(),
            "DatabasePort" => c.db_port.to_string(),
            "LogDir" => c.logs_dir.clone(),
            "UpdateStats" => if c.update_stats { "true" } else { "false" }.into(),
            _ => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::db::Db;
    use crate::rules::Rules;
    use crate::world::Conn;
    use tokio::sync::mpsc::unbounded_channel;

    /// ServerOP_WebInterfaceCall: EQW::IsLocked / Lock / GetConfig / GetZoneCount answer with the request's id,
    /// a bad parameter list and an unknown method answer errors, a password is not handed out. Before, a web
    /// interface connection was left idle.
    #[test]
    fn web_interface_calls_answer_as_json() {
        let cfg = Config::parse(
            r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
            "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}}}}"#,
        )
        .unwrap();
        let (tx, _rx) = unbounded_channel();
        let mut w = World::new(cfg, Rules::default(), Db::offline(), tx);
        let (tx, mut rx) = unbounded_channel();
        let conn = Conn {
            tx,
            kill: None,
            ident: Some(b"WebInterface".to_vec()),
            peer: "127.0.0.1:1".parse().unwrap(),
        };
        w.conns.insert(9, conn);
        let mut call = |w: &mut World, req: &str| {
            let mut d = req.as_bytes().to_vec();
            d.push(0);
            w.web_interface_call(9, &d);
            let p = rx.try_recv().unwrap();
            // the frame (size, kind) around the message (size, opcode, the NUL ended JSON)
            let (op, d) = eq_servertalk::parse_message(&p[5..]).unwrap();
            assert_eq!(op, ops::WebInterfaceCall);
            serde_json::from_slice::<Value>(&d[..d.len() - 1]).unwrap()
        };
        let r = call(&mut w, r#"{"method":"EQW::IsLocked","id":"1"}"#);
        assert_eq!(r, json!({"id": "1", "response": false}));
        call(&mut w, r#"{"method":"EQW::Lock","id":"2"}"#);
        assert!(w.cfg.locked);
        let r = call(
            &mut w,
            r#"{"method":"EQW::GetConfig","params":["LongName"],"id":"3"}"#,
        );
        assert_eq!(r["response"], "Test");
        let r = call(
            &mut w,
            r#"{"method":"EQW::GetConfig","params":["LoginPassword"]}"#,
        );
        assert_eq!(r, json!({"response": ""}));
        let r = call(&mut w, r#"{"method":"EQW::GetConfig","id":"4"}"#);
        assert_eq!(r["error"]["message"], "EBADPARAMS");
        assert_eq!(
            call(&mut w, r#"{"method":"EQW::GetZoneCount"}"#)["response"],
            0
        );
        let r = call(&mut w, r#"{"method":"Nope","id":"5"}"#);
        assert_eq!(r["error"]["message"], "Invalid request: method not found");
        let r = call(&mut w, "not json");
        assert_eq!(r["error"]["message"], "Could not parse request");
    }
}
