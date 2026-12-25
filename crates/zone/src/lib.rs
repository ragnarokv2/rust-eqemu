#![allow(non_upper_case_globals)]
// the proof that the recursive command / spell / quest futures are `Send` needs a deeper search than the default 128
#![recursion_limit = "256"]
//! rust-zone: a port of EQEmu's zone server (zone/main.cpp and the core it drives).
//!
//! The C++ keeps its state in globals (`zone`, `entity_list`, `worldserver`, `database`, ...).
//! Here they are the fields of [`Server`], and each C++ file's functions are an `impl Server`
//! block in the module of the same name (worldserver.rs, zone_boot.rs, ...). Everything runs on
//! one task, like the C++ event loop: the 32 ms process timer, the world and queryserv links and
//! the client UDP socket are polled by one `select!`. That task runs on its own large-stack thread;
//! the Lua quest engine has another, and most database saves are queued on a write-behind writer
//! (`writer.rs`).

pub mod aa;
#[cfg(test)]
mod aa_ability_tests;
#[cfg(test)]
mod aa_audit_tests;
pub mod aa_bonuses;
#[cfg(test)]
mod aa_sweep_tests;
#[cfg(test)]
mod aa_tests;
pub mod adventure;
pub mod afk;
pub mod aggro;
pub mod ai;
pub mod api_service;
pub mod bard;
pub mod barter;
pub mod bash_stun;
pub mod beacons;
pub mod bind_effects;
pub mod blocked_buffs;
pub mod bonus_consumers;
pub mod bonuses;
pub mod bot;
pub mod buffs;
pub mod chat;
pub mod cheat_manager;
pub mod client;
mod client_charm;
pub mod client_fear;
pub mod client_packet;
pub mod client_process;
pub mod combat;
pub mod combat_data;
pub mod combat_record;
pub mod config;
pub mod content;
pub mod corpse;
pub mod czww;
pub mod db;
pub mod death;
mod default_gender;
pub mod dialogue_tables;
pub mod dialogue_window;
pub mod discovery;
pub mod doors;
pub mod dz;
pub mod dz_db;
pub mod entity;
pub mod env_emote;
pub mod eqtime;
pub mod evolving_items;
pub mod faction;
pub mod filtered_msgs;
pub mod fishing;
pub mod food;
pub mod forced_movement;
#[cfg(test)]
mod fuzz;
#[cfg(test)]
mod fuzz_battle;
#[cfg(test)]
mod fuzz_lua_zone;
#[cfg(test)]
mod fuzz_multi;
pub mod gm_names;
pub mod gm_opcodes;
mod gm_tables;
pub mod gm_training;
pub mod gmcmd;
mod gmcmd_cmds;
mod gmcmd_dz;
mod gmcmd_edit;
mod gmcmd_find;
mod gmcmd_find_data;
mod gmcmd_gap_a;
mod gmcmd_gap_b;
mod gmcmd_gearup;
mod gmcmd_more;
mod gmcmd_npcedit;
mod gmcmd_npcspawn;
mod gmcmd_rest;
mod gmcmd_rest10;
mod gmcmd_rest11;
mod gmcmd_rest12;
mod gmcmd_rest13;
mod gmcmd_rest14;
mod gmcmd_rest15;
mod gmcmd_rest16;
mod gmcmd_rest17;
mod gmcmd_rest18;
mod gmcmd_rest19;
mod gmcmd_rest2;
mod gmcmd_rest20;
mod gmcmd_rest21;
mod gmcmd_rest22;
mod gmcmd_rest23;
mod gmcmd_rest24;
mod gmcmd_rest25;
mod gmcmd_rest26;
mod gmcmd_rest27;
mod gmcmd_rest28;
mod gmcmd_rest29;
mod gmcmd_rest3;
mod gmcmd_rest30;
mod gmcmd_rest31;
mod gmcmd_rest32;
mod gmcmd_rest33;
mod gmcmd_rest4;
mod gmcmd_rest5;
mod gmcmd_rest6;
mod gmcmd_rest7;
mod gmcmd_rest8;
mod gmcmd_rest9;
mod gmcmd_set2;
mod gmcmd_show2;
mod gmcmd_sub_gap;
mod gmcmd_table;
mod gravity;
pub mod group_npc;
pub mod group_roles;
pub mod groups;
pub mod guild_hall;
pub mod guilds;
#[cfg(test)]
mod hardening_tests;
pub mod hate_list;
pub mod hooks;
pub mod horse;
pub mod host;
pub mod hot_reload;
mod illusion;
pub mod innates;
pub mod instance_zone;
pub mod instances;
pub mod inventory;
pub mod inventory_db;
pub mod inventory_profile;
pub mod item_data;
pub mod item_instance;
mod item_scripts;
pub mod item_use;
#[cfg(test)]
mod itest;
#[cfg(test)]
mod itest_client;
#[cfg(test)]
mod itest_evolving;
#[cfg(test)]
mod itest_groups;
#[cfg(test)]
mod itest_items;
#[cfg(test)]
mod itest_mailkey;
#[cfg(test)]
mod itest_merchants;
#[cfg(test)]
mod itest_mercs;
#[cfg(test)]
mod itest_npcs;
#[cfg(test)]
mod itest_parcels;
#[cfg(test)]
mod itest_quests;
#[cfg(test)]
mod itest_sweep;
#[cfg(test)]
mod itest_trade;
#[cfg(test)]
mod itest_trader;
#[cfg(test)]
mod itest_tradeskills;
#[cfg(test)]
mod itest_world_containers;
pub mod ldon;
pub mod leadership;
#[cfg(test)]
mod leadership_tests;
pub mod lfg;
pub mod live_opcodes;
pub mod log_relay;
pub mod loop_stats;
pub mod loot;
pub mod merc;
pub mod merc_ai;
pub mod merc_buffs;
pub mod merc_calc;
pub mod merc_cast;
pub mod merc_combat;
pub mod merc_mob;
pub mod merc_process;
pub mod merc_update;
pub mod merchant;
pub mod metrics;
pub mod misc_ops;
pub mod mob;
mod mob_info;
mod mod_hooks;
#[cfg(test)]
mod modding_doc;
pub mod movement;
pub mod names;
pub mod net;
pub mod npc;
pub mod npc_emotes;
pub mod npc_hooks;
mod npc_scale;
pub mod npc_spells;
pub mod npc_stats;
pub mod npc_types;
mod npcedit_table;
pub mod off_loop;
pub mod ops_b;
#[cfg(test)]
mod oracle_tests;
mod party_health;
#[cfg(test)]
mod perf_bench;
pub mod petitions;
pub mod player_corpse;
pub mod player_events;
pub mod player_events_more;
pub mod profanity;
pub mod pvp;
#[cfg(test)]
mod quest_snap_tests;
pub mod quest_spawn2;
pub mod race_appearance;
pub mod raid_roles;
pub mod respawn;
mod run_speed;
#[cfg(test)]
mod social_fix_tests;
pub mod spatial_grid;
pub mod special_attacks;
pub mod spell_bonuses;
pub mod spell_book;
pub mod spell_corpse;
pub mod spell_cures;
pub mod spell_data;
pub mod spell_dispel;
pub mod spell_effects;
pub mod spell_fear;
pub mod spell_gates;
pub mod spell_hate;
pub mod spell_illusion;
pub mod spell_immunity;
pub mod spell_invis;
pub mod spell_kill;
pub mod spell_last;
pub mod spell_melee;
pub mod spell_misc;
pub mod spell_mods;
pub mod spell_pets;
pub mod spell_rest;
pub mod spell_restriction;
pub mod spell_summon_item;
pub mod spell_tail;
pub mod spell_targets;
pub mod spell_triggers;
pub mod spells;
mod upstream_opcodes;
mod virus;
pub mod weapon_stance;
pub mod zone_shard;
#[rustfmt::skip]
pub mod race_heights;
pub mod aggro_meter;
pub mod alt_currency;
pub mod appearance_ops;
pub mod augments;
pub mod aura;
#[cfg(test)]
mod aura_tests;
pub mod bandolier;
pub mod bazaar;
mod data_bucket;
pub mod disarm;
mod exp_modifiers;
pub mod feign;
pub mod find_person;
pub mod guild_bank;
pub mod guild_ops;
pub mod guild_tribute;
pub mod items_small;
#[cfg(test)]
mod le_tests;
mod linked_reuse;
pub mod mend;
pub mod ops_ad;
pub mod ops_items;
pub mod ops_misc;
pub mod ops_skills;
pub mod ops_w3;
pub mod parcels;
pub mod pet_kinds;
pub mod pet_rename;
pub mod pets;
pub mod player_skills;
pub mod pod;
#[cfg(test)]
mod pool_tests;
pub mod procs;
pub mod ptimer;
pub mod quest;
mod quest_act;
mod quest_act_npc;
mod quest_act_spell;
mod quest_api;
mod quest_client_reads;
mod quest_cooldowns;
mod quest_corpses;
mod quest_create_npc;
mod quest_dz_lockouts;
#[cfg(test)]
mod quest_events_raised;
mod quest_group;
mod quest_guild;
pub mod quest_instances;
mod quest_item_fields;
mod quest_learn;
mod quest_lookup;
mod quest_merc;
mod quest_mob_get;
mod quest_mob_more;
mod quest_mob_ops;
mod quest_mob_query;
mod quest_mob_query_mut;
mod quest_objects;
pub mod quest_prox;
mod quest_spell_fields;
mod quest_spell_preds;
mod quest_sql;
mod quest_tasks;
mod quest_zone_fields;
mod quest_zone_rows;
pub mod random;
#[cfg(test)]
mod rule_read_tests;
pub mod scheduler;
pub mod shared_tasks;
pub mod sidecar_api;
#[cfg(test)]
mod spawn_parity_tests;
pub mod spell_client_ops;
pub mod spell_crit;
pub mod task_timers;
pub mod titles;
pub mod trade;
pub mod trade_pc;
#[cfg(test)]
mod trade_pc_tests;
pub mod trader;
pub mod transfer_check;
pub mod traps;
pub mod tribute;
pub mod writer;
#[rustfmt::skip]
pub mod rule_defaults;
pub mod rules;
mod script_commands;
pub mod servertalk;
pub mod spawn2;
pub mod spawngroup;
pub mod strings;
#[rustfmt::skip]
#[allow(clippy::all)]
pub mod structs;
pub mod blocked_spells;
#[cfg(test)]
mod blocked_spells_tests;
mod item_scroll;
mod los_cheat;
#[cfg(test)]
mod nondefault_rules_tests;
mod quest_mob_reads;
pub mod raids;
mod spell_projectile;
mod stats_record;
mod stats_window;
mod target_buffs;
pub mod task_manager;
pub mod tasks;
pub mod timer;
pub mod tradeskills;
pub mod vitals;
#[cfg(test)]
mod vitals_tests;
mod world_containers;
#[cfg(test)]
mod world_containers_tests;
pub mod worldops;
pub mod worldserver;
pub mod xtargets;
pub mod zone;
pub mod zone_boot;
pub mod zone_controller;
pub mod zone_entry;
pub mod zone_npcs;
pub mod zone_state;
pub mod zone_state_cli;
pub mod zone_store;
pub mod zonedb;
pub mod zoning;

