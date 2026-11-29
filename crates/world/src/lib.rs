//! rust-world: a port of EQEmu's world.exe (NMS-Release public tree).
//!
//! * the servertalk hub for zones, ucs, queryserv and eqlaunch (world/zoneserver.cpp, zonelist.cpp,
//!   launcher_*.cpp, ucs.cpp, queryserv.cpp)
//! * the loginserver link (world/login_server*.cpp)
//! * the client list (world/clientlist.cpp, cliententry.cpp) and who/LFG/guild relays
//! * RoF2 character select (world/client.cpp, worlddb.cpp)
//!
//! Generated files: `structs.rs`/`structs_zone.rs` (tools/regen_structs.sh, from world.pdb and
//! zone.pdb with compile-time size/offset asserts), `ops.rs` (tools/gen_ops.py),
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
