# Introduction

rust-eqemu ports the EQEmu server to Rust. Its goal is behaviour parity with [upstream EQEmu at `1d9cb5c`](https://github.com/EQEmu/EQEmu/commit/1d9cb5c) for the Rain of Fear 2 (RoF2) client. Standalone binaries use the existing EQEmu configuration, database schema and wire protocols, so operators can replace one server program at a time.

Rust gives the project memory safety in safe code. Unit tests, C++ oracles and a headless RoF2 client check that the port preserves observable behaviour. Operators can also run the stack in one process, hot-reload supported game data and expose Prometheus metrics. See [Metrics](metrics.md), [Hot reload](hot-reload.md) and the [repository README](https://github.com/ragnarokv2/rust-eqemu/blob/main/README.md).

Perl quests and zones for other client versions are outside the parity target. Server bots and mercenaries are ported and off by default. The headless clients in [Testing](testing.md) are test tools.

Start with [Quick start](quick-start.md) to run the server or [Status](status/index.md) to browse the replacement ledger.

For the full parity criteria and evidence standards, read the [replacement plan](https://github.com/ragnarokv2/rust-eqemu/blob/main/docs/replacement-plan.md). The [repository documentation index](https://github.com/ragnarokv2/rust-eqemu/blob/main/docs/README.md) lists the source guides and crate READMEs.
