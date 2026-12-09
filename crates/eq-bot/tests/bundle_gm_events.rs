//! Every gm_events_* scenario in one test binary (one link instead of 30); serialised by common::SERIAL.
//! Run one with `cargo test -p eq-bot --test bundle_gm_events -- --nocapture gm_events_duel`.

#[allow(dead_code, unused_imports)]
mod common;
#[path = "scenarios/gm_events.rs"]
mod gm_events;
#[path = "scenarios/gm_events_alt_merchant.rs"]
mod gm_events_alt_merchant;
#[path = "scenarios/gm_events_augment.rs"]
mod gm_events_augment;
#[path = "scenarios/gm_events_cast_begin.rs"]
mod gm_events_cast_begin;
#[path = "scenarios/gm_events_charm.rs"]
mod gm_events_charm;
#[path = "scenarios/gm_events_click_object.rs"]
mod gm_events_click_object;
#[path = "scenarios/gm_events_combine.rs"]
mod gm_events_combine;
#[path = "scenarios/gm_events_door_zone.rs"]
mod gm_events_door_zone;
#[path = "scenarios/gm_events_duel.rs"]
mod gm_events_duel;
#[path = "scenarios/gm_events_env_inspect.rs"]
mod gm_events_env_inspect;
#[path = "scenarios/gm_events_feign.rs"]
mod gm_events_feign;
#[path = "scenarios/gm_events_fish.rs"]
mod gm_events_fish;
#[path = "scenarios/gm_events_forage.rs"]
mod gm_events_forage;
#[path = "scenarios/gm_events_item_click.rs"]
mod gm_events_item_click;
#[path = "scenarios/gm_events_item_script.rs"]
mod gm_events_item_script;
#[path = "scenarios/gm_events_language.rs"]
mod gm_events_language;
#[path = "scenarios/gm_events_loot.rs"]
mod gm_events_loot;
#[path = "scenarios/gm_events_more.rs"]
mod gm_events_more;
#[path = "scenarios/gm_events_npc.rs"]
mod gm_events_npc;
#[path = "scenarios/gm_events_npc_life.rs"]
mod gm_events_npc_life;
#[path = "scenarios/gm_events_points.rs"]
mod gm_events_points;
#[path = "scenarios/gm_events_read_item.rs"]
mod gm_events_read_item;
#[path = "scenarios/gm_events_respawn.rs"]
mod gm_events_respawn;
#[path = "scenarios/gm_events_say_buff.rs"]
mod gm_events_say_buff;
#[path = "scenarios/gm_events_skill_aa.rs"]
mod gm_events_skill_aa;
#[path = "scenarios/gm_events_spell_blocked.rs"]
mod gm_events_spell_blocked;
#[path = "scenarios/gm_events_spell_script.rs"]
mod gm_events_spell_script;
#[path = "scenarios/gm_events_translocate.rs"]
mod gm_events_translocate;
#[path = "scenarios/gm_events_warp.rs"]
mod gm_events_warp;
#[path = "scenarios/gm_events_weapon_proc.rs"]
mod gm_events_weapon_proc;
