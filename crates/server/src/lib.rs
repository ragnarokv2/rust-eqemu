//! rust-server: world and every zone in one process. Not in the C++, where world, each zone and the
//! launcher that starts the zones are processes of their own.
//!
//! * world is `rust-world`, unchanged, on its own thread and runtime (`rust_world::run_hosted`);
//! * each zone is `rust-zone`'s `Server` with its own thread, event loop, database pool and UDP port
//!   (`rust_zone::run_hosted`), linked to world by two channels in place of the TCP connection (`link`);
//! * the host starts and restarts the zone threads (`zones`), which is what `eqlaunch` does for
//!   processes, and passes the shutdown signal on: the zones save and stop first, then world.
//!
//! `rust-world` and `rust-zone` stay as they are: the same code as separate processes.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod link;
pub mod saves;
pub mod services;
pub mod zones;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub use link::LocalLinks;
pub use zones::{HostConfig, Supervisor, ZoneInfo, ZoneMain, ZoneStart};

/// The whole shutdown ends within this: a service manager kills after 90 s, and then nothing says what
/// was lost.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(75);

/// Of that, how long the zones get to save their clients and flush their writes (more than
/// `rust_zone::writer::SHUTDOWN_FLUSH`, their own limit), and how long the save queue gets after them.
const ZONE_WAIT: Duration = Duration::from_secs(45);
const SAVE_WAIT: Duration = Duration::from_secs(15);

const _: () = assert!(ZONE_WAIT.as_secs() + SAVE_WAIT.as_secs() < SHUTDOWN_LIMIT.as_secs());

/// How long one of the other server programs gets to end.
const SERVICE_WAIT: Duration = Duration::from_secs(10);

/// What a server fork plugs in: world's hooks and the zones' (every zone thread gets a clone).
pub struct Hooks {
    pub world: rust_world::Hooks,
    pub zone: rust_zone::Hooks,
}

impl Hooks {
    /// Upstream EQEmu.
    pub fn vanilla() -> Hooks {
        Hooks {
            world: rust_world::Hooks::vanilla(),
            zone: rust_zone::Hooks::vanilla(),
        }
    }
}

/// A panic in any thread goes to the log (the `Crash` category: console and the crash file of the
/// thread's program) before the default report.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        eq_log::log!(
            General,
            Crash,
            "thread [{}] panicked: {info}",
            thread.name().unwrap_or("unnamed")
        );
        default(info);
    }));
}

fn start_service(
    services: &mut Vec<services::Service>,
    name: &'static str,
    main: services::ServiceMain,
) {
    match services::Service::start(name, main) {
        Ok(s) => {
            eq_log::info!("[host] Started [{name}] in this process");
            services.push(s);
        }
        Err(e) => eq_log::error!("[host] Unable to start the thread of [{name}]: {e}"),
    }
}

/// `rust_zone::run_hosted` on the calling thread, as `rust-zone`'s `main` runs `rust_zone::run`.
pub fn zone_main(dir: PathBuf, hooks: rust_zone::Hooks) -> ZoneMain {
    Arc::new(move |start: ZoneStart| {
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                eq_log::error!("[host] Unable to build a zone's runtime: {e}");
                return 1;
            }
        };
        rt.block_on(rust_zone::run_hosted(
            start.args,
            &dir,
            hooks.clone(),
            start.hosted,
        ))
    })
}

/// Runs world and the zones until a shutdown signal (SIGINT, SIGTERM, SIGHUP) or until world ends
/// (`#shutdown`). `dir` holds eqemu_config.json. Returns the process exit code.
pub fn run(dir: &Path, hooks: Hooks) -> i32 {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eq_log::error!("[host] Unable to build the host's runtime: {e}");
            return 1;
        }
    };
    rt.block_on(serve(dir.to_path_buf(), hooks))
}

