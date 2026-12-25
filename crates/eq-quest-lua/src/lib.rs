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
mod entity_list_api;
mod eq_lookup_api;
mod eq_misc;
mod eq_spell_api;
mod eq_world_api;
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
mod stat_bonuses_api;
mod task_api;
mod zone_events;

pub use act_api::{ActOp, AttackOptions, NpcOp};
pub use api::CORPSE_VAR;
pub use create_npc_api::NpcSpec;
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

/// Quest event ids with the numeric values of `QuestEventID` (event_codes.h); only the events this
/// slice dispatches. `lua_name` is the `LuaEvents[]` entry (the Lua function a script defines).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Say = 0,
    Trade = 1,
    Death = 2,
    Spawn = 3,
    Attack = 4,
    Combat = 5,
    Aggro = 6,
    Slay = 7,
    NpcSlay = 8,
    WaypointArrive = 9,
    WaypointDepart = 10,
    Timer = 11,
    Signal = 12,
    Hp = 13,
    Enter = 14,
    Exit = 15,
    EnterZone = 16,
    ClickDoor = 17,
    Loot = 18,
    Zone = 19,
    LevelUp = 20,
    KilledMerit = 21,
    CastOn = 22,
    TaskAccepted = 23,
    TaskStageComplete = 24,
    TaskUpdate = 25,
    TaskComplete = 26,
    TaskFail = 27,
    DuelWin = 60,
    DuelLose = 61,
    EncounterLoad = 62,
    EncounterUnload = 63,
    ProximitySay = 32,
    DeathComplete = 78,
    TaskBeforeUpdate = 103,
    AaBuy = 104,
    AaGain = 105,
    AaExpGain = 106,
    AaLoss = 142,
    TestBuff = 87,
    PopupResponse = 30,
    EnvironmentalDamage = 31,
    Inspect = 102,
    /// EVENT_LDON_POINTS_GAIN / EVENT_LDON_POINTS_LOSS: data "theme points"
    LdonPointsGain = 129,
    LdonPointsLoss = 130,
    SpellEffectClient = 39,
    SpellEffectNpc = 40,
    SpellEffectBuffTicClient = 41,
    SpellEffectBuffTicNpc = 42,
    SpellFade = 43,
    /// EVENT_TICK: an NPC's 6 second tic (NPC::Process `tic_timer`)
    Tick = 80,
    /// the events of upstream's table that a script can register for or define
    AggroSay = 28,
    PlayerPickup = 29,
    Cast = 33,
    CastBegin = 34,
    ScaleCalc = 35,
    ItemEnterZone = 36,
    TargetChange = 37,
    HateList = 38,
    SpellEffectTranslocateComplete = 44,
    CombineSuccess = 45,
    CombineFailure = 46,
    ItemClick = 47,
    ItemClickCast = 48,
    GroupChange = 49,
    ForageSuccess = 50,
    ForageFailure = 51,
    FishStart = 52,
    FishSuccess = 53,
    FishFailure = 54,
    ClickObject = 55,
    DiscoverItem = 56,
    Disconnect = 57,
    Connect = 58,
    ItemTick = 59,
    Command = 64,
    DropItem = 65,
    DestroyItem = 66,
    FeignDeath = 67,
    WeaponProc = 68,
    EquipItem = 69,
    UnequipItem = 70,
    AugmentItem = 71,
    UnaugmentItem = 72,
    AugmentInsert = 73,
    AugmentRemove = 74,
    EnterArea = 75,
    LeaveArea = 76,
    Respawn = 77,
    UnhandledOpcode = 79,
    SpawnZone = 81,
    DeathZone = 82,
    UseSkill = 83,
    CombineValidate = 84,
    BotCommand = 85,
    Warp = 86,
    Combine = 88,
    Consider = 89,
    ConsiderCorpse = 90,
    LootZone = 91,
    EquipItemClient = 92,
    UnequipItemClient = 93,
    SkillUp = 94,
    LanguageSkillUp = 95,
    AltCurrencyMerchantBuy = 96,
    AltCurrencyMerchantSell = 97,
    MerchantOpen = 98,
    MerchantBuy = 99,
    MerchantSell = 100,
    MerchantPresell = 101,
    ExpGain = 107,
    Payload = 108,
    LevelDown = 109,
    GmCommand = 110,
    Despawn = 111,
    DespawnZone = 112,
    BotCreate = 113,
    EquipItemBot = 116,
    UnequipItemBot = 117,
    AugmentInsertClient = 114,
    AugmentRemoveClient = 115,
    DamageGiven = 118,
    DamageTaken = 119,
    /// EVENT_SPELL_EFFECT_BOT (`event_spell_effect_bot`; the script runs `event_spell_effect`, ConvertLuaEvent)
    SpellEffectBot = 148,
    /// EVENT_SPELL_EFFECT_BUFF_TIC_BOT (`event_spell_effect_buff_tic_bot`; the script runs `event_spell_buff_tic`)
    SpellEffectBuffTicBot = 149,
    ItemClickClient = 120,
    ItemClickCastClient = 121,
    DestroyItemClient = 122,
    DropItemClient = 123,
    MemorizeSpell = 124,
    UnmemorizeSpell = 125,
    ScribeSpell = 126,
    UnscribeSpell = 127,
    LootAdded = 128,
    AltCurrencyGain = 131,
    AltCurrencyLoss = 132,
    CrystalGain = 133,
    CrystalLoss = 134,
    TimerPause = 135,
    TimerResume = 136,
    TimerStart = 137,
    TimerStop = 138,
    EntityVariableDelete = 139,
    EntityVariableSet = 140,
    EntityVariableUpdate = 141,
    SpellBlocked = 143,
    ReadItem = 144,
    PetCommand = 145,
    CharmStart = 146,
    CharmEnd = 147,
}

impl Event {
    pub const ALL: [Event; 150] = [
        Event::Say,
        Event::Trade,
        Event::Death,
        Event::Spawn,
        Event::Attack,
        Event::Combat,
        Event::Aggro,
        Event::Slay,
        Event::NpcSlay,
        Event::WaypointArrive,
        Event::WaypointDepart,
        Event::Timer,
        Event::Signal,
        Event::Hp,
        Event::Enter,
        Event::Exit,
        Event::EnterZone,
        Event::ClickDoor,
        Event::Loot,
        Event::Zone,
        Event::LevelUp,
        Event::KilledMerit,
        Event::CastOn,
        Event::TaskAccepted,
        Event::TaskStageComplete,
        Event::TaskUpdate,
        Event::TaskComplete,
        Event::TaskFail,
        Event::DuelWin,
        Event::DuelLose,
        Event::ProximitySay,
        Event::EncounterLoad,
        Event::EncounterUnload,
        Event::DeathComplete,
        Event::TestBuff,
        Event::TaskBeforeUpdate,
        Event::AaBuy,
        Event::AaGain,
        Event::AaExpGain,
        Event::AaLoss,
        Event::PopupResponse,
        Event::EnvironmentalDamage,
        Event::Inspect,
        Event::LdonPointsGain,
        Event::LdonPointsLoss,
        Event::Tick,
        Event::SpellEffectClient,
        Event::SpellEffectNpc,
        Event::SpellEffectBuffTicClient,
        Event::SpellEffectBuffTicNpc,
        Event::SpellFade,
        Event::AggroSay,
        Event::PlayerPickup,
        Event::Cast,
        Event::CastBegin,
        Event::ScaleCalc,
        Event::ItemEnterZone,
        Event::TargetChange,
        Event::HateList,
        Event::SpellEffectTranslocateComplete,
        Event::CombineSuccess,
        Event::CombineFailure,
        Event::ItemClick,
        Event::ItemClickCast,
        Event::GroupChange,
        Event::ForageSuccess,
        Event::ForageFailure,
        Event::FishStart,
        Event::FishSuccess,
        Event::FishFailure,
        Event::ClickObject,
        Event::DiscoverItem,
        Event::Disconnect,
        Event::Connect,
        Event::ItemTick,
        Event::Command,
        Event::DropItem,
        Event::DestroyItem,
        Event::FeignDeath,
        Event::WeaponProc,
        Event::EquipItem,
        Event::UnequipItem,
        Event::AugmentItem,
        Event::UnaugmentItem,
        Event::AugmentInsert,
        Event::AugmentRemove,
        Event::EnterArea,
        Event::LeaveArea,
        Event::Respawn,
        Event::UnhandledOpcode,
        Event::SpawnZone,
        Event::DeathZone,
        Event::UseSkill,
        Event::CombineValidate,
        Event::BotCommand,
        Event::Warp,
        Event::Combine,
        Event::Consider,
        Event::ConsiderCorpse,
        Event::LootZone,
        Event::EquipItemClient,
        Event::UnequipItemClient,
        Event::SkillUp,
        Event::LanguageSkillUp,
        Event::AltCurrencyMerchantBuy,
        Event::AltCurrencyMerchantSell,
        Event::MerchantOpen,
        Event::MerchantBuy,
        Event::MerchantSell,
        Event::MerchantPresell,
        Event::ExpGain,
        Event::Payload,
        Event::LevelDown,
        Event::GmCommand,
        Event::Despawn,
        Event::DespawnZone,
        Event::BotCreate,
        Event::EquipItemBot,
        Event::UnequipItemBot,
        Event::AugmentInsertClient,
        Event::AugmentRemoveClient,
        Event::DamageGiven,
        Event::DamageTaken,
        Event::SpellEffectBot,
        Event::SpellEffectBuffTicBot,
        Event::ItemClickClient,
        Event::ItemClickCastClient,
        Event::DestroyItemClient,
        Event::DropItemClient,
        Event::MemorizeSpell,
        Event::UnmemorizeSpell,
        Event::ScribeSpell,
        Event::UnscribeSpell,
        Event::LootAdded,
        Event::AltCurrencyGain,
        Event::AltCurrencyLoss,
        Event::CrystalGain,
        Event::CrystalLoss,
        Event::TimerPause,
        Event::TimerResume,
        Event::TimerStart,
        Event::TimerStop,
        Event::EntityVariableDelete,
        Event::EntityVariableSet,
        Event::EntityVariableUpdate,
        Event::SpellBlocked,
        Event::ReadItem,
        Event::PetCommand,
        Event::CharmStart,
        Event::CharmEnd,
    ];

    pub fn id(self) -> i32 {
        self as i32
    }

    pub fn from_id(id: i32) -> Option<Event> {
        Event::ALL.into_iter().find(|e| e.id() == id)
    }

