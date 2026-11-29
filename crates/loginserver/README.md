# rust-login: EQEmu loginserver in Rust (throwaway spike)

A port of EQEmu's `loginserver` (C++, `main` as of 2026-11-17) to Rust, to show what porting the
server would be like. It is a spike, not a production server. The C++ source is the spec, and the
comments point at the C++ function that each piece ports.

## Run it in place of loginserver.exe

```
cd C:\eqdev\rust-eqemu
cargo build --release -p rust-login
# stop loginserver.exe first: this binds the same ports
target\release\rust-login.exe C:\eqdev\server
```

This crate is part of the `rust-eqemu` workspace: the reliable-UDP stream (`proto.rs` below) is now the
shared `eq-stream` crate and the servertalk framing is `eq-servertalk` (see the workspace README).

The only argument is the server folder. It defaults to `C:\eqdev\server`. The binary reads
`login.json`, `login_opcodes.conf`, `login_opcodes_sod.conf` and `login_opcodes_larion.conf` from
that folder. It binds the same ports as the C++ server:

| What | Port | Config key |
|---|---|---|
| Titanium clients (UDP) | 5998 | `client_configuration.titanium_port` |
| SoD/RoF2 clients (UDP) | 5999 | `client_configuration.sod_port` |
| Larion clients (UDP) | 15900 | `client_configuration.larion_port` (the C++ server always opens it too) |
| World servers (TCP) | 5998 | `general.listen_port` |
| Web API (HTTP) | 6000 | `web_api.port`, only when `web_api.enabled` (C++ default: true) |

The world server reconnects on its own after you swap the loginserver. Each step is logged to
stdout. Usernames are logged, but passwords, keys and the DB password never are. (The C++ server
logs the world's account password; this port does not.)

**It writes to the database exactly where the C++ server does.** With your `login.json`
(`auto_create_accounts: true`), logging in with an unknown name creates the account. These are
the writes:
- `last_ip_address` update on each login (`DoSuccessfulLogin`)
- account creation (`CreateAccountFromContext`)
- legacy-hash upgrade (`VerifyAndUpdateLoginHash`)
- the `login_world_servers` insert and update on world registration
- the `login_server_admins` hash upgrade
- `ServerOP_LSAccountUpdate` from trusted worlds
- the web API account routes

## Implemented

- **Reliable UDP** (`proto.rs`, from `reliable_stream_connection.cpp`):
  - session request/response, and `OutOfSession` for unknown peers
  - keyed CRC32 (2 bytes)
  - `OP_Packet` with sequences, acks and out-of-order acks, plus the out-of-order queue
  - fragments in both directions
  - `Combined` and `AppCombined`, and the hold-buffer combining on send
  - padding, keepalive, session stats, disconnect, stale/close timers
  - resend with the C++ delay and backoff rules and its 30 s give-up

  The loginserver uses no encode passes (`EQStreamManagerInterfaceOptions(port, false, false)`),
  so XOR and zlib passes are not implemented.
- **Client login flow** (`login.rs` and `main.rs`, from `client.cpp`):
  - SessionReady, answered with the ChatMessage handshake
  - Login: eqcrypt DES-CBC decrypt, `ls:user` split, healthcheck user, account lookup, password
    check, LoginAccepted with the encrypted PlayerLoginReply and a random 10-char key
  - SoD expansion packet, and the Titanium expansion fields
  - ServerListRequest, answered with ServerListResponse (local/remote IP choice, list type flags,
    status, Larion layout)
  - PlayEverquestRequest, then UsertoWorldReq to the world, then the world's UsertoWorldResp (and
    the legacy RespLeg). That sends ClientAuth to the world and PlayEverquestResponse to the client.
  - RemoveExistingClient
- **Password modes** (`crypto.rs`, from `encryption.cpp`): all 14 modes, both hashing and
  verifying.
  - MD5, SHA1 and SHA512 in their four variants
  - 13: argon2id in libsodium's `crypto_pwhash_str` format
  - 14: scrypt in libsodium's `$7$` format

  Tests check Rust against hashes made by the server's own `libsodium.dll`. I also checked the
  other direction once: Rust-made `$7$` and argon2id hashes pass libsodium's verify.
- **Token login**: same as the C++, which is a TODO there. With `allow_token_login` the attempt
  gets a failed-login reply; without it, the attempt is ignored.
- **Account auto-creation**, legacy-hash upgrade and the `last_ip` update, with the same values and
  columns as the repositories. Values are bound as SQL parameters instead of being
  `Strings::Escape`'d into the query.
- **Servertalk TCP** (`world.rs`, from `servertalk_server_connection.cpp`), non-legacy framing:
  - hello, handshake (identifier "World", empty credentials as in the C++)
  - NewLSInfo: validation, name sanitize (including the bad-word list), duplicate handling,
    world-admin auth with hash upgrade, registered/unregistered lookup and insert,
    FormatWorldServerName
  - LSStatus and LSAccountUpdate

  The non-legacy C++ path has no encryption, so there is none here.