#[cfg(test)]
mod itest_aa;
#[cfg(test)]
mod itest_auras;
#[cfg(test)]
mod itest_bind;
#[cfg(test)]
mod itest_combat;
#[cfg(test)]
mod itest_combat2;
#[cfg(test)]
mod itest_dz;
#[cfg(test)]
mod itest_gm_edit;
#[cfg(test)]
mod itest_guilds;
#[cfg(test)]
mod itest_instances;
#[cfg(test)]
mod itest_loot;
#[cfg(test)]
mod itest_npc_ai;
#[cfg(test)]
mod itest_pet_kinds;
#[cfg(test)]
mod itest_pets;
#[cfg(test)]
mod itest_player_corpse;
#[cfg(test)]
mod itest_save_safety;
#[cfg(test)]
mod itest_spells;
#[cfg(test)]
mod itest_tasks;
#[cfg(test)]
mod itest_zone_reboot;
#[cfg(test)]
mod itest_zone_state;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{
    Receiver, Sender, UnboundedReceiver, UnboundedSender, channel, unbounded_channel,
};

use crate::config::Config;
use crate::content::WorldContent;
use crate::db::Db;
use crate::entity::EntityList;
use crate::net::Net;
use crate::rules::Rules;
use crate::servertalk::{Link, LinkEvent};
use crate::zone::Zone;
use crate::zone_store::ZoneStore;
use crate::zonedb::Spells;

/// `Log(Logs::General, Logs::<Category>, ..)` (LogInfo/LogError/...): through the EQEmu log system (eq-log), so a
/// category prints, goes to the file or to gmsay only as `logsys_categories` says.
#[macro_export]
macro_rules! log {
    ($cat:ident, $($a:tt)*) => {
        eq_log::log!(General, $cat, $($a)*)
    };
}

/// `std::time(nullptr)`
pub fn unix_now() -> i64 {
    eq_db_repos::now()
}

