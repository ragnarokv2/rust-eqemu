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

Every window has a `zone-in` DIFF of the same two kinds (see the first two rows of *Open*); `qapi` is DIFF in all five windows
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

### Open (a real divergence, left, with the reason)

1. **Entity-variable events of an NPC's stats** (every NPC, at spawn): the C++ NPC constructor sets `modify_stat_accuracy`,
   `_slow_mitigation`, `_atk`, `_mr`, `_cr`, `_fr`, `_pr`, `_dr`, `_min_hit`, `_max_hit`, `_avoidance`,
   `_heroic_strikethrough` through `SetEntityVariable`, which raises `EVENT_ENTITY_VARIABLE_SET` (24 events per NPC) before
   `EVENT_SPAWN`; Rust raises none. Present in every window that spawns an NPC (`zone-in`, `spawn calls`). Not ported: the
   values are the scaled stats (`NPC::ScaleNPC` / `LoadNPCStats`), needs a look at each; a script that logs entity
   variable events would see them.
2. **`quests/<zone>/zone.lua` hears the zone's first spawns** in Rust (`event_spawn_zone` for the zone controller and the
   NPCs of the first load); the C++ zone script is loaded after them (only `global_zone.lua` hears them). Not changed.
3. **Async calls stay deferred** (read-after-write and nesting of the events they raise): client `AddEXP` / `SetEXP` /
   `AddAAPoints` / `SetAAPoints`, `AddMoneyToPP` / `TakeMoneyFromPP` / `AddPlatinum`, `SummonItem` / `RemoveItem` / `NukeItem`,
   `SetSkill`, `SetLanguageSkill`, `ScribeSpell`, `SetZoneFlag`, `SetBindPoint`, `SetAFK`, a client's `SetLevel`,
   `SetPVP`; NPC `Damage`; `Signal` / `eq.signal` (the signal reaches the NPC after the script, C++ inside the call: `signals`
   ORDER); `eq.spawn2` / `unique_spawn` / `eq.depop*` (C++: the NPC exists, with its name, level, heading and its
   `EVENT_SPAWN` / `EVENT_SPAWN_ZONE` / `EVENT_DESPAWN` raised inside the call; Rust: an empty handle until the event
   returns, `spawn2: <mob > h=0 lvl=0` against `<mob Qspawn> h=90 lvl=5`). Reason: see *The execution model*.
4. **`event_exp_gain` / `event_level_up` / `event_level_down` and the level packets**, which C++ fires inside `AddEXP` /
   `SetLevel`, come after the script in Rust (`qevents` `level`, `qorder` `chat order`).
5. **The kill** (`qevents` `kill`): fixed. `EVENT_DEATH` / `EVENT_DEATH_COMPLETE` name the killing spell (it was always 0),
   `e.corpse` answers to the corpse's name, the NPC's own script gets no `e.killed`, and a blow that kills before the next AI
   pass is in the combat record (`combat_start_time`, `damage_received` were 0)
   (`quest_snap_tests::a_death_event_names_the_spell_the_corpse_and_the_combat`). `EVENT_HATE_LIST` and an NPC's
   `EVENT_TARGET_CHANGE` are raised (the hate list ones at the next quest pass, `quest_prox.rs`). The differential has not
   been run again for this window.
6. **`EVENT_CAST_BEGIN`**: fixed. An NPC's script cast raised it and `EVENT_CAST` carries `target` already; the AI's own
   casts raise it now too (`npc_spells::tests::an_npcs_ai_cast_raises_the_cast_begin_event`).
7. **Simultaneous timers** fire in another order (`qdata` `timers`, `qevents` `timers`: `t_once` and `t_resume` due in the
   same pass; C++ goes through `QTimerList` in insertion order).
8. **`Mob` getters of a client or NPC** (`qapi` `api mob`): `GetActSpell*`, `GetActDoTDamage`, `CanBuffStack`,
   `CheckHealAggroAmount`, `GetLevelCon(a, b)`, `IsImmuneToSpell(spell, caster)` give 0 / -1 / false / 6 where C++ gives 1 /
   0 / 12 / 10 / true for the probe's arguments (spell 1, level 1: spell and level formulas not ported for these getters);
   `GetWalkspeed` / `IsTrackable` of a client 0 / false (12 / true). Fixed since: `GetMR` .. `GetDR` answer the totals the
   resist checks use (a client's were 0; `quest_snap_tests::resist_getters_answer_the_totals_the_zone_uses`).
9. **`Client:GetRawSkill(0)`** 10 (Rust) against 125 (C++, after the zone-in's skill pass); **`Client:GetPotionBeltItemName(23)`** is
   an error in C++ (a slot out of range) and "" in Rust (kept: a guard).
10. **Rust bindings upstream 1d9cb5c does not have**: `Client:Ding`, `Client:Faction` (PEQ's `client_ext.lua` defines both),
    `NPC:SignalNPC`, `NPC:GetFirstLootSlotByItemID`, `NPC:GetLootItemIDBySlot`; and `NPC:GetSpellFocusDMG` /
    `GetSpellFocusHeal` / `Mob:SeeImprovedHide` take no argument in Rust where C++ needs one. Public main should match
    upstream; the PEQ server loads its own `lua_modules`, so removing the natives is a decision for the maintainers.
11. **`eq.get_recipe_name(1)`** is "" in Rust only because the harness's Rust copy of the database lacks `tradeskill_recipe`
    (harness gap, not a zone bug).
12. **Client resists, hate-list userdata**: C++ hands `Lua_HateList` / `Lua_NPC_List` userdata, Rust a table with `entries`;
    the probe prints both as `<list n>`, so scripts that use `.entries` work on both and `type()` differs.
13. The **equip step** of `qevents` (`move_item_slot(23, 1)`, an earring to the left ear) is SAME on both stacks: both
    answer `Inventory Desyncronization detected` (the bot's move is refused on both; no `EVENT_EQUIP_ITEM_CLIENT`), so the
    equip events are not compared yet; the seeded item or the move needs fixing.
14. Not written: task events (`EVENT_TASK_*`), `event_click_door` / `event_loot` / `event_item_click` with a clickable item,
    proximity and `aggro_say`, waypoints, encounters, group events, `EVENT_DISCOVER_ITEM`, fishing/foraging, merchant events.
