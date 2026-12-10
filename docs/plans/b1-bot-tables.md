# B1: bot tables and the bot database manifest

C++ 1d9cb5c: `common/database/database_update_manifest_bots.h` (22 entries, 9035..9055),
`common/version.h:42` (`CURRENT_BINARY_BOTS_DATABASE_VERSION` 9055),
`common/database/database_update.cpp:51-57,89-108,369-377,395-396`.

Done:
- The 23 `bot_*` repositories already exist in `crates/eq-db-repos/src/tables` (db-tables ledger: no missing).
- `eqdb-gen --update-manifest` writes `MANIFEST_BOTS` and `CURRENT_BINARY_BOTS_DATABASE_VERSION`.
- `eq_db_update::DatabaseUpdate`: the binary's bot version is 0 unless `set_bots_enabled(true)`; then
  `check_db_updates` runs the bot manifest after the custom one and writes `bots_version`; the version
  table logs the `Bots` line. World and zone read `Bots:Enabled` of the default ruleset
  (`bots_enabled_in_database`).

Not done, on purpose: `world_boot.cpp:257-260` turns `Bots:Enabled` on (saved in `rule_values`) when a
`bot_data` table exists. The Rust world does not. The PEQ dump of the acceptance jobs has `bot_data`, so
doing it would turn bots on in every existing scenario; it needs the coordinator's decision.
