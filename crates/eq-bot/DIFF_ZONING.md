# DIFF_ZONING: zone lines, bind, teleport spells, death and respawn, camp, instances, C++ against Rust

`tests/diff_zoning/` (in the `diff_cpp` test binary) plays scripted bot sessions on the vanilla C++ zone (upstream 1d9cb5c,
Lua on, Perl off) and then on the Rust zone, in the same scratch copy of the PEQ database, and compares what the bot
receives in **windows**: the packets one action brought (a zone line crossed, a spell cast, a death answered, a camp), from
**world and from every zone the bot was in during it**, plus the rows of the database and the bot's own idea of where it is
when the window closed (`notes`). A window is SAME when every kind of packet agrees in count and, after the masks, in body.

Both stacks run **two zone processes** (the start zone and Qeynos, which the harness's zone line leads to, C++
`zone dynamic_eqbot` / `dynamic_eqbot2`, Rust two `rust_zone::Server` threads), so a scenario can cross from one to the other
and back, and the instance of an expedition boots on the second one.

## How to run

```
EQBOT_ZONING=1 cargo test -p eq-bot --test diff_cpp diff_zoning_ -- --nocapture --test-threads 1
```

with the variables of the other `diff_cpp` scenarios (`EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN`, `EQBOT_CPP_SRC`). Without
`EQBOT_ZONING=1` the tests return at once; the acceptance workflow runs them in their own step of the first differential job.
The output has one `WINRESULT` line per window (`SAME`/`DIFF`, the packets of both sides), `WINDIFF` (what differs) and `WINHEX`
(the first 160 bytes of the packets of a DIFF window), `WINSUM` (counts), `DBDIFF` (rows of the final database compare) and
`STEPFAIL` (a step that did not finish). The test fails on a DIFF window that is not in `KNOWN` (`diff_zoning/mod.rs`, empty)
and on a step that did not finish.

Knobs for developing a scenario: `EQBOT_RUST_ONLY=1` runs the Rust stack alone and prints its windows (`WINRUST`);
`EQBOT_KEEP=1` keeps the C++ temp folder (`zone.log`, `zone2.log`, `world.log`) and `EQBOT_CPP_LOG=24,90` (log category ids of
`logsys_categories`: 24 Spells, 90 Zoning) turns those categories on in the C++ zone's log.

## Scenarios

The player is a level 1 human warrior of the start zone unless the scenario seeds another one. The NPCs are rows of the scenario's
own (a harmless level 1 NPC in each zone; `Zkiller`, level 40, 3000 damage, for the deaths; a binder `Zbinder` with a Lua script);
the bind point is in the second zone for the scenarios that say so; zones stay loaded for the whole run (`Zone:AutoShutdownDelay`).

