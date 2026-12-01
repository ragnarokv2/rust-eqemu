//! The slice of common/eqemu_config.cpp these two programs read.
use serde_json::Value;
use std::path::PathBuf;

/// common/eqemu_config.cpp: `launcher.exe` defaults to `zone.exe` on Windows and `./zone` elsewhere
#[cfg(windows)]
pub const DEFAULT_ZONE_EXE: &str = "zone.exe";
#[cfg(not(windows))]
pub const DEFAULT_ZONE_EXE: &str = "./zone";

#[derive(Debug, Clone)]
pub struct Config {
    pub shared_key: String,
    pub world_ip: String,
    pub world_tcp_port: u16,
    pub db_host: String,
    pub db_port: u16,
    pub db_user: String,
    pub db_password: String,
    pub db_name: String,
    pub content_db_host: String,
    pub content_db_port: u16,
    pub content_db_user: String,
    pub content_db_password: String,
    pub content_db_name: String,
    pub shared_mem_dir: String,
    /// directories.logs
    pub logs_dir: String,
    pub zone_exe: String,
    pub log_prefix: String,
    pub log_suffix: String,
    pub restart_wait: u32,
    pub terminate_wait: u32,
    pub initial_boot_wait: u32,
    pub zone_boot_interval: u32,
}

/// jsoncpp `get(key, default).asString()`: numbers and bools become strings.
fn get(root: &Value, path: &[&str], default: &str) -> String {
    let mut v = root;
    for p in path {
        match v.get(p) {
            Some(x) => v = x,
            None => return default.to_string(),
        }
    }
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => default.to_string(),
    }
}

/// File::FindEqemuConfigPath: the current directory, then its parent.
pub fn find_config() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    [
        cwd.join("eqemu_config.json"),
        cwd.join("..").join("eqemu_config.json"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// The folder holding eqemu_config.json (the current directory when it is not found).
pub fn server_dir() -> PathBuf {
    find_config()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_default()
}

impl Config {
    pub fn load() -> Result<Config, String> {
        let path = find_config().ok_or("eqemu_config.json not found in . or ..")?;
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        let r: Value = serde_json::from_str(text).map_err(|e| format!("bad config json: {e}"))?;
        let s = |p: &[&str], d: &str| get(&r, &[&["server"][..], p].concat(), d);
        // Strings::ToUnsignedInt / ToInt semantics (bad text -> 0), as the C++ does.
        let port = |p: &[&str], d: &str| crate::strings::to_uint(s(p, d).as_bytes()) as u16;
        let ms = |p: &[&str], d: &str| crate::strings::to_int(s(p, d).as_bytes()) as u32;
        Ok(Config {
            shared_key: s(&["world", "key"], ""),
            world_ip: s(&["world", "tcp", "ip"], "127.0.0.1"),
            world_tcp_port: port(&["world", "tcp", "port"], "9000"),
            db_host: s(&["database", "host"], "localhost"),
            db_port: port(&["database", "port"], "3306"),
            db_user: s(&["database", "username"], "eq"),
            db_password: s(&["database", "password"], "eq"),
            db_name: s(&["database", "db"], "eq"),
            content_db_host: s(&["content_database", "host"], ""),
            content_db_port: port(&["content_database", "port"], "0"),
            content_db_user: s(&["content_database", "username"], ""),
            content_db_password: s(&["content_database", "password"], ""),
            content_db_name: s(&["content_database", "db"], ""),
            shared_mem_dir: s(&["directories", "shared_memory"], "shared/"),
            logs_dir: s(&["directories", "logs"], "logs/"),
            zone_exe: s(&["launcher", "exe"], DEFAULT_ZONE_EXE),
            log_prefix: s(&["launcher", "logprefix"], "logs/zone-"),
            log_suffix: s(&["launcher", "logsuffix"], ".log"),
            restart_wait: ms(&["launcher", "timers", "restart"], "10000"),
            terminate_wait: ms(&["launcher", "timers", "reterminate"], "10000"),
            initial_boot_wait: ms(&["launcher", "timers", "initial"], "20000"),
            zone_boot_interval: ms(&["launcher", "timers", "interval"], "2000"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_number_values() {
        let c = Config::parse(
            r#"{"server":{"world":{"tcp":{"port":9100}},"launcher":{"timers":{"restart":"500"}}}}"#,
        )
        .unwrap();
        assert_eq!(c.world_tcp_port, 9100);
        assert_eq!(c.world_ip, "127.0.0.1");
        assert_eq!(c.restart_wait, 500);
        assert_eq!(c.initial_boot_wait, 20000);
        assert_eq!(c.zone_exe, DEFAULT_ZONE_EXE);
        assert_eq!(c.shared_mem_dir, "shared/");
    }
}
