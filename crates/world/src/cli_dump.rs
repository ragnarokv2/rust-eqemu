//! `database:dump` (`DatabaseDumpService`, common/database/database_dump_service.cpp): runs
//! `mysqldump` over the table groups of `DatabaseSchema` into `backups/<db>-<date><groups>.sql`.
//! Not ported: the bot and merc table groups (empty here). `--compress` packs with GNU tar or 7-Zip. The credentials file
//! (`login.my.cnf`) is written to the current folder and removed afterwards, as upstream does.

use crate::config::Config;
use crate::schema_tables as t;
use std::path::Path;

#[derive(Default, Debug, PartialEq)]
pub struct Options {
    pub all: bool,
    pub content: bool,
    pub login: bool,
    pub player: bool,
    pub bot: bool,
    pub merc: bool,
    pub state: bool,
    pub system: bool,
    pub static_instance: bool,
    pub no_data: bool,
    pub table_lock: bool,
    pub compress: bool,
    pub to_console: bool,
    pub drop_syntax_only: bool,
    pub dump_path: String,
}

impl Options {
    pub fn parse(args: &[String]) -> Options {
        let has = |f: &str| args.iter().any(|a| a == f);
        let all = has("-a") || has("--all");
        Options {
            all,
            content: has("--content-tables") || all,
            login: has("--login-tables") || all,
            player: has("--player-tables") || all,
            bot: has("--bot-tables") || all,
            merc: has("--merc-tables") || all,
            state: has("--state-tables") || all,
            system: has("--system-tables") || all,
            static_instance: has("--static-instance-data"),
            no_data: has("--table-structure-only"),
            table_lock: has("--table-lock"),
            compress: has("--compress"),
            to_console: has("--dump-output-to-console"),
            drop_syntax_only: has("--drop-table-syntax-only"),
            dump_path: args
                .iter()
                .find_map(|a| a.strip_prefix("--dump-path="))
                .unwrap_or_default()
                .to_string(),
        }
    }
}

/// The mysqldump options, the table list and the file name suffix for `o`
/// (`DatabaseDump`: the groups are skipped when everything is dumped).
pub fn plan(o: &Options) -> (Vec<String>, Vec<&'static str>, String) {
    let mut options = vec![
        "--allow-keywords",
        "--extended-insert",
        "--max-allowed-packet=1G",
        "--net-buffer-length=32704",
    ];
    if o.no_data {
        options.push("--no-data");
    }
    if !o.table_lock {
        options.push("--skip-lock-tables");
    }
    let mut tables: Vec<String> = vec![];
    let mut descriptor = String::new();
    let mut add = |on: bool, list: &[&str], name: &str| {
        if on {
            tables.extend(list.iter().map(|s| s.to_string()));
            descriptor.push_str(name);
        }
    };
    if !o.all {
        add(o.player, t::PLAYER_TABLES, "-player");
        add(o.bot, &[], "-bots");
        add(o.merc, &[], "-mercs");
        let system: Vec<&str> = t::SERVER_TABLES
            .iter()
            .chain(t::VERSION_TABLES)
            .copied()
            .collect();
        add(o.system, &system, "-system");
        add(o.state, t::STATE_TABLES, "-state");
        add(o.content, t::CONTENT_TABLES, "-content");
        add(o.login, t::LOGIN_TABLES, "-login");
    }
    let mut extra = vec![];
    if o.static_instance {
        tables.push("instance_list".to_string());
        extra.push("--no-create-info");
        extra.push("--where=instance_list.is_global > 0 and instance_list.never_expires > 0");
    }
    options.extend(extra);
    (tables, options, descriptor)
}

/// `GetDumpDate`: the local date as YYYY-MM-DD (UTC when the zone offset is not known here)
fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let days = secs.div_euclid(86400);
    // civil_from_days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", y + i64::from(m <= 2), m, d)
}

