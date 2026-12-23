# Plugins

A plugin is a Rust crate that is linked into the server binary when you build it. It changes what the server does
at the points the hook traits name, and nowhere else. There is no dynamic loading of code: the hook traits take
`&mut Server`, async functions, `Arc<dyn ...>` and Lua types, which have no stable ABI, and a plugin runs with
the server's own rights, so it is code you build, not code you download.

With no plugin the server is upstream EQEmu (`1d9cb5c`): every default method of every hook is the C++ behaviour.

- `crates/eq-plugin` is the interface: the hook traits (re-exported with their docs), the `Plugin` trait, the
  version, and `PluginSet`, which puts several plugins together.
- `crates/eq-plugin-example` is a plugin and the binary that runs it (`#hello`, and one log line per client that
  finishes connecting).

[Building a custom server without forking](forking.md) says how a server repository depends on these crates. The
hook traits themselves are the same ones that page describes; what this page adds is the version, the bundling
of several plugins and the rule for two plugins answering the same hook.

## Writing a plugin

```rust
use std::sync::Arc;
use eq_plugin::zone::{Fut, Server, ZoneHooks};
use eq_plugin::{ApiVersion, Plugin};

pub struct MyPlugin;

impl Plugin for MyPlugin {
    const NAME: &'static str = "my-plugin";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const REQUIRES: ApiVersion = ApiVersion { major: 1, minor: 0 };

    fn zone(&self) -> Option<Arc<dyn ZoneHooks>> {
        Some(Arc::new(MyZone))
    }
}

struct MyZone;
impl ZoneHooks for MyZone {
    fn complete_connect<'a>(&'a self, _z: &'a mut Server, client: u16) -> Fut<'a, ()> {
        Box::pin(async move { eq_log::info!("client {client} connected") })
    }
}
```

and the server binary:

```rust
fn main() {
    let plugins = eq_plugin::PluginSet::new().add(MyPlugin);
    std::process::exit(plugins.run_server(std::path::Path::new(".")));
}
```

`run_server` registers the item hooks, logs `[plugin] my-plugin 0.1.0 (interface 1.0): zone`, and runs world and
the zones in one process like `rust-server`. A separate world or zone binary takes `plugins.world_hooks()?` for
`rust_world::run` and `plugins.zone_hooks()?` for `rust_zone::run` (call `plugins.install_items()?` first in a
zone binary); `server_hooks()` gives the `rust_server::Hooks`.

A `Plugin` gives the layers it takes part in; each accessor defaults to nothing:

| accessor | trait | notes |
|---|---|---|
| `zone()` | `ZoneHooks` | one object for every client of the zone: keep per-client state inside it, keyed by the client id, and drop it in `client_dropped` |
| `npc()` | `NpcHooks` | NPC spawning and loot |
| `world()` | `WorldHooks` | character select and creation, the IP limit, zone messages |
| `items()` | `ItemHooks` | item loading and equip checks. These are process-wide: the first registration wins, so `install_items()` fails with `ItemHooksTaken` when something else (an overlay calling `rust_zone::item_data::register_hooks`) has already set them |
| `formulas()` | `eq_formulas::Formulas` | the stat, experience, combat and spell formulas. One plugin at most |
| `rules()` | | rules added to the rule tables of zone and world (`RuleDef { name, kind, default }`) |

Hooks that need `Server` or `World` take it as the trait says. Hooks must not block: the zone runs on one
thread, so a slow hook stalls every client of that zone.

## Versioning

`eq_plugin::API_VERSION` is `major.minor`.

- A new hook method with a vanilla default raises **minor**. A plugin written for `1.0` builds against `1.3`.
- A hook that is removed, or whose signature or vanilla default changes, raises **major**. A plugin written for
  `1.x` does not build against `2.0`; it needs porting.
- The formulas follow the port: methods are added all the time (that is not a version change), but a removed or
  changed formula signature is a major change like any other.

