# rust-eqemu

One Cargo workspace for the Rust spike ports of the EQEmu server programs. It used to be four repos
(`rust-login`, `rust-ucs`, `rust-queryserv`, `rust-tools`); each was imported with its history
(`git subtree add`), then the code they had copied from each other was pulled into two shared crates.
Each binary keeps its exe name and its behaviour.

## Crates

| crate | kind | what it is |
|---|---|---|
| `crates/loginserver` | bin `rust-login` | replaces `loginserver.exe` (see its README) |
| `crates/ucs` | bin `rust-ucs` | replaces `ucs.exe` (see its README) |
| `crates/queryserv` | bin `rust-queryserv` | replaces `queryserv.exe` (see its README) |
| `crates/tools` | bins `eqlaunch`, `shared_memory` + lib `eqemu_tools` | replace `eqlaunch.exe` and `shared_memory.exe` |
| `crates/eq-stream` | lib | the EQ reliable-UDP stream (`reliable_stream_connection.cpp`), used by loginserver and ucs |
| `crates/eq-servertalk` | lib | servertalk framing, handshake build/parse/check, socket writer task, used by all four |

`crates/tools/tools/pdbdump` (with `genlayout.py`) regenerates `crates/tools/src/layout.rs` from
`zone.pdb`. It is its own workspace and is not built by `cargo build --workspace`.

`crates/tools` stays one package, not separate `eqlaunch` and `shared_memory` crates: both binaries use
its `config.rs` and `strings.rs`, so a split would need a third library crate for them and would remove
no duplicated code.

## Build and test

```
export PATH="$HOME/.cargo/bin:$PATH"     # Git Bash
cd /c/eqdev/rust-eqemu
cargo build --release --workspace
cargo test --workspace
cargo clippy --workspace --all-targets
```

The DB tests use the local MariaDB from `C:\eqdev\server` (the loginserver and queryserv ones skip when it is unreachable; the ucs itest needs it). They write
only to `zz_rustlogin_*`, `zz_rustucs_*` and `zz_rustqs_*` scratch tables, which they create with
`CREATE TABLE ... LIKE` and drop afterwards. `shared_memory_compare` runs the Rust `shared_memory` with the
server folder as its working directory (for `eqemu_config.json`), writes into the test target directory,
and compares it with the files in `C:\eqdev\server\shared`, which it only reads. No test binds a port the
live server uses: the e2e test uses 25996-26000 and the rest use ephemeral ports.

## Run in place of the C++ programs

Stop the C++ program first: each Rust binary binds the same ports.

| C++ | Rust |
|---|---|
| `loginserver.exe` | `C:\eqdev\rust-eqemu\target\release\rust-login.exe C:\eqdev\server` |
| `ucs.exe` | `C:\eqdev\rust-eqemu\target\release\rust-ucs.exe --config C:\eqdev\server\eqemu_config.json` (optional `--opcodes <file>`) |
| `queryserv.exe` | `C:\eqdev\rust-eqemu\target\release\rust-queryserv.exe C:\eqdev\server` (the server folder or the `eqemu_config.json` path) |
| `eqlaunch.exe <name>` | from `C:\eqdev\server`: `C:\eqdev\rust-eqemu\target\release\eqlaunch.exe <launcher name>` |
| `shared_memory.exe` | from `C:\eqdev\server`: `C:\eqdev\rust-eqemu\target\release\shared_memory.exe` (optional `items`, `spells`, `-hotfix=<name>`, and the Rust-only `--shared-dir=<path>`) |

`eqlaunch` and `shared_memory` look for `eqemu_config.json` in the current directory and then its parent,
as the C++ does, so start them from the server folder. `eqlaunch` starts the zone exe named by `server.launcher.exe`
(default `zone.exe`) relative to the current directory.

## What was deduplicated

**eq-stream.** `rust-ucs/src/proto.rs` was a copy of `rust-login/src/proto.rs` (same sha256 as the
committed loginserver file). There is now one copy. The ucs changes are fields of `eq_stream::Opts`:

| option | loginserver (`Opts::default()`) | ucs |
|---|---|---|
| `resend_delay_ms`, `_factor`, `_min`, `_max` | 30, 1.25, 150, 5000 (C++ defaults) | `Network:ResendDelayBaseMS/Factor/MinMS/MaxMS` rules |
| `stale_connection_ms` | 60000 | 600000 (as `Clientlist::Clientlist`) |
| `max_fragment_total` | 1 MiB | 64 KiB |

**eq-servertalk.** These pieces existed in two to four copies:
- `FrameReader`, `frame`, `message`, `parse_message`: in loginserver, ucs, queryserv and tools.
- `server_hello` and `parse_handshake`: in loginserver and queryserv.
- the handshake builder: in ucs, queryserv (`client_handshake`) and tools.
- the socket writer task (channel to `write_all`): in loginserver and queryserv.

There is one copy of each now. One small helper is new: `check_handshake(payload, credentials)`. It is
the parse-and-compare step that loginserver and queryserv both did, and it returns
Accepted(ident) / Malformed / BadCredentials. Each caller still decides what to do with the result.

## What stayed separate, and why

