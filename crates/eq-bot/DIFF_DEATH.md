# DIFF_DEATH: death, experience, faction and quest hand-ins, C++ against Rust

`tests/diff_death/` (in the `diff_cpp` test binary) plays scripted bot sessions on the vanilla C++ zone (upstream 1d9cb5c,
Lua on, Perl off) and then on the Rust zone, in the same scratch copy of the PEQ database, and compares what the bots
receive in **windows**: the packets one event brought (a kill, a death, a hand-in, a cast), plus a few database rows
read at the end of the event (`notes`). A window is SAME when every kind of packet agrees in count and, after the masks,
in body.

## How to run

```
EQBOT_DEATH=1 cargo test -p eq-bot --test diff_cpp diff_death_ -- --nocapture --test-threads 1
```

with the variables of the other `diff_cpp` scenarios (`EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN`, `EQBOT_CPP_SRC`). Without
`EQBOT_DEATH=1` the tests return at once (eight scenarios of a few minutes each; the workflow runs them in their own step
of the differential job). The output has one `WINRESULT` line per window (`SAME`/`DIFF`, the packets of both sides),
`WINDETAIL` / `WINHEX` lines for the packets of a DIFF window, `WINSUM` (counts), `DBDIFF` (rows of the final database
compare) and `STEPFAIL` (a step that did not finish). The test fails on a DIFF window that is not in `KNOWN`
(`diff_death/mod.rs`) and on a database difference that is not masked.

The NPCs are rows of the scenario's own (`Dkiller`, `Dxp*`, `Dfa*`, ...) put into the scratch database, so both stacks fight
the same thing; the faction scenario uses real PEQ faction ids, the hand-in scenario real PEQ NPCs and quests.

## Scenarios

| kind | test | what it plays | windows | SAME / DIFF |
|---|---|---|---|---|
| `dxp` | `diff_death_experience_of_a_kill_at_every_level_gap` | a level 30 warrior kills NPCs of levels 5, 13, 20, 24, 27, 30, 33, 36, 42, 50 (green to red cons) | one per kill: `OP_ExpUpdate`, the message, level updates, the group/rest state | 10 / 0 |
| `dgroup` | `diff_death_experience_of_a_group_and_a_raid` | the same kill solo with a bystander, in a group of two, in a raid of two | the three kills | 3 / 0 |
| `ddeath` | `diff_death_experience_loss_and_the_corpse` | a level 30 warrior with coin, worn and carried items (tradeable and no-drop) is killed by a level 50 NPC and answers the hover window with the bind point | the death (exp loss, `OP_Death`, the item removals, the corpse row and its items) and the respawn (bind transfer, zone-in extras are not compared) | 2 / 0 |
| `drez` | `diff_death_resurrection_by_spell` | the same death, a level 70 cleric casts Resurrection (spell 392, memorised, a real cast that is repeated after a fizzle) on the corpse; the player accepts | the offer (`OP_RezzRequest`, the two `OP_Action`), the accept (buff, experience given back, the zone change to the corpse) | 4 / 0 |
| `dfaction` | `diff_death_faction_hits_and_cons` | the player (standings seeded across the con bands) considers 10 NPCs of real PEQ factions, kills them, considers 10 others of the same factions | 10 considers before, 10 kills (messages and the `faction_values` rows), 10 considers after | 30 / 0 |
| `dhandin` | `diff_death_quest_hand_ins` | the PEQ scripts `Baxok_Curhunter.lua` (hail, a hand-in that gives money, exp and faction) and `Kimble_Nogflop.lua` (a flask for a reward, friendly and scowling) and a probe script `Dprobe.lua` that prints the return values of the quest API calls it makes | hails, a good hand-in, a hand-in with the wrong item, the probe hail and the probe hand-in | 7 / 1 (see Open) |
| `dcorpse` | `diff_death_corpse_drag_and_consent` | a second player drags a corpse without consent, is consented, drags, drops | the four steps | 4 / 0 |
| `dxpaa` | `diff_death_aa_experience_from_kills` | a level 60 with 40 % of the experience going to AAs kills NPCs of levels 52, 57, 60, 64 | one per kill (`OP_ExpUpdate` with the AA part) | 4 / 0 |

Perl hand-ins cannot be compared: the Rust zone has no Perl (`crates/zone/README.md`) and the C++ oracle is built with Perl
off, so only the Lua quests of the PEQ repository (`projecteqquests` 55d85a0, `quests/global/script_init.lua`, the whole
`lua_modules/`) run, on both sides.

## Masks

