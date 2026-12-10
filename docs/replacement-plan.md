# Replacement plan: when is rust-eqemu a 100% replacement for the C++ server

Status: first draft, 2026-12-03. The reference is upstream EQEmu commit 1d9cb5c (the same commit
`PORTING_STATUS.md` uses). Every number below was counted on Rust `main` at b168ae1 with the method
named next to it. Where something was not counted, it says so.

**Contents**

- [1. What "100% replacement" means](#1-what-100-replacement-means)
- [2. Scope decisions](#2-scope-decisions)
- [3. The ledger](#3-the-ledger)
- [4. Evidence levels](#4-evidence-levels)
- [5. The gates](#5-the-gates)
- [6. Defect log for what you see in game](#6-defect-log-for-what-you-see-in-game)
- [7. Automated acceptance testing](#7-automated-acceptance-testing)
  - [7.1 Step 1 as of 2026-12-03](#71-step-1-as-of-2026-12-03)
- [8. Order of work](#8-order-of-work)
- [9. Limits of this draft](#9-limits-of-this-draft)

## 1. What "100% replacement" means

The statement to prove is:

> A server operator can stop the C++ programs, start the Rust programs on the same database, quest
> folder, maps and config files, and no in-scope behaviour of upstream 1d9cb5c is missing or different,
> as seen by a RoF2 client, by the database and by the operator.

It is proved when every gate in section 5 passes. Each gate is a count that must reach zero or a list in
which every row is closed. Nothing in this plan is decided by impression.

## 2. Scope decisions

"100% of the C++ version" depends on what counts. All rows were decided by the server owner on 2026-12-03.

| # | Item | Size upstream | State in Rust today | Decision |
|---|---|---|---|---|
| S1 | Bots | `bot*.cpp` and `bot_commands/`: 36,240 lines; 121 Lua registrations, 142 rules, 6 quest events, `#find bot` | not ported | **out of scope** (decided 2026-12-03) |
| S2 | Mercenaries | `merc*.cpp`: 5,982 lines; 8 client opcodes, 30 Lua registrations, 15 rules | not ported; one opcode (`OP_MercenaryTimerRequest`) has a handler | **out of scope** (decided 2026-12-03) |
| S3 | Perl quests | 30k lines of engine, 4,106 quest files in the reference quest set | no Perl engine; conversion of the quest files not counted | **Lua only** (decided 2026-12-03): no Perl engine, and every Perl quest is converted to Lua and runs |
| S4 | Client versions other than RoF2 | Titanium, SoF, SoD, UF, RoF patches | not ported | **RoF2 only** (decided 2026-12-03) |
| S5 | Developer tools (`utils/`) | program code outside `deprecated`: 24,694 lines (`EQExtractor2` 14,491 C#, `scripts` 5,643 in 24 Perl, Python and shell files, `TaskMaster` 3,682 C++, `doc_scripts` 355 Go, `raceconstantrename` 313 Go, `combat-sim` 115 JavaScript, `xmltojson` 95 Go). Data, not programs: `sql` (355 files), `patches` (8 opcode files), `defaults`, `mods` (3 Lua files). `deprecated`: 23,451 lines | none ported | **rewritten in Rust** (decided 2026-12-03). The data folders stay as files the Rust programs read. Out of scope (decided 2026-12-03): `deprecated`, and the eleven tools that act on the C++ source tree: five scripts (`build/linux-build.sh`, `build/source-db-build.sh`, `build/tag-version.pl`, `vcxproj_dependencies.py`, `opcode_handlers.py`, 3,184 lines) and, in a second decision of the same day, six more (`raceconstantrename` rewrites the `.cpp` and `.h` files, `doc_scripts` reads `zone/embparser_api.cpp`, `generators/log-alias-generator.pl` reads `common/eqemu_logsys.h` and prints C++ macros, `ppreader.pl` reads the C++ struct headers, `build/windows-build.ps1` builds the C++ tree with cmake, `build/should-release` is the release gate of that build; 1,084 lines); and, in a third decision of the same day, the four scripts that cannot do their work with the reference server and its database (`factionmod.pl` reads 55 `mod_` columns of `faction_list`, which has none; the first query of `generate_salvage.py` has an unclosed backtick; `serialize_items.pl` needs `item_fieldlist.h`, which upstream does not have; `throwpackets.pl` sends nothing, because `PerlPacket::SetOpcode` leaves every packet at `OP_Unknown`; 325 lines), which leaves 20,101 lines to rewrite |
| S6 | Spire and Discord | Spire is a separate program; what it calls on the server is not counted. Discord: 1,374 lines | Spire: "not checked" in `PORTING_STATUS.md`. Discord: webhooks ported in UCS except the TRADE embed; the Discord log output has no sender registered | **in scope** (decided 2026-12-03) |
| S6b | Telnet console | `world/console.cpp`, 1,414 lines | ported (`crates/world/src/console.rs`); the code stays | **out of scope** (decided 2026-12-03): no gate depends on it. If the Spire inventory shows Spire needs it, that part comes back in under S6 |
| S7 | Automatic database updates | on start, C++ world compares the database version with its manifest (`database_update_manifest.h`, 298 entries; a custom manifest with 1; a bot manifest, excluded with S1) and applies the missing schema changes | not ported: Rust world expects a database already at the 1d9cb5c schema | **in scope** (decided 2026-12-03): Rust world upgrades an older database itself |
| S8 | Which C++ version | upstream changes every week | the port follows commit 1d9cb5c of 2026-11-17 | **1d9cb5c (2026-11-17)** (decided 2026-12-03); later upstream commits are not part of "100%" |
| S9 | Operating systems | - | CI tests Windows x64 and Linux x64; the release build is Linux arm64, which is built and not tested; macOS never built | **cross-OS** (decided 2026-12-03): Windows x64, Linux x64 and Linux arm64, each with the full test run. macOS is out of scope |

What "out of scope" means for bots and mercenaries, so that the exclusion is itself testable: the Rust
server must behave as upstream does with `Bots:Enabled` and `Mercs:AllowMercs` both false, which are
the upstream defaults. A client that opens the mercenary window, or a quest that calls a bot method,
gets what the C++ server gives with those rules off. Those rows stay in the ledger as `excluded`.
Proposed, not decided: the server reports an error at start-up when the database sets either rule to true.

## 3. The ledger

One row per upstream unit, in generated files, never edited by hand: `docs/ledger/`, written by
`cargo run -p eq-ledger -- write` (the tool is `crates/eq-ledger`). `docs/ledger/README.md` holds the
current counts and, for each inventory, the exact test that decides a row's state; the table below is
a copy of those counts as of 2026-12-03 (the commit that added the tool) and is not kept current.

The tool assigns four states: `missing`, `present`, `excluded` (with the decision from section 2 or
the reason in the row) and, for functions only, `unknown`. `present` is a test of names and numbers: a
handler, a registration or a read with that name or number exists. It says nothing about whether it
behaves like the C++. The states above `present` (`tested`, `oracle`, `differential`, `live`; section
4) are not assigned by the tool yet.

| Inventory | Upstream units | Excluded | In scope | Present | Missing | In scope, not named by an eq-bot file |
|---|---:|---:|---:|---:|---:|---:|
| Zone client opcodes | 331 | 8 | 323 | 323 | 0 | 236 |
| World client opcodes | 20 | 0 | 20 | 13 | 7 | 15 |
| Server-to-server opcodes a program handles | 385 | 0 | 385 | 376 | 9 | not counted |
| GM commands | 164 | 1 | 163 | 162 | 1 | 152 |
| `#set`, `#show`, `#find` sub commands | 134 | 1 | 133 | 132 | 1 | 133 |
| Quest events | 150 | 6 | 144 | 91 | 53 | 139 |
| Lua API (methods, properties, functions, constants) | 4,680 | 103 | 4,577 | 2,959 | 1,618 | 4,563 |
| Spell effect ids | 527 | 43 | 484 | 333 | 151 | not counted |
| Rules | 1,003 | 157 | 846 | 627 | 219 | not counted |
| Upstream functions | 14,760 | 7,727 | 7,033 | 1,749 cited | 5,284 unknown | not counted |
| Database tables | 250 | 40 | 210 | 209 | 1 | not counted |
| Database update entries | 299 | 0 | 299 | 0 | 299 | not counted |
| Developer tools | 32 | 5 | 27 | 1 | 26 | not counted |

What the generated counts changed against the hand counts this section had before:

- Quest events: 140 of 144 was a count of names the Lua engine knows. The tool also asks that an
  event is fired (its `Event` variant is passed as a value somewhere in `crates/zone` or
  `crates/eq-quest-lua`). 91 are; 53 have a name and are never fired, among them
  `EVENT_MERCHANT_BUY`, `EVENT_FEIGN_DEATH`, `EVENT_USE_SKILL`, `EVENT_ENTER_AREA`, `EVENT_ITEM_TICK`.
- Lua API: counted for the first time, from the binding code itself (`eq_quest_lua::api_list` hands
  each binding's registration code a recorder, and reads the global tables of a fresh Lua state).
  1,618 names are missing: 546 `Opcode` constants, 396 `eq.` functions, 238 `Client` methods,
  177 `Mob` methods, 261 others.
- Spell effect ids: counted for the first time, per id. 43 ids have no upstream code and are
  excluded. Of the 484 others, the scan finds 333 in `crates/zone`; 151 are not found. The scan knows
  six forms (listed in the ledger README); an id handled in another form reads as missing until
  `docs/ledger/evidence.tsv` names the place.
- Server-to-server opcodes: counted for the first time, by number. Of 385 program-and-opcode pairs
  that upstream handles, 9 have no arm in the Rust program: `ServerOP_WebInterfaceCall` in world, and
  in zone `ServerOP_ChangeSharedMem`, `ServerOP_LFGuildUpdate`, `ServerOP_Petition`,
  `ServerOP_QGlobalDelete`, `ServerOP_QGlobalUpdate`, `ServerOP_RaidNote`,
  `ServerOP_RefreshCensorship`, `ServerOP_SpawnPlayerCorpse`. What a program sends is not counted.
- Rules: upstream has 1,003 (not 999); 157 are `Bots:` or `Mercs:`. 627 of the other 846 are named
  in Rust code. The hand count of 471 looked only at `rules.b/i/r/s("..")` calls; the tool counts the
  name as a string anywhere outside tests and the generated default list, which adds the lists of
  `crates/eq-formulas/src/rules.rs` and `crates/ucs/src/rules.rs`. 219 rules are loaded and never read.
- Upstream functions: 14,760 function names with a body in the `.cpp` files of the server programs
  and `common/`. 7,727 are excluded (bots, mercenaries, Perl, other client versions, the telnet
  console, third-party code, and the Lua and GM command files that have their own inventory). Of
  the 7,033 others, 1,749 are cited by name in a Rust file and 5,284 are not. A citation is not a
  port and a missing citation is not a gap: the 5,284 are the list to go through, each ending as
  cited, mapped by hand in `evidence.tsv`, or excluded there with a reason.
- Zone client opcodes: 323 of 323 (the 5 without a handler on the day of the hand count have one
  now). GM commands: 162 of 163, `#gearup` is missing. Sub commands: `set.cpp` has 57 entries, not
  56; 132 of 133 are present, `#set zone` is missing.
- Database update entries: 299 (298 in the main manifest, where 2 of the 300 `ManifestEntry` blocks
  are commented out, and 1 in the custom manifest). None was in Rust then; since 2026-12-03 all 299
  are (`crates/eq-db-update`).
- Developer tools: 1 of the 27 in scope was in Rust then (the repository generator, `crates/eqdb-gen`).
  Since 2026-12-03 10 are: `crates/eq-devtools` has `conf_to_oplist.pl`, `oplist_to_conf.pl`,
  `struct_fields.sh`, `export_spells.pl`, `import_spells.pl`, `parse_crashes.pl`, `import_showeq` and
  `xmltojson` as sub commands, and `Examples/SpawnManipulation.pl` is a Lua script
  (`crates/eq-quest-lua/quest-examples`). With the six tools excluded in the second decision and the
  four of the third, 17 are in scope; `import_13th_floor.pl` and `combat-sim` are sub commands
  too, and 5 are missing: `EQExtractor2`, `TaskMaster`, `Examples/ListIteration.pl`,
  `convert_maps_to_mmfs.pl` and `linux_installer/install.sh`.
- Database tables: 40 of the 250 are bot or mercenary tables. `launcher` is the 1 missing.

Not in the ledger yet:

| Inventory | Why |
|---|---|
| Calls Spire makes to the server | needs the Spire source. The zone's websocket API (`zone/api_service.cpp`: login, subscribe, the eleven methods and the log event) is ported in `crates/zone/src/api_service.rs`, on the zone port over TCP. The zone sidecar HTTP mode (`zone/sidecar_api/`, `rust-zone sidecar:serve-http [--port] [--key]`: test controller and loot simulator) is ported in `crates/zone/src/sidecar_api.rs`. World's `api` console command (`world/eqemu_api_world_data_service.cpp`) is ported in `crates/world/src/console_cmds2.rs`, and the world CLI commands (`world/cli/`) are ported in `crates/world/src/cli.rs` |
| Perl quest files | 4,106 in the reference quest set, which is not in this repository; each needs a Lua file that loads and passes G5 |
| Server-to-server opcodes a program sends | only the handling side is counted |
| Statements in `PORTING_STATUS.md` | the ledger README prints the number of lines with "not ported" and "not live-tested" (69 and 20 on 2026-12-03); they are not rows |

CI runs `cargo run -p eq-ledger -- check` on every push. It fails when the committed ledger is not
what the source gives, and when a count of `missing`, `unknown` or "not named by an eq-bot file" is
higher than `docs/ledger/ratchet.tsv` allows. `write` lowers those numbers and never raises them.

A rule that is not read matters as much as a missing opcode: an operator who changes it sees no effect.

## 4. Evidence levels

| State | Meaning | What exists today |
|---|---|---|
| `missing` | no Rust code | - |
| `present` | Rust code exists | name counts in section 3 |
| `tested` | a Rust test pins the behaviour to values read from the C++ source | 1,623 test functions in the workspace |
| `oracle` | the C++ code itself is compiled and run on the same inputs, and the outputs are compared | `crates/eq-formulas/oracle`, `crates/eq-map/oracle`, `eq-db-repos/tests/cpp_parity.rs` |
| `differential` | one scripted client session runs against the C++ servers and the Rust servers; packets and database rows are compared after recorded masks | `crates/eq-bot/tests/diff_cpp.rs`: one scenario (login, create, zone in, say, move, fight, move an item, camp) |
| `live` | a named step of the real-client checklist passed, with date and build | the runs of 2026-11-29 and 2026-11-30 in `PORTING_STATUS.md` |

`tested` is evidence that the Rust does what its author read in the C++. Only `oracle` and
`differential` compare against the C++ itself. The existing differential harness has found ports that
passed their unit tests and did not match (see "Fixed in this triage" in `crates/eq-bot/DIFF.md`).

## 5. The gates

The server is a 100% replacement when all of these hold on one commit.

| Gate | Passes when | Measured by |
|---|---|---|
| G1 Nothing missing | no ledger row is `missing` or `unknown`, and every `excluded` row names a decision from section 2 or carries its reason | the ledger tool, in CI (`docs/ledger/README.md`) |
| G2 Same packets | every client opcode handler and every server-to-server opcode is exercised by at least one differential scenario, and the comparison is equal after masks; every mask has a written reason | `diff_cpp` scenarios plus a per-handler coverage count |
| G3 Same numbers | every pure calculation in upstream (combat, experience, stats, spells, factions, regen) has oracle vectors, and they pass | `eq-formulas` oracle; the list of functions without vectors is empty |
| G4 Same database | after each differential scenario the rows written are equal; the C++ server starts and plays on a database the Rust server has used, and the reverse; a database at an older version, upgraded by Rust world and by C++ world, ends with the same schema and version | `diff_cpp` row comparison plus a round-trip scenario and an upgrade comparison (`SHOW CREATE TABLE` of every table) |
| G5 All content runs | on the reference database and quest set: every zone boots; every quest script loads; every event of every script runs with zero "unknown method" errors; zero spells contain an effect id without a handler; zero NPCs use a special ability without a handler | sweeps that print a count; the boot sweep exists (490 of 490 zones) |
| G6 Every rule works | every rule is read by code or excluded, and each read rule has a test that changes it and sees the change | rule ledger |
| G7 Acceptance scenarios | zero in-scope ledger rows without a bot scenario; every scenario passes and equals its stored C++ result; every recorded real-client session replays equal; the short real-client run passes (section 7) | the scenario coverage count, CI |
| G8 Open defects | the defect log (section 6) has zero open rows | the log |
| G9 Stays up | a soak of fixed length and bot count ends with no crash, no stuck zone and flat memory, on Windows x64, Linux x64 and Linux arm64; CI runs the tests on all three and is green | `crates/eq-bot/tests/soak.rs`, CI |
| G10 Operator tasks | every operator action of the C++ server has a passing step: config files, logs, launcher, shared memory, database updates, backups, the tools you run from section 2 | an operator checklist |

The lengths and counts for G9, and the checklist contents for G10, are not written yet.

## 6. Defect log for what you see in game

A finding is only usable as one specific row. One row per finding:

- what you did (zone, character class and level, target, the exact command or action)
- what happened
- what the C++ server does for the same action (from a C++ run, or the source file and function)
- build (commit) and date

Each row first becomes a failing test (differential if the C++ can be run for it, otherwise a unit test
with the C++ source cited), then a fix. A row closes when the test passes and you confirm it in game.
Rows also show which inventories the ledger is missing: a defect in an area the ledger calls `tested`
means that area needs `oracle` or `differential` evidence.

## 7. Automated acceptance testing

The limiting factor today is the owner's time for testing in game. The gates are therefore built so that a
person is needed only where a program cannot stand in for the game client.

What exists (`crates/eq-bot`): a headless RoF2 client that logs in, creates a character, zones in and
acts. 24 test functions use it: 15 scenarios in `tests/coverage.rs` (items and merchants, guild, bazaar,
clicky items, AAs, tribute, feign death, zoning, LDoN, loot, parcels, petitions, GM opcodes, guild bank,
barter), 1 in `tests/full_flow.rs`, 6 soak runs, 2 in `tests/diff_cpp.rs`.

What stops it from being the acceptance test today:

| # | Limit | Count |
|---|---|---|
| A1 | The scenarios run nowhere automatically. Each skips itself without a database, and CI has none (`ci.yml`: "the database and server tests skip themselves"). They run only when someone starts them by hand on a machine with a PEQ database. | 0 of 24 ran in CI when this was written; 18 of 24 since section 7.1 (16 on Windows). 29 source files hold tests that skip this way, and those outside `crates/eq-bot` still skip in CI |
| A2 | The bot knows few of the client's actions. | at most 65 of the 331 zone client opcodes are named in `crates/eq-bot` |
| A3 | A scenario's expected result is what the author of the Rust code believed. Only one scenario is also run against the C++ server. | 1 |
| A4 | The bot is not the game client. It was written from the same reading of the protocol as the server, so a packet both get wrong the same way passes, and it cannot see a client crash or a wrong window. `crates/eq-bot/README.md`: "It has not been used against a real client." | - |

The plan:

1. **Run what exists, on every commit** (closes A1): a CI job with a MariaDB service and the PEQ database, on
   Windows x64, Linux x64 and Linux arm64. A test that skips counts as a failure there.
2. **One scenario per feature, from the ledger** (closes A2): every in-scope client opcode, GM command,
   quest event and rule gets a scenario row. A scenario is a script of client actions and checks on what
   the server sends back and writes to the database. The number that must reach zero is "ledger rows no
   scenario exercises", counted by recording which handlers ran.
3. **The C++ server supplies the expected results** (closes A3): each scenario runs against the C++
   servers once and its packets and rows are stored; the Rust run is compared with the stored result. This
   is `diff_cpp` extended from one scenario to all of them.
4. **Recorded sessions from the real client** (narrows A4): a real RoF2 client session against the C++
   server is captured once (the packets the client sent, in order). The bot replays those exact bytes
   against the Rust server and compares the answers with the captured ones. One evening of play by the
   owner becomes a test that runs forever, and the inputs are the client's own, not the bot author's.
5. **A short real-client run** (what is left of A4): a scripted run of the real client for the things only
   it can show: it does not crash, each window opens and shows the right rows. `PORTING_STATUS.md` records
   two such runs (15 of 15 checks on 2026-11-29); the script is not in the repository and needs to be.

After this, in-game time is spent only on step 4 recordings and on findings the automation missed, each of
which becomes a scenario (section 6).

### 7.1 Step 1 as of 2026-12-03

*(Later updates: `.github/workflows/ci.yml` and `.github/workflows/acceptance.yml` were trimmed to Linux arm64
(`ubuntu-24.04-arm`, the target server platform) to save CI time. `acceptance.yml` now shards the `eq-bot`
test binaries across four `bots (linux-arm64-1..4)` jobs verified by `.github/check-bot-shards.sh`, and adds
three more jobs: `database-tests` running the database tests of `rust-zone`, `rust-world`, `rust-login`,
`rust-ucs`, `rust-queryserv` and `eq-db-repos`, `diff-cpp` building upstream C++ `1d9cb5c` with Lua enabled
and running the `diff_cpp` differential scenarios, and `compare` running interleaved `compare_cpp` load
rounds against the Rust release binaries. The notes below record the initial 2026-12-03 rollout.)*

The workflow `.github/workflows/acceptance.yml` ("Acceptance") runs on every push, as three jobs: Linux
x64, Linux arm64 and Windows x64. Each has a MariaDB 10.11 (a service container on Linux, a Windows
service on Windows) with the PEQ dump from `https://db.eqemu.dev/latest` (the one upstream's dev container
loads; 221 tables, `db_version` 9328, which is the schema version of 1d9cb5c). The two Linux jobs run 18
bot test functions: the 15 of `tests/coverage.rs`, the 1 of `tests/full_flow.rs`, the one-bot soak loop
(`test_soak_1_bot_1_loop`) and the five-bot two-minute soak (`test_soak_5_bots_2_min`). The Windows job
runs the first 16 (the soak is open there, see the end of this section).
`EQEMU_REQUIRE_SERVER` is set there, and with it a test that would skip panics instead. Before this the
scenarios had only been run by hand on the owner's Windows machine with the owner's database.

`crates/eq-bot/acceptance-db.sh` sets up the same database on a Linux machine without Docker (47 s from
nothing, measured in the cloud container), so a failure of the workflow can be reproduced with one command.

Not in the workflow: the 4 other soak runs (25 and 50 bots for 10 minutes, the reload run and the
configurable one, all started by hand), the 2 `diff_cpp` tests (they need a C++ build), and the database
tests of the other crates (`rust-zone`, `rust-world` and the rest of the 29 files of A1), which have not
been run on the PEQ dump.

The first runs on the PEQ dump failed in 12 places. Each was traced to its cause:

| # | What failed | Cause | Where it was fixed |
|---|---|---|---|
| 1 | the download of the dump | `db.projecteq.net` (the address in upstream's `source-db-build.sh`) no longer resolves | workflow: `db.eqemu.dev` |
| 2 | the setup of all 15 coverage scenarios, of `full_flow`, of the soak and of `world/tests/client_flow.rs` | their table lists name `account_alt_currency`, which upstream 1d9cb5c and the dump do not have | tests |
| 3 | every scenario on Linux | the test's free-port helper bound a blocking socket inside the async runtime, which panics on Unix only | tests |
| 4 | `#help help` count | the number of commands listed depends on `command_settings` | test expects the fixed part of the line |
| 5 | bazaar trader, merchant sale, barter and parcel scenarios | item 1425 is NO DROP in the dump; the server refuses it in all four places, as upstream does | tests make their scratch copy of the item tradeable |
| 6 | `#time 12 30` | upstream's `Strings::ZoneTime` prints "12:30 AM"; the test expected "PM" | test |
| 7 | bard songs 5 and 6 "not begun" (every run at first, then once more on GitHub after the first fix) | the bard died: two of its songs hurt every NPC in range, the level 70 bard kept the hit points of level 1, and the start zone of the dump has NPCs up to level 65. The zone drops a dead client on its death timer | test: full hit points, then the account flag `invulnerable` |
| 8 | second zone change of the zone reuse scenario | the dump sets `Zone:KillProcessOnDynamicShutdown` to true (upstream's default); the zone reads it at boot, over what the harness had set | tests set the rule in the scratch table |
| 9 | shared task invitation, in 3 of 5 runs | the task's explore area was the whole zone, so the task completed and locked itself within 5 s (`TaskSystem:PeriodicCheckTimer`), before or after the invitation | test: the area begins 8 units from the start point |
| 10 | no failure, but "queued save ... failed 5 times and is lost" for every character in every scenario | the harness copied none of `character_buffs`, `character_tribute`, `character_pet_info`, `timers`, `faction_values` and others the zone writes on a save | 39 empty tables added to the harness |
| 11 | the setup of the soak | its list names three more tables that upstream and the dump do not have | soak copies them only where the database has them |
| 12 | soak combat step: a skeleton with 4 hit points "did not die in 20s" (on GitHub, and in 1 of 6 local runs) | two causes. The soak places its NPCs within 30 units of the zone's origin and in the dump the character starts 680 units away, so it walked for most of the 20 s. And a new level 1 character swings about five times in 20 s, misses about half and hits for 1 to 4 | soak starts its characters at the origin with weapon skills of 100 (15 fights measured after: 0 failed, the longest 7.5 s) |

All 12 were assumptions of the tests about the owner's database or machine. None was a defect of the
server in what the scenarios check.

Found on the way, in the server (both fixed later in `837797b5`):

- `crates/world/src/dbchar.rs`: the table list of a hard character delete has `character_aa_disabled`,
  `character_dynamic_aa_timers` and `character_pet_command_states`. Upstream's
  `DatabaseSchema::GetCharacterTables` (54 tables) has none of the three and the dump has no such tables:
  on a database made from the dump each hard delete logs three failed queries (the delete itself goes
  through). The soak test lists them too and passes on the owner's database, so the owner's database has
  at least these 4 tables that the reference does not. Which C++ revision they come from is open.
- `crates/world/src/dbchar.rs`: `account_alt_currency` and `set_account_alt_currency` have no caller and
  name a table upstream does not have.

What a green Acceptance run does not show:

- The harness gives the servers 18 tables copied whole, the start zone's spawns and the items the
  scenarios name. The other tables are empty copies (109 in the coverage harness): the scenarios run
  without faction data, without the PEQ AA tables (one scenario inserts 3 AAs of its own), without traps
  and global loot.
- At the end of a scenario the test closes its database pool while the zone still runs, and the zone's
  last saves fail ("Pool was disconnected"): 30 such "is lost" lines in one run of the 15 coverage
  scenarios. They come after the checks of the scenario.
- The soak's memory samples are taken on Windows only; on Linux every sample reads 0.
- The two soak steps do not run in the Windows job. On GitHub's Windows runner the one-bot soak ended
  with 0 loops and the finding "bot task still running 90s after the end of the run", and the test
  process did not exit (run 47118830661, stopped by hand after 18 minutes). The 16 scenarios passed in
  that same job. The cause is not known; the login server writing to an unread stderr pipe was checked
  and ruled out (it writes nothing there). The soak is the one test that starts the login server as a
  separate program.
- Limits A2, A3 and A4 above are unchanged.

## 8. Order of work

1. Scope is decided (section 2). Start the defect log with the specific things you have hit in game.
2. Get the existing bot scenarios running in CI with a database (section 7, step 1). Done for 18 of the
   24 test functions on Linux x64 and arm64 and for 16 on Windows x64 (section 7.1); open: the soak on
   the Windows runner.
3. Build the ledger tool. Done 2026-12-03 (`crates/eq-ledger`, `docs/ledger/`, section 3): 13
   inventories, 22,735 rows, the three that were "not counted" included, and the check in CI. Open:
   the states above `present`, and the four inventories listed under "Not in the ledger yet".
4. Close `missing` rows, largest inventories first. Started 2026-12-03: Lua `Packet`, the 546 `Opcode`
   constants, `Client:QueuePacket` and EVENT_UNHANDLED_OPCODE (Lua API missing 1,580 to 1,007, quest
   events 38 to 37), with a bot scenario. Then the automatic database updates (S7): the 299 entries,
   the code that applies them with its backup, world's `database:updates` and zone's refusal to boot
   while updates are pending (database updates missing 299 to 0), tested on the PEQ database in the
   Acceptance workflow. The current counts are in `docs/ledger/README.md`.
5. Raise evidence: one bot scenario per ledger row with a stored C++ result (section 7, steps 2 and 3),
   and oracle vectors for the calculations without them (G3).
   What upstream gives for the 236 zone client opcodes no bot sends is in the note of each row of
   `docs/ledger/zone-client-opcodes.tsv`, counted in the README: 208 have a RoF2 number (the other 28
   cannot come from a RoF2 client and need no bot scenario), and of the 208 the upstream handler of 144
   tests the packet's size and that of 46 reads nothing. That is enough to send each well-formed; whether
   the server's answer is right still needs the C++ result to compare with (`crates/eq-bot/tests/diff_cpp.rs`,
   which needs built C++ servers: none in CI yet).
6. Content sweeps (G5) and the rule ledger (G6).
7. Record real-client sessions and commit the real-client script (section 7, steps 4 and 5); the operator
   checklist (G10); soak (G9).
8. Sign-off: all gates pass on one commit, recorded with that commit's hash.

## 9. Limits of this draft

- The ledger's `present` for a spell effect id depends on six source forms the scan knows; 151 ids
  read as missing, and each is either not handled or handled in a form the scan does not know. Five
  were checked by hand (14, 68, 148, 149, 202): none has code in `crates/zone`.
- The ledger's function inventory finds names, not ports: 5,284 in-scope functions are not cited in
  any Rust file, and that number says how many are left to look at, not how many are missing.
- The "present" counts are name matches. A handler can exist and be a stub: nine GM commands counted as
  present still answer "not ported yet" for some of their sub commands (`#ai`, `#corpse`, `#grid`,
  `#guild`, `#movement`, `#npcedit`, `#npcloot`, `#resetaa`, `#task`).
- The differential harness needs a C++ build of 1d9cb5c and a PEQ database. The PEQ dump is now loaded
  in the Acceptance workflow (section 7.1); a C++ build is not available there or in the cloud container
  this draft was written in, so nothing here was re-run against the C++.
- Windows CI on `main` failed from 99d5702 (a stack overflow in the `rust-zone` tests) until 7173d88
  fixed it; the CI run of 6e515cb passed (2026-12-03).
