//! rust-zone: drop-in for zone.exe. Run from the server folder, with zone.exe's arguments:
//! `rust-zone [zone[:port] [launcher [instance]]]` (no zone or `dynamic_*` = sleep until world boots one).

/// The zone loop's futures are large (every opcode arm, nested database futures) and the Windows
/// main thread has a 1 MB stack, so the runtime runs on a thread with an explicit stack.
const STACK_BYTES: usize = 32 << 20;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let t = std::thread::Builder::new()
        .name("zone".into())
        .stack_size(STACK_BYTES)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime")
                .block_on(rust_zone::run(
                    args,
                    std::path::Path::new("."),
                    rust_zone::Hooks::vanilla(),
                ))
        })
        .expect("spawn the zone thread");
    let code = t.join().unwrap_or(1);
    std::process::exit(code);
}
