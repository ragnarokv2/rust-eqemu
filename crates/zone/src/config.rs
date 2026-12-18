//! ZoneConfig (zone/zone_config.h on EQEmuConfig, common/eqemu_config.cpp): the eqemu_config.json
//! fields zone reads, with the same defaults.

use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct DbCfg {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub name: String,
    /// server.database.pool_min / pool_max / pool_idle_seconds (Rust-only; 0 or absent = the defaults of
    /// `Db::pool_opts`): the connections this process keeps open, the most it opens, and how long an idle one above
    /// the minimum is kept
    pub pool_min: usize,
    pub pool_max: usize,
    pub pool_idle_secs: u64,
}

impl DbCfg {
    /// The pool of a zone that is a thread of a process with other zones (`rust-server`): each zone has a
    /// pool of its own, so the defaults of a zone process (10 connections kept for good, idle ones for
    /// 120 s) times the zones went past MariaDB's `max_connections` (151) at 16 zones. A zone keeps one
    /// connection and gives the ones a zone-in burst opened back after `HOSTED_POOL_IDLE_SECS`; what the
    /// config sets stays.
    pub fn hosted(mut self) -> DbCfg {
        if self.pool_min == 0 {
            self.pool_min = 1;
        }
        if self.pool_idle_secs == 0 {
            self.pool_idle_secs = HOSTED_POOL_IDLE_SECS;
        }
        self
    }
}

/// How long a zone thread keeps an idle connection above its one.
pub const HOSTED_POOL_IDLE_SECS: u64 = 10;

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub dir: PathBuf,
    pub shared_key: String,
    pub world_ip: String,
    pub world_tcp_port: u16,
    /// server.world.address / localaddress (sent to world in ServerConnectInfo)
    pub world_address: String,
    pub local_address: String,
    pub telnet_ip: String,
    pub qs_host: String,
    pub qs_port: u16,
    /// server.ucs.host / port and server.world.shortname (the chat server the client is told of)
    pub ucs_host: String,
    pub ucs_port: u16,
    pub short_name: String,
    /// server.auto_database_updates (anything but "true" turns the check off)
    pub auto_database_updates: bool,
    pub db: DbCfg,
    /// Multi-tenancy content database; `None` = the same database (content_db.SetMySQL(database)).
    pub content_db: Option<DbCfg>,
    pub patch_dir: String,
    pub map_dir: String,
    pub shared_mem_dir: String,
    /// server.directories.logs
    pub logs_dir: String,
    /// server.directories.quests / lua_modules (PathManager quest and Lua module paths)
    pub quest_dir: String,
    pub lua_module_dir: String,
    /// ZoneConfig::ZonePort: 0 until the command line or world sets it.
    pub zone_port: u16,
    /// server.zones.bind_address (Rust-only, default all interfaces): the client UDP socket
    pub bind_address: String,
    /// server.metrics.port (Rust-only, 0 or absent = metrics off) and server.zones.ports.low
    pub metrics_port: u16,
    pub zone_port_low: u16,
    /// server.zones.quest_watch (Rust-only, default off): reload a quest script when its file changes
    pub quest_watch: bool,
}

/// jsoncpp `get(k, default).asString()`: numbers and bools are accepted as text too.
fn g(v: &Value, k: &str, d: &str) -> String {
    match &v[k] {
        Value::String(s) => s.clone(),
        Value::Number(x) => x.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => d.into(),
    }
}

/// Strings::ToUnsignedInt (0 on junk), narrowed to a port like the C++ uint16 members.
fn port(v: &Value, k: &str, d: &str) -> u16 {
    g(v, k, d).trim().parse::<u32>().unwrap_or(0) as u16
}

fn db(v: &Value, def: &str) -> DbCfg {
    DbCfg {
        host: g(v, "host", if def.is_empty() { "" } else { "localhost" }),
        port: port(v, "port", if def.is_empty() { "0" } else { "3306" }),
        user: g(v, "username", def),
        pass: g(v, "password", def),
        name: g(v, "db", def),
        pool_min: g(v, "pool_min", "0").trim().parse().unwrap_or(0),
        pool_max: g(v, "pool_max", "0").trim().parse().unwrap_or(0),
        pool_idle_secs: g(v, "pool_idle_seconds", "0").trim().parse().unwrap_or(0),
    }
}