A plugin states the version it was written for in `REQUIRES`. `PluginSet::add` checks it when it is compiled
(an inline `const` assertion): a plugin that needs another major, or a newer minor than the `eq-plugin` it is
built with, is a compile error that names `API_VERSION`.

`crates/eq-plugin/api.txt` lists every hook with its signature. `cargo test -p eq-plugin` fails when a hook
trait changes without `api.txt` and `API_VERSION` changing with it, when a chain does not forward a hook (a
plugin's override would silently not run), and when this page does not name a hook. The checklist for adding a
hook to `ZoneHooks`, `NpcHooks`, `WorldHooks` or `ItemHooks`:

1. add the method with the vanilla behaviour as its default,
2. forward it in the chain of the layer (`crates/eq-plugin/src/chain_*.rs`) with the rule below,
3. add a row to the tables below,
4. raise the minor version of `API_VERSION`, and rewrite `api.txt` with
   `EQ_PLUGIN_BLESS=1 cargo test -p eq-plugin --test api`.

## Several plugins

Plugins are asked in the order they were added (`PluginSet::new().add(first).add(second)`). A layer that one
plugin provides is that plugin's object, unchanged; with none it is the vanilla object. With several, each hook
follows one rule:

- **notify**: every plugin runs, in order.
- **chain**: each plugin sees what the one before it made (a value, or the `&mut` argument).
- **handled**: the first plugin that says it handled the call (`true`, or `Some`) stops the rest.
- **first**: the first answer that differs from the vanilla answer wins; plugins that answer the vanilla value
  are skipped. For a boolean that means one plugin saying `false` wins where the vanilla answer is `true`, and
  one saying `true` wins where it is `false`.
- **combine**: the answers are merged as the row says.

Things that cannot be ordered are errors from the `PluginSet` builders, not silent choices: the same plugin name
twice (`DuplicatePlugin`), two plugins that provide formulas (`FormulasTwice`), a rule name that is already in
the vanilla table or added by another plugin (`RuleTwice`), an extra skill id given twice (`SkillTwice`), item
hooks that are already registered (`ItemHooksTaken`).

### `ZoneHooks` (`crates/zone/src/hooks.rs`)

| hook | rule |
|---|---|
| `player_trade` | notify |
| `client_packet` | handled |
| `character_loaded` | chain |
| `class_mask` | combine: the classes of all plugins (bit or) |
| `extra_skills` | combine: all skills; an id twice fails the build |
| `ranged_skill` | first |
| `send_extra_aa` | first (`true` wins) |
| `before_profile_send` | chain |
| `complete_connect` | notify |
| `client_tick` | notify |
| `self_stats_sent` | notify |
| `kill_exp` | notify |
| `kill_exp_mods` | combine: the multipliers multiply, the first `aa_cap` wins |
| `client_dropped` | notify |
| `tracking_base_skill` | combine: the highest |
| `camp_delay_ms` | first |
| `zone_version` | chain |
| `load_ground_spawn` | first (`false` wins) |
| `leave_group_on_disconnect` | first (`false` wins) |
| `shutdown` | notify |
| `aa_instant_cast` | first (`true` wins) |
| `summon_immunity_seconds` | combine: the longest |
| `exp_bonus_percent` | combine: the sum |
| `aa_timer_slots` | combine: all slots, the first plugin's slot for an ability wins |
| `aa_activate` | handled |
| `weapon_proc` | notify |
| `can_group_with` | first: the first refusal |
| `can_loot_corpse` | first: the first refusal |
| `corpse_loot_check` | first: the first refusal |
| `npc_corpse_created` | notify |
| `lua_extension` | combine: every extension is registered, in order |
| `lua_own_event_names` | first (`true` wins) |
| `quest_custom_action` | notify: every plugin sees every name and ignores the ones it does not own |
| `client_died` | handled |
| `transfer_check` | first: the first refusal |
| `tradeskill_supply` | the first plugin that supplies anything owns that combine |
| `tradeskill_take_supply` | goes to that plugin; `true` when none supplied |
| `world_message` | handled |

`lua_own_event_names`: upstream's Lua engine never calls `event_aggro` or `event_attack`, and calls `event_slay` for an
NPC's kill (`LuaParser::ConvertLuaEvent`); its Perl engine calls all three under their own names. A script cannot raise
them itself, so a server whose scripts were converted from Perl turns this on: the NPC, bot and merc scripts then hear
`event_aggro`, `event_attack` and `event_npc_slay`, a player's death raising both `event_slay` and `event_npc_slay`.

### `NpcHooks` (`crates/zone/src/npc_hooks.rs`)

| hook | rule |
|---|---|
| `content_version` | chain |
| `spawn2_row` | chain |
| `before_populate` | notify |
| `npc_type` | chain: a plugin sees the type the one before it made |
| `loot_item` | first |
| `loot_item_candidates` | combine: all ids, sorted, without duplicates |
| `extra_spell_lists` | combine: all lists, in order |
| `after_populate` | notify |

### `ItemHooks` (`crates/zone/src/item_data.rs`)

| hook | rule |
|---|---|
| `on_item_loaded` | chain |
| `is_equipable` | first: the first answer that differs from the stock test |
| `equip_slots` | first: the first mask that differs from the item's |
| `on_swap` | handled |
| `pets_moved_with` | combine: the pets of all plugins, each once |

### `WorldHooks` (`crates/world/src/hooks.rs`)

| hook | rule |
|---|---|
| `client_packet` | handled (`Some`) |
| `client_connected` | notify |
| `client_dropped` | notify |
| `char_select_characters` | chain |
| `char_select_prefetch` | notify |
| `char_select_entry_start` | chain |
| `char_select_entry_end` | chain |
| `before_char_info` | combine: all packets, in order |
| `allow_create` | first: the first refusal |
| `adjust_new_character` | chain |
| `after_create` | notify |
| `after_delete` | notify |
| `who_class` | chain |
| `ip_exempt` | first |
| `ip_over_limit` | first: the first answer that differs from `count > limit` |
| `enter_world_ip_check` | first (`false` wins) |
| `fresh_login_group` | combine: `delete_rows` is false if any plugin says so, `send_leader_hint` true if any does |
| `client_checksum` | notify |
| `extra_character_tables` | combine: all pairs |
| `name_char_ok` | first: the first answer that differs from `is_ascii_alphabetic` |
| `zone_message` | handled |

### Formulas

`Formulas` has a method per upstream function and is too large to merge: one plugin provides it
(`Plugin::formulas`), two are an error. Several plugins that want to change formulas cannot each override a
method; put the formulas in one crate that the plugins share.

## Testing a plugin

Test the hook object directly, or through the set, as `crates/eq-plugin/tests/compose.rs` does:
`PluginSet::new().add(MyPlugin).zone_hooks()?.zone` is the object the zone calls. A zone `Server` without a
database comes from `rust-zone`'s `test-support` feature (see `crates/eq-plugin-example/tests/hello.rs`). The
bot scenarios of `crates/eq-bot` run against `rust-server` and so against whatever hooks it is built with.

## Migrating from the `Hooks` structs

Nothing is deprecated. `rust_zone::Hooks`, `rust_world::Hooks`, `rust_server::Hooks` and the `vanilla()`
functions work as before, and a binary that builds them by hand keeps building. `PluginSet` only builds those
same structs, so a server can move one hook object at a time: wrap it in a `Plugin` and put it in a set next to
the others. The one difference to know when moving a full rule table: `PluginSet` extends the vanilla tables by
the rules plugins add (and rejects a name that is already there); a plugin cannot change the default of a
vanilla rule. A server that needs that keeps passing its own table in `Hooks::rules`.