- **Web API** (`web.rs`, from `loginserver_webserver.cpp`): the same 8 routes, bearer tokens loaded
  from `login_api_tokens` at start, the same read/write checks, messages and status codes.
  `/probes/healthcheck` logs in over UDP as `healthcheckuser` and exits the process if that fails.

## Skipped (and why)

- **LSPX / external loginserver**: `CheckExternalLoginserverUserCredentials`.
  `/v1/account/credentials/validate/external` always answers "Credentials invalid!".
- **Command-handler CLI** (`loginserver_command_handler.cpp`).
- **Legacy servertalk protocol** (`legacy: 1` worlds). Your world uses `legacy: 0`.
- **XOR and compression encode passes**: the loginserver does not use them.
- **Writing default opcode files** when one is missing: this port refuses to start instead of
  writing into the server folder.
- **EQEmu log system and file logs**, and the `database.ping()` keepalive (the mysql_async pool
  reconnects on its own).

## Deliberate deviations from the C++

- **Healthcheck connect bug fixed.** The C++ reliable-stream client mode compares the
  SessionResponse connect code without byte-swapping it, so it never connects. As a result the
  C++ `/probes/healthcheck` always times out and calls `exit(0)`. This port compares in host order,
  so the healthcheck works and returns 105. It also uses `sod_port` instead of a hard-coded 5999,
  which makes no difference with your config.
- **Hash upgrade is undone, as in the C++.** `DoSuccessfulLogin` writes back the account as it was
  loaded, which restores the old hash right after `UpdateAccountPassword` upgraded it. I kept that
  behaviour, and a test pins it.
- **Bounds checks the C++ lacks**, because every network input is untrusted:
  - AppCombined sub-lengths
  - fixed char arrays without a terminating NUL (NewLSInfo and similar)
  - a fragment `total_size` cap of 1 MiB
  - a client `max_packet_size` floor of 64
  - a servertalk frame cap of 16 MiB
  - `$7$` hashes with N above 2^20 are refused

  Short `ServerListRequest` and `PlayEverquestRequest` packets read zeros where the C++ reads past
  the end.
- **Async DB checks.** The account check (DB plus scrypt) runs on a task instead of blocking the
  loop as the C++ does. That client's later packets wait in its queue, so they are still handled
  in order.
- **Web API JSON** is printed by serde_json (pretty-printed), not jsoncpp. The content is the same.

## Not verified offline (check during the live test)

- **No real RoF2 client or real `world.exe` has talked to this yet.** The protocol is ported line
  by line, and the e2e test uses hand-written fakes.
- **Packet layouts from my reading of the C++.** The ServerListResponse, LoginAccepted and
  expansion packets follow the C++ field by field. They have been tested against my reading of
  the C++, not against client captures.
- **The world's servertalk handshake.** The handshake bytes come from reading
  `ServertalkClient::SendHandshake`.
- **World ID 0 on first registration.** If `nmsdev` were not already in `login_world_servers`, the
  first registration inserts it but keeps ID 0 for that session, as the C++ does. Your DB already
  has it, as ID 2.

## Tests

`cargo test -p rust-login` runs 22 unit tests and 1 e2e test. The 15 reliable-UDP tests and the 2 servertalk
framing tests that used to be here moved with their code to `eq-stream` and `eq-servertalk`.
`cargo clippy --workspace --all-targets` is clean.

- **CRC**: the vectors come from a g++ build of EQEmu's real `common/net/crc32.cpp` (Strawberry
  g++, `-include cstdint`).
- **Struct sizes**:
  - `login_types.h` sizes come from the same harness, which includes the real header: 10, 6, 17,
    58, 14 and 20 bytes.
  - The servertalk struct sizes (653, 12, 144, 81, 136) come from the harness with the structs
    copied from `servertalk.h`.
- **DES**: the classic all-zero vector, plus an `openssl enc -des-cbc` vector.
- **scrypt and argon2**: hashes from the server's `libsodium.dll`.
- **Reliable UDP**: every protocol opcode, out-of-order handling, fragment reassembly both ways,
  combining, resend and timeout, and 20k random malformed datagrams (none may panic).
- **DB write paths** run against scratch tables `zz_rustlogin_*`. These are made with
  `CREATE TABLE ... LIKE` and dropped afterwards, even on panic. The scratch names exist only
  under `cfg(test)`. If MariaDB is not reachable, these tests are skipped.
- **`tests/e2e.rs`** runs the real binary on ports 25996-26000 with an unreachable DB:
  - fake world: handshake, NewLSInfo and LSStatus, then registration
  - fake SoD client: session, SessionReady and handshake, the server list showing that world, a
    DES login that fails with error 105
  - Titanium handshake, web healthcheck (status 105), and the OutOfSession reply
- **`main.rs`** has a unit test for the play handoff: PlayEverquestRequest, UsertoWorldReq,
  UsertoWorldResp, then ClientAuth and PlayEverquestResponse.

## Crates

tokio, mysql_async (pure-Rust TLS-less build), des, scrypt (`mcf` feature, which reads and writes
libsodium's `$7$` format), argon2, md-5, sha1, sha2, crc32fast (EQ's CRC is standard CRC-32 with
the key bytes fed first), rand, serde_json, axum; tower in dev.