    pub fn lua_name(self) -> &'static str {
        match self {
            Event::Say => "event_say",
            Event::Trade => "event_trade",
            Event::Death => "event_death",
            Event::Spawn => "event_spawn",
            Event::Attack => "event_attack",
            Event::Combat => "event_combat",
            Event::Aggro => "event_aggro",
            Event::Slay => "event_slay",
            Event::NpcSlay => "event_npc_slay",
            Event::WaypointArrive => "event_waypoint_arrive",
            Event::WaypointDepart => "event_waypoint_depart",
            Event::Timer => "event_timer",
            Event::Signal => "event_signal",
            Event::Hp => "event_hp",
            Event::Enter => "event_enter",
            Event::Exit => "event_exit",
            Event::EnterZone => "event_enter_zone",
            Event::ClickDoor => "event_click_door",
            Event::Loot => "event_loot",
            Event::DuelWin => "event_duel_win",
            Event::DuelLose => "event_duel_lose",
            Event::Zone => "event_zone",
            Event::LevelUp => "event_level_up",
            Event::KilledMerit => "event_killed_merit",
            Event::CastOn => "event_cast_on",
            Event::TaskAccepted => "event_task_accepted",
            Event::TaskStageComplete => "event_task_stage_complete",
            Event::TaskUpdate => "event_task_update",
            Event::TaskComplete => "event_task_complete",
            Event::TaskFail => "event_task_fail",
            Event::EncounterLoad => "event_encounter_load",
            Event::EncounterUnload => "event_encounter_unload",
            Event::ProximitySay => "event_proximity_say",
            Event::DeathComplete => "event_death_complete",
            Event::TaskBeforeUpdate => "event_task_before_update",
            Event::AaBuy => "event_aa_buy",
            Event::AaGain => "event_aa_gain",
            Event::AaExpGain => "event_aa_exp_gain",
            Event::AaLoss => "event_aa_loss",
            Event::TestBuff => "event_test_buff",
            Event::PopupResponse => "event_popup_response",
            Event::EnvironmentalDamage => "event_environmental_damage",
            Event::Inspect => "event_inspect",
            Event::LdonPointsGain => "event_ldon_points_gain",
            Event::LdonPointsLoss => "event_ldon_points_loss",
            Event::Tick => "event_tick",
            Event::SpellEffectClient | Event::SpellEffectNpc | Event::SpellEffectBot => {
                "event_spell_effect"
            }
            Event::SpellEffectBuffTicClient
            | Event::SpellEffectBuffTicNpc
            | Event::SpellEffectBuffTicBot => "event_spell_buff_tic",
            Event::SpellFade => "event_spell_fade",
            Event::AggroSay => "event_aggro_say",
            Event::PlayerPickup => "event_player_pickup",
            Event::Cast => "event_cast",
            Event::CastBegin => "event_cast_begin",
            Event::ScaleCalc => "event_scale_calc",
            Event::ItemEnterZone => "event_item_enter_zone",
            Event::TargetChange => "event_target_change",
            Event::HateList => "event_hate_list",
            Event::SpellEffectTranslocateComplete => "event_spell_effect_translocate_complete",
            Event::CombineSuccess => "event_combine_success",
            Event::CombineFailure => "event_combine_failure",
            Event::ItemClick => "event_item_click",
            Event::ItemClickCast => "event_item_click_cast",
            Event::GroupChange => "event_group_change",
            Event::ForageSuccess => "event_forage_success",
            Event::ForageFailure => "event_forage_failure",
            Event::FishStart => "event_fish_start",
            Event::FishSuccess => "event_fish_success",
            Event::FishFailure => "event_fish_failure",
            Event::ClickObject => "event_click_object",
            Event::DiscoverItem => "event_discover_item",
            Event::Disconnect => "event_disconnect",
            Event::Connect => "event_connect",
            Event::ItemTick => "event_item_tick",
            Event::Command => "event_command",
            Event::DropItem => "event_drop_item",
            Event::DestroyItem => "event_destroy_item",
            Event::FeignDeath => "event_feign_death",
            Event::WeaponProc => "event_weapon_proc",
            Event::EquipItem => "event_equip_item",
            Event::UnequipItem => "event_unequip_item",
            Event::AugmentItem => "event_augment_item",
            Event::UnaugmentItem => "event_unaugment_item",
            Event::AugmentInsert => "event_augment_insert",
            Event::AugmentRemove => "event_augment_remove",
            Event::EnterArea => "event_enter_area",
            Event::LeaveArea => "event_leave_area",
            Event::Respawn => "event_respawn",
            Event::UnhandledOpcode => "event_unhandled_opcode",
            Event::SpawnZone => "event_spawn_zone",
            Event::DeathZone => "event_death_zone",
            Event::UseSkill => "event_use_skill",
            Event::CombineValidate => "event_combine_validate",
            Event::BotCommand => "event_bot_command",
            Event::Warp => "event_warp",
            Event::Combine => "event_combine",
            Event::Consider => "event_consider",
            Event::ConsiderCorpse => "event_consider_corpse",
            Event::LootZone => "event_loot_zone",
            Event::EquipItemClient => "event_equip_item_client",
            Event::UnequipItemClient => "event_unequip_item_client",
            Event::SkillUp => "event_skill_up",
            Event::LanguageSkillUp => "event_language_skill_up",
            Event::AltCurrencyMerchantBuy => "event_alt_currency_merchant_buy",
            Event::AltCurrencyMerchantSell => "event_alt_currency_merchant_sell",
            Event::MerchantOpen => "event_merchant_open",
            Event::MerchantBuy => "event_merchant_buy",
            Event::MerchantSell => "event_merchant_sell",
            Event::MerchantPresell => "event_merchant_presell",
            Event::ExpGain => "event_exp_gain",
            Event::Payload => "event_payload",
            Event::LevelDown => "event_level_down",
            Event::EquipItemBot => "event_equip_item_bot",
            Event::UnequipItemBot => "event_unequip_item_bot",
            Event::GmCommand => "event_gm_command",
            Event::Despawn => "event_despawn",
            Event::DespawnZone => "event_despawn_zone",
            Event::BotCreate => "event_bot_create",
            Event::AugmentInsertClient => "event_augment_insert_client",
            Event::AugmentRemoveClient => "event_augment_remove_client",
            Event::DamageGiven => "event_damage_given",
            Event::DamageTaken => "event_damage_taken",
            Event::ItemClickClient => "event_item_click_client",
            Event::ItemClickCastClient => "event_item_click_cast_client",
            Event::DestroyItemClient => "event_destroy_item_client",
            Event::DropItemClient => "event_drop_item_client",
            Event::MemorizeSpell => "event_memorize_spell",
            Event::UnmemorizeSpell => "event_unmemorize_spell",
            Event::ScribeSpell => "event_scribe_spell",
            Event::UnscribeSpell => "event_unscribe_spell",
            Event::LootAdded => "event_loot_added",
            Event::AltCurrencyGain => "event_alt_currency_gain",
            Event::AltCurrencyLoss => "event_alt_currency_loss",
            Event::CrystalGain => "event_crystal_gain",
            Event::CrystalLoss => "event_crystal_loss",
            Event::TimerPause => "event_timer_pause",
            Event::TimerResume => "event_timer_resume",
            Event::TimerStart => "event_timer_start",
            Event::TimerStop => "event_timer_stop",
            Event::EntityVariableDelete => "event_entity_variable_delete",
            Event::EntityVariableSet => "event_entity_variable_set",
            Event::EntityVariableUpdate => "event_entity_variable_update",
            Event::SpellBlocked => "event_spell_blocked",
            Event::ReadItem => "event_read_item",
            Event::PetCommand => "event_pet_command",
            Event::CharmStart => "event_charm_start",
            Event::CharmEnd => "event_charm_end",
        }
    }

    /// `LuaParser::ConvertLuaEvent` for the spell events: the NPC variants run the client one's
    /// handler (the `Event` table only names the client ids).
    pub fn lua_event(self) -> Event {
        match self {
            Event::SpellEffectNpc | Event::SpellEffectBot => Event::SpellEffectClient,
            Event::SpellEffectBuffTicNpc | Event::SpellEffectBuffTicBot => {
                Event::SpellEffectBuffTicClient
            }
            e => e,
        }
    }

    /// `LuaParser::ConvertLuaEvent` for the NPC, bot and merc events (the player ones have no such id): upstream runs no
    /// Lua handler for EVENT_AGGRO or EVENT_ATTACK, and EVENT_NPC_SLAY runs `event_slay`. With `own_names` (see
    /// [`QuestEngine::set_own_event_names`]) the three keep their own handlers, as in Perl.
    fn converted(self, own_names: bool) -> Option<Event> {
        match self {
            Event::Aggro | Event::Attack if !own_names => None,
            Event::NpcSlay if !own_names => Some(Event::Slay),
            e => Some(e.lua_event()),
        }
    }

    /// The `Event.<name>` key of the Lua `Event` table.
    pub fn table_name(self) -> &'static str {
        &self.lua_name()[6..]
    }
}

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

impl QuestEngine {
    /// `QuestParserCollection::Init` -> `LuaParser::Init` -> `ReloadQuests`.
    pub fn new(host: Rc<dyn QuestHost>, paths: QuestPaths) -> QuestEngine {
        Self::with_extension(host, paths, None)
    }

    /// [`QuestEngine::new`] with extra Lua registered on every fresh state (see [`LuaExtension`]).
    pub fn with_extension(
        host: Rc<dyn QuestHost>,
        paths: QuestPaths,
        ext: Option<LuaExtension>,
    ) -> QuestEngine {
        let e = Self::unloaded(host, paths, ext);
        e.0.reload(false);
        e
    }

    /// [`QuestEngine::with_extension`] that loads nothing yet: the zone calls [`QuestEngine::reload_quests`]
    /// once it can answer what the init scripts ask.
    pub fn unloaded(
        host: Rc<dyn QuestHost>,
        paths: QuestPaths,
        ext: Option<LuaExtension>,
    ) -> QuestEngine {
        let inner = Rc::new_cyclic(|me: &Weak<Inner>| Inner {
            own_event_names: Default::default(),
            me: me.clone(),
            host,
            ext,
            paths,
            mods_dir: RefCell::new(None),
            server_commands: Default::default(),
            lua: RefCell::new(Lua::new()),
            st: RefCell::new(State::default()),
            player_extra: RefCell::new((None, None)),
            player_ed: std::cell::Cell::new(0),
            extra_items: RefCell::new(vec![]),
            loot_augments: std::cell::Cell::new([0; 6]),
            bot_items: RefCell::new(vec![]),
        });
        QuestEngine(inner)
    }

    /// `QuestParserCollection::ReloadQuests(reset_timers)`: forget every loaded script and start a fresh
    /// Lua state; scripts load again lazily on their next event.
    pub fn reload_quests(&self, reset_timers: bool) {
        self.0.reload(reset_timers);
    }

    /// Hot reload of one script file (not part of upstream): the packages loaded from `file` are
    /// loaded again now, in a fresh environment, keeping timers, the Lua globals and every other script.
    /// A script that fails to load keeps its previous version. A file nothing loaded yet clears the
    /// "no script" caches so the next event looks again. Returns the load errors (empty = fine).
    /// Limit: a new file that shadows a lower-priority script is not noticed (use `reload_quests`).
    pub fn reload_file(&self, file: &std::path::Path) -> Vec<String> {
        self.0.reload_file(file)
    }

    /// The script files loaded so far (for a file watcher).
    pub fn loaded_files(&self) -> Vec<PathBuf> {
        self.0.st.borrow().files.values().cloned().collect()
    }

    /// Loads the scripts a zone would use for these NPC types (the zone's player script, the global
    /// scripts, each NPC's script) and returns the load errors so far. Used by the boot sweep.
    pub fn check_scripts(&self, npc_type_ids: &[u32]) -> Vec<String> {
        self.0.ensure_global_npc();
        self.0.ensure_player(PlayerPkg::Local);
        self.0.ensure_player(PlayerPkg::Global);
        for id in npc_type_ids {
            self.0.ensure_npc(*id);
        }
        self.errors()
    }

    /// Script errors so far, oldest first (`GetErrors`).
    pub fn errors(&self) -> Vec<String> {
        self.0.st.borrow().errors.iter().cloned().collect()
    }

    /// Keep `event_aggro`, `event_attack` and `event_npc_slay` under their own names (`ZoneHooks::lua_own_event_names`)
    /// instead of upstream's Lua conversion
    pub fn set_own_event_names(&self, on: bool) {
        self.0.own_event_names.set(on);
        self.0.host.handlers_changed();
    }

    fn converted(&self, event: Event) -> Option<Event> {
        event.converted(self.0.own_event_names.get())
    }

    /// `LuaParser::HasQuestSub` after the collection has loaded the NPC's script.
    pub fn has_npc_sub(&self, npc_type_id: u32, event: Event) -> bool {
        let Some(event) = self.converted(event) else {
            return false;
        };
        self.0.ensure_npc(npc_type_id)
            && self
                .0
                .has_function(event.lua_name(), &format!("npc_{npc_type_id}"))
    }

    /// `QuestParserCollection::EventNPC`: the NPC's own script, then `global/global_npc.lua`, then
    /// encounter-registered handlers; the first non-zero return wins. `init` is the other party
    /// (`e.other`), `extra_pointers` the C++ `extra_pointers` (death: `[corpse, killed npc]`).
    pub fn event_npc(
        &self,
        event: Event,
        npc: u32,
        init: Option<EntRef>,
        data: &str,
        extra_data: u32,
        extra_pointers: &[EntRef],
    ) -> i32 {
        // NPC::Death asks `HasQuestSub` before this one (attack.cpp:2948)
        if event == Event::NpcSlay && !self.has_quest_sub(self.0.host.npc_type_id(npc), event) {
            return 0;
        }
        let Some(event) = self.converted(event) else {
            return 0;
        };
        self.0.event_npc_all(&NpcArgs {
            event,
            npc,
            init,
            data,
            extra_data,
            extra_pointers,
            trade: None,
        })
    }

    /// EVENT_LOOT_ZONE of the zone controller NPC: `init` is the looter, `e.item` and `e.corpse` as for the zone script.
    pub fn event_npc_loot_zone(
        &self,
        npc: u32,
        init: Option<EntRef>,
        data: &str,
        item: &ItemInfo,
        corpse: EntRef,
    ) -> i32 {
        self.0
            .player_extra
            .replace((Some(item.clone()), Some(corpse)));
        let r = self.0.event_npc_all(&NpcArgs {
            event: Event::LootZone,
            npc,
            init,
            data,
            extra_data: 0,
            extra_pointers: &[],
            trade: None,
        });
        self.0.player_extra.replace((None, None));
        r
    }

    /// EVENT_LOOT_ADDED: an item was added to the NPC's loot (`NPC::AddLootDrop`); `e.item`, `item_id`,
    /// `item_name`, `item_charges` and the six `augment_*` of the instance
    pub fn event_npc_loot_added(&self, npc: u32, item: &ItemInfo, augments: [u32; 6]) -> i32 {
        self.0.player_extra.replace((Some(item.clone()), None));
        self.0.loot_augments.set(augments);
        let r = self.0.event_npc_all(&NpcArgs {
            event: Event::LootAdded,
            npc,
            init: None,
            data: "",
            extra_data: 0,
            extra_pointers: &[],
            trade: None,
        });
        self.0.player_extra.replace((None, None));
        r
    }

    /// EVENT_TRADE: what a client handed to an NPC (`e.trade`), with the hand-in bookkeeping of
    /// Client::FinishTrade around it: the hand-in bucket is started before the event (so
    /// `NPC:CheckHandin` sees what was handed), and after it whatever no hand-in used goes back
    /// (`Items:AlwaysReturnHandins`, also for an NPC with no EVENT_TRADE), then the bucket is reset.
    pub fn event_npc_trade(&self, npc: u32, from: EntRef, trade: &TradeData) -> i32 {
        let inn = &self.0;
        // m_external_handin_money_returned = {}; m_external_handin_items_returned = {};
        handin::with(&inn.lua.borrow(), |h| {
            h.external.remove(&from.id);
        });
        let type_id = inn.host.npc_type_id(npc);
        let mut ret = 0;
        if self.has_quest_sub(type_id, Event::Trade) {
            handin::begin(&inn.lua.borrow(), &inn.host, npc, trade);
            ret = inn.event_npc_all(&NpcArgs {
                event: Event::Trade,
                npc,
                init: Some(from),
                data: "",
                extra_data: 0,
                extra_pointers: &[],
                trade: Some(trade),
            });
        }
        handin::end(&inn.lua.borrow(), &inn.host, npc, from.id, trade);
        ret
    }

    /// `QuestParserCollection::HasQuestSub`: the NPC's script, `global_npc`, or an encounter
    /// registered for the NPC type (or for every NPC) has a handler for the event.
    pub fn has_quest_sub(&self, npc_type_id: u32, event: Event) -> bool {
        let inn = &self.0;
        // `HasQuestSubLocal` / `Global` convert the id (`LuaParser`); `NPCHasEncounterSub` compares it as raised
        self.converted(event).is_some_and(|script| {
            self.has_npc_sub(npc_type_id, script)
                || (inn.ensure_global_npc() && inn.has_function(script.lua_name(), "global_npc"))
        }) || !inn
            .registered_for(&format!("npc_{npc_type_id}"), event)
            .is_empty()
            || !inn.registered_for("npc_-1", event).is_empty()
    }

