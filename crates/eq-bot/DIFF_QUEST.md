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

## Result (C++ 1d9cb5c built with `diff/build-linux.sh`, Rust at this branch; 26 windows)

| scenario | SAME | ORDER | DIFF |
|---|---|---|---|
| `qorder` | 1 | 0 | 5 |
| `qevents` | 3 | 1 | 5 |
| `qapi` | 0 | 0 | 5 |
| `qdata` | 2 | 2 | 2 |
| total | 6 | 3 | 17 |

Every window had a `zone-in` DIFF of the same two kinds (both fixed since, see below); `qapi` is DIFF in all five windows
because each holds a few of the divergences below. The `qevents` fight is the oracle's known flake (`DIFF.md`): when the
C++ melee does not kill `Qvictim` within 25 s, `Qprobe` kills it by script (`q:kill`).

### Fixed (Rust matches the C++ now; each with a unit test)

| divergence found | fix | test |
|---|---|---|
| a script that reads right after a write sees the old value, and chat comes out ahead of the effects of the calls before it (`AddEXP 3000000 -> 3000000` against C++ `-> 3000068`; all `Say`s first, the effects after) | `crates/zone/src/quest.rs` `ThreadHost::push`, `quest_api.rs` `quest_apply_now`: chat, variable writes, sync `MobOp`s, NPC `SetHP` / `SetLevel` / `GMMove` run on the zone thread at once (see *The execution model*) | `quest_mob_ops::tests::a_script_reads_what_it_just_wrote_and_chats_in_its_own_order`, `the_async_set_keys_are_the_arms_of_quest_mob_set_async` |
| `eq.set_timer(name, ms)` on a running timer restarted *and changed its period*; C++ `Timer::Start(ms, false)` (questmgr.cpp:593, common/timer.cpp:108) starts one run of `ms` and keeps the period after it (60000 then 700: C++ fires at 700 ms and then every 60 s, Rust fired every 700 ms); `get_timer_duration` is the run in progress | `eq-quest-lua/src/lib.rs` `QTimer::current` | `eq-quest-lua` `setting_a_running_timer_again_keeps_the_period_it_had` |
| `Mob:DeleteBucket` handed back a bool; `Lua_Mob::DeleteBucket` is void | `data_api.rs` | `delete_bucket_returns_nothing_and_the_discipline_slot_search_starts_where_asked` |
| `Client:GetNextAvailableDisciplineSlot(start)` ignored its argument (spells.cpp:7194) | `mob_misc_api.rs` | same test |
| `eq.get_guild_name_by_id(id)` of a guild that does not exist answered "" (C++ `GuildManager::GetGuildName`: "Invalid Guild") | `zone/src/data_bucket.rs` | the name lookup test of that file (database test, `EQEMU_SERVER_DIR`) |
| a client read as size 0, textures 0, body type 0, base size 6 (`GetSize`, `GetTexture`, `GetHelmTexture`, `GetBodyType`, `GetBaseSize`): C++ 6, 255, 255, 1, 0 | `quest_api.rs` `client_info`, `quest_mob_get.rs` | `quest_mob_ops::tests::a_client_reads_as_a_sized_humanoid_with_no_textures` |

### Fixed on 2026-12-22 (checked again with the differential; each with a unit test)

| divergence | fix |
|---|---|
| the `modify_stat_*` variables of a scaled NPC raised no `EVENT_ENTITY_VARIABLE_SET` | `zone_npcs.rs` `store_modified_stats` |
| `zone.lua` heard the spawns of a zone boot (C++ spawns them before `is_zone_loaded`; `global_zone.lua` alone hears them) | `Quests::set_loaded`, `zone_events.rs` |
| `EVENT_DEATH` / `DEATH_COMPLETE` spell 0; `e.corpse` read as the NPC; the NPC's script got `e.killed`; a kill by one blow had `combat_start_time` and `damage_received` 0 | `quest.rs` `quest_npc_death_complete`, `death.rs` `apply_damage` |
| the zone controller's `EVENT_DEATH_ZONE` read `e.killed` as the corpse | `zone_controller.rs` `zone_controller_for` |
| no `EVENT_HATE_LIST` for a dying NPC's list (neither "left", nor "joined" for a kill before the next quest pass) | `quest_prox.rs` `quest_npc_hate_wiped` |
| `event_aggro` and `event_attack` ran, and an NPC's NPC kill ran `event_npc_slay`: upstream's `ConvertLuaEvent` (lua_parser.cpp:1583-1605) runs no Lua for the first two and `event_slay` for the third. A player's death raised `EVENT_NPC_SLAY` as well as `EVENT_SLAY`. A server can keep the Perl names (`ZoneHooks::lua_own_event_names`, docs/plugins.md) | `eq-quest-lua` `Event::converted`, `death.rs` |
| an NPC's AI cast raised no `EVENT_CAST_BEGIN` | `npc_spells.rs` `npc_begin_cast` |
| `GetMR` .. `GetDR` of a client 0, of an NPC without its buffs | `quest_mob_get.rs` |
| `GetLevelCon(my, other)` took `my` as the other level; `IsTrackable` / `GetWalkspeed` of a client false / 0 | `quest_mob_get.rs`, `run_speed.rs` |
| a charm, its end, a memory blur and the leash or evade left the end of the fight to the next AI pass (never for a pet) | `ai.rs` `npc_wipe_hate_list` |
| `EVENT_DAMAGE_GIVEN` / `TAKEN` always `is_avoidable`, no `buff_slot`; a direct spell raised `EVENT_COMBAT` after them | `quest_mob_query.rs`, `death.rs` |

