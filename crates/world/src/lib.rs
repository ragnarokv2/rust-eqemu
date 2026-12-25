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
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod adventure;
pub mod bazaar_api;
pub mod charcreate;
pub mod charsel;
pub mod cle;
pub mod cli;
pub mod cli_dump;
pub mod client;
pub mod config;
pub mod console;
pub mod console_cmds;
pub mod console_cmds2;
pub mod content_route;
pub mod db;
pub mod dbchar;
pub mod dz;
pub mod dz_mgr;
pub mod dz_process;
pub mod eqtime;
pub mod guilds;
pub mod hooks;
pub mod jsoncpp;
pub mod launchers;
pub mod lfp;
pub mod log_relay;
pub mod login;
pub mod metrics;
pub mod ops;
pub mod player_events;
pub mod pod;
pub mod rule_defaults;
pub mod rules;
pub mod scheduler;
pub mod schema_tables;
pub mod shared_tasks;
#[rustfmt::skip]
pub mod structs;
#[rustfmt::skip]
pub mod structs_zone;
#[cfg(test)]
mod fuzz;
pub mod names;
pub mod text;
pub mod timer;
pub mod web_interface;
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

/// The client UDP port: 9000, as world/main.cpp hard-codes it, or `EQEMU_WORLD_UDP_PORT` when set. The
/// variable is what the test-only C++ patch of crates/eq-bot/DIFF.md reads, so a harness that runs both
/// servers side by side (crates/eq-bot/tests/compare_cpp.rs) starts them the same way.
fn client_udp_port() -> u16 {
    std::env::var("EQEMU_WORLD_UDP_PORT")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(9000)
}

fn die(msg: &str) -> ! {
    eq_log::error!("{msg}");
    std::process::exit(1);
}

/// The `DatabaseUpdate` of this server folder: the updates run against `server.database` (content is read
/// from the same database in this port) and the backup before them is a dump of it under `backups/`.
/// The binary's bot version follows `Bots:Enabled` of the default ruleset.
async fn database_update(
    dir: &std::path::Path,
    cfg: &config::Config,
    pool: mysql_async::Pool,
) -> eq_db_update::DatabaseUpdate {
    use eq_db_update::dump::{Connection, DatabaseDumpService};
    let u = eq_db_update::DatabaseUpdate::new(pool).set_backup(DatabaseDumpService::new(
        dir.to_path_buf(),
        Connection {
            host: cfg.db_host.clone(),
            port: cfg.db_port,
            username: cfg.db_user.clone(),
            password: cfg.db_pass.clone(),
            db: cfg.db_name.clone(),
        },
    ));
    let bots = u.bots_enabled_in_database().await;
    u.set_bots_enabled(bots)
}

/// world_boot.cpp:255-260: with `server.auto_database_updates` on, world loads the `default` ruleset and,
/// when `Bots:Enabled` is false and a `bot_data` table exists, logs it and saves `Bots:Enabled` = true in
/// `rule_values` of the active ruleset (`RuleManager::SetRule(..., db_save, reload)` -> `_SaveRule`:
/// update the row's value and notes, or insert it).
async fn enable_bots_when_tables_exist(pool: &mysql_async::Pool, table: rules::RuleTable) {
    use mysql_async::prelude::Queryable;
    let Ok(mut c) = pool.get_conn().await else {
        return;
    };
    let mut r = rules::Rules::with_defaults(table);
    r.load(&mut c, "default", false).await;
    if r.b("Bots:Enabled") {
        return;
    }
    let found: Vec<mysql_async::Row> = c
        .query("SHOW TABLES LIKE 'bot_data'")
        .await
        .unwrap_or_default();
    if found.is_empty() {
        return;
    }
    eq_log::info!("[main] Bot tables found but rule not enabled, enabling");
    if !r.set("Bots:Enabled", "true", true) {
        return;
    }
    // ruletypes.h:770 is the rule's note
    let note = "Enable of disable bot functionality, default is false";
    let id = r.active_ruleset;
    let exists: Vec<mysql_async::Row> = c
        .query(format!(
            "SELECT 1 FROM rule_values WHERE ruleset_id = {id} AND rule_name = 'Bots:Enabled' LIMIT 1"
        ))
        .await
        .unwrap_or_default();
    let sql = if exists.is_empty() {
        format!(
            "INSERT INTO rule_values (ruleset_id, rule_name, rule_value, notes) VALUES ({id}, 'Bots:Enabled', 'true', '{note}')"
        )
    } else {
        format!(
            "UPDATE rule_values SET rule_value = 'true', notes = '{note}' WHERE ruleset_id = {id} AND rule_name = 'Bots:Enabled'"
        )
    };
    let _ = c.query_drop(sql).await;
}

