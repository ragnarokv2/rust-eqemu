//! rust-zone: drop-in for zone.exe. Run from the server folder, with zone.exe's arguments:
//! `rust-zone [zone[:port] [launcher [instance]]]` (no zone or `dynamic_*` = sleep until world boots one).

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = rust_zone::run(args, std::path::Path::new("."), rust_zone::Hooks::vanilla()).await;
    std::process::exit(code);
}