pub type Events = UnboundedSender<(&'static str, LinkEvent)>;

/// The zone process: the C++ globals.
pub struct Server {
    pub cfg: Config,
    /// by lower case name of the invited player: who invited it to a raid and when (`timer::current_time`),
    /// not accepted yet
    pub raid_invites: HashMap<String, Vec<(String, u32)>>,
    pub db: Db,
    pub rules: Rules,
    pub vars: HashMap<String, String>,
    pub store: ZoneStore,
    pub content: WorldContent,
    pub world: Link,
    /// the AE duration spells casting their waves (`beacons.rs`)
    pub(crate) beacons: Vec<crate::beacons::Beacon>,
    /// WorldServer::m_launcherName / m_launchedName
    pub launcher_name: String,
    pub launched_name: String,
    pub qs: Link,
    pub qs_started: bool,
    /// PlayerEventLogs (player_events.rs)
    pub pe: rust_queryserv::events::PlayerEvents,
    pub zone: Option<Zone>,
    pub numclients: u32,
    /// client opcodes with no handler: name -> times received (logged once, summed at shutdown)
    pub unhandled_opcodes: std::collections::BTreeMap<String, u32>,
    /// ClearMappedOpcode (eq.clear_opcode): the opcodes whose handler is taken away until MapOpcodes
    /// (eq.map_opcodes); they go the unhandled opcode way
    pub cleared_opcodes: std::collections::HashSet<eq_rof2::EmuOp>,
    pub events: Events,
    pub running: bool,
    /// a zone boot went without a database connection: the process ends with an error
    pub(crate) boot_refused: bool,
    pub world_was_connected: bool,
    pub deferred: Vec<worldserver::Deferred>,
    /// WorldServer::m_reload_queue: a reload type and the unix time it is due (world staggers them)
    pub reload_queue: std::collections::BTreeMap<i32, i64>,
    /// parcel purchases waiting for the trader's zone (trader.rs)
    pub bazaar_pending: HashMap<u64, trader::PendingParcelBuy>,
    pub entity: EntityList,
    /// the EQStreamManager, opened once the zone port is known
    pub net: Option<Net>,
    /// set when the zone port could not be bound: the next try is not before this
    pub net_retry_at: Option<Instant>,
    pub spells: Spells,
    /// casts a used-up rune queued for the next spell pass (spell_cures.rs)
    pub fade_casts: Vec<(u16, u16)>,
    /// the spell bolts in the air by caster (spell_projectile.rs)
    pub spell_projectiles: HashMap<u16, Vec<spell_projectile::SpellProjectile>>,
    /// `SpellOnTarget`'s `isproc` while a proc (or a landing projectile) is being applied: the hate it adds is capped by
    /// `Aggro:MaxScalingProcAggro`
    pub cast_is_proc: bool,
    /// An NPC's innate proc is cast as a single target spell (`DetermineSpellTargets` overrides only its local target type):
    /// the spell id and the target type the data row has, which `SpellOnTarget`'s reflect, UndeadAE and pcnpc checks still read
    pub cast_proc_original_target: Option<(u16, i32)>,
    /// `Mob::SpellFinished` returned false for a single target beneficial buff that did not take hold (spells.cpp:2590): its
    /// callers take no mana, endurance or recast for it
    pub(crate) spell_finished_false: bool,
    /// the `resist_adjust` of the script's `Mob:SpellFinished` in progress
    pub(crate) script_resist_adjust: Option<i32>,
    /// `level_override` of the buff proc being cast (`Mob::ExecWeaponProc`): the caster level of the buff's caster, -1 for none
    pub proc_level_override: i32,
    /// hot reload: bumped when rules, spells or items were swapped
    pub content_gen: u64,
    /// ZoneEventScheduler (scheduler.rs)
    pub scheduler: eq_db_repos::scheduler::Scheduler,
    pub scheduler_loaded: bool,
    /// hot reload: spells and items being read off the loop
    pub reload_jobs: Vec<hot_reload::ReloadJob>,
    /// Zone::IsQuestHotReloadQueued and `hot_reload_timer` (1 s)
    pub quest_hot_reload_queued: bool,
    pub hot_reload_timer: timer::Timer,
    /// WorldServer::oocmuted
    pub ooc_muted: bool,
    /// `EQ::ProfanityManager` list (lower case words, profanity.rs)
    pub profanity: Vec<Vec<u8>>,
    /// `Zone::AlternateCurrencies` (id, item id), read on first use (alt_currency.rs)
    pub(crate) alt_currency_list: Option<Vec<(u32, u32)>>,
    /// `Zone::VeteranRewards`, read on first use (ops_items.rs)
    pub(crate) vet_rewards: Option<Vec<ops_items::VetReward>>,
    /// the GM command list (gmcmd.rs)
    pub gm_commands: gmcmd::Commands,
    /// `bot_command_list` (bot/commands/mod.rs)
    pub bot_commands: bot::commands::BotCommands,
    /// the heal rotations of the bots (bot/heal_rotation.rs)
    pub heal_rotations: bot::heal_rotation::HealRotations,
    /// `BotDatabase::commanded_spell_type_min_levels`
    pub bot_min_levels: bot::spells::min_levels::MinLevels,
    pub udp_tx: Sender<(std::net::SocketAddr, Vec<u8>)>,
    pub udp_rx: Option<Receiver<(std::net::SocketAddr, Vec<u8>)>>,
    /// timing of `serve`'s arms, for the soak report (None = off)
    pub loop_stats: Option<std::sync::Arc<std::sync::Mutex<loop_stats::LoopStats>>>,
    /// optional metrics (`server.metrics.port`; None = off, see metrics.rs)
    pub metrics: Option<std::sync::Arc<metrics::ZoneMetrics>>,
    metrics_task: Option<tokio::task::JoinHandle<()>>,
    /// the websocket API of the Spire admin tool (api_service.rs)
    pub api: api_service::ApiService,
    /// item data, the item serial numbers (inventory.rs)
    pub items: inventory::Items,
    /// EntityList's NPCs
    pub npcs: zone_npcs::NpcList,
    pub merchants: merchant::Merchants,
    /// Zone::ldon_trap_list / ldon_trap_entry_list
    pub ldon_traps: ldon::LdonTraps,
    /// EntityList::trap_list
    pub traps: traps::TrapList,
    /// Zone::adv_data (ServerZoneAdventureDataReply_Struct), adventure_entry_list_flavor, did_adventure_actions
    pub adv_data: Option<Vec<u8>>,
    pub adv_flavor: std::collections::HashMap<u32, String>,
    pub did_adventure_actions: bool,
    /// the seller's items while a barter sale in another zone is decided (barter.rs)
    pub barter_escrow: std::collections::HashMap<u32, barter::Escrow>,
    pub barter_txn: u32,
    /// this boot of the zone (a transaction reply of an earlier boot is not ours)
    pub barter_nonce: u32,
    /// what the buyer zone decided about each transaction it was asked or asked about
    pub barter_outcomes: std::collections::HashMap<barter::TxnKey, (barter::Outcome, i64)>,
    /// coin and items owed to a character that could not be parcelled yet: (character, item, quantity, note, retry at)
    pub barter_owed: Vec<(u32, u32, u32, String, i64)>,
    pub groups: groups::GroupManager,
    pub raids: raids::RaidManager,
    /// the dynamic zones this zone knows (dz.rs)
    pub dzs: std::collections::HashMap<u32, dz_db::Dz>,
    /// DynamicZone::m_loot_events of the dynamic zone this zone is: (dz id, id, type 0 npc type /
    /// 1 entity, event), kept apart from `dzs` because a reload replaces those
    pub dz_loot_events: Vec<(u32, u32, u8, String)>,
    pub guilds: guilds::GuildManager,
    /// shared by the zones of a process that share their content; a zone that changes it gets its own
    /// copy (`Arc::make_mut`)
    pub combat_data: std::sync::Arc<combat_data::CombatData>,
    /// `m_specialattacks == ChaoticStab` while a chaotic backstab is being delivered
    pub chaotic_stab: bool,
    /// the extra attack options of the special attack running now (special_attacks.rs)
    pub(crate) attack_ctx: special_attacks::AttackCtx,
    /// skill-ups waiting for their character_skills row: (character id, skill, value)
    pub(crate) skill_saves: Vec<(u32, usize, u16)>,
    /// the tributes tables, read when the first client asks (live_opcodes.rs)
    pub(crate) tributes: Option<Vec<live_opcodes::TributeData>>,
    /// the NPC types of the horse spells (horse.rs); None = no `horses` row
    pub(crate) horse_types:
        std::collections::HashMap<u16, Option<std::sync::Arc<npc_types::NpcType>>>,
    /// fork hooks (vanilla by default)
    pub hooks: std::sync::Arc<dyn hooks::ZoneHooks>,
    pub npc_hooks: std::sync::Arc<dyn npc_hooks::NpcHooks>,
    /// `m_dont_heal_me_before` and friends, by target id (npc_spells.rs)
    pub ai_gates: HashMap<u16, npc_spells::AiGates>,
    /// the Lua quest engine of the booted zone (quest.rs)
    pub quests: Option<quest::Quests>,
    /// script item summons waiting for the next async pass
    pub quest_pending: Vec<quest::Action>,
    /// Reserved ids whose NPC could not be made: released when the queued script actions have run.
    quest_failed_spawns: Vec<u16>,
    /// Some while the actions run between a client's packets: what has to wait for the tick is put here
    pub(crate) held_for_tick: Option<Vec<eq_quest_lua::HostAction>>,
    /// FinishTrade's popped trade slot items, by client, kept until the hand-in's
    /// `HostAction::ReturnHandin` gives back what the NPC did not use (the rest is gone)
    pub handin_items: HashMap<u16, Vec<(u8, item_instance::ItemInstance)>>,
    /// the coin a hand-in gave back to each client (the NPC_HANDIN player event)
    pub handin_coin_back: HashMap<u16, [u32; 4]>,
    /// `Client::m_external_handin_money_returned` for coin the zone gives (`Client::AddMoneyToPP`: a task reward, a money
    /// split, a pickpocket): the clients whose last such call was not zero. `FinishTrade` clears it before EVENT_TRADE.
    pub handin_money_noted: std::collections::HashSet<u16>,
    /// `m_external_handin_items_returned` (`Client::SummonItem`): the items given to a client during a hand-in.
    pub handin_items_noted: std::collections::HashSet<(u16, u32)>,
    /// The new entity id of a client that died during its own hand-in: the C++ holds the pointer.
    pub handin_moved: HashMap<u16, u16>,
    /// by serial number, how much of a handed-in item may still go back to a player. Never cleared: a script
    /// can keep a handed-in item and push it long after the trade.
    pub handin_left: HashMap<i32, (i32, u32)>,
    /// the item ids already in `discovered_items` (discovery.rs)
    pub discovered_items: std::collections::HashSet<u32>,
    /// NPC proximities of quest scripts
    pub quest_prox: quest_prox::QuestProx,
    /// auto AFK and idle state of the clients (afk.rs)
    pub(crate) afk: afk::Afk,
    /// QuestManager::STimerList: `eq.signal`s waiting for their time (when, npc type, signal)
    pub signal_timers: Vec<(std::time::Instant, u32, i32)>,
    /// script task selectors (client, mob, tasks, ignore cooldown) waiting for their shared task levels
    /// (quest.rs `quest_process`)
    pub pending_task_selectors: Vec<(u16, u16, Vec<u32>, bool)>,
    /// `(avoidable, buffslot)` of the `Mob:Damage` call in progress, for the CommonDamage mod hook
    pub(crate) damage_opts: Option<(bool, i32)>,
    /// write-behind queue of the database saves
    pub writer: writer::DbWriter,
    /// reads running off the loop (`off_loop`)
    pub answers: off_loop::Answers,
    /// characters whose last session was saved without waiting for the writer (a drop that was
    /// not a logout): the next zone-in waits for those saves
    pub saves_unflushed: std::collections::HashSet<u32>,
    /// this zone's side of the hand over of characters between the zones of one process (`rust-server`)
    pub handoffs: Option<host::ZoneHandoffs>,
    /// the database outages (`DbWriter::outage`) the players were told of, and were let go for
    told_outage: u64,
    kicked_outage: u64,
    /// OP_ZoneEntry reads on their way (zone_entry.rs): the token of each client's task, the results,
    /// and the NoRentExpired answer kept for the inventory packets
    pub zone_entry_token: u64,
    /// how many zone-in read tasks run at once: each holds several database connections, and a
    /// crowd of them left the loop's own queries waiting for one
    pub zone_entry_gate: std::sync::Arc<tokio::sync::Semaphore>,
    pub zone_entry_pending: HashMap<u16, u64>,
    pub zone_entry_mailbox: zone_entry::Mailbox,
    pub zone_in_no_rent: HashMap<u16, bool>,
    /// clients whose task state was built at zone entry (CompleteConnect does not load it again)
    pub zone_in_tasks: std::collections::HashSet<u16>,
    /// the `complete_connect` reads of the clients that are zoning in (zone_entry.rs)
    pub zone_in_connect: HashMap<u16, zone_entry::ConnectReads>,
    /// what the groups of this zone did (a prefetched group read is stale when a change touched it)
    pub group_log: groups::GroupLog,
    /// bumped by every raid, shared task and dynamic zone change this zone hears of or makes
    pub connect_seq: std::sync::atomic::AtomicU64,
    /// the `action` of the OP_CancelTrade being handled: the partner is sent the same one
    pub trade_cancel_action: u32,
    /// tradeskill containers and the test roll hook (tradeskills.rs)
    pub tradeskills: tradeskills::State,
    pub npc_scale: npc_scale::NpcScale,
    pub movement_stats: movement::MovementStats,
    pub gm_tools: gmcmd_rest29::GmTools,
    /// `items_evolving_details` as this zone read it at its start (`evolving_items::install`)
    pub evolving_items: std::sync::Arc<evolving_items::Cache>,
    /// main.cpp InterserverTimer (10 s) and UpdateWhoTimer (Zone:UpdateWhoTimer seconds): the
    /// client list keepalive that stops world from timing the zone's players out
    pub interserver_timer: timer::Timer,
    pub update_who_timer: timer::Timer,
    /// the zone task manager
    pub tasks: task_manager::TaskManager,
    /// tests without a database: Zone::Init skips the spawn loads (which fail Init there)
    #[cfg(any(test, feature = "test-support"))]
    pub skip_npc_load: bool,
    /// Shut down and not booted since.
    pub asleep: bool,
    /// set when this zone is a thread of `rust-server` (see `host::Hosted`); `None` in `rust-zone`
    pub hosted: Option<host::Hosted>,
}

/// how long the zone waits before it tries to bind a newly assigned port after a failed bind
const NET_RETRY: std::time::Duration = std::time::Duration::from_secs(1);

impl Server {
    pub fn new(cfg: Config, db: Db, events: Events) -> Server {
        // The test binaries log to the real stdout/stderr (libtest does not capture those writes) from many threads
        // while libtest prints its own lines. When a parent merges both streams into one pipe opened for overlapped
        // I/O, two threads writing at once make std on Windows abort the process with "I/O error: operation failed to
        // complete synchronously" (0xc0000409). eq-log serializes its own writes; libtest's cannot be, so the console
        // lines are dropped here. Set EQ_TEST_LOG to see them.
        #[cfg(test)]
        {
            static QUIET: std::sync::Once = std::sync::Once::new();
            QUIET.call_once(|| {
                if std::env::var_os("EQ_TEST_LOG").is_none() {
                    eq_log::instance().discard_console(true);
                }
            });
        }
        let (udp_tx, udp_rx) = channel(UDP_QUEUE);
        Server {
            fade_casts: Vec::new(),
            spell_projectiles: HashMap::new(),
            cast_is_proc: false,
            cast_proc_original_target: None,
            spell_finished_false: false,
            script_resist_adjust: None,
            proc_level_override: -1,
            cfg,
            raid_invites: Default::default(),
            writer: writer::DbWriter::new(db.clone()),
            answers: Default::default(),
            saves_unflushed: Default::default(),
            handoffs: None,
            told_outage: 0,
            kicked_outage: 0,
            zone_entry_token: 0,
            zone_entry_gate: std::sync::Arc::new(tokio::sync::Semaphore::new(
                zone_entry::MAX_READS,
            )),
            zone_entry_pending: HashMap::new(),
            zone_entry_mailbox: Default::default(),
            zone_in_no_rent: HashMap::new(),
            zone_in_tasks: Default::default(),
            zone_in_connect: HashMap::new(),
            group_log: Default::default(),
            connect_seq: Default::default(),
            trade_cancel_action: 0,
            db,
            rules: Rules::default(),
            vars: HashMap::new(),
            store: ZoneStore::default(),
            content: WorldContent::default(),
            world: Link::default(),
            beacons: Vec::new(),
            launcher_name: String::new(),
            launched_name: String::new(),
            qs: Link::default(),
            qs_started: false,
            pe: rust_queryserv::events::PlayerEvents::new(),
            zone: None,
            numclients: 0,
            unhandled_opcodes: Default::default(),
            cleared_opcodes: Default::default(),
            events,
            running: true,
            boot_refused: false,
            world_was_connected: false,
            deferred: vec![],
            reload_queue: Default::default(),
            bazaar_pending: HashMap::new(),
            entity: EntityList::default(),
            net: None,
            net_retry_at: None,
            spells: Spells::default(),
            content_gen: 0,
            scheduler: eq_db_repos::scheduler::Scheduler::new(),
            scheduler_loaded: false,
            reload_jobs: vec![],
            quest_hot_reload_queued: false,
            hot_reload_timer: timer::Timer::new(1000),
            ooc_muted: false,
            profanity: vec![],
            alt_currency_list: None,
            vet_rewards: None,
            gm_commands: Default::default(),
            bot_commands: Default::default(),
            heal_rotations: Default::default(),
            bot_min_levels: Default::default(),
            udp_tx,
            udp_rx: Some(udp_rx),
            loop_stats: None,
            metrics: None,
            metrics_task: None,
            api: api_service::ApiService::new(),
            items: inventory::Items::default(),
            npcs: zone_npcs::NpcList::default(),
            merchants: merchant::Merchants::default(),
            ldon_traps: ldon::LdonTraps::default(),
            traps: traps::TrapList::default(),
            adv_data: None,
            adv_flavor: Default::default(),
            did_adventure_actions: false,
            barter_escrow: Default::default(),
            barter_txn: 0,
            barter_nonce: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |d| (d.as_nanos() as u32) | 1),
            barter_outcomes: Default::default(),
            barter_owed: vec![],
            groups: groups::GroupManager::default(),
            raids: raids::RaidManager::default(),
            dzs: Default::default(),
            dz_loot_events: Vec::new(),
            guilds: guilds::GuildManager::default(),
            combat_data: Default::default(),
            chaotic_stab: false,
            attack_ctx: special_attacks::AttackCtx::default(),
            skill_saves: Vec::new(),
            tributes: None,
            horse_types: Default::default(),
            hooks: std::sync::Arc::new(hooks::Vanilla),
            npc_hooks: std::sync::Arc::new(npc_hooks::Vanilla),
            ai_gates: HashMap::new(),
            quests: None,
            quest_pending: vec![],
            quest_failed_spawns: vec![],
            held_for_tick: None,
            handin_items: HashMap::new(),
            handin_coin_back: HashMap::new(),
            handin_money_noted: Default::default(),
            handin_items_noted: Default::default(),
            handin_moved: HashMap::new(),
            handin_left: HashMap::new(),
            discovered_items: Default::default(),
            signal_timers: Vec::new(),
            pending_task_selectors: Vec::new(),
            damage_opts: None,
            quest_prox: Default::default(),
            afk: Default::default(),
            tradeskills: tradeskills::State::default(),
            npc_scale: Default::default(),
            movement_stats: Default::default(),
            gm_tools: Default::default(),
            evolving_items: Default::default(),
            interserver_timer: timer::Timer::new(10_000),
            update_who_timer: timer::Timer::new(120_000),
            tasks: task_manager::TaskManager::new(),
            #[cfg(any(test, feature = "test-support"))]
            skip_npc_load: false,
            asleep: false,
            hosted: None,
        }
    }

    /// is_zone_loaded
    pub fn is_zone_loaded(&self) -> bool {
        self.zone.is_some()
    }

    /// Database::GetVariable (the varcache is keyed lower case).
    pub fn variable(&self, name: &str) -> Option<&str> {
        if name.is_empty() {
            return None;
        }
        self.vars.get(&name.to_lowercase()).map(|s| s.as_str())
    }

    /// WorldServer::Connect
    pub fn connect_world(&self) {
        // hosted with world in the same process: the host's in-memory link, no socket
        if let Some(link) = self.hosted.as_ref().and_then(|h| h.world_link.as_ref()) {
            link(self.events.clone());
            return;
        }
        tokio::spawn(servertalk::run_link(
            "world",
            self.cfg.world_ip.clone(),
            self.cfg.world_tcp_port,
            "Zone",
            self.cfg.shared_key.clone(),
            self.events.clone(),
        ));
    }

    /// QueryServ::CheckForConnectState: connect once when Logging:PlayerEventsQSProcess is on.
    /// shortcut: turning the rule off at runtime does not drop an open queryserv link (rules are
    /// not reloaded at runtime in this port yet).
    pub fn qs_check_for_connect_state(&mut self) {
        if self.rules.b("Logging:PlayerEventsQSProcess") && !self.qs_started {
            self.qs_started = true;
            log!(Info, "Starting QueryServ connection");
            log!(
                Info,
                "New Query Server connection to [{}:{}]",
                self.cfg.qs_host,
                self.cfg.qs_port
            );
            tokio::spawn(servertalk::run_link(
                "queryserv",
                self.cfg.qs_host.clone(),
                self.cfg.qs_port,
                "Zone",
                self.cfg.shared_key.clone(),
                self.events.clone(),
            ));
        }
    }

    /// QueryServ::SendQuery: ServerOP_QSSendQuery to world, `uint32 length` then the text.
    pub fn qs_send_query(&self, query: &str) {
        let mut p = (query.len() as u32).to_le_bytes().to_vec();
        p.extend(query.as_bytes());
        p.push(0);
        self.world.send(0x5000, &p);
    }

    /// QueryServ::HandleMessage
    pub fn qs_handle_message(&mut self, op: u16, d: &[u8]) {
        match op {
            servertalk::OP_SEND_PLAYER_EVENT_SETTINGS => self.pe_settings_from_qs(d),
            _ => log!(Info, "Unknown ServerOP Received [{op}]"),
        }
    }

    /// A packet built off the loop, for a client that may be gone by now (`late_packet`).
    fn late_packet_event(&mut self, d: &[u8]) {
        if d.len() < 8 {
            return;
        }
        let id = u16::from_le_bytes([d[0], d[1]]);
        let cid = u32::from_le_bytes([d[2], d[3], d[4], d[5]]);
        let op = eq_rof2::EmuOp(u16::from_le_bytes([d[6], d[7]]));
        if let Some(c) = self.cl(id)
            && c.character_id == cid
        {
            c.queue(op, d[8..].to_vec());
        }
    }

    /// Guild::queue_member_online
    pub(crate) async fn queue_member_online(&mut self, char_id: u32, online: bool) {
        guilds::GuildManager::queue_member_online_with(&self.writer, char_id, online).await;
    }

    pub fn on_link_event(&mut self, name: &str, e: LinkEvent) {
        match name {
            "log_gmsay" | "log_discord" => {
                if let LinkEvent::Message(_, d) = e {
                    self.log_relay_event(name, &d);
                }
            }
            "late_packet" => {
                if let LinkEvent::Message(_, d) = e {
                    self.late_packet_event(&d);
                }
            }
            "world" => {
                self.world.on_event(&e);
                match e {
                    LinkEvent::Connected(_) => self.world_on_connected(),
                    LinkEvent::Message(op, d) => self.world_handle_message(op, &d),
                    LinkEvent::Disconnected => {}
                }
            }
            // a zone request after the character row is written (Client::DoZoneSuccess): world is
            // asked, then the client gets its logout packets and goes to world
            "zone_request" => {
                if let LinkEvent::Message(_, d) = e {
                    // by name: a death while the row was written gave the client another entity id
                    let name = d.get(..64).map(pod::cstr_u8);
                    let id = name.and_then(|n| self.entity.by_name(&n));
                    let c = id.and_then(|id| self.entity.clients.get_mut(&id));
                    // the client that asked may be gone, and the character back in a new session
                    if let Some(c) = c.filter(|c| c.zone_request.waiting()) {
                        self.world.send(servertalk::OP_ZONE_TO_ZONE_REQUEST, &d);
                        c.zone_request = client::ZoneRequest::Asked(std::time::Instant::now());
                        c.send_logout_packets();
                    }
                }
            }
            // world's yes, after what was saved since the request is written
            "zone_granted" => {
                if let LinkEvent::Message(_, d) = e
                    && let Some(ztz) = pod::read(&d)
                {
                    self.defer(worldserver::Deferred::ZoneToZoneReply(Box::new(ztz)));
                }
            }
            "zone_entry" => {
                if let LinkEvent::Message(_, d) = e {
                    self.defer(worldserver::Deferred::ZoneEntry(d));
                }
            }
            "logout" | "camp" => {
                if let LinkEvent::Message(_, d) = e
                    && let Ok(b) = <[u8; 6]>::try_from(d.as_slice())
                {
                    self.reply_after_saves(
                        name,
                        u16::from_le_bytes([b[0], b[1]]),
                        u32::from_le_bytes([b[2], b[3], b[4], b[5]]),
                    );
                }
            }
            _ => {
                self.qs.on_event(&e);
                match e {
                    LinkEvent::Connected(_) => log!(
                        Info,
                        "Query Server connection established to [{}] [{}]",
                        self.cfg.qs_host,
                        self.cfg.qs_port
                    ),
                    LinkEvent::Message(op, d) => self.qs_handle_message(op, &d),
                    LinkEvent::Disconnected => {}
                }
            }
        }
    }

    /// new Client(eqsi) + entity_list.AddClient: Client::Client counts it (numclients++), once.
    pub fn client_new(&mut self, addr: std::net::SocketAddr) -> u16 {
        let c = client::Client::new(addr, net::cpp_ip(&addr), &self.rules);
        self.numclients += 1;
        let id = self.entity.add_client(c);
        self.quest_prox_joined(id);
        id
    }

    /// The body of main.cpp's 32 ms loop_fn.
    /// End a timed phase of `process` (see `loop_stats`).
    fn phase(&self, name: &'static str, t: Option<Instant>) {
        let Some(t) = t else { return };
        let us = t.elapsed().as_micros() as u32;
        if let Some(st) = &self.loop_stats {
            st.lock().unwrap().phases.entry(name).or_default().push(us);
        }
        if let Some(m) = &self.metrics {
            m.phase(name, us as u64);
        }
    }

    /// True when a timing consumer (the soak's `loop_stats` or the metrics) wants `Instant`s.
    pub(crate) fn timed(&self) -> bool {
        self.loop_stats.is_some() || self.metrics.is_some()
    }

    /// The InterserverTimer / UpdateWhoTimer part of main.cpp's loop_fn: every Zone:UpdateWhoTimer
    /// seconds (checked every 10 s) the client list keepalive goes to world. True when it was due.
    pub(crate) fn update_who_tick(&mut self) -> bool {
        if !self.interserver_timer.check() {
            return false;
        }
        self.interserver_timer.start(10_000);
        if !self.update_who_timer.check() {
            return false;
        }
        self.update_who_timer
            .start(self.rules.i("Zone:UpdateWhoTimer").max(1) as u32 * 1000);
        self.update_who_all(false);
        true
    }

    /// Players are told of a database outage once, and let go when the held saves are as many as memory
    /// should hold (`writer::MAX_QUEUED`).
    pub(crate) async fn watch_database_outage(&mut self) {
        let Some(n) = self.writer.outage() else {
            return;
        };
        if self.told_outage != n {
            self.told_outage = n;
            for c in self.entity.clients.values_mut() {
                c.message(
                    inventory::chat_color::RED,
                    "The database is unavailable. What you do is kept and saved when it is back; banks, parcels and zoning wait until then.",
                );
            }
        }
        if self.kicked_outage != n
            && !self.entity.clients.is_empty()
            && self.writer.queued() >= writer::MAX_QUEUED
        {
            self.kicked_outage = n;
            log!(
                Error,
                "The database is still unavailable and {} saves are held in memory: disconnecting the players",
                self.writer.queued()
            );
            self.save_and_world_kick_all().await;
        }
    }

    /// Says (and refuses) what cannot be done while the database is away.
    pub(crate) fn refused_for_outage(&mut self, id: u16) -> bool {
        let away = self.writer.outage().is_some();
        if away && let Some(c) = self.cl(id) {
            c.message(
                inventory::chat_color::RED,
                "The database is unavailable: try again later.",
            );
        }
        away
    }

    pub async fn process(&mut self) {
        let t = self.timed().then(Instant::now);
        self.watch_database_outage().await;
        self.open_net().await;
        // stream_identifier.Process / PopIdentified: a Client per identified stream
        let identified = match self.net.as_mut() {
            Some(n) => {
                n.identify();
                std::mem::take(&mut n.identified)
            }
            None => vec![],
        };
        for addr in identified {
            if self.asleep {
                // sent here by world as the zone shut down (`OP_ZoneIncClient` was ignored)
                log!(
                    Info,
                    "No zone to take [{}]:[{}], closing",
                    addr.ip(),
                    addr.port()
                );
                if let Some(p) = self.net.as_mut().and_then(|n| n.peers.get_mut(&addr)) {
                    p.conn.close(Instant::now());
                }
                continue;
            }
            log!(Info, "New client from [{}]:[{}]", addr.ip(), addr.port());
            self.client_new(addr);
        }
        if self.world.connected() {
            self.world_was_connected = true;
        } else if self.world_was_connected && self.is_zone_loaded() {
            for c in self.entity.clients.values_mut() {
                c.channel_message_send(
                    None,
                    None,
                    chat::CHAN_BROADCAST,
                    0,
                    100,
                    b"WARNING: World server connection lost",
                );
            }
            self.world_was_connected = false;
        }
        if self.is_zone_loaded() {
            // entity_list.Process (CheckSpawnQueue), then MobProcess: clients, then NPCs
            self.phase("phase: net open and identify", t);
            let t = self.timed().then(Instant::now);
            self.update_frame_time();
            self.sync_evolving_delay();
            self.check_spawn_queue();
            // MobProcess's idle rule, before any pass over the NPCs
            self.update_sleepers().await;
            self.phase("phase: frame time and spawn queue", t);
            let t = self.timed().then(Instant::now);
            self.poll_reload_jobs();
            Box::pin(self.process_reload_queue()).await;
            Box::pin(self.process_quest_hot_reload()).await;
            Box::pin(self.process_client_spells()).await;
            Box::pin(self.process_beacons()).await;
            Box::pin(self.process_spell_projectiles()).await;
            Box::pin(self.process_bard_songs()).await;
            self.process_gravity();
            Box::pin(self.process_viruses()).await;
            self.process_xtargets();
            self.process_aggro_meters();
            self.phase("phase: client spells", t);
            let t = self.timed().then(Instant::now);
            Box::pin(self.process_clients()).await;
            self.process_dz_removal_timers();
            self.phase("phase: process_clients", t);
            let t = self.timed().then(Instant::now);
            // the NPC's own pass (NPC::Process: SpellProcess, the cast checks of AI_Process): upstream's MobProcess walks
            // `mob_list`, an unordered_map that yields the newest mob first, so a client that entered after the NPCs
            // swings before an NPC's autocast timer is looked at in the same frame (the order of the two draws)
            Box::pin(self.process_npc_spells()).await;
            Box::pin(self.npc_process_all()).await;
            self.phase("phase: npc_process_all", t);
            let t = self.timed().then(Instant::now);
            Box::pin(self.process_spell_ticks()).await;
            Box::pin(self.process_npc_tick_events()).await;
            self.door_object_process();
            self.trap_process().await;
            Box::pin(self.process_corpses()).await;
            self.barter_expire_escrow().await;
            self.phase("phase: spell ticks, doors, corpses", t);
            let t = self.timed().then(Instant::now);
            Box::pin(self.quest_process()).await;
            self.phase("phase: quests", t);
            let t = self.timed().then(Instant::now);
            if !Box::pin(self.zone_process()).await {
                self.zone_shutdown(false).await;
            }
            self.phase("phase: zone_process", t);
        }
        let t = self.timed().then(Instant::now);
        self.qs_check_for_connect_state();
        self.update_who_tick();
        self.pump_all();
        if let Some(n) = self.net.as_mut() {
            n.flush();
        }
        self.phase(
            "phase: pump_all (decode and handle client packets) and flush",
            t,
        );
    }

    /// Metrics on when `server.metrics.port` is set; otherwise nothing changes and nothing listens.
    pub fn enable_metrics_if_configured(&mut self) {
        if self.cfg.metrics_port == 0 {
            return;
        }
        let m = metrics::ZoneMetrics::new();
        m.watch_saves(&mut self.writer);
        self.metrics = Some(m);
    }

    /// `server.metrics.port` + 1 + (this zone's UDP port - `server.zones.ports.low`) on 127.0.0.1 (world serves on the port itself), so each
    /// zone process of a launcher gets its own port. Not started when the metrics are off.
    async fn start_metrics_server(&mut self) {
        let Some(m) = &self.metrics else { return };
        let off = 1 + self.cfg.zone_port.saturating_sub(self.cfg.zone_port_low);
        let Some(port) = self.cfg.metrics_port.checked_add(off) else {
            log!(
                Warning,
                "Metrics port [{}] + [{off}] is out of range",
                self.cfg.metrics_port
            );
            return;
        };
        match eq_metrics::serve(port, m.registry.clone()).await {
            Ok((addr, task)) => {
                log!(Info, "Metrics on http://{addr}/metrics");
                self.metrics_task = Some(task);
            }
            Err(e) => log!(Warning, "Unable to bind metrics port [{port}]: {e}"),
        }
    }

    /// The EQStreamManager is created on the first loop pass that has a zone port. A port that cannot be
    /// bound is given back: world assigns another one and the bind is tried again after `NET_RETRY`.
    pub async fn open_net(&mut self) {
        if self.net.is_some() || self.cfg.zone_port == 0 {
            return;
        }
        if self.net_retry_at.is_some_and(|at| Instant::now() < at) {
            return;
        }
        self.start_metrics_server().await;
        self.start_api_service().await;
        log!(
            Info,
            "Starting EQ Network server on port [{}]",
            self.cfg.zone_port
        );
        let sock =
            match tokio::net::UdpSocket::bind((self.cfg.bind_address.as_str(), self.cfg.zone_port))
                .await
            {
                Ok(s) => s,
                Err(e) => {
                    // The zone would stay up without a socket while world sends clients to the port.
                    // A connect info without a port makes world hand out the next port of its range.
                    log!(
                        Error,
                        "Unable to bind UDP port [{}]: {e}, asking world for another port",
                        self.cfg.zone_port
                    );
                    self.cfg.zone_port = 0;
                    self.net_retry_at = Some(Instant::now() + NET_RETRY);
                    self.send_connect_info();
                    return;
                }
            };
        match size_udp_buffer(&sock) {
            Ok(n) => log!(Info, "UDP receive buffer: [{n}] bytes"),
            Err(e) => log!(Warning, "Unable to size the UDP receive buffer: {e}"),
        }
        let r = &self.rules;
        let opts = eq_stream::Opts {
            resend_delay_ms: r.i("Network:ResendDelayBaseMS") as f64,
            resend_delay_factor: r.r("Network:ResendDelayFactor") as f64,
            resend_delay_min: r.i("Network:ResendDelayMinMS").max(0) as u64,
            resend_delay_max: r.i("Network:ResendDelayMaxMS").max(0) as u64,
            encode_passes: if r.b("Network:CompressZoneStream") {
                [eq_stream::ENCODE_COMPRESSION, eq_stream::ENCODE_NONE]
            } else {
                [eq_stream::ENCODE_NONE; 2]
            },
            ..eq_stream::Opts::default()
        };
        let ops = match std::fs::read_to_string(self.cfg.rof2_opcodes_path()) {
            Ok(t) => eq_rof2::OpcodeMap::parse_with_extensions(&t),
            Err(e) => {
                log!(
                    Netcode,
                    "[OPCODES] Error loading opcodes file [{}] ({e}); using eq-rof2's patch_RoF2.conf",
                    self.cfg.rof2_opcodes_path().display()
                );
                eq_rof2::OpcodeMap::parse_with_extensions(include_str!(
                    "../../eq-rof2/data/patch_RoF2.conf"
                ))
            }
        };
        let mut net = Net::new(sock, opts, ops);
        net.metrics = self.metrics.clone();
        let sock = net.sock.clone();
        tokio::spawn(udp_reader(sock, self.udp_tx.clone()));
        self.net = Some(net);
    }
}

