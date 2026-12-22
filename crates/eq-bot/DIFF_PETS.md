# DIFF_PETS: pets, charm, familiars and mounts, C++ against Rust

`tests/diff_pets/` (in the `diff_cpp` test binary) plays scripted sessions of one bot on the vanilla C++ zone (upstream 1d9cb5c, Lua on, Perl
off) and then on the Rust zone, in the same scratch copy of the PEQ database, and compares what the bot receives in **windows**: the packets
one action brought, plus the database rows read when the window closed (`notes`). A window is SAME when every kind of packet agrees in count
and, after the masks, in body. It runs on the machinery of `diff_casting` (`win`, `compare`, `asserts_with`) with the pet's own noise taken out.
`c_pet` of `DIFF.md` (a magician's pet sent at an NPC and called off) is not repeated: these scenarios begin where it stops, and the spawn packet
of every pet is compared here (`OP_ZoneEntry` to a client already in the zone: level, size, race, texture, equipment, flags, the lot).

## How to run

```
EQBOT_PETS=1 cargo test -p eq-bot --test diff_cpp diff_pets_ -- --nocapture --test-threads 1
```

with the variables of the other `diff_cpp` scenarios (`EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN`, `EQBOT_CPP_SRC`). Without `EQBOT_PETS=1` the tests
return at once; the acceptance workflow runs them in their own step of the differential job. A scenario is about five to seven minutes on both
stacks. The output has `WINRESULT` (one per window, both sides), `WINHEX` (the bodies of a DIFF window), `WINSUM`, `DBDIFF`, `STEPFAIL` and
`SCENARIOFAIL` lines. A DIFF window that is not in `KNOWN` (`diff_pets/mod.rs`) fails the test, and so does a scenario step that did not finish
(its windows are printed first).

## What is taken out of the setup

- The character is level 60 (62 for the AA scenario) with the casting skills at 600 (a fizzle is a roll at its floor: `win` casts again), the
  reagents and focus items of the pet spells in the general slots, and the spells picked **by name** and memorised through the database.
- The NPCs (`Pdummy` to fight, `Pfar` out of range, `Pcharmed` for the charm) are rows of the scenario's own; the dummies neither fight nor aggro.
- A pet's name is a random draw (`pets:petnaming`): the harness reads it from the bot's model and writes "pet" over it in every packet of a window
  (`diff_pets::scrub`), the buff list's title in place (`normalize`).
- A pet's swings are on its attack timer's phase: a window keeps at most one `OP_Damage` (that it swung is compared, how often is not), and
  `PROC_PETTOOLOW` (127, a weapon's proc comes up for a pet too low for it) is a roll and is dropped.
- The seconds a buff has left in the buff list, and the pet's entity id in its title, are blanked (the NPC's own 6 second tick has its own phase).
- The sit and stand of a pet (`OP_SpawnAppearance`) and its spawn packet (`OP_ZoneEntry`) are kept, though the casting scenarios drop them.

`pzone` also takes every NPC's faction away, on both stacks: the second zone (qeynos) has NPC faction fights, neither stack has a
map here, and the C++ zone dies when an NPC flees without one (`Mob::CalculateNewFearpoint`, fearpath.cpp:370,
`zone->zonemap->FindCeiling` on null). Its windows after the zone line then showed the Rust pet answering against a dead zone.

## Scenarios

| kind | test | class | what it plays | windows | SAME / DIFF |
|---|---|---|---|---|---|
| `pmage` | `diff_pets_magician_pets` | magician | six pet spells (earth, water, fire, air, Dyzil's Deafening Decoy, Monster Summoning III): the summon with its spawn packet, the 9 pet buttons, the cast, the pet's health report and "my leader is", then `/pet get lost`; a second summon with a pet out and a get lost | 21 | 21 / 0 |
| `pnec` | `diff_pets_necromancer_pets` | necromancer | five skeletons (Cavorting Bones to Emissary of Thule), the same windows | 18 | 18 / 0 |
| `pbst` | `diff_pets_beastlord_warders` | beastlord | five warders (Spirit of Sharik to Khati Sha: the fixed `Eqbotdiff`s Warder` name, `pets_beastlord_data`) | 18 | 18 / 0 |
| `penc` | `diff_pets_enchanter_animations` | enchanter | five animations (Pendril's to Zumaik's): animation pets answer only the commands an AA gives | 18 | 18 / 0 |
| `pcmd` | `diff_pets_commands` | magician | the commands with no pet, then with one: health report, leader (own and an NPC's), attack with no target, at oneself, at an NPC out of range, at the dummy, back off, quick attack, regroup on/off, stop on/off, follow, guard, guard me, sit (toggle, on, off), attack while sitting, taunt (toggle, on, off), hold, ghold, spell hold and focus (each toggle, on, off), feign, a command that does not exist, get lost, leader after it left; the pet buttons (`OP_PetCommandState`) and the replies | 55 | 53 / 2 (known) |
| `pgive` | `diff_pets_items_given_to_a_pet` | magician | the trade window of a pet: a sword (`OP_WearChange`, the pet then fights with it), chest armour, a no-drop weapon, food, a bag (the refusals are the pet's own lines and the item coming back), the window cancelled, report, get lost | 10 | 9 / 1 (known) |
| `pbuff` | `diff_pets_buffs_and_the_buff_window` | necromancer | the pet's buff window: target it (`OP_TargetBuffs`), a buff on it (`OP_PetBuffWindow`), the same again, the buff wearing off, a damage over time on one's own pet, the health report, a buff when the pet is sent away | 8 | 8 / 0 |
| `pzone` | `diff_pets_zoning_and_the_suspended_minion` | magician | the AA "Suspended Minion" (the pet goes, its state kept in `character_pet_info`, and comes back), a zone line with the pet (the pet buttons and window of the second zone, the saved rows), a command and a get lost in the new zone | 7 | 7 / 0 |
| `pcharm` | `diff_pets_charm` | enchanter | Charm on an NPC (made two ticks long, with no per-tick break roll): the pet buttons, the target window, `OP_Charm`, the pet's buffs, its report, an attack order (it fights the dummy), back off, follow, sit, the charm wearing off, a command after it, a second charm, get lost | 8 | 7 / 1 (known) |
| `pfam` | `diff_pets_familiar_and_mount` | wizard | the AA Improved Familiar (a familiar answers only get lost), a bridle clicked from the bag (Summon Horse: a mount is a buff and a spawn that takes no pet command) | 6 | 6 / 0 |

(169 windows in all: 165 SAME, 4 DIFF, each of the four understood and in `KNOWN`.)

Not played, and why:

- **Pet equipment sets of a pet that is not a player's** (`pets_equipmentset`: the mage's focused pets of the 61 to 75 range, NPC pets): the
  stock rows do not reach a level 60 summoner; the pet's weapons that the spawn packet shows (the stock `npc_types` rows of the pets) are compared.
- **A pet's own damage and hit points** other than as the percentage the health report gives and the weapon/material bytes of its spawn: they
  are not on the wire. `cargo test -p eq-bot --test diff_cpp` with `EQBOT_COMBAT=1` (`DIFF_COMBAT.md`) is the statistics of melee.
- **A pet that is charmed through damage**, the **bard/NPC charm of a player** (a client charmed by an NPC is `client_charm.rs`'s own area), and
  **the beastlord's and enchanter's pet AAs** other than the three that are played (suspend, familiar, charm): each AA would be a scenario of its own.
- **The second zone's whole spawn list** (random: spawn groups): the zone window of `pzone` compares only what the pet brings.

## Divergences found and fixed

Each fix cites the C++ in a comment and has a unit test in `crates/zone`, except where it says so.

| divergence (what a player sees) | fix | test |
|---|---|---|
| a damage spell cast at one's own pet (or by a pet at its owner) ended with nothing said and the spell bar still grey (the target list dropped the pet): `SpellOnTarget` (spells.cpp:3915-3924) asks `IsAttackAllowed`, which refuses an own pet ("can't damage own pet", aggro.cpp:769), says "Your spell did not take hold." (263), sends no cast action and still takes the mana and frees the bar | `spell_effects.rs` `land_spell_full` (the check moved before the cast action, with the PVP and immunity refusals of the same C++ lines, and `owner_and_pet`); `spells.rs` `finish_client_spell_inner` and `spell_finished_body` hand a detrimental single target that the list dropped to `SpellOnTarget` as they already did for a beneficial one | `spells::knight_tests::a_detrimental_spell_on_the_casters_own_pet_does_not_take_hold` |
| a cast refused by the target or caster checks (a charm while holding a pet: "You can have only one pet at a time"; a refused restriction) also sent `OP_InterruptCast`, "Your spell is interrupted."; `CastSpell` (spells.cpp:196-201) calls `StopCastSpell(spell_id, true)`, which only frees the spell bar | `spells.rs` (the gem cast path: `caster_requirement_fails`, `target_restriction_fails`) | `spells::knight_tests::a_cast_the_target_checks_refuse_is_not_an_interrupt` |
| an item given to a pet showed on it with the wrong material: `NPC::AddLootDrop(.., wear_change)` (loot.cpp:326-333, 436-505) shows armour with no material as its model number (`IDFile` "IT63" is 63), a held item always as it, and announces a bag or ring too (a zero struct); Rust sent the item's material (0: an invisible chest piece) and nothing for a bag | `trade.rs` `pet_wear_change` | `trade::tests::a_pets_wear_change_has_the_model_number_of_an_item_with_no_material` |
| cancelling the trade window of an NPC or a pet did not tell the client its purse: `Handle_OP_CancelTrade` ends in `FinishTrade(this)`, which is `AddMoneyToPP(.., true)` (client_packet.cpp:4337-4342, trading.cpp:330); the same when the NPC leaves mid-trade | `trade.rs` `trade_cancel_for`, `trade_npc_removed` (`send_purse`) | `trade::tests::a_fighting_npc_does_not_trade_and_cancel_returns_the_coin` (now asserts the one `OP_MoneyUpdate`) |
| a charm sent a standing NPC a stand-up animation (`SetAppearance(eaStanding)` says so only when the appearance changes, mob.cpp), and did not refresh the buff list of those who had the NPC targeted, now somebody's pet (`QueueClientsByTarget(MakeBuffsPacket)`, spell_effects.cpp:814-818) | `pet_kinds.rs` `pet_stand_after_charm`, `charm_effect` | `spell_effects::tests::a_charm_updates_the_target_window_and_stands_a_sitting_npc_only` |
| bringing a suspended minion back, and a pet that zones with its owner, did not move the taunt button first (`pet->SetTaunting(taunting)` -> `SetPetCommandState(Taunt)`, client.cpp:6397 and client_packet.cpp:1736-1741 unless the character was `ingame`): the pet window kept the old taunt state | `pets.rs` `suspend_minion`, `restore_pet` (`client_packet.rs` passes the `ingame` it read) | none (the paths need the spell and NPC tables; windows `bring the minion back` and `zone with the pet` of `pzone`) |
| a stopped pet kept no target: `NPC::Process`'s assist timer (npc.cpp:773-778) gives an engaged NPC without a target the top of its hate list every 3 s, a stopped or regrouping pet too (it does not fight it, `AI_Process` has it not engaged): upstream's pet window shows the foe again (`OP_PetHoTT`). Which window the timer fires in is its phase (`KNOWN`: `stop`, `stop on`, `stop off`) | `pets.rs` `pets_tick` (the timer; a stopped or regrouping pet keeps its target); `zone_npcs.rs` (such a pet does not pursue it) | `pets::tests::a_stopped_pet_takes_its_foe_as_target_again_on_the_assist_timer` |
| an NPC (a pet) that the client once gave something to left without the purse update: `Mob::~Mob` (mob.cpp:565-571) calls `FinishTrade` on the client its trade is still with, an `OP_MoneyUpdate` when the client has no trade open. Not ported: with a trade open with somebody else, upstream gives back and resets that trade under the partner | `trade.rs` `trade_partner_npc_gone` (`Npc::trade_with`, set by `handle_trade_request`) | `trade::tests::an_npc_traded_with_before_sends_the_purse_when_it_leaves` |

Checked and equal, window by window: the cast, the 9 pet button states, the full spawn packet and the owner's lines of every pet spell of the
four pet classes (21 pet spells), the replies and button changes of 48 pet command windows (including the ones that do nothing), the pet's health report
with its buff list, a second summon with a pet out ("You can have only one pet"), the pet's wear changes and refusals of gifts, the pet buff window
and the "worn off" line, the pet's saved row and its buffs through a suspend and a zone line, the charm's pet buttons, `OP_Charm`, pet buff window
and appearance, the familiar's and the mount's spawns.

## Open

- **The charmer's rest state** (`pcharm`, window `charm the NPC`, in `KNOWN`): upstream sends `OP_RestState` twice, `IncrementAggroCount` when the
  cast puts the charmer on the NPC's hate list and `DecrementAggroCount` when the charm wipes it, a few milliseconds apart. The Rust zone brings
  `aggro_count` in line with the hate lists once per NPC cycle (`vitals.rs` `sync_aggro`), so an entry that comes and goes inside a cycle tells the client
  nothing. The charmer's rest timer UI is the only effect.
- **The empty suspended-minion row**: upstream writes a `character_pet_info` row of type 1 (all zeros) whenever a pet zones with no suspended minion; the
  Rust zone writes none. Both read back as "no suspended minion"; the scenario's `notes` leave the empty row out.
- **The charm's duration** is shortened to two ticks and its per-tick break roll switched off (`Spells:CharmBreakCheckChance` 0): the stock charm is
  205 ticks and `PassCharismaCheck` rolls, which neither scenario can wait out or seed. The break by the duration agrees (window `follow, sit, and the
  charm wears off`); the break by the resist roll, and the owner's death, a camp or a zone line breaking a charm, are not played.
- **Order inside a window** is not compared (the op counts and the bodies are): the Rust zone sends `OP_PetBuffWindow` after `OP_TargetBuffs` where upstream
  sends it before; the pet buttons of a summon come before the second `OP_Action` on both.
