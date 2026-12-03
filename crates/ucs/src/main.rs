//! rust-ucs: a port of EQEmu's ucs.exe. The server itself is the library (lib.rs).

#[tokio::main]
async fn main() {
    std::process::exit(rust_ucs::run(std::env::args().skip(1)).await);
}
