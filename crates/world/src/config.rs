//! WorldConfig / EQEmuConfig::parse_config: the keys world reads from eqemu_config.json.

use eq_db_repos::ext::{to_int, to_uint};
use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub struct LoginConfig {
    pub host: String,
    pub port: u16,
    pub account: String,
    pub password: String,
    pub legacy: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub short_name: String,
    pub long_name: String,
    pub world_address: String,
    pub local_address: String,
    pub max_clients: i32,
    pub shared_key: String,
    /// server.directories.logs
    pub logs_dir: String,
    pub logins: Vec<LoginConfig>,
    pub locked: bool,
    pub world_ip: String,
    pub world_tcp_port: u16,
    /// server.world.bind_address (Rust-only, default all interfaces): the servertalk TCP listener and the client UDP socket
    pub bind_address: String,
    /// server.world.max_sessions_per_address (Rust-only, default 1024): the client sessions one address may hold,
    /// so that it cannot take all of them; raise it where a proxy gives every player one address
    pub max_sessions_per_address: usize,
    pub telnet_enabled: bool,
    pub telnet_ip: String,
    pub telnet_port: u16,
    pub ucs_host: String,
    pub ucs_port: u16,
    pub default_status: i16,
    pub zone_port_low: u16,
    pub zone_port_high: u16,
    pub db_host: String,
    pub db_port: u16,
    pub db_user: String,
    pub db_pass: String,
    pub db_name: String,
    pub content_db_host: String,
    /// server.content_database port (0: the MySQL default), username, db
    pub content_db_port: u16,
    pub content_db_user: String,
    pub content_db_name: String,
    /// server.auto_database_updates (anything but "true" turns the updates off)
    pub auto_database_updates: bool,
    /// WorldConfig: UpdateStats is always true (the constructor sets it; nothing reads it from file)
    pub update_stats: bool,
    pub opcodes_dir: String,
    /// server.metrics.port (Rust-only, 0 or absent = metrics off)
    pub metrics_port: u16,
    /// server.api.port (Rust-only, 0 or absent = no event feed and no bazaar pages)
    pub api_port: u16,
}