impl Config {
    /// `path` is the server directory (eqemu_config.json inside it) or the file itself.
    pub fn load(path: &Path) -> Result<Config, String> {
        let file = if path.is_dir() {
            path.join("eqemu_config.json")
        } else {
            path.to_path_buf()
        };
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let j: Value =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(Self::from_json(&j, file.parent().unwrap_or(Path::new("."))))
    }

    pub fn from_json(j: &Value, dir: &Path) -> Config {
        let s = &j["server"];
        let w = &s["world"];
        let content = db(&s["content_database"], "");
        let d = &s["directories"];
        Config {
            dir: dir.to_path_buf(),
            shared_key: g(w, "key", ""),
            world_ip: g(&w["tcp"], "ip", "127.0.0.1"),
            world_tcp_port: port(&w["tcp"], "port", "9000"),
            world_address: g(w, "address", ""),
            local_address: g(w, "localaddress", ""),
            telnet_ip: g(&w["telnet"], "ip", "127.0.0.1"),
            qs_host: g(&s["queryserver"], "host", "localhost"),
            qs_port: port(&s["queryserver"], "port", "9500"),
            ucs_host: g(&s["ucs"], "host", "eqchat.eqemulator.net"),
            ucs_port: port(&s["ucs"], "port", "7778"),
            short_name: g(w, "shortname", ""),
            auto_database_updates: g(s, "auto_database_updates", "true") == "true",
            db: db(&s["database"], "eq"),
            content_db: (!content.host.is_empty()).then_some(content),
            patch_dir: g(d, "patches", "./"),
            map_dir: g(d, "maps", "Maps/"),
            shared_mem_dir: g(d, "shared_memory", "shared/"),
            logs_dir: g(d, "logs", "logs/"),
            quest_dir: g(d, "quests", "quests/"),
            lua_module_dir: g(d, "lua_modules", "lua_modules/"),
            zone_port: 0,
            bind_address: g(&s["zones"], "bind_address", "0.0.0.0"),
            metrics_port: port(&s["metrics"], "port", "0"),
            zone_port_low: port(&s["zones"]["ports"], "low", "7000"),
            quest_watch: g(&s["zones"], "quest_watch", "false") == "true",
        }
    }

    /// `PathManager::Init`'s `resolve_path(dir, fallback_dirs)`: the directory under the server directory (or the absolute
    /// one) when it exists, else the first fallback that exists, else the configured name as it is. So `Maps/` in the
    /// config finds a `maps/` folder (`File::Exists` is case sensitive on Linux).
    pub fn resolve_path(&self, dir: &str, fallbacks: &[&str]) -> PathBuf {
        let first = self.dir.join(dir);
        if first.exists() {
            return first;
        }
        for f in fallbacks {
            let p = self.dir.join(f);
            if p.exists() {
                return p;
            }
        }
        first
    }

    /// `PathManager::GetMapsPath`: `resolve_path(c->MapDir, {"maps", "Maps"})`
    pub fn maps_path(&self) -> PathBuf {
        self.resolve_path(&self.map_dir, &["maps", "Maps"])
    }

    /// `IPathfinder::Load`'s navmesh file: `<server>/maps/nav/<zone>.nav`, whatever `MapDir` says
    pub fn nav_path(&self, zone: &str) -> PathBuf {
        self.dir
            .join("maps")
            .join("nav")
            .join(format!("{zone}.nav"))
    }