| kind | test | what it plays | windows | SAME / DIFF (final run) |
|---|---|---|---|---|
| `zline` | `diff_zoning_through_a_zone_line_and_back` | walk to the zone line on the start point and through it into Qeynos (world's answer, zone-in there); a line of chat; a zone request with no zone line to it; back through the line Qeynos has on its arrival point; a second line that keeps the character's coordinates (target 999999, heading 999) | 5 | 5 / 0 (first run 2 / 2) |
| `zrestrict` | `diff_zoning_a_zone_the_character_is_too_low_for` | the zone line leads to a zone that asks for level 70 | 1 | 1 / 0 |
| `zbind` | `diff_zoning_bind_affinity` | a cleric casts Bind Affinity (35) on itself; a binder NPC's Lua script casts the NPC's Bind Affinity (2049) at the player after a hail; Bind Affinity in a zone with `canbind` 0 | 3 | 3 / 0 (first run 2 / 1) |
| `zspell` | `diff_zoning_gate_succor_evacuate_translocate_teleport` | a level 70 cleric, bound in Qeynos, casts Gate (36), Succor: East (607), Evacuate: North (602), Translocate: Fay (1336, the confirmation answered), Teleport: East Commons (4176) between the two zones and a Teleport inside the zone (4177); the destinations of the spell rows are the two zones, casts shortened to 1.5 s | 6 | 6 / 0 (first run 0 / 6) |
| `zdeath` | `diff_zoning_death_and_respawn_at_the_bind_point` | killed by an NPC (hover window, `Character:RespawnFromHover`), the resurrection chosen when none is offered, an option the window does not have (the bind point, in the second zone) | 3 | 3 / 0 |
| `zhover` | `diff_zoning_the_hover_timer_runs_out` | the same death, nobody answers: the hover timer (8 s) sends the character to its bind point in the second zone | 2 | 2 / 0 |
| `zdeath0` | `diff_zoning_death_without_a_hover_window` | the death with `RespawnFromHover` off: the zone sends the character to its bind point in the second zone at once | 1 | 1 / 0 |
| `zcamp` | `diff_zoning_camp_and_log_in_at_the_saved_spot` | walk to a spot, `/camp` (the server's 29 s timer ends the session), log in again as the same character and zone in at the saved spot | 2 | 2 / 0 |
| `zinst` | `diff_zoning_expedition_instance` | a Lua `#` command makes an expedition whose instance is of the second zone, a second one moves the leader into it (`MovePCInstance`; world boots the instance on the second zone process), chat there, out through the zone line | 4 | 4 / 0 (first run 0 / 1: the Rust expedition failed for a missing table) |
| `zcorpse` | `diff_zoning_summon_corpse_and_drag_across_a_zone_line` | a level 70 necromancer is killed, answers the hover window with its bind point in the same zone, memorizes Summon Corpse again (a death forgets the gems), casts it on itself away from the corpse, drags the corpse (`/corpse`) and crosses a zone line with it | 5 | 5 / 0 (first run 0 / 4) |
| `zrez` | `diff_zoning_resurrection_from_another_zone` | the character is killed in the start zone and respawns at its bind point in Qeynos; a cleric that stayed in the start zone casts Resurrection (392) at the corpse; the offer reaches the character through world; it accepts and is sent to the corpse's zone | 3 | 3 / 0 (first run 1 / 2) |

Not played (and why):

- **Same-zone `ZonePlayerToBind`/Evacuate as a real client does it.** For a request to its own zone the bot moves itself (a real client
  does: `Client::ZonePC` sends `OP_RequestClientZoneChange` for the zone the client is in and sends nothing back) but a **same-zone
  respawn from the hover** and an **Evacuate / Succor to the safe point of the same zone** (the C++ sends a made-up zone id,
  `EvacToSafeCoords`) still make the bot zone out and in through world: what the real client does with those two is not known
  here, so only the packets of the zone's side are compared.
- **Translocate by another player** (the confirmation window of a second character) and the `TranslocateTimeLimit` rule.
- **Group teleports** (`Translocate: Group`, a group evacuate) and **Teleport Bind** (`SE_GateCastersBindpoint`).
- **Zone flags** (`flag_needed`, `zone_flags`) and **GM status** restrictions (a second zone row would be needed for each: the harness copies
  two zones); `zrestrict` plays the level check of `CanEnterZone` only.
- **Entering an instance without access** and an instance that expired under the character.
- **Perl** quests, **mercenaries and bots** zoning with their owner.

## Masks

In `diff_zoning/mod.rs` (with the harness's own list of `diff_cpp.rs`), each with its reason in the source:

- The window keeps what world and the zones **sent**; not kept: `OP_ClientUpdate`, `OP_TimeOfDay`, `OP_Weather`, `OP_MobHealth`, `OP_Animation`,
  `OP_Stamina`, the aggro meter, mana and endurance reports, `OP_XTargetResponse`, `OP_HPUpdate`, `OP_TargetHoTT`, the swings of a fight
  (`OP_Damage`, `OP_PlayerStateAdd/Remove`, `OP_RestState`, `OP_SkillUpdate`): movement, regeneration, rolls and timing.
- `OP_ChangeSize`: `EntityList::SendZoneAppearance` sends a size appearance for each mob whose size is not its base size, and an NPC row with size 0 gets
  the race's default height after the base size was taken (npc.cpp:149): every such NPC costs the zone-in one packet. The spawn packet carries the size
  anyway. Not ported (open).
- The doors of `OP_SpawnDoor` are compared one by one, as a set (the order is the standard library's).
- `OP_ZoneEntry` of the zone controller (hidden NPC: z -9999.875 upstream, -10000 here); the hit points of the player's own `OP_ZoneEntry` when it
  comes back from the hover (see Open, "Hover respawn in the same zone").
- `OP_SpecialMesg`: the process id in "PID (n) South Qeynos (1) (Instance ID: n)" at the zone-in of an instance.
- `zspell`, `zbind`, `zcorpse`: the skills block and the mana of `OP_PlayerProfile` (a cast can raise a casting skill; the regeneration tick is timing).
- `zdeath`, `zhover`, `zdeath0`, `zrez`: `OP_ManaChange` (the cast-stopped report that follows the mana timer; the cleric's fizzles and ticks).
- The NPC that killed the player (`Zkiller`): the heading and the hit point percent of its `OP_ZoneEntry` after the fight (timing and rolls).
- The light byte of a player corpse's `OP_ZoneEntry` (see Open).
- `zrez`: `OP_DeleteSpawn` is not compared and the entity id of `OP_SpawnAppearance` / `OP_WearChange` is masked: a player that hovers has the entity id 0
  upstream until `ClearHover` gives it one; the Rust zone gives a hovering player a fresh id at once (`death.rs`, by design: an entity map keyed by id), so a
  bystander is told to delete that id as well and every id the zone hands out after it is one higher. No gameplay is behind it (a client ignores a delete of a spawn it never had).
- A formatted message's trailing heap garbage in the C++ packet (after the last run of four printable bytes).
- The final database compare leaves out `character_corpses.eye_color_1` (uninitialised memory in the C++ corpse, `DIFF_DEATH.md`) and `RestTimer` (what is left of the rest timer after a fight).
- `zinst` and `zrez`: `OP_ZoneChange` and the unmapped zero-length `OP_0` (logout replies): when a script or a spell moves the character, world's answer to the
  first zone arrives before (Rust) or after (C++) the client has gone; one stack sends the `OP_ZoneChange` reply and the other the second logout packet. A race of the two
  worlds' speed (the Gate, Succor, respawn and Teleport zone changes of `zspell` and `zdeath` are SAME, reply included).
- The notes leave out the mana (regeneration) and compare the saved position, zone, level and experience, the five bind rows and, for the deaths and
  the corpse scenario, the corpse rows.

## Divergences found and fixed

Each fix cites the C++ in a comment and has a test in `crates/zone`.

| divergence (what a player saw) | fix | test |
|---|---|---|
| **A player's memorized spells came back after a death.** `Client::UnmemSpellAll` goes through `UnmemSpell`, which deletes the saved row of each gem at once (spells.cpp:5914); the Rust port emptied the gems in memory only and relied on a later save that never deletes: the respawn's zone-in loaded the gems again, so `Character:UnmemSpellsOnDeath` (default on) did nothing on a respawn or a relog | `death.rs:1133` `unmem_spell_all` (async now, deletes through `spell_book.rs` `db_delete_memmed`) | `itest_bind::a_death_deletes_the_saved_gems` (database), `rule_read_tests::unmem_spell_all_empties_the_gems` |
| A script-cast spell with no cast time (`Mob:CastSpell(2049, ...)` of a binder NPC, any instant NPC cast) sent no `OP_BeginCast`; `Mob::DoCastSpell` announces "even instant cast spells" (spells.cpp:446) | `npc_spells.rs:1103` `quest_cast_spell` | `npc_spells::tests::a_script_cast_runs_the_cast_time_on_an_npc_without_a_spell_list` (counts both begins) |
| A Gate (or any `GateToBindPoint` / `ZoneToBindPoint`) moved the heading of the character to the bind's: `ZonePC` sets `m_Position.x/y/z` only (zoning.cpp:880) and the success action of the gate carries the heading | `doors.rs:1238` `move_pc_mode`, `death.rs` (the `ZoneToBindPoint` of a death) | `bind_effects::tests::a_gate_asks_the_client_to_zone_to_the_exact_bind_point` |
| A hover respawn or hover resurrection in the same zone did not send the player its own spawn again and its buffs: `ClearHover` queues the `OP_ZoneEntry` to **every** client including the sender (`QueueClients(this, outapp, false)`) and, for UF and later, `MakeBuffsPacket` to the client (client_process.cpp:2296) | `respawn.rs:207` `clear_hover` | `itest_player_corpse::hover_window_respawns_at_bind_and_a_rez_brings_the_player_back_to_the_corpse` (database) |
| A dragged corpse was pulled to wherever the server put its dragger: `Client::DragCorpses` runs from `Handle_OP_ClientUpdate` (client_packet.cpp:4937), before the new position is taken and not for an update the handler refuses; the Rust port ran it every tick, so a character that left through a zone line (`DoZoneSuccess` sets the destination's coordinates) left the corpse at the destination's coordinates inside the **old** zone (10, 10 in a zone that was left at (-361, 323)) | `client_process.rs` (`drag_corpses_from`, set at that point), `player_corpse.rs` `drag_after_update`, called by the `OP_ClientUpdate` arm; the per-tick call is gone | `player_corpse::tests::a_dragged_corpse_follows_a_position_update_and_not_a_move_by_the_server` |
| A player's corpse spawn showed its name over its head and ran at the player's speed: `Corpse::FillSpawnStruct` (corpse.cpp:1804) does not set `show_name` (only a client's and an NPC's own spawn do) and `Corpse::Corpse(Client*)` passes runspeed 0 to `Mob` | `player_corpse.rs:378` `make_player_corpse`, `corpse_from_row` | `player_corpse::tests::a_player_corpse_does_not_show_its_name` |
| The zone-in list of alternate currencies (`OP_AltCurrency`, `Client::SendAltCurrencies`) said icon 1000 for every currency when the item source holds only what was loaded (the database-backed one): `database.GetItem` reads the item whenever it is asked, the port did not load the currency items first (the merchant list already did) | `alt_currency.rs:222` `alt_currency_zone_in` | `alt_currency::tests::the_zone_in_list_loads_the_currency_items_for_their_icons` |

### Harness corrections found on the way (not Rust bugs)

- `Bot` answered `OP_RequestClientZoneChange` for the zone it is in with an `OP_ZoneChange` and a trip through world, where a real client moves
  itself: a Teleport inside the zone ended at (0, 0, 0) on the C++ side. It moves itself now and tells the zone (`bot.rs`).
- `wire::request_zone_change` read the RoF2 packet from the wrong offset (an unknown u32 sits in front of y; the first y read was NaN).
- A death forgets the memorized spells on **both** stacks, so a scenario that casts after a death memorizes again (`zcorpse`); the first run of it
  looked like a C++ refusal (the "no `OP_BeginCast` at all" of `DIFF_DEATH.md`, "Summon Corpse by spell"), which is explained by this: the gem was empty.
  Summon Corpse also needs its reagent (a Jade Inlaid Coffin), which the scenario seeds.
- The Rust copy of the database lacked `alternate_currency`, `dynamic_zone_members` and the other tables an expedition writes (`TABLES`).

## Open

- **Hover respawn in the same zone leaves the player at -100 hit points upstream.** `HandleRespawnFromHover` calls `RestoreHealth()` before `ClearHover()`
  has cleared `dead`, and `Client::SetMaxHP` returns at once for a dead client (client.cpp:1824), so the spawn the zone sends, the profile and
  `character_data.cur_hp` carry -100 (253 % in the spawn packet) where the Rust zone restores the maximum. This is the cause of the "cur_hp of a
  respawned character (-100 upstream, not traced)" of `DIFF.md` and `DIFF_DEATH.md`. The Rust behaviour was left (a living character at a negative
  hit point count is not something to port without watching a real client); the spawn packet's hit point byte is masked.
- **The light of a player corpse's spawn**: a character that carried a Gloomingdeep Lantern (light 11, a general slot) has `light` 3 in the spawn the C++ zone sends
  for its corpse and 0 in Rust's (`Corpse::UpdateEquipmentLight`, corpse.cpp:2082; `fill_corpse_equipment` follows the same rule and was not traced further). Masked.
- **A player corpse's spawn is the player's own spawn with three fields overridden** (parity review): `Corpse::FillSpawnStruct` is `Mob::FillSpawnStruct` only, so `gm`, `anon`, `afk`, `guildID`, title, `invis` and the like of a character that has them leak into the Rust corpse's spawn; the scenarios' character has none of them. Not changed.
- **`OP_ChangeSize` at zone-in** (see Masks): not ported.
- **Same-zone respawn / Evacuate with a real client** (see "Not played").
- The race of `zinst` (see Masks) is two servers' speed; both stacks complete the same steps.
