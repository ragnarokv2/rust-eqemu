# Replacement plan: when is rust-eqemu a 100% replacement for the C++ server

Status: first draft, 2026-12-03. The reference is upstream EQEmu commit 1d9cb5c (the same commit
`PORTING_STATUS.md` uses). Every number below was counted on Rust `main` at b168ae1 with the method
named next to it. Where something was not counted, it says so.

## 1. What "100% replacement" means

The statement to prove is:

> A server operator can stop the C++ programs, start the Rust programs on the same database, quest
> folder, maps and config files, and no in-scope behaviour of upstream 1d9cb5c is missing or different,
> as seen by a RoF2 client, by the database and by the operator.

It is proved when every gate in section 5 passes. Each gate is a count that must reach zero or a list in
which every row is closed. Nothing in this plan is decided by impression.

## 2. Scope decisions that are open

"100% of the C++ version" depends on what counts. All rows were decided by the server owner on 2026-12-03.

| # | Item | Size upstream | State in Rust today | Decision |
|---|---|---|---|---|
| S1 | Bots | `bot*.cpp` and `bot_commands/`: 36,240 lines; 121 Lua registrations, 142 rules, 6 quest events, `#find bot` | not ported | **out of scope** (decided 2026-12-03) |
| S2 | Mercenaries | `merc*.cpp`: 5,982 lines; 8 client opcodes, 30 Lua registrations, 15 rules | not ported; one opcode (`OP_MercenaryTimerRequest`) has a handler | **out of scope** (decided 2026-12-03) |
| S3 | Perl quests | 30k lines of engine, 4,106 quest files in the reference quest set | no Perl engine; conversion of the quest files not counted | **Lua only** (decided 2026-12-03): no Perl engine, and every Perl quest is converted to Lua and runs |
| S4 | Client versions other than RoF2 | Titanium, SoF, SoD, UF, RoF patches | not ported | **RoF2 only** (decided 2026-12-03) |
| S5 | Developer tools (`utils/`) | program code outside `deprecated`: 24,694 lines (`EQExtractor2` 14,491 C#, `scripts` 5,643 in 24 Perl, Python and shell files, `TaskMaster` 3,682 C++, `doc_scripts` 355 Go, `raceconstantrename` 313 Go, `combat-sim` 115 JavaScript, `xmltojson` 95 Go). Data, not programs: `sql` (355 files), `patches` (8 opcode files), `defaults`, `mods` (3 Lua files). `deprecated`: 23,451 lines | none ported | **rewritten in Rust** (decided 2026-12-03). The data folders stay as files the Rust programs read. Out of scope (decided 2026-12-03): `deprecated`, and the five scripts that act on the C++ source tree (`build/linux-build.sh`, `build/source-db-build.sh`, `build/tag-version.pl`, `vcxproj_dependencies.py`, `opcode_handlers.py`, 3,184 lines), which leaves 21,510 lines to rewrite |
| S6 | Spire and Discord | Spire is a separate program; what it calls on the server is not counted. Discord: 1,374 lines | Spire: "not checked" in `PORTING_STATUS.md`. Discord: webhooks ported in UCS except the TRADE embed; the Discord log output has no sender registered | **in scope** (decided 2026-12-03) |
| S6b | Telnet console | `world/console.cpp`, 1,414 lines | ported (`crates/world/src/console.rs`); the code stays | **out of scope** (decided 2026-12-03): no gate depends on it. If the Spire inventory shows Spire needs it, that part comes back in under S6 |
| S7 | Automatic database updates | on start, C++ world compares the database version with its manifest (`database_update_manifest.h`, 300 entries; a custom manifest; a bot manifest, excluded with S1) and applies the missing schema changes | not ported: Rust world expects a database already at the 1d9cb5c schema | **in scope** (decided 2026-12-03): Rust world upgrades an older database itself |
| S8 | Which C++ version | upstream changes every week | the port follows commit 1d9cb5c of 2026-11-17 | **1d9cb5c (2026-11-17)** (decided 2026-12-03); later upstream commits are not part of "100%" |
| S9 | Operating systems | - | CI tests Windows x64 and Linux x64; the release build is Linux arm64, which is built and not tested; macOS never built | **cross-OS** (decided 2026-12-03): Windows x64, Linux x64 and Linux arm64, each with the full test run. macOS is out of scope |

What "out of scope" means for bots and mercenaries, so that the exclusion is itself testable: the Rust
server must behave as upstream does with `Bots:Enabled` and `Mercs:AllowMercs` both false, which are
the upstream defaults. A client that opens the mercenary window, or a quest that calls a bot method,
gets what the C++ server gives with those rules off. Those rows stay in the ledger as `excluded`.
Proposed, not decided: the server reports an error at start-up when the database sets either rule to true.

## 3. The ledger

One row per upstream unit, in a generated file, never edited by hand. Each row is in exactly one state:
`missing`, `present`, `tested`, `oracle`, `differential`, `live`, or `excluded` (with the decision from
section 2). Section 4 defines the states.

The inventories and where they stand today. "Present" here means only that a handler with that name
exists; it says nothing about whether it behaves like the C++.

| Inventory | Upstream | Present in Rust | How counted | Without a handler |
|---|---|---|---|---|
| Zone client opcodes | 323 (331 less 8 mercenary) | 318 | `ConnectedOpcodes`/`ConnectingOpcodes` in `zone/client_packet.cpp` against `OP_x =>` arms in `crates/zone/src` | `OP_ClientTimeStamp`, `OP_CrashDump`, `OP_DumpName`, `OP_Heartbeat`, `OP_OpenInventory` |
| World client opcodes | 20 | 13 | `case OP_` in `world/client.cpp` against arms in `crates/world/src` | `OP_ApproveWorld`, `OP_CrashDump`, `OP_LoginComplete`, `OP_LoginUnknown1`, `OP_LoginUnknown2`, `OP_WearChange`, `OP_WorldClientReady` |
| Server-to-server opcodes | 170 cases in `zone/worldserver.cpp`, 184 in `world/zoneserver.cpp`, 6 in `ucs/worldserver.cpp`, 3 in `queryserv/worldserver.cpp`, 4 in `world/launcher_link.cpp` | not counted | the Rust side uses numeric constants, so a name match is not possible | not known |
| GM commands | 164 `command_add` calls; 159 function names in `gmcmd_table.rs` | 138 | function names in the table against `"command_x" =>` arms | `advnpcspawn`, `appearanceeffects`, `augmentitem`, `bugs`, `copycharacter`, `devtools`, `door`, `editmassrespawn`, `evolvingitems`, `gearup`, `interrogateinv`, `invsnapshot`, `lootsim`, `npceditmass`, `object`, `parcels`, `profanity`, `randomfeatures`, `scale`, `spawneditmass`, `tune` |
| `#set` sub commands | 56 | 50 | `.fn =` entries in `gm_commands/set.cpp` against arms | `SetChecksum`, `SetHaste`, `SetHeroModel`, `SetName`, `SetTemporaryName`, `SetZoneData` |
| `#show` sub commands | 52 | 42 | same, `show.cpp` | `ShowAggro`, `ShowNPCGlobalLoot`, `ShowNPCType`, `ShowNetwork`, `ShowNetworkStats`, `ShowPEQZoneFlags`, `ShowProximity`, `ShowServerInfo`, `ShowZoneGlobalLoot`, `ShowZonePoints` |
| `#find` sub commands | 24 (25 less `FindBot`) | 24 | same, `find.cpp` | none |
| Quest events | 144 (150 less 6 bot events) | 140 | `event_codes.h` against `"event_x"` strings in `crates/eq-quest-lua` and `crates/zone` | `EVENT_SPELL_EFFECT_CLIENT`, `_NPC`, `_BUFF_TIC_CLIENT`, `_BUFF_TIC_NPC` (not found by that name; spell scripts may fire them under another) |
| Lua API | 2,553 `.def` registrations in 28 `lua_*.cpp` files (2,704 in 30 files less `lua_bot.cpp` and `lua_merc.cpp`); bot and mercenary methods registered on other classes are not separated yet | not counted | the Rust bindings register many methods from lists, so a text search undercounts | not known |
| Spell effect ids | 527 (`namespace SpellEffect` in `common/spdat.h`; upstream's own comments mark 462 "implemented") | not counted | `PORTING_STATUS.md` says about 280 of the 370 ids in use are not bound | not known per id |
| Rules | 842 (999 less 142 `Bots:` and 15 `Mercs:`) | 471 read by code | `RULE_*` in `common/ruletypes.h` against `rules.b/i/r/s("Cat:Name")` calls | 371 not read: Character 95, Spells 72, Combat 69, QueryServ 19, Zone 12, NPC 11, Cheat 11, others 82 |
| Upstream functions, zone | 7,576 definitions; 3,699 outside bots, mercenaries, Perl, Lua glue and GM commands | not counted | 1,257 distinct `Class::Method` names are cited in Rust doc comments, which is not a mapping | not known |
| Database tables | 250 | 249 | from `PORTING_STATUS.md` (`launcher` has no integer key) | `launcher` |
| Calls Spire makes to the server | not counted (needs the Spire source) | not counted | known not ported in world: the HTTP and websocket API (`zone/api_service.cpp`, 909 lines; `world/eqemu_api_world_data_service.cpp`, 280 lines), the world command line commands, automatic database updates. Ported: the telnet console with its `api` commands | not known |
| Perl quest files | 4,106 in the reference quest set | not counted | each needs a Lua file that loads and passes G5 | not known |
| Developer tools | 7 program folders, 21,510 lines after the exclusions of S5 | 0 counted (`crates/eqdb-gen` is the counterpart of `repository-generator.pl`; not compared) | one row per program | all |
| Database update entries | 300 in `database_update_manifest.h`, plus the custom manifest | 0 | each entry: its condition and its SQL, applied by Rust world | all |
| Statements in `PORTING_STATUS.md` | - | - | lines containing "not ported": 167; "not live-tested": 25 | each must become ledger rows |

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
| G1 Nothing missing | every ledger row is not `missing`, and every `excluded` row names a decision from section 2 | the ledger tool, in CI |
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
| A1 | The scenarios run nowhere automatically. Each skips itself without a database, and CI has none (`ci.yml`: "the database and server tests skip themselves"). They run only when someone starts them by hand on a machine with a PEQ database. | 0 of 24 run in CI; 29 source files hold tests that skip this way |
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

## 8. Order of work

1. Scope is decided (section 2). Start the defect log with the specific things you have hit in game.
2. Get the existing bot scenarios running in CI with a database (section 7, step 1).
2b. Build the ledger tool: it reads the upstream source tree and the Rust source and writes the ledger.
   It replaces the hand counts in section 3, counts the three inventories marked "not counted" (Lua API
   by loading the Rust Lua state and listing what is registered; spell effects per id; server-to-server
   opcodes by number), and adds the function-level inventory. CI fails when a count gets worse.
3. Close `missing` rows, largest inventories first.
4. Raise evidence: one bot scenario per ledger row with a stored C++ result (section 7, steps 2 and 3),
   and oracle vectors for the calculations without them (G3).
5. Content sweeps (G5) and the rule ledger (G6).
6. Record real-client sessions and commit the real-client script (section 7, steps 4 and 5); the operator
   checklist (G10); soak (G9).
7. Sign-off: all gates pass on one commit, recorded with that commit's hash.

## 9. Limits of this draft

- The "present" counts are name matches. A handler can exist and be a stub: nine GM commands counted as
  present still answer "not ported yet" for some of their sub commands (`#ai`, `#corpse`, `#grid`,
  `#guild`, `#movement`, `#npcedit`, `#npcloot`, `#resetaa`, `#task`).
- The differential harness needs a C++ build of 1d9cb5c and a PEQ database. Neither is available in the
  cloud container this draft was written in, so nothing here was re-run against the C++.
- Windows CI on `main` is failing at the time of writing (a stack overflow in the `rust-zone` tests since
  the Lua stat bonus commits), so G9 does not hold today.
