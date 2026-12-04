# rust-ucs

A port of EQEmu's UCS (Universal Chat Service: chat channels and mail for EverQuest clients)
to Rust, a drop-in for `ucs.exe`. Live-tested with a real RoF2 client (chat login, channel join and message; mail is not live-tested). The C++ under `ucs/` (EQEmu main, 2026-11-17) is the spec.

## Run it in place of ucs.exe

It can also run as a thread of `rust-server` (the whole server in one process; `run_hosted` in `src/lib.rs`):
see [crates/server/README.md](../server/README.md). `src/main.rs` only starts the library.

Stop `ucs.exe` first (both bind UDP `server.ucs.port`, 7778 here), then:

```
target\release\rust-ucs.exe --config <server folder>\eqemu_config.json
```

Optional: `--opcodes <file>`. By default the C++ path `<server dir>/<files.mail_opcodes>` is used; this
server leaves `files.mail_opcodes` empty, so it falls back to `<server dir>/<directories.opcodes>/mail_opcodes.conf`
(`assets/opcodes/mail_opcodes.conf`, identical to `utils/patches/mail_opcodes.conf`).

It reads the database, world TCP address, shared key and short name from `eqemu_config.json`, connects to
world as servertalk client `UCS` (and keeps retrying every 100 ms, as the C++ does), loads rules (`RuleSet`
variable or `default`), expires mail, loads chat channels, reserved names and the name filter.

## Layout

| file | ports |
|---|---|
| `src/ucs.rs` | `clientlist.cpp`, `chatchannel.cpp`, the packet writers of `database.cpp` (sans-IO core) |
| `src/db.rs` | `database.cpp` queries, rule loading |
| `src/lib.rs` | `ucs.cpp` main loop, `Clientlist::Process`, `worldserver.cpp` dispatch, config, opcode file |
| `src/servertalk.rs` | `servertalk_client_connection.cpp` (the world link and reconnect; framing and handshake are the shared `eq-servertalk` crate) |
| `../eq-stream` | `reliable_stream_connection.cpp` (shared with the loginserver, see below) |
| `src/text.rs` | std::string / `Strings::` semantics over bytes, saylink conversions |
| `src/rules.rs` | the rules ucs reads, with `ruletypes.h` defaults |
| `src/discord.rs` | Discord webhooks in UCS (`common/discord/*`): player event payloads, queued webhook messages, the sender |
| `src/itest.rs` | end-to-end test |

## The stream (eq-stream)

ucs used to carry a copy of the loginserver's `proto.rs` (sha256 `9a08a0db...a938`). That copy is now the
shared `eq-stream` crate; what ucs changed is passed as `eq_stream::Opts`:

- resend delay / factor / min / max and the stale timeout
  (ucs sets them from `Network:*` rules and `stale_connection_ms = 600000`, as `Clientlist::Clientlist` does);
- `max_fragment_total: 64 * 1024` (the loginserver keeps the 1 MiB default).

## Implemented

All of `ucs/`: mail login (key check incl. `Chat:EnableMailKeyIPVerification`, account and character
lookup, friends/ignores for combined connections, mailbox list, stale-connection replacement), every chat
command in the `Commands[]` table (join/leave/leaveall/list/listall/set/announce/setowner/oplist/invite/
grant/moderate/voice/kick/password/toggleinvites/afk/uptime/buddy/ignoreplayer and the mail commands
getheaders/getbody/mailto/setmessagestatus/selectmailbox/setmailforwarding), `#channel` and `N text` chat
with the revoked/karma/level gates and anti-spam limiter (rate limit message, kick after
`Chat:MaxMessagesBeforeKick`), saylink conversion per client generation in both directions, permanent
player channels (`Chat:MaxPermanentPlayerChannels`), password channel delete timer, account status refresh
every minute, keepalive every minute, `ChatChannelList::Process` every minute, mail expiry at startup.
World messages: `ServerOP_UCSMessage` (`;` channel chat, `[` directed command), `ServerOP_UCSMailMessage`,
`ServerOP_KeepAlive`. ucs sends nothing to world (neither does the C++).

## Not ported

- `ServerOP_PlayerEvent` and `ServerOP_DiscordWebhookMessage` (Discord webhooks: needs cereal decoding of
  player events, the 1,374-line `player_event_discord_formatter.cpp` and an HTTPS client). Logged and dropped.
- The EQEmu log system is ported (`crates/eq-log`); `ServerOP_ServerReloadRequest` (type Logs) reloads it.
- "Tells": the C++ ucs has no tell path (tells go through world and zone), so there is nothing to port.

## Where it differs from the C++, on purpose

- SQL values are bound parameters; the C++ formats them into the text, some unescaped (character names in
  `FindAccount`/`VerifyMailKey`, mail `from`/`to`). Same rows for normal input, no injection.
- Paths where the C++ throws `std::out_of_range` (and so crashes ucs) ignore the command instead:
  `selectmailbox` without a digit, a mailto recipient list ending in `,`, quote arithmetic past the end.
- Paths where the C++ overruns a buffer: packets are cut to the C++ allocation size (e.g. `OP_MailNew` for a
  mailbox number of 3+ digits); a mailbox name over 63 chars in `OP_MailLogin` is accepted, not overflowed;
  a `ServerOP_UCSMailMessage` shorter than its 256-byte header is ignored.
- `CheckForStaleConnections` drops every older connection with the same name and type; the C++ skips the
  element after each erase and can step past `end()`.
- Frame caps: 64 KiB reliable-UDP reassembly, 16 MiB servertalk frame.
- The "error connecting to world" line is logged once per outage, not every 100 ms.

## C++ behaviour kept as-is (worth knowing)

- `setmessagestatus` does not check that the message belongs to the caller: any logged-in client can mark
  or delete any `msgid`.
- `/chat password` on a temporary channel still inserts it into `chatchannels` (`SaveChatChannel` has no
  permanence check).
- Any `OP_Mail` command containing "leave" counts as command-directed.
- Mail notifications compare names exactly, so they only reach a client that logged in with the name's case.

## Tests

`cargo test`: unit tests pin packet bytes and sizes to the C++ `EQApplicationPacket` allocations and
`VARSTRUCT_*` writes, channel rules (passwords, invites, moderation, voice, kick, block list, name filter,
min status, the 10-channel cap, delete timer), anti-spam, `ParseRecipients` (the example in the C++ comment),
mailto splitting with the npos arithmetic, `Strings::ToInt`, saylinks, timer semantics, the servertalk
handshake/framing, and the copied stream tests (CRC vectors from a g++ build of `crc32.cpp`, fragments,
acks, resends, a 20k-case malformed-input fuzz).

`itest.rs` runs the real `serve` loop on ephemeral localhost ports with fake RoF2 clients (our stream in
client mode) and a fake world on TCP, against `zz_rustucs_*` tables created `LIKE` the real ones, seeded,
and dropped at the end even on failure. It covers login, bad key, chat, mail send/notify/headers/body/
status/delete, world mail and chat, a permanent channel saved and deleted, buddy/ignore rows, garbage
datagrams, world reconnect, and stale connection replacement. It needs the local MariaDB from
`eqemu_config.json` in the server folder.
