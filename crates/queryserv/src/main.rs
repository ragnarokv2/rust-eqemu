//! rust-queryserv: a port of EQEmu's queryserv.exe. The server itself is the library (lib.rs).

#[tokio::main]
async fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    std::process::exit(rust_queryserv::run(&dir).await);
}