async fn serve(dir: PathBuf, hooks: Hooks) -> i32 {
    let cfg = match HostConfig::load(&dir) {
        Ok(c) => c,
        Err(e) => {
            eq_log::error!("[host] Loading server configuration failed: {e}");
            return 1;
        }
    };
    log_panics();
    // listening from here on: a signal during the boot is not the default action (an unsaved exit)
    let mut signal = tokio::spawn(eq_servertalk::shutdown_signal());

    let (ready, world_up) = tokio::sync::oneshot::channel();
    let (world_dir, world_hooks) = (dir.clone(), hooks.world);
    let world = std::thread::Builder::new()
        .name("world".into())
        .spawn(move || {
            rust_world::run_big_stack(rust_world::run_hosted(
                world_dir,
                world_hooks,
                rust_world::Hosted { ready },
            ))
        });
    let world = match world {
        Ok(t) => t,
        Err(e) => {
            eq_log::error!("[host] Unable to start the world thread: {e}");
            return 1;
        }
    };
    // world reads the configuration and the database and starts the log system (a failure there ends
    // the process, as in rust-world)
    let world_events = tokio::select! {
        r = world_up => match r {
            Ok(tx) => tx,
            Err(_) => {
                eq_log::error!("[host] World ended before it was up");
                return 1;
            }
        },
        sig = &mut signal => {
            eq_log::info!("[host] Recieved signal: [{}] while world was starting", sig.unwrap_or(0));
            return 0;
        }
    };
    eq_log::info!(
        "[host] World is up; keeping [{}] zones asleep, at most [{}] zone threads, [{}] static zones",
        cfg.spare_zones,
        cfg.max_zones,
        cfg.static_zones.len()
    );

    // one save queue for all zones, on a thread of its own: what a zone queued is written even when
    // that zone is gone
    let saves = match rust_zone::config::Config::load(&dir)
        .and_then(|c| saves::Saves::start(c.db).map_err(|e| e.to_string()))
    {
        Ok(s) => Some(s),
        Err(e) => {
            eq_log::warn!("[host] No shared save queue ({e}); every zone keeps its own");
            None
        }
    };
    // The other programs start once world has loaded the log settings (they take the process's).
    // World keeps trying its loginserver, and the chat server and QueryServ keep trying world, so the
    // order among them does not matter.
    let mut services = Vec::new();
    let folder = if dir.is_dir() {
        dir.clone()
    } else {
        dir.parent().map(Path::to_path_buf).unwrap_or_default()
    };
    if cfg
        .login
        .unwrap_or_else(|| folder.join("login.json").is_file())
    {
        let d = folder.to_string_lossy().into_owned();
        start_service(
            &mut services,
            "login",
            Arc::new(move || {
                let d = d.clone();
                Box::pin(async move { rust_login::run_hosted(&d).await })
            }),
        );
    }
    if cfg.ucs {
        let config = folder
            .join("eqemu_config.json")
            .to_string_lossy()
            .into_owned();
        start_service(
            &mut services,
            "ucs",
            Arc::new(move || {
                let config = config.clone();
                Box::pin(async move { rust_ucs::run_hosted(&config).await })
            }),
        );
    }
    if cfg.queryserv {
        let d = folder.to_string_lossy().into_owned();
        start_service(
            &mut services,
            "queryserv",
            Arc::new(move || {
                let d = d.clone();
                Box::pin(async move { rust_queryserv::run_hosted(&d).await })
            }),
        );
    }
    let links = LocalLinks::new(world_events.clone());
    let mut zones = Supervisor::new(cfg, zone_main(dir, hooks.zone), Some(links.zone_link()));
    if let Some(s) = &saves {
        zones.share_saves(s.writer.clone());
    }
    zones
        .run(async {
            let world_ended = async {
                while !world.is_finished() {
                    eq_clock::real::sleep(Duration::from_millis(250)).await;
                }
            };
            tokio::select! {
                sig = &mut signal => eq_log::info!("[host] Recieved signal: [{}]", sig.unwrap_or(0)),
                _ = world_ended => eq_log::info!("[host] World ended"),
            }
        })
        .await;

    // the zones first: they tell world about their clients while they save and kick them
    eq_log::info!("[host] Shutting down the zones");
    let limit = eq_clock::real::now() + SHUTDOWN_LIMIT;
    let left = || limit.saturating_duration_since(eq_clock::real::now());
    let zones_ended = zones.stop_all(ZONE_WAIT).await;
    // each zone waited for its saves; what a zone that did not end left queued is written now
    let saves_written = match saves {
        Some(s) => s.stop(SAVE_WAIT).await,
        None => true,
    };
    eq_log::info!("[host] Shutting down world");
    let _ = world_events.send(rust_world::Ev::Shutdown);
    while !world.is_finished() && !left().is_zero() {
        eq_clock::real::sleep(Duration::from_millis(5)).await;
    }
    if !world.is_finished() {
        eq_log::error!("[host] World did not end within the shutdown's {SHUTDOWN_LIMIT:?}");
        return 1;
    }
    if world.join().is_err() {
        eq_log::error!("[host] World ended in a panic");
        return 1;
    }
    // last: the zones wrote their player events to QueryServ and world spoke to the loginserver
    // while they stopped
    for s in services.into_iter().rev() {
        eq_log::info!("[host] Stopping [{}]", s.name);
        s.stop(SERVICE_WAIT.min(left())).await;
    }
    eq_log::info!("[host] Shutdown complete");
    if zones_ended && saves_written { 0 } else { 1 }
}
