# Porting status: EQEmu to Rust

What is ported, what is not, and the limits of what is. Updated as each piece lands.
Upstream reference: EQEmu main (2026-11-17). The local server is built from
`C:\eqdev\NMS-Release\Release-NMS-Server`, which differs from upstream (items, spells, servertalk).

## Not ported yet

| Component | C++ size | State |
|---|---|---|
| world | 23k lines | Next. Needs the RoF2 packet layer and the database layer. |
| zone (the game) | 350k lines | Not started, except its geometry (`crates/eq-map`, below). Includes the Perl (30k) and Lua (41k) quest engines. |
| Perl quest engine | 30k lines + 4,106 quest files | No good Rust embedding: Perl quests need converting to Lua, or a C bridge. |
| Lua quest engine | 41k lines + 3,997 quest files | Not started; `mlua` with LuaJIT is the planned route. |
| RoF2 packet layer (`common/patches/rof2.cpp`) | about 6k of 68k patch lines | In progress (`C:\eqdev\rust-rof2`). |
| Other client versions (Titanium, SoF, SoD, UF, RoF, Larion patches) | rest of the 68k | Not planned: RoF2 only. The loginserver still accepts Titanium and Larion logins. |
| Database tables missing from the local schema | 41 C++ headers | Not generated: 26 `bot_*`, 12 `merc_*`, 3 `account_character_set*` (not in `peq`); `launcher` has no integer key (the C++ skips it too). The other 223 are ported (`crates/eq-db-repos`). |
| Hand-written repository extensions | 71 files, 235 methods | 9 files / 29 methods ported (the tables the ports use); 62 files / about 206 methods remain. |
| EQEmu log system (`logsys_categories`, file logs, log reload) | - | Not ported anywhere: every Rust program logs to stdout. |
| Discord webhooks + player event formatter | 1,374 lines | Not ported (queryserv, ucs). |
| `utils/` (map tools, scripts, combat sim) | 28k lines | Not planned. |
| Spire / web admin integration | - | Not checked. |
| Linux / macOS | - | Not built or tested: developed on Windows x64; `eqlaunch` and `shared_memory` use Windows APIs (process launch, named mutexes, mapped files). CI runs on Windows only. |

## Ported: limits and differences

### loginserver (`crates/loginserver`) - live tested 2026-11-29 (RoF2 login to world)
- Not ported: LSPX / external loginserver (its web route always answers "Credentials invalid!"),
  the command-handler CLI (account management), legacy servertalk worlds, writing default opcode
  files when one is missing (refuses to start instead).
- Token login: fails like the C++ (the C++ never implemented it).
- Kept C++ bug: after an old password hash is upgraded, the account is saved again with the old hash.
- Fixed vs C++: the healthcheck works (the C++ one never connects); malformed packets are dropped
  instead of read past the end.
- Not live-tested: Titanium login, account auto-creation, password-hash upgrade, web API.
- Least certain: nothing left after the RoF2 live test; Titanium/Larion byte layouts unverified.

### ucs (`crates/ucs`) - live tested 2026-11-29 (chat login, channel join and message)
- Not ported: Discord (`ServerOP_PlayerEvent`, `ServerOP_DiscordWebhookMessage` logged and dropped);
  log settings / "reload logs" does nothing.
- Kept C++ bugs: `setmessagestatus` does not check mail ownership (any client can mark or delete any
  mail id); a password on a temporary channel saves it to `chatchannels`; mail notifications need the
  exact name capitalisation.
- Fixed vs C++: values are bound as SQL parameters; overlong inputs are truncated or ignored.
- Config: `files.mail_opcodes` is empty locally, so it reads `assets/opcodes/mail_opcodes.conf`.
- Not live-tested: mail; item-link conversion for older clients; packet loss; non-ASCII text.

### queryserv (`crates/queryserv`) - live tested 2026-11-29 (GM command, zoning, speech rows)
- Not ported: Discord webhooks, `logsys_categories` sync, file logging, old-protocol world detection
  on the zone port, the database ping timer.
- Kept C++ quirk: a trade/loot event that omits empty augment slots stops parsing there (detail rows
  mostly zero after the first missing field).
- Fixed vs C++: LFGuild name/comment escaped (C++ is injectable); expired LFGuild entries are removed
  (C++ only removes them when the DELETE fails); frames over 16 MiB drop the connection.
- Not live-tested: ETL detail rows (loot, trade, merchant, hand-in), LFGuild replies in zone,
  non-ASCII text (mysql_async is utf8mb4).

### eqlaunch (`crates/tools`) - live tested 2026-11-29 (started the 5 dynamic zones)
- Not ported: database log settings, file logging.
- Fixed vs C++: no call into a deleted zone object when a process dies; 16 MB frame cap; the zone log
  is opened with normal buffering.
- Not live-tested: restarting a crashed zone, stop/restart from world.

### shared_memory (`crates/tools`) - live tested 2026-11-29 (byte-identical items and spells)
- Layouts come from `C:\eqdev\server\zone.pdb` (MSVC x64). Changing `item_data.h` or `spdat.h` and
  rebuilding zone means regenerating `layout.rs` (`tools/pdbdump`, `tools/genlayout.py`).
