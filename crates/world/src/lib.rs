//! rust-world: a port of EQEmu's world.exe (upstream EQEmu 1d9cb5c).
//!
//! * the servertalk hub for zones, ucs, queryserv and eqlaunch (world/zoneserver.cpp, zonelist.cpp,
//!   launcher_*.cpp, ucs.cpp, queryserv.cpp)
//! * the loginserver link (world/login_server*.cpp)
//! * the client list (world/clientlist.cpp, cliententry.cpp) and who/LFG/guild relays
//! * RoF2 character select (world/client.cpp, worlddb.cpp)
//!
//! Generated files: `structs.rs`/`structs_zone.rs` (tools/regen_structs.sh, from a layoutdump of
//! the upstream headers with compile-time size/offset asserts), `ops.rs` (tools/gen_ops.py),
//! `rule_defaults.rs` (tools/gen_rules.py).

pub mod charcreate;
pub mod charsel;
pub mod cle;
pub mod client;
pub mod config;
pub mod db;
pub mod dbchar;
pub mod dz;
pub mod eqtime;
pub mod guilds;
pub mod hooks;
pub mod launchers;
pub mod lfp;
pub mod login;
pub mod ops;
pub mod pod;
pub mod rule_defaults;
pub mod rules;
#[rustfmt::skip]
pub mod structs;
#[rustfmt::skip]
pub mod structs_zone;
pub mod text;
pub mod timer;
pub mod who;
pub mod world;
pub mod zones;

pub use world::{Ev, World};

/// Runs `f` to completion on a fresh thread with a 64 MiB stack and a multi-thread runtime.
/// The handler futures are large (every opcode arm, nested database futures), and debug builds
/// do not overlap their stack slots, so the default 1-2 MiB thread stacks overflow.
pub fn run_big_stack<F, T>(f: F) -> T
where
    F: std::future::Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            tokio::runtime::Builder::new_multi_thread()
                .thread_stack_size(64 << 20)
                .enable_all()
                .build()
                .expect("tokio runtime")
                .block_on(f)
        })
        .expect("spawn world thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

/// What a server fork plugs into world: its hooks and its rule table (PLAN §5.2, §5.5)
pub struct Hooks {
    pub world: std::sync::Arc<dyn hooks::WorldHooks>,
    pub rules: rules::RuleTable,
}

impl Hooks {
    /// Upstream EQEmu: no hook changes anything, the table is upstream's ruletypes.h
    pub fn vanilla() -> Self {
        Hooks {
            world: std::sync::Arc::new(hooks::Vanilla),
            rules: rule_defaults::DEFAULTS,
        }
    }
}

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(1);
}

