//! Lua quest engine: a port, in slices, of upstream `zone/lua_parser.cpp`, `lua_parser_events.cpp`, the
//! `lua_mob/lua_client/lua_npc/lua_entity` bindings and the Lua parts of `quest_parser_collection.cpp`,
//! on mlua + LuaJIT. The zone is behind [`QuestHost`]; `crates/zone` implements it and drives the engine.
//!
//! Ported (upstream 1d9cb5c): script discovery (`GetQIByNPCQuest`, player, global_npc, global_player,
//! encounters) and its precedence, one Lua environment per script ("package") that falls back to `_G`,
//! `script_init.lua` loading, event dispatch local -> global -> encounter-registered (first non-zero
//! return wins), the event argument tables for say/spawn/death/death_complete/enter_zone/timer/
//! encounter_load/encounter_unload, `eq.set_timer/stop_timer`, `eq.load_encounter/unload_encounter`,
//! `eq.register_npc_event/register_player_event`, and Mob/Client/NPC/Spell methods listed in
//! `bindings.rs`. Lua errors are logged and kept (max 30, `#questerrors`), never propagated.

mod act_api;
mod api;
pub mod api_list;
mod args;
mod bindings;
mod bot_api;
mod buff_api;
pub mod check;
mod constants;
mod create_npc_api;
mod ctor;
pub mod cz_api;
mod data_api;
mod database_api;
mod dispatch;
mod engine;
mod entity_list_api;
mod eq_lookup_api;
mod eq_misc;
mod eq_spell_api;
mod eq_world_api;
mod event;
mod exp_mod_api;
mod expedition_api;
mod get_api;
mod group_api;
mod handin;
mod hate_api;
mod host;
mod instance_api;
mod item_api;
mod item_fields;
mod item_inst_api;
mod lockout_api;
mod mail_api;
mod mob_api;
mod mob_misc_api;
mod mods;
mod move_api;
mod name_lookup_api;
mod object_api;
mod packet_api;
mod recipe_api;
mod register;
mod saylink_inject;
mod scripts;
mod stat_bonuses_api;
mod task_api;
mod timers;
mod zone_events;

pub use act_api::{ActOp, AttackOptions, NpcOp};
pub use api::CORPSE_VAR;
pub use create_npc_api::NpcSpec;
pub use event::Event;
pub use host::ExpModScope;
pub use host::{BagItem, BotRow, SqlConn, SqlParam, SqlReply, SqlSession, SqlVal};
pub use host::{
    BucketScope, BuffFadeKind, ClientOp, ClientSpells, CorpseInfo, CorpseOp, DataCall, DoorInfo,
    DoorOp, DzInfo, DzLocArg, DzOpKind, EntKind, EntRef, ExpCall, ExpReply, FactionArgs, GroupOp,
    HateFilter, HostAction, IllusionArgs, InstanceCall, ItemExt, ItemInfo, ItemVal, LdonStats,
    ListOp, LosTarget, MobInfo, MobOp, MobQuery, ObjectInfo, ObjectOp, QuestHost, STATE_AMNESIAC,
    STATE_DIVINE_AURA, STATE_ENRAGED, STATE_FEARED, STATE_MEZZED, STATE_ROOTED, STATE_SILENCED,
    STATE_STUNNED, SlotItem, SpawnInfo, SpawnOp, SpawnSlot, SummonItem, TradeData, WholeItem,
};
pub use host::{
    STATE_AUTO_ATTACK, STATE_DEAD, STATE_DUELING, STATE_EXP_ENABLED, STATE_IN_GUILD,
    STATE_LINKDEAD, STATE_MELEE_DISABLED,
};
pub use mods::{ModOut, ModVal};
pub use packet_api::unhandled_opcode_data;
pub use register::{
    DEFAULT_COMMAND_STATUS, ScriptCommand, ScriptSetting, SettingValue, is_setting_name,
};
pub use zone_events::ZoneArgs;

pub use mlua;
use mlua::{Function, Lua, Table, Value};

/// The damage events' fields (`handle_npc_damage` / `handle_player_damage`): "entity_id damage spell_id skill_id
/// is_damage_shield is_avoidable buff_slot is_buff_tic special_attack".
/// handle_npc_payload / handle_player_payload / handle_zone_payload: "payload_id payload_value"
pub(crate) fn set_payload_args(t: &Table, data: &str) -> mlua::Result<()> {
    let data = data.trim_start();
    let (id, value) = data.split_once(' ').unwrap_or((data, ""));
    t.set("payload_id", id.parse::<i64>().unwrap_or(0))?;
    t.set("payload_value", value)
}