    /// The RoF2 opcode file: PatchDir + "patch_RoF2.conf" (RegisterRoF2 in common/patches/rof2.cpp).
    pub fn rof2_opcodes_path(&self) -> PathBuf {
        self.dir.join(&self.patch_dir).join("patch_RoF2.conf")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server_dir(tag: &str, folders: &[&str]) -> Config {
        let d = std::env::temp_dir().join(format!("zz_maps_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for f in folders {
            std::fs::create_dir_all(d.join(f)).unwrap();
        }
        Config::from_json(&serde_json::json!({}), &d)
    }

    /// `PathManager::Init`: the default `MapDir` is "Maps/" and the folder of a Linux server is `maps/`: the maps are
    /// found there (the first existing of the config value, "maps", "Maps"), else the config value stays
    #[test]
    fn the_maps_folder_is_found_by_its_other_spellings() {
        let c = server_dir("lower", &["maps"]);
        assert_eq!(c.map_dir, "Maps/");
        assert_eq!(c.maps_path(), c.dir.join("maps"));
        let c = server_dir("exact", &["Maps", "maps"]);
        assert_eq!(c.maps_path(), c.dir.join("Maps/"));
        let c = server_dir("upper", &["Maps"]);
        assert_eq!(c.maps_path(), c.dir.join("Maps"));
        let mut c = server_dir("named", &["maps", "geometry"]);
        c.map_dir = "geometry".into();
        assert_eq!(c.maps_path(), c.dir.join("geometry"));
        c.map_dir = "nothing/".into();
        assert_eq!(
            c.maps_path(),
            c.dir.join("maps"),
            "a name that is not there: the fallbacks"
        );
        let c = server_dir("none", &[]);
        assert_eq!(
            c.maps_path(),
            c.dir.join("Maps/"),
            "nothing exists: the config value"
        );
        // an absolute MapDir that exists is used as it is
        let mut c = server_dir("abs", &["maps"]);
        let other = c.dir.join("elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        c.map_dir = other.to_string_lossy().into_owned();
        assert_eq!(c.maps_path(), other);
    }

    /// `IPathfinder::Load` looks at `<server>/maps/nav/<zone>.nav`, not under `MapDir`
    #[test]
    fn the_nav_file_is_under_the_server_maps_folder() {
        let mut c = server_dir("nav", &["maps"]);
        c.map_dir = "geometry".into();
        assert_eq!(c.nav_path("qeynos2"), c.dir.join("maps/nav/qeynos2.nav"));
    }

    #[test]
    fn defaults_match_eqemu_config_cpp() {
        let c = Config::from_json(&serde_json::json!({}), Path::new("."));
        assert_eq!((c.world_ip.as_str(), c.world_tcp_port), ("127.0.0.1", 9000));
        assert_eq!((c.qs_host.as_str(), c.qs_port), ("localhost", 9500));
        assert_eq!(c.db.host, "localhost");
        assert_eq!((c.db.port, c.db.user.as_str()), (3306, "eq"));
        assert!(c.content_db.is_none());
        let c = Config::from_json(
            &serde_json::json!({"server": {"world": {"tcp": {"port": 9123}, "key": "k"},
                "content_database": {"host": "h", "port": "3307"}}}),
            Path::new("."),
        );
        assert_eq!((c.world_tcp_port, c.shared_key.as_str()), (9123, "k"));
        assert_eq!(c.content_db.map(|d| d.port), Some(3307));
        // metrics are off unless server.metrics.port is set
        let c = Config::from_json(&serde_json::json!({}), Path::new("."));
        assert_eq!((c.metrics_port, c.zone_port_low), (0, 7000));
        let c = Config::from_json(
            &serde_json::json!({"server": {"metrics": {"port": 9100}, "zones": {"ports": {"low": "7200"}}}}),
            Path::new("."),
        );
        assert_eq!((c.metrics_port, c.zone_port_low), (9100, 7200));
    }

    #[test]
    fn a_hosted_zone_keeps_one_connection_unless_the_config_says_more() {
        let d = DbCfg::default().hosted();
        assert_eq!((d.pool_min, d.pool_idle_secs), (1, HOSTED_POOL_IDLE_SECS));
        let d = DbCfg {
            pool_min: 5,
            pool_idle_secs: 60,
            ..Default::default()
        }
        .hosted();
        assert_eq!((d.pool_min, d.pool_idle_secs), (5, 60));
    }
}
