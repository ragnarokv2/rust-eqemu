# eq-bot

A headless RoF2 client for testing EQEmu servers: the Rust ports in this repo, and (later) the C++
servers for differential parity tests. It is a test tool, not a port of any upstream program.

It speaks the client side of the EQ stream (`eq-stream`'s `Connection` in client mode: session
request/response, CRC, sequencing, acks, resends, combined and fragmented packets, keepalive),
logs in through the loginserver, picks a world, creates or picks a character, follows world to the
zone, zones in to `OP_ClientReady`, keeps a model of what the server tells it, and acts (chat, move,
target, auto-attack, camp, zone change).

## Safety

- A bot only connects to the addresses in its `Config`: the loginserver, world, and the zone server
  world names, which must be on the world's host (or in `allowed_hosts`). A zone address on any other
  host is refused.
- `eq-bot-run` refuses the live server ports (5998 5999 6000 7778 9000 9001 9500 15900, 7000-7100)
  unless `--allow-live-ports` is given.
- The integration test starts its own servers on 127.0.0.1 with ephemeral ports and `zz_rustzone_eqbot<pid>_*`
  scratch tables (dropped afterwards, even on failure). It never points at a live server.

## API

```rust
use eq_bot::{Bot, Config, Event};
use std::time::Duration;

let mut cfg = Config::new("127.0.0.1:40000".parse()?);          // world's client UDP address
cfg.login_addr = Some("127.0.0.1:40001".parse()?);               // loginserver's RoF2 (SoD) port
let mut bot = Bot::connect(cfg).await?;

let chars = bot.login("user", "password").await?;                // loginserver + world, char select
// bot.create_character(&CharSpec { .. }).await?;                // optional
let mut events = bot.events();                                   // a stream of `Event`s
bot.enter_world(&chars[0].name).await?;                          // zone-in through OP_ClientReady

bot.say("hello");
events.wait_for(|e| matches!(e, Event::Chat(c) if c.text == "hello"), Duration::from_secs(5)).await?;
bot.move_to_and_wait(10.0, 20.0, 3.0, Duration::from_secs(10)).await?;   // 10 Hz position updates
bot.target_name("a decaying skeleton");
bot.auto_attack(true);
bot.camp(Duration::from_secs(30)).await?;                        // OP_Camp, then OP_Logout after 30 s
```

- `Bot::connect(cfg)` opens the loginserver session (or nothing when `login_addr` is `None`; then use
  `login_world(ls_id, key)` with a session key world already holds).
- `bot.model()` / `bot.with_model(|m| ..)`: the world model (`Model`): `me` (name, spawn id, zone,
  position, class/race/level), `spawns` (id to `Spawn`), `target`, `chat`, `zone_points`, `inventory`.
- `bot.wait_until(|m| ..)` polls the model (no race with the action that caused the change);
  `Events::wait_for(pred, timeout)` waits on events (subscribe with `bot.events()` before acting).
- Raw packets: `bot.send_raw(EmuOp, body)`; `Event::Other(op)` reports packets the model does not decode.
- Layer by layer: `net::Link` (the stream), `login::{login, play}`, `wire::*` (packet readers),
  `model::Model::apply` (pure: packet in, events out).

## eq-bot-run

```
eq-bot-run --login 127.0.0.1:25999 --world 127.0.0.1:29000 --user NAME --pass PW [--character NAME]
eq-bot-run --world HOST:PORT --ls-id 4242 --key SESSIONKEY            # no loginserver
          [--server-id N] [--zone-host IP] [--allow-host IP]... [--scenarios login,zone_in,...]
          [--timeout SECS] [--allow-live-ports]
```

Runs `login, zone_in, sees_spawns, say, move, target, camp` in order (a failure skips the rest) and prints
a JSON report: `{"server": "...", "ok": true, "scenarios": [{"name", "ok", "ms", "detail"}]}`. Exit code
0 all passed, 1 a scenario failed, 2 usage. Add a scenario in `src/scenario.rs`.

`Bot::cast_spell(gem, spell, target)` sends OP_CastSpell (RoF2, 44 bytes); `tests/full_flow.rs` has a level 20 wizard cast a direct damage spell
at an NPC (the spell row, the memorized gem and mana are seeded in the scratch tables) and checks `OP_BeginCast` and the NPC's health. The C++
diff harness has no cast step: the characters it compares are created at run time on both stacks, with no spell seeded.

GM command scenarios (not in the default list): `gm_commands` on a GM account (`scenario::GM`: login, zone_in,
sees_spawns, gm_commands, camp) says `#gm`, `#level`, `#heal`, `#spawn`, `#npctypespawn`, `#summonitem`, `#kill` and others and checks
the server's text answers; `gm_refused` on a player account (`scenario::GM_REFUSED`) checks the refusals. The bot decodes `OP_SpecialMesg`
(`Event::Text`, `Model::texts`).

## Packets decoded

Server to client (RoF2 wire layouts, read from the encoders in `eq-rof2`): `OP_SendCharInfo`,
`OP_ZoneServerInfo`, `OP_PlayerProfile` (race/class/level/gender, zone, instance, position, name anchor),
`OP_ZoneEntry` / `OP_NewSpawn` (id, name, level, NPC flag, race, class, gender, HP percent, body type,
position, heading), `OP_DeleteSpawn`, `OP_ClientUpdate` (the EQ19/EQ12 bit-packed position),
`OP_HPUpdate`, `OP_MobHealth`, `OP_ChannelMessage`, `OP_SimpleMessage` / `OP_FormattedMessage` (string id),
`OP_NewZone` (short and long name), `OP_SendZonepoints`, `OP_RequestClientZoneChange`, `OP_ZoneChange`,
`OP_TargetCommand` / `OP_TargetMouse` / `OP_TargetReject`, `OP_CharInventory` (item count and the first
slot only). Login server: handshake, `OP_LoginAccepted` (DES), `OP_ServerListResponse`,
`OP_PlayEverquestResponse`. Every reader is bounds checked: a short packet is ignored, never a panic.

## Limits (v1)

- Movement is a straight line at a fixed speed (default 28 units/s); no pathing, no collision, no zone
  maps. The heading is `atan2(dx, dy)` scaled to 0..512, not the client's table.
- The position update animation and deltas are minimal (idle animation 0, velocity as deltas).
- Inventory: only the item count and first slot; item bodies are not decoded. No inventory actions.
- Zone changes: the packet flow (`OP_RequestClientZoneChange` -> `OP_ZoneChange` -> world with the
  zoning flag -> `OP_ZoneServerInfo` -> new zone-in) is written but not covered by a test.
- `OP_TargetMouse` is sent for targeting; rust-zone does not handle it yet (the bot sets its own target).
- No spells, trades, merchants, loot, groups.
- Only RoF2, only against a server that talks the login opcodes of `sod_opcodes.conf`.

## Tests

`cargo test -p eq-bot`: unit tests (stream: acks, out of order, loss and resend, fragments; wire readers;
model; login crypto and layouts; scenario skipping) and `tests/full_flow.rs`, which with
`EQEMU_SERVER_DIR` set starts rust-login (the real binary, scratch `login_*` tables through
`RUST_LOGIN_TABLE_PREFIX`), rust-world and rust-zone in-process, and runs a bot through login, character
creation, zone-in with NPC spawns, say, move, target and camp, then runs the scenario list.
