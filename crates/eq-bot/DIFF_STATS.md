# DIFF_STATS: character creation, character stats and regeneration, C++ against Rust

`tests/diff_stats/` (in the `diff_cpp` test binary) plays scripted bot sessions on the vanilla C++ servers (upstream
1d9cb5c, Lua on, Perl off) and then on the Rust servers, in the same scratch copy of the PEQ database, and compares what
the bots received (per opcode, after the masks below) plus lines of text: the rows the world and the zone wrote, the
stats window's report, the regeneration a tick brought. An observation is SAME when the packets agree in count and, after
the masks, in body, and the lines are equal.

## How to run

```
EQBOT_STATS=1 EQEMU_SERVER_DIR=<server folder> EQBOT_CPP_BIN=<upstream build>/bin EQBOT_CPP_SRC=<upstream source> \
  cargo test -p eq-bot --test diff_cpp diff_stats_ -- --nocapture --test-threads 1
```

Without `EQBOT_STATS=1` the tests return at once (the workflow has a step of its own for them, the differential job's
step after the death scenarios). The output has one `STATRESULT` line per observation (`SAME`/`DIFF`, how many packets
and lines each side had, then what differs), `STATHEX` lines (the first 64 bytes of the packets of an op that differs, both
sides), `STATSUM` (counts) and `STATRUST` lines for a Rust-only run. The test fails on a `DIFF` that is not in `KNOWN`
(`diff_stats/mod.rs`).

Variables for working on a script: `EQBOT_STATS_RUST_ONLY=1` (only the Rust stack plays; nothing is compared, the
observations are printed), `EQBOT_STATS_LIMIT=n` (only the first n characters), `EQBOT_STATS_ALL=1` (`sprofile` for every
race and class instead of a sample), `EQBOT_DIFF_DUMP=<dir>` (the first six packets of each op that differs, both sides, as
`.bin`), `EQBOT_KEEP=1` (the C++ servers' folder with their logs is left).

Every scenario uses `qcat` with its spawns removed (nothing aggroes, assists or walks into a bot), characters of the
scenario's own made through world (`OP_ApproveName`, `OP_CharacterCreate`; eight to an account, names of consonant and vowel
pairs so that the name filter never matches), put in `qcat` and seeded (level, items, hunger) by SQL between the creation
and the zone-in. The Rust copy of the database has every table (a table the zone reads that the copy lacks is a divergence of
the harness: `alternate_currency` was one).

## Scenarios

| kind | test | what it plays | observations |
|---|---|---|---|
| `screate` | `diff_stats_character_creation_of_every_valid_combination` | every row of `char_create_combinations` (641: race, class, deity, start zone; the stats are the base ones or every point on one stat, the gender alternates), 15 requests world must refuse (a stat over, under, spread over the maximum, a deity, a start zone or a class the race lacks, six kinds of bad name, a gender of 2, the same name twice), 6 forged requests (a create without an approved name, an approval of race 15 / class 0 / class 17, a create of the wrong size, a create after another race was approved) and an account with 14 characters | the packets world sends for each (`OP_ApproveName`, `OP_SendCharInfo`), and the rows of every new character: `character_data`, `character_bind`, `character_skills`, `character_languages`, `character_material`, `character_currency`, `character_spells`, `character_memmed_spells`, `character_leadership_abilities`, `character_alternate_abilities`, `character_tribute`, `inventory` (the starting items), `faction_values` |
| `sprofile` | `diff_stats_first_zone_in_profile_of_new_characters` | the characters of a sample (one per class, one per race, one per start zone, every deity of a human warrior and cleric: 67) are made, put in qcat, enter the world, ask for the stats window and camp | everything the zone sends to the new character (`OP_PlayerProfile` byte for byte, `OP_CharInventory`, `OP_ZoneEntry` of itself and the zone controller, doors, the AA and currency lists, the first HP / mana / endurance reports...), the stats window, the rows after the save |
| `sstat` | `diff_stats_vitals_and_stats_window_by_race_class_and_level` | every class at level 1, 20, 50, 65 and 100 (the race rotates through the ones the class may be; `Character:MaxLevel` raised to 100), then every race at level 50: 96 characters with no gear | the zone-in, the stats window (AC, ATK, regeneration, resists, haste, heroic stats, HP / mana / endurance maximums), the rows after the save |
| `sgear` | `diff_stats_vitals_and_stats_window_with_gear` | 24 characters (level 20, 65, 100) wearing a full set of the best items for stats, heroic stats, resists, AC / ATK / haste, regeneration and utility, worn and focus effects, an item of a level above theirs, an item of other classes; after the zone-in they put on four more items and take one off (through the cursor, like a client) | the zone-in, the stats window with the gear and after each change, the packets of the changes, the rows |
| `sitem` | `diff_stats_one_item_at_a_time` | a level 65 warrior and wizard wear, one at a time, the item with the most of each of 46 properties (every stat, HP, mana, endurance, AC, ATK, haste, the three regenerations, the five resists and corruption, the heroic stats and resists, accuracy, avoidance, shielding, spell shield, strike through, stun resist, DoT shielding, damage shield and its mitigation, heal amount, spell damage, combat effects, clairvoyance, backstab damage, extra damage, a worn effect, a focus effect, a proc) | the stats window after each item (a tick later), the maximums the zone reported |
| `sregen` | `diff_stats_regeneration_and_hunger` | eleven characters at once: standing, fighting a dummy and rested, sitting and rested; with regeneration gear and three regeneration buffs; a troll and an iksar (the race bonus); food and water over three minutes with an eaten ration and a drunk flask, a monk (half the speed), a full stomach (eating is refused) | per window the increments of every hit point, mana and endurance report, the maximums, the stamina reports, the rows |

