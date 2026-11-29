# Porting status: EQEmu to Rust

What is ported, what is not, and the limits of what is. Updated as each piece lands.
Upstream reference: EQEmu main (2026-11-17). The local server is built from
`C:\eqdev\NMS-Release\Release-NMS-Server`, which differs from upstream (items, spells, servertalk).

## Not ported yet

| Component | C++ size | State |
|---|---|---|
| world | 23k lines | Next. Needs the RoF2 packet layer and the database layer. |
| zone (the game) | 350k lines | Not started; its game formulas are in `crates/eq-formulas` (see below). Includes the Perl (30k) and Lua (41k) quest engines. |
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

### shared crates
- `eq-stream`: no XOR or compression encode passes (the loginserver and ucs use none; world/zone
  will need them).
- `eq-servertalk`: framing, handshake and hello only. No keepalives (none of the ported programs
  sent them). Each program keeps its own connection loop, config reader and database setup, because
  they differ.

### eq-formulas (`crates/eq-formulas`) - zone game formulas, oracle-tested (not live: zone is not ported)
Ported from the NMS tree (`Release-NMS-Server`, origin/main ed00ac10), NMS changes included (multiclass
bitmask, Custom: rules, heroic STR/DEX scaling, AA veterancy). Pure functions over a `Mob` snapshot (the values
its getters return), a `Rules` table (`Rules::default()` = ruletypes.h; `Rules::set("Cat:Name", text)`) and an
injected `EqRandom` (`Random::Int`/`Real`; `Roll`, `Roll0` derived as in common/random.h).

**Ported (C++ names)**
- Combat: `Mob::compute_tohit`, `GetTotalToHit`, `compute_defense`, `GetTotalDefense`, `CheckHitChance`,
  `AvoidDamage` (riposte/block/parry/dodge/shield/2HB block), `GetACSoftcap`, `GetSoftcapReturns`,
  `GetClassRaceACBonus`, `ACSum`, `CalcRecommendedLevelBonus`, `GetBestMeleeSkill`, `offense`, `RollD20`,
  `MeleeMitigation`, `GetDamageTable`, `ApplyDamageTable`, `GetMobFixedOffenseSkill`, `GetMobFixedWeaponSkill`,
  `GetBaseCriticalHitChance`, `GetCriticalChanceBonus`, `GetCritDmgMod`, `GetCrippBlowChance`, `TryFinishingBlow`,
  `TryCriticalHit` (slay undead, crit, cleaving blow, deadly strike, crippling blow), `Client::CheckDoubleAttack`,
  `Client::CheckTripleAttack`, `Mob::CheckDoubleAttack`, `Mob::CheckDualWield`, `Client::CheckDualWield`,
  `Mob::GetHaste`, `Client::CalcHaste`, `HeroicSTRScale`, `HeroicDexScale`, `HasClass`, `GetClassesBits`,
  `IsWarriorClass`, `CanThisClass{DoubleAttack,Parry,Dodge,Riposte,Block}`.
- Spells: `CalcSpellEffectValue`, `CalcSpellEffectValue_formula` (all formulas), `CalcBuffDuration_formula`,
  `CalcBuffDuration`, `GetResist`, `ResistSpell` (incl. partial resists), `ResistPhysical`, `CalcResistChanceBonus`,
  `CalcFearResistChance`, `TrySpellEffectResist`, `GetSpecializeSkillValue`, `GetExtraSpellAmt`, `GetActSpellCost`,
  `GetActSpellDuration`, `GetActSpellCasttime`, `GetActSpellRange`; spdat predicates `IsValidSpell`,
  `IsEffectInSpell`, `IsBlankSpellEffect`, `IsInstrumentModifierAppliedToSpellEffect`, `IsPartialResistableSpell`,
  `IsDispelSpell`, `IsFearSpell`, `IsResurrectionSicknessSpell`, `IsHarmTouchSpell`, `IsLifetapSpell`,
  `IsDamageSpell`, `IsHarmonySpell`, `IsDiscipline`, `IsPureNukeSpell`, `IsBardInstrumentSkill`.
