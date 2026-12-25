//! `quest-check [--server DIR] [--no-db] [QUESTS_DIR]`: checks the quest scripts without starting the
//! server (`eq_quest_lua::check`). `eqemu_config.json` in DIR (default: here) says where the scripts are
//! and which database has the NPC, item, spell and zone names. Exit code 1 on errors, 2 when it cannot run.

use std::path::PathBuf;

use eq_quest_lua::check::{Names, check_with_commands};
use mysql_async::prelude::Queryable;
use rust_zone::config::Config;
use rust_zone::db::Db;

const USAGE: &str = "usage: quest-check [--server DIR] [--no-db] [QUESTS_DIR]";

async fn names(cfg: &Config) -> Result<Names, String> {
    let db = Db::connect(cfg.content_db.as_ref().unwrap_or(&cfg.db));
    let mut c = db.conn().await.map_err(|e| e.to_string())?;
    let err = |e: mysql_async::Error| e.to_string();
    Ok(Names {
        npcs: c
            .query("SELECT id, name FROM npc_types")
            .await
            .map_err(err)?,
        item_scripts: c
            .query::<String, _>(
                "SELECT CASE WHEN scriptfileid <> 0 THEN CONCAT('script_', scriptfileid) \
                 WHEN charmfile <> '' THEN charmfile ELSE CONCAT(id, '') END FROM items",
            )
            .await
            .map_err(err)?
            .into_iter()
            .collect(),
        spells: c
            .query::<u32, _>("SELECT id FROM spells_new")
            .await
            .map_err(err)?
            .into_iter()
            .collect(),
        zones: c
            .query::<String, _>("SELECT short_name FROM zone WHERE short_name IS NOT NULL")
            .await
            .map_err(err)?
            .into_iter()
            .collect(),
    })
}

fn run() -> Result<bool, String> {
    let (mut server, mut quests, mut use_db) = (PathBuf::from("."), None, true);
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--server") => server = args.next().ok_or(USAGE)?.into(),
            Some("--no-db") => use_db = false,
            Some(a) if a.starts_with('-') => return Err(USAGE.into()),
            _ => quests = Some(PathBuf::from(a)),
        }
    }
    let cfg = if server.join("eqemu_config.json").is_file() {
        Some(Config::load(&server)?)
    } else {
        None
    };
    let quests = match (quests, &cfg) {
        (Some(q), _) => q,
        (None, Some(c)) => c.dir.join(&c.quest_dir),
        (None, None) => return Err(format!("no eqemu_config.json here; {USAGE}")),
    };
    if !quests.is_dir() {
        return Err(format!("{} is not a folder", quests.display()));
    }
    let modules: Vec<PathBuf> = match &cfg {
        Some(c) => vec![c.dir.join(&c.lua_module_dir), c.dir.join("mods")],
        None => ["lua_modules", "mods"]
            .iter()
            .filter_map(|d| Some(quests.parent()?.join(d)))
            .filter(|d| d.is_dir())
            .collect(),
    };
    let names = match &cfg {
        Some(c) if use_db => {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            Some(rt.block_on(names(c)).map_err(|e| {
                format!("could not read the database ({e}); --no-db checks without it")
            })?)
        }
        _ => None,
    };

    let commands = rust_zone::quest::server_commands();
    let r = check_with_commands(&quests, &modules, names.as_ref(), None, &commands);
    for f in &r.findings {
        let level = if f.error { "error" } else { "warning" };
        println!("{}:{}: {level}: {}", f.file.display(), f.line, f.message);
    }
    let errors = r.findings.iter().filter(|f| f.error).count();
    println!(
        "{} Lua files checked: {errors} errors, {} warnings",
        r.lua_files,
        r.findings.len() - errors
    );
    if r.perl_files > 0 {
        println!(
            "{} Perl (.pl) files were skipped: this server runs only Lua, so they never run",
            r.perl_files
        );
    }
    if names.is_none() {
        println!("No database: NPC, item, spell and zone names in file names were not checked");
    }
    Ok(errors == 0)
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::from(2)
        }
    }
}
