# Uncalled items

A one-time pass (2026-12) over functions, constants and structs of the port that nothing called, or only tests did,
compared with upstream EQEmu/Server 1d9cb5c. Found with the compiler's dead code lint on a scratch copy with `pub`
made `pub(crate)`, and a scan by name. C++ paths are upstream's. "Kept" means: `pub` (or harmless), a private overlay
may use it, so it was not removed.

## Connected: the C++ does it and the port did not, or did it differently

| Name / behaviour | C++ callers | Outcome |
|---|---|---|
| `bot_set_endurance` | zone/spells.cpp:2772-2776 (`Bot::SetEndurance`, bot.cpp:6944) | fixed: a bot pays the endurance of what it casts; the function was inlined there |
| `is_in_buyer_space` stall arcs | zone/trading.cpp:3157-3215 | fixed: uses eq-map `is_within_circular_arc` / `is_within_square` |
| cross-zone buff target | zone/spell_effects.cpp:10639 | fixed: lands only on the listed mob. `apply_spell_buff` not used (kept) |
| `get_bot_extra_haste_by_id` | zone/bot.cpp:484, mob.cpp:8521-8546 | fixed: a bot keeps its saved extra haste |
| `TaskUpdateFilter` (fish, forage, tradeskill, touch) | zone/task_client_state.cpp:476-537 | fixed: filtered as `CanUpdate` |
| `event_task_before_update` veto | zone/task_client_state.cpp:564-582 | fixed: a quest can veto the step |
| zoning / linkdead guild member | zone/client.cpp:718-722 | fixed: stays shown online |
| drunk speech and `^` commands | zone/client.cpp:8136-8138 | fixed: a bot command is not garbled |
| `GRAVITY_GROUND` (feared levitating player) | zone/fearpath.cpp:362, 397-402 | fixed: runs straight (only the flymode path is tested) |
| `bot_owner_by_entity_id` (buff counters) | zone/spell_effects.cpp:7058-7112 | fixed: a bot's hits use up its owner's hit counters |
| `dz_try_create` GM bypass | zone/expedition_request.cpp:299-315 | fixed in the script path (`create_expedition`): the bypass needs GM status and its message goes to the requester. `dz_try_create` itself still has no caller (kept, `pub`) |
| `is_raid` | zone/dynamic_zone.cpp:99-103 | fixed in the script path: the leader is told when not all party members fit. `dz_tell_leader` is reached only from `dz_try_create` |
| `MAX_ACTIVE_TASKS` | zone/task_client_state.cpp:2038-2063, 2158-2161 | fixed: full task slots send their message |
| script `RefundAA` | zone/aa.cpp:838, lua_client.cpp:1167 | fixed: only refunds; deletes only the rows of the abilities it gives back |
| LDoN hail with a charmed pet (seen on the way) | zone/client.cpp:6874-6895 | fixed: the charm fades and the NPC stays (also not as a pet when a fade script keeps the buff); a follower pet despawns, as SetOwnerID(0) does |
| task touch against an NPC list (seen on the way) | zone/task_client_state.cpp:524-531 | fixed: such a step is not counted |
| cursor queue past 200 (seen on the way) | common/shareddb.cpp `SaveCursor` | the C++ loses the rest; kept in overflow rows (data-loss guard) |

## Removed: no C++ caller, or the port does it elsewhere, and nothing outside could need it

| Name | C++ callers |
|---|---|
| `merc_first_single_target_heal`, `merc_best_group_heal_over_time`, `merc_best_group_complete_heal`, `merc_spells_for_effect_and_target_type`, `SE_COMPLETE_HEAL` | zone/merc.cpp:2596, 2868, 2801, 2909 |
| `merc_try_hide`, `merc_is_standing` | zone/merc.cpp:3757 |
| `bot_do_endurance_upkeep` (the whole `bot/endurance` module) | zone/bot.cpp:6953 |
| `is_valid_sub_type`, `bot_is_at_range`, `bot_trade_add_item`, `bot_equip` | zone/bot.cpp:12972, 7009, 5717, 246 |
| `bot_owner_or_self`, `bot_owner_by_bot_id`, `bot_by_client_owner_and_name` | zone/attack.cpp:1743, 2480; lua_entity_list.cpp:419; bot.cpp:7229-7240 |

`bot_item_slots` and `bot_count_item` are now test-only (`#[cfg(test)]`).

## Kept: zone

