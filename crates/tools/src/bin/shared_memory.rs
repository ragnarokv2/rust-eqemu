//! shared_memory for upstream EQEmu's layout; see `eqemu_tools::shared_memory`.
fn main() -> std::process::ExitCode {
    eqemu_tools::shared_memory::main(eqemu_tools::shared_memory::Vanilla)
}