/// Datagrams waiting for the main loop. The C++ handles each datagram in the receive callback; here
/// they wait while the loop awaits the database. When this many wait the reader stops reading
/// (backpressure): the datagrams then wait in the socket's own buffer, and the kernel drops what
/// does not fit there, as it would for the C++ while its loop is busy. The EQ stream resends what
/// the peer did not acknowledge, so a drop costs a retransmit, never a lost packet.
const UDP_QUEUE: usize = 16384;

/// The socket's own receive buffer. The queue above only fills while the loop runs; while the loop waits (a
/// database read, a long handler) the datagrams pile up in the socket, and the operating system's default (64 KB
/// on Windows: some 50 datagrams) overflows in the first moments of a stall: the soak (50 bots, stalls of up to
/// 6.7 s) lost datagrams there long before the queue was full. 4 MB holds a few seconds of 50 bots.
const UDP_RCVBUF: usize = 4 << 20;

/// Asks for `UDP_RCVBUF` bytes of receive buffer; the size the system really gave is returned (it may cap it).
fn size_udp_buffer(sock: &tokio::net::UdpSocket) -> std::io::Result<usize> {
    let s = socket2::SockRef::from(sock);
    s.set_recv_buffer_size(UDP_RCVBUF)?;
    s.recv_buffer_size()
}

