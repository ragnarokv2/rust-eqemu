//! rust-login: EQEmu's loginserver in Rust. See README.md. The server itself is the library (lib.rs).

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `rust-login [dir] <group:command> [args]` runs one account command (loginserver_command_handler.cpp)
    if let Some(i) = args.iter().position(|a| rust_login::is_command(a)) {
        let dir = if i > 0 { args[0].as_str() } else { "." };
        std::process::exit(rust_login::run_command(dir, &args[i..]).await);
    }
    let dir = args.first().cloned().unwrap_or_else(|| ".".into());
    std::process::exit(rust_login::run(&dir).await);
}