    /// `EventPlayer` with the extra pointers of the player events (loot: item and corpse, click door: the door).
    pub fn event_player_with(
        &self,
        event: Event,
        client: u32,
        data: &str,
        item: Option<&ItemInfo>,
        other: Option<EntRef>,
    ) -> i32 {
        self.event_player_ex(event, client, data, 0, item, other)
    }

    /// [`event_player_with`](Self::event_player_with) with the event's `extra_data` too.
    pub fn event_player_ex(
        &self,
        event: Event,
        client: u32,
        data: &str,
        extra_data: u32,
        item: Option<&ItemInfo>,
        other: Option<EntRef>,
    ) -> i32 {
        self.0.player_extra.replace((item.cloned(), other));
        self.0.player_ed.set(extra_data);
        let r = self.0.event_player_all(event, client, data);
        self.0.player_extra.replace((None, None));
        self.0.player_ed.set(0);
        r
    }

    /// The extra items of the augment events (`[item, augment]`) for the next event call; cleared by
    /// passing an empty list.
    pub fn set_extra_items(&self, items: Vec<ItemInfo>) {
        self.0.extra_items.replace(items);
    }

    /// `QuestParserCollection::EventPlayer`: `player.lua`, then `global_player.lua`, then
    /// encounter-registered handlers.
    pub fn event_player(&self, event: Event, client: u32, data: &str, extra_data: u32) -> i32 {
        let _ = extra_data;
        self.0.event_player_all(event, client, data)
    }

    /// `QuestParserCollection::BotHasQuestSub`: `bot.lua` or `global_bot.lua` has the event's function.
    pub fn bot_has_sub(&self, event: Event) -> bool {
        let Some(event) = self.converted(event) else {
            return false;
        };
        let name = event.lua_name();
        (self.0.ensure_bot(false) && self.0.has_function(name, "bot"))
            || (self.0.ensure_bot(true) && self.0.has_function(name, "global_bot"))
    }

    /// `QuestParserCollection::EventBot`: `bot.lua`, then `global_bot.lua` (first non-zero return wins).
    /// The script's `e.self` is the bot; the other event fields are the NPC event's.
    #[allow(clippy::too_many_arguments)]
    pub fn event_bot(
        &self,
        event: Event,
        bot: u32,
        init: Option<EntRef>,
        data: &str,
        extra_data: u32,
        extra_pointers: &[EntRef],
        items: Vec<Option<ItemInfo>>,
    ) -> i32 {
        let Some(event) = self.converted(event) else {
            return 0;
        };
        self.0.bot_items.replace(items);
        let a = NpcArgs {
            event,
            npc: bot,
            init,
            data,
            extra_data,
            extra_pointers,
            trade: None,
        };
        let mut ret = 0;
        for (global, package) in [(false, "bot"), (true, "global_bot")] {
            if ret == 0 && self.0.ensure_bot(global) {
                ret = self.0.call_npc(package, &a);
            }
        }
        self.0.bot_items.replace(vec![]);
        ret
    }

    /// `QuestParserCollection::MercHasQuestSub`: `merc.lua` or `global_merc.lua` has the event's function.
    pub fn merc_has_sub(&self, event: Event) -> bool {
        let Some(event) = self.converted(event) else {
            return false;
        };
        let name = event.lua_name();
        (self.0.ensure_merc(false) && self.0.has_function(name, "merc"))
            || (self.0.ensure_merc(true) && self.0.has_function(name, "global_merc"))
    }

    /// `QuestParserCollection::EventMerc`: `merc.lua`, then `global_merc.lua` (first non-zero return wins).
    /// The script's `e.self` is the merc; the other event fields are the NPC event's.
    pub fn event_merc(
        &self,
        event: Event,
        merc: u32,
        init: Option<EntRef>,
        data: &str,
        extra_data: u32,
        extra_pointers: &[EntRef],
    ) -> i32 {
        let Some(event) = self.converted(event) else {
            return 0;
        };
        let a = NpcArgs {
            event,
            npc: merc,
            init,
            data,
            extra_data,
            extra_pointers,
            trade: None,
        };
        let mut ret = 0;
        for (global, package) in [(false, "merc"), (true, "global_merc")] {
            if ret == 0 && self.0.ensure_merc(global) {
                ret = self.0.call_npc(package, &a);
            }
        }
        ret
    }

    /// `QuestParserCollection::PlayerHasQuestSub`: `player.lua` or `global_player.lua` has the event's
    /// function, or an encounter registered a player handler for it.
    pub fn player_has_sub(&self, event: Event) -> bool {
        let name = event.lua_name();
        (self.0.ensure_player(PlayerPkg::Local) && self.0.has_function(name, "player"))
            || (self.0.ensure_player(PlayerPkg::Global)
                && self.0.has_function(name, "global_player"))
            || self.0.has_encounter_sub("player", event)
    }

    /// The files `player_has_sub` did not find: upstream looks for them again at every check
    /// (`PlayerHasQuestSubLocal` leaves `QuestUnloaded`), so whoever remembers a "no" has to.
    pub fn missing_player_scripts(&self) -> Vec<PathBuf> {
        let (local, global) = {
            let st = self.0.st.borrow();
            (st.player.is_none(), st.global_player.is_none())
        };
        let mut names = if local {
            self.0.player_candidates()
        } else {
            vec![]
        };
        if global {
            names.extend(self.0.dirs().map(|d| format!("{d}/global/global_player")));
        }
        names
            .into_iter()
            .map(|n| format!("{n}.lua").into())
            .collect()
    }

    /// `QuestParserCollection::EventEncounter`; `info` is the string `eq.load_encounter_with_data` passes
    /// (the `e.data` of event_encounter_load/unload).
    pub fn event_encounter(&self, event: Event, name: &str, data: &str, info: Option<&str>) -> i32 {
        self.0.event_encounter(event, name, data, info)
    }

    /// `eq.load_encounter` / `load_encounter_with_data` (also reachable from the zone side).
    pub fn load_encounter(&self, name: &str, info: Option<&str>) {
        self.0.load_encounter(name, info);
    }

    pub fn unload_encounter(&self, name: &str, info: Option<&str>) {
        self.0.unload_encounter(name, info);
    }

    /// `QuestParserCollection::SpellHasQuestSub`: an encounter registered the event (raw id, as
    /// upstream's `HasEncounterSub` compares it) for this spell or spell -1, or the spell's script
    /// (loaded here on first use) has the event's Lua function.
    pub fn spell_has_sub(&self, spell_id: u32, event: Event) -> bool {
        let pkg = format!("spell_{spell_id}");
        if self.0.has_encounter_sub(&pkg, event) || self.0.has_encounter_sub("spell_-1", event) {
            return true;
        }
        self.0.ensure_spell(spell_id) && self.0.has_function(event.lua_event().lua_name(), &pkg)
    }

    /// `QuestParserCollection::EventSpell`: the encounter-registered handlers, then the spell's
    /// script; the script's non-zero return wins. `target` is the mob the spell landed on (`e.target`;
    /// a client is also the running quest's owner and initiator), `data` the export string
    /// "caster_id tics_remaining caster_level buff_slot".
    pub fn event_spell(
        &self,
        event: Event,
        target: Option<EntRef>,
        spell_id: u32,
        data: &str,
    ) -> i32 {
        self.0.event_spell(event, target, spell_id, data)
    }

    /// `QuestParserCollection::ItemHasQuestSub`: an encounter registered the event for this item (or
    /// item -1), or the item's script (`script` is `script_<ScriptFileID>`, the charm file or the id;
    /// loaded here on first use) has the event's function.
    pub fn item_has_sub(&self, item_id: u32, script: &str, event: Event) -> bool {
        let pkg = format!("item_{item_id}");
        if self.0.has_encounter_sub(&pkg, event) || self.0.has_encounter_sub("item_-1", event) {
            return true;
        }
        self.0.ensure_item(item_id, script) && self.0.has_function(event.lua_name(), &pkg)
    }

    /// `QuestParserCollection::EventItem`: the registered handlers, then the item's script; the
    /// script's non-zero return wins. `client` is `e.owner` (and the quest's owner), `data` the
    /// string of the event (the timer name), `extra_data` its number (the slot). Returns the result
    /// and the item's scale factor after the handlers ran (`e.self:SetScale`).
    #[allow(clippy::too_many_arguments)]
    pub fn event_item(
        &self,
        event: Event,
        client: Option<EntRef>,
        item: &ItemInfo,
        script: &str,
        data: &str,
        extra_data: u32,
        exp: u32,
        mob: Option<EntRef>,
    ) -> (i32, u32) {
        self.0
            .event_item(event, client, item, script, data, extra_data, exp, mob)
    }

    /// `QuestParserCollection::ZoneHasQuestSub`: the zone script or the global zone script has the
    /// event's function.
    pub fn zone_has_sub(&self, event: Event) -> bool {
        self.0.zone_has_sub(event)
    }

    /// `QuestParserCollection::EventZone` (see [`ZoneArgs`]): the first non-zero result of the zone
    /// script, the global zone script and the registered handlers.
    pub fn event_zone(&self, event: Event, data: &str, extra_data: u32, args: &ZoneArgs) -> i32 {
        self.0.event_zone(event, data, extra_data, args)
    }

    /// `QuestManager::Process` for the timer list: fires every due timer (reads `QuestHost::now_ms`).
    pub fn process_timers(&self) {
        self.0.process_timers();
    }

    /// True while any quest timer is set (the zone only builds entity snapshots for the timer pass then).
    pub fn has_timers(&self) -> bool {
        !self.0.st.borrow().timers.is_empty()
    }

    /// When the next quest timer is due, on the host's clock (`QuestHost::now_ms`); None without
    /// timers. Before that time `process_timers` has nothing to do.
    pub fn next_timer_ms(&self) -> Option<u64> {
        self.0.st.borrow().timers.iter().map(|t| t.next).min()
    }

    /// Drop every quest timer of a mob (done when the mob is removed from the zone).
    pub fn stop_mob_timers(&self, entity_id: u32) {
        handin::forget(&self.0.lua.borrow(), entity_id);
        self.0
            .st
            .borrow_mut()
            .timers
            .retain(|t| !matches!(&t.owner, TimerOwner::Mob(m) if m.id == entity_id));
    }

    /// A client got a new entity id (its death: the corpse keeps the old one). Its timers, running and
    /// paused, and what a hand-in still owes it follow it: the C++ keeps them by `Mob*`, which a death does
    /// not change. Without this they stayed with the old id, the corpse's, and never fired for the client.
    pub fn rekey_client(&self, old: u32, new: u32) {
        handin::rekey(&self.0.lua.borrow(), old, new);
        let mut st = self.0.st.borrow_mut();
        let st = &mut *st;
        let owners = st
            .timers
            .iter_mut()
            .map(|t| &mut t.owner)
            .chain(st.paused.iter_mut().map(|p| &mut p.0));
        for owner in owners {
            if let TimerOwner::Mob(m) = owner
                && m.id == old
                && m.kind == EntKind::Client
            {
                m.id = new;
            }
        }
    }

    /// Names of the timers currently set for a mob (test/diagnostic helper).
    pub fn mob_timers(&self, entity_id: u32) -> Vec<String> {
        let st = self.0.st.borrow();
        st.timers
            .iter()
            .filter(|t| matches!(&t.owner, TimerOwner::Mob(m) if m.id == entity_id))
            .map(|t| t.name.clone())
            .collect()
    }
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

impl Inner {
    // ---- LuaParser::ReloadQuests -------------------------------------------------------------

    fn reload(&self, reset_timers: bool) {
        {
            let mut st = self.st.borrow_mut();
            if reset_timers {
                st.timers.clear();
            } else {
                st.timers
                    .retain(|t| !matches!(t.owner, TimerOwner::Encounter(_)));
            }
            st.loaded.clear();
            st.files.clear();
            st.errors.clear();
            st.npc.clear();
            st.player = None;
            st.global_player = None;
            st.bot = None;
            st.global_bot = None;
            st.merc = None;
            st.global_merc = None;
            st.global_npc = None;
            st.zone_script = None;
            st.global_zone = None;
            st.encounter.clear();
            st.spell.clear();
            st.item.clear();
            st.encounters_loaded.clear();
            st.registered.clear();
            st.running.clear();
            st.reg.clear();
        }
        // luaL_newstate + luaL_openlibs (all libraries, debug included, like upstream)
        // SAFETY: loading the debug library is what upstream does; scripts are trusted server content.
        let lua = unsafe { Lua::unsafe_new() };
        *self.lua.borrow_mut() = lua.clone();
        // userdata made without a host of their own (`ItemInst:GetItem()`) find it here
        lua.set_app_data(self.host.clone());
        lua.set_app_data(self.me.clone());
        if let Err(e) = lua.load("math.randomseed(os.time())").exec() {
            self.add_error(e.to_string());
        }
        self.set_module_paths(&lua);
        bindings::install(&lua, self.me.clone());
        if let Err(e) = self.watch_handlers(&lua) {
            self.add_error(e.to_string());
        }
        self.host.handlers_changed();
        if let Some(ext) = &self.ext {
            ext(&lua, &self.host);
        }
        self.st.borrow_mut().loading = true;
        self.run_init_scripts(&lua);
        self.load_mods();
        self.load_registering_globals();
        // as after an event: what the init scripts spawned is made once this returns
        let mut st = self.st.borrow_mut();
        st.loading = false;
        st.reserved.clear();
    }

    /// A script that defines `event_*` while running, in its own environment or in `_G`, is reported.
    /// shortcut: not through `rawset`, over a key that already holds a non-function, or after a script
    /// gives the table a metatable of its own. `#reload quests` does not cover those either; no quest
    /// script does that.
    fn watch_handlers(&self, lua: &Lua) -> mlua::Result<()> {
        let host = self.host.clone();
        let watch = lua.create_function(move |_, (t, k, v): (Table, Value, Value)| {
            let event = matches!(&k, Value::String(s) if s.as_bytes().starts_with(b"event_"));
            t.raw_set(k, v)?;
            if event {
                host.handlers_changed();
            }
            Ok(())
        })?;
        lua.set_named_registry_value(HANDLER_WATCH, watch.clone())?;
        let meta = lua.create_table()?;
        meta.set("__newindex", watch)?;
        lua.globals().set_metatable(Some(meta));
        Ok(())
    }