- Experience: `Client::GetEXPForLevel`, `CalcEXP`, `GetExperienceForKill`, `CalculateExp`,
  `CalculateNormalizedAAExp`, `CalculateStandardAAExp`, `GetRequiredAAExperience` (= `AA:ExpPerPoint`),
  `GetConLevelModifierPercent`, `ScaleAAXPBasedOnCurrentAATotal`, `Mob::GetLevelCon`,
  `Mob::IsWithinRewardLevelRange`, `Group::SplitExp`, `Raid::SplitExp` (returned as the AddEXP calls they make).
- Faction: `CalculateFaction`, `IsOfEqualRace`, `IsOfIndiffRace`, `ZoneDatabase::GetFactionData` (the mods
  lookup), `Mob::GetSpecialFactionCon`, `Client::GetFactionLevel` / `_GetFactionLevel` (NMS: best of all classes),
  `Client::UpdatePersonalFaction`, `Client::GetModCharacterFactionLevel`.
- Stats: `Client::GetMaxStat`, `GetMaxResist`, `GetMaxSTR`..`GetMaxCHA`, `CalcMaxHP`, `CalcBaseHP`, `_CalcBaseHP`,
  `Mob::GetClassLevelFactor`, `CalcMaxMana`, `CalcBaseMana`, `_CalcBaseMana`, `CalcMaxEndurance`,
  `CalcBaseEndurance`, `_CalcBaseEndurance` (NMS: best of all classes), `CalcAlcoholPhysicalEffect`,
  `CalcSTR`..`CalcCHA`, `Mob::IsIntelligenceCasterClass`, `IsWisdomCasterClass`, `Zone::GetBaseData`.

**Oracle.** `oracle/harness.cpp` is built with MSVC (the compiler the Windows server is built with) by
`oracle/build.sh <Release-NMS-Server tree>` (for example a `git archive origin/main` export of NMS-Release); it
regenerates `tests/vectors`. `oracle/extract.py` copies the 126 functions listed in `oracle/functions.txt` verbatim
out of that tree at build time (4,694 lines), so the C++ that runs is the real code. Approach, for every function:
the verbatim body compiled against stand-in classes (`oracle/standin.h`) whose getters return harness-set
fields; none is reimplemented in the harness. Real headers supply constants and types (skills.h, classes.h, spdat.h,
emu_constants.h, faction.h, features.h, ruletypes.h through its X-macros; the `focusType` enum is copied from
zone/common.h). Collaborators that are not formulas are inputs: `GetFocusEffect`/`CalcFocusEffect` (a value per
`focusType`), `IsDetrimentalSpell`, `BehindMob`, `TryAssassinate`, `CombatRange`, `FindBuff`, `GetCasterLevel`,
faction bonuses, `CheckAggro`, the zone exp and base_data tables, `GroupLeadershipAA*Enhancement`, the AA rank;
messages, skill-ups and database writes are no-ops (`avoid_damage` calls a `skill_up` callback where the C++ calls
`CheckIncreaseSkill`). The harness writes inputs, outputs and every `Random::Int`/`Real` draw to
`tests/vectors/*.txt`; `tests/oracle.rs` replays them and requires identical outputs and the same draw sequence
(ranges included). Vectors: combat 7,644 cases (18 functions), spells 3,920 (10), exp 3,920 (10), faction 3,136 (7),
stats 392 (each checks 17 outputs); 19,012 cases, plus every Rust rule default checked against ruletypes.h
(`rule_defaults.txt`). Rules are randomized per block of 50 cases. Floats compare bit-exact: no tolerance anywhere
(the Rust follows the C++ float/double operation order and conversions, e.g. `float *= 1.05` goes through double,
float to uint32 converts as MSVC does, through int64). `src/rules.rs` is generated by `oracle/gen_rules.py`.

**Kept C++ quirks**
- `Client::CheckDoubleAttack`: the Speed of the Knight table is read at `[i][2]`, the next row's rank id (rank 602
  subtracts 603). The last row reads past the table (undefined); Rust subtracts 0 there (not in the vectors).
- `Client::CheckTripleAttack` with `Combat:ClassicTripleAttack` reads an uninitialized chance unless the client is
  60+ with a Warrior/Ranger/Monk/Berserker primary class; Rust uses 0 (not in the vectors).
