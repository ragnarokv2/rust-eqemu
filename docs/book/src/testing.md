# Testing

## Unit and integration tests

Run the smallest crate or integration target that covers your change. Unit tests run without a server. Integration tests that need EQEmu data use `EQEMU_SERVER_DIR` to locate a server directory and MariaDB settings. They use loopback test ports and create `zz_*` scratch tables with `CREATE TABLE ... LIKE`, then drop them. Tests that need the server directory skip if it is unavailable. [Environment variables](https://github.com/ragnarokv2/rust-eqemu/blob/main/README.md#build-and-test) · [Test conventions](https://github.com/ragnarokv2/rust-eqemu/blob/main/CONTRIBUTING.md)

```sh
cargo test -p eq-quest-lua
cargo test -p rust-world --test client_flow
```

## Headless coverage, soak and the C++ oracle

`eq-bot` drives the RoF2 protocol. With `EQEMU_SERVER_DIR` configured, run the flow and coverage scenarios to exercise client-visible behaviour, or run the ignored soak test to exercise concurrent clients and inspect server timing.

```sh
cargo test -p eq-bot --test full_flow --test coverage
cargo test -p eq-bot --test soak -- --ignored test_soak_5_bots_2_min --nocapture
```

The differential oracle runs scenarios (`basic`, `merchant`, `inventory`, `group`, `trade`, `quest`, `spells`, `kill`) against both the pinned C++ server and Rust, comparing packets and database effects. Set `EQBOT_CPP_BIN` and `EQBOT_CPP_SRC` to the upstream build and source tree and follow the differential guide for the required assets and output. For side-by-side latency, CPU and memory measurements under load, run the ignored `compare_cpp` harness. Both jobs run automatically in `.github/workflows/acceptance.yml` on Linux arm64 alongside the sharded bot scenarios and crate database tests. [Bot test guide](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/eq-bot/README.md#tests) · [C++ differential guide](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/eq-bot/DIFF.md) · [C++ load comparison](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/eq-bot/COMPARE.md)

```sh
cargo test -p eq-bot --test diff_cpp -- --nocapture --test-threads 1
cargo test -p eq-bot --test compare_cpp -- --ignored --nocapture
```

## Fuzz tests

The Cargo test suite includes fuzz-style tests for malformed packets and other inputs. Run a focused target with the `fuzz` name filter. Some tests replay real content files when they are available. [Example Lua fuzz tests](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/eq-quest-lua/src/tests/fuzz.rs)

```sh
cargo test -p eq-quest-lua fuzz
```

## Replacement ledger

`check` verifies that committed inventories match the code and that the tracked gap counts stay within the ratchet. When a port changes coverage, run `cargo run -p eq-ledger -- write`, inspect the changed TSVs, then run the check. [Ledger format and evidence rules](https://github.com/ragnarokv2/rust-eqemu/blob/main/docs/ledger/README.md)

```sh
cargo run -p eq-ledger -- check
```

## Local resource limits

On shared build machines, take a build slot before starting a heavy Cargo job and release it when the job ends. Check available RAM, limit concurrent builds, use `-j 2` or `-j 1` on constrained machines and give soak runs enough memory to measure the server reliably. On Windows, use the same MSVC/LuaJIT setup as for a [release build](quick-start.md#build).
