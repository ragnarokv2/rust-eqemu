# Extending and forking

Use the [forking guide](https://github.com/ragnarokv2/rust-eqemu/blob/main/docs/forking.md) when building a custom server. It shows how to supply implementations from another Cargo workspace. Extension points include `WorldHooks`, zone `Hooks` with `ZoneHooks` and `NpcHooks` (plus `rust_server::Hooks` for single-process builds), `LuaExtension`, `ItemHooks`, game formulas, shared-memory layouts and RoF2 packet extensions.

To bundle hook sets as versioned plugins, several of which can run in one server, use the [plugin interface](https://github.com/ragnarokv2/rust-eqemu/blob/main/docs/plugins.md) (`eq-plugin`); it builds the same `Hooks` structs.

## Add a Lua binding

Find the upstream signature and behaviour in `zone/lua_*.cpp`. Add the binding to the corresponding userdata or `eq.*` module in `eq-quest-lua`. If it needs game state or a state change, use the `QuestHost` interface and implement the zone side in `rust-zone`. Add a Lua test that calls the binding through the engine’s fake host, with a zone test for any gameplay side effect. [Quest engine guide](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/eq-quest-lua/README.md)

## Add a GM command

Start in the zone’s `gmcmd_table.rs` for the command name, description and default status level. Follow the existing handler pattern and use the shared `Sep` argument parser. The dispatcher reads aliases and permission overrides from `command_settings` and `command_subsettings`. Cover dispatch, access checks and the command’s effect in tests. [Command dispatcher](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/zone/src/gmcmd.rs)

## Add a rule-backed feature

Find the upstream rule and default in `common/ruletypes.h`, then use the matching typed accessor on the service’s existing rule store. The zone reads defaults and applies overrides from the database’s `default` and active rulesets. Exercise both the default and a non-default value. For fork-specific rules, supply your own default table through hooks. [Zone rule store](https://github.com/ragnarokv2/rust-eqemu/blob/main/crates/zone/src/rules.rs) · [Custom rule tables](https://github.com/ragnarokv2/rust-eqemu/blob/main/docs/forking.md#keeping-your-own-rule-table)

For upstream ports, follow the contribution guide and check the ledger when the change affects a tracked unit. [Contribution guide](https://github.com/ragnarokv2/rust-eqemu/blob/main/CONTRIBUTING.md) · [Ledger maintenance](testing.md#replacement-ledger)