fn set_damage_args(t: &Table, data: &str) -> mlua::Result<()> {
    let f: Vec<i64> = data
        .split_whitespace()
        .map(|s| s.parse().unwrap_or(0))
        .collect();
    let n = |i: usize| f.get(i).copied().unwrap_or(0);
    t.set("entity_id", n(0))?;
    t.set("damage", n(1))?;
    t.set("spell_id", n(2))?;
    t.set("skill_id", n(3))?;
    t.set("is_damage_shield", n(4) != 0)?;
    t.set("is_avoidable", n(5) != 0)?;
    t.set("buff_slot", n(6))?;
    t.set("is_buff_tic", n(7) != 0)?;
    t.set("special_attack", n(8))
}

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

/// `ZONE_CONTROLLER_NPC_ID`.
const ZONE_CONTROLLER_NPC_ID: u32 = 10;
/// `RuleI(World, MaximumQuestErrors)` default.
const MAX_QUEST_ERRORS: usize = 30;

/// Extra Lua a downstream crate adds to every fresh Lua state: called on the engine thread right after
/// the stock bindings are installed (and again after each `reload_quests`), before the init scripts
/// run. It may add globals, `eq` functions and methods on the class tables (`Client`, `Mob`, `NPC`...).
/// The host is the engine's `QuestHost`, for `act(HostAction::Custom {..})` and the reads.
pub type LuaExtension = std::sync::Arc<dyn Fn(&Lua, &Rc<dyn QuestHost>) + Send + Sync>;

/// The entity a `Mob` / `Client` / `NPC` userdata stands for (for functions added by a
/// [`LuaExtension`]); None when the value is not one of the engine's entity objects.
pub fn entity_ref(ud: &mlua::AnyUserData) -> Option<EntRef> {
    ud.borrow::<bindings::Ent>().ok().map(|e| e.r)
}

