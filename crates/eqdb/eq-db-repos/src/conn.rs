//! Connection options matching DBcore::Open: CLIENT_FOUND_ROWS (so UpdateOne counts matched rows,
//! not changed rows) and a latin1 connection (libmariadb 3.1's default, which the C++ never overrides).

use mysql_async::{OptsBuilder, Pool};

pub fn opts(host: &str, port: u16, user: &str, pass: &str, db: &str) -> OptsBuilder {
    OptsBuilder::default()
        .ip_or_hostname(host.to_string())
        .tcp_port(port)
        .user(Some(user))
        .pass(Some(pass))
        .db_name(Some(db))
        .client_found_rows(true)
        // setup, not init: init runs once per connection, and the pool's COM_RESET_CONNECTION
        // on every check-in would put the charset back to utf8mb4
        .setup(vec!["SET NAMES latin1"])
}

/// Options from `server.database` of an eqemu_config.json.
pub fn opts_from_eqemu_config(path: &str) -> Result<OptsBuilder, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let j: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    let d = &j["server"]["database"];
    let s = |k: &str| d[k].as_str().unwrap_or_default().to_string();
    let port = d["port"]
        .as_u64()
        .or_else(|| d["port"].as_str().and_then(|p| p.parse().ok()))
        .unwrap_or(3306);
    Ok(opts(
        &s("host"),
        port as u16,
        &s("username"),
        &s("password"),
        &s("db"),
    ))
}

pub fn pool_from_eqemu_config(path: &str) -> Result<Pool, String> {
    opts_from_eqemu_config(path).map(Pool::new)
}