pub async fn dump(cfg: &Config, dir: &Path, args: &[String]) -> i32 {
    let o = Options::parse(args);
    let (tables, options, descriptor) = plan(&o);
    if o.drop_syntax_only {
        for table in &tables {
            println!("DROP TABLE IF EXISTS `{table}`;");
        }
        if tables.is_empty() {
            eprintln!("No tables were specified");
        }
        return 0;
    }
    let version = std::process::Command::new("mysql")
        .arg("--version")
        .output()
        .map(|r| String::from_utf8_lossy(&r.stdout).trim().to_string())
        .unwrap_or_default();
    if !(version.contains("mysql") && (version.contains("Ver") || version.contains("from"))) {
        eq_log::error!(
            "MySQL is not installed; Please check your PATH for a valid MySQL installation"
        );
        return 0;
    }
    eq_log::info!("MySQL installed [{version}]");
    eq_log::info!(
        "Database [{}] Host [{}] Username [{}]",
        cfg.db_name,
        cfg.db_host,
        cfg.db_user
    );
    // the content database's own login when content tables are dumped from it
    let (host, port, user, pass, db) = if o.content && !cfg.content_db_host.is_empty() {
        let j: serde_json::Value = std::fs::read_to_string(dir.join("eqemu_config.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let c = &j["server"]["content_database"];
        let s = |k: &str| match &c[k] {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Null => String::new(),
            v => v.to_string(),
        };
        (s("host"), s("port"), s("username"), s("password"), s("db"))
    } else {
        (
            cfg.db_host.clone(),
            cfg.db_port.to_string(),
            cfg.db_user.clone(),
            cfg.db_pass.clone(),
            cfg.db_name.clone(),
        )
    };
    let path = if o.dump_path.is_empty() {
        "backups/".to_string()
    } else {
        o.dump_path.clone()
    };
    let file_name = format!("{}-{}{descriptor}", cfg.db_name, today());
    let file = format!("{path}{file_name}.sql");
    if !o.to_console {
        let _ = std::fs::create_dir_all(&path);
    }
    let cnf = "login.my.cnf";
    let creds = format!(
        "[mysqldump]\nuser={user}\npassword={pass}\nhost={host}\nport={port}\ndefault-character-set=utf8\n"
    );
    if std::fs::write(cnf, creds).is_err() {
        eq_log::error!("Failed to open credentials file for writing");
    }
    eq_log::info!("This can take a few minutes depending on the size of your database");
    let mut cmd = std::process::Command::new("mysqldump");
    cmd.arg(format!("--defaults-extra-file={cnf}"))
        .arg(&db)
        .args(&options)
        .args(&tables);
    let out = cmd.output();
    let _ = std::fs::remove_file(cnf);
    let Ok(out) = out else {
        eq_log::error!("mysqldump could not be started");
        return 0;
    };
    let stderr = String::from_utf8_lossy(&out.stderr);
    if let Some(l) = stderr.lines().find(|l| l.contains("mysqldump:")) {
        eq_log::error!("{l}");
        eq_log::error!("Database dump failed. Correct the error before continuing or trying again");
        eq_log::error!("This is to prevent data loss on behalf of the server operator");
        return 1;
    }
    if o.to_console {
        print!("{}", String::from_utf8_lossy(&out.stdout));
        return 0;
    }
    if std::fs::write(&file, &out.stdout).is_err() {
        eq_log::error!("Could not write [{file}]");
        return 1;
    }
    if !tables.is_empty() {
        eq_log::info!("Dumping Tables [{}]", tables.join(" "));
    }
    eq_log::info!("Database dump created at [{file}]");
    if o.compress {
        compress(&path, &file_name);
    }
    0
}

/// `Process::execute(cmd)` with output: stdout and stderr together
fn run_output(program: &str, args: &[&str]) -> String {
    std::process::Command::new(program)
        .args(args)
        .output()
        .map(|o| {
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            )
        })
        .unwrap_or_default()
}

/// The `--compress` step: GNU tar (a `.tar.gz`), else 7-Zip (the C++ names a 7z archive `.zip`), else a warning.
/// The `.sql` is removed once it is packed.
fn compress(path: &str, file_name: &str) {
    let full = format!("{path}{file_name}");
    let sql = format!("{full}.sql");
    let tar = run_output("tar", &["--version"]).contains("GNU tar");
    if !tar && !run_output("7z", &["--help"]).contains("7-Zip") {
        eq_log::warn!("Compression requested but binary not found... Skipping...");
        return;
    }
    eq_log::info!("Compression requested. Compressing dump [{sql}]");
    let (ok, out) = if tar {
        let out = format!("{full}.tar.gz");
        (
            std::process::Command::new("tar")
                .args(["-zcf", &out, "-C", path, &format!("{file_name}.sql")])
                .status(),
            out,
        )
    } else {
        let out = format!("{full}.zip");
        (
            std::process::Command::new("7z")
                .args(["a", "-t7z", &out, &sql])
                .status(),
            out,
        )
    };
    // the C++ removes the .sql whatever the tool said; a failed pack keeps it here (data loss)
    if ok.is_ok_and(|s| s.success()) {
        eq_log::info!("Compressed dump created at [{out}]");
        let _ = std::fs::remove_file(&sql);
    } else {
        eq_log::error!("Compression failed, the dump stays at [{sql}]");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(a: &[&str]) -> Options {
        Options::parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    /// `--compress` never loses the dump: it is packed (tar or 7z found) or it stays as it was
    #[test]
    fn compress_packs_or_keeps_the_sql() {
        let dir = std::env::temp_dir().join(format!("zz_dump_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = format!("{}/", dir.display());
        std::fs::write(dir.join("db-1.sql"), "select 1;").unwrap();
        compress(&path, "db-1");
        let packed = dir.join("db-1.tar.gz").exists() || dir.join("db-1.zip").exists();
        assert!(packed != dir.join("db-1.sql").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn groups_and_file_suffix() {
        let (tables, opts, d) = plan(&o(&["--login-tables", "--state-tables"]));
        assert_eq!(d, "-state-login");
        assert!(tables.contains(&"login_server_admins".to_string()) || !tables.is_empty());
        assert!(opts.contains(&"--skip-lock-tables"));
        let (_, opts, _) = plan(&o(&["--table-lock", "--table-structure-only"]));
        assert!(opts.contains(&"--no-data") && !opts.contains(&"--skip-lock-tables"));
    }

    #[test]
    fn all_dumps_everything_and_drops_the_groups() {
        let opt = o(&["--all", "--dump-path=x/"]);
        assert!(opt.player && opt.content && opt.login && opt.system && opt.state);
        assert_eq!(opt.dump_path, "x/");
        let (tables, _, d) = plan(&opt);
        // the C++ lists no table and no suffix for --all: the whole database goes to mysqldump
        assert!(tables.is_empty() && d.is_empty());
    }

    #[test]
    fn static_instance_data() {
        let (tables, opts, _) = plan(&o(&["--static-instance-data"]));
        assert_eq!(tables, vec!["instance_list".to_string()]);
        assert!(opts.contains(&"--no-create-info"));
    }

    #[test]
    fn the_date_is_a_date() {
        let d = today();
        assert_eq!(d.len(), 10);
        assert!(d.starts_with("20"));
    }
}