- **The servertalk connection loops.** There are three client loops and two server loops, and they
  behave differently. One shared loop would change at least one program, so each program keeps its own:
  - The ucs world link only receives. It writes the handshake straight to the socket and reconnects at
    once if that write fails. It logs connect errors with the error text, once per outage, and it logs
    oversized frames and messages it cannot parse.
  - The queryserv world link has a writer task and sends WorldUp/WorldDown to the main loop, which
    sends LFGuild replies through it. It logs a connect failure once per outage without the error text,
    and it drops bad frames silently.
  - The eqlaunch link is part of a single-threaded `select!` loop, next to the 32 ms zone tick. It logs
    every failed connect (every 100 ms) and sets TCP_NODELAY. On connect, and again on every server
    hello, it sends the handshake, LauncherConnectInfo and every zone status. It does not connect at all
    when the world port is 0.
  - Server side, the loginserver handles TCP inside its synchronous event loop. It accepts a handshake
    at any time, requires empty credentials and routes only "World". The queryserv zone server is one
    async task per connection. It takes only the first handshake, requires the world key, routes only
    "Zone", and logs malformed and bad-credential handshakes differently.
- **Keepalive.** None of the four sends servertalk keepalives (world sends `ServerOP_KeepAlive`, and ucs
  and eqlaunch ignore it), so there is nothing to share.
- **eq-config: not created.** The four config readers are similar, but they do not behave the same way:
  - loginserver reads `login.json` by section and key, with typed int/bool/str getters.
  - ucs walks a path. A non-string value comes back as its JSON text (objects too), null gives the
    default, and ports go through `Strings::ToInt`.
  - queryserv reads one key at a time. Strings, numbers and bools become text, anything else gives the
    default, and ports go through Rust `parse` (junk gives 0).
  - tools walks a path with the queryserv value rule, and ports go through `Strings::ToUnsignedInt`.

  The two opcode-file parsers also accept different lines. The loginserver's takes `#` comments, hex or
  decimal values and any key. The ucs one requires the `OP_` prefix and reads only the leading hex
  digits. A shared reader would change what some config or opcode lines parse to.
- **eq-db: not created.** Each crate's connection setup is a five-call `OptsBuilder` chain, and the
  chains differ:
  - loginserver and queryserv set `wait_timeout(None)`.
  - ucs does not.
  - shared_memory adds `init(["SET NAMES latin1"])` and uses one `Conn` instead of a `Pool`.

  The others send no `SET NAMES` and keep mysql_async's default charset, and that is unchanged. A wrapper
  would be as long as each chain. The scratch-table test harnesses are tied to each crate's own `Tables`
  and config, so they stay too.
- Smaller copies were left where they are: `cstr` helpers, `Strings::ToInt` in ucs `text.rs` and tools
  `strings.rs` (they differ on NUL bytes), and the `OP_PLAYER_EVENT` / `OP_SERVER_RELOAD_REQUEST` constants.

## Differences found between the copies

- **Stream.** The three resend/stale options and the 64 KiB fragment cap (see the table above). ucs
  also clamps with `max.max(min)`, so a rule with max below min cannot panic `clamp`; with the
  loginserver's constants this changes nothing. ucs compiled `new_client` for tests only; it is public
  now, because the loginserver's healthcheck uses it.
- **`message()`.** loginserver and queryserv pad an empty payload and the legacy-colliding length
  43061256 to one byte. ucs (test-only) and tools padded only the empty payload. The shared version pads
  both. That cannot change eqlaunch, whose payloads are 64 and 44 bytes, and every receiver drops a
  frame that large (16 MiB cap) anyway.
- **Frame reader.** tools had its own `drain(&mut Vec)`. It reported the oversized length and told a
  zero-length message (dropped silently) apart from a truncated one (logged). That is kept as
  `eqemu_tools::servertalk::events` on top of the shared `FrameReader`, whose `Err` now carries the
  announced length (the other callers ignore it).
- **`parse_handshake`.** The loginserver returned latin1 `String`s and queryserv bytes. The shared one
  returns bytes, and the loginserver compares against `b"World"` and empty credentials, which is the
  same check.
- **`parse_message`.** ucs wrote the bounds check as `len > p.len() - 6`, the others as `6 + len > p.len()`.
  They are the same once `p.len() >= 6` has been checked.

## Dependencies

There is one `Cargo.lock`, merged from the four repo locks; every package keeps the version its repo had
locked. Cargo unifies features across the workspace, so `eqlaunch` and `shared_memory` now compile tokio
with the extra features the other crates enable (`rt-multi-thread`, `sync`). Both declare
`#[tokio::main(flavor = "current_thread")]`, so their runtime is unchanged. Only the exe size grows
(eqlaunch 722 KB to 864 KB).

## Tests per crate

| crate | before (repo) | after | moved |
|---|---|---|---|
| loginserver | 39 unit + 1 e2e | 22 unit + 1 e2e | 15 stream tests to eq-stream, 2 framing tests to eq-servertalk |
| ucs | 36 (incl. itest) | 19 | its 15 stream tests duplicated the loginserver's, so they are one set in eq-stream; 2 framing tests to eq-servertalk |
| queryserv | 23 (incl. itest) | 21 | 2 framing tests to eq-servertalk |
| tools | 7 lib + 2 eqlaunch + 4 shared_memory + 2 fake-world + 1 compare | 6 + 2 + 4 + 2 + 1 | 1 handshake test to eq-servertalk |
| eq-stream | - | 17 | the 15 stream tests + 2 new (fragment cap and resend delays as options) |
| eq-servertalk | - | 8 | 7 moved framing tests + 1 new (`check_handshake`) |
| **total** | **115** | **103** | the 15 duplicate stream tests now run once; 3 tests are new |

## Lines of code (non-blank, test code excluded)

Counted over `src/`, without `#[cfg(test)]` items, `itest.rs` or `tests/`. Comments are included.

| crate | before | after |
|---|---|---|
| loginserver | 2699 | 2010 |
| ucs | 3393 | 2712 |
| queryserv | 2032 | 1940 |
| tools | 2520 | 2468 |
| eq-stream | - | 645 |
| eq-servertalk | - | 117 |
| **total** | **10644** | **9892** |
