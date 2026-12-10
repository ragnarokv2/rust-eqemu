# B3: the bot `^` commands

Phase B3 of `docs/bots-mercs-plan.md`. C++ at 1d9cb5c: `zone/bot_command.cpp`, `zone/bot_commands/*.cpp`.

## Where it lives

`crates/zone/src/bot/commands/`: `mod.rs` (table, init, dispatch, the chat hook, `^help`, `^bot`), `table.rs`
(the 124 `bot_command_add` rows, generated from the C++), `actionable.rs` (`MyBots`, `ActionableBots`),
`manage.rs` (create, delete, camp, list, spawn, stance and the limits), `orders.rs` (follow, guard, hold,
attack), `inventory.rs`, `db.rs` (the `BotDatabase` queries), `tests.rs`.

The hook is `Server::bot_chat_command`, called from `chat.rs` at the two places `client.cpp` calls
`bot_command_dispatch` (`Chat:AlwaysCaptureCommandText` and the say channel). With `Bots:Enabled` off the
answer is upstream's "Bots are disabled on this server." (red); the line is not said.

## Order

1. Parser, access levels (`bot_command_settings`: access, aliases, injected and orphaned rows), `^help`, `^bot`.
2. `^create` (name, class/race combination, gender, level and limits, `bot_data` insert, `bot_stances`),
   `^spawn`, `^camp`, `^list`, `^delete`, `^stance`.
3. `^follow`, `^guard`, `^hold`, `^attack`, `^inventory`, `^inventorylist`, `^inventoryremove`.
4. The rest of the table (`UNPORTED` until each is done), in the order of the C++ files.

## What waits for another phase (marked `TODO(Bx)` in the code)

- B4: the stats of a new bot (`GenerateBaseStats`, `GenerateBaseHitPoints`, `GenerateBaseManaPoints`), the
  starting items, the bot's inventory (`^inventorylist` shows empty slots).
- B5: what a bot does with its order flags (`Orders`), `bot_attack_flags` expiry, `ValidStateCheck`'s feared,
  silenced and amnesiad.
- B6: stance settings (`LoadDefaultBotSettings`), `mmr`.
- B7: a bot in a group or raid: `ownergroup`, `targetgroup`, `namesgroup`, `healrotation*`, follow, pets.
- B8: `EVENT_BOT_COMMAND`, `EVENT_BOT_CREATE`.

## Tests

Unit tests in `bot/commands/tests.rs` (database ones make the `bot_*` tables under a scratch prefix from
`eq_db_repos::bot_scratch`), and the scenario `crates/eq-bot/tests/scenarios/bot_commands.rs` (in `bundle_misc`):
the test client creates, spawns, lists, camps and deletes a bot.