The old entry for the kill also named `EVENT_TARGET_CHANGE` of the victim and `EVENT_DAMAGE_GIVEN` / `TAKEN` for its own
blows: the two stacks' `qevents` `kill` window holds the same lines now (ORDER, item 8), so neither differs there.

### Open (a real divergence, left, with the reason)

1. **Async calls stay deferred** (read-after-write and nesting of the events they raise): client `AddEXP` / `SetEXP` /
   `AddAAPoints` / `SetAAPoints`, `AddMoneyToPP` / `TakeMoneyFromPP` / `AddPlatinum`, `SummonItem` / `RemoveItem` / `NukeItem`,
   `SetSkill`, `MaxSkills` (the `api client` window reads `GetRawSkill(0)` 10 against 125 because of it), `SetLanguageSkill`,
   `ScribeSpell`, `SetZoneFlag`, `SetBindPoint`, `SetAFK`, a client's `SetLevel`, `SetPVP`; NPC `Damage`; `Signal` /
   `eq.signal` (the signal reaches the NPC after the script, C++ inside the call); `eq.spawn2` / `unique_spawn` /
   `eq.depop*` (C++: the NPC exists, with its name, level, heading and its `EVENT_SPAWN` / `EVENT_SPAWN_ZONE` /
   `EVENT_DESPAWN` raised inside the call; Rust: a handle with its id and nothing else until the event returns). Reason:
   it is one design decision, how an event runs database work and nested events while the engine waits (see *The
   execution model*), not a fix per call.
2. **`event_exp_gain` / `event_level_up` / `event_level_down` and the level packets**, which C++ fires inside `AddEXP` /
   `SetLevel`, come after the script in Rust (`qevents` `level`, `qorder` `chat order`). The same decision as 1.
3. **Simultaneous timers** in another order (`timers` windows): `t_once` (2500 ms) and the third run of `t_resume`
   (800 ms) fall due about 100 ms apart after drift, and both stacks walk their timer lists in insertion order. Timing.
4. **Getters asked about spell 1** (`qapi` `api mob`): `GetActSpell*`, `GetActDoTDamage`, `CanBuffStack`,
   `CheckHealAggroAmount`, `IsImmuneToSpell` answer 0 / -1 / false where C++ gives 1 / 0 / 12 / true. Spell 1 is no
   spell (`IsValidSpell` starts at 2): C++ reads an empty record, Rust finds no spell. Left.
5. **`Client:GetPotionBeltItemName(23)`** is an error in C++ (a slot out of range) and "" in Rust (kept: a guard).
6. **Rust bindings upstream 1d9cb5c does not have**: `Client:Ding`, `Client:Faction` (PEQ's `client_ext.lua` defines both),
   `NPC:SignalNPC`, `NPC:GetFirstLootSlotByItemID`, `NPC:GetLootItemIDBySlot`; and `NPC:GetSpellFocusDMG` /
   `GetSpellFocusHeal` / `Mob:SeeImprovedHide` take no argument in Rust where C++ needs one. Public main should match
   upstream; the PEQ server loads its own `lua_modules`, so removing the natives is a decision for the maintainers.
7. **Hate-list and NPC-list userdata**: C++ hands `Lua_HateList` / `Lua_NPC_List` userdata, Rust a table with `entries`;
   the probe prints both as `<list n>`, so scripts that use `.entries` work on both and `type()` differs.
8. **Order of `event_hate_list`** (`qevents` `kill`, ORDER): C++ raises "joined" inside `AddToHateList`, before
   `event_combat`; here the list's changes are read at the next quest pass or at the death, so it comes after.
9. **A script's `Mob:Damage`** (`qorder` `npc calls`): C++ raises `event_hate_list` (joined and left) and
   `event_target_change` for the damaged NPC; here the script's damage puts nobody on the hate list first, so neither is
   raised. (`is_avoidable` was wrong too: fixed.)
10. The **equip step** of `qevents` (`move_item_slot(23, 1)`, an earring to the left ear) is SAME on both stacks: both
   answer `Inventory Desyncronization detected` (the bot's move is refused on both; no `EVENT_EQUIP_ITEM_CLIENT`), so the
   equip events are not compared yet; the seeded item or the move needs fixing (harness).
11. Not written: task events (`EVENT_TASK_*`), `event_click_door` / `event_loot` / `event_item_click` with a clickable item,
    proximity and `aggro_say`, waypoints, encounters, group events, `EVENT_DISCOVER_ITEM`, fishing/foraging, merchant events.
12. **A pet gets no `EVENT_COMBAT`** at the end of a fight (nor at its start): the AI pass that keeps an NPC's combat event
    does not run pets. C++ raises 0 at a charm break of a fighting pet; here the next fight's 1 comes without it.
13. **An entity variable event sees the new stat**: `ModifyNPCStat` and `ScaleNPC` change the stat and then raise the
    event; C++ raises it from `SetEntityVariable`, before the change. One NPC's events also stop after 64 until the queued
    actions have run (a handler that changes stats on its own events recurses without end upstream).