/// `world database:updates [--skip-backup]` (`WorldserverCLI::DatabaseUpdates`): "Runs database updates
/// manually", whatever `server.auto_database_updates` says. The process's exit code.
pub async fn database_updates(
    dir: &std::path::Path,
    cfg: &config::Config,
    skip_backup: bool,
) -> i32 {
    eq_log::init(eq_log::Platform::World);
    let pool = mysql_async::Pool::new(eq_db_repos::conn::opts(
        &cfg.db_host,
        cfg.db_port,
        &cfg.db_user,
        &cfg.db_pass,
        &cfg.db_name,
    ));
    if !db::Db::new(pool.clone()).ping().await {
        eq_log::error!("[main] Cannot continue without a database connection");
        return 1;
    }
    let update = database_update(dir, cfg, pool.clone())
        .await
        .set_skip_backup(skip_backup);
    let code = match update.check_db_updates().await {
        Ok(()) => 0,
        Err(_) => 1,
    };
    let _ = pool.disconnect().await;
    code
}

/// world.exe's main(): `dir` holds eqemu_config.json
pub async fn run(dir: std::path::PathBuf, hooks: Hooks) {
    run_with(dir, hooks, None).await
}

/// What a process that hosts world next to other programs (`rust-server`: world and the zones) needs of it.
pub struct Hosted {
    /// receives the world loop's event sender once world has booted and listens: the host opens its
    /// zones' in-memory links with it (`Ev::TcpOpen`, `TcpIdent`, `TcpMsg`, `TcpClosed`, with connection
    /// ids from `LOCAL_CONN_BASE` up) and ends world with `Ev::Shutdown`
    pub ready: tokio::sync::oneshot::Sender<tokio::sync::mpsc::UnboundedSender<Ev>>,
}

/// The connection ids below this are the servertalk listener's (it counts up from 1); a host numbers its
/// in-memory links from here.
pub const LOCAL_CONN_BASE: world::ConnId = 1 << 40;

/// `run` inside a host: the same world, except that the host owns the shutdown signal (world installs no
/// handler and ends on `Ev::Shutdown`).
pub async fn run_hosted(dir: std::path::PathBuf, hooks: Hooks, hosted: Hosted) {
    run_with(dir, hooks, Some(hosted)).await
}

