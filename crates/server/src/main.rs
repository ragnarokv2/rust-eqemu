//! rust-server: world and every zone in one process. Run from the server folder (or pass it):
//! `rust-server [server folder]`. It replaces `rust-world`, `eqlaunch` and the `rust-zone` processes;
//! the loginserver (when `login.json` exists or the config says so), ucs and queryserv run on threads of
//! this process when the config turns them on; each is also still a program of its own.

use std::path::PathBuf;

fn main() {
    let dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    if dir.to_string_lossy().starts_with('-') {
        eq_log::error!("usage: rust-server [server folder]");
        std::process::exit(1);
    }
    std::process::exit(rust_server::run(&dir, rust_server::Hooks::vanilla()));
}
