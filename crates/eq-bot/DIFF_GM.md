# DIFF_GM: GM commands, status gates and player chat, C++ against Rust

`tests/diff_gm/` (in the `diff_cpp` test binary) plays scripted sessions of two bots on the vanilla C++ zone (upstream
1d9cb5c, Lua on, Perl off) and then on the Rust zone, on the same scratch copy of the PEQ database, and compares what
each bot received **per step**: one step is one thing typed (a `#` command or a client action), and the packets of a
step are compared per opcode after the masks. A step is SAME when every kind of packet agrees in count and in body.

```
EQBOT_GM=1 cargo test -p eq-bot --test diff_cpp diff_gm -- --nocapture --test-threads 1
```

with the variables of the other `diff_cpp` scenarios (`EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN`, `EQBOT_CPP_SRC`; see
`DIFF.md`). Without `EQBOT_GM=1` the tests return at once; the acceptance workflow runs them in their own step of the
`scenarios` shard. Output: one `GMRESULT <scenario> [<line>] SAME|DIFF C++ ... | Rust ... | <what differs>` per step, a
`GMSUM` per scenario, `GMCRASH` when a command killed the C++ zone, `GMDBDIFF` for database rows. Knobs:
`EQBOT_GM_ONLY="#kill;/consider"` plays only the lines whose text contains one of these, `EQBOT_SOCIAL_ONLY=rust|cpp` runs
one stack and prints what it said (`GMONLY` lines), `EQBOT_SOCIAL_KEEP=1` keeps the C++ folder with its logs.

## How it is built

It is a table-driven layer on the scenario runner of `diff_social` (`play`, `Ctx::step`, `Scenario`). A line of a table is
`L { who, target, text }`: `g("#set level 20")` (bot 0 types it), `on(T::Npc("Gmdummy"), "#damage 10")` (it targets
the NPC first), `by(1, "#help")` (bot 1 types it), `by_on(..)`. A text that starts with `#` is a command; one that starts
with `/` is a client action (`chat.rs::act`: say, shout, ooc, auction, group, guild, tell, emote, random, consider, target,
assist, surname, afk, anon, role, lfg, inspect, sit, stand, chan). `{b1}` is the other player's name. Adding a command is
adding a line to `cmds.rs` (`SWEEP`, `GATE`) or `chat.rs` (`PLAYER`).

- The world: the scenario's own NPCs, all with melee disabled (special ability 39) so what a line causes is the only
  traffic: a dummy to hit and edit (`Gmdummy`), ten of every con colour for a level 30 character (`Gmcona`..`Gmconj`,
  levels 1 to 40), ten NPCs of the factions the character has a standing with from ally to scowls (`Gmfaca`..`Gmfacj`).
- The Rust copy of the database is the whole scratch database (`command_settings`, `command_subsettings`, the tables the
  commands read), and the content tables the commands write (`spawn2`, `npc_types`, ...) are saved before the C++ run and put
  back before the Rust copy is made (`Scenario::restore`), so the Rust zone starts from the same rows.
- A command that kills the C++ zone says so to the GMs (`[Crash] ...`): the script stops there (`GMCRASH`) and the step is
  named; nothing after it is comparable.
- A DIFF step whose C++ reply carries a saylink or an item link is listed, not failed (see "Open"); any other DIFF step must
  be in the scenario's `known` list or the test fails.

## Scenarios

| test | who | what it types | steps | SAME / DIFF |
|---|---|---|---|---|
| `diff_gm_commands_of_a_gm` | status 250 | information and settings of the GM itself: `#help`, `#list`, `#find` (every kind and the old `#finditem`-style names), `#show` (self, an NPC, another player), `#set` (level, hp, mana, endurance, haste, gender, race, texture, last name, anon, exp, aa points, flymode, animation, pvp, language, bind point, time, weather, date, skills, gm, god mode, frozen) and their old names (`#level`, `#heal`, `#gm`, `#invul`, `#hideme`, `#setskill`) | 123 / 50 (45 saylinks, 5 known) |
| `diff_gm_commands_of_a_gm_on_players_and_items` | status 250 | what acts on the other player and on items: `#summon`, levels, hp, exp, skills, `#giveitem`, `#givemoney`, `#peekinv`, `#summonitem`, `#castspell`, memorise and scribe | 41 steps: 30 / 11 (8 saylinks, 3 known) |
| `diff_gm_commands_of_a_gm_on_an_npc` | status 250 | what acts on an NPC target: `#damage`, `#stun`, `#npcsay`, `#ai`, `#scale`, `#size`, `#feature`, `#appearance`, `#doanim`, `#dye`, `#fixmob`, `#npcedit`, `#modifynpcstat`, `#depop`, `#kill` | 35 steps: 33 / 2 (1 saylink, 1 known) |
| `diff_gm_commands_of_a_gm_on_spawns_the_zone_and_accounts` | status 250 | spawns (`#spawn`, `#npctypespawn`, `#dbspawn2`, `#npcspawn`, `#spawnfix`, `#editmassrespawn`, `#corpse`), the zone (`#zone`, `#goto`, `#peqzone`, `#reload`, bad arguments only), `#ban`, `#suspend`, `#kick`, `#revoke`, `#movechar` on names nobody has, `#killallnpcs`, `#repop`, `#depopzone` | 90 steps: 80 / 10 (6 saylinks, 4 known) |
| `diff_gm_commands_of_a_player` | status 0 | `#help` (four forms), an unknown command and every registered command with no arguments: a command above the status is refused alike, one at or below answers with its usage | 145 / 0 |
| `diff_gm_commands_of_a_guide` | status 50 | the same list | 145 / 5 (all five `#help`: saylinks) |
| `diff_gm_commands_of_a_gm_admin` | status 100 | the same list (the boundary of the gates at 100 and 150) | 145 / 8 (7 saylinks, `#npceditmass` known) |
| `diff_gm_player_chat_and_targeting` | status 0, two players | `/say /shout /ooc /auction /group /guild /tell` (to a player and to nobody) and an unknown channel, `/emote`, `/random` (default, equal, reversed and huge bounds), `/target` (an NPC, nobody, self, the other player), `/consider` on NPCs of ten con colours and ten faction standings, on the other player, on self and on a spawn that is not there, `/assist`, `/surname` (accepted, refused by the cooldown, name filter and length), `/afk /anon /role /lfg /sit /stand`, `/inspect` of a player, an NPC and nobody, and a few commands typed by a player | 91 / 0 |