async fn run_with(dir: std::path::PathBuf, hooks: Hooks, hosted: Option<Hosted>) {
    use crate::config::Config;
    use crate::db::Db;
    use crate::rules::Rules;
    eq_log::init(eq_log::Platform::World);
    eq_log::info!("[main] Loading server configuration");
    let path = dir.join("eqemu_config.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        die(&format!(
            "Loading server configuration failed ({}): {e}",
            path.display()
        ))
    });
    let cfg = Config::parse(&text)
        .unwrap_or_else(|e| die(&format!("Loading server configuration failed: {e}")));
    eq_log::info!(
        "[main] Connecting to MySQL [{}]@[{}]:[{}]",
        cfg.db_user,
        cfg.db_host,
        cfg.db_port
    );
    let pool = mysql_async::Pool::new(eq_db_repos::conn::opts(
        &cfg.db_host,
        cfg.db_port,
        &cfg.db_user,
        &cfg.db_pass,
        &cfg.db_name,
    ));
    let mut db = Db::new(pool.clone());
    if !db.ping().await {
        die("Cannot continue without a database connection");
    }
    // world_boot.cpp: SetDatabase()->SetLogPath()->LoadLogDatabaseSettings(), then StartFileLogs()
    if let Some(mut c) = db.conn().await {
        let logs = eq_log::resolve_log_path(&dir, &cfg.logs_dir);
        eq_log::start(eq_log::Platform::World, &logs, &mut c, false).await;
    }
    // WorldBoot::DatabaseLoadRoutines
    if cfg.auto_database_updates {
        eq_log::info!("[main] Checking Database Conversions");
        enable_bots_when_tables_exist(&pool, hooks.rules).await;
        if database_update(&dir, &cfg, pool)
            .await
            .check_db_updates()
            .await
            .is_err()
        {
            // the update code has logged why
            std::process::exit(1);
        }
    }
    // WorldBoot::LoadDatabaseConnections: the content database (multi-tenancy)
    if !cfg.content_db_host.is_empty() {
        db = match db.with_content(&cfg) {
            Ok(d) => {
                eq_log::info!(
                    "[main] Content tables are read from [{}]",
                    cfg.content_db_name
                );
                d
            }
            Err((d, why)) => {
                eq_log::error!("[main] {why}; reading content from [{}]", cfg.db_name);
                d
            }
        };
    }
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let metrics_port = cfg.metrics_port;
    let api_port = cfg.api_port;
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
    if metrics_port != 0 {
        let m = metrics::WorldMetrics::new();
        match eq_metrics::serve(metrics_port, m.registry.clone()).await {
            Ok((addr, _)) => eq_log::info!("[main] Metrics on http://{addr}/metrics"),
            Err(e) => eq_log::warn!("[main] Unable to bind metrics port [{metrics_port}]: {e}"),
        }
        w.metrics = Some(m);
    }
    if api_port != 0 {
        let hub = eq_events::Hub::new(player_events::FEED_HELD);
        let app = eq_events::router(hub.clone())
            .merge(bazaar_api::router(bazaar_api::Api::new(w.db.clone())));
        match eq_events::serve_router(api_port, app).await {
            Ok((addr, _)) => eq_log::info!(
                "[main] Event feed on http://{addr}/events, bazaar pages on http://{addr}/bazaar/listings"
            ),
            Err(e) => eq_log::warn!("[main] Unable to bind API port [{api_port}]: {e}"),
        }
        w.events = Some(hub);
    }
    if let Err(e) = boot(&mut w).await {
        die(&e);
    }
    let listener = tokio::net::TcpListener::bind((bind.as_str(), tcp_port))
        .await
        .unwrap_or_else(|e| die(&format!("World port [{tcp_port}] already in use ({e})")));
    eq_log::info!("[main] Server (TCP) listener started on port [{tcp_port}]");
    tokio::spawn(world::servertalk_server(
        listener,
        key.into_bytes(),
        tx.clone(),
    ));
    if w.cfg.telnet_enabled {
        let (ip, port) = (w.cfg.telnet_ip.clone(), w.cfg.telnet_port);
        match tokio::net::TcpListener::bind((ip.as_str(), port)).await {
            Ok(l) => {
                eq_log::info!("[main] Console (TCP) listener started on [{ip}:{port}]");
                tokio::spawn(console::serve(l, tx.clone()));
            }
            Err(e) => {
                eq_log::error!("[main] Console (TCP) listener cannot bind [{ip}:{port}]: {e}")
            }
        }
    }
    for (i, (host, port)) in logins.into_iter().enumerate() {
        eq_log::info!("[main] Added loginserver [{host}]:[{port}]");
        if port == 0 || host.is_empty() {
            eq_log::error!("[main] Connect info incomplete, cannot connect: [{host}:{port}]");
            continue;
        }
        tokio::spawn(world::ls_client(i, host, port, tx.clone()));
    }
    w.start_client_listener(&bind, client_udp_port()).await;
    match hosted {
        // the host has the signal handler and stops its zones before it sends Ev::Shutdown
        Some(h) => {
            let _ = h.ready.send(tx.clone());
        }
        None => {
            let stx = tx.clone();
            tokio::spawn(async move {
                let sig = eq_servertalk::shutdown_signal().await;
                eq_log::info!("[main] Recieved signal: [{sig}]");
                let _ = stx.send(Ev::Shutdown);
            });
        }
    }
    world::run(w, rx).await;
}