/// The receive task: queues each datagram, waiting for room when the queue is full.
async fn udp_reader(
    sock: std::sync::Arc<tokio::net::UdpSocket>,
    tx: Sender<(std::net::SocketAddr, Vec<u8>)>,
) {
    let mut buf = vec![0u8; 65536];
    loop {
        match sock.recv_from(&mut buf).await {
            Ok((n, a)) => {
                if tx.send((a, buf[..n].to_vec())).await.is_err() {
                    return;
                }
            }
            // Windows reports an ICMP port unreachable as an error on the next recv
            Err(_) => continue,
        }
    }
}

/// What a server fork plugs into zone: its hooks and its rule table (PLAN §5.2, §5.6)
#[derive(Clone)]
pub struct Hooks {
    pub zone: std::sync::Arc<dyn hooks::ZoneHooks>,
    pub npc: std::sync::Arc<dyn npc_hooks::NpcHooks>,
    pub rules: rules::RuleTable,
    /// the formulas for stats, experience, combat and spells (`eq_formulas::Formulas` over the
    /// stock `Mob` and `Rules`); a fork overrides the ones it changes
    pub formulas: std::sync::Arc<eq_formulas::DynFormulas>,
}

impl Hooks {
    /// Upstream EQEmu: no hook changes anything, the table is upstream's ruletypes.h
    pub fn vanilla() -> Self {
        Hooks {
            zone: std::sync::Arc::new(hooks::Vanilla),
            npc: std::sync::Arc::new(npc_hooks::Vanilla),
            rules: rule_defaults::DEFAULTS,
            formulas: eq_formulas::vanilla_formulas(),
        }
    }
}

