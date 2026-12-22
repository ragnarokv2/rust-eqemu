//! Connection options matching DBcore::Open: CLIENT_FOUND_ROWS (so UpdateOne counts matched rows,
//! not changed rows) and the connection charset.
//!
//! Charset: upstream's DBcore never sets one, so its libmariadb (vcpkg 3.4.x) talks utf8mb4. Text is
//! still handled as raw bytes ([`crate::latin1_decode`]), so on that link a latin1 column's 0xE9 reaches
//! the program as the two bytes C3 A9, exactly as in C++. A fork linked against libmariadb 3.1 talks
//! latin1 instead; it calls [`set_connection_charset`] once at start-up (the one option).

use mysql_async::{OptsBuilder, Pool};
use std::sync::RwLock;

/// Upstream's connection charset (the public default).
pub const UPSTREAM_CHARSET: &str = "utf8mb4";

static CHARSET: RwLock<&'static str> = RwLock::new(UPSTREAM_CHARSET);

/// Override the charset every connection built by this crate (and [`with_charset`]) uses. Call before
/// opening any pool.
pub fn set_connection_charset(charset: &'static str) {
    *CHARSET.write().unwrap() = charset;
}

pub fn connection_charset() -> &'static str {
    *CHARSET.read().unwrap()
}

/// `SET NAMES <charset>` on every connection of `o`. `setup`, not `init`: init runs once per
/// connection, and the pool's COM_RESET_CONNECTION on every check-in would reset the charset.
pub fn with_charset(o: OptsBuilder) -> OptsBuilder {
    o.setup(vec![format!("SET NAMES {}", connection_charset())])
}

pub fn opts(host: &str, port: u16, user: &str, pass: &str, db: &str) -> OptsBuilder {
    with_charset(OptsBuilder::default())
        .ip_or_hostname(host.to_string())
        .tcp_port(port)
        .user(Some(user))
        .pass(Some(pass))
        .db_name(Some(db))
        .client_found_rows(true)
        // a host that went silent is noticed: its connections fail instead of staying open
        .tcp_keepalive(Some(std::time::Duration::from_secs(30)))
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

/// A database test that was told where the server is (`EQEMU_SERVER_DIR`, whose `eqemu_config.json` was read) but
/// whose database does not answer: it fails, where it used to skip. A dead local database must not look like a pass
/// (the tests ran in seconds and all were green). Without `EQEMU_SERVER_DIR` the tests still skip.
pub fn database_unreachable(what: &str) -> ! {
    panic!(
        "{what}: EQEMU_SERVER_DIR is set but its database is not reachable; start it (crates/eq-bot/acceptance-db.sh) \
         or unset EQEMU_SERVER_DIR to skip the database tests"
    )
}

#[cfg(test)]
mod keepalive_tests {
    #[test]
    fn a_connection_is_kept_alive() {
        let o: mysql_async::Opts = super::opts("h", 1, "u", "p", "d").into();
        assert_eq!(o.tcp_keepalive(), Some(std::time::Duration::from_secs(30)));
    }
}

#[cfg(test)]
mod unreachable_tests {
    /// the failure a database test makes when `EQEMU_SERVER_DIR` is set and its database does not answer
    #[test]
    #[should_panic(expected = "EQEMU_SERVER_DIR is set but its database is not reachable")]
    fn an_unreachable_database_fails_the_test() {
        super::database_unreachable("a test");
    }
}