## Masks

Everything of `masks()` in `diff_cpp.rs` (with the 4 unused bytes of an evolving item, uninitialised in the C++), and in
`diff_stats/mod.rs`:

- `OP_SendCharInfo`: `LastLogin` of each character in the list (the time it was made). The harness's own mask of that op
  (283, 4) only holds for a one character list with a name of nine letters, and zeroes the start of the next name, so this
  one runs first.
- `OP_ZoneEntry` of the zone controller (`NPC::SpawnZoneController`, race 240, z -10000): byte 214, the 19 bit z (-9999.875
  in C++, -10000 in Rust). Open since DIFF.md's first runs, not understood; a spawn 10000 units under the world.
- `OP_ExpUpdate` zone-in bar of a character whose level was set without its experience: negative, and `(uint32)` of a
  negative float is undefined in C++ (x86-64 wraps it, arm64, the server's platform, gives 0, which is what Rust gives).
- the zone's `OP_ClientUpdate`, `OP_TimeOfDay`, `OP_Weather`, `OP_XTargetResponse` and the aggro meter: timing.
- the current hit points, mana and endurance of the stats window (`| Health | 1,024 / 2,892` is compared as the maximum
  only): they move with the 6 second tick.
- `character_skills` Meditate (skill 31) of a sitting caster in `sregen`: a skill-up roll.

## Divergences found and fixed

| what | C++ | Rust | test |
|---|---|---|---|
| an item whose regeneration is a worn effect regenerated nothing (hit points, mana, endurance), and the stats window showed 0 | `Mob::ApplySpellsBonuses` adds worn CurrentHP / CurrentMana / CurrentEndurance to `itembonuses` (bonuses.cpp:1916-1925, 2034) | the regenerations read the items' own fields (`vitals.rs` `worn_regen`) | `vitals_tests::a_worn_effects_regeneration_is_regenerated` |
| the stats window's item regen column showed what the items add up to (37 for a cap of 30) | `Mob::ProcessItemCaps` holds a client's `itembonuses` regens to their caps (bonuses.cpp:226-228) | capped only where the regeneration is calculated (`stats_window.rs`) | `nondefault_rules_tests::the_stats_window_shows_the_capped_item_regen` |
| the zone-in's `OP_AltCurrency` list carried icon 1000 and stack size 1000 for every currency | `SendAltCurrencies` (client.cpp:7311) reads the item (`database.GetItem`, every item is in shared memory) | the item source holds what was loaded: the zone-in did not load the currencies' items first (`alt_currency_zone_in`) | `alt_currency::tests::the_currency_list_carries_the_icon_of_an_item_nobody_read_yet` |
| a new character's zone-in sent `OP_DisciplineUpdate` | `LoadCharacterDisciplines` returns at an empty list before `SendDisciplineUpdate` (zonedb.cpp:703) | sent it with every slot 0 (`load_character_disciplines`) | `client_packet::disciplines_tests::a_character_without_disciplines_gets_no_discipline_update` |
| a character with no expedition got `OP_DzExpeditionInfo` and `OP_DzMemberList` (empty) at zone-in | `SendDynamicZoneUpdates` sends the compass to everybody and `SendClientWindowUpdate` only to a member of an expedition (client.cpp:10166) | `dz_send_window` always sent all three | `dz::tests::the_zone_in_sends_the_expedition_window_to_members_only` |
| the zone-in experience bar of a character below the base experience of its level was a huge positive number | float arithmetic (client.cpp:849): negative | `wrapping_sub` on the unsigned numbers | `client_packet::exp_bar_tests::the_zone_in_exp_bar_follows_the_experience_inside_the_level` |
| the stats button's update (`OP_PopupResponse` 1000000) answered with the window only | the `extra_info:` label ends `SendStatsWindow` itself (mob.cpp:2834): the window, or the chat lines, then the base race line (and the ids line for a GM) | the lines were `ShowStats`'s only (`stats_window.rs`) | `nondefault_rules_tests::the_stats_windows_own_update_ends_with_the_base_race_line` |
| a worn effect of hit points, mana or endurance was left out of the maximums until the next tick | `CalcBonuses` applies the worn effects with the item bonuses, then calculates the maximums | `refresh_worn_fx` ran after the zone-in's and an equipment change's maximums (`spell_rest.rs`) | `spell_rest::tests::a_worn_effect_of_hit_points_raises_the_maximum_at_once` |
| the offense of a client with attack items or buffs was low: 50 item attack added 25, upstream adds 50 (found by `sitem`: C++ 66, Rust 41) | `Mob::GetATK()` is `ATK + itembonuses.ATK + spellbonuses.ATK` and `Client::CalcATK` makes the `ATK` field the item, spell and AA attack plus the leadership offense: they count twice, which `Mob::offense` halves (mob.h:611, client_mods.cpp:1440, attack.cpp:1015) | `client_mob` set `atk` to the item attack and the leadership offense only (`combat.rs`) | `combat::tests::a_clients_atk_counts_the_item_attack_twice`, `nondefault_rules_tests::the_server_side_attack_line_is_get_atk` (the chat form of the report printed the spell attack once more) |
| the mitigation AC showed an item's or buff's agility at once | `Client::CalcBonuses` calls `CalcAC()` (cached `mitigation_ac`) before `CalcAGI()` (bonuses.cpp:77): the AC has the AGI of the calculation before (`GetAGI() / 20` in `ACSum`), the next calculation catches up | the AC was computed from the new AGI (`vitals.rs` `ac_agi`, `agi_field`; `spell_effects.rs` for a buff change) | `combat::tests::the_mitigation_ac_reads_the_agility_of_the_calculation_before` |
| a move of an item that touches no worn slot did not recalculate | `Client::SwapItem` ends with `CalcBonuses()` for every successful move (inventory.cpp:2233) | only a move from or to a worn slot did (`handle_move_item`); with the AC above, the AC then lagged a move longer than upstream's | `appearance_ops::tests::moving_armor_on_and_off_sends_a_wear_change` (last assertion) |

## Result

Run on 2026-12-14 (x86-64, C++ 1d9cb5c built from source, the PEQ dump of that week), after the fixes above:

| scenario | characters | observations SAME / DIFF |
|---|---|---|
| `screate` | 641 combinations, 15 refusals, 6 forged requests, 14 on one account | 1317 / 0 |
| `sprofile` | 67 (a sample of the combinations) | 200 / 0 |
| `sstat` | 96 (16 classes x 5 levels, 16 races) | 288 / 0 |
| `sitem` | 46 items one at a time on a level 65 warrior and wizard (the first 24 items of the warrior also at level 20) | 116 / 0 (30 / 6 at level 20: the six are the order of the intermediate maximum reports, see the note in the code; the stats windows agree) |
| `sregen` | 11 | 35 / 0 (run on 2026-12-22) |
| `sgear` | 24 | 159 / 9 on 2026-12-22: the worn regeneration of one character (6, fixed since, its 7 first characters run again: 48 / 1) and an evolving item's unused bytes (3, masked since) |

Before the fixes `sstat` had 80 observations that differed (the zone-in experience bar), `sitem` 92 (the stats window's base race line, the offense, the AC), `screate` none after the character select clock was masked (the first run: 639, all `LastLogin`).

The world side agrees completely: every row written for 641 new characters (`character_data` with its stats, position, bind and start zone, the skills, languages, materials, currency, starting inventory, faction rows), the packets for the creations and for the 15 refusals, the answer to forged requests (a refused race, class, create without approval, wrong size), and the character list of an account with more characters than the client shows. The regeneration of hit points, mana and endurance (standing, sitting, fighting, rested, with regeneration gear and buffs, the troll and iksar race bonus), and hunger and thirst (the 46 second timer, 92 for a monk, eating and drinking, a full stomach) agree.

## Open

Closed: the totals of a full set of gear at zone-in and the endurance maximum with regeneration gear (`sgear`, `sregen`)
came from characters that held the same lore item twice (both wrists, both rings). Both servers delete the second copy at
zone-in after the bonuses are calculated (`CalcBonuses`, client_packet.cpp:1655, before `RemoveDuplicateLore` in
`BulkSendInventoryItems`, :1791) and count it until the next calculation; the Rust zone does the same
(`vitals_tests::an_item_gone_without_calc_bonuses_counts_until_the_next`). The gear sets hold no lore conflict, except the
first of `sgear` and the one of `sregen`, which take the best item of every slot, copies included, so this stays compared.
The charm slot's item packet was fixed by sending the unscaled item (`item_instance::tests::a_charm_file_item_is_sent_unscaled`).

1. The zone controller's z (-9999.875 against -10000), masked, open since DIFF.md's first runs.
2. `OP_HPUpdate` after an equipment change: Rust sends one at once (`send_hp_update(true)` in `equipment_changed`), C++ with its next report (the 2 second `hpupdate_timer`, client_process.cpp:108). The maximums agree once the report came; `sitem` compares the last report only.
3. `Client::SwapItem` returns before step 8 on some paths (destroying an item, a tradeskill container, a trade slot, inventory.cpp:1677, 1718, 1723, 1918, 1986, 2010): Rust recalculates after every successful move.
4. `OP_MoveItem` of a non-stackable item with a count of 1 from a general slot to a worn slot (no client does it): both servers answer with the inventory desynchronization messages, C++ with a destination line more.
5. At zone-in a member of an expedition gets the compass after the window in Rust, before it in C++ (the order within one tick, not compared).