/// `json.get(key, default).asString()`: strings as-is, numbers/bools as their text, null -> default.
fn get(v: &Value, path: &[&str], default: &str) -> String {
    let mut cur = v;
    for p in path {
        match cur.get(p) {
            Some(n) => cur = n,
            None => return default.to_string(),
        }
    }
    match cur {
        Value::String(s) => s.clone(),
        Value::Null => default.to_string(),
        other => other.to_string(),
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, String> {
        let j: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let g = |p: &[&str], d: &str| get(&j, p, d);
        let mut c = Config {
            short_name: g(&["server", "world", "shortname"], ""),
            long_name: g(&["server", "world", "longname"], ""),
            world_address: g(&["server", "world", "address"], ""),
            local_address: g(&["server", "world", "localaddress"], ""),
            max_clients: to_int(&g(&["server", "world", "maxclients"], "-1")),
            shared_key: g(&["server", "world", "key"], ""),
            logs_dir: g(&["server", "directories", "logs"], "logs/"),
            locked: g(&["server", "world", "locked"], "false") == "true",
            world_ip: g(&["server", "world", "tcp", "ip"], "127.0.0.1"),
            world_tcp_port: to_uint(&g(&["server", "world", "tcp", "port"], "9000")) as u16,
            bind_address: g(&["server", "world", "bind_address"], "0.0.0.0"),
            max_sessions_per_address: to_uint(&g(
                &["server", "world", "max_sessions_per_address"],
                "1024",
            ))
            .max(1) as usize,
            telnet_enabled: g(&["server", "world", "telnet", "enabled"], "false") == "true",
            telnet_ip: g(&["server", "world", "telnet", "ip"], "127.0.0.1"),
            telnet_port: to_uint(&g(&["server", "world", "telnet", "port"], "9001")) as u16,
            ucs_host: g(&["server", "ucs", "host"], "eqchat.eqemulator.net"),
            ucs_port: to_uint(&g(&["server", "ucs", "port"], "7778")) as u16,
            default_status: to_uint(&g(&["server", "zones", "defaultstatus"], "0")) as i16,
            zone_port_low: to_uint(&g(&["server", "zones", "ports", "low"], "7000")) as u16,
            zone_port_high: to_uint(&g(&["server", "zones", "ports", "high"], "7999")) as u16,
            db_host: g(&["server", "database", "host"], "localhost"),
            db_port: to_uint(&g(&["server", "database", "port"], "3306")) as u16,
            db_user: g(&["server", "database", "username"], "eq"),
            db_pass: g(&["server", "database", "password"], "eq"),
            db_name: g(&["server", "database", "db"], "eq"),
            content_db_host: g(&["server", "content_database", "host"], ""),
            content_db_port: to_uint(&g(&["server", "content_database", "port"], "0")) as u16,
            content_db_user: g(&["server", "content_database", "username"], ""),
            content_db_name: g(&["server", "content_database", "db"], ""),
            auto_database_updates: g(&["server", "auto_database_updates"], "true") == "true",
            update_stats: true,
            opcodes_dir: g(&["server", "directories", "opcodes"], "./"),
            metrics_port: to_uint(&g(&["server", "metrics", "port"], "0")) as u16,
            api_port: to_uint(&g(&["server", "api", "port"], "0")) as u16,
            logins: vec![],
        };
        let world = &j["server"]["world"];
        let login = |o: &Value| {
            let host = get(o, &["host"], "login.eqemulator.net");
            LoginConfig {
                port: to_uint(&get(o, &["port"], "5998")) as u16,
                account: get(o, &["account"], ""),
                password: get(o, &["password"], ""),
                // "at least today, this is wrong a majority of the time"
                legacy: get(o, &["legacy"], "0") == "1" || host.contains("login.eqemulator.net"),
                host,
            }
        };
        if world["loginserver"].is_object() {
            // RegisterLoginservers: LoginCount == 0 adds it only when the host is not empty
            let l = login(&world["loginserver"]);
            if !l.host.is_empty() {
                c.logins.push(l);
            }
        } else {
            for i in 1..=100 {
                let o = &world[format!("loginserver{i}")];
                if !o.is_object() {
                    break;
                }
                let l = login(o);
                if !l.host.is_empty() {
                    c.logins.push(l);
                }
            }
        }
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_like_eqemu_config() {
        let c = Config::parse(
            r#"{"server":{"world":{"shortname":"s","longname":"L","key":"k","tcp":{"port":"9100"},
            "loginserver1":{"host":"127.0.0.1","port":"5998","account":"a","password":"p","legacy":"0"},
            "loginserver2":{"host":"login.eqemulator.net"}},"zones":{"ports":{"low":"7000","high":7100}}}}"#,
        )
        .unwrap();
        assert_eq!((c.short_name.as_str(), c.world_tcp_port), ("s", 9100));
        assert_eq!(c.max_clients, -1);
        assert_eq!((c.zone_port_low, c.zone_port_high), (7000, 7100));
        assert_eq!(c.logins.len(), 2);
        assert!(!c.logins[0].legacy && c.logins[1].legacy);
        assert_eq!(c.logins[1].port, 5998);
        assert_eq!(c.ucs_host, "eqchat.eqemulator.net");
        // metrics are off unless server.metrics.port is set
        assert_eq!(c.metrics_port, 0);
        let c = Config::parse(r#"{"server":{"metrics":{"port":9100}}}"#).unwrap();
        assert_eq!(c.metrics_port, 9100);
        // and so are the event feed and the bazaar pages, with server.api.port
        assert_eq!(c.api_port, 0);
        let c = Config::parse(r#"{"server":{"api":{"port":"9101"}}}"#).unwrap();
        assert_eq!((c.api_port, c.metrics_port), (9101, 0));
    }
}