The counts are of the last full run (the Linux x86-64 sandbox, upstream 1d9cb5c, PEQ database); a "saylink" step is one whose C++
answer carries a saylink or an item link (listed, not failed), a "known" step is in the `KNOWN` list of `cmds.rs` with its reason.
`gmc` is 173 steps (the first number is SAME, the second DIFF). The database of every scenario is compared at the end; the
differences that stay open are `DB_KNOWN` in `cmds.rs` (below).

## Masks (allowed differences, each with its reason in the source)

- The masks of `diff_cpp.rs` and `diff_social` (entity ids, timing and regeneration packets, `NOISE`).
- `OP_RandomReply` result when the bounds differ: a roll (a roll between equal bounds is compared).
- The seconds in "You have been rate limited, you can send more messages in N seconds": each stack's chat limiter clock.
- `PID (n)` in `OP_SpecialMesg` / `OP_OnLevelMessage`: the process id of the zone in a zone's description.
- `cur_hp`, `mana`, `endurance`, `hunger_level`, `thirst_level`, `RestTimer` columns: a heal, the regeneration clocks and the rest timer.
- `[CombatRecord] ...` lines in `OP_SpecialMesg`: the log system's GM say (an NPC's death) follows the zone's log settings and
  arrives when the log queue is read, in the step of the command or after it. (The Rust port logs the same line.)
- A saylink or an item link in the C++ reply is not a mask: see "Open".

## Divergences found and fixed in the Rust

Each fix cites the C++ in a comment and has a unit test.

