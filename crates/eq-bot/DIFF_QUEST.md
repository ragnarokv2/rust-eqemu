# The quest system, C++ against Rust (`tests/diff_quest/`)

Lua only: the C++ oracle is built with Perl off (`diff/build-linux.sh`), so Perl is out of scope. Four scenarios of the
`diff_cpp` harness, each a `kind` (`qorder`, `qevents`, `qapi`, `qdata`; one test each, `EQBOT_QUEST=1` to run them):

```
EQBOT_QUEST=1 cargo test -p eq-bot --test diff_cpp diff_quest -- --nocapture --test-threads 1
EQBOT_QUEST=1 EQBOT_RUST_ONLY=1 ...      # the Rust stack alone: every line the scripts logged is printed as QRUST
```

(`EQBOT_RUST_ONLY` needs `EQEMU_SERVER_DIR`, and `EQBOT_CPP_BIN` / `EQBOT_CPP_SRC` set to anything. It is how the probe
scripts were developed; it compares nothing.)

## How a scenario compares

The scripts do not talk to the player. `lua/dq.lua` (written into `lua_modules/` of both stacks) appends every line a
script wants compared to `qlog.txt` in the stack's own folder; the bot drives the zone (say, target, equip, kill, camp)
and the harness cuts the file into **windows**. `asserts` compares the windows of the two stacks line by line
(`QWIN` = SAME / ORDER (the same lines in another order) / DIFF; `QDIFF` lines say which lines only one side has) and
next to them the chat and effect packets the player received (`WATCHED` ops, `PKT-*`), and for `qdata` the rows of
`data_buckets` (`notes`). `EVENT_TICK` lines are dropped (the six-second timer: when it falls in a window is timing).
A corpse's entity id is masked. No other mask.

Every NPC and player script of the scenario is generated from `events.txt`, the 148 names of upstream's `LuaEvents[]`
(`lua_parser.cpp:64`): `global_player.lua`, `global_npc.lua`, `global_zone.lua`, `<zone>/player.lua`, `<zone>/zone.lua`
and one script per NPC define a handler for every event that logs `tag event {every field of e}` (an entity as its
name, an item as `name#id`). The NPC `Qprobe` also runs `q:<command>` said to it (`lua/dq_cmds.lua`, `lua/dq_data.lua`).
The zone holds only the scenario's NPCs: `Qprobe` (the driver), `Qvictim` (5 hit points, one loot item) and `Qspawn`
(a type for `eq.spawn2`).

| scenario (test) | what it does |
|---|---|
| `qorder` (`diff_quest_read_after_write`) | ~100 *read, write, read* probes of Client, NPC, `eq.spawn2/depop`, data bucket, quest global and timer calls, one to an event; a chat/effect interleaving whose packet order is compared |
| `qevents` (`diff_quest_event_coverage`) | zone-in, hail, target, equip/unequip, timers, level, a spell cast on the player, kill, camp: every event of every script type, in order, with its fields |
| `qapi` (`diff_quest_api_return_values`) | every zero-argument getter of Client/Mob/NPC/Entity/`eq.*` of upstream's headers (`getters_*.txt`, generated from `lua_*.h` / `lua_general.cpp`) and 179 `eq.*` getters, ~250 Client/Mob/NPC getters with simple arguments (`getters_*_args.txt`); a call that errors prints `ERR` |
| `qdata` (`diff_quest_timers_signals_buckets_spawns_globals`) | timers (set, pause, resume, stop, replace; on the NPC, a client and another NPC), signals, data buckets with expiry (client, NPC, zone), `eq.spawn2` / `unique_spawn` / depop timers, quest globals |

## The execution model: reads after writes (the death worker's open item)

The Rust quest engine runs the Lua on a thread of its own, reading a *snapshot* of the entities the event names; what a
script asks for was queued as an `Action` and applied by the zone after the script returned. C++ acts inside the call.
Two visible differences: a script that reads right after a write saw the old value, and chat came out ahead of the
effects of the calls before it (`Say` / `Message` were applied at the return, `AddEXP`, items and the rest at the next
`quest_flush`).