    fn reload_file(&self, file: &std::path::Path) -> Vec<String> {
        self.host.handlers_changed();
        let canon =
            |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let want = canon(file);
        let packages: Vec<String> = {
            let st = self.st.borrow();
            st.files
                .iter()
                .filter(|(_, f)| canon(f) == want)
                .map(|(p, _)| p.clone())
                .collect()
        };
        self.st.borrow_mut().errors.clear();
        if packages.is_empty() {
            let mut st = self.st.borrow_mut();
            st.npc.retain(|_, v| *v);
            st.spell.retain(|_, v| *v);
            st.item.retain(|_, v| *v);
            st.encounter.retain(|_, v| *v);
            if st.global_npc == Some(false) {
                st.global_npc = None;
            }
            return vec![];
        }
        for package in packages {
            let lua = self.lua();
            let old: Option<Table> = lua.named_registry_value(&package).ok();
            let was_loaded = self.st.borrow().loaded.contains(&package);
            self.st.borrow_mut().loaded.remove(&package);
            let encounter = package.strip_prefix("encounter_").map(str::to_string);
            let was_active = encounter
                .as_ref()
                .is_some_and(|n| self.st.borrow().encounters_loaded.contains(n));
            if let Some(n) = &encounter {
                let mut st = self.st.borrow_mut();
                for list in st.registered.values_mut() {
                    list.retain(|r| r.encounter != *n);
                }
                st.registered.retain(|_, l| !l.is_empty());
                st.encounters_loaded.remove(n);
            }
            // the file is already known, so the host (which has no event snapshot here) is not asked
            let file = self.st.borrow().files.get(&package).cloned();
            let mut registered = Default::default();
            if let Some(file) = file {
                registered = self.st.borrow_mut().reg.take(&file);
                self.load_script(&file, &package);
            }
            if let (Some(n), true) = (&encounter, was_active) {
                self.load_encounter(n, None);
            }
            if was_loaded
                && !self.st.borrow().loaded.contains(&package)
                && let Some(old) = old
            {
                let _ = lua.set_named_registry_value(&package, old);
                let mut st = self.st.borrow_mut();
                st.reg.restore(registered);
                st.loaded.insert(package);
            }
        }
        self.st.borrow().errors.iter().cloned().collect()
    }

    fn set_module_paths(&self, lua: &Lua) {
        let result: mlua::Result<()> = (|| {
            let package: Table = lua.globals().get("package")?;
            let mut path: String = package.get("path")?;
            let mut cpath: String = package.get("cpath")?;
            for dir in &self.paths.lua_module_dirs {
                let d = dir.display();
                path += &format!(
                    ";{d}/?.lua;{d}/?/init.lua;{d}/share/lua/5.1/?.lua;{d}/share/lua/5.1/?/init.lua"
                );
                cpath += &format!(";{d}/?.dll;{d}/lib/lua/5.1/?.dll");
            }
            package.set("path", path)?;
            package.set("cpath", cpath)
        })();
        if let Err(e) = result {
            self.add_error(e.to_string());
        }
    }

    /// `quests/global/script_init.lua`, then the zone's `script_init_v<version>.lua` (else
    /// `script_init.lua`), for every quest directory, in the global environment.
    fn run_init_scripts(&self, lua: &Lua) {
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        let mut files = Vec::new();
        for dir in &self.paths.quest_dirs {
            files.push(dir.join("global").join("script_init.lua"));
        }
        for dir in &self.paths.quest_dirs {
            let versioned = dir.join(&zone).join(format!("script_init_v{ver}.lua"));
            files.push(if versioned.exists() {
                versioned
            } else {
                dir.join(&zone).join("script_init.lua")
            });
        }
        for f in files.into_iter().filter(|f| f.exists()) {
            self.st.borrow_mut().reg.file = Some(f.clone());
            let r = std::fs::read(&f)
                .map_err(mlua::Error::external)
                .and_then(|src| lua.load(src).set_name(format!("@{}", f.display())).exec());
            let mut st = self.st.borrow_mut();
            st.reg.file = None;
            if let Err(e) = r {
                st.reg.take(&f);
                drop(st);
                self.add_error(e.to_string());
            }
        }
    }

    // ---- script discovery (GetQIBy*Quest, Lua is the only interface) -------------------------------

    fn dirs(&self) -> impl Iterator<Item = String> + '_ {
        self.paths
            .quest_dirs
            .iter()
            .map(|d| d.display().to_string())
    }