/// WorldBoot::DatabaseLoadRoutines + the main() loads, in the C++ order, for what is ported.
pub async fn boot(w: &mut World) -> Result<(), String> {
    eq_log::info!("[boot] Loading variables");
    w.variables = w.db.variables().await.into_iter().collect();
    if let Some(h) = w.variable("hotfix_name").filter(|h| !h.is_empty()) {
        eq_log::info!("[boot] Current hotfix in use: [{h}]");
    }
    eq_log::info!("[boot] Loading zones");
    w.zone_rows = w.db.zones().await;
    if w.zone_rows.is_empty() {
        return Err("Failed to load zones data, check your schema for possible errors".into());
    }
    eq_log::info!("[boot] Loaded [{}] zones", w.zone_rows.len());
    w.db.boot_cleanup(&w.rules).await;
    w.guilds_load().await;
    w.shared_tasks_load().await;
    w.adventure_load().await;
    // rules: UpdateOrphanedRules / UpdateInjectedRules / RestoreRuleNotes are not run (they would
    // delete or rewrite rules this build does not know, e.g. a fork's own rules)
    let set = w.variable("RuleSet");
    let mut c = w.db.conn().await.ok_or("no database connection")?;
    match set {
        Some(s) => {
            eq_log::info!("[boot] Loading rule set [{s}]");
            if !w.rules.load(&mut c, &s, false).await {
                eq_log::error!("[boot] Failed to load ruleset [{s}], falling back to defaults");
            }
        }
        None => {
            if !w.rules.load(&mut c, "default", false).await {
                eq_log::info!("[boot] No rule set configured, using default rules");
            }
        }
    }
    drop(c);
    eq_log::instance()
        .set_print_file_function_and_line(w.rules.b("Logging:PrintFileFunctionAndLine"));
    // SetDiscordHandler, and SetGMSayHandler when the rule is on
    log_relay::register(&w.ev_tx, w.rules.b("Logging:WorldGMSayLogging"));
    w.pe_batch_timer = timer::Timer::new(
        (w.rules
            .i("Logging:BatchPlayerEventProcessIntervalSeconds")
            .max(1) as u32)
            * 1000,
    );
    w.player_events_init().await;
    if w.rules.b("World:ClearTempMerchantlist") {
        eq_log::info!("[boot] Clearing temporary merchant lists");
        w.db.clear_merchant_temp().await;
    }
    eq_log::info!("[boot] Loading EQ time of day");
    let (tod, real) = w.db.load_time(w.rules.i("World:BootHour")).await;
    w.worldclock.set(tod, real);
    eq_log::info!(
        "[boot] Deleted [{}] stale player corpses from database",
        w.db.delete_stale_player_corpses(&w.rules).await
    );
    eq_log::info!("[boot] Purging expired character expedition lockouts and task timers");
    w.db.purge_timers().await;
    eq_log::info!("[boot] Purging expired dynamic zones");
    w.dz_purge_expired().await;
    eq_log::info!("[boot] Purging expired instances");
    w.db.purge_expired_instances(&w.rules).await;
    eq_log::info!("[boot] Loading char create info");
    w.load_char_create().await;
    eq_log::info!("[boot] Cleaning up instance corpses");
    w.db.cleanup_instance_corpses().await;
    if w.rules.b("Zone:StateSavingOnShutdown") {
        w.db.purge_zone_states(w.rules.i("Zone:StateSaveClearDays").max(0) as u32)
            .await;
    }
    eq_log::info!("[boot] Loading launcher list");
    w.launchers_load().await;
    Ok(())
}