- `ResistSpell` with `Spells:EnableResistSoftCap` reads an uninitialized modifier for targets level 60 and below;
  Rust uses 0 (not in the vectors).
- `GetActSpellCost` reads `classes[(class % 17) - 1]`, before the array for class 0 and 17; Rust reads 0 (not in
  the vectors).
- `TryCriticalHit` (cleaving blow) adds `min_damage + scale`, not `min_damage * scale`, to the min damage.
- `TryFinishingBlow` only looks at the item level cap when the spell cap is not higher.
- `GetMobFixedWeaponSkill` (enhanced table) has no case for levels 40-44 (they get `330 + level - 66`).
- `_CalcBaseHP` (pre-SoD formula) uses the primary class's level factor for every class; `_CalcBaseMana` (SoD
  formula) reads the primary class's base_data row for every class.
- `RuleI(Casting, ResistFalloff)` is `Spells:ResistFalloff` (the C++ rule macros ignore the category).
- `GetEXPForLevel` converts float to uint32 like MSVC (wraps above 2^32 at very high levels).

**Fixed vs C++**: `CalcSpellEffectValue_formula` formula 138 divides by `GetMaxHP() / 2`, an integer divide by
zero when max HP is below 2; Rust returns 0 there.

**Not ported yet**
- Combat: the `Mob::Attack` / `DoAttack` / `CommonOutgoingHitSuccess` orchestration, `GetWeaponDamage` (items,
  bane, elemental), `GetWeaponDamageBonus`, `DoDamageCaps`, `ApplyMeleeDamageMods`, `GetMeleeDamageMod_SE`,
  `GetMeleeDmgPositionMod`, `TryPetCriticalHit` (callers must not pass a client/bot pet to `try_critical_hit`),
  `TryAssassinate`, `TryHeadShot`, special attacks (`GetBaseSkillDamage`, `DoSpecialAttackDamage`,
  `MonkSpecialAttack`, backstab `GetWeaponBackstabDamage` / `CalculateWeaponBackstab`, `DoArcheryAttackDmg`,
  `DoThrowingAttackDmg`, `GetRangeDistTargetSizeMod`), procs, NPC stat scaling (`npc_scale_manager`), hate.
- Spells: focus math (`CalcFocusEffect`, `CalcAAFocus`, `GetFocusEffect`), `GetActSpellDamage`, `GetActDoTDamage`,
  `GetActSpellHealing`, `GetActReflectedSpellDamage`, the `GetShared*` crit chances, `GetInstrumentMod`,
  `CheckFizzle`, `CheckStackConflict`, `IsBeneficialSpell` and the rest of spdat.cpp, buff tics.
- Experience: `AddEXP`/`SetEXP` (level-ups, AA points), `CalculateLeadershipExp` (vectors run with leadership exp
  off), `AddLevelBasedExp`, NMS item power (`GetBaseExpValueForKill`, `AddItemExperience`).
- Faction: `SetFactionLevel`/`SetFactionLevel2` (the hit list), `GetReverseFactionCon`, merchant reject messages.
- Stats: regen (`LevelRegen`, `CalcHPRegen`, `CalcManaRegen`, `CalcEnduranceRegen` and their caps), resists
  (`CalcMR`..`CalcCorrup`), `CalcATK`, `CalcItemATKCap`, `CalcCurrentWeight`, NPC/bot/merc stats, and bonuses.cpp
  (`CalcItemBonuses`, `ApplySpellsBonuses`, which fill `StatBonuses`).
- The Lua hooks (`LuaParser::CheckHitChance` and the like) are not called.

## Upstream C++ bugs found while porting (worth reporting upstream)
- queryserv: LFGuild name/comment SQL injection.
- queryserv: expired LFGuild entries only removed when the DELETE fails.
- ucs: mail status changes do not check ownership.
- loginserver: password-hash upgrade is undone by a later save; the healthcheck never connects.
- eqlaunch: a dead zone process can call into a deleted zone object.
- zone formulas: `CalcSpellEffectValue_formula` 138 divides by zero; `Client::CheckDoubleAttack` reads the Speed of the Knight table out of bounds; `CheckTripleAttack` (classic) and `ResistSpell` (soft cap) read uninitialized locals.