| Name | C++ callers | Why nothing calls it |
|---|---|---|
| merc `is_default`, `slot`, `send_merc_assign_packet` | zone/zone.cpp:752, zonedb.h:261, merc.cpp:5746 (never called) | unused accessors |
| `discipline_remaining`, merc_calc `default_size`, `calc_base_mana_regen`, `merc_calc_vitals` | zone/merc.cpp:3653, 140, 537, 133-134 | done elsewhere (`calc_max_vitals`) |
| merc `hp_cap`, `mana_cap`, `end_cap`, `calc_*_regen_cap` | zone/merc.cpp:107-138; bonuses.cpp:73 | caps never applied to a merc upstream; regen caps feed stat windows only |
| merc `is_standing`, `initialize_merc_info`, `merc_mercenary_owner`, `merc_owner_or_self`, `merc_add_item`, `merc_signal`, `merc_send_payload` | zone/client.cpp:266, attack.cpp:3218, zonedb.cpp:2270, 2521, lua_merc.cpp, perl_merc.cpp | same behaviour in quest_merc.rs, merc_mob.rs, the Lua bindings and client_process.rs |
| `merc_update_appearance` | zone/merc.cpp:4683 (commented out) | no caller |
| bot db `get_owner_id`, `get_bot_{class,gender,level,name,race}_by_id` | zone/groups.cpp:1280, 2674, 2675; lua_general.cpp:5440-5494 | same queries elsewhere |
| bot db `update_bot`, `load_item_by_slot`, `load_item_slots` | zone/bot.cpp:3692-3809, bot_database.cpp:1075, 1101 | done in spawn.rs, bot/items.rs, `send_armor_appearance` |
| `UNKNOWN`, `REACTIVE`, `EFFICIENT2`, `base_setting_id_by_name`, `access_of` | common/emu_constants.h:722-748; zone/bot.cpp:12954 | literals used; test helper |
| `SpellCastingChances`, `load_spell_casting_chances` and their counts | zone/main.cpp:412, bot_database.cpp:173-224, 2165 | upstream loads the table and never reads it |
| heal rotation: `creation_time_ms`, `is_consumed`, `is_hot_target`, `target_healing_stats1/2`, `clear_member_pool_head`, `hr_clear_member_pool`, `target_of`, `bot_destroy_heal_rotation`, adaptive / active / ready | zone/heal_rotation.cpp:354, 480, 490, 164; bot.cpp:8034-8101; mob.h:1496 | the rotation code reads the fields directly |
| `has_replay_lockout`, `OP_DZ_SWAP_MEMBERS` | common/dynamic_zone_base.cpp:738, 225-245; zone/lua_expedition.cpp:155 | expedition_api.rs does it |
| `GROUP_ACT_INVITE_INITIAL`, `get_group_by_client_name_mut`, `db_get_leader`, `client_max_hp` | zone/client.cpp:5160, entity.cpp:2164, common/database.cpp:1217, zone/mob.cpp:1537 | done elsewhere (vitals.rs) or unused lookup |
| guilds `GUILD_INVITE_ACCEPT`, `new`, `update_member_online` | zone/client_process.cpp:693-743 | duplicate of the live path |
| `is_task_repeatable`, task `skill_id`, `spell_id`, `get_client_task_info`, `all_active_tasks_mut`, task `new` | zone/task_manager.cpp:641-852, common/tasks.h:129-176, task_client_state.h:148 | read directly, or Rust only |
| `roll_skillup`, `learn_recipe` | zone/tradeskills.cpp:1224-1276, 1669-1719 | done in tradeskills.rs and data_bucket.rs |
| `add_shared_platinum`, `BUY_TRADER_ITEM`, `same_raid` | zone/client_process.cpp:1566, common/eq_packet_structs.h:6386 | done in trade.rs / trader.rs; unused |
| `OP_LF_GUILD_UPDATE`, `OP_WHO_ALL`, `OP_QS_SEND_QUERY`, xtargets `EMPTY` | queryserv/lfguild.cpp:318, common/servertalk.h:183, zone/queryserv.cpp:38, client_packet.cpp:16189 | literal used, or the C++ does nothing |
| 12 leadership constants, `POISON_PROC`, `PET_ON_HOLD` | zone/aa.h, attack.cpp:5161, client_packet.cpp:11548 | literals used; `PET_ON_HOLD` is for clients before UF |
| `refund_unusable_aa`, ai `param`, `LEASH`, `TETHER`, `add_loot_table`, `focus_allows`, `damage_top`, `is_ammo` | zone only; `is_content_flag_disabled` common/world_content_service.cpp:147 | fork API, duplicates, test helpers, replaced |
| inventory `load_inventory`, `get_inventory`, `sockets`, `rules`, `get_in_bag`, `has_item_equipped_by_id`, `augment_ids_by_slot`, `create`, `SLOT_BEGIN`, `slotPowerSource`, `SLOT_INVALID`, item_data `insert` / `len` / `is_empty`, `ITEM_TYPE_LARGE_THROWING` | common/inventory_profile.cpp | test paths, or done in zone_entry.rs and inventory.rs |
| `account_name`, `account_id`, `subscribe_log`, `handle_packet`, `connect_opts`, `set_seed`, `Scripted`, random `new`, `store`, `new_accurate`, `hp`, `apply_spell_buff` | zone/websocket_server.cpp:197-203 for the first two | test accessors, Rust only |
| loop_stats `summary` / `rows`, host `is_empty`, net `ip` / `port` / `next_is`, writer `set_sync` / `lock_character` / `unlock_character` / `order` / `flushes`, `ReloadFile` and the quest reload / start helpers, `instance_slot`, `ask_errors`, `set_instance_backend` | none | Rust only |
| `EmoteMob.id`, barter `created`, aura `icon` / `STATIONARY`, `time_creation`, `to_string` (eqtime) | zone/client_packet.cpp:1313, spawn2.cpp:773 | fields carried, or only logged upstream |

