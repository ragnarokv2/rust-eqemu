//! `world/cli` + `WorldBoot::HandleCommandInput` (upstream 1d9cb5c): `rust-world <group:command> [args]`
//! runs one command against the database and exits, as `world.exe world:version` does.
//!
//! Ported: `world:version`, `database:version`, `database:schema`, `database:set-account-status`,
//! `database:dump` (mysqldump, see `cli_dump`), `database:updates` (`eq-db-update`),
//! `character:copy-character`, `etl:settings`, `db_version`, the `--help` menu and the usage text of a
//! command run without its arguments.
//! Not ported: `bots:*` and `mercs:*` (the features are not ported), the `test:*` developer harnesses.
//! Differs: the first argument is a command only when it names one (a server folder such as
//! `C:\server` also holds a `:`), and the compile date and time are not known to the binary.

use serde_json::{Map, Value, json};
use std::fmt::Write as _;
use std::path::Path;

/// `CURRENT_BINARY_DATABASE_VERSION`, `CUSTOM_BINARY_DATABASE_VERSION`, `CURRENT_VERSION` (common/version.h)
pub const DATABASE_VERSION: u32 = eq_db_update::CURRENT_BINARY_DATABASE_VERSION as u32;
pub const CUSTOM_DATABASE_VERSION: u32 = eq_db_update::CUSTOM_BINARY_DATABASE_VERSION as u32;
pub const SERVER_VERSION: &str = "23.10.3-dev";

const YELLOW: &str = "\x1b[33m";
const GREEN: &str = "\x1b[32m";
const CYAN: &str = "\x1b[36m";
const RESET: &str = "\x1b[00m";

pub struct Command {
    pub name: &'static str,
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    pub options: &'static [&'static str],
}

/// `WorldserverCLI::CommandHandler`'s function map (a std::map: sorted by name)
pub const COMMANDS: &[Command] = &[
    Command {
        name: "character:copy-character",
        description: "Copies a character into a destination account",
        arguments: &[
            "source_character_name",
            "destination_character_name",
            "destination_account_name",
        ],
        options: &[],
    },
    Command {
        name: "database:dump",
        description: "Dumps server database tables",
        arguments: &[],
        options: &[
            "--all",
            "--content-tables",
            "--login-tables",
            "--player-tables",
            "--bot-tables",
            "--merc-tables",
            "--state-tables",
            "--system-tables",
            "--static-instance-data",
            "--table-structure-only",
            "--table-lock",
            "--dump-path=",
            "--dump-output-to-console",
            "--drop-table-syntax-only",
            "--compress",
        ],
    },
    Command {
        name: "database:schema",
        description: "Displays server database schema",
        arguments: &[],
        options: &[],
    },
    Command {
        name: "database:set-account-status",
        description: "Sets account status by account name",
        arguments: &["{name}", "{status}"],
        options: &[],
    },
    Command {
        name: "database:updates",
        description: "Runs database updates manually",
        arguments: &[],
        options: &["--skip-backup"],
    },
    Command {
        name: "database:version",
        description: "Shows database version",
        arguments: &[],
        options: &[],
    },
    Command {
        name: "etl:settings",
        description: "Displays server player event logs that are etl enabled",
        arguments: &[],
        options: &[],
    },
    Command {
        name: "world:version",
        description: "Shows server version",
        arguments: &[],
        options: &[],
    },
];

/// Is the first argument one `run` handles (a command, `db_version`, or a help flag)?
pub fn is_command(args: &[String]) -> bool {
    is_help(args)
        || args
            .first()
            .is_some_and(|a| a == "db_version" || COMMANDS.iter().any(|c| c.name == a))
}

fn is_help(args: &[String]) -> bool {
    args.iter().any(|a| a == "-h" || a == "--help")
}

/// jsoncpp's `operator<<` (StyledStreamWriter, a tab for the indent): objects one key per line
/// with keys sorted, `"key" : value`, an array of a few scalars on one line as `[ 1, 2 ]`.
pub fn styled(v: &Value) -> String {
    let mut s = String::new();
    write_value(&mut s, v, 0);
    s
}