**Changed** (`crates/zone/src/quest.rs` `ThreadHost::push`, `quest_api.rs` `quest_apply_now`, `mob_op_is_sync`):
the engine thread already asks the zone thread to run closures while it waits (`ThreadHost::ask`). An action the zone can
do synchronously is now done there at once, and the entities it touched are read again into the script's snapshot:
chat (`Say`, `Shout`, `Emote`, `Message`), the entity and zone variable writes, every `MobOp` that `quest_do` does not
await (and the `Set*` keys that `quest_mob_set_async` does not handle itself), NPC `SetHP`, NPC `SetLevel`, `GMMove`.
Once an action that needs the database is queued, everything after it in the same event queues too, so the script's
own order holds. Unit tests: `quest_mob_ops::tests::a_script_reads_what_it_just_wrote_and_chats_in_its_own_order` and
`the_async_set_keys_are_the_arms_of_quest_mob_set_async` (the list of async keys is checked against the source).

**Not changed, and why.** What stays queued is exactly what awaits: `AddEXP` and level changes of a client
(`client_exp_changed`, tribute, saves), `SummonItem`, `AddMoneyToPP` / `TakeMoneyFromPP` (the currency save),
`Damage` / `Kill` (death), spawns and depops, skill, spell scribe, zone flags, bind point, `SetPVP`..., and the events
those raise (`EVENT_EXP_GAIN`, `EVENT_LEVEL_UP`, ...: C++ fires them *inside* the call, Rust after the script). The zone
is a single thread on a current-thread runtime and the engine's request is a synchronous closure (`Back::Ask`):
`block_on` of the database write from inside it would wait on a reactor that the blocked thread is supposed to drive, and
a quest event raised from inside such a closure finds `Server::quests` taken by the running event (`quest_call` answers
empty). So an op is only run at once when it neither awaits nor raises an event (`MOB_SET_ASYNC` also lists the three
sync keys that raise `EVENT_SKILL_UP` / `EVENT_SPELL_FADE`; `BuffFade*` waits). Making the rest immediate means splitting
each into a synchronous part (the state, the packets) and a queued part (the saves), and an events queue that the engine
drains when its script returns: per-op work, listed under *Open*.

## Result

Not played against the C++ yet: the oracle (`diff/build-linux.sh`, upstream 1d9cb5c) was not built in the session that wrote
this (the build step was not permitted), so there are no SAME / DIFF counts. What was run is the Rust stack alone
(`EQBOT_RUST_ONLY=1`), which checks the scripts and shows what the Rust engine does; the lines that follow from it are
*candidates* that the C++ run confirms or drops:

- the read-after-write list of `qorder` before the change: every probe read its old value (`AddEXP 3000000 -> 3000000`,
  `SetHP`, `TempName`, `ChangeSize`, `SetRace`, `SetEntityVariable` ...); after it, the NPC and client `Set*` probes that
  are synchronous read the new value (`NPC SetHP 1000000 -> 5`, `Heal 5 -> 1000000`, `SetGM false -> true`, `SetRace 1 -> 2`,
  `SetGender`, `SetInvul`, `SetEndurance`), the async ones still read the old one;
- chat order: `Say`, `Message`, `Emote`, `Shout` between `AddEXP` / `SummonItem` / `AddMoneyToPP` / `SetLevel` came out
  all first, the effects after (the packet window of `qorder`);
- `eq.spawn2` hands back an NPC of a reserved id whose name, level and heading read empty until the event returns
  (`spawn2: <mob > h=0 lvl=0`); `eq.depop_all(type)` followed by `GetNPCByNPCTypeID` still finds the NPC;
- `EVENT_SIGNAL` of `eq.signal(type, n)` and `Mob:Signal` reaches the NPC after the script returned, not inside the call;
- `get_data_remaining` of a bucket without expiry is `0 - now` (negative): upstream does the same (`DataBucket::GetDataRemaining`,
  `data_bucket.cpp:498`), so it is a match;
- all 436 getters of `qapi` exist in Rust (no `ERR`): the values are what the oracle run has to compare;
- the equip step of `qevents` (`move_item_slot(23, 1)`, an earring from slot 23 to the left ear) draws `Inventory
  Desyncronization detected` from the Rust zone and no `EVENT_EQUIP_ITEM_CLIENT`: either the harness's move is wrong
  or the zone refuses it; to be checked against the C++ run.

## Open

- the C++ run of the four scenarios (SAME / DIFF counts, every divergence fixed with its unit test or listed here);
- the async quest calls above (read-after-write and the nesting of the events they raise);
- scenarios not written: task events (`EVENT_TASK_*`), `event_click_door` / `event_loot` / `event_item_click` with a
  clickable item, proximity and `aggro_say`, waypoints, encounters, `eq.set_proximity`, `Client:Signal` of the zone-wide
  forms, group events (`EVENT_GROUP_CHANGE`), `EVENT_DISCOVER_ITEM`, fishing/foraging, merchant events.