Everything in `zone_rx` of `diff_death/mod.rs` (a window only holds the packets the bot received from its zone):

- `OP_ClientUpdate`, `OP_SpawnAppearance`, `OP_TimeOfDay`, `OP_Weather`, `OP_ZoneEntry`, `OP_MobHealth`, `OP_Animation`,
  `OP_Stamina`, aggro meter, mana/endurance updates, `OP_XTargetResponse`: movement, clocks and regeneration, timing.
- `OP_Damage`, `OP_HPUpdate`, `OP_TargetHoTT`, `OP_PlayerStateAdd/Remove`, `OP_Stun`: how many swings a kill took (RNG).
- `OP_SkillUpdate`: a skill-up roll. The DB rows `character_skills[*].value` likewise.
- `OP_RestState` after the first pair of a window: another swing before auto attack went off (timing).
- the `[CombatRecord]` `OP_SpecialMesg`: the C++ database's log settings, not behaviour.
- `OP_Death` bytes 20..28 (bind zone, damage): the C++ `bindzoneid` varies per run, the damage is a roll.
- `character_corpses[*].eye_color_1`: uninitialised memory in the C++ corpse (253, 28, 0, 127, 156 seen).
- a window named "respawn..." compares only the death's own ops (`RESPAWN_OPS`), the one named "the player accepts"
  `ACCEPT_OPS`: the zone-in after them (profile, doors, `OP_AltCurrency`, `OP_ChangeSize`, the Rust-only
  `OP_DzExpeditionInfo`/`OP_DzMemberList`) belongs to the zoning scenarios.
- the final database compare uses the harness list `KNOWN_DB_DIFFS` (timers, saved position, current hit points) except for
  `character_data[0].exp`, which is what these scenarios measure.

## Divergences found and fixed

Each fix cites the C++ in a comment and has a unit test in `crates/zone`.

| divergence | fix | test |
|---|---|---|
| `Client::SetEXP` runs `SetLevel` before it stores the new experience: the `OP_LevelUpdate` of a level gained carries the experience *before* the gain (as a wrapped uint32), Rust stored first (exp.cpp:823/848) | `death.rs` `finish_set_exp`, `gmcmd_cmds.rs` `client_set_exp` (async now) | `death::tests::the_level_update_of_a_level_gained_is_made_from_the_experience_before_the_gain` |
| a level change by experience does `DoTributeUpdate` (the tribute packets), exp.cpp:989 | `vitals.rs` `client_exp_changed` | `vitals_tests::a_level_gained_by_experience_reaches_the_scripts_the_guild_and_world` |
| the first hate-list entry raises the combat indicator (`OP_RestState` 1, `IncrementAggroCount`) and the death of the NPC lowers it again; `NPC::Death` does `SetID(0)` so the destructor sends an extra `OP_DeleteSpawn` of id 0 (attack.cpp:2859, mob.cpp:556) | `death.rs` `npc_death`, `client_melee_death` (`sync_aggro`) | `a_one_hit_kill_raises_and_lowers_the_combat_indicator_and_sends_the_id_zero_delete`, `client_death_stops_combat_and_sends_bind_transfer` |
| a death moves every possession to the corpse with one `OP_MoveItem` (slot to 0xFFFFFFFF) each, bag contents first (`Corpse::MoveItemToCorpse`) | `player_corpse.rs` `make_player_corpse` | `a_corpse_takes_the_items_from_the_client_with_a_move_to_nowhere_each` |
| `OPMoveCoin` into the give window sends no `OP_MoneyUpdate` (client_process.cpp:1609) | `trade.rs` `handle_move_coin` | `moving_coin_into_an_npcs_give_window_sends_no_money_update` |
| `Corpse::CompleteResurrection` ends with `Save()` with the experience at 0 (corpse.cpp:2036): the row of a rezzed corpse shows `exp 0` | `player_corpse.rs` (`save_now`) | `a_completed_resurrection_has_the_corpse_saved_with_no_experience_left` |
| `Mob::GMMove(x, y, z)` turns the mob to heading 0.01: a summoned or dragged corpse | `player_corpse.rs` `gm_move_corpse_to` | `a_corpse_that_is_summoned_or_dragged_turns_to_heading_point_zero_one` |
| a spell cast at a corpse: `SpellOnTarget` sends the cast action and then the success action, and since a corpse has no close mobs (`EntityList::ScanCloseMobs` scans clients, NPCs, bots) the caster alone receives them | `spell_effects.rs` `land_spell_full`, `send_spell_action`, `send_spell_success_action` | `spell_corpse::tests::a_rez_spell_cast_at_a_corpse_sends_the_cast_and_the_success_action`, `the_action_of_a_rez_goes_to_the_caster_alone` |
| `Client::QuestReward` puts its items in with `SummonItemIntoInventory`: no lore check (`PutItemInInventoryWithStacking`, inventory.cpp:4673), the charges as given (-1 stays -1); Rust used `SummonItem` and refused a lore duplicate | `inventory.rs` `summon_item_into_inventory` (also for `Client:SummonItemIntoInventory` of Lua), `eq-quest-lua` `QuestReward` | `inventory::tests::summon_into_inventory_puts_a_second_lore_item_in_with_the_charges_as_given`, `eq-quest-lua` `quest_reward_table_items_and_faction` |
| `Client::QuestReward` adds its coin with `update_client` false (client.cpp:9023): the reward window carries it; Rust also sent an `OP_MoneyUpdate` | `eq-quest-lua` `QuestReward` | `eq-quest-lua` `trade_table_has_items_and_coin` |

