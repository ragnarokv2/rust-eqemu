# eq-quest-lua

The Lua quest engine of EQEmu's zone (upstream 1d9cb5c: `lua_parser*.cpp`, the `lua_*` bindings and the Lua
rules of `quest_parser_collection.cpp`) on mlua with a vendored LuaJIT. Lua is the only quest interface;
Perl quests are not supported and not planned. The zone sits behind the `QuestHost` trait (`src/host.rs`):
entities are ids, so the crate builds and tests without a zone. `crates/zone` implements the trait and
drives the engine on its own thread.

## Building

On Windows, `mlua` builds LuaJIT with MSVC's `msvcbuild.bat`: install the Visual Studio C++ build tools and
build from a shell where they are found (an "x64 Native Tools" prompt, or after `vcvars64.bat`). If the
LuaJIT step fails with `'minilua' is not recognized`, unset `NoDefaultCurrentDirectoryInExePath` for the
cargo command. On Linux, it builds with a C compiler and `make`.

```
cargo test -p eq-quest-lua
```

The tests run the engine against a fake host; no database or server is needed.

## Details

What is in it (details and limits in [PORTING_STATUS.md](../../PORTING_STATUS.md), the Lua sections):

- script discovery and its precedence (NPC, player, global NPC, global player and encounter scripts, per
  zone and instance version), one environment per script, `script_init.lua`, event dispatch local, then
  global, then encounter;
- the player, NPC and encounter events the zone raises, with their argument tables (item scripts, spell
  scripts and zone scripts are bound too, see PORTING_STATUS.md);
- the `Mob`, `Client`, `NPC`, `EntityList`, `Group`, `Door`, `Spawn` and related
  bindings (`src/bindings.rs`, `src/api.rs`, `src/api/`, `src/eq_misc.rs`), the `eq.*` functions, the constant tables
  (`src/constants.rs`), data buckets (`src/data_api.rs`), instances and dynamic zones
  (`src/instance_api.rs`, `src/expedition_api.rs`), and the cross-zone and world-wide calls (`src/cz_api.rs`);
- timers, proximities, and errors logged and kept (`#questerrors`), never propagated into the zone;
- `LuaExtension` (wired through `ZoneHooks::lua_extension` and `quest_custom_action`) for server forks that
  register additional Lua bindings on every fresh state.

Every in-scope upstream Lua API name in `docs/ledger/lua-api.tsv` is bound (0 missing), including the
bot and mercenary query helpers (`src/bot_api.rs`), which return the same empty/null results upstream
gives with bots and mercenaries disabled.