- Not ported: the UPDATE that blanks `hotfix_name` when it equals `hotfix_` (logged only); content
  flags / expansion loading (only affects a log line); C++ float-parser edge cases (hex floats,
  underflow) that do not occur in the data.
- Out-of-range writes are skipped instead of corrupting memory.
- Extra flag: `--shared-dir=PATH`.

### database layer (`crates/eq-db-repos`, generator `crates/eqdb-gen`)
- 223 tables generated from the live schema with the C++ generator's type rules and full method set
  (FindOne, GetWhere, InsertOne/Many, UpdateOne, DeleteOne/Where, Count, ReplaceOne/Many, ...).
  Regenerate from the workspace root: `cargo run -p eqdb-gen`.
- Differences: methods return `Result`; FindOne/DeleteOne take the key's own type; writes bind values
  (`Stmt::to_cpp_text()` gives the C++ text); InsertMany/ReplaceMany split above 65,535 values;
  reserved-word columns (`from`, `to`, `mod`) are quoted (the C++ SQL for `mail` and
  `faction_list_mod` is a syntax error); 4 extension methods escaped that the C++ pastes raw.
- Kept C++ behavior: the key is the first integer primary-key column (`rule_values` UpdateOne/DeleteOne
  act on the whole ruleset); InsertOne returns 0 for tables without auto-increment; insert id cut to
  32 bits; `decimal` is f32; datetime as UNIX time (NULL = -1).
- 6 C++ headers are out of date with the live schema (account, character_data, character_pet_name,
  player_event_npc_handin_entries, sharedbank, spell_buckets): the Rust follows the live schema.
- Uncertain: charset is latin1 (the C++ client library default, not observed live), set through
  mysql_async `setup` so pooled connections keep it; floats are bound exactly where the C++ writes 6
  decimals; zero bytes and blobs stored exactly (the C++ writes `x00` and does not escape blobs);
  `bit`, `set`, unsigned `double` mappings untested (not in the schema).
- `bugs` and `login_server_admins` cannot be inserted with default values (the C++ fails the same way).
- The existing ports (loginserver, ucs, queryserv, tools) still use their own hand-written SQL; switching
  them to this layer is not done.

### zone geometry (`crates/eq-map`) - library, not yet used by a zone; oracle-tested 2026-11-29
Ported from NMS-Release `origin/main` (ed00ac1; same logic as upstream EQEmu main, which only
differs in headers/includes and two log lines):
- `zone/map.cpp` + `raycast_mesh.cpp`: `.map` V1 (raw faces) and V2 (zlib: terrain tiles,
  models, placeables, placeable groups), the AABB raycast tree, FindBestZ, FindClosestZ,
  FindCeiling, FindGround, LineIntersectsZone, LineIntersectsZoneNoZLeaps, CheckLoS,
  DoCollisionCheck, and `Mob::CheckLosFN(pos, size, pos, size)` (`check_los_fn`). The zone
  globals Map reads (`newzone_data.underworld`, `max_z`, `RuleI(Map, FindBestZHeightAdjust)`) are
  `Map::limits`. There is no `IsUnderworld` in the public zone source; the underworld rule lives
  in FindBestZ/FindGround.
- `water_map*.cpp` + `oriented_bounding_box.cpp`: `.wtr` V1 (BSP) and V2 (boxes, with glm's mat4
  multiply/inverse evaluation order); ReturnRegionType, InWater, InVWater, InLava, InLiquid (the
  V1/V2 difference kept), InPvP, InZoneLine.
- `pathfinder_*.cpp`: navmesh (`.nav` V2 loader, FindRoute, FindPath with every
  PathfinderOptions field and the smoothing/step loop, GetRandomLocation with the caller's
  random source), null, `IPathfinder::Load` fallback, and the waypoint pathfinder.
- `position.cpp`: every helper (distances, boxes, cylinders, headings, IsWithinCircularArc,
  IsWithinSquare, to_string).
- recastnavigation Detour (zlib licence, the `submodules/recastnavigation` EQEmu builds, 32-bit
  refs): **a Rust port**, not a binding - dtNavMesh (init, addTile with all link building),
  dtNavMeshQuery (findNearestPoly, findPath, findStraightPath, closestPointOnPoly(Boundary),
  getPolyHeight, findRandomPointAroundCircle), dtNodePool/dtNodeQueue, DetourCommon. Node slots
  are reused between queries like the C++, so query order matters as it does there.
- Not ported: USE_MAP_MMFS (`.mmf` cache, off by default, no files exist); `#path` debug commands
  (ShowPath/ShowNodes/NodeInfo spawn NPCs); Detour raycast, sliced pathfinding, tile removal/state,
  crowd, tile cache, the Recast builder.
