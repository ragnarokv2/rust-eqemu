//! Scenarios for the zone client opcodes and `eq.*` functions that no other scenario names. One test binary
//! of its own; each module says what it checks. Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

#[path = "ops_eq/aa_and_exp.rs"]
mod aa_and_exp;
#[path = "ops_eq/augments.rs"]
mod augments;
#[path = "ops_eq/chat_calls.rs"]
mod chat_calls;
#[allow(dead_code, unused_imports)]
mod common;
#[path = "ops_eq/corpses.rs"]
mod corpses;
#[path = "ops_eq/cross_zone.rs"]
mod cross_zone;
#[path = "ops_eq/data_buckets.rs"]
mod data_buckets;
#[path = "ops_eq/depop_timer.rs"]
mod depop_timer;
#[path = "ops_eq/disc_tome.rs"]
mod disc_tome;
#[path = "ops_eq/doors_and_npcs.rs"]
mod doors_and_npcs;
#[path = "ops_eq/expedition_getters.rs"]
mod expedition_getters;
#[path = "ops_eq/expedition_lockouts.rs"]
mod expedition_lockouts;
#[path = "ops_eq/harness.rs"]
mod harness;
#[path = "ops_eq/initiator_state.rs"]
mod initiator_state;
#[path = "ops_eq/instances.rs"]
mod instances;
#[path = "ops_eq/item_counts.rs"]
mod item_counts;
#[path = "ops_eq/item_stats.rs"]
mod item_stats;
#[path = "ops_eq/ldon.rs"]
mod ldon;
#[path = "ops_eq/learn_spells.rs"]
mod learn_spells;
#[path = "ops_eq/lookups.rs"]
mod lookups;
#[path = "ops_eq/lua_bots_off.rs"]
mod lua_bots_off;
#[path = "ops_eq/merchant_temp.rs"]
mod merchant_temp;
#[path = "ops_eq/names.rs"]
mod names;
#[path = "ops_eq/npc_harness.rs"]
mod npc_harness;
#[path = "ops_eq/npc_modify_stat.rs"]
mod npc_modify_stat;
#[path = "ops_eq/npc_owner_combat.rs"]
mod npc_owner_combat;
#[path = "ops_eq/npc_owner_misc.rs"]
mod npc_owner_misc;
#[path = "ops_eq/npc_owner_walk.rs"]
mod npc_owner_walk;
#[path = "ops_eq/packet_calls.rs"]
mod packet_calls;
#[path = "ops_eq/parcels_mail.rs"]
mod parcels_mail;
#[path = "ops_eq/popup_strings.rs"]
mod popup_strings;
#[path = "ops_eq/proximity.rs"]
mod proximity;
#[path = "ops_eq/recipes.rs"]
mod recipes;
#[path = "ops_eq/register_events.rs"]
mod register_events;
#[path = "ops_eq/rules_header.rs"]
mod rules_header;
#[path = "ops_eq/say_links.rs"]
mod say_links;
#[path = "ops_eq/spawn_conditions.rs"]
mod spawn_conditions;
#[path = "ops_eq/spawn_depop.rs"]
mod spawn_depop;
#[path = "ops_eq/spawn_shapes.rs"]
mod spawn_shapes;
#[path = "ops_eq/spell_lists.rs"]
mod spell_lists;
#[path = "ops_eq/spell_preds.rs"]
mod spell_preds;
#[path = "ops_eq/spell_procs.rs"]
mod spell_procs;
#[path = "ops_eq/spell_stats.rs"]
mod spell_stats;
#[path = "ops_eq/task_selector.rs"]
mod task_selector;
#[path = "ops_eq/task_sets.rs"]
mod task_sets;
#[path = "ops_eq/task_speak.rs"]
mod task_speak;
#[path = "ops_eq/tasks_more.rs"]
mod tasks_more;
#[path = "ops_eq/time_weather.rs"]
mod time_weather;
#[path = "ops_eq/timers.rs"]
mod timers;
#[path = "ops_eq/world_effects.rs"]
mod world_effects;
#[path = "ops_eq/zone_opcodes.rs"]
mod zone_opcodes;
#[path = "ops_eq/zone_state.rs"]
mod zone_state;
