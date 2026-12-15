# Building a custom server on rust-eqemu without forking

The crates in this repository port vanilla upstream EQEmu (`1d9cb5c`) and do not contain custom server
behaviour. Instead of forking the repository and carrying merge conflicts across every upstream update, a
custom server keeps its own rules, formulas, packet extensions, hooks, and binaries in a separate Cargo
workspace that depends on the public crates as libraries.

**Contents**

- [Project layout and dependencies](#project-layout-and-dependencies)
  - [Startup order and thread stacks](#startup-order-and-thread-stacks)
- [Extension points](#extension-points)
  - [World (`WorldHooks`)](#world-worldhooks)
  - [Zone (`Hooks`, `ZoneHooks`, `NpcHooks`, `ItemHooks`)](#zone-hooks-zonehooks-npchooks-itemhooks)
  - [Game formulas (`eq_formulas::Formulas`)](#game-formulas-eq_formulasformulas)
  - [Shared memory (`SharedLayout`)](#shared-memory-sharedlayout)
  - [RoF2 packet translation (`eq_rof2::Extension`)](#rof2-packet-translation-eq_rof2extension)
  - [Database charset, custom tables, and log sinks](#database-charset-custom-tables-and-log-sinks)
- [Keeping your own rule table](#keeping-your-own-rule-table)
- [Worked example: a custom experience multiplier rule](#worked-example-a-custom-experience-multiplier-rule)
- [Testing a custom server](#testing-a-custom-server)
  - [Pure unit tests and oracle vectors](#pure-unit-tests-and-oracle-vectors)
  - [Golden replays](#golden-replays)
  - [End-to-end, soak, and differential testing with `eq-bot`](#end-to-end-soak-and-differential-testing-with-eq-bot)

To bundle several hook sets as plugins with a version check and a rule for two plugins answering the same hook, see
[plugins.md](plugins.md); the raw `Hooks` structs described below keep working.

Every extension point defaults to upstream EQEmu behaviour (`Vanilla`, `Hooks::vanilla()`,
`Extension::NONE`). Nothing changes until your binary registers an extension or overrides a hook method.
Programs you do not customize (`rust-login`, `rust-ucs`, `rust-queryserv`, `eqlaunch`) can be run directly
from the upstream build.

## Project layout and dependencies

A custom server repository typically holds one or more library crates for its custom logic and thin binary
crates whose `main.rs` wires those hooks into `rust_world::run`, `rust_zone::run`, or
`eqemu_tools::shared_memory::main`:

```text
my-eq-server/
  Cargo.toml                 # workspace root
  crates/
    my-rules/                # custom rule table (RuleTable)
    my-formulas/             # eq_formulas::Formulas impl
    my-rof2/                 # eq_rof2::Extension (if adding RoF2 opcodes/fixups)
    my-db/                   # extra tables from eqdb-gen --extern (if any)
    my-world/                # rust_world::hooks::WorldHooks impl + binary
    my-zone/                 # rust_zone::{hooks::ZoneHooks, npc_hooks::NpcHooks} impl + binary
    my-shared-memory/        # eqemu_tools::shared_memory::SharedLayout impl + binary
```

Pin the public crates to a specific commit in `Cargo.toml` so upstream upgrades happen deliberately:

```toml
[dependencies]
rust-world = { git = "https://github.com/ragnarokv2/rust-eqemu", rev = "<commit-sha>" }
rust-zone = { git = "https://github.com/ragnarokv2/rust-eqemu", rev = "<commit-sha>" }
eq-formulas = { git = "https://github.com/ragnarokv2/rust-eqemu", rev = "<commit-sha>" }
eq-rof2 = { git = "https://github.com/ragnarokv2/rust-eqemu", rev = "<commit-sha>" }
eqemu-tools = { git = "https://github.com/ragnarokv2/rust-eqemu", rev = "<commit-sha>" }
eq-db-repos = { git = "https://github.com/ragnarokv2/rust-eqemu", rev = "<commit-sha>" }
```

During local development against a sibling checkout of `rust-eqemu`, you can override the git source in
`.cargo/config.toml` without modifying `Cargo.toml`:

```toml
[patch."https://github.com/ragnarokv2/rust-eqemu"]
rust-world = { path = "../rust-eqemu/crates/world" }
rust-zone = { path = "../rust-eqemu/crates/zone" }
eq-formulas = { path = "../rust-eqemu/crates/eq-formulas" }
eq-rof2 = { path = "../rust-eqemu/crates/eq-rof2" }
eqemu-tools = { path = "../rust-eqemu/crates/tools" }
eq-db-repos = { path = "../rust-eqemu/crates/eq-db-repos" }
```

### Startup order and thread stacks

Some extension points are process-global and must be configured before the server starts:

1. `eq_db_repos::conn::set_connection_charset(...)` (if changing the database charset) — before opening any
   database pool.
2. `eq_rof2::register(&EXT)` (if registering RoF2 packet extensions) — before any encode, decode, or opcode
   lookup.
3. `rust_zone::item_data::register_hooks(Box::new(...))` (if customizing item loading or swapping in zone) —
   before any item is loaded.
4. Construct `Hooks` and call `rust_world::run`, `rust_zone::run`, `rust_server::run` (for single-process
   world + zones with `rust_server::Hooks { world, zone }`), or `eqemu_tools::shared_memory::main`.

Both `world` and `zone` have large async handler futures (especially in debug builds) that can overflow the
default OS thread stack:

- In a custom world binary, wrap `rust_world::run(dir, hooks)` in `rust_world::run_big_stack(...)` (see
  `crates/world/src/main.rs`), which spawns a thread with a 64 MiB stack and a multi-threaded Tokio runtime.
- In a custom zone binary, spawn a thread with a 32 MiB stack and a `current_thread` Tokio runtime calling
  `rust_zone::run(args, cfg_path, hooks)` (see `crates/zone/src/main.rs`). Using a `current_thread` runtime
  matches the public binary and keeps zone timers on a single thread clock.

## Extension points

### World (`WorldHooks`)

Defined in `crates/world/src/hooks.rs` and wired through `rust_world::Hooks` in `crates/world/src/lib.rs`:

```rust
pub struct Hooks {
    pub world: Arc<dyn rust_world::hooks::WorldHooks>,
    pub rules: rust_world::rules::RuleTable,
}
```

`Hooks::vanilla()` supplies `hooks::Vanilla` and `rule_defaults::DEFAULTS`. One `Arc<dyn WorldHooks>` is
shared across every connected client; per-client state lives inside your hook struct (for example in a
`Mutex<HashMap<u64, ClientState>>` keyed by `client: u64`) and should be cleaned up in `client_dropped`.
Async methods return `rust_world::hooks::Fut<'a, T>` (`Pin<Box<dyn Future<Output = T> + Send + 'a>>`).

| Method | When it runs / what it controls | Upstream default |
|---|---|---|
| `client_packet` | Client packet before stock dispatch. Return `Some(true)` if handled, `Some(false)` to close the client, `None` for stock handling. | `None` |
| `client_connected` / `client_dropped` | Client enters character select (non-zoning login) / client disconnects (`~Client`). | no-op |
| `char_select_characters` | Filters or rewrites the `Vec<CharacterData>` returned by the stock account query before the character limit is applied. | `stock` |
| `char_select_prefetch` | Runs before character select entries are built, given the listed character IDs (useful for batching custom DB queries). | no-op |
| `char_select_entry_start` | Right after `Class` and `Deity` are set on `CharacterSelectEntry_Struct`, before start-zone fallback reads them. | no-op |
| `char_select_entry_end` | After equipment has been populated on a character select entry whose inventory loaded. | no-op |
| `before_char_info` | Returns extra `(EmuOp, Vec<u8>)` packets sent right before `OP_SendCharInfo` (after membership packets). | empty |
| `name_char_ok` | Character filter used by `CheckNameFilter`. | `c.is_ascii_alphabetic()` |
| `allow_create` | Character creation gate; returning `false` replies `OP_ApproveName` 0. | `true` |
| `adjust_new_character` | Mutates the new character's `Profile` after stock skills, languages, start zone, and starting items, before DB insert. | no-op |
| `after_create` / `after_delete` | Runs after a character is stored or deleted (including cleanup after a failed create). | no-op |
| `extra_character_tables` | Additional `(table, character_id_column)` pairs cleared on hard character delete. | `&[]` |
| `who_class` | Overrides the class reported in `/who all` and `/who friends`. | `class` |
| `ip_exempt`, `ip_over_limit`, `enter_world_ip_check` | Per-IP connection limit policy (`None` falls back to `World:IPExemptionZones`, default test is `count > limit`, default enter-world check is `true`). | upstream rules |
| `fresh_login_group` | Returns `FreshLoginGroup { delete_rows, send_leader_hint }` for non-zoning logins. | `{ delete_rows: true, send_leader_hint: false }` |
| `client_checksum` | Runs when a client sends `OP_World_Client_CRC1/2/3`, before stock handling. | no-op |
| `zone_message` | Servertalk message from a zone server before stock relay; return `true` if handled. | `false` |

### Zone (`Hooks`, `ZoneHooks`, `NpcHooks`, `ItemHooks`)

Defined in `crates/zone/src/lib.rs`, `crates/zone/src/hooks.rs`, `crates/zone/src/npc_hooks.rs`, and
`crates/zone/src/item_data.rs`:

```rust
pub struct Hooks {
    pub zone: Arc<dyn rust_zone::hooks::ZoneHooks>,
    pub npc: Arc<dyn rust_zone::npc_hooks::NpcHooks>,
    pub rules: rust_zone::rules::RuleTable,
    pub formulas: Arc<eq_formulas::DynFormulas>,
}
```

`Hooks::vanilla()` populates upstream `hooks::Vanilla`, `npc_hooks::Vanilla`, `rule_defaults::DEFAULTS`, and
`eq_formulas::vanilla_formulas()`. As in world, `ZoneHooks` is shared by all clients in the zone; store
per-client state inside the hook keyed by the entity ID (`client: u16`) and remove it in `client_dropped`.

#### `ZoneHooks` (`crates/zone/src/hooks.rs`)

| Method | When it runs / what it controls | Upstream default |
|---|---|---|
| `player_trade` | After a player-to-player trade completes (`Client::PlayerTradeEventLog`), receiving `PlayerTradeLog`. | no-op |
| `client_packet` | Connected client packet before stock dispatch; return `true` if handled. | `false` |
| `character_loaded` | Right after `LoadCharacterData` (`OP_ZoneEntry`), before the profile is finalized. | no-op |
| `class_mask` | Bitmask (`1 << class`) of classes whose AA ranks the client may use (called after `character_loaded` and in AA checks). | `1u32 << class` |
| `extra_skills` | Additional `(skill_id, name)` pairs past `HIGHEST_SKILL` accepted by training, caps, skill-ups, and GM skill commands. | `&[]` |
| `ranged_skill` | Overrides the skill used for to-hit, skill-up, and cap on a ranged shot with `range_item` (`None` uses Archery). | `None` |
| `send_extra_aa` | Whether usable AA ranks past the emu profile's `MAX_PP_AA_ARRAY` are placed in RoF2 `extra_aa`. | `false` |
| `before_profile_send` | Right before `OP_PlayerProfile` is queued; receives `&mut PlayerProfile_Struct` and `&mut Vec<AA_Array>` (`extra_aa`). | no-op |
| `complete_connect` | Start of `Client::CompleteConnect`. | no-op |
| `client_tick` | Client 6-second tic (`tic_timer`), after stock autosave. | no-op |
| `self_stats_sent` | After the client was sent its own HP (`STATS_HP`) and/or mana/endurance (`STATS_MANA_END`) updates. | no-op |
| `kill_exp` | After a solo or group kill pays the client experience (`consider`, `xp_rate`). | no-op |
| `kill_exp_mods` | Returns `KillExpMods { multiplier, aa_cap }` adjusting solo, group, or raid kill experience and AA cap. | `{ multiplier: 1.0, aa_cap: None }` |
| `client_dropped` | Client removed (`~Client`). | no-op |
| `tracking_base_skill` | Extra base tracking skill added on top of the character's Tracking skill. | `0` |
| `camp_delay_ms` | `Some(ms)` sets the camp timer delay before the GM fast-camp rule is checked; `None` uses stock (GM rule, else 29000 ms). | `None` |
| `zone_version` | Remaps the instance version passed to `ZoneStore::zone` and `ZoneStore::zone_with_fallback`. | `version` |
| `leave_group_on_disconnect` | Whether a hard disconnect calls `LeaveGroup()`. | `true` |
| `shutdown` | Runs at `Zone::Shutdown` before the stock save and kick of all clients. | no-op |
| `aa_instant_cast` | Returns `true` to cast an AA rank spell immediately without a cast bar (stock only does this for bard 0-cast-time AAs while casting). | `false` |
| `summon_immunity_seconds` | Seconds a client is immune to another NPC summon after one pulled it (`Combat:SummonImmunitySeconds`). | `0` |
| `exp_bonus_percent` | Extra percentage of experience (and AA experience) paid on top of a kill's stock gain. | `0` |
| `aa_timer_slots` | Overrides the AA timer slot map (`ability_id -> timer_slot`) sent in the AA table and used for cooldowns/resets. | empty map |
| `aa_activate` | Runs during `ActivateAlternateAdvancementAbility` before cooldown; return `true` if the fork handled activation. | `false` |
| `weapon_proc` | Runs after a client swing when neither weapon nor augments procced, allowing an extra proc roll. | no-op |
| `can_group_with` | Group or raid invite gate; `Some(message)` refuses the invite and sends `message` in red. | `None` |
| `can_loot_corpse` | Synchronous `OP_LootRequest` gate; `Some(message)` refuses the loot request. | `None` |
| `corpse_loot_check` | Async `OP_LootRequest` gate with zone state and database access; `Some(message)` refuses the request. | `None` |
| `npc_corpse_created` | Runs after an NPC corpse and its loot list are created (`corpse`, `killer`), allowing loot list edits. | no-op |
| `lua_extension` | Returns an `Option<eq_quest_lua::LuaExtension>` registered on every fresh Lua quest state. | `None` |
| `quest_custom_action` | Handles a `HostAction::Custom` queued by a `lua_extension` function when event actions flush. | no-op |
| `client_died` | Runs in `Client::Death` before XP loss and corpse creation; returning `true` skips stock XP loss, buff fade, corpse, and respawn. | `false` |
| `transfer_check` | Gates item or currency transfers (`Transfer`: ground drop/pickup, alt-currency merchants, parcels, trader/bazaar, barter, guild bank/tribute); `Some(reason)` refuses. | `None` |
| `tradeskill_supply` / `tradeskill_take_supply` | Lets `HandleAutoCombine` satisfy missing recipe components from an external source and deduct them when the combine runs. | none / `true` |
| `world_message` | Servertalk message from world before stock `HandleMessage`; return `true` if handled. | `false` |

#### `NpcHooks` (`crates/zone/src/npc_hooks.rs`)

| Method | When it runs / what it controls | Upstream default |
|---|---|---|
| `content_version` | Instance version used when loading `spawn2`, spawn groups, and bulk `npc_types`. | `version` |
| `spawn2_row` | Mutates each `spawn2` row and its `enabled` flag before the spawn point is built. | no-op |
| `before_populate` | Runs at the start of `PopulateZoneSpawnList` before any NPC spawns. | no-op |
| `npc_type` | Optionally returns a replacement `NpcType` for a `spawn2` NPC about to spawn (without altering the cached type). | `None` |
| `loot_item` / `loot_item_candidates` | Optionally substitutes an item dropped during `AddLootDrop`, plus candidate item IDs preloaded before the roll. | `None` / empty |
| `extra_spell_lists` | Returns `Vec<ExtraSpellList>` of additional `npc_spells` lists merged into an NPC's spell list for its level. | empty |
| `after_populate` | Runs after `PopulateZoneSpawnList` finishes loading spawn points. | no-op |

#### `ItemHooks` (`crates/zone/src/item_data.rs`)

Item loading and inventory checks use a separate global hook registered once at startup with
`rust_zone::item_data::register_hooks(Box::new(MyItemHooks))` (the first call wins and returns `true`):

| Method | When it runs / what it controls | Upstream default |
|---|---|---|
| `on_item_loaded` | Runs after stock `fill_item` populates an `ItemData` from an `items` row. | no-op |
| `is_equipable` | Race/class check `(item, race, class, class_mask)` used when swapping an item into an equipment slot. | `item.is_equipable_mask(race, class, class_mask)` |
| `equip_slots` | Slot bitmask for an `ItemInstance`. | `inst.item.Slots` |
| `on_swap` | Custom move rules in `Client::SwapItem` after slot/stack/no-drop checks; `Some(result)` short-circuits the stock move. | `None` |

### Game formulas (`eq_formulas::Formulas`)

`crates/eq-formulas/src/formulas.rs` exposes the zone's combat, experience, faction, spell, and stat/vital
formulas as default methods on one trait:

```rust
pub trait Formulas {
    type M: AsRef<Mob>;
    type R: AsRef<Rules>;
    // ... upstream formula methods ...
}
```

Composed formulas call helper methods through `self`, so overriding one method automatically affects every
formula built on top of it (for instance, overriding `con_level_modifier_percent` or `exp_for_level` also
updates `calculate_exp`).

Zone passes formulas as `Arc<eq_formulas::DynFormulas>`, where:

```rust
pub type DynFormulas = dyn Formulas<M = eq_formulas::Mob, R = eq_formulas::Rules> + Send + Sync;
```

Every zone calculation calls `self.rules.f().<method>(...)`. In addition to the upstream methods, `Formulas`
provides identity extension points for common server customizations:

- `adjust_item_bonuses`, `adjust_aa_bonuses`, `adjust_spell_bonuses` — adjust summed `StatBonuses` before
  stats and HP/mana/endurance caps are calculated.
- `adjust_hp_regen`, `adjust_mana_regen`, `adjust_end_regen` — adjust regen after item regen and rule
  multipliers.
- `skill_cap` — adjust the cap returned after the `skill_caps` table lookup.
- `base_data_for` — override the `(level, class)` `BaseData` lookup.

Two patterns cover custom state inside a `DynFormulas` implementation:

- **Custom rules**: any rule in the zone's `RuleTable` that is not in the upstream `eq_formulas::Rules`
  struct is stored in `eq_formulas::Rules::extra` and read with `r.extra_rule("Category:Name")`.
- **Per-character state**: `Mob::char_id` carries the character ID (`0` for NPCs). Share a synchronized map
  (`Arc<RwLock<HashMap<u32, CharExtra>>>`) between your `ZoneHooks` (populate in `character_loaded`, remove in
  `client_dropped`) and your `Formulas` struct.

If you also run standalone formula unit tests or C++ oracle suites with richer mob or rule wrapper structs,
implement `Formulas` with your own `M: AsRef<Mob>` and `R: AsRef<Rules>`.

### Shared memory (`SharedLayout`)

`crates/tools/src/shared_memory.rs` builds the memory-mapped `items` and `spells` files through a generic
`SharedLayout` trait:

```rust
pub trait SharedLayout {
    type Item: Pod;
    type Spell: Pod;

    fn extra_rules(&self) -> &'static [(&'static str, bool)] { &[] }
    fn fill_item(&self, item: &mut Self::Item, e: &Items, r: &ItemRules);
    fn fill_spell(&self, sp: &mut Self::Spell, row: &Row, id: i32);
    fn set_damage_shield_type(&self, sp: &mut Self::Spell, kind: u8);
    fn item_after_fill(&self, _item: &mut Self::Item, _row: &Items, _rules: &Rules) {}
    fn items_finish(&self, _set: &mut HashSet<'_, Self::Item>) {}
    fn spell_after_fill(&self, _sp: &mut Self::Spell, _row: &Row, _rules: &Rules) {}
    fn items_size(&self, count: u32, max_id: u32) -> (u32, u32) { (count, max_id) }
    fn connection_charset(&self) -> &'static str { eq_db_repos::conn::connection_charset() }
    fn mutex_name(&self, _shared_dir: &str, name: &str) -> String { format!("EQEmuMutex_{name}") }
}
```

`Pod` is an `unsafe` marker trait for `#[repr(C)]` plain-old-data structs where all-zero bytes are valid.
The exported `eqemu_tools::fill_item!` and `eqemu_tools::fill_spell!` macros assign fields by name using
`as _`, so a custom `#[repr(C)]` struct that keeps the upstream field names can reuse them inside
`fill_item`/`fill_spell` and apply custom field logic in `item_after_fill`, `items_finish`, and
`spell_after_fill`.

Build your custom `shared_memory` binary by calling `eqemu_tools::shared_memory::main(MyLayout)` in
`main.rs` (compare `crates/tools/src/bin/shared_memory.rs`).

### RoF2 packet translation (`eq_rof2::Extension`)

`crates/eq-rof2/src/lib.rs` supports custom opcodes, encoders, decoders, and item/profile adjustments
without editing `eq-rof2`. Define a `static Extension` using `..Extension::NONE` so future fields do not
break your code:

```rust
static MY_EXT: eq_rof2::Extension = eq_rof2::Extension {
    names: &["OP_CustomStatus"],
    conf: "OP_CustomStatus=0x7abc\n",
    encode: my_encode,
    decode: my_decode,
    ..eq_rof2::Extension::NONE
};
```

Call `eq_rof2::register(&MY_EXT)` once per extension at startup before the first `encode`, `decode`, or
`opcodes()` call. The first use freezes the list; later registrations return `Err`.

- **Multiple extensions**: you can register more than one extension (for example, a base customization crate
  and a server-specific add-on). Extra opcode names are numbered consecutively starting at
  `EmuOp(eq_rof2::ops::MAX_EMU_OPCODE)` in registration order.
- **Encoders and decoders**: tried in registration order before the stock handlers; return `None` to fall
  through. If an extension wraps a stock translator, call `eq_rof2::encode_stock`, `decode_stock`, or
  `decode_emu_stock` to invoke the stock handler without re-entering extensions.
- **Item and say-link hooks**: `item_fixup` runs at the end of `SerializeItem` on
  `structs::rof2::ItemBodyStruct` for every registered extension in order; `placeable` sets the item
  `Placeable` flag (any extension returning `true` wins); `say_link_body_size` overrides the stock 56-byte
  say-link body size (first `Some` wins); `saylink_item_id` overrides the stock `0xFFFFF` quest say-link
  item ID (first `Some` wins).
- **Extra PlayerProfile AA slots**: `eq_rof2::Context::extra_aa` carries AA entries past the emu struct's
  `MAX_PP_AA_ARRAY` into RoF2's 300-entry wire array. Zone populates this when `ZoneHooks::send_extra_aa`
  returns `true` or when `ZoneHooks::before_profile_send` appends to `extra_aa`.

### Database charset, custom tables, and log sinks

- **Connection charset (`eq_db_repos::conn::set_connection_charset`)**: defined in
  `crates/eq-db-repos/src/conn.rs`. Upstream defaults to `UPSTREAM_CHARSET` (`"utf8mb4"`). If your database
  or co-running C++ binaries talk a different connection charset (such as `"latin1"` on older libmariadb
  builds), call `eq_db_repos::conn::set_connection_charset("latin1")` once at startup before opening any
  pool. Every connection pool built through `eq_db_repos::conn::opts` runs `SET NAMES <charset>` in its
  `setup` hook (so pooled connections retain the charset across `COM_RESET_CONNECTION`), and `SharedLayout`
  reads the same default.
- **Custom database tables (`eqdb-gen --extern`)**: `crates/eqdb-gen` can generate table modules for an
  external crate using `--extern` (reading either `common/repositories/base/base_*_repository.h` via
  `--from-headers <tree>` or `information_schema` via `--config eqemu_config.json`). Generated types
  implement `eq_db_repos::Entity` and work directly with `eq_db_repos::Repo<T>` without modifying
  `eq-db-repos`.
- **Log handlers (`eq-log`)**: `eq_log::instance()` exposes `set_gmsay_handler`, `set_discord_handler`, and
  `set_console_handler` if a custom binary wants to route log lines elsewhere.

## Keeping your own rule table

Both `rust_world::rules` and `rust_zone::rules` accept a rule table via `Hooks::rules`:

```rust
pub type RuleTable = &'static [(&'static str, Kind, &'static str)];
```

There are two practical ways to maintain a custom table:

1. **Extend `rule_defaults::DEFAULTS` in Rust** when you only add or adjust a handful of rules. Copy
   `DEFAULTS.to_vec()`, replace any stock rule in place if you want a different default, push your new
   `("Category:Name", Kind::..., "default")` entries, and leak the slice once in a `LazyLock<RuleTable>`.
   Keep rule names unique: `Rules::set` looks up the first matching entry in the table to find the rule's
   `Kind`, while `Rules::with_defaults` collects into a `HashMap`.
2. **Generate a complete table from your own `ruletypes.h`** when you carry many custom rules or want to
   stay in sync with a customized C++ tree. `crates/world/tools/gen_rules.py` parses `RULE_INT`, `RULE_REAL`,
   `RULE_BOOL`, and `RULE_STRING` macros into a `DEFAULTS` slice. Because `rust_world::rules::Kind` and
   `rust_zone::rules::Kind` are distinct enums with the same four variants (`Int`, `Real`, `Bool`, `Str`), a
   shared `my-rules` crate can store the table with its own `Kind` enum and convert once per binary, or
   generate one slice per crate.

Key behaviours to know when using custom rules:

- **Database rows are preserved**: `rust-world` does not run `UpdateOrphanedRules`, `UpdateInjectedRules`,
  or `RestoreRuleNotes`, so custom rules stored in `rule_values` are neither deleted nor overwritten on boot.
- **Formulas receive custom rules automatically**: `rust_zone::rules::Rules::with_defaults` and `Rules::set`
  forward every rule name and text value to `eq_formulas::Rules::set`. Any rule name not in the upstream
  formula struct is kept in `eq_formulas::Rules::extra` and can be read via `r.extra_rule("Category:Name")`.
- **Shared memory rules**: if `shared_memory` needs custom boolean rules, return them from
  `SharedLayout::extra_rules()`.

## Worked example: a custom experience multiplier rule

This example builds a custom zone binary (`custom-zone`) that adds a single real rule,
`Custom:BonusExpMultiplier` (default `1.0`), and overrides `Formulas::calculate_exp` to scale non-resurrection
experience gains by that rule. Putting a row for `Custom:BonusExpMultiplier` in the database's `rule_values`
table overrides the compiled default at boot and on rule reload.

`Cargo.toml`:

```toml
[package]
name = "custom-zone"
version = "0.1.0"
edition = "2024"

[dependencies]
eq-formulas = { git = "https://github.com/ragnarokv2/rust-eqemu", rev = "<commit-sha>" }
rust-zone = { git = "https://github.com/ragnarokv2/rust-eqemu", rev = "<commit-sha>" }
tokio = { version = "1", features = ["rt", "net", "time", "sync", "io-util", "signal"] }
```

`src/main.rs`:

```rust
use std::path::Path;
use std::sync::{Arc, LazyLock};

use eq_formulas::exp::ExpZone;
use eq_formulas::{Formulas, Mob, Rules, Vanilla};
use rust_zone::rules::{Kind, RuleTable};

const BONUS_EXP_RULE: &str = "Custom:BonusExpMultiplier";

/// Extend the upstream rule table with one custom real rule.
/// Any row for `Custom:BonusExpMultiplier` in `rule_values` overrides the default `"1.0"`
/// and is forwarded into `eq_formulas::Rules::extra`.
fn custom_rules() -> RuleTable {
    static TABLE: LazyLock<RuleTable> = LazyLock::new(|| {
        let mut entries = rust_zone::rule_defaults::DEFAULTS.to_vec();
        entries.push((BONUS_EXP_RULE, Kind::Real, "1.0"));
        Box::leak(entries.into_boxed_slice())
    });
    *TABLE
}

struct CustomFormulas;

impl Formulas for CustomFormulas {
    type M = Mob;
    type R = Rules;

    fn calculate_exp(
        &self,
        m: &Mob,
        r: &Rules,
        z: &ExpZone,
        in_add_exp: u64,
        conlevel: u8,
        resexp: bool,
    ) -> (u64, u64) {
        let scaled = if resexp {
            in_add_exp
        } else {
            let mult = r
                .extra_rule(BONUS_EXP_RULE)
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|&v| v > 0.0)
                .unwrap_or(1.0);
            (in_add_exp as f32 * mult) as u64
        };
        Vanilla.calculate_exp(m, r, z, scaled, conlevel, resexp)
    }
}

const STACK_BYTES: usize = 32 << 20;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let hooks = rust_zone::Hooks {
        rules: custom_rules(),
        formulas: Arc::new(CustomFormulas),
        ..rust_zone::Hooks::vanilla()
    };

    let t = std::thread::Builder::new()
        .name("zone".into())
        .stack_size(STACK_BYTES)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime")
                .block_on(rust_zone::run(args, Path::new("."), hooks))
        })
        .expect("spawn the zone thread");
    std::process::exit(t.join().unwrap_or(1));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_formulas::exp::con;

    #[test]
    fn bonus_exp_multiplier_scales_kill_exp_only() {
        let mut rules = rust_zone::rules::Rules::with_defaults(custom_rules());
        assert_eq!(rules.r(BONUS_EXP_RULE), 1.0);

        let mob = Mob {
            level: 20,
            exp: 1_000,
            xp_rate: 100,
            ..Mob::default()
        };
        let zone = ExpZone::default();

        let (base_total, _) = CustomFormulas.calculate_exp(
            &mob,
            rules.formula_rules(),
            &zone,
            10_000,
            con::WHITE as u8,
            false,
        );

        assert!(rules.set(BONUS_EXP_RULE, "2.0"));
        assert_eq!(rules.r(BONUS_EXP_RULE), 2.0);

        let (boosted_total, _) = CustomFormulas.calculate_exp(
            &mob,
            rules.formula_rules(),
            &zone,
            10_000,
            con::WHITE as u8,
            false,
        );
        assert_eq!(boosted_total - 1_000, (base_total - 1_000) * 2);

        // Resurrection exp is not scaled.
        let (rez_vanilla, _) =
            Vanilla.calculate_exp(&mob, rules.formula_rules(), &zone, 10_000, 0xFF, true);
        let (rez_custom, _) =
            CustomFormulas.calculate_exp(&mob, rules.formula_rules(), &zone, 10_000, 0xFF, true);
        assert_eq!(rez_custom, rez_vanilla);
    }
}
```

Scaling `in_add_exp` before calling `Vanilla.calculate_exp` preserves upstream's AA split, zone modifiers,
con scaling, and `Character:ExperiencePercentCapPerKill` cap. All other zone hooks (`ZoneHooks`, `NpcHooks`)
stay vanilla via `..rust_zone::Hooks::vanilla()`.

## Testing a custom server

### Pure unit tests and oracle vectors

- **`eq-formulas`**: `Formulas` methods take plain data snapshots (`Mob`, `Rules`, `ExpZone`, `Spell`) and an
  injected `EqRandom`, so custom formula overrides can be tested without a database or server process (as in
  the worked example above). If you are porting an existing C++ server, you can record input/output vectors
  from your C++ formulas and replay them against your `Formulas` implementation.
- **`eq-rof2`**: put extension tests in their own integration test binary (`tests/*.rs`), because
  `eq_rof2::register` is process-global and freezes on first use (see `crates/eq-rof2/tests/extension.rs`).
  Check opcode numbering, encoder/decoder round-trips, `item_fixup`, and `Context::extra_aa`.

### Golden replays

When migrating an existing server or guarding against regressions across `rust-eqemu` bumps, capture golden
fixtures from a known-good run:

- **Packet streams**: record the exact server-to-client packets emitted during key flows (character select,
  character creation, enter world, zone-in, custom opcodes) together with the seed database rows, then replay
  those flows in tests against `rust_world::World` and `rust_zone::Server` constructed with your `Hooks` and
  assert byte-for-byte parity (or only the intended differences).
- **Shared memory**: compare the `items` and `spells` files produced by your `SharedLayout` binary against
  your reference `shared_memory` output on the same database.

Keep any golden fixtures that include real player or database rows in your private repository.

### End-to-end, soak, and differential testing with `eq-bot`

`crates/eq-bot` provides a headless RoF2 client library (`eq_bot::{Bot, Config, Event, Model}`) and CLI
(`eq-bot-run`). See [crates/eq-bot/README.md](../crates/eq-bot/README.md) and
[crates/eq-bot/DIFF.md](../crates/eq-bot/DIFF.md) for full details.

- **In-process integration tests**: follow the pattern in `crates/eq-bot/tests/full_flow.rs` — boot your
  custom `rust-world` and `rust-zone` (with your `Hooks`) on `127.0.0.1` using ephemeral ports and `zz_*`
  scratch tables (`CREATE TABLE ... LIKE`, dropped on exit), then drive `Bot` through login, character
  creation, zone-in, combat, movement, chat, and camp. Use `bot.send_raw(EmuOp, body)` and `Event::Other(op)`
  to exercise custom opcodes.
- **Scenario runner**: run `eq-bot-run` against a test server on non-live ports (it refuses the standard
  live ports unless `--allow-live-ports` is passed) to verify core flows and emit a JSON summary.
- **Soak tests**: `crates/eq-bot/src/soak.rs` runs multiple concurrent bots through zone-in, combat, loot,
  merchants, casting, grouping, zoning, and relogging while recording step latencies, disconnects, and zone
  loop tick timing.
- **Differential testing**: `crates/eq-bot/tests/diff_cpp.rs` runs the same bot scenario against a C++
  server stack and a Rust server stack on an isolated scratch database and diffs every received packet (with
  masks for volatile fields such as timestamps, entity IDs, and session keys) and every modified database
  row. A custom server can adapt that harness to compare its custom Rust binaries against its C++ binaries.