/// `PathManager::GetQuestPaths()` / `GetLuaModulePaths()`.
#[derive(Clone, Debug, Default)]
pub struct QuestPaths {
    pub quest_dirs: Vec<PathBuf>,
    pub lua_module_dirs: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TimerOwner {
    Mob(EntRef),
    Encounter(String),
    /// `Zone::SetTimer`: the zone's own script hears EVENT_TIMER
    Zone,
}

#[derive(Clone, Debug)]
pub(crate) struct QTimer {
    pub serial: u64,
    pub owner: TimerOwner,
    pub name: String,
    /// the period after a firing (`Timer::set_at_trigger`)
    pub interval: u64,
    /// the duration of the run in progress (`Timer::timer_time`): a `set_timer` of a timer that exists changes it and
    /// not `interval` (`Timer::Start(ms, false)`, questmgr.cpp:593)
    pub current: u64,
    pub next: u64,
}

/// `RunningQuest` (quest_manager.StartQuest / EndQuest): who the running script belongs to.
#[derive(Clone, Debug, Default)]
pub(crate) struct Running {
    pub owner: Option<EntRef>,
    pub initiator: Option<EntRef>,
    pub encounter: String,
    /// `RunningQuest::questitem` (an item event: the item and its shared exp cell), `eq.get_quest_item`
    pub item: Option<(ItemInfo, Rc<std::cell::Cell<u32>>)>,
    /// `RunningQuest::questspell` (a spell event), `eq.get_quest_spell`
    pub spell: Option<u32>,
}

#[derive(Clone)]
pub(crate) struct RegEvent {
    pub event: i32,
    pub encounter: String,
    pub func: Function,
}

#[derive(Default)]
pub(crate) struct State {
    loaded: HashSet<String>,
    /// package -> the file it was (last) loaded from, for per-file reloads
    files: HashMap<String, PathBuf>,
    errors: VecDeque<String>,
    // None = QuestUnloaded, Some(false) = QuestFailedToLoad, Some(true) = loaded by the Lua parser.
    npc: HashMap<u32, bool>,
    player: Option<bool>,
    global_player: Option<bool>,
    /// `bot.lua` / `global_bot.lua` (`GetQIByBotQuest`)
    bot: Option<bool>,
    global_bot: Option<bool>,
    /// `merc.lua` / `global_merc.lua` (`GetQIByMercQuest`)
    merc: Option<bool>,
    global_merc: Option<bool>,
    global_npc: Option<bool>,
    /// `_zone_quest_status` / `_global_zone_quest_status`
    zone_script: Option<bool>,
    global_zone: Option<bool>,
    encounter: HashMap<String, bool>,
    /// `_spell_quest_status`
    spell: HashMap<u32, bool>,
    /// `_item_quest_status`
    item: HashMap<u32, bool>,
    pub running: Vec<Running>,
    /// the entity ids `spawn2` / `unique_spawn` reserved in the event being run: the NPC is made after the event returns, but
    /// the C++ makes it at once, so the entity lists find it meanwhile: (entity id, npc type)
    pub reserved: Vec<(u32, u32)>,
    /// the init scripts are loading: an encounter they load does not drop what they reserved
    pub loading: bool,
    pub timers: Vec<QTimer>,
    /// QuestManager::PTimerList: (owner, name, remaining ms)
    pub paused: Vec<(TimerOwner, String, u64)>,
    next_serial: u64,
    pub encounters_loaded: HashSet<String>,
    pub registered: HashMap<String, Vec<RegEvent>>,
    /// the Lua mods, in load order (their package names)
    pub mods: Vec<String>,
    /// what the scripts registered (`register.rs`)
    reg: register::Registry,
}

/// The registry name of the scripts' `__newindex` (see `Inner::watch_handlers`)
const HANDLER_WATCH: &str = "eq_handler_watch";

pub(crate) struct Inner {
    me: Weak<Inner>,
    pub host: Rc<dyn QuestHost>,
    ext: Option<LuaExtension>,
    paths: QuestPaths,
    /// see [`QuestEngine::set_own_event_names`]
    own_event_names: std::cell::Cell<bool>,
    /// `GetLuaModsPath()` (None: no mods)
    mods_dir: RefCell<Option<PathBuf>>,
    /// the commands a script cannot take; kept over reloads
    server_commands: RefCell<HashSet<String>>,
    /// the maximum hooks (`GetMaxHP`, `GetMaxMana`) each mod had when it last loaded; kept over reloads
    max_mods: RefCell<HashSet<(&'static str, String)>>,
    lua: RefCell<Lua>,
    pub st: RefCell<State>,
    /// the item / entity a player event carries (loot: item and corpse, click door: the door id)
    pub player_extra: RefCell<(Option<ItemInfo>, Option<EntRef>)>,
    /// the `extra_data` of the player event being run (the recipe id of a combine)
    pub player_ed: std::cell::Cell<u32>,
    /// the further items an augment event carries (the item and the augment: `args` of the C++ extra pointers)
    pub extra_items: RefCell<Vec<ItemInfo>>,
    /// the augment ids of the item of the EVENT_LOOT_ADDED being run
    pub loot_augments: std::cell::Cell<[u32; 6]>,
    /// the items of the bot event being run: the trade slots (null where empty) of EVENT_TRADE, the item of
    /// EVENT_EQUIP_ITEM_BOT / EVENT_UNEQUIP_ITEM_BOT
    pub bot_items: RefCell<Vec<Option<ItemInfo>>>,
}

/// The engine. Single-threaded (the zone loop owns it); `Lua` is not `Send`.
pub struct QuestEngine(Rc<Inner>);

fn first_existing(candidates: &[String]) -> Option<PathBuf> {
    candidates
        .iter()
        .map(|c| PathBuf::from(format!("{c}.lua")))
        .find(|p| p.exists())
}

struct NpcArgs<'a> {
    event: Event,
    npc: u32,
    init: Option<EntRef>,
    data: &'a str,
    extra_data: u32,
    extra_pointers: &'a [EntRef],
    trade: Option<&'a TradeData>,
}

#[derive(Clone, Copy)]
enum PlayerPkg {
    Local,
    Global,
}

impl Inner {
    fn lua(&self) -> Lua {
        self.lua.borrow().clone()
    }

    pub(crate) fn add_error(&self, error: String) {
        self.host.log_quest_error(&error);
        let mut st = self.st.borrow_mut();
        st.errors.push_back(error);
        // QuestInterface::AddError (quest_interface.h:377)
        let max = self.host.rule("World:MaximumQuestErrors");
        let max = max.and_then(|v| v.parse().ok()).unwrap_or(MAX_QUEST_ERRORS);
        while st.errors.len() > max {
            st.errors.pop_front();
        }
    }
}

/// The numbers of an event's data (`Seperator` + `Strings::ToInt`: a bad field is 0)
fn int_fields(data: &str) -> Vec<i64> {
    data.split_whitespace()
        .map(|s| s.parse().unwrap_or(0))
        .collect()
}

/// handle_npc_area / handle_player_area: "area_id area_type"
fn set_area_args(t: &mlua::Table, data: &str) -> mlua::Result<()> {
    let mut f = data
        .split_whitespace()
        .map(|s| s.parse::<i64>().unwrap_or(0));
    t.set("area_id", f.next().unwrap_or(0))?;
    t.set("area_type", f.next().unwrap_or(0))
}

/// The fields of an entity variable event: two parts are name and value, three are name, old and new value
fn set_entity_variable_args(t: &mlua::Table, p: &[&str]) -> mlua::Result<()> {
    match p {
        [name, value] => {
            t.set("variable_name", *name)?;
            t.set("variable_value", *value)?;
        }
        [name, old, new] => {
            t.set("variable_name", *name)?;
            t.set("old_value", *old)?;
            t.set("new_value", *new)?;
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests;