/// Startup as main.cpp: config, database, rules, zone store, then the world link and the loop.
/// `args` are the command line arguments after the program name.
pub async fn run(args: Vec<String>, cfg_path: &std::path::Path, hooks: Hooks) -> i32 {
    run_with(args, cfg_path, hooks, None).await
}

/// `run` for a zone that is a thread of a process hosting several (`rust-server`): the host has started
/// the log system and owns the shutdown, so this thread only takes a log scope of its own, and the loop
/// ends when the host says so or when the zone it booted shuts down. One zone per thread: the timers'
/// clock and the log scope are thread-local, so call it on a thread of its own with a current-thread
/// runtime, as `rust-zone`'s `main` does.
pub async fn run_hosted(
    args: Vec<String>,
    cfg_path: &std::path::Path,
    hooks: Hooks,
    hosted: host::Hosted,
) -> i32 {
    run_with(args, cfg_path, hooks, Some(hosted)).await
}

async fn run_with(
    args: Vec<String>,
    cfg_path: &std::path::Path,
    hooks: Hooks,
    hosted: Option<host::Hosted>,
) -> i32 {
    if hosted.is_some() {
        let ls = eq_log::instance();
        ls.enter_thread_scope(eq_log::Platform::Zone);
        // until a zone is booted here (which names it), the console lines say which thread speaks
        if let Some(name) = std::thread::current().name() {
            ls.set_origination_info(eq_log::OriginationInfo {
                zone_short_name: name.to_string(),
                ..Default::default()
            });
        }
    } else {
        eq_log::init(eq_log::Platform::Zone);
    }
    log!(Info, "Loading server configuration");
    let mut cfg = match Config::load(cfg_path) {
        Ok(c) => c,
        Err(e) => {
            log!(Error, "Loading server configuration failed: {e}");
            return 1;
        }
    };
    let (zone_name, instance_id, launcher, launched, port) = parse_args(&args);
    if let Some(p) = port {
        cfg.zone_port = p;
    }
    if hosted.is_some() {
        cfg.db = cfg.db.hosted();
        cfg.content_db = cfg.content_db.map(config::DbCfg::hosted);
    }
    let mut db = Db::connect(&cfg.db);
    // multi-tenancy: the content tables from the content database (content_db.Connect)
    if let Some(c) = &cfg.content_db {
        db = match db.with_content(&cfg.db, c) {
            Ok(d) => {
                log!(Info, "Content tables are read from [{}]", c.name);
                d
            }
            Err((d, why)) => {
                log!(Error, "{why}; reading content from [{}]", cfg.db.name);
                d
            }
        };
    }
    log!(Info, "Connecting to MySQL");
    if let Err(e) = db::waiting(db.conn()).await.0 {
        log!(Error, "Cannot continue without a database connection: {e}");
        return 1;
    }
    // main.cpp: SetDatabase()->SetLogPath()->LoadLogDatabaseSettings()->SetGMSayHandler()->StartFileLogs()
    // (the gmsay handler is registered by the zone's chat code through eq_log::instance().set_gmsay_handler)
    if hosted.is_some() {
        // the host loaded the settings; this thread only opens its own log file
        eq_log::instance().start_file_logs("");
    } else if let Ok(mut c) = db::waiting(db.conn()).await.0 {
        let logs = eq_log::resolve_log_path(&cfg.dir, &cfg.logs_dir);
        eq_log::start(eq_log::Platform::Zone, &logs, &mut c, false).await;
    }
    // main.cpp: zone does not boot on a database that waits for updates; world applies them. (A hosted
    // zone starts after the world of its process has booted, which is after world's own update run.)
    // The C++ exits after 5 seconds; a service manager then restarts it in a loop while world migrates
    // (a release health check sees restarts as a crash). Wait for world's update run instead, up to 5
    // minutes (a backup plus migrations), then exit as the C++ does.
    if cfg.auto_database_updates
        && hosted.is_none()
        && let Some(pool) = db.pool.clone()
    {
        let update = eq_db_update::DatabaseUpdate::new(pool);
        let update = {
            let bots = update.bots_enabled_in_database().await;
            update.set_bots_enabled(bots)
        };
        let mut waited = 0;
        while update.has_pending_updates().await {
            if waited >= 300 {
                log!(Info, "Exiting due to pending database updates");
                return 0;
            }
            log!(
                Warning,
                "Database is not up to date [world] needs to be ran to apply updates, waiting"
            );
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            waited += 5;
        }
    }
    let (tx, rx) = unbounded_channel();
    // main.cpp SetGMSayHandler, and the Discord handler of the zone's port assignment
    log_relay::register(&tx, hosted.is_some());
    let mut s = Server::new(cfg, db, tx);
    if let Some(content) = hosted.as_ref().and_then(|h| h.content.as_ref()) {
        s.items.source = Box::new(item_data::PooledItems::new(content.items.clone()));
    }
    if let Some(saves) = hosted.as_ref().and_then(|h| h.saves.as_ref()) {
        // before the metrics are set up: each zone times the jobs it queues itself
        s.writer = saves.clone();
    }
    s.handoffs = hosted
        .as_ref()
        .and_then(|h| h.handoffs.as_ref())
        .map(|h| h.zone());
    s.hosted = hosted;
    s.enable_metrics_if_configured();
    s.rules = Rules::with_defaults(hooks.rules);
    s.rules.formulas = rules::FormulaHandle(hooks.formulas);
    s.store.hooks = Some(hooks.zone.clone());
    s.hooks = hooks.zone;
    s.npc_hooks = hooks.npc;
    s.launcher_name = launcher;
    s.launched_name = launched;
    // nobody is here yet: the boot waits for database connections, and ends the process when one is
    // refused all the same (a table read as empty)
    let (started, refused) = db::waiting(s.startup()).await;
    if !started || refused {
        return 1;
    }
    // main.cpp: ZoneCLI::CommandHandler runs the `tests:` commands instead of the zone
    if args.first().map(String::as_str) == Some("tests:zone-state") {
        return s.cli_test_zone_state("soldungb").await;
    }
    // ZoneCLI::SidecarServeHttp
    if args.first().map(String::as_str) == Some("sidecar:serve-http") {
        return s.sidecar_serve_http(&args[1..]).await;
    }
    let loads = async {
        s.load_player_event_settings().await;
        s.load_profanity().await;
        s.purge_quest_globals().await;
    };
    if db::waiting(loads).await.1 {
        return 1;
    }
    serve(s, rx, zone_name, instance_id).await
}