## Kept: world, ucs, server, eq-rof2, eq-map

| Name | C++ callers | Why nothing calls it |
|---|---|---|
| `launcher_restart_zone`, `ZR_RESTART` | world/launcher_link.cpp:175 | `LauncherLink::RestartZone` has no upstream caller |
| `class_name`, `ip2long`, `class_bit`, `offline`, `with_scratch_prefix`, ucs `joined`, server `world_alive`, `is_finished`, `zones` | world/client.cpp:596 (`class_name`) | accessors for tests and overlays |
| world ops `UpdateGM`, `ZAAuthFailed`, `WebInterfaceSubscribe` / `Unsubscribe`, `WhoAll`, `LSInfo`, `ListWorlds`, `PeerConnect`, `EncapPacket`, `WorldListUpdate` / `Remove`, `TriggerWorldListRefresh`, `LSZoneShutdown`, `DoZoneCommand` | no `.cpp` reads them | nothing to handle |
| world ops `ZoneReboot`, `WebInterfaceEvent`, `QSSendQuery`, `SendPlayerEventSettings` | world/zonelist.cpp:696 (`RebootZone`, never called), web_interface.cpp:134, zone/queryserv.cpp:38-108 | no caller, web API not ported, or between zone and queryserv |
| eq-rof2 `ops.rs` (231 generated opcode constants), `from_name`, `NONE`, `register`, `decode_stock`, `has_encoder`, `has_decoder`, `DECODERS`, `ENCODERS`, buf and cereal helpers, item `serialize` | | generated table and library surface |
| eq-map detour and pathfinder constants and helpers, grid pathfinder (`PathfinderWaypoint`, `DaryHeap`), `position.rs` distance / equality helpers, `raycast.rs` accessors, `water.rs` region constants, `in_pvp` | mob_movement_manager.cpp:782, waypoints.cpp:587 | library surface; upstream does not compile the grid pathfinder |

## Open: seen on the way, not changed

- `GetHateDamageTop` ignores its `other` argument (zone/hate_list.cpp:135-143).

## Fixed from this list

| What | C++ | Outcome |
|---|---|---|
| Lua `SignalBotByBotID` and its siblings signal the bots | zone/entity.cpp:5162-5200, lua_entity_list.cpp:480-497 | ported in eq-quest-lua |
| Leaving from the respawn window saves the bind point | zone/client.cpp:771 (`~Client`) | connected in `client_destroy` |
| `#set haste` on a bot target saves the bot's haste | zone/gm_commands/set/set_haste.cpp:30 | connected |
| A bot's feigning owner goes to the feign memory | zone/attack.cpp:3204 | connected |
| Lua `IsSitting` of a walking merc is false | zone/merc.cpp:3914-3921 | script info follows `Merc::IsSitting` |
| API `account_age` / `account_creation` | zone/api_service.cpp:607-608 | filled from `account.time_creation` |
| Zone-line warning: `in_zone_line` and the Unknown Destination cheat report | zone/zone.cpp:2066-2075 | ported in `closest_zone_point` |

Compared and already matching: the rest of `LinkDead()` (zone/client.cpp:4073), the feigned-owner branch of a merc
(zone/attack.cpp:3217-3225, `merc_owner_joins_hate`), the bot follow reset on leaving a group (zone/bot.cpp:4215-4241).

## Not looked at

- Crates outside `zone`, `world`, `ucs`, `loginserver`, `queryserv`, `server`, `eq-rof2` and `eq-map` (such as
  `eq-quest-lua` and `eq-db-repos`) were not scanned.
- The pass covered functions, constants and structs, not unused fields, enum variants or statics as such.
- The fixes above have not been run against the C++ servers (the differential tests).
- A feared levitating player is tested in the flymode path only; the LDoN hail paths for a follower pet and a kept
  buff have unit tests only.