fn scalar(v: &Value) -> String {
    v.to_string()
}

fn write_value(out: &mut String, v: &Value, depth: usize) {
    let pad = |n: usize| "\t".repeat(n);
    match v {
        Value::Object(m) if m.is_empty() => out.push_str("{}"),
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push_str("{\n");
            for (i, k) in keys.iter().enumerate() {
                let _ = write!(
                    out,
                    "{}{} : ",
                    pad(depth + 1),
                    scalar(&Value::from(k.as_str()))
                );
                write_value(out, &m[*k], depth + 1);
                out.push_str(if i + 1 < keys.len() { ",\n" } else { "\n" });
            }
            let _ = write!(out, "{}}}", pad(depth));
        }
        Value::Array(a) if a.is_empty() => out.push_str("[]"),
        Value::Array(a) => {
            // isMultilineArray (the flag of the last child wins, as in jsoncpp)
            let mut multi = a.len() * 3 >= 74;
            if !multi {
                for c in a {
                    multi = match c {
                        Value::Array(x) => !x.is_empty(),
                        Value::Object(x) => !x.is_empty(),
                        _ => false,
                    };
                }
            }
            let mut kids: Vec<String> = vec![];
            if !multi {
                kids = a
                    .iter()
                    .map(|c| {
                        let mut t = String::new();
                        write_value(&mut t, c, 0);
                        t
                    })
                    .collect();
                let len = 4 + (a.len() - 1) * 2 + kids.iter().map(String::len).sum::<usize>();
                multi = len >= 74;
            }
            if multi {
                out.push_str("[\n");
                for (i, c) in a.iter().enumerate() {
                    out.push_str(&pad(depth + 1));
                    write_value(out, c, depth + 1);
                    out.push_str(if i + 1 < a.len() { ",\n" } else { "\n" });
                }
                let _ = write!(out, "{}]", pad(depth));
            } else {
                let _ = write!(out, "[ {} ]", kids.join(", "));
            }
        }
        other => out.push_str(&scalar(other)),
    }
}

/// `EQEmuCommand::HandleMenu` for `--help`: the commands grouped by prefix, `test` groups hidden.
pub fn menu() -> String {
    let mut out = format!(
        "\n> {YELLOW}EQEmulator [{}] CLI Menu{RESET}\n\n",
        platform()
    );
    let mut width = 0;
    for c in COMMANDS {
        let l = format!("{YELLOW}{}{RESET}", c.name).len();
        if l > width {
            width = l + 1;
        }
    }
    let mut section = "";
    for c in COMMANDS {
        let prefix = c.name.split(':').next().unwrap_or_default();
        if prefix.contains("test") {
            continue;
        }
        if section != prefix {
            section = prefix;
            let _ = writeln!(out, "{RESET}{prefix}");
        }
        let _ = writeln!(
            out,
            "  {:<width$} {}",
            format!("{YELLOW}{}{RESET}", c.name),
            c.description
        );
    }
    out.push('\n');
    out
}

fn platform() -> &'static str {
    if cfg!(windows) { "Windows" } else { "Linux" }
}

/// `ValidateCmdInput`'s usage text
pub fn usage(c: &Command) -> String {
    let args: String = c.arguments.iter().map(|a| format!(" {a}")).collect();
    let opts: String = c.options.iter().map(|o| format!("  {o}\n")).collect();
    format!(
        "{YELLOW}\nCommand{RESET}\n\n{GREEN}{}{args}{RESET}\n{YELLOW}{}{RESET}{CYAN}{opts}{RESET}\n",
        c.name,
        if opts.is_empty() { "" } else { "\nOptions\n\n" }
    )
}

/// `argh` positional arguments: argv[0] is the program, flags are left out
fn positional(args: &[String]) -> Vec<&str> {
    args.iter()
        .filter(|a| !a.starts_with('-'))
        .map(String::as_str)
        .collect()
}

pub fn version_json() -> Value {
    json!({
        "bots_database_version": 0,
        "compile_date": "",
        "compile_time": "",
        "custom_database_version": CUSTOM_DATABASE_VERSION,
        "database_version": DATABASE_VERSION,
        "server_version": SERVER_VERSION,
    })
}