/// world.exe's main(): `dir` holds eqemu_config.json
pub async fn run(dir: std::path::PathBuf, hooks: Hooks) {
    use crate::config::Config;
    use crate::db::Db;
    use crate::rules::Rules;
    println!("[main] Loading server configuration");
    let path = dir.join("eqemu_config.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        die(&format!(
            "Loading server configuration failed ({}): {e}",
            path.display()
        ))
    });
    let cfg = Config::parse(&text)
        .unwrap_or_else(|e| die(&format!("Loading server configuration failed: {e}")));
    println!(
        "[main] Connecting to MySQL [{}]@[{}]:[{}]",
        cfg.db_user, cfg.db_host, cfg.db_port
    );
    let pool = mysql_async::Pool::new(eq_db_repos::conn::opts(
        &cfg.db_host,
        cfg.db_port,
        &cfg.db_user,
        &cfg.db_pass,
        &cfg.db_name,
    ));
    let db = Db::new(pool);
    if !db.ping().await {
        die("Cannot continue without a database connection");
    }
    if !cfg.content_db_host.is_empty() {
        println!("[main] content_database is set: this port reads content from the main database");
    }
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let tcp_port = cfg.world_tcp_port;
    let bind = cfg.bind_address.clone();
    let key = cfg.shared_key.clone();
    let logins: Vec<(String, u16)> = cfg
        .logins
        .iter()
        .map(|l| (l.host.clone(), l.port))
        .collect();
    let mut w = World::new(cfg, Rules::with_defaults(hooks.rules), db, tx.clone());
    w.hooks = hooks.world;
    if let Err(e) = boot(&mut w).await {
        die(&e);
    }
    let listener = tokio::net::TcpListener::bind((bind.as_str(), tcp_port))
        .await
        .unwrap_or_else(|e| die(&format!("World port [{tcp_port}] already in use ({e})")));
    println!("[main] Server (TCP) listener started on port [{tcp_port}]");
    tokio::spawn(world::servertalk_server(
        listener,
        key.into_bytes(),
        tx.clone(),
    ));
    if w.cfg.telnet_enabled {
        println!("[main] telnet console is enabled in the config but not ported; not listening");
    }
    for (i, (host, port)) in logins.into_iter().enumerate() {
        println!("[main] Added loginserver [{host}]:[{port}]");
        if port == 0 || host.is_empty() {
            println!("[main] Connect info incomplete, cannot connect: [{host}:{port}]");
            continue;
        }
        tokio::spawn(world::ls_client(i, host, port, tx.clone()));
    }
    w.start_client_listener(&bind, 9000).await;
    let stx = tx.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = stx.send(Ev::Shutdown);
        }
    });
    world::run(w, rx).await;
}

/// WorldBoot::DatabaseLoadRoutines + the main() loads, in the C++ order, for what is ported.
pub async fn boot(w: &mut World) -> Result<(), String> {
    println!("[boot] Loading variables");
    w.variables = w.db.variables().await.into_iter().collect();
    if let Some(h) = w.variable("hotfix_name").filter(|h| !h.is_empty()) {
        println!("[boot] Current hotfix in use: [{h}]");
    }
    println!("[boot] Loading zones");
    w.zone_rows = w.db.zones().await;
    if w.zone_rows.is_empty() {
        return Err("Failed to load zones data, check your schema for possible errors".into());
    }
    println!("[boot] Loaded [{}] zones", w.zone_rows.len());
    w.db.boot_cleanup(&w.rules).await;
    w.guilds_load().await;
    // rules: UpdateOrphanedRules / UpdateInjectedRules / RestoreRuleNotes are not run (they would
    // delete or rewrite rules this build does not know, e.g. a fork's own rules)
    let set = w.variable("RuleSet");
    let mut c = w.db.conn().await.ok_or("no database connection")?;
    match set {
        Some(s) => {
            println!("[boot] Loading rule set [{s}]");
            if !w.rules.load(&mut c, &s, false).await {
                println!("[boot] Failed to load ruleset [{s}], falling back to defaults");
            }
        }
        None => {
            if !w.rules.load(&mut c, "default", false).await {
                println!("[boot] No rule set configured, using default rules");
            }
        }
    }
    drop(c);
    if w.rules.b("World:ClearTempMerchantlist") {
        println!("[boot] Clearing temporary merchant lists");
        w.db.clear_merchant_temp().await;
    }
    println!("[boot] Loading EQ time of day");
    let (tod, real) = w.db.load_time(w.rules.i("World:BootHour")).await;
    w.worldclock.set(tod, real);
    println!(
        "[boot] Deleted [{}] stale player corpses from database",
        w.db.delete_stale_player_corpses(&w.rules).await
    );
    println!("[boot] Purging expired character expedition lockouts and task timers");
    w.db.purge_timers().await;
    println!("[boot] Purging expired instances");
    w.db.purge_expired_instances(&w.rules).await;
    println!("[boot] Loading char create info");
    w.load_char_create().await;
    println!("[boot] Cleaning up instance corpses");
    w.db.cleanup_instance_corpses().await;
    println!("[boot] Loading launcher list");
    w.launchers_load().await;
    Ok(())
}
