//! rust-world: drop-in for world.exe. Run from the server folder (or pass it):
//! `rust-world [server folder]`. Reads eqemu_config.json there, listens on the world TCP port
//! (servertalk) and UDP 9000 (clients), and connects to the configured loginservers.

use std::path::PathBuf;

fn main() {
    rust_world::run_big_stack(world_main());
}

async fn world_main() {
    // `rust-world world:version`, `--help`...: a world/cli command runs in the current folder and exits
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = rust_world::cli::run(std::path::Path::new("."), &args).await {
        std::process::exit(code);
    }
    let dir = args
        .first()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    if dir.to_string_lossy().starts_with('-') {
        eq_log::error!("usage: rust-world [server folder]");
        std::process::exit(1);
    }
    rust_world::run(dir, rust_world::Hooks::vanilla()).await;
}