pub fn schema_json() -> Value {
    use crate::schema_tables as t;
    let list = |l: &[&str]| Value::from(l.to_vec());
    json!({
        "content_tables": list(t::CONTENT_TABLES),
        "login_tables": list(t::LOGIN_TABLES),
        "player_tables": list(t::PLAYER_TABLES),
        "server_tables": list(t::SERVER_TABLES),
        "state_tables": list(t::STATE_TABLES),
        "version_tables": list(t::VERSION_TABLES),
        "bot_tables": [],
    })
}

/// `etl:settings`: one entry per event type from GM Command up, the table of the four ETL types
pub fn etl_json(settings: &[rust_queryserv::events::Setting]) -> Value {
    use rust_queryserv::{etl, events};
    let mut list = vec![];
    for i in 1..events::MAX {
        let s = settings.iter().find(|s| s.id == i as i64);
        // m_etl_settings holds loot, merchant sell/purchase and NPC hand-in
        let table = [
            (etl::LOOT_ITEM, "player_event_loot_items"),
            (etl::MERCHANT_SELL, "player_event_merchant_sell"),
            (etl::MERCHANT_SELL - 1, "player_event_merchant_purchase"),
            (etl::NPC_HANDIN, "player_event_npc_handin"),
        ]
        .into_iter()
        .find(|(e, _)| *e == i as i32)
        .map(|(_, t)| t);
        let mut m = Map::new();
        m.insert("event_id".into(), json!(s.map_or(0, |s| s.id)));
        m.insert(
            "enabled".into(),
            json!(s.is_some_and(|s| s.event_enabled != 0)),
        );
        m.insert("retention".into(), json!(s.map_or(0, |s| s.retention_days)));
        m.insert(
            "discord_id".into(),
            json!(s.map_or(0, |s| s.discord_webhook_id)),
        );
        m.insert(
            "etl_enabled".into(),
            json!(s.is_some_and(|s| s.etl_enabled != 0)),
        );
        m.insert("table_name".into(), json!(table.unwrap_or("")));
        list.push(Value::Object(m));
    }
    json!({ "etl_settings": list })
}

/// `WorldBoot::HandleCommandInput`: Some(exit code) when `args` (the arguments after the program
/// name) were a command, which has been run; None to boot the world.
pub async fn run(dir: &Path, args: &[String]) -> Option<i32> {
    if !is_command(args) {
        return None;
    }
    if is_help(args) {
        print!("{}", menu());
        return Some(0);
    }
    if args[0] == "db_version" {
        println!("Binary Database Version: {DATABASE_VERSION} : 0");
        return Some(0);
    }
    let c = COMMANDS.iter().find(|c| c.name == args[0])?;
    // argv[0] is the program, so cmd(2) is the first argument after the command
    let mut argv = vec![String::new()];
    argv.extend(args.iter().cloned());
    let pos = positional(&argv);
    if pos.len() < 2 + c.arguments.len() {
        print!("{}", usage(c));
        return Some(0);
    }
    match c.name {
        "world:version" => println!("{}", styled(&version_json())),
        "database:version" => println!(
            "{}",
            styled(&json!({
                "bots_database_version": 0,
                "custom_database_version": CUSTOM_DATABASE_VERSION,
                "database_version": DATABASE_VERSION,
            }))
        ),
        "database:schema" => println!("{}", styled(&schema_json())),
        _ => return Some(with_database(dir, c, args, &pos).await),
    }
    Some(0)
}

