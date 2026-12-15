# DIFF_GM: GM commands, status gates and player chat, C++ against Rust

`tests/diff_gm/` (in the `diff_cpp` test binary) plays scripted sessions of two bots on the vanilla C++ zone (upstream
1d9cb5c, Lua on, Perl off) and then on the Rust zone, on the same scratch copy of the PEQ database, and compares what
each bot received **per step**: one step is one thing typed (a `#` command or a client action), and the packets of a
step are compared per opcode after the masks. A step is SAME when every kind of packet agrees in count and in body.

```
EQBOT_GM=1 cargo test -p eq-bot --test diff_cpp diff_gm:: -- --nocapture --test-threads 1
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
| `diff_gm_commands_of_a_gm` | status 250 | help, `#list`, `#find` (every kind and the old `#finditem`-style aliases), `#show` (self, an NPC, another player), `#set` (level, hp, mana, endurance, haste, gender, race, texture, last name, anon, exp, aa points, flymode, animation, pvp, language, bind point, time, weather, date, skills, gm, god mode, frozen) and their old names (`#level`, `#heal`, `#gm`, `#invul`, `#hideme`, `#setskill`), another player (`#summon`, levels, hp, items, money, `#peekinv`), `#summonitem`, `#castspell`, memorise and scribe, what acts on an NPC target (`#damage`, `#stun`, `#npcsay`, `#ai`, `#scale`, `#size`, `#feature`, `#appearance`, `#doanim`, `#dye`, `#fixmob`, `#npcedit`, `#modifynpcstat`, `#depop`, `#kill`), spawns (`#spawn`, `#npctypespawn`, `#dbspawn2`, `#npcspawn`, `#spawnfix`, `#editmassrespawn`, `#corpse`), the zone (`#zone`, `#goto`, `#peqzone`, `#reload`, bad arguments only), `#ban`, `#suspend`, `#kick`, `#revoke`, `#movechar` on names nobody has, `#killallnpcs`, `#repop`, `#depopzone` | RESULT_GMC |
| `diff_gm_commands_of_a_player` | status 0 | `#help` (four forms), an unknown command and every registered command with no arguments: a command above the status is refused alike, one at or below answers with its usage | RESULT_GMP |
| `diff_gm_commands_of_a_guide` | status 50 | the same list | RESULT_GMG |
| `diff_gm_commands_of_a_gm_admin` | status 100 | the same list (the boundary of the gates at 100 and 150) | RESULT_GMA |
| `diff_gm_player_chat_and_targeting` | status 0, two players | `/say /shout /ooc /auction /group /guild /tell` (to a player and to nobody) and an unknown channel, `/emote`, `/random` (default, equal, reversed and huge bounds), `/target` (an NPC, nobody, self, the other player), `/consider` on NPCs of ten con colours and ten faction standings, on the other player, on self and on a spawn that is not there, `/assist`, `/surname` (accepted, refused by the cooldown, name filter and length), `/afk /anon /role /lfg /sit /stand`, `/inspect` of a player, an NPC and nobody, and a few commands typed by a player | RESULT_GMT |

(The counts of the last full runs are in "Results".)

## Masks (allowed differences, each with its reason in the source)

- The masks of `diff_cpp.rs` and `diff_social` (entity ids, timing and regeneration packets, `NOISE`).
- `OP_RandomReply` result when the bounds differ: a roll (a roll between equal bounds is compared).
- The seconds in "You have been rate limited, you can send more messages in N seconds": each stack's chat limiter clock.
- `PID (n)` in `OP_SpecialMesg` / `OP_OnLevelMessage`: the process id of the zone in a zone's description.
- `cur_hp`, `mana`, `endurance`, `hunger_level`, `thirst_level` columns: a heal and the regeneration clocks.

## Divergences found and fixed in the Rust

Each fix cites the C++ in a comment and has a unit test.

RESULT_FIXES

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

RESULT_OPEN
