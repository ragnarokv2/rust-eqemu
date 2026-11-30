//! The eqemu_config.json fields queryservconfig/EQEmuConfig reads, with the same defaults.

use serde_json::Value;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct DbCfg {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub shared_key: String,
    pub world_ip: String,
    pub world_port: u16,
    pub qs_port: u16,
    /// server.queryserver.bind_address (Rust-only, default all interfaces)
    pub bind_address: String,
    pub db: DbCfg,
    pub qs_db: DbCfg,
    /// server.directories.logs
    pub logs_dir: String,
}

/// jsoncpp get(k, default).asString(): numbers and bools are accepted as text too.
fn g(v: &Value, k: &str, d: &str) -> String {
    match &v[k] {
        Value::String(s) => s.clone(),
        Value::Number(x) => x.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => d.into(),
    }
}

/// Strings::ToUnsignedInt (0 on junk), narrowed to a port.
fn port(v: &Value, k: &str, d: &str) -> u16 {
    g(v, k, d).trim().parse().unwrap_or(0)
}

fn db(v: &Value) -> DbCfg {
    DbCfg {
        host: g(v, "host", "localhost"),
        port: port(v, "port", "3306"),
        user: g(v, "username", "eq"),
        pass: g(v, "password", "eq"),
        name: g(v, "db", "eq"),
    }
}

/// `path` is the server directory (eqemu_config.json inside it) or the file itself.
pub fn load(path: &Path) -> Result<Config, String> {
    let file = if path.is_dir() {
        path.join("eqemu_config.json")
    } else {
        path.to_path_buf()
    };
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let j: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let s = &j["server"];
    let w = &s["world"];
    Ok(Config {
        shared_key: g(w, "key", ""),
        world_ip: g(&w["tcp"], "ip", "127.0.0.1"),
        world_port: port(&w["tcp"], "port", "9000"),
        qs_port: port(&s["queryserver"], "port", "9500"),
        bind_address: g(&s["queryserver"], "bind_address", "0.0.0.0"),
        db: db(&s["database"]),
        qs_db: db(&s["qsdatabase"]),
        logs_dir: g(&s["directories"], "logs", "logs/"),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn defaults_and_values() {
        let dir = std::env::temp_dir().join(format!("rustqs_cfg_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("eqemu_config.json");
        std::fs::write(&f, r#"{"server":{"world":{"key":"k","tcp":{"port":"9100"}},"qsdatabase":{"port":3307,"db":"qs"}}}"#).unwrap();
        let c = super::load(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            (
                c.shared_key.as_str(),
                c.world_ip.as_str(),
                c.world_port,
                c.qs_port
            ),
            ("k", "127.0.0.1", 9100, 9500)
        );
        assert_eq!(
            (c.qs_db.port, c.qs_db.name.as_str(), c.qs_db.user.as_str()),
            (3307, "qs", "eq")
        );
        assert_eq!((c.db.host.as_str(), c.db.port), ("localhost", 3306));
    }
}