async fn with_database(dir: &Path, c: &Command, args: &[String], pos: &[&str]) -> i32 {
    let text = match std::fs::read_to_string(dir.join("eqemu_config.json")) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("Loading server configuration failed: {e}");
            return 1;
        }
    };
    let cfg = match crate::config::Config::parse(&text) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Loading server configuration failed: {e}");
            return 1;
        }
    };
    if c.name == "database:dump" {
        return crate::cli_dump::dump(&cfg, dir, args).await;
    }
    if c.name == "database:updates" {
        let skip_backup = args.iter().any(|a| a == "--skip-backup");
        return crate::database_updates(dir, &cfg, skip_backup).await;
    }
    let arg = |i: usize| pos.get(i).copied().unwrap_or_default();
    let pool = mysql_async::Pool::new(eq_db_repos::conn::opts(
        &cfg.db_host,
        cfg.db_port,
        &cfg.db_user,
        &cfg.db_pass,
        &cfg.db_name,
    ));
    let db = crate::db::Db::new(pool);
    match c.name {
        "database:set-account-status" => {
            db.set_account_status(arg(2), arg(3).trim().parse().unwrap_or(0))
                .await;
        }
        "character:copy-character" => {
            let (src, dst, acct) = (arg(2), arg(3), arg(4));
            eq_log::info!("Attempting to copy character [{src}] to [{dst}] via account [{acct}]");
            if let Some(mut conn) = db.conn().await {
                match eq_db_repos::copy_character::copy_character(&mut conn, "", src, dst, acct)
                    .await
                {
                    Ok(done) => {
                        let total: usize = done.iter().map(|d| d.1).sum();
                        eq_log::info!("Character [{src}] copied to [{dst}] total rows [{total}]");
                    }
                    Err(m) => eq_log::error!("{m}"),
                }
            }
        }
        "etl:settings" => {
            let settings = db.player_event_settings().await;
            println!("{}", styled(&etl_json(&settings)));
        }
        _ => {}
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styled_matches_jsoncpp() {
        assert_eq!(
            styled(&json!({"b": 1, "a": ["x", "y"], "c": [], "d": {}})),
            "{\n\t\"a\" : [ \"x\", \"y\" ],\n\t\"b\" : 1,\n\t\"c\" : [],\n\t\"d\" : {}\n}"
        );
        // an array holding an object is multi line
        assert_eq!(
            styled(&json!({"l": [{"k": true}]})),
            "{\n\t\"l\" : [\n\t\t{\n\t\t\t\"k\" : true\n\t\t}\n\t]\n}"
        );
        // 25 or more elements
        let many = styled(&json!((0..25).collect::<Vec<_>>()));
        assert!(many.starts_with("[\n\t0,\n\t1,"));
    }

    #[test]
    fn version_text() {
        let v = styled(&version_json());
        assert!(v.contains("\"database_version\" : 9328"));
        assert!(v.contains("\"server_version\" : \"23.10.3-dev\""));
    }

    #[test]
    fn schema_lists_the_tables() {
        let v = schema_json();
        assert!(
            v["player_tables"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t == "character_data")
        );
        assert!(v["bot_tables"].as_array().unwrap().is_empty());
    }

    #[test]
    fn only_commands_are_commands() {
        let a = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(is_command(&a(&["world:version"])));
        assert!(is_command(&a(&["db_version"])));
        assert!(is_command(&a(&["--help"])));
        assert!(!is_command(&a(&["C:\\server"])));
        assert!(!is_command(&a(&[])));
    }

    #[test]
    fn menu_groups_and_usage() {
        let m = menu();
        assert!(m.contains("database:version") && m.contains("Shows database version"));
        assert!(!m.contains("test:"));
        let u = usage(
            COMMANDS
                .iter()
                .find(|c| c.name == "database:set-account-status")
                .unwrap(),
        );
        assert!(u.contains("database:set-account-status {name} {status}"));
        assert!(!u.contains("Options"));
    }

    #[test]
    fn etl_names_the_four_tables() {
        let j = etl_json(&[]);
        let l = j["etl_settings"].as_array().unwrap();
        assert_eq!(l.len(), rust_queryserv::events::MAX - 1);
        let name = |id: i64| {
            l[(id - 1) as usize]["table_name"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert_eq!(name(14), "player_event_loot_items");
        assert_eq!(name(15), "player_event_merchant_purchase");
        assert_eq!(name(16), "player_event_merchant_sell");
        assert_eq!(name(22), "player_event_npc_handin");
        assert_eq!(name(2), "");
    }
}
