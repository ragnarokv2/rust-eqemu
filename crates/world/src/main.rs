//! rust-world: drop-in for world.exe. Run from the server folder (or pass it):
//! `rust-world [server folder]`. Reads eqemu_config.json there, listens on the world TCP port
//! (servertalk) and UDP 9000 (clients), and connects to the configured loginservers.
//!
//! `rust-world [server folder] database:updates [--skip-backup]` applies the pending database updates
//! and ends (world.exe's `database:updates`).

use std::path::PathBuf;

fn main() {
    rust_world::run_big_stack(world_main());
}

async fn world_main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "database:updates") {
        args.remove(i);
        let skip_backup = args.iter().any(|a| a == "--skip-backup");
        args.retain(|a| a != "--skip-backup");
        let dir = args
            .first()
            .map_or_else(|| PathBuf::from("."), PathBuf::from);
        if args.len() > 1 || dir.to_string_lossy().starts_with('-') {
            eq_log::error!("usage: rust-world [server folder] database:updates [--skip-backup]");
            std::process::exit(1);
        }
        std::process::exit(rust_world::database_updates(dir, skip_backup).await);
    }
    let dir = args
        .first()
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    if dir.to_string_lossy().starts_with('-') {
        eq_log::error!("usage: rust-world [server folder]");
        std::process::exit(1);
    }
    rust_world::run(dir, rust_world::Hooks::vanilla()).await;
}