    fn find_npc_script(&self, npc_id: u32) -> Option<PathBuf> {
        let name = if npc_id == ZONE_CONTROLLER_NPC_ID {
            "zone_controller".to_string()
        } else {
            self.host.npc_type_name(npc_id)?
        }
        .replace('`', "-");
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let id_name = format!("{name}_{npc_id}");
            let g = format!("{dir}/global");
            let zp = format!("{dir}/{zone}");
            let zv = format!("{dir}/{zone}/v{ver}");
            let c = [
                format!("{zv}/{npc_id}"),
                format!("{zv}/{name}"),
                format!("{zv}/{id_name}"),
                format!("{zp}/{npc_id}"),
                format!("{zp}/{name}"),
                format!("{zp}/{id_name}"),
                format!("{g}/{npc_id}"),
                format!("{g}/{name}"),
                format!("{g}/{id_name}"),
                format!("{zv}/default"),
                format!("{zp}/default"),
                format!("{g}/default"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    fn player_candidates(&self) -> Vec<String> {
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        self.dirs()
            .flat_map(|dir| {
                [
                    format!("{dir}/{zone}/v{ver}/player"),
                    format!("{dir}/{zone}/player_v{ver}"),
                    format!("{dir}/{zone}/player"),
                    format!("{dir}/global/player"),
                ]
            })
            .collect()
    }

    fn find_player_script(&self) -> Option<PathBuf> {
        if !self.host.zone_loaded() {
            return None;
        }
        first_existing(&self.player_candidates())
    }

    fn find_global(&self, file: &str) -> Option<PathBuf> {
        self.dirs()
            .map(|d| PathBuf::from(format!("{d}/global/{file}.lua")))
            .find(|p| p.exists())
    }

    fn find_encounter_script(&self, name: &str) -> Option<PathBuf> {
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let c = [
                format!("{dir}/{zone}/v{ver}/encounters/{name}"),
                format!("{dir}/{zone}/encounters/{name}"),
                format!("{dir}/global/encounters/{name}"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    /// `GetQIBySpellQuest`: `<zone>/v<ver>/spells/<id>`, `<zone>/spells/<id>`, `global/spells/<id>`,
    /// `<zone>/spells/default`, `global/spells/default`, per quest dir.
    fn find_spell_script(&self, spell_id: u32) -> Option<PathBuf> {
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let g = format!("{dir}/global/spells");
            let zp = format!("{dir}/{zone}/spells");
            let c = [
                format!("{dir}/{zone}/v{ver}/spells/{spell_id}"),
                format!("{zp}/{spell_id}"),
                format!("{g}/{spell_id}"),
                format!("{zp}/default"),
                format!("{g}/default"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    // ---- loading (LuaParser::LoadScript, QuestParserCollection status caches) ------------------------

    /// Each script runs in its own environment table (`__index = _G`), kept in the Lua registry under
    /// the package name; a script that fails to run is not marked loaded (so it has no subs).
    fn load_script(&self, file: &std::path::Path, package: &str) {
        if self.st.borrow().loaded.contains(package) {
            return;
        }
        self.st
            .borrow_mut()
            .files
            .insert(package.to_string(), file.to_path_buf());
        let lua = self.lua();
        let outer = {
            let mut st = self.st.borrow_mut();
            let may = matches!(package, "global_npc" | "global_player")
                || st.mods.iter().any(|m| m == package);
            std::mem::replace(&mut st.reg.file, may.then(|| file.to_path_buf()))
        };
        let result: mlua::Result<()> = (|| {
            let src = std::fs::read(file).map_err(mlua::Error::external)?;
            let env = lua.create_table()?;
            let meta = lua.create_table()?;
            meta.set("__index", lua.globals())?;
            meta.set(
                "__newindex",
                lua.named_registry_value::<Function>(HANDLER_WATCH)?,
            )?;
            env.set_metatable(Some(meta));
            lua.set_named_registry_value(package, env.clone())?;
            lua.load(src)
                .set_name(format!("@{}", file.display()))
                .set_environment(env)
                .exec()
        })();
        self.st.borrow_mut().reg.file = outer;
        match result {
            Ok(()) => {
                self.st.borrow_mut().loaded.insert(package.to_string());
            }
            Err(e) => {
                self.st.borrow_mut().reg.take(file);
                self.add_error(e.to_string());
            }
        }
    }

    /// `HasFunction`: the package loaded and its environment (or `_G` behind it) has a function `sub`.
    fn has_function(&self, sub: &str, package: &str) -> bool {
        self.package_function(sub, package).is_some()
    }

    fn package_function(&self, sub: &str, package: &str) -> Option<Function> {
        if !self.st.borrow().loaded.contains(package) {
            return None;
        }
        let env: Table = self.lua().named_registry_value(package).ok()?;
        match env.get::<Value>(sub) {
            Ok(Value::Function(f)) => Some(f),
            _ => None,
        }
    }

    fn ensure_npc(&self, npc_type_id: u32) -> bool {
        let cached = self.st.borrow().npc.get(&npc_type_id).copied();
        if let Some(loaded) = cached {
            return loaded;
        }
        match self.find_npc_script(npc_type_id) {
            Some(file) => {
                self.st.borrow_mut().npc.insert(npc_type_id, true);
                self.load_script(&file, &format!("npc_{npc_type_id}"));
                true
            }
            None => {
                self.st.borrow_mut().npc.insert(npc_type_id, false);
                false
            }
        }
    }

    /// `_spell_quest_status`: found scripts load as `spell_<id>`; a missing one is cached as failed.
    fn ensure_spell(&self, spell_id: u32) -> bool {
        let cached = self.st.borrow().spell.get(&spell_id).copied();
        if let Some(loaded) = cached {
            return loaded;
        }
        let file = self.find_spell_script(spell_id);
        self.st.borrow_mut().spell.insert(spell_id, file.is_some());
        if let Some(file) = &file {
            self.load_script(file, &format!("spell_{spell_id}"));
        }
        file.is_some()
    }

    /// `LuaParser::HasEncounterSub`: the raw event id (not converted, so an NPC spell event does not
    /// match a registration of `Event.spell_effect`, as upstream).
    fn has_encounter_sub(&self, package: &str, event: Event) -> bool {
        self.st
            .borrow()
            .registered
            .get(package)
            .is_some_and(|l| l.iter().any(|r| r.event == event.id()))
    }

    fn ensure_global_npc(&self) -> bool {
        self.ensure_simple(
            |s| &mut s.global_npc,
            || self.find_global("global_npc"),
            "global_npc",
        )
    }

    fn ensure_bot(&self, global: bool) -> bool {
        if global {
            self.ensure_simple(
                |s| &mut s.global_bot,
                || self.find_global("global_bot"),
                "global_bot",
            )
        } else {
            self.ensure_simple(|s| &mut s.bot, || self.find_bot_script(), "bot")
        }
    }

    /// `GetQIByBotQuest`
    fn find_bot_script(&self) -> Option<PathBuf> {
        if !self.host.zone_loaded() {
            return None;
        }
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let c = [
                format!("{dir}/{zone}/v{ver}/bot"),
                format!("{dir}/{zone}/bot_v{ver}"),
                format!("{dir}/{zone}/bot"),
                format!("{dir}/global/bot"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    fn ensure_merc(&self, global: bool) -> bool {
        if global {
            self.ensure_simple(
                |s| &mut s.global_merc,
                || self.find_global("global_merc"),
                "global_merc",
            )
        } else {
            self.ensure_simple(|s| &mut s.merc, || self.find_merc_script(), "merc")
        }
    }

    /// `GetQIByMercQuest`
    fn find_merc_script(&self) -> Option<PathBuf> {
        if !self.host.zone_loaded() {
            return None;
        }
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let c = [
                format!("{dir}/{zone}/v{ver}/merc"),
                format!("{dir}/{zone}/merc_v{ver}"),
                format!("{dir}/{zone}/merc"),
                format!("{dir}/global/merc"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    fn ensure_player(&self, pkg: PlayerPkg) -> bool {
        match pkg {
            PlayerPkg::Local => {
                self.ensure_simple(|s| &mut s.player, || self.find_player_script(), "player")
            }
            PlayerPkg::Global => self.ensure_simple(
                |s| &mut s.global_player,
                || self.find_global("global_player"),
                "global_player",
            ),
        }
    }

    fn ensure_simple(
        &self,
        slot: impl Fn(&mut State) -> &mut Option<bool>,
        find: impl FnOnce() -> Option<PathBuf>,
        package: &str,
    ) -> bool {
        if let Some(v) = *slot(&mut self.st.borrow_mut()) {
            return v;
        }
        match find() {
            Some(file) => {
                *slot(&mut self.st.borrow_mut()) = Some(true);
                self.load_script(&file, package);
                true
            }
            None => {
                // upstream only caches "failed" for global_npc and encounters; player scripts are looked
                // up again on every event until one exists (cheap stat calls), so leave them unloaded.
                if package == "global_npc" {
                    *slot(&mut self.st.borrow_mut()) = Some(false);
                }
                false
            }
        }
    }

    fn ensure_encounter(&self, name: &str) -> bool {
        let cached = self.st.borrow().encounter.get(name).copied();
        if let Some(loaded) = cached {
            return loaded;
        }
        match self.find_encounter_script(name) {
            Some(file) => {
                self.st
                    .borrow_mut()
                    .encounter
                    .insert(name.to_string(), true);
                self.load_script(&file, &format!("encounter_{name}"));
                true
            }
            None => {
                self.st
                    .borrow_mut()
                    .encounter
                    .insert(name.to_string(), false);
                false
            }
        }
    }

    // ---- running a handler (LuaParser::_EventNPC / _EventPlayer / _EventEncounter) ----------------------

    /// Calls `func({...})` inside a running-quest context; a Lua error is logged (`AddError`) and the
    /// event returns 0, a numeric return value is the event's result.
    fn run(
        &self,
        (script, event): (&str, Event),
        func: Function,
        running: Running,
        fill: impl FnOnce(&Lua, &Table) -> mlua::Result<()>,
    ) -> i32 {
        let t = self.host.timing_on().then(std::time::Instant::now);
        let lua = self.lua();
        {
            self.st.borrow_mut().running.push(running);
        }
        let result = (|| -> mlua::Result<Value> {
            let args = lua.create_table()?;
            fill(&lua, &args)?;
            func.call::<Value>(args)
        })();
        let done = {
            // the NPCs the event spawned are made once it returns: from then on the zone's lists hold them
            let mut st = self.st.borrow_mut();
            st.running.pop();
            if st.running.is_empty() && !st.loading {
                st.reserved.clear();
            }
            st.running.is_empty()
        };
        if done {
            self.host.sql_end_event();
        }
        if let Some(t) = t {
            self.host
                .quest_timing(script, event.lua_name(), t.elapsed(), result.is_err());
        }
        match result {
            Ok(Value::Integer(i)) => i as i32,
            Ok(Value::Number(n)) => n as i32,
            Ok(Value::String(s)) => s
                .to_str()
                .ok()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .map_or(0, |n| n as i32),
            Ok(_) => 0,
            // PushErrorHandler (debug.traceback): mlua's error text carries the stack traceback
            Err(e) => {
                self.add_error(e.to_string());
                0
            }
        }
    }

    fn ent(&self, lua: &Lua, r: EntRef) -> mlua::Result<mlua::AnyUserData> {
        lua.create_userdata(bindings::Ent {
            r,
            host: self.host.clone(),
        })
    }

    fn fill_npc_args(&self, lua: &Lua, t: &Table, a: &NpcArgs) -> mlua::Result<()> {
        t.set("self", self.ent(lua, EntRef::npc(a.npc))?)?;
        match a.event {
            Event::Say | Event::ProximitySay | Event::AggroSay => {
                t.set(
                    "other",
                    self.ent(
                        lua,
                        a.init.unwrap_or(EntRef {
                            id: 0,
                            kind: EntKind::Client,
                        }),
                    )?,
                )?;
                t.set("message", a.data)?;
                t.set("language", a.extra_data)?;
            }
            Event::Death | Event::DeathComplete => self.fill_death_args(lua, t, a)?,
            // the zone controller NPC hears the zone events (handle_npc_death, handle_npc_spawn_zone,
            // handle_npc_despawn_zone and handle_npc_loot_zone)
            Event::DeathZone => self.fill_death_args(lua, t, a)?,
            Event::SpawnZone | Event::DespawnZone => {
                t.set(
                    "other",
                    self.ent(
                        lua,
                        a.init.unwrap_or(EntRef {
                            id: 0,
                            kind: EntKind::Null,
                        }),
                    )?,
                )?;
            }
            Event::LootZone => {
                t.set(
                    "other",
                    self.ent(
                        lua,
                        a.init.unwrap_or(EntRef {
                            id: 0,
                            kind: EntKind::Null,
                        }),
                    )?,
                )?;
                let (item, corpse) = self.player_extra.borrow().clone();
                if let Some(it) = item {
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
                if let Some(c) = corpse {
                    t.set("corpse", self.ent(lua, c)?)?;
                }
            }
            // handle_npc_loot_added
            Event::LootAdded => {
                if let Some(it) = self.player_extra.borrow().0.clone() {
                    t.set(
                        "item",
                        lua.create_userdata(item_api::Item {
                            id: it.id,
                            host: Some(self.host.clone()),
                        })?,
                    )?;
                    t.set("item_id", it.id)?;
                    t.set("item_name", it.name.clone())?;
                    t.set("item_charges", it.charges)?;
                    let augs = self.loot_augments.get();
                    for (k, n) in [
                        "augment_one",
                        "augment_two",
                        "augment_three",
                        "augment_four",
                        "augment_five",
                        "augment_six",
                    ]
                    .into_iter()
                    .zip(augs)
                    {
                        t.set(k, n)?;
                    }
                }
            }
            // handle_npc_entity_variable / handle_player_entity_variable: "name\x1fvalue" for a set or a delete,
            // "name\x1fold\x1fnew" for an update
            Event::EntityVariableSet
            | Event::EntityVariableDelete
            | Event::EntityVariableUpdate => {
                let p: Vec<&str> = a.data.split('\0').collect();
                set_entity_variable_args(t, &p)?;
            }
            Event::Timer => t.set("timer", a.data)?,
            // handle_npc_timer_pause_resume_start: "name duration"
            Event::TimerStart | Event::TimerPause | Event::TimerResume => {
                let mut parts = a.data.split_whitespace();
                t.set("timer", parts.next().unwrap_or(""))?;
                t.set(
                    "duration",
                    parts
                        .next()
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(0),
                )?;
            }
            Event::TimerStop => t.set("timer", a.data)?,
            Event::Trade => {
                let other = a.init.unwrap_or(EntRef {
                    id: 0,
                    kind: EntKind::Client,
                });
                t.set("other", self.ent(lua, other)?)?;
                if let Some(tr) = a.trade {
                    let trade = lua.create_table()?;
                    // FinishTrade's item_list: the 4 trade slots in order (null where empty), then
                    // every non-null one again (item5 on), as the C++ builds it
                    let slot = |i: usize, it: &Option<ItemInfo>| api::ItemInst {
                        info: it.clone(),
                        trade_slot: Some(i as u8),
                        ..Default::default()
                    };
                    let mut n = 0;
                    for (i, it) in tr.items.iter().enumerate() {
                        n += 1;
                        trade.set(format!("item{n}"), lua.create_userdata(slot(i, it))?)?;
                    }
                    for (i, it) in tr.items.iter().enumerate() {
                        if it.is_some() {
                            n += 1;
                            trade.set(format!("item{n}"), lua.create_userdata(slot(i, it))?)?;
                        }
                    }
                    // LuaParser::AddVar / LuaParser::GetVar of "platinum.<id>" ...: the coin of the trade itself
                    trade.set("platinum", tr.platinum)?;
                    trade.set("gold", tr.gold)?;
                    trade.set("silver", tr.silver)?;
                    trade.set("copper", tr.copper)?;
                    trade.set("self", self.ent(lua, EntRef::npc(a.npc))?)?;
                    trade.set("other", self.ent(lua, other)?)?;
                    t.set("trade", trade)?;
                } else {
                    // handle_bot_trade: the items of the bot's trade (null slots kept), the coin 0
                    let trade = lua.create_table()?;
                    for (i, it) in self.bot_items.borrow().iter().enumerate() {
                        let inst = api::ItemInst {
                            info: it.clone(),
                            trade_slot: Some(i as u8),
                            ..Default::default()
                        };
                        trade.set(format!("item{}", i + 1), lua.create_userdata(inst)?)?;
                    }
                    for coin in ["platinum", "gold", "silver", "copper"] {
                        trade.set(coin, 0)?;
                    }
                    t.set("trade", trade)?;
                }
            }
            // handle_bot_equip_item
            Event::EquipItemBot | Event::UnequipItemBot => {
                let mut f = a.data.split_whitespace();
                let mut next = || f.next().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                t.set("item_id", a.extra_data)?;
                t.set("item_quantity", next())?;
                t.set("slot_id", next())?;
                if let Some(Some(i)) = self.bot_items.borrow().first() {
                    t.set("item", lua.create_userdata(api::ItemInst::new(i.clone()))?)?;
                }
            }
            Event::DamageGiven | Event::DamageTaken => {
                set_damage_args(t, a.data)?;
                t.set("other", self.ent(lua, a.init.unwrap_or(EntRef::null()))?)?;
            }
            // EVENT_TARGET_CHANGE of an NPC (`EventMob`): the new target (nobody: null)
            Event::Attack | Event::Aggro | Event::Slay | Event::NpcSlay | Event::TargetChange => {
                t.set("other", self.ent(lua, a.init.unwrap_or(EntRef::null()))?)?;
            }
            Event::Combat | Event::HateList => {
                t.set("other", self.ent(lua, a.init.unwrap_or(EntRef::null()))?)?;
                t.set("joined", matches!(a.data.trim(), "1" | "true"))?;
            }
            Event::Payload => set_payload_args(t, a.data)?,
            Event::EnterArea | Event::LeaveArea => set_area_args(t, a.data)?,
            // handle_npc_single_mob: the charmer (or the owner it is freed from)
            Event::KilledMerit
            | Event::Enter
            | Event::Exit
            | Event::CharmStart
            | Event::CharmEnd => {
                t.set("other", self.ent(lua, a.init.unwrap_or(EntRef::null()))?)?;
            }
            Event::WaypointArrive | Event::WaypointDepart => {
                t.set("other", self.ent(lua, a.init.unwrap_or(EntRef::null()))?)?;
                t.set("wp", a.data.trim().parse::<i32>().unwrap_or(-1))?;
            }
            Event::Signal => t.set("signal", a.data.trim().parse::<i32>().unwrap_or(0))?,
            // handle_bot_level_up / handle_bot_level_down
            Event::LevelUp => t.set("levels_gained", a.data.trim().parse::<i32>().unwrap_or(0))?,
            Event::LevelDown => t.set("levels_lost", a.data.trim().parse::<i32>().unwrap_or(0))?,
            Event::Hp => {
                let v = a.data.trim().parse::<i32>().unwrap_or(0);
                if a.extra_data == 1 {
                    t.set("hp_event", -1)?;
                    t.set("inc_hp_event", v)?;
                } else {
                    t.set("hp_event", v)?;
                    t.set("inc_hp_event", -1)?;
                }
            }
            Event::PopupResponse => {
                t.set("other", self.ent(lua, a.init.unwrap_or(EntRef::null()))?)?;
                t.set("popup_id", a.data.trim().parse::<i64>().unwrap_or(0))?;
            }
            Event::SpellBlocked => self.set_spell_blocked_args(lua, t, a.data)?,
            Event::CastOn | Event::Cast | Event::CastBegin => {
                // "spell_id caster_id caster_level target_id"
                let f: Vec<u32> = a
                    .data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                let spell = bindings::Spell {
                    id: n(0),
                    valid: self.host.is_valid_spell(n(0)),
                };
                t.set("spell", lua.create_userdata(spell)?)?;
                t.set("caster_id", n(1))?;
                t.set("caster_level", n(2))?;
                t.set("target_id", n(3))?;
                // handle_npc_cast: the spell target Mob rides as the one extra pointer
                if let [target] = a.extra_pointers {
                    t.set("target", self.ent(lua, *target)?)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// handle_npc_spell_blocked / handle_player_spell_blocked: "blocking_spell_id cast_spell_id". Kept C++ bug:
    /// `cast_spell` is read from the first field too, so it is the blocking spell.
    fn set_spell_blocked_args(&self, lua: &Lua, t: &Table, data: &str) -> mlua::Result<()> {
        let f: Vec<u32> = data
            .split_whitespace()
            .map(|s| s.parse().unwrap_or(0))
            .collect();
        let n = |i: usize| f.get(i).copied().unwrap_or(0);
        t.set("blocking_spell_id", n(0))?;
        t.set("cast_spell_id", n(1))?;
        let spell = |id: u32| bindings::Spell {
            id,
            valid: self.host.is_valid_spell(id),
        };
        t.set("blocking_spell", lua.create_userdata(spell(n(0)))?)?;
        t.set("cast_spell", lua.create_userdata(spell(n(0)))?)
    }

    /// `handle_npc_death`: `data` is "killer_id damage spell_id skill_id killed_entity_id combat_start
    /// combat_end damage_received healing_received" (unparsable/missing fields are 0, like Strings::To*).
    fn fill_death_args(&self, lua: &Lua, t: &Table, a: &NpcArgs) -> mlua::Result<()> {
        let f: Vec<i64> = a
            .data
            .split_whitespace()
            .map(|s| s.parse().unwrap_or(0))
            .collect();
        let n = |i: usize| f.get(i).copied().unwrap_or(0);
        let other = a.init.unwrap_or(EntRef {
            id: 0,
            kind: EntKind::Null,
        });
        t.set("other", self.ent(lua, other)?)?;
        t.set("killer_id", n(0) as i32)?;
        t.set("damage", n(1) as i32)?;
        let spell_id = n(2) as u32;
        let spell = bindings::Spell {
            id: spell_id,
            valid: self.host.is_valid_spell(spell_id),
        };
        t.set("spell", lua.create_userdata(spell)?)?;
        t.set("skill_id", n(3) as i32)?;
        t.set("killed_entity_id", n(4) as u32)?;
        t.set("combat_start_time", n(5) as u32)?;
        t.set("combat_end_time", n(6) as u32)?;
        t.set("damage_received", n(7))?;
        t.set("healing_received", n(8))?;
        if let Some(c) = a.extra_pointers.first() {
            t.set("corpse", self.ent(lua, *c)?)?;
        }
        if let Some(k) = a.extra_pointers.get(1) {
            t.set("killed", self.ent(lua, *k)?)?;
        }
        if a.event == Event::TaskAccepted {
            let tid: i32 = a.data.trim().parse().unwrap_or(0);
            t.set("task_id", tid)?;
        }
        Ok(())
    }

    fn running_for_npc(&self, a: &NpcArgs) -> Running {
        Running {
            owner: Some(EntRef::npc(a.npc)),
            initiator: a.init,
            encounter: String::new(),
            ..Default::default()
        }
    }

    fn event_npc_all(&self, a: &NpcArgs) -> i32 {
        let local = self.event_npc_local(a);
        let global = self.event_npc_global(a);
        let default = self.dispatch_event_npc(a);
        [local, global, default]
            .into_iter()
            .find(|r| *r != 0)
            .unwrap_or(0)
    }

    fn event_npc_local(&self, a: &NpcArgs) -> i32 {
        let type_id = self.host.npc_type_id(a.npc);
        if !self.ensure_npc(type_id) {
            return 0;
        }
        self.call_npc(&format!("npc_{type_id}"), a)
    }

    fn event_npc_global(&self, a: &NpcArgs) -> i32 {
        if !self.ensure_global_npc() {
            return 0;
        }
        self.call_npc("global_npc", a)
    }

    fn call_npc(&self, package: &str, a: &NpcArgs) -> i32 {
        match self.package_function(a.event.lua_name(), package) {
            Some(f) => self.run((package, a.event), f, self.running_for_npc(a), |lua, t| {
                self.fill_npc_args(lua, t, a)
            }),
            None => 0,
        }
    }

    /// `DispatchEventNPC`: handlers an encounter registered for this NPC type, then for npc id -1.
    fn dispatch_event_npc(&self, a: &NpcArgs) -> i32 {
        let type_id = self.host.npc_type_id(a.npc);
        let mut ret = 0;
        for key in [format!("npc_{type_id}"), "npc_-1".to_string()] {
            for r in self.registered_for(&key, a.event) {
                let i = self.run(
                    (&key, a.event),
                    r.func,
                    self.running_for_npc(a),
                    |lua, t| self.fill_npc_args(lua, t, a),
                );
                if i != 0 {
                    ret = i;
                }
            }
        }
        ret
    }

    fn registered_for(&self, key: &str, event: Event) -> Vec<RegEvent> {
        // snapshot: a handler may (un)register events while we iterate
        let st = self.st.borrow();
        st.registered
            .get(key)
            .map(|l| {
                l.iter()
                    .filter(|r| r.event == event.id())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    // ---- player ----------------------------------------------------------------------------------

    fn fill_player_args(
        &self,
        lua: &Lua,
        t: &Table,
        event: Event,
        client: u32,
        data: &str,
    ) -> mlua::Result<()> {
        t.set("self", self.ent(lua, EntRef::client(client))?)?;
        match event {
            // EVENT_SAY of a player: the text (the language is not passed here)
            Event::Say => {
                t.set("message", data)?;
                t.set("language", 0)?;
            }
            // handle_npc_entity_variable / handle_player_entity_variable: "name\x1fvalue" for a set or a delete,
            // "name\x1fold\x1fnew" for an update
            Event::EntityVariableSet
            | Event::EntityVariableDelete
            | Event::EntityVariableUpdate => {
                let p: Vec<&str> = data.split('\0').collect();
                set_entity_variable_args(t, &p)?;
            }
            Event::Timer => t.set("timer", data)?,
            Event::TimerStart | Event::TimerPause | Event::TimerResume => {
                let mut parts = data.split_whitespace();
                t.set("timer", parts.next().unwrap_or(""))?;
                t.set(
                    "duration",
                    parts
                        .next()
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(0),
                )?;
            }
            Event::TimerStop => t.set("timer", data)?,
            Event::ClickDoor => {
                let id = self.player_extra.borrow().1.map_or(0, |e| e.id);
                t.set(
                    "door",
                    lua.create_userdata(crate::data_api::Door::new(self.host.clone(), id))?,
                )?;
            }
            // handle_player_merchant_open: the merchant
            Event::MerchantOpen => {
                if let Some(m) = self.player_extra.borrow().1 {
                    t.set("other", self.ent(lua, m)?)?;
                }
            }
            Event::DamageGiven | Event::DamageTaken => {
                set_damage_args(t, data)?;
                if let Some(c) = self.player_extra.borrow().1 {
                    t.set("other", self.ent(lua, c)?)?;
                }
            }
            // handle_player_click_object: the object (its drop id is the data)
            Event::ClickObject => {
                let id = data.trim().parse::<u32>().unwrap_or(0);
                t.set("object", object_api::object(lua, &self.host, id)?)?;
            }
            // handle_player_death: the killer, its id, the damage, spell and skill, and the combat
            // record fields
            Event::Death | Event::DeathComplete => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                let other = self.player_extra.borrow().1.unwrap_or(EntRef::null());
                t.set("other", self.ent(lua, other)?)?;
                t.set("killer_id", n(0) as u32)?;
                t.set("damage", n(1) as i32)?;
                let spell_id = n(2) as u32;
                let spell = bindings::Spell {
                    id: spell_id,
                    valid: self.host.is_valid_spell(spell_id),
                };
                t.set("spell", lua.create_userdata(spell)?)?;
                t.set("skill", n(3) as i32)?;
                t.set("killed_entity_id", n(4) as u32)?;
                t.set("combat_start_time", n(5) as u32)?;
                t.set("combat_end_time", n(6) as u32)?;
                t.set("damage_received", n(7))?;
                t.set("healing_received", n(8))?;
            }
            // handle_player_discover_item: `item`, the item data of the discovered id (an Item of id 0 when there is none)
            Event::DiscoverItem => {
                let id = self.player_extra.borrow().0.as_ref().map_or(0, |i| i.id);
                t.set(
                    "item",
                    lua.create_userdata(item_api::Item {
                        id,
                        host: Some(self.host.clone()),
                    })?,
                )?;
            }
            Event::TargetChange => {
                let other = self.player_extra.borrow().1.unwrap_or(EntRef::null());
                t.set("other", self.ent(lua, other)?)?;
            }
            // handle_player_drop_item (the data is the slot) and handle_player_destroy_item
            Event::DropItem
            | Event::DestroyItem
            | Event::DropItemClient
            | Event::DestroyItemClient => {
                let drop = matches!(event, Event::DropItem | Event::DropItemClient);
                if drop {
                    t.set("slot_id", data.trim().parse::<i64>().unwrap_or(0))?;
                }
                if let Some(it) = self.player_extra.borrow().0.clone() {
                    t.set("quantity", if it.stackable { it.charges } else { 1 })?;
                    t.set("item_id", it.id)?;
                    t.set("item_name", it.name.clone())?;
                    if drop {
                        let spell = match self.host.item_field(it.id, "Click_Effect") {
                            Some(ItemVal::Int(n)) => n,
                            _ => 0,
                        };
                        t.set("spell_id", spell)?;
                        t.set(
                            "item",
                            lua.create_userdata(item_api::Item {
                                id: it.id,
                                host: Some(self.host.clone()),
                            })?,
                        )?;
                    } else {
                        t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                    }
                }
            }
            // handle_player_use_skill: "skill_id skill_level"
            Event::UseSkill => {
                let mut p = data.split_whitespace();
                t.set(
                    "skill_id",
                    p.next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0),
                )?;
                t.set(
                    "skill_level",
                    p.next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0),
                )?;
            }
            Event::DuelWin | Event::DuelLose => {
                if let Some(c) = self.player_extra.borrow().1 {
                    t.set("other", self.ent(lua, c)?)?;
                }
            }
            Event::Loot => {
                if let Some(it) = self.player_extra.borrow().0.clone() {
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
                if let Some(c) = self.player_extra.borrow().1 {
                    t.set("corpse", self.ent(lua, c)?)?;
                }
            }
            Event::Signal => t.set("signal", data.trim().parse::<i32>().unwrap_or(0))?,
            // handle_player_item_click: the slot (the data) and the item the click is about
            Event::ItemClickClient | Event::ItemClickCastClient => {
                t.set("slot_id", data.trim().parse::<i64>().unwrap_or(0))?;
                if let Some(it) = self.player_extra.borrow().0.clone() {
                    let spell = match self.host.item_field(it.id, "Click_Effect") {
                        Some(ItemVal::Int(n)) => n,
                        _ => 0,
                    };
                    t.set("item_id", it.id)?;
                    t.set("item_name", it.name.clone())?;
                    t.set("spell_id", spell)?;
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
            }
            // handle_player_alt_currency_merchant: "currency npc merchant item cost"
            Event::AltCurrencyMerchantBuy | Event::AltCurrencyMerchantSell => {
                let f = int_fields(data);
                for (i, k) in [
                    "currency_id",
                    "npc_id",
                    "merchant_id",
                    "item_id",
                    "item_cost",
                ]
                .into_iter()
                .enumerate()
                {
                    t.set(k, f.get(i).copied().unwrap_or(0))?;
                }
            }
            // handle_player_merchant: "npc merchant item quantity cost"
            Event::MerchantBuy | Event::MerchantSell => {
                let f = int_fields(data);
                for (i, k) in [
                    "npc_id",
                    "merchant_id",
                    "item_id",
                    "item_quantity",
                    "item_cost",
                ]
                .into_iter()
                .enumerate()
                {
                    t.set(k, f.get(i).copied().unwrap_or(0))?;
                }
            }
            // handle_player_merchant_presell: "slot item type", then the merchant and the item
            Event::MerchantPresell => {
                let f = int_fields(data);
                for (i, k) in ["slot_id", "item_id", "item_type"].into_iter().enumerate() {
                    t.set(k, f.get(i).copied().unwrap_or(0))?;
                }
                let (it, m) = self.player_extra.borrow().clone();
                if let (Some(it), Some(m)) = (it, m) {
                    t.set("other", self.ent(lua, m)?)?;
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
            }
            // handle_player_augment_insert / _remove: "item_id item_slot augment_id augment_slot [destroyed]"
            Event::AugmentInsertClient | Event::AugmentRemoveClient => {
                let items = self.extra_items.borrow().clone();
                let f = int_fields(data);
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                if let [item, aug] = items.as_slice() {
                    t.set(
                        "item",
                        lua.create_userdata(api::ItemInst::new(item.clone()))?,
                    )?;
                    t.set(
                        "augment",
                        lua.create_userdata(api::ItemInst::new(aug.clone()))?,
                    )?;
                }
                t.set("item_id", n(0))?;
                t.set("item_slot", n(1))?;
                t.set("augment_id", n(2))?;
                t.set("augment_slot", n(3))?;
                if event == Event::AugmentRemoveClient {
                    t.set("destroyed", n(4) != 0)?;
                }
            }
            Event::TaskAccepted | Event::TaskFail => {
                let tid: i32 = data.trim().parse().unwrap_or(0);
                t.set("task_id", tid)?;
            }
            Event::TaskStageComplete => {
                let mut parts = data.split_whitespace();
                let tid: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let aid: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                t.set("task_id", tid)?;
                t.set("activity_id", aid)?;
            }
            Event::TaskUpdate | Event::TaskComplete | Event::TaskBeforeUpdate => {
                let mut parts = data.split_whitespace();
                let count: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let aid: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let tid: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                t.set("count", count)?;
                t.set("activity_id", aid)?;
                t.set("task_id", tid)?;
            }
            Event::AaBuy => {
                let mut parts = data.split_whitespace();
                let mut next = || {
                    parts
                        .next()
                        .and_then(|s| s.parse::<i64>().ok())
                        .unwrap_or(0)
                };
                t.set("aa_cost", next())?;
                t.set("aa_id", next())?;
                t.set("aa_previous_id", next())?;
                t.set("aa_next_id", next())?;
            }
            Event::AaGain => t.set("aa_gained", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::AaLoss => t.set("aa_lost", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::AaExpGain => t.set("aa_exp_gained", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::PopupResponse => t.set("popup_id", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::EnvironmentalDamage => {
                let mut parts = data.split_whitespace();
                let mut next = || {
                    parts
                        .next()
                        .and_then(|s| s.parse::<i64>().ok())
                        .unwrap_or(0)
                };
                t.set("env_damage", next())?;
                t.set("env_damage_type", next())?;
                t.set("env_final_damage", next())?;
            }
            // handle_player_read_item: the data is "text_file", a \u{1}, "can_cast can_scribe slot target type",
            // a \u{1} and the book text; the item id is the extra data, the item the extra pointer
            Event::ReadItem => {
                let mut parts = data.splitn(3, '\u{1}');
                t.set("text_file", parts.next().unwrap_or(""))?;
                t.set("item_id", self.player_ed.get())?;
                if let (Some(nums), Some(text)) = (parts.next(), parts.next()) {
                    let f: Vec<i64> = nums
                        .split_whitespace()
                        .map(|s| s.parse().unwrap_or(0))
                        .collect();
                    let n = |i: usize| f.get(i).copied().unwrap_or(0);
                    t.set("book_text", text)?;
                    t.set("can_cast", n(0) != 0)?;
                    t.set("can_scribe", n(1) != 0)?;
                    t.set("slot_id", n(2))?;
                    t.set("target_id", n(3))?;
                    t.set("type", n(4))?;
                    let item = self.player_extra.borrow().0.clone();
                    t.set(
                        "item",
                        lua.create_userdata(
                            item.map_or_else(api::ItemInst::default, api::ItemInst::new),
                        )?,
                    )?;
                }
            }
            Event::Payload => set_payload_args(t, data)?,
            Event::EnterArea | Event::LeaveArea => set_area_args(t, data)?,
            Event::UnhandledOpcode => packet_api::set_event_args(lua, t, data)?,
            // handle_player_command: the first word without its '#', and the others by position (an empty one
            // leaves a hole)
            Event::Command => {
                let mut words = data.split_whitespace();
                let first = words.next().unwrap_or("");
                t.set("command", first.chars().skip(1).collect::<String>())?;
                let args = lua.create_table()?;
                for (i, w) in words.enumerate() {
                    args.set(i + 1, w)?;
                }
                t.set("args", args)?;
            }
            // handle_player_bot_command: the first word without its '^', the others by position
            Event::BotCommand => {
                let mut words = data.split_whitespace();
                let first = words.next().unwrap_or("");
                t.set("bot_command", first.chars().skip(1).collect::<String>())?;
                let args = lua.create_table()?;
                for (i, w) in words.enumerate() {
                    args.set(i + 1, w)?;
                }
                t.set("args", args)?;
            }
            // handle_player_bot_create: "name id race class gender"
            Event::BotCreate => {
                let mut w = data.split_whitespace();
                t.set("bot_name", w.next().unwrap_or(""))?;
                for k in ["bot_id", "bot_race", "bot_class", "bot_gender"] {
                    t.set(k, w.next().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0))?;
                }
            }
            Event::GmCommand => t.set("message", data)?,
            // handle_player_crystal_gain_loss: "ebon radiant is_reclaim"
            Event::CrystalGain | Event::CrystalLoss => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                t.set("ebon_amount", n(0))?;
                t.set("radiant_amount", n(1))?;
                t.set("is_reclaim", n(2) != 0)?;
            }
            // handle_player_alt_currency_gain_loss: "currency_id amount total"
            Event::AltCurrencyGain | Event::AltCurrencyLoss => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                t.set("currency_id", n(0))?;
                t.set("amount", n(1))?;
                t.set("total", n(2))?;
            }
            // handle_player_respawn: the option, and whether it was the resurrect one (the extra data)
            Event::Respawn => {
                t.set("option", data.trim().parse::<i64>().unwrap_or(0))?;
                t.set("resurrect", self.player_ed.get() != 0)?;
            }
            Event::LdonPointsGain | Event::LdonPointsLoss => {
                let mut parts = data.split_whitespace();
                let mut next = || {
                    parts
                        .next()
                        .and_then(|s| s.parse::<i64>().ok())
                        .unwrap_or(0)
                };
                t.set("theme_id", next())?;
                t.set("points", next())?;
            }
            Event::Inspect => {
                if let Some(o) = self.player_extra.borrow().1 {
                    t.set("other", self.ent(lua, o)?)?;
                }
            }
            // handle_player_equip_item: "quantity slot" and the item id as extra data
            Event::EquipItemClient | Event::UnequipItemClient => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                t.set("item_id", self.player_ed.get())?;
                t.set("item_quantity", n(0))?;
                t.set("slot_id", n(1))?;
                if let Some(it) = self.player_extra.borrow().0.clone() {
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
            }
            // handle_player_connect: "last login, seconds since it, first login"
            Event::Connect => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                t.set("last_login", n(0))?;
                t.set("seconds_since_last_login", n(1))?;
                t.set("is_first_login", n(2) != 0)?;
            }
            // handle_player_skill_up / handle_player_language_skill_up
            Event::SkillUp | Event::LanguageSkillUp => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                t.set("skill_id", n(0))?;
                t.set("skill_value", n(1))?;
                t.set("skill_max", n(2))?;
                if event == Event::SkillUp {
                    t.set("is_tradeskill", n(3))?;
                }
            }
            // handle_player_consider: the entity id and the mob
            Event::Consider => {
                t.set("entity_id", data.trim().parse::<i64>().unwrap_or(0))?;
                if let Some(o) = self.player_extra.borrow().1 {
                    t.set("other", self.ent(lua, o)?)?;
                }
            }
            // handle_player_level_up / _level_down / _exp_gain: the number in the data
            Event::LevelUp => t.set("levels_gained", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::LevelDown => t.set("levels_lost", data.trim().parse::<i64>().unwrap_or(0))?,
            Event::ExpGain => t.set("exp_gained", data.trim().parse::<i64>().unwrap_or(0))?,
            // handle_player_memorize_scribe_spell: "slot spell_id"
            Event::MemorizeSpell
            | Event::UnmemorizeSpell
            | Event::ScribeSpell
            | Event::UnscribeSpell => {
                let f: Vec<i64> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                t.set("slot_id", n(0))?;
                t.set("spell_id", n(1))?;
                let sid = n(1) as u32;
                t.set(
                    "spell",
                    lua.create_userdata(bindings::Spell {
                        id: sid,
                        valid: self.host.is_valid_spell(sid),
                    })?,
                )?;
            }
            // handle_player_zone: "from zone, instance, version, to zone, instance, version"
            Event::Zone => {
                let f: Vec<i32> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                for (i, k) in [
                    "from_zone_id",
                    "from_instance_id",
                    "from_instance_version",
                    "zone_id",
                    "instance_id",
                    "instance_version",
                ]
                .into_iter()
                .enumerate()
                {
                    t.set(k, n(i))?;
                }
            }
            Event::SpellBlocked => self.set_spell_blocked_args(lua, t, data)?,
            // handle_player_cast: "spell_id caster_id caster_level target_id" and the target mob
            Event::Cast | Event::CastBegin | Event::CastOn => {
                let f: Vec<u32> = data
                    .split_whitespace()
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                let n = |i: usize| f.get(i).copied().unwrap_or(0);
                let spell = bindings::Spell {
                    id: n(0),
                    valid: self.host.is_valid_spell(n(0)),
                };
                t.set("spell", lua.create_userdata(spell)?)?;
                t.set("caster_id", n(1))?;
                t.set("caster_level", n(2))?;
                t.set("target_id", n(3))?;
                if let Some(o) = self.player_extra.borrow().1 {
                    t.set("target", self.ent(lua, o)?)?;
                }
            }
            // handle_player_pick_up / handle_player_fish_forage_success: the item
            Event::PlayerPickup | Event::FishSuccess | Event::ForageSuccess => {
                if let Some(it) = self.player_extra.borrow().0.clone() {
                    t.set("item", lua.create_userdata(api::ItemInst::new(it))?)?;
                }
            }
            // handle_player_quest_combine: the container slot the client combined in
            Event::Combine => t.set("container_slot", data.trim().parse::<i32>().unwrap_or(0))?,
            // handle_player_combine: the recipe
            Event::CombineSuccess | Event::CombineFailure => {
                t.set("recipe_id", self.player_ed.get())?;
                t.set("recipe_name", data)?;
            }
            // handle_player_combine_validate: "check_zone <zone>" / "check_tradeskill <skill>"
            Event::CombineValidate => {
                let mut parts = data.split_whitespace();
                let kind = parts.next().unwrap_or("");
                let n: i32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                t.set("recipe_id", self.player_ed.get())?;
                t.set("validate_type", kind)?;
                t.set("zone_id", if kind == "check_zone" { n } else { -1 })?;
                t.set(
                    "tradeskill_id",
                    if kind == "check_tradeskill" { n } else { -1 },
                )?;
            }
            _ => {}
        }
        Ok(())
    }

    fn running_for_player(client: u32) -> Running {
        Running {
            owner: Some(EntRef::client(client)),
            initiator: Some(EntRef::client(client)),
            encounter: String::new(),
            ..Default::default()
        }
    }

    fn event_player_pkg(&self, pkg: PlayerPkg, event: Event, client: u32, data: &str) -> i32 {
        if !self.ensure_player(pkg) {
            return 0;
        }
        let package = match pkg {
            PlayerPkg::Local => "player",
            PlayerPkg::Global => "global_player",
        };
        match self.package_function(event.lua_name(), package) {
            Some(f) => self.run(
                (package, event),
                f,
                Self::running_for_player(client),
                |lua, t| self.fill_player_args(lua, t, event, client, data),
            ),
            None => 0,
        }
    }

    fn dispatch_event_player(&self, event: Event, client: u32, data: &str) -> i32 {
        let mut ret = 0;
        for r in self.registered_for("player", event) {
            let i = self.run(
                ("player", event),
                r.func,
                Self::running_for_player(client),
                |lua, t| self.fill_player_args(lua, t, event, client, data),
            );
            if i != 0 {
                ret = i;
            }
        }
        ret
    }

    // ---- spells (LuaParser::EventSpell / _EventSpell / DispatchEventSpell) ------------------------------

    fn event_spell(&self, event: Event, target: Option<EntRef>, spell_id: u32, data: &str) -> i32 {
        let lua_event = event.lua_event();
        let loaded = self.ensure_spell(spell_id);
        let mut ret = 0;
        for key in [format!("spell_{spell_id}"), "spell_-1".to_string()] {
            for r in self.registered_for(&key, lua_event) {
                let i = self.run_spell(&key, lua_event, r.func, target, spell_id, data);
                if i != 0 {
                    ret = i;
                }
            }
        }
        if loaded
            && let Some(f) =
                self.package_function(lua_event.lua_name(), &format!("spell_{spell_id}"))
        {
            let i = self.run_spell(
                &format!("spell_{spell_id}"),
                lua_event,
                f,
                target,
                spell_id,
                data,
            );
            if i != 0 {
                ret = i;
            }
        }
        ret
    }

    /// `_EventSpell` with `handle_spell_event`: `self` is the spell, `target`, `spell_id`, the four
    /// export fields and `spell`.
    fn run_spell(
        &self,
        script: &str,
        event: Event,
        func: Function,
        target: Option<EntRef>,
        spell_id: u32,
        data: &str,
    ) -> i32 {
        let client = target.filter(|t| t.kind == EntKind::Client);
        let running = Running {
            owner: client,
            initiator: client,
            encounter: String::new(),
            spell: Some(spell_id),
            ..Default::default()
        };
        let spell = || bindings::Spell {
            id: spell_id,
            valid: self.host.is_valid_spell(spell_id),
        };
        self.run((script, event), func, running, |lua, t| {
            t.set("self", lua.create_userdata(spell())?)?;
            t.set("target", self.ent(lua, target.unwrap_or(EntRef::null()))?)?;
            t.set("spell_id", spell_id)?;
            // Seperator + Strings::ToUnsignedInt / ToInt: a missing or bad field is 0
            let f: Vec<i64> = data
                .split_whitespace()
                .map(|s| s.parse().unwrap_or(0))
                .collect();
            let n = |i: usize| f.get(i).copied().unwrap_or(0);
            t.set("caster_id", n(0) as u32)?;
            t.set("tics_remaining", n(1) as i32)?;
            t.set("caster_level", n(2) as u32)?;
            t.set("buff_slot", n(3) as i32)?;
            t.set("spell", lua.create_userdata(spell())?)
        })
    }

    // ---- items (LuaParser::EventItem / _EventItem / DispatchEventItem) -------------------------------

    /// `GetQIByItemQuest`: `<zone>/v<ver>/items/<script>`, `<zone>/items/<script>`,
    /// `global/items/<script>`, `<zone>/items/default`, `global/items/default`, per quest dir.
    fn find_item_script(&self, script: &str) -> Option<PathBuf> {
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let g = format!("{dir}/global/items");
            let zp = format!("{dir}/{zone}/items");
            let c = [
                format!("{dir}/{zone}/v{ver}/items/{script}"),
                format!("{zp}/{script}"),
                format!("{g}/{script}"),
                format!("{zp}/default"),
                format!("{g}/default"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    /// `_item_quest_status`: found scripts load as `item_<id>` (the file is chosen by the first
    /// instance seen); a missing one is cached as failed.
    fn ensure_item(&self, item_id: u32, script: &str) -> bool {
        let cached = self.st.borrow().item.get(&item_id).copied();
        if let Some(loaded) = cached {
            return loaded;
        }
        let file = self.find_item_script(script);
        self.st.borrow_mut().item.insert(item_id, file.is_some());
        if let Some(file) = &file {
            self.load_script(file, &format!("item_{item_id}"));
        }
        file.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    fn event_item(
        &self,
        event: Event,
        client: Option<EntRef>,
        item: &ItemInfo,
        script: &str,
        data: &str,
        extra_data: u32,
        exp: u32,
        mob: Option<EntRef>,
    ) -> (i32, u32) {
        let cell = Rc::new(std::cell::Cell::new(exp));
        let loaded = self.ensure_item(item.id, script);
        let mut ret = 0;
        for key in [format!("item_{}", item.id), "item_-1".to_string()] {
            for r in self.registered_for(&key, event) {
                let i = self.run_item(
                    &key, event, r.func, client, item, &cell, data, extra_data, mob,
                );
                if i != 0 {
                    ret = i;
                }
            }
        }
        let pkg = format!("item_{}", item.id);
        if loaded && let Some(f) = self.package_function(event.lua_name(), &pkg) {
            let i = self.run_item(&pkg, event, f, client, item, &cell, data, extra_data, mob);
            if i != 0 {
                ret = i;
            }
        }
        (ret, cell.get())
    }

    /// `_EventItem`: `self` is the item instance, `owner` the client, then the event's own fields.
    #[allow(clippy::too_many_arguments)]
    fn run_item(
        &self,
        script: &str,
        event: Event,
        func: Function,
        client: Option<EntRef>,
        item: &ItemInfo,
        exp: &Rc<std::cell::Cell<u32>>,
        data: &str,
        extra_data: u32,
        mob: Option<EntRef>,
    ) -> i32 {
        let running = Running {
            owner: client,
            initiator: client,
            encounter: String::new(),
            item: Some((item.clone(), exp.clone())),
            ..Default::default()
        };
        self.run((script, event), func, running, |lua, t| {
            let mut inst = api::ItemInst::new(item.clone());
            inst.exp = exp.clone();
            t.set("self", lua.create_userdata(inst)?)?;
            t.set("owner", self.ent(lua, client.unwrap_or(EntRef::client(0)))?)?;
            match event {
                Event::ItemClick | Event::ItemClickCast | Event::EquipItem | Event::UnequipItem => {
                    t.set("slot_id", extra_data)?
                }
                Event::Timer | Event::TimerStop => t.set("timer", data)?,
                // handle_item_proc: the target and the spell (the extra data)
                Event::WeaponProc => {
                    t.set("target", self.ent(lua, mob.unwrap_or(EntRef::null()))?)?;
                    t.set(
                        "spell",
                        lua.create_userdata(bindings::Spell {
                            id: extra_data,
                            valid: self.host.is_valid_spell(extra_data),
                        })?,
                    )?;
                }
                // handle_item_augment / _insert / _remove: the other item (the data of a remove is `destroyed`)
                Event::AugmentItem
                | Event::UnaugmentItem
                | Event::AugmentInsert
                | Event::AugmentRemove => {
                    let other = self.extra_items.borrow().first().cloned();
                    let key = if matches!(event, Event::AugmentItem | Event::UnaugmentItem) {
                        "aug"
                    } else {
                        "item"
                    };
                    if let Some(o) = other {
                        t.set(key, lua.create_userdata(api::ItemInst::new(o))?)?;
                    }
                    t.set("slot_id", extra_data)?;
                    if event == Event::AugmentRemove {
                        t.set("destroyed", matches!(data, "1" | "true"))?;
                    }
                }
                // handle_item_loot: the corpse
                Event::Loot => t.set("corpse", self.ent(lua, mob.unwrap_or(EntRef::null()))?)?,
                _ => {}
            }
            Ok(())
        })
    }

    // ---- encounters ------------------------------------------------------------------------------------

    fn event_encounter(&self, event: Event, name: &str, data: &str, info: Option<&str>) -> i32 {
        if !self.ensure_encounter(name) {
            return 0;
        }
        let Some(f) = self.package_function(event.lua_name(), &format!("encounter_{name}")) else {
            return 0;
        };
        let running = Running {
            owner: None,
            initiator: None,
            encounter: name.to_string(),
            ..Default::default()
        };
        self.run((&format!("encounter_{name}"), event), f, running, |_, t| {
            t.set("name", name)?;
            match event {
                Event::Timer => t.set("timer", data)?,
                Event::EncounterLoad | Event::EncounterUnload => {
                    if let Some(info) = info {
                        t.set("data", info)?;
                    }
                }
                _ => {}
            }
            Ok(())
        })
    }

    pub(crate) fn load_encounter(&self, name: &str, info: Option<&str>) {
        if !self
            .st
            .borrow_mut()
            .encounters_loaded
            .insert(name.to_string())
        {
            return;
        }
        self.event_encounter(Event::EncounterLoad, name, "", info);
    }

    pub(crate) fn unload_encounter(&self, name: &str, info: Option<&str>) {
        if !self.st.borrow().encounters_loaded.contains(name) {
            return;
        }
        {
            let mut st = self.st.borrow_mut();
            for list in st.registered.values_mut() {
                list.retain(|r| r.encounter != name);
            }
            st.registered.retain(|_, l| !l.is_empty());
            st.timers
                .retain(|t| t.owner != TimerOwner::Encounter(name.to_string()));
            st.encounters_loaded.remove(name);
        }
        self.event_encounter(Event::EncounterUnload, name, "", info);
    }

    // ---- timers (QuestManager::settimerMS / stoptimer / Process) -----------------------------------------

    fn current_timer_owner(&self) -> Option<TimerOwner> {
        let st = self.st.borrow();
        let r = st.running.last()?;
        if !r.encounter.is_empty() {
            Some(TimerOwner::Encounter(r.encounter.clone()))
        } else {
            r.owner.map(TimerOwner::Mob)
        }
    }

    pub(crate) fn running_initiator(&self) -> Option<EntRef> {
        self.st.borrow().running.last().and_then(|r| r.initiator)
    }

    pub(crate) fn running_owner(&self) -> Option<EntRef> {
        self.st.borrow().running.last().and_then(|r| r.owner)
    }

    pub(crate) fn task_selector(&self, tasks: &[u32], ignore_cooldown: bool) {
        if let Some(init) = self.running_initiator()
            && init.kind == EntKind::Client
        {
            let owner_id = self.running_owner().map(|o| o.id).unwrap_or(0);
            self.host
                .task_selector(init.id, owner_id, tasks, ignore_cooldown);
        }
    }

    pub(crate) fn assign_task(&self, task_id: u32, enforce_level_req: bool) {
        if let Some(init) = self.running_initiator()
            && init.kind == EntKind::Client
        {
            let owner_id = self.running_owner().map(|o| o.id).unwrap_or(0);
            self.host
                .assign_task(init.id, owner_id, task_id, enforce_level_req);
        }
    }

    /// `eq.set_timer(name, ms[, mob])`: a timer with the same owner and name is restarted.
    pub(crate) fn set_timer(&self, name: &str, ms: u32, owner: Option<TimerOwner>) {
        let Some(owner) = owner.or_else(|| self.current_timer_owner()) else {
            return;
        };
        let now = self.host.now_ms();
        {
            let mut st = self.st.borrow_mut();
            if let Some(t) = st
                .timers
                .iter_mut()
                .find(|t| t.owner == owner && t.name == name)
            {
                // `e.Timer_.Start(milliseconds, false)`: this run lasts `ms`, the period after it stays what it was
                t.current = ms as u64;
                t.next = now + ms as u64;
            } else {
                st.next_serial += 1;
                let serial = st.next_serial;
                st.timers.push(QTimer {
                    serial,
                    owner: owner.clone(),
                    name: name.to_string(),
                    interval: ms as u64,
                    current: ms as u64,
                    next: now + ms as u64,
                });
            }
        }
        self.timer_event(&owner, Event::TimerStart, format!("{name} {ms}"));
    }

    /// EVENT_TIMER_START / _PAUSE / _RESUME / _STOP: the owner's own script hears of its timers
    /// shortcut: a handler that sets a timer from its own timer event more than 8 deep is not run (the C++ has no limit)
    fn timer_event(&self, owner: &TimerOwner, event: Event, data: String) {
        let m = match owner {
            TimerOwner::Mob(m) => m,
            TimerOwner::Zone => {
                // shortcut: the depth limit below is not applied to a zone's timer events
                self.event_zone(event, &data, 0, &ZoneArgs::default());
                return;
            }
            TimerOwner::Encounter(_) => return,
        };
        thread_local! {
            static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        if DEPTH.with(|d| d.get()) >= 8 {
            return;
        }
        struct Leave;
        impl Drop for Leave {
            fn drop(&mut self) {
                DEPTH.with(|d| d.set(d.get() - 1));
            }
        }
        DEPTH.with(|d| d.set(d.get() + 1));
        let _leave = Leave;
        match m.kind {
            EntKind::Npc => {
                self.event_npc_all(&NpcArgs {
                    event,
                    npc: m.id,
                    init: None,
                    data: &data,
                    extra_data: 0,
                    extra_pointers: &[],
                    trade: None,
                });
            }
            EntKind::Client => {
                self.event_player_all(event, m.id, &data);
            }
            _ => {}
        }
    }

    /// EVENT_ENTITY_VARIABLE_SET / UPDATE / DELETE of a mob's own script (`Mob::SetEntityVariable` and
    /// `DeleteEntityVariable` raise them before the change is made)
    pub(crate) fn entity_variable_event(&self, who: EntRef, event: Event, parts: &[&str]) {
        thread_local! {
            static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        // shortcut: a handler that sets its own variable more than 8 deep is not run (the C++ has no limit)
        if DEPTH.with(|d| d.get()) >= 8 {
            return;
        }
        struct Leave;
        impl Drop for Leave {
            fn drop(&mut self) {
                DEPTH.with(|d| d.set(d.get() - 1));
            }
        }
        DEPTH.with(|d| d.set(d.get() + 1));
        let _leave = Leave;
        let data = parts.join("\0");
        match who.kind {
            EntKind::Npc => {
                self.event_npc_all(&NpcArgs {
                    event,
                    npc: who.id,
                    init: None,
                    data: &data,
                    extra_data: 0,
                    extra_pointers: &[],
                    trade: None,
                });
            }
            EntKind::Client => {
                self.event_player_all(event, who.id, &data);
            }
            _ => {}
        }
    }

    /// `Zone::SetTimer(name, ms)`: nothing happens when the zone already has that timer
    pub(crate) fn zone_set_timer(&self, name: &str, ms: u32) {
        if self.timer_of(name, TimerOwner::Zone).is_some() {
            return;
        }
        self.set_timer(name, ms, Some(TimerOwner::Zone));
    }

    /// `Zone::PauseTimer` / `StopTimer`: a timer that is running (a paused one is left alone)
    pub(crate) fn zone_pause_stop(&self, name: &str, stop: bool) {
        if self.timer_of(name, TimerOwner::Zone).is_none() {
            return;
        }
        if stop {
            self.stop_timer(name, Some(TimerOwner::Zone));
        } else {
            self.pause_timer(name, Some(TimerOwner::Zone));
        }
    }

    /// QuestManager::pausetimer
    pub(crate) fn pause_timer(&self, name: &str, owner: Option<TimerOwner>) {
        let Some(owner) = owner.or_else(|| self.current_timer_owner()) else {
            return;
        };
        let now = self.host.now_ms();
        let left = {
            let mut st = self.st.borrow_mut();
            if st.timers.is_empty() || st.paused.iter().any(|p| p.0 == owner && p.1 == name) {
                return;
            }
            let mut left = 0;
            if let Some(i) = st
                .timers
                .iter()
                .position(|t| t.owner == owner && t.name == name)
            {
                left = st.timers.remove(i).next.saturating_sub(now);
            }
            st.paused.push((owner.clone(), name.to_string(), left));
            left
        };
        self.timer_event(&owner, Event::TimerPause, format!("{name} {left}"));
    }

    /// QuestManager::resumetimer
    pub(crate) fn resume_timer(&self, name: &str, owner: Option<TimerOwner>) {
        let Some(owner) = owner.or_else(|| self.current_timer_owner()) else {
            return;
        };
        let now = self.host.now_ms();
        let ms = {
            let mut st = self.st.borrow_mut();
            let Some(i) = st.paused.iter().position(|p| p.0 == owner && p.1 == name) else {
                return;
            };
            let ms = st.paused.remove(i).2;
            if ms == 0 {
                return;
            }
            if let Some(t) = st
                .timers
                .iter_mut()
                .find(|t| t.owner == owner && t.name == name)
            {
                t.interval = ms;
                t.current = ms;
                t.next = now + ms;
            } else {
                st.next_serial += 1;
                let serial = st.next_serial;
                st.timers.push(QTimer {
                    serial,
                    owner: owner.clone(),
                    name: name.to_string(),
                    interval: ms,
                    current: ms,
                    next: now + ms,
                });
            }
            ms
        };
        self.timer_event(&owner, Event::TimerResume, format!("{name} {ms}"));
    }

    pub(crate) fn is_paused_timer(&self, name: &str, owner: Option<TimerOwner>) -> bool {
        let Some(owner) = owner.or_else(|| self.current_timer_owner()) else {
            return false;
        };
        self.st
            .borrow()
            .paused
            .iter()
            .any(|p| p.0 == owner && p.1 == name)
    }

    /// `Mob:HasTimer`, `GetRemainingTimeMS`, `GetTimerDurationMS`: the running timer of that mob and name
    pub(crate) fn timer_of(&self, name: &str, owner: TimerOwner) -> Option<(u64, u64)> {
        let now = self.host.now_ms();
        self.st
            .borrow()
            .timers
            .iter()
            .find(|t| t.owner == owner && t.name == name)
            .map(|t| (t.next.saturating_sub(now), t.current))
    }

    /// `Mob:GetTimers` (the names of its running timers) and `GetPausedTimers`
    pub(crate) fn timer_names(&self, owner: &TimerOwner, paused: bool) -> Vec<String> {
        let st = self.st.borrow();
        if paused {
            st.paused
                .iter()
                .filter(|p| &p.0 == owner)
                .map(|p| p.1.clone())
                .collect()
        } else {
            st.timers
                .iter()
                .filter(|t| &t.owner == owner)
                .map(|t| t.name.clone())
                .collect()
        }
    }

    /// `Mob:StopAllTimers`: each running timer of the mob is stopped with its EVENT_TIMER_STOP first
    pub(crate) fn stop_all_timers(&self, owner: TimerOwner) {
        for name in self.timer_names(&owner, false) {
            self.timer_event(&owner, Event::TimerStop, name.clone());
            self.st
                .borrow_mut()
                .timers
                .retain(|t| !(t.owner == owner && t.name == name));
        }
    }

    pub(crate) fn stop_timer(&self, name: &str, owner: Option<TimerOwner>) {
        let Some(owner) = owner.or_else(|| self.current_timer_owner()) else {
            return;
        };
        // the event goes out before the timer does, and only for a timer that exists
        let exists = self
            .st
            .borrow()
            .timers
            .iter()
            .any(|t| t.owner == owner && t.name == name);
        if exists {
            self.timer_event(&owner, Event::TimerStop, name.to_string());
        }
        self.st
            .borrow_mut()
            .timers
            .retain(|t| !(t.owner == owner && t.name == name));
    }

    /// Upstream restarts the scan from the start of the list after every fired timer (a script may have
    /// changed the list); each timer fires at most once per call here so a 0 ms timer cannot spin.
    fn process_timers(&self) {
        let now = self.host.now_ms();
        let mut fired: Vec<u64> = Vec::new();
        loop {
            let due = {
                let mut st = self.st.borrow_mut();
                match st
                    .timers
                    .iter_mut()
                    .find(|t| t.next <= now && !fired.contains(&t.serial))
                {
                    Some(t) => {
                        // Timer::Check: the run after a firing lasts `set_at_trigger`
                        t.current = t.interval;
                        t.next = now + t.interval;
                        fired.push(t.serial);
                        Some((t.owner.clone(), t.name.clone()))
                    }
                    None => None,
                }
            };
            let Some((owner, name)) = due else { break };
            match owner {
                TimerOwner::Encounter(enc) => {
                    self.event_encounter(Event::Timer, &enc, &name, None);
                }
                TimerOwner::Zone => {
                    self.event_zone(Event::Timer, &name, 0, &ZoneArgs::default());
                }
                TimerOwner::Mob(m) if m.kind == EntKind::Client => {
                    self.event_player_all(Event::Timer, m.id, &name);
                }
                TimerOwner::Mob(m) => {
                    let a = NpcArgs {
                        event: Event::Timer,
                        npc: m.id,
                        init: None,
                        data: &name,
                        extra_data: 0,
                        extra_pointers: &[],
                        trade: None,
                    };
                    self.event_npc_all(&a);
                }
            }
        }
    }

    fn event_player_all(&self, event: Event, client: u32, data: &str) -> i32 {
        // a registered command is its script's alone: no EVENT_COMMAND
        if event == Event::Command
            && let Some(ret) = self.run_script_command(client, data)
        {
            return ret;
        }
        let local = self.event_player_pkg(PlayerPkg::Local, event, client, data);
        let global = self.event_player_pkg(PlayerPkg::Global, event, client, data);
        let default = self.dispatch_event_player(event, client, data);
        [local, global, default]
            .into_iter()
            .find(|r| *r != 0)
            .unwrap_or(0)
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
