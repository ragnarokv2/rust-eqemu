# Quick start

Start with an EQEmu server directory and a reachable MariaDB containing the EQEmu schema and game content. Keep `eqemu_config.json`, the opcode files and the configured maps, quests and other assets in that directory. If you run the loginserver locally, include its `login.json` and login opcode files. World reads the database and loginserver connection settings from `eqemu_config.json`. See [the world README](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/world/README.md#run) and [the loginserver README](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/loginserver/README.md#run-it-in-place-of-loginserverexe).

## Build

From the repository root, use the Rust toolchain pinned by `rust-toolchain.toml`.

```sh
cargo build --release --workspace
```

On Windows, use an x64 Native Tools shell with the Visual Studio C++ build tools for vendored LuaJIT. On Linux, install a C compiler and make. The examples below use Windows executable names. See [the build requirements](https://github.com/ragnarokv2/rust-eqemu/blob/main/README.md#build-and-test).

## Run

Use the binaries from `target/release/` and start them with the EQEmu server directory as the working directory. Stop any programs already using the same ports. For a server and client on the same machine, the README lists the service bind settings you can set to loopback. [Bind settings](https://github.com/ragnarokv2/rust-eqemu/blob/main/README.md#build-and-test)

For the **single-process** stack, run:

```text
rust-server.exe
```

World starts Rust zones on demand. The host also starts UCS and QueryServ by default, and starts the loginserver when it finds `login.json`. See [host settings](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/server/README.md#settings).

For **separate processes**, run `shared_memory.exe` to build shared data. After it exits, start the remaining programs in order, each in its own terminal. Start `rust-login.exe` when hosting your own loginserver. A zone started without arguments waits for world to assign it a zone.

```text
shared_memory.exe
rust-login.exe
rust-world.exe
rust-ucs.exe --config eqemu_config.json
rust-queryserv.exe
rust-zone.exe
```

For launcher-managed zones, use `eqlaunch.exe <launcher name>` with your configured launcher and zone executable. See [the standalone binary reference](https://github.com/ragnarokv2/rust-eqemu/blob/main/README.md#run-in-place-of-the-c-programs).

## Connect a RoF2 client

For a local loginserver and a client on the same machine, set the client’s `eqhost.txt` to:

```ini
[LoginServer]
Host=127.0.0.1:5999
```

Use the loginserver hostname and `client_configuration.sod_port` from `login.json` if they differ. Log in with an account on that loginserver, select the registered world, then select or create a character and enter the game. [Loginserver ports and accounts](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/loginserver/README.md#run-it-in-place-of-loginserverexe) · [EQEmu client setup](https://docs.eqemu.dev/play/play-guide/)