/// main.cpp's argument handling: `[zone[:port] [launcher [instance]]]`; a "dynamic_" name or no
/// name means sleep until world boots a zone. Returns (zone, instance, launcher, launched, port).
pub fn parse_args(args: &[String]) -> (String, u32, String, String, Option<u16>) {
    let mut instance_id = 0;
    let mut launcher = "NONE".to_string();
    if args.is_empty() {
        return (".".into(), 0, launcher, ".".into(), None);
    }
    if args.len() >= 2 {
        launcher = args[1].clone();
    }
    if args.len() >= 3 {
        instance_id = strings::to_int(&args[2]) as u32;
    }
    let mut parts = args[0].split(':');
    let z_name = parts.next().unwrap_or("").to_string();
    let port = parts.next().map(|p| strings::to_int(p) as u16);
    let zone = if z_name.starts_with("dynamic_") {
        ".".to_string()
    } else {
        z_name.clone()
    };
    (zone, instance_id, launcher, z_name, port)
}

/// The event loop (EQ::EventLoop with the 32 ms process timer).
/// Handle every world / queryserv message that has already arrived, before the tick runs the
/// clients' packets. The C++ loop reads `worldserver` before `entity_list.Process`, so an
/// admission (ServerOP_ZoneIncClient) sent before the client connected is always known by the
/// time its OP_ZoneEntry is handled (the select! below would otherwise pick the tick first on a
/// busy zone). Not what the soak's "failed zone auth check" findings were: those are the kicked
/// old session of the same lsid removing the new admission, as in the C++.
async fn drain_link_events(s: &mut Server, rx: &mut UnboundedReceiver<(&'static str, LinkEvent)>) {
    // the link readers are tasks on this thread: let them hand over what they have read
    tokio::task::yield_now().await;
    while let Ok((name, e)) = rx.try_recv() {
        s.on_link_event(name, e);
        s.run_deferred().await;
    }
}

pub async fn serve(
    mut s: Server,
    mut rx: UnboundedReceiver<(&'static str, LinkEvent)>,
    zone_name: String,
    instance_id: u32,
) -> i32 {
    // `startup` may have run on another thread
    evolving_items::install(s.evolving_items.clone());
    s.follow_log();
    s.qs_check_for_connect_state();
    s.connect_world();
    if zone_name.is_empty() || zone_name == "." {
        log!(Info, "Entering sleep mode");
    } else {
        let id = s.store.zone_id(&zone_name);
        if !s.zone_bootup(id, instance_id, true).await {
            log!(Error, "Zone Bootup failed :: Zone::Bootup");
        }
    }
    let start = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(32));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // DaybreakConnectionManager's update timer (tic_rate_hertz 60): connection ticks, resends
    let mut stream_tick = tokio::time::interval(Duration::from_micros(16_667));
    stream_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let Some(mut udp_rx) = s.udp_rx.take() else {
        return 1;
    };
    let Some(mut api_rx) = s.api.rx.take() else {
        return 1;
    };
    let Some(mut answer_rx) = s.answers.rx.take() else {
        return 1;
    };
    let stats = s.loop_stats.clone();
    // SIGINT, SIGTERM and SIGHUP end the loop and run the shutdown below (write-behind flush, zone save);
    // a hosted zone has no signal handler of its own: its host passes the signal on
    let shutdown = host::shutdown(s.hosted.as_ref());
    tokio::pin!(shutdown);
    // The limit of the shutdown starts with the signal, not when the loop gets to it: a handler may be
    // waiting for a save then. A second signal to a zone process ends the waits at once.
    let (writer, stop, hosted) = (
        s.writer.clone(),
        host::shutdown(s.hosted.as_ref()),
        s.hosted.is_some(),
    );
    tokio::spawn(async move {
        stop.await;
        if writer.outage().is_some() {
            log!(
                Error,
                "Shutting down while the database is unavailable: {} save(s) are waiting {}; up to {:?} more for it",
                writer.queued(),
                writer.unwritten().unwrap_or_default(),
                writer::SHUTDOWN_FLUSH
            );
        }
        writer.close(writer::SHUTDOWN_FLUSH);
        if !hosted {
            hurry_on_signal(&writer, eq_servertalk::shutdown_signal).await;
        }
    });
    let status = s.hosted.as_ref().map(|h| h.status.clone());
    let mut was_loaded = false;
    while s.running {
        if let Some(st) = &status {
            let loaded = s.is_zone_loaded();
            st.report(&s);
            // `asleep`: it booted and shut down between two of these looks
            if s.asleep || was_loaded && !loaded {
                // a hosted zone does not go back to sleep: its thread ends and the host starts a fresh
                // one when it wants another sleeping zone (content is shared, a start costs little)
                log!(Info, "Zone shut down, ending its thread");
                break;
            }
            was_loaded = loaded;
        }
        tokio::select! {
            due = tick.tick() => {
                drain_link_events(&mut s, &mut rx).await;
                // thread_cpu reads a file in /proc: only when something consumes the time
                let (t0, c0) = (Instant::now(), s.timed().then(loop_stats::thread_cpu));
                let cpu = || c0.map_or(Duration::ZERO, |c0| loop_stats::thread_cpu() - c0);
                timer::set_current_time(start);
                if let Some(m) = &s.metrics {
                    m.tick_lag.observe(t0.saturating_duration_since(due.into_std()));
                }
                if let Some(st) = &stats {
                    let mut st = st.lock().unwrap();
                    let lag = t0.saturating_duration_since(due.into_std());
                    st.tick_lag_us.push(lag.as_micros() as u32);
                    let n = std::mem::take(&mut st.udp_since_tick);
                    st.udp_per_tick.push(n);
                    st.udp_queue.push(udp_rx.len() as u32);
                    st.client_backlog_max.push(s.net.as_ref().map_or(0, |n| n.backlog_max()) as u32);
                    st.clients.push(s.numclients);
                    let in_use = 1500u32.saturating_sub(s.entity.free_ids.len() as u32);
                    let (npcs, corpses) = (s.entity.npcs.len() as u32, s.entity.corpses.len() as u32);
                    st.ids_in_use.push(in_use);
                    st.npcs.push(npcs);
                    st.corpses.push(corpses);
                    st.last_counts = [in_use, npcs, corpses];
                }
                s.process().await;
                if let Some(m) = &s.metrics {
                    m.tick_done(t0.elapsed(), cpu());
                    m.update(&s);
                }
                if let Some(st) = &stats {
                    let mut st = st.lock().unwrap();
                    st.tick_wall_us.push(t0.elapsed().as_micros() as u32);
                    st.tick_cpu_us.push(cpu().as_micros() as u32);
                }
            }
            // Net::tick has nothing to do with no peer: a sleeping or empty zone is not woken 60 times a second
            _ = stream_tick.tick(), if s.net.as_ref().is_some_and(|n| !n.peers.is_empty()) => {
                let t0 = Instant::now();
                if let Some(n) = s.net.as_mut() {
                    n.tick();
                }
                if let Some(st) = &stats {
                    st.lock().unwrap().stream_wall_us.push(t0.elapsed().as_micros() as u32);
                }
            }
            Some((a, d)) = udp_rx.recv() => {
                let t0 = Instant::now();
                // a packet handled on arrival starts its timers from now, not from the last tick
                timer::set_current_time(start);
                if let Some(n) = s.net.as_mut() {
                    n.on_udp(a, &d);
                }
                if let Some(id) = s.take_datagram(a) {
                    Box::pin(s.datagram_packets(id, a, &mut rx)).await;
                }
                if let Some(st) = &stats {
                    let mut st = st.lock().unwrap();
                    st.udp_since_tick += 1;
                    st.udp_wall_us.push(t0.elapsed().as_micros() as u32);
                }
            }
            Some((name, e)) = rx.recv() => {
                let (t0, c0) = (Instant::now(), stats.is_some().then(loop_stats::thread_cpu));
                s.on_link_event(name, e);
                s.run_deferred().await;
                s.pump_zoning();
                if let Some(st) = &stats {
                    let mut st = st.lock().unwrap();
                    st.link_wall_us.push(t0.elapsed().as_micros() as u32);
                    let cpu = c0.map_or(Duration::ZERO, |c0| loop_stats::thread_cpu() - c0);
                    st.link_cpu_us.push(cpu.as_micros() as u32);
                }
            }
            Some(finish) = answer_rx.recv() => {
                finish(&mut s);
                s.run_deferred_boxed().await;
            }
            Some(call) = api_rx.recv() => {
                s.api_call(call).await;
            }
            sig = &mut shutdown => {
                if s.hosted.is_some() {
                    log!(Info, "The host is shutting down");
                } else {
                    log!(Info, "Recieved signal: [{sig}]");
                }
                s.running = false;
            }
        }
    }
    if s.is_zone_loaded() {
        s.zone_shutdown_at_exit().await;
    }
    s.log_unhandled_opcodes();
    let _ = s.writer.hold_all().await;
    // a hosted zone's queue is its host's, which may still write it and says what it could not
    if s.hosted.is_none()
        && let Some(lost) = s.writer.unwritten()
    {
        log!(Error, "Saves not written at shutdown, lost: {lost}");
    }
    // not Stopped for a refused boot: whoever started the zone counts it as a failure
    if s.boot_refused {
        return 1;
    }
    if let Some(st) = &status {
        st.set_state(host::State::Stopped);
    }
    log!(Info, "Proper zone shutdown complete.");
    0
}

/// A second signal to a zone process ends the waits at once. Not a SIGTERM again: eqlaunch sends one
/// more after 10 s to a zone that is still writing.
async fn hurry_on_signal<F: std::future::Future<Output = i32>>(
    writer: &writer::DbWriter,
    next: impl Fn() -> F,
) {
    const SIGTERM: i32 = 15;
    while next().await == SIGTERM {}
    writer.close(Duration::ZERO);
}

#[cfg(test)]
mod signal_tests {
    use super::*;

    #[tokio::test]
    async fn a_sigterm_again_does_not_end_the_waits_for_the_saves() {
        let w = writer::DbWriter::new(db::Db::none());
        w.submit(7, |_| async { db::note_fail() }).await;
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let rx = std::sync::Arc::new(tokio::sync::Mutex::new(rx));
        let hurry = w.clone();
        tokio::spawn(async move {
            let next = || {
                let rx = rx.clone();
                async move { rx.lock().await.recv().await.unwrap_or(2) }
            };
            hurry_on_signal(&hurry, next).await;
            // holds the channel's sender side alive until here
        });
        tx.send(15).unwrap();
        let wait = Duration::from_millis(300);
        let held = tokio::time::timeout(wait, w.hold_at(7, "test")).await;
        assert!(held.is_err(), "still waiting for the save");
        tx.send(2).unwrap();
        let held = tokio::time::timeout(wait * 10, w.hold_at(7, "test")).await;
        assert!(held.is_ok(), "SIGINT ends the wait");
    }
}

/// Sends a packet that a task built to the loop: it is queued for the client `id` when that
/// client is still the character `cid`.
pub fn late_packet(
    events: &tokio::sync::mpsc::UnboundedSender<(&'static str, LinkEvent)>,
    id: u16,
    cid: u32,
    op: eq_rof2::EmuOp,
    data: Vec<u8>,
) {
    let mut b = id.to_le_bytes().to_vec();
    b.extend(cid.to_le_bytes());
    b.extend(op.0.to_le_bytes());
    b.extend(data);
    let _ = events.send(("late_packet", LinkEvent::Message(0, b)));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The C++ reads world before it runs the clients; so does the tick now.
    #[tokio::test]
    async fn pending_world_messages_are_handled_before_a_tick() {
        use crate::structs::emu::ServerZoneIncomingClient_Struct;
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let (tx, mut rx) = unbounded_channel();
        let mut inc: ServerZoneIncomingClient_Struct = crate::pod::zeroed();
        inc.zoneid = 2;
        inc.accid = 7;
        inc.charid = 9;
        inc.lsid = 1000;
        inc.wid = 50;
        crate::pod::strn0cpy(&mut inc.charname, b"Admitted");
        tx.send((
            "world",
            LinkEvent::Message(
                crate::servertalk::OP_ZONE_INC_CLIENT,
                crate::pod::bytes(&inc).to_vec(),
            ),
        ))
        .unwrap();
        assert!(s.zone.as_mut().unwrap().get_auth(b"Admitted").is_none());
        drain_link_events(&mut s, &mut rx).await;
        assert!(s.zone.as_mut().unwrap().get_auth(b"Admitted").is_some());
    }

    #[tokio::test]
    async fn the_udp_socket_gets_a_receive_buffer_that_holds_a_stall() {
        let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        // the system may cap what it gives, but not below a megabyte on any platform this runs on
        let got = size_udp_buffer(&sock).unwrap();
        assert!(got >= 1 << 20, "receive buffer of {got} bytes");
    }

    #[tokio::test]
    async fn udp_flood_is_dropped_when_the_queue_is_full() {
        let sock = std::sync::Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let to = sock.local_addr().unwrap();
        let (tx, mut rx) = channel(2);
        tokio::spawn(udp_reader(sock, tx));
        let peer = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        for i in 0..10u8 {
            peer.send_to(&[0, i], to).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut got = vec![];
        while let Ok((_, d)) = rx.try_recv() {
            got.push(d);
        }
        assert_eq!(got, vec![vec![0, 0], vec![0, 1]]);
    }

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn command_line_like_main_cpp() {
        assert_eq!(
            parse_args(&[]),
            (".".into(), 0, "NONE".into(), ".".into(), None)
        );
        assert_eq!(
            parse_args(&a(&["dynamic_01"])),
            (".".into(), 0, "NONE".into(), "dynamic_01".into(), None)
        );
        assert_eq!(
            parse_args(&a(&["qeynos2:7005", "zone"])),
            (
                "qeynos2".into(),
                0,
                "zone".into(),
                "qeynos2".into(),
                Some(7005)
            )
        );
        assert_eq!(
            parse_args(&a(&["dynamic_rust", "launcherx", "12"])),
            (
                ".".into(),
                12,
                "launcherx".into(),
                "dynamic_rust".into(),
                None
            )
        );
    }
}
