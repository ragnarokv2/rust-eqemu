//! The second half of the g7c Lua scenarios (the first half is in coverage.rs), in one test binary; serialised by common::SERIAL.
//! Run them with `cargo test -p eq-bot --test bundle_g7c -- --nocapture`.

#[allow(dead_code, unused_imports)]
mod common;
#[path = "g7c/lua_client_book.rs"]
mod lua_client_book_g7c;
#[path = "g7c/lua_client_calls.rs"]
mod lua_client_calls_g7c;
#[path = "g7c/lua_client_dz.rs"]
mod lua_client_dz_g7c;
#[path = "g7c/lua_client_kick.rs"]
mod lua_client_kick_g7c;
#[path = "g7c/lua_client_msgs.rs"]
mod lua_client_msgs_g7c;
#[path = "g7c/lua_client_shared_task.rs"]
mod lua_client_shared_task_g7c;
#[path = "g7c/lua_client_task_selector.rs"]
mod lua_client_task_selector_g7c;
#[path = "g7c/lua_db_random.rs"]
mod lua_db_random_g7c;
#[path = "g7c/lua_hate_bots.rs"]
mod lua_hate_bots_g7c;
#[path = "g7c/lua_inventory.rs"]
mod lua_inventory_g7c;
#[path = "g7c/lua_item.rs"]
mod lua_item_g7c;
#[path = "g7c/lua_item_inst.rs"]
mod lua_item_inst_g7c;
#[path = "g7c/lua_mob_area.rs"]
mod lua_mob_area_g7c;
#[path = "g7c/lua_mob_buffs.rs"]
mod lua_mob_buffs_g7c;
#[path = "g7c/lua_mob_hate.rs"]
mod lua_mob_hate_g7c;
#[path = "g7c/lua_mob_look.rs"]
mod lua_mob_look_g7c;
#[path = "g7c/lua_mob_misc.rs"]
mod lua_mob_misc_g7c;
#[path = "g7c/lua_mob_npc.rs"]
mod lua_mob_npc_g7c;
#[path = "g7c/lua_npc_handin.rs"]
mod lua_npc_handin_g7c;
#[path = "g7c/lua_npc_more.rs"]
mod lua_npc_more_g7c;
#[path = "g7c/lua_npc_state.rs"]
mod lua_npc_state_g7c;
#[path = "g7c/lua_npc_wander.rs"]
mod lua_npc_wander_g7c;
#[path = "g7c/lua_object.rs"]
mod lua_object_g7c;
#[path = "g7c/lua_packet.rs"]
mod lua_packet_g7c;
#[path = "g7c/lua_raid.rs"]
mod lua_raid_g7c;
#[path = "g7c/lua_script_kill.rs"]
mod lua_script_kill_g7c;
#[path = "g7c/lua_spawn.rs"]
mod lua_spawn_g7c;
#[path = "g7c/lua_spell_finished_mana.rs"]
mod lua_spell_finished_mana_g7c;
#[path = "g7c/lua_spell.rs"]
mod lua_spell_g7c;
#[path = "g7c/lua_stat_bonuses.rs"]
mod lua_stat_bonuses_g7c;
#[path = "g7c/lua_tables.rs"]
mod lua_tables_g7c;
#[path = "g7c/lua_zone_class.rs"]
mod lua_zone_class_g7c;