- **Oracle**: `crates/eq-map/oracle/` (`oracle.cpp`, shim headers, `build.sh`) compiles the public
  sources above with MSVC x64 (`/O2 /fp:precise`, the EQEmu GLM defines) plus Detour and zlib-ng,
  loads 33 zones from the local `maps/` folder and writes the vectors in `tests/vectors/`
  (gzip, 5 MB, reproducible byte for byte). Zones: V1 `warrens2`, `sky`, `frogequip`, `vequip`,
  `firiona_lit` (empty); cities `qeynos2 halas akanon cabeast felwithea poknowledge`; outdoor
  `commons nro lavastorm gfaydark`; dungeons `befallen blackburrow crushbone cazicthule soldungb
  unrest`; water-heavy `kedge cauldron lakerathe timorous oot cobaltscar`; V2 water `anguish arena
  bazaar buriedsea tutorialb`; `legacy/lavastorm` (V1 water). Every third zone sets an underworld
  and max_z. Vectors: mesh hash 33, FindBestZ 13200, FindClosestZ/FindCeiling/FindGround 3300
  each, LineIntersectsZone 5511, CheckLoS 5511, DoCollisionCheck 5478, NoZLeaps 1980, water loads
  33 + region queries 22400 (type + all six In* flags), navmesh loads 28, FindRoute 2800,
  FindPath 8400 (smooth/unsmoothed, step 10/25/100/random, random costs and offsets, flag sets),
  GetRandomLocation 2240, position.cpp 3000 x 28 results.
- **Float tolerance: none.** Every float matches bit for bit (positions, distances, normals, path
  nodes). This relies on the same `cosf`/`sinf`/`atan2f` as the MSVC build (Rust calls the same
  UCRT functions on Windows); on another libm, V2 placeable rotation and water box matrices could
  differ in the last bit. Not checked: the oracle runs on Windows only.
- Kept C++ behaviour: FindBestZ changes the caller's `start.z`; FindClosestZ etc. return the
  C++ values on misses; LineIntersectsZoneNoZLeaps re-tests the whole line (done once here, same
  answer); FindRoute never clears `stuck`; FindPath passes AREA|ALL crossings (AREA wins);
  findRandomPointAroundCircle tests the wrong status after getPolyHeight; the waypoint route reads
  the teleport flag from `p[v + 1]`; IsWithinCircularArc's unsigned negation and 32-bit overflow;
  map V2 terrain dedup treats -0 and +0 as one key (std::map).
- Fixed vs C++ (crashes, hangs, out-of-bounds reads on corrupt input or extreme queries):
  - every loader bounds-checks: truncated/corrupt `.map`, `.wtr`, `.nav`, `.path` give `Err`
    (fuzzed: truncations, byte flips, recompressed payload corruption, real and synthetic files);
    caps: inflated buffer 1 GiB, navmesh tiles 2^22, tile counts 2^24;
  - navmesh tiles are validated (poly/detail/BV/off-mesh indices, poly counts vs maxPolys,
    coordinates finite and under 1e7 - NaN costs make findPath loop forever); a ref layout where
    tile+poly bits exceed 32 is refused (the C++ wraps and builds overlapping refs);
  - FindPath's straight-path arrays really hold 2048 (the C++ declares 256 and passes 2048: a
    stack overrun on long paths; the oracle is built with the same fix);
  - FindPath's step loop ends a segment when the step no longer advances (step_size <= 0 or huge
    coordinates loop forever in the C++); NoZLeaps returns false when a step cannot move (|x| >
    32768 with the 0.001 minimum step, or NaN: endless loop in the C++);
  - water V1 child indices outside the tree, empty trees and cycles give NORMAL;
  - findNearestPoly failing (non-finite input) gives ref 0 (the C++ reads an uninitialised ref);
  - tile loops in queries are limited to where tiles exist (same tiles; a corrupt tile size made
    the C++ loop 2^64 times).
- Waypoint pathfinder: not in the zone build (missing from zone/CMakeLists.txt, and it never
  implements FindPath). Ported with boost's A* (4-ary heap, relax rules) and the rtree nearest as
  a linear scan (ties to the lowest index); not oracle-tested (no boost here, no `.path` files).
  Its FindPath = FindRoute, GetRandomLocation takes a [0,1) float instead of random.Int.
- Not tested live: nothing uses the crate yet.

### shared crates
- `eq-stream`: no XOR or compression encode passes (the loginserver and ucs use none; world/zone
  will need them).
- `eq-servertalk`: framing, handshake and hello only. No keepalives (none of the ported programs
  sent them). Each program keeps its own connection loop, config reader and database setup, because
  they differ.

## Upstream C++ bugs found while porting (worth reporting upstream)
- queryserv: LFGuild name/comment SQL injection.
- queryserv: expired LFGuild entries only removed when the DELETE fails.
- ucs: mail status changes do not check ownership.
- loginserver: password-hash upgrade is undone by a later save; the healthcheck never connects.
- eqlaunch: a dead zone process can call into a deleted zone object.
- zone: PathfinderNavmesh::FindPath passes 2048 as the size of 256-entry stack arrays (overrun on long paths); LineIntersectsZoneNoZLeaps can loop forever (|coord| > 32768); water V1 and Map V2 loaders trust every count/index in the file.
