# Extension model for forks

The public crates are vanilla upstream EQEmu 1d9cb5c and contain no fork behaviour. A fork keeps its own
behaviour in its own crates and plugs it in through these extension points; every default is the upstream
behaviour, so nothing changes until a fork overrides it. See [docs/forking.md](https://github.com/ragnarokv2/rust-eqemu/blob/main/docs/forking.md) for the full
guide, rule table setup, testing workflow, and a worked example.

- **`WorldHooks`** (`crates/world/src/hooks.rs`): trait object held as `World::hooks`. Methods (async ones
  return a boxed future) are called at the points where world decides character select, creation, entering
  the world and the who list, so a fork can change those rules without editing world. A fork builds
  `rust_world::Hooks { world, rules }` (its hooks plus its rule table) and calls `rust_world::run(dir, hooks)`;
  `Hooks::vanilla()` is what the public `main.rs` passes.
- **zone `Hooks { zone, npc, rules, formulas }`** (`crates/zone/src/lib.rs`): `ZoneHooks` (`src/hooks.rs`) covers
  client packets, character lifecycle, AA masks/timers/activation, extra and ranged skills, kill experience,
  weapon procs, group/loot/transfer checks, client death, tradeskill component supply, `lua_extension` /
  `quest_custom_action` and `world_message` (see [docs/forking.md](https://github.com/ragnarokv2/rust-eqemu/blob/main/docs/forking.md) for the full method table).
  `NpcHooks` (`src/npc_hooks.rs`) covers spawn data (`content_version`, `spawn2_row`, `before_populate`,
  `after_populate`, `npc_type`, `loot_item`, `loot_item_candidates`, `extra_spell_lists`), and `rules` is
  the zone rule table. A fork calls `rust_zone::run(args, cfg_path, hooks)` (or passes both world and zone
  hooks to `rust_server::run(dir, rust_server::Hooks { world, zone })`); `Hooks::vanilla()` is the default.
  Item loading and swapping has a separate `ItemHooks` (`src/item_data.rs`) registered once with
  `item_data::register_hooks`.
  **`formulas`** is an `Arc<eq_formulas::DynFormulas>` (a `dyn Formulas<M = Mob, R = Rules>`): every number the
  zone computes for a mob or a client goes through it (`Rules::f()`): max HP / mana / endurance, the seven
  stats and their caps, AC and ATK, haste, to-hit, defense, mitigation and the damage table, experience and AA
  experience, faction, spell effect values, durations, costs and resists. A fork implements `Formulas` for its
  own type, overrides only the methods it changes (the rest is `Vanilla`) and passes
  `Hooks { formulas: Arc::new(MyFormulas), ..Hooks::vanilla() }`. Besides the upstream formulas it has
  extension points that are the identity by default: `adjust_item_bonuses`, `adjust_aa_bonuses`,
  `adjust_spell_bonuses` (the sums of the item, AA and buff bonuses, before the stats and the maximums are
  computed), `adjust_hp_regen` / `adjust_mana_regen` / `adjust_end_regen` (the regen after the rule
  multiplier), `skill_cap` (after the `skill_caps` lookup) and `base_data_for`. The formulas see the `Mob` snapshot (its
  `char_id` identifies a client, so a fork keeps per-character state in its own hooks, keyed by it).
- **`Formulas`** (`crates/eq-formulas/src/formulas.rs`): the zone formulas as a trait with the upstream
  bodies as default methods. Composed formulas call each other through the trait, so overriding one method
  also changes every formula built on it. Implement the trait on a type and override what differs.
- **`SharedLayout`** (`crates/tools/src/shared_memory.rs`): the item and spell struct layout and load-time
  behaviour of `shared_memory`. The tool is generic over it; the default is the upstream layout. A fork with
  a different layout implements the trait (field fill, per-row and whole-set post-processing, extra rules)
  and builds its own `shared_memory` binary on the library.
- **`eq_rof2::Extension`** (`crates/eq-rof2`, see its README): extra opcodes, encoders and decoders,
  `item_fixup`, `say_link_body_size`, `saylink_item_id` and `placeable`, registered with `eq_rof2::register`
  before first use. `Context::extra_aa` carries the AA entries a fork's profile holds past the stock array.
- **`eq_db_repos::conn::set_connection_charset`** (`crates/eq-db-repos/src/conn.rs`): the charset of every
  database connection, default upstream's `utf8mb4`. Call it before opening any pool.
- **`eq_log` handlers** (`crates/eq-log`): `set_gmsay_handler`, `set_discord_handler` and `set_console_handler`
  on the log system, for a program that wants log lines in GM chat or elsewhere.
