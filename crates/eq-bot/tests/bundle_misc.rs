//! The GM command, opcode and quest-event scenarios in one test binary; serialised by common::SERIAL.
//! Run them with `cargo test -p eq-bot --test bundle_misc -- --nocapture`.

#[path = "scenarios/bot_bard.rs"]
mod bot_bard;
#[path = "scenarios/bot_commands.rs"]
mod bot_commands;
#[path = "scenarios/bot_commands_more.rs"]
mod bot_commands_more;
#[path = "scenarios/bot_fight.rs"]
mod bot_fight;
#[path = "scenarios/bot_group.rs"]
mod bot_group;
#[path = "scenarios/bot_guard.rs"]
mod bot_guard;
#[path = "scenarios/bot_heal_rotation.rs"]
mod bot_heal_rotation;
#[path = "scenarios/bot_inventory.rs"]
mod bot_inventory;
#[path = "scenarios/bot_leader.rs"]
mod bot_leader;
#[path = "scenarios/bot_lua_buckets.rs"]
mod bot_lua_buckets;
#[path = "scenarios/bot_lua_items.rs"]
mod bot_lua_items;
#[path = "scenarios/bot_lua_misc.rs"]
mod bot_lua_misc;
#[path = "scenarios/bot_lua_spells.rs"]
mod bot_lua_spells;
#[path = "scenarios/bot_lua_timers.rs"]
mod bot_lua_timers;
#[path = "scenarios/bot_path_life.rs"]
mod bot_path_life;
#[path = "scenarios/bot_path_trade.rs"]
mod bot_path_trade;
#[path = "scenarios/bot_path_window.rs"]
mod bot_path_window;
#[path = "scenarios/bot_pet.rs"]
mod bot_pet;
#[path = "scenarios/bot_pull.rs"]
mod bot_pull;
#[path = "scenarios/bot_raid.rs"]
mod bot_raid;
#[path = "scenarios/bot_script.rs"]
mod bot_script;
#[path = "scenarios/bot_spells.rs"]
mod bot_spells;
#[path = "scenarios/bot_stats.rs"]
mod bot_stats;
#[path = "scenarios/bot_zoned.rs"]
mod bot_zoned;
#[allow(dead_code, unused_imports)]
mod common;
#[path = "scenarios/corpse_gate.rs"]
mod corpse_gate;
#[path = "scenarios/gm_commands.rs"]
mod gm_commands;
#[path = "scenarios/gm_destructive.rs"]
mod gm_destructive;
#[path = "scenarios/gm_sub_commands.rs"]
mod gm_sub_commands;
#[path = "scenarios/ldon_play.rs"]
mod ldon_play;
#[path = "scenarios/lua_names_a.rs"]
mod lua_names_a;
#[path = "scenarios/lua_names_b.rs"]
mod lua_names_b;
#[path = "scenarios/lua_names_c.rs"]
mod lua_names_c;
#[path = "scenarios/lua_names_d.rs"]
mod lua_names_d;
#[path = "scenarios/lua_names_e.rs"]
mod lua_names_e;
#[path = "scenarios/lua_names_f.rs"]
mod lua_names_f;
#[path = "scenarios/merc_common.rs"]
mod merc_common;
#[path = "scenarios/merc_fight.rs"]
mod merc_fight;
#[path = "scenarios/merc_gear.rs"]
mod merc_gear;
#[path = "scenarios/merc_hire.rs"]
mod merc_hire;
#[path = "scenarios/merc_path.rs"]
mod merc_path;
#[path = "scenarios/merc_zoned.rs"]
mod merc_zoned;
#[path = "scenarios/opcodes.rs"]
mod opcodes;
#[path = "scenarios/quest_events_g7b.rs"]
mod quest_events_g7b;
#[path = "scenarios/quest_events_more_g7b.rs"]
mod quest_events_more_g7b;
#[path = "scenarios/social_zones.rs"]
mod social_zones;
#[path = "scenarios/uncovered.rs"]
mod uncovered;
#[path = "scenarios/zone_opcodes_g7b.rs"]
mod zone_opcodes_g7b;
#[path = "scenarios/zone_opcodes_happy_g7b.rs"]
mod zone_opcodes_happy_g7b;
#[path = "scenarios/zone_sleep.rs"]
mod zone_sleep;