## Open

- **Hand-in read-after-write** (`dhandin`, "a flask and 5 platinum to the probe", the one DIFF window): the Rust quest
  engine runs on its own thread and the zone applies the calls (`AddEXP`, `AddMoneyToPP`, `SummonItem`, `QuestReward`) when
  the script returns; the C++ acts at once. A script that reads `GetEXP`, `GetCarriedMoney` or `CountItem` right after such
  a call sees the old value in Rust (`exp=nil/25000051` against `25000178`), and the probe's own `Say` is queued before the
  effects of the calls above it. The return values (nil), the faction lines and the final experience, money, faction and
  inventory rows agree. Listed in `KNOWN` so the
  test passes; a change of the engine's execution model is out of this branch's reach.
- **Summon Corpse by spell** (a `dsummon` scenario was written and dropped): the harness's necromancer casting spell 3
  at itself gets no `OP_BeginCast` at all from the C++ zone, the Rust zone begins the cast and interrupts it (string 439).
  The cause on the C++ side was not found; the Rust effect is covered by `spell_corpse::tests::summon_corpse_moves_the_corpse`.
  Explained by `DIFF_ZONING.md` (`zcorpse`): a death forgets the memorized spells on both stacks (the gem was empty, so the C++ zone had nothing to cast;
  the Rust zone had forgotten it in memory only and begun the cast: fixed), and the spell needs its reagent, a Jade Inlaid Coffin.
- **Respawn from hover**: C++ saves `character_data.cur_hp` as -100 (4294967196) at the respawn and the next zone-in of a
  warrior shows the berserker frenzy message (string 1027) to itself and bystanders; Rust saves the maximum. Cause: the
  C++ `Death` -> `Save` timing; `DIFF.md` already masks the profile's `cur_hp`. Not changed. Traced in `DIFF_ZONING.md` (Open): `RestoreHealth` is a no-op
  for a client that is still `dead` (client.cpp:1824), which `HandleRespawnFromHover` has not cleared yet.
- **Zone-in extras** (`OP_AltCurrency`, `OP_ChangeSize`, Rust-only `OP_DzExpeditionInfo`/`OP_DzMemberList`, door order) are
  the zoning scenarios' and not compared here.
- **Perl hand-ins** are not compared (see above).
- The group and raid scenarios use two members only; a split among six or more is not played.
- The rez scenario checks the 90 % spell; the percent of experience given back by other rez spells and the GM `#rez` are
  not played.
- **Tribute on other level changes** (parity review): `Client::SetLevel` calls `DoTributeUpdate` for every caller; Rust
  does it only for a level change by experience, so `#set level`, `#level` and the quests' `SetLevel` still send no
  `OP_TributeUpdate`/`OP_TributeTimer`.
- **`client_set_exp`** (quest `AddEXP`, `#set exp`) lacks the max-level clamp of exp.cpp:832-838 that `finish_set_exp`
  has (older than this branch).
- **Corpse items on the cursor**: `make_player_corpse` sends `OP_MoveItem` for every removed slot; C++
  `DeleteItemInInventory` sends `OP_DeleteItem`/`OP_DeleteCharge` instead when another item queued on the cursor is
  still in the slot afterwards. A death with two or more cursor items is not played.
- The unit test `the_action_of_a_rez_goes_to_the_caster_alone` also counts `OP_Damage` (the empty damage line of the
  success sequence is not sent for a corpse, spells.cpp:4698), but passes without that guard too, so it is not a proof
  of it.