| what a player or GM saw | the Rust | the C++ |
|---|---|---|
| `/emote` was never delivered | `eq-rof2/src/enc_var.rs` `emote` read a 1028 byte struct; a client sends a `u32` and the text | `Handle_OP_Emote` |
| `/group` with no group said something | `groups.rs` `group_chat_from`: silent | `Client::ChannelMessageReceived` (group) |
| `/target` at nobody only rejected | `combat.rs` `handle_melee_target`: "You cannot see your target." (string 303), then the reject | `Handle_OP_TargetCommand` |
| `/who all` showed the wrong client names | `world/src/who.rs` `client_version_summary` (enum 2..=7) | `ClientList::SendWhoAll` |
| `#help` printed plain text | `gmcmd.rs` `command_help`: every name a silent saylink | `command_help` |
| `#set level` / `#level` | `gmcmd_cmds.rs` `client_set_level`: level glow (`SendLevelAppearance`), tribute update, skills above the new cap lowered, told (`OP_SkillUpdate`) and saved | `Client::SetLevel`, `SetLevel` command |
| `#set level` as a GM over the dev-tools window | `mob_info.rs` `display_info` only for a GM with `World:EnableDevTools` | `Client::IsDevToolsEnabled` |
| `#hideme` left the GM targeted | `spell_melee.rs` `remove_from_targets` clears a player's target too | `Mob::RemoveFromHateList` |
| `#set mana_full`, `#set endurance_full` | `set_full_cmd`: "Set <who> to full Mana (n)." and NPCs | `SetManaFull`, `SetEnduranceFull` |
| `#setskill`, `#set skill` text | `set_skill_cmd` | `SetSkill` |
| `#damage` | `cmd_damage` through the melee damage path, hand to hand (damage type 4) | `command_damage` |
| `#spawn` result | race, class and gender named, the weapon, merchant and body type lines and "New NPC spawned!" | `NPC::SpawnNPC` |
| `#set last_name` | `set_last_name` sends the 200 byte `OP_GMLastName` (the 196 byte packet was refused by the encoder) | `Mob::SetSurname` |
| `#set language` | message 449 | `SetLanguage` |
| `#set haste`, `#set texture`, `#show timers` | "%" (not "%%"), "Yourself" | the command texts |
| `#interrogateinv` | colours (Default for headers, Gray for items) | `command_interrogateinv` |
| `#tune` help | 60 lines | `command_tune` |
| `#find bot` | only with `Bots:Enabled` | `FindBot` |
| `#show stats` / `#show aggro` of a player | the resist maximums are `GetMaxResist()` plus the cap mods (500 and up), not 255 | `Client::GetMaxMR` ... |
| `#kill` on an NPC | `Death(this, 0, SPELL_UNKNOWN, HandtoHand)`: the NPC its own killer, no spell, damage type 4, no damage; a death packet with `SPELL_UNKNOWN` no longer names a spell | `Mob::Kill`, `Mob::Death` |
| `#set exp exp` | the gain and loss messages, the level messages and the GM line (`death::set_exp`) | `Client::SetEXP` |
| `#set level` saved nothing | the lowered skills are saved with the character | `Client::SetSkill` |
| `#npcspawn create` then `delete` | the NPC takes the new NPC type id, so `delete` removes the rows `create` made (and not the type it was copied from) | `ZoneDatabase::CreateNewNPCCommand` |
| an NPC's death to the GMs | `CombatRecord::Stop` logs its summary (the `[CombatRecord] [Stop] [Summary] ...` line goes to the GMs' say when the settings say so) | `CombatRecord::Stop` |
| a GM's `/camp` saved nothing: the character stayed connected until its stream dropped, and above status 100 it was then removed without a save | `client_process.rs` `handle_camp` disconnects after `on_disconnect`, so the end of `Client::Process` saves | `Client::OnDisconnect` ends in `Disconnect()` |
| `#set exp aa`, `#set aa_exp aa` only wrote the number: no message, no ability points | `gmcmd_cmds.rs` `gm_set_aa_exp` calls the zone's `Client::SetEXP` | `set_exp.cpp`, `set_aa_exp.cpp`, `Client::SetEXP` |
| `#show aggro` of a scaled NPC | the `modify_stat_<name>` variables `ScaleNPC` sets are kept: the " *" after a scaled stat; run and walk speed printed as integers | `NpcScaleManager::ScaleNPC`, `Mob::DisplayInfo` |

Each row has a unit test next to its code (`cargo test -p rust-zone --lib`, `-p eq-rof2`, `-p rust-world`).


## Upstream bugs the scenarios met (not Rust bugs; the Rust has a guard)

- `#loc` with no map loaded: `command_loc` runs `zone->zonemap->CheckLoS` 1000 times before it asks whether there is a map, so
  it crashes a zone that has none (the harness has no maps). The Rust zone prints the location and "Map not loaded for this
  zone."; the line is not in the tables.
- `#npccast <name> <spell>` with a name that is not in the zone: the C++ dereferences the null mob and crashes the zone; the
  Rust zone says "Entity <name> was not found". Not in the tables.
- `#npcloot show` (and the other `#npcloot` forms) on an NPC that has no loot table crashes the C++ zone; the Rust zone answers.
  Not in the tables.
- `#castspell 99999`: the C++ reads a spell past the end of its table and casts whatever is there; the Rust zone says
  "Invalid Spell ID.".

## Open

- **Database after the scenario** (`DB_KNOWN`): `gmg` (status 50) ends with the GM flag set in the C++ rows and clear in the
  Rust ones, deliberately: the Rust zone counts a saved GM flag only on an account of status 80 and over (`client_packet.rs`),
  upstream trusts it. `gmz`: the experience of `#killallnpcs` differs by a little (the order in which the C++ kills the NPCs is
  that of an `unordered_map`).

- **Saylinks and item links in GM replies.** The C++ writes a command's results with saylinks (`#list`, `#find`, `#show`, `#set ...`
  "is now located under", `#summonitem`, `#giveitem`, ...); the Rust zone writes plain text (`gmcmd.rs`, "Not ported: saylinks in
  messages"; only `#help` is ported). Such steps are counted as `saylinks` in the `GMSUM` line and listed, **not failed**: they
  also hide any other difference inside them. Porting them is one change per command (`data_bucket::saylink_text`).
- **The entity info window** (a GM over `GMMgmt` with dev tools targeting something): the `Hp Regen` of a player the C++ has
  not computed yet reads 0.
- **`#show xtargets`** prints a heap address in the C++; **`#show zone_status`** prints ports and a process id.
- **`#reload rules`** (the C++ tells every GM "Rules reloaded for PID ..."), **`#path`** (silent in the C++ without a navmesh).
- **`#zone` / `#goto` to another zone** is not played (it needs a second zone process in the harness).
- **The kick of the C++ player** after `#level 0` / `#level 255` (a level above the rule's maximum): upstream `Client::SetLevel`
  takes any `uint8`; the sweep does not use them.

