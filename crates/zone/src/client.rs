//! Client (zone/client.cpp, zone/client.h): one player in the zone, with the Mob state its spawn
//! needs. Packet handlers are in client_packet.rs, Process in client_process.rs, the character
//! load/save in zonedb.rs and zoning in zoning.rs.

use std::collections::HashSet;
use std::net::SocketAddr;

use eq_rof2::EmuOp;
use eq_rof2::ops::*;

use crate::mob::MobState;
use crate::pod::{self, strcpy, strn0cpy};
use crate::rules::Rules;
use crate::structs::emu::*;
use crate::timer::Timer;

/// CLIENT_CONN_STATUS
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientState {
    Connecting,
    Connected,
    LinkDead,
    Kicked,
    Disconnected,
    Error,
}

/// How long world is given to answer a zone request before the client's packets are served anyway, and how
/// long after its yes only the client's leaving is served.
const ZONE_REPLY_PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);

/// How long the save before the request may take, for the client's packets to wait for it.
const ZONE_SAVE_PATIENCE: std::time::Duration = std::time::Duration::from_secs(30);

/// The request of Client::DoZoneSuccess for the next zone (the C++ keeps no state of it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneRequest {
    Idle,
    /// the character is being saved; world is asked when it is
    Saving(std::time::Instant),
    /// world was asked then
    Asked(std::time::Instant),
    /// the OP_ZoneChange that sends the client on is queued
    Granted(std::time::Instant),
}

impl ZoneRequest {
    /// Not answered, and still worth waiting for.
    pub fn open(self) -> bool {
        match self {
            ZoneRequest::Saving(t) => t.elapsed() < ZONE_SAVE_PATIENCE,
            ZoneRequest::Asked(t) => t.elapsed() < ZONE_REPLY_PATIENCE,
            ZoneRequest::Idle | ZoneRequest::Granted(_) => false,
        }
    }

    /// The save or world's answer is still to come, however late: an event for a client that waits for
    /// none belongs to a session of the character that is gone.
    pub fn waiting(self) -> bool {
        matches!(self, ZoneRequest::Saving(_) | ZoneRequest::Asked(_))
    }

    /// Granted a moment ago: the client is on its way out.
    pub fn just_granted(self) -> bool {
        matches!(self, ZoneRequest::Granted(t) if t.elapsed() < ZONE_REPLY_PATIENCE)
    }
}

/// ClientConnectState (only reported in logs)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnState {
    NoPacketsReceived,
    ReceivedZoneEntry,
    PlayerProfileLoaded,
    ZoneInfoSent,
    NewZoneRequested,
    ClientSpawnRequested,
    ZoneContentsSent,
    ClientReadyReceived,
    ClientConnectFinished,
}

/// ZoneMode
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneMode {
    ZoneToSafeCoords,
    GMSummon,
    GMHiddenSummon,
    ZoneToBindPoint,
    ZoneSolicited,
    ZoneUnsolicited,
    GateToBindPoint,
    SummonPC,
    Rewind,
    EvacToSafeCoords,
}

/// EQ::versions::ClientVersion::RoF2 and its bit
pub const CLIENT_VERSION_ROF2: u8 = 7;
pub const BIT_ROF2: u32 = 0x40;

/// (buy factor, sell factor, floor) of a merchant a mod's price hook changed
pub type ModPrices = (f32, f32, f32);

/// AppearanceType::SpawnID (common/emu_constants.h)
pub const APPEARANCE_SPAWN_ID: u16 = 16;
/// Animation::Standing as the spawn's StandState (GetAppearanceValue(eaStanding))
pub const ANIM_STAND: u8 = 0x64;

pub struct Client {
    /// what every mob has (mob.rs); `Deref` keeps `c.position` and friends working
    pub mob: crate::mob::MobState,
    /// Mob::texture and Mob::helmtexture: 0xFF until an illusion (or its fade) sets them
    pub(crate) texture: u8,
    pub(crate) helmtexture: u8,
    /// this stay of the character in the zone (`Arc::ptr_eq`): its entity id is given again when it is gone
    pub(crate) session: std::sync::Arc<()>,
    pub addr: SocketAddr,
    pub ip: u32,
    pub port: u16,
    pub client_state: ClientState,
    pub conn_state: ConnState,
    pub pp: Box<PlayerProfile_Struct>,
    pub epp: Box<ExtendedProfile_Struct>,
    pub wid: u32,
    pub account_id: u32,
    pub character_id: u32,
    /// `Client::client_max_level`: the character's own maximum level (Character:PerCharacterBucketMaxLevel), 0 = the rules'
    pub client_max_level: u8,
    /// the character's heroic scaling buckets (`HSTR-ShieldAC` ...) read at zone entry with
    /// `Character:HeroicStatsUseDataBucketsToScale`
    pub heroic_buckets: std::collections::HashMap<String, f32>,
    /// `Character:MarqueeHPUpdates` when the client came in
    pub marquee_hp_updates: bool,
    /// the GM's one notice that the GM flag shows the targets' buffs (the `SEE_BUFFS_FLAG` entity variable)
    pub see_buffs_flag: bool,
    pub admin: i16,
    pub lskey: Vec<u8>,
    pub tellsoff: bool,
    pub lsaccountid: u32,
    /// `account.time_creation`
    pub account_creation: u32,
    pub account_name: Vec<u8>,
    pub loginserver: Vec<u8>,
    pub gmspeed: bool,
    pub revoked: bool,
    pub gm_hide_me: bool,
    pub gminvul: bool,
    /// `Mob::m_targetable` (a script's `SetTargetable`)
    pub targetable: bool,
    pub flymode: u8,
    pub guild_id: u32,
    /// fishing_timer: the line comes in when it fires (fishing.rs)
    pub fishing_timer: Timer,
    /// tribute_timer: the active tribute is paid for again when it fires (tribute.rs)
    pub tribute_timer: Timer,
    /// the tribute master the client last dealt with
    pub tribute_master_id: u32,
    /// a shared task request is back from world: accept it for real (`m_requesting_shared_task`)
    pub requesting_shared_task: bool,
    /// the update comes from world, not from a local kill (`m_shared_task_update`)
    pub shared_task_update: bool,
    /// the quit comes from world (`m_requested_shared_task_removal`)
    pub requested_shared_task_removal: bool,
    /// `Client::AI_Start` while feared: the stand-in mob the movement engine walks (`client_fear.rs`)
    pub fear_run: Option<Box<crate::npc::Npc>>,
    /// `GetOwner()` of a client an NPC charmed (SE_Charm): the AI fights for it (`client_charm.rs`)
    pub charmed_by: Option<u16>,
    /// link dead and run by the zone (`AI_Start(CLIENT_LD_TIMEOUT)`): it fights back what hits it
    pub ld_ai: bool,
    /// `charm_cast_timer` (3.5 s): how often a charmed client casts (`Client::AI_SpellCast`)
    pub charm_cast: crate::timer::Timer,
    /// `charm_class_attacks_timer` (3 s): how often a charmed client uses its class attack
    pub charm_class_attacks: crate::timer::Timer,
    /// `m_shared_task_id`
    pub shared_task_id: i64,
    /// the entity id of the horse the client rides (0 = none)
    pub horse_id: u16,
    /// ClientFilters (SetServerFilter): eqFilterMode per eqFilterType
    pub filters: [u8; crate::live_opcodes::FILTER_COUNT],
    /// Client::tgb (target group buff)
    pub tgb: bool,
    /// `Client::GetBotPrecombat` (`^precombat`): bots cast their pre-combat buffs while idle
    pub bot_precombat: bool,
    /// `Client::SetAssistee` (`^setassistee`): the character id bots assist besides the owner (B5 reads it)
    pub assistee: u32,
    /// `CanUseReport`: one /report per zone-in
    pub can_use_report: bool,
    /// Mob::m_player_state (OP_PlayerStateAdd / Remove)
    pub player_state: u32,
    /// controlling_boat_id
    pub controlling_boat_id: u16,
    /// `m_mercinfo` and `m_mercslot` (merc.rs), `GetMercenaryID()`: the spawned merc's entity id
    pub merc_info: [crate::merc::MercInfo; crate::merc::MAXMERCS],
    pub merc_slot: u8,
    /// `merc_timer`: the upkeep of the spawned merc
    pub merc_timer: Timer,
    pub merc_id: u16,
    /// `UpdateMercLevel` asked for by `SetLevel`, done on the next pass (it reads the database)
    pub merc_level_update: bool,
    /// the expedition invitation waiting for an answer (dz.rs)
    pub pending_dz_invite: Option<crate::dz::PendingDzInvite>,
    pub guildrank: u8,
    /// Client::runmode (OP_SetRunMode)
    pub runmode: bool,
    /// Client::HideCorpseMode (OP_HideCorpse)
    pub hide_corpse_mode: u8,
    /// `m_list_task_timers_rate_limit` (1 s)
    pub task_timers_limit: Timer,
    /// `m_aggrometer` and `aggro_meter_timer` (aggro_meter.rs)
    pub aggro_meter: crate::aggro_meter::AggroMeter,
    pub guild_tribute_opt_in: bool,
    /// `bandolier_throttle_timer`: one bandolier change per `Character:BandolierSwapDelay`
    pub bandolier_throttle: Timer,
    /// the poison a rogue put on the weapon (`AddProcToWeapon(.., POISON_PROC)`)
    pub poison_proc: Option<crate::bandolier::PoisonProc>,
    /// Items that count for the item bonuses while the paired slot is empty, without being worn
    /// (a fork's virtual items); see `ItemBonuses::calc`
    pub bonus_items: Vec<(i16, crate::item_instance::ItemInstance)>,
    /// `duel_target` and `duelaccepted`
    pub duel_target: u16,
    pub dueling: bool,
    /// this client was asked to the duel with `duel_target`: only it accepts
    pub duel_asked: bool,
    /// the PVP flag was set by a level up (World:PVPMinLevel): the appearance still has to go out
    pub pvp_announce: bool,
    /// player events a client method recorded; the zone sends them (`Server::pe_drain`)
    pub pe_pending: Vec<(i32, String)>,
    /// A move to instance -1 (`#zoneshard <zone> -1`): the next zone change takes the public copy
    pub shard_skip: bool,
    /// `Client::cheat_manager` (cheat_manager.rs)
    pub cheat: crate::cheat_manager::CheatManager,
    /// `temp_pvp` (standing in a PVP region) and `last_region_type` (a `RegionType` value)
    pub temp_pvp: bool,
    pub last_region: i32,
    /// `alternate_currency`: currency id -> amount (alt_currency.rs)
    pub alt_currency: std::collections::HashMap<u32, u32>,
    pub alt_currency_loaded: bool,
    /// trader mode, the customer and the trader browsed (trader.rs)
    pub bazaar: crate::trader::TraderState,
    /// the parcel window and mailbox (parcels.rs)
    pub parcel: crate::parcels::ParcelState,
    /// SetBecomeNPC / GetBecomeNPCLevel: a GM turned this client into an NPC (the level cap)
    pub become_npc: Option<i32>,
    /// when each kind of environmental damage was last counted (env_emote.rs)
    pub env_damage_at: [u32; 4],
    /// Client::trapid: the trap that last tripped on this client
    pub trapid: u32,
    /// the inspect message (ops_b.rs), loaded when first needed
    pub inspect_message: Vec<u8>,
    pub inspect_loaded: bool,
    /// `m_bot_spell_settings` (bot/client_settings.rs): empty with `Bots:Enabled` off
    pub bot_spell_settings: Vec<crate::bot::spells::settings::SpellSettings>,
    pub guild_show: bool,
    pub lfg: bool,
    pub lfp: bool,
    /// the LFG window's filter and comments (lfg.rs)
    pub lfg_from_level: u8,
    pub lfg_to_level: u8,
    pub lfg_match_filter: u8,
    pub lfg_comments: Vec<u8>,
    pub exp_enabled: bool,
    /// `m_has_quest_compass` / `m_quest_compass` (`Client:MarkSingleCompassLoc`): x, y, z
    pub quest_compass: Option<[f32; 3]>,
    pub illusion_block: bool,
    /// Mob::extra_haste: the GM granted haste (#set haste), added by the haste calculation
    pub extra_haste: i32,
    /// Client::dev_tools_enabled / display_mob_info_window (#devtools; both start true)
    pub dev_tools_enabled: bool,
    pub display_mob_info_window: bool,
    pub first_login: u32,
    pub ingame: bool,
    /// this session queued `character_data.ingame` = 0 (`write_offline`)
    pub ingame_cleared: bool,
    pub is_afk: bool,
    /// idle with `Character:AutoIdleFilterPackets`: position updates are not queued (afk.rs)
    pub afk_idle: bool,
    /// `KarmaUpdateTimer` (`Chat:KarmaUpdateIntervalMS`): the account karma grows by one each time it runs out
    pub karma_timer: Timer,
    /// `m_summon_immunity_timer`: running after an NPC summon (`ZoneHooks::summon_immunity_seconds`)
    pub summon_immunity: Timer,
    /// `task_request_timer` (`TaskSystem:RequestCooldownTimerSeconds`): no new task selector while it runs
    pub task_request_timer: Timer,
    // Mob
    pub animation: i32,
    pub rewind: [f32; 3],
    pub total_seconds_played: u32,
    pub mail_key_full: String,
    pub mail_key: String,
    pub zone_mode: ZoneMode,
    pub zonesummon_id: u16,
    pub zonesummon_ignorerestrictions: u8,
    pub zone_summon_location: [f32; 4],
    pub zoning: bool,
    pub lock_save_position: bool,
    pub zone_request: ZoneRequest,
    /// Clicks handled on arrival since the last tick (`CLICKS_PER_TICK`).
    pub early_taken: u8,
    /// the first OP_ClientUpdate after the zone-in was logged
    pub first_update_logged: bool,
    pub instalog: bool,
    pub logout_saved: bool,
    /// Merchant sales whose write is not answered: their price is not in `pp` yet.
    pub pending_sales: Vec<crate::merchant::PendingSale>,
    pub client_data_loaded: bool,
    /// which saved tables loaded at zone-in: Save never writes one whose load failed (data loss)
    pub data_loaded: bool,
    /// `Zone::GetEXPModifier` / `GetAAEXPModifier` of this character (`character_exp_modifiers`, loaded at zone-in)
    pub exp_mod: (f32, f32),
    /// `Client::environment_damage_modifier` (a percent added to the damage of OP_EnvDamage) and
    /// `invulnerable_environment_damage` (script set)
    pub env_damage_mod: (i32, bool),
    pub currency_loaded: bool,
    pub binds_loaded: bool,
    pub spawned: bool,
    pub zone_flags: HashSet<u32>,
    /// Z3: the RoF2 PlayerProfile AA entries past the emu struct's (eq-rof2 `Context::extra_aa`)
    pub extra_aa: Vec<eq_rof2::structs::emu::AA_Array>,
    pub total_karma: u32,
    pub attempted_messages: u32,
    pub global_channel_timer: Timer,
    pub global_chat_limiter: Timer,
    pub hpupdate_timer: Timer,
    /// quest events a client function raised without the server at hand (`Server::flush_client_events`)
    pub(crate) pending_events: Vec<(crate::quest::Event, String)>,
    /// the experience of the last AddEXP gain, for ProcessEvolvingItem
    pub(crate) evolve_exp_gain: Option<u64>,
    /// PlayerBlockedBuffs / PetBlockedBuffs (blocked_buffs.rs)
    pub blocked_buffs: std::collections::BTreeSet<u32>,
    pub pet_blocked_buffs: std::collections::BTreeSet<u32>,
    /// `m_suspendedminion`: the pet SE_SuspendPet put away (written as the `pet = 1` rows)
    pub suspended_pet: Option<crate::pets::SavedPet>,
    /// the suspended minion could not be read at zone-in: its rows are not written at a save
    pub suspended_pet_unread: bool,
    /// the current pet's rows could not be read at zone entry: saves without a pet leave them
    pub pet_unread: bool,
    /// Client::p_timers (the `timers` table)
    pub ptimers: crate::ptimer::PTimers,
    /// ability id -> the AA timer slot the client is told for it (`Hooks::aa_timer_slots`); an ability
    /// not in the map uses its rank's `spell_type`
    pub aa_timer_slots: std::collections::HashMap<i32, i32>,
    /// the LDoN adventure state (adventure.rs)
    pub adventure: crate::adventure::AdventureClient,
    /// `Hooks::class_mask` of the character (0: its one class)
    pub class_mask: u32,
    /// Client::lazy_load_bank_check_timer / m_lazy_load_bank / m_lazy_load_sent_bank_slots
    pub lazy_load_bank_check_timer: Timer,
    pub lazy_load_bank: bool,
    pub lazy_sent_bank_slots: i16,
    /// Mob::mana_timer: CheckManaEndUpdate every 2 s
    pub mana_timer: Timer,
    pub camp_timer: Timer,
    /// `bot_camp_timer` (client.h:2173): `Bots:CampTimer` seconds after /camp the owner's bots camp
    pub bot_camp_timer: Timer,
    pub autosave_timer: Timer,
    /// ItemQuestTimer: how often the item script timers are checked (ItemTimerCheck)
    pub item_quest_timer: Timer,
    pub linkdead_timer: Timer,
    pub dz_removal_timer: Timer,
    pub zoneinpacket_timer: Timer,
    pub position_update_timer: Timer,
    pub tic_timer: Timer,
    /// `consume_food_timer`: `DoStaminaHungerUpdate` every 46 s (92 s for a monk), scaled by Metabolism
    pub consume_food_timer: Timer,
    /// `charm_update_timer`: scaling items are asked for their scale factor every 6 s
    pub charm_update_timer: Timer,
    /// Client::AddPacket: packets queued while not CLIENT_CONNECTED (sent by SendAllPackets)
    pub pending: Vec<(EmuOp, Vec<u8>)>,
    /// what this client sends next: the server loop moves it onto the stream
    pub outbox: Vec<(EmuOp, Vec<u8>)>,
    /// close the stream once the outbox is flushed (eqs->Close)
    pub close_stream: bool,
    /// m_inv and the item packet references (inventory.rs)
    pub items: crate::inventory::ClientItems,
    /// m_last_seen_mob_position: where each NPC was when this client last got its position
    pub last_seen_mob_position: std::collections::HashMap<u16, [f32; 4]>,
    /// m_last_position_before_bulk_update and m_client_bulk_npc_pos_update_timer (60 s)
    pub last_bulk_position: [f32; 4],
    pub vitals: crate::vitals::Vitals,
    pub bulk_npc_pos_update_timer: Timer,
    pub merchant_session_entity_id: u32,
    /// (NPC type, the price factors a mod changed) of the open shop (mod_hooks.rs `changed_price_mods`)
    pub merchant_mods: Option<(u32, Option<ModPrices>)>,
    /// the NPC trade window (trade.rs)
    pub trade: crate::trade::TradeState,
    /// the player whose cancel ended this client's trade, and the action it sent: when this client's own
    /// OP_CancelTrade answers it, the answer is forwarded back (Handle_OP_CancelTrade of the C++ forwards it
    /// because this side's trade is still open then)
    pub trade_cancel_echo: Option<(u16, u32)>,
    /// Client::TrackingID and TrackingTimer (player_skills.rs)
    pub tracking: crate::player_skills::TrackingState,
    /// barter mode (barter.rs)
    pub buyer: crate::barter::BuyerState,
    /// DraggedCorpses: (corpse name, corpse entity id)
    pub dragged_corpses: Vec<(String, u16)>,
    /// where the client was before the position update `handle_client_update` took, when it got to the point where
    /// `Handle_OP_ClientUpdate` calls `DragCorpses` (client_packet.cpp:4937): the corpses are brought to that position
    pub drag_corpses_from: Option<[f32; 4]>,
    /// the position a proximity pass found changed, for the Explore activities (ProcessTaskProximities): the client
    /// tick takes it
    pub explore_at: Option<[f32; 3]>,
    /// RespawnFromHoverTimer (None = disabled)
    pub hover_timer: Option<Timer>,
    /// PendingRezzXP (-1: no OP_RezzAnswer is expected), PendingRezzSpellID, PendingRezzDBID and
    /// PendingRezzCorpseName
    pub pending_rezz_exp: i32,
    pub pending_rezz_spell_id: u16,
    pub pending_rezz_corpse_db_id: u32,
    pub pending_rezz_corpse_name: String,
    /// where the offered rez takes the player (zone, instance, x, y, z of the corpse): the answer never supplies it
    /// the player whose group invite is open (OP_GroupFollow answers it; nothing else joins a group)
    pub pending_group_invite: Option<String>,
    /// what `Client::CalculateLeadershipExp` needs from the group or raid (set by the exp split, taken by `apply_exp`)
    pub lead_exp: Option<crate::leadership::LeadExpCtx>,
    /// the group and raid leadership AA bonuses (hp, mana, hp regen, offense) of the group or raid
    pub lead_bonus: crate::leadership::LeadBonus,
    /// the raid leadership state the client was last sent (raid group, group ranks, raid ranks)
    pub lead_sent: Option<(u32, [u32; 16], [u32; 16])>,
    /// the mentoree's share of the leadership exp that `apply_exp` left for the server to hand over
    pub lead_mentor_out: Option<(u16, u64)>,
    pub pending_rezz_loc: (u32, u32, [f32; 3]),
    /// consent_throttle_timer (2000 ms)
    pub consent_throttle_timer: Timer,
    /// anon_toggle_timer and helm_toggle_timer (250 ms): /anon and the helm toggle at most four times a second
    pub anon_toggle_timer: Timer,
    /// pick_lock_timer (1 s): `Doors::HandleClick` ignores a lock pick click while it runs
    pub pick_lock_timer: Timer,
    /// what the client was last told its target targets (`Client::SetHoTT`)
    pub hott: Option<u16>,
    pub helm_toggle_timer: Timer,
    /// extended targets (xtargets.rs)
    pub xt: crate::xtargets::XTargets,
    /// Mob::aa_ranks: the purchased alternate advancement ranks (aa.rs)
    pub aa: crate::aa::ClientAa,
    pub tasks: crate::tasks::ClientTaskState,
    pub task_periodic_timer: Timer,
}

impl Client {
    /// Client::Client(EQStreamInterface*): the state before OP_ZoneEntry.
    pub fn new(addr: SocketAddr, ip: u32, rules: &Rules) -> Client {
        let mut c = Client {
            texture: u8::MAX,
            helmtexture: u8::MAX,
            session: Default::default(),
            mob: MobState {
                clear_wearchange_cache_timer: Timer::new(60 * 10 * 1000),
                last_seen_wearchange: Default::default(),
                last_wearchange_race: 0,
                texture_profile: [0; 9],
                appearance_effects: [(0, 0); 20],
                id: 0,
                name: b"No name".to_vec(),
                lastname: vec![],
                position: [0.0; 4],
                delta: [0.0; 4],
                moving: false,
                race: 0,
                gender: 0,
                class_: 0,
                level: 0,
                bodytype: 1,
                orig_bodytype: 1,
                nobuff_invisible: 0,
                invisible: 0,
                invisible_undead: 0,
                invisible_animals: 0,
                allow_beneficial: false,
                vulnerability_mod: [0; 11],
                see_invis: 0,
                innate_see_invis: 0,
                see_invis_undead: 0,
                deity: 0,
                size: 0.0,
                runspeed: 0.7,
                perma_rooted: false,
                walkspeed: 0.3,
                current_hp: 0,
                combat_record: Default::default(),
                max_hp: 0,
                mana: 0,
                max_mana: 0,
                endurance: 0,
                max_end: 0,
                buffs: Default::default(),
                casting: Default::default(),
                spell_power_distance_mod: 0,
                combat: Default::default(),
            },
            addr,
            ip,
            port: addr.port(),
            client_state: ClientState::Connecting,
            conn_state: ConnState::NoPacketsReceived,
            pp: Box::new(pod::zeroed()),
            epp: Box::new(pod::zeroed()),
            wid: 0,
            account_id: 0,
            character_id: 0,
            client_max_level: 0,
            heroic_buckets: Default::default(),
            marquee_hp_updates: rules.b("Character:MarqueeHPUpdates"),
            see_buffs_flag: false,
            admin: 0,
            lskey: vec![],
            tellsoff: false,
            lsaccountid: 0,
            account_creation: 0,
            account_name: vec![],
            loginserver: vec![],
            gmspeed: false,
            revoked: false,
            gm_hide_me: false,
            gminvul: false,
            targetable: true,
            flymode: 0,
            guild_id: GUILD_NONE,
            fishing_timer: Timer::disabled(),
            tribute_timer: Timer::disabled(),
            tribute_master_id: 0xFFFF_FFFF,
            requesting_shared_task: false,
            shared_task_update: false,
            requested_shared_task_removal: false,
            fear_run: None,
            charmed_by: None,
            ld_ai: false,
            charm_cast: crate::timer::Timer::new(3500),
            charm_class_attacks: crate::timer::Timer::new(3000),
            shared_task_id: 0,
            horse_id: 0,
            filters: [1; crate::live_opcodes::FILTER_COUNT],
            tgb: false,
            bot_precombat: false,
            assistee: 0,
            can_use_report: true,
            player_state: 0,
            controlling_boat_id: 0,
            merc_info: Default::default(),
            merc_slot: 0,
            merc_timer: Timer::disabled(),
            merc_id: 0,
            merc_level_update: false,
            pending_dz_invite: None,
            guildrank: 0,
            runmode: false,
            hide_corpse_mode: 0,
            task_timers_limit: Timer::new(1000),
            aggro_meter: Default::default(),
            guild_tribute_opt_in: false,
            bandolier_throttle: Timer::disabled(),
            poison_proc: None,
            bonus_items: Vec::new(),
            duel_target: 0,
            dueling: false,
            duel_asked: false,
            pvp_announce: false,
            pe_pending: vec![],
            shard_skip: false,
            cheat: Default::default(),
            temp_pvp: false,
            last_region: 0,
            alt_currency: Default::default(),
            alt_currency_loaded: false,
            bazaar: Default::default(),
            parcel: crate::parcels::ParcelState::new(rules),
            become_npc: None,
            env_damage_at: [0; 4],
            trapid: 0,
            inspect_message: vec![],
            inspect_loaded: false,
            bot_spell_settings: Vec::new(),
            guild_show: true,
            lfg: false,
            lfp: false,
            lfg_from_level: 0,
            lfg_to_level: 0,
            lfg_match_filter: 0,
            lfg_comments: vec![],
            exp_enabled: true,
            quest_compass: None,
            illusion_block: false,
            extra_haste: 0,
            dev_tools_enabled: true,
            display_mob_info_window: true,
            first_login: 0,
            ingame: false,
            ingame_cleared: false,
            is_afk: false,
            afk_idle: false,
            summon_immunity: Timer::disabled(),
            karma_timer: Timer::new(rules.i("Chat:KarmaUpdateIntervalMS").max(1) as u32),
            task_request_timer: Timer::disabled(),
            animation: 0,
            rewind: [0.0; 3],
            // Mob::Mob with in_runspeed 0.7: runspeed 0.7, walkspeed 0.3
            total_seconds_played: 0,
            mail_key_full: String::new(),
            mail_key: String::new(),
            zone_mode: ZoneMode::ZoneUnsolicited,
            zonesummon_id: 0,
            zonesummon_ignorerestrictions: 0,
            zone_summon_location: [-2.0; 4],
            zoning: false,
            lock_save_position: false,
            zone_request: ZoneRequest::Idle,
            early_taken: 0,
            first_update_logged: false,
            instalog: false,
            logout_saved: false,
            pending_sales: Vec::new(),
            client_data_loaded: false,
            data_loaded: false,
            exp_mod: (1.0, 1.0),
            env_damage_mod: (0, false),
            currency_loaded: false,
            binds_loaded: false,
            spawned: false,
            zone_flags: HashSet::new(),
            extra_aa: Vec::new(),
            total_karma: 0,
            attempted_messages: 0,
            global_channel_timer: Timer::new(1000),
            global_chat_limiter: Timer::new(rules.i("Chat:IntervalDurationMS") as u32),
            hpupdate_timer: Timer::new(2000),
            ptimers: Default::default(),
            aa_timer_slots: Default::default(),
            adventure: Default::default(),
            blocked_buffs: Default::default(),
            pet_blocked_buffs: Default::default(),
            pending_events: Vec::new(),
            evolve_exp_gain: None,
            suspended_pet: None,
            suspended_pet_unread: false,
            pet_unread: false,
            class_mask: 0,
            mana_timer: Timer::new(2000),
            lazy_load_bank_check_timer: Timer::new(1000),
            lazy_load_bank: false,
            lazy_sent_bank_slots: 0,
            camp_timer: Timer::new(29000),
            bot_camp_timer: Timer::new((rules.i("Bots:CampTimer") as u32).wrapping_mul(1000)),
            item_quest_timer: Timer::new(500),
            autosave_timer: Timer::new(
                (rules.i("Character:AutosaveIntervalS") as u32).wrapping_mul(1000),
            ),
            linkdead_timer: Timer::new(rules.i("Zone:ClientLinkdeadMS") as u32),
            dz_removal_timer: Timer::disabled(),
            zoneinpacket_timer: Timer::new(1000),
            position_update_timer: Timer::new(10000),
            tic_timer: Timer::new(6000),
            consume_food_timer: Timer::new(46000),
            charm_update_timer: Timer::new(6000),
            pending: vec![],
            outbox: vec![],
            close_stream: false,
            items: Default::default(),
            last_seen_mob_position: std::collections::HashMap::new(),
            last_bulk_position: [0.0; 4],
            vitals: crate::vitals::Vitals::default(),
            bulk_npc_pos_update_timer: Timer::new(60 * 1000),
            merchant_session_entity_id: 0,
            merchant_mods: None,
            trade: Default::default(),
            trade_cancel_echo: None,
            tracking: Default::default(),
            buyer: Default::default(),
            dragged_corpses: Vec::new(),
            drag_corpses_from: None,
            explore_at: None,
            hover_timer: None,
            pending_rezz_exp: -1,
            pending_rezz_spell_id: 0,
            pending_rezz_corpse_db_id: 0,
            pending_rezz_corpse_name: String::new(),
            pending_rezz_loc: (0, 0, [0.0; 3]),
            pending_group_invite: None,
            lead_exp: None,
            lead_bonus: Default::default(),
            lead_sent: None,
            lead_mentor_out: None,
            consent_throttle_timer: Timer::new(2000),
            anon_toggle_timer: Timer::new(250),
            pick_lock_timer: Timer::new(1000),
            hott: None,
            helm_toggle_timer: Timer::new(250),
            xt: Default::default(),
            aa: Default::default(),
            tasks: crate::tasks::ClientTaskState::default(),
            task_periodic_timer: Timer::new(
                (rules.i("TaskSystem:PeriodicCheckTimer") as u32).wrapping_mul(1000),
            ),
        };
        c.linkdead_timer.disable();
        c.camp_timer.disable();
        c.bot_camp_timer.disable();
        c.autosave_timer.disable();
        c
    }

    pub fn clear_dragged_corpses(&mut self) {
        self.dragged_corpses.clear();
    }

    pub fn is_dragging_corpse(&self, corpse_id: u16) -> bool {
        self.dragged_corpses.iter().any(|(_, id)| *id == corpse_id)
    }

    pub fn get_gm(&self) -> bool {
        self.pp.gm != 0
    }

    pub fn connected(&self) -> bool {
        self.client_state == ClientState::Connected
    }

    pub fn is_ld(&self) -> bool {
        self.client_state == ClientState::LinkDead
    }

    /// InZone: connected and done with the zone-in.
    pub fn in_zone(&self) -> bool {
        self.connected() && self.conn_state == ConnState::ClientConnectFinished
    }

    pub fn is_in_a_guild(&self) -> bool {
        self.guild_id != GUILD_NONE && self.guild_id != 0
    }

    /// QueuePacket(app, ack_req, CLIENT_CONNECTINGALL): straight to the stream.
    pub fn queue(&mut self, op: EmuOp, data: Vec<u8>) {
        if self.afk_idle && op == OP_ClientUpdate {
            return;
        }
        self.outbox.push((op, data));
    }

    /// QueuePacket(app, ack_req, CLIENT_CONNECTED): held until the client is connected.
    pub fn queue_connected(&mut self, op: EmuOp, data: Vec<u8>) {
        if self.afk_idle && op == OP_ClientUpdate {
            return;
        }
        if self.client_state != ClientState::Connected {
            self.pending.push((op, data));
        } else {
            self.outbox.push((op, data));
        }
    }

    /// Client::QueuePacket(app, ack_req, required_state, filter) for a packet a script built
    /// (`Client:QueuePacket`): dropped when the client hides the filter, held while the client is
    /// not in the state asked for (CLIENT_CONNECTINGALL takes any), else sent. With an opcode
    /// bypass it travels as [`crate::net::OP_WIRE`]. `Character:AutoIdleFilterPackets` is not
    /// applied (no packet is filtered for an idle client in this port).
    pub fn queue_from_script(
        &mut self,
        opcode: u16,
        bypass: u16,
        data: Vec<u8>,
        required_state: i32,
        filter: i32,
    ) {
        // eqFilterType FilterNone, eqFilterMode FilterHide
        if filter != 0
            && usize::try_from(filter)
                .ok()
                .and_then(|f| self.filters.get(f))
                .is_some_and(|mode| *mode == 0)
        {
            return;
        }
        let (op, data) = if bypass == 0 {
            (EmuOp(opcode), data)
        } else {
            (
                crate::net::OP_WIRE,
                crate::net::wire_packet(bypass, EmuOp(opcode), &data),
            )
        };
        // Mob::CLIENT_CONN_STATUS
        let state = match self.client_state {
            ClientState::Connecting => 0,
            ClientState::Connected => 1,
            ClientState::LinkDead => 2,
            ClientState::Kicked => 3,
            ClientState::Disconnected => 4,
            ClientState::Error => 5,
        };
        const CLIENT_CONNECTINGALL: i32 = 6;
        if required_state != CLIENT_CONNECTINGALL && state != required_state {
            self.pending.push((op, data));
        } else {
            self.outbox.push((op, data));
        }
    }

    /// SendAllPackets: the held packets, in order.
    pub fn send_all_packets(&mut self) {
        let p = std::mem::take(&mut self.pending);
        self.outbox.extend(p);
    }

    /// Client::Message: OP_SpecialMesg with SpeakMode::Raw (message cut at 4095 bytes).
    pub fn message(&mut self, typ: u32, msg: &str) {
        let mut m = eq_db_repos::latin1_encode(msg);
        m.truncate(4095);
        self.queue(OP_SpecialMesg, special_mesg(typ, &m));
    }

    /// Client::Kick
    pub fn kick(&mut self, reason: &str) {
        self.client_state = ClientState::Kicked;
        crate::log!(
            ClientLogin,
            "Client [{}] kicked, reason [{reason}]",
            String::from_utf8_lossy(&self.name)
        );
    }

    /// Client::WorldKick: OP_GMKick then Kick.
    pub fn world_kick(&mut self) {
        let mut k: GMKick_Struct = pod::zeroed();
        strcpy(&mut k.name, &self.name);
        self.queue(OP_GMKick, pod::to_vec(&k));
        self.kick("World kick issued");
    }

    /// Client::Disconnect: close the stream; Process sees it next tick.
    pub fn disconnect(&mut self) {
        self.close_stream = true;
        self.client_state = ClientState::Disconnected;
    }

    /// FillSpawnStruct (Mob::FillSpawnStruct then Client::FillSpawnStruct).
    pub fn fill_spawn_struct(&self, for_self: bool) -> NewSpawn_Struct {
        let mut ns: NewSpawn_Struct = pod::zeroed();
        let s = &mut ns.spawn;
        strcpy(&mut s.name, &self.name);
        strn0cpy(&mut s.lastName, &self.lastname);
        s.set_heading(float_to_eq12(self.position[3]));
        s.set_x(float_to_eq19(self.position[0]));
        s.set_y(float_to_eq19(self.position[1]));
        s.set_z(float_to_eq19(self.position[2]));
        s.spawnId = self.id as u32;
        // GetHPRatio
        s.curHp = if self.max_hp == 0 {
            0
        } else {
            (self.combat_hp() as f32 / self.max_hp as f32 * 100.0) as u8
        };
        s.max_hp = 100;
        s.race = self.race as u32;
        s.runspeed = if !self.gmspeed { self.runspeed } else { 3.125 };
        s.walkspeed = self.walkspeed;
        s.class_ = self.class_;
        s.gender = self.gender;
        s.level = self.level;
        s.PlayerState = self.player_state;
        s.deity = self.deity as u16;
        s.set_animation(0);
        s.findable = 0;
        s.npc_tint_id = 0;
        s.light = self.items.inv.find_brightest_light_type();
        s.showhelm = (self.pp.showhelm != 0) as u8;
        s.invis = u8::from(self.invisible != 0 || self.combat.hidden);
        s.IsMercenary = 0;
        s.targetable_with_hotkey = 1;
        s.untargetable = 1;
        s.petOwnerId = 0;
        s.haircolor = self.pp.haircolor;
        s.beardcolor = self.pp.beardcolor;
        s.eyecolor1 = self.pp.eyecolor1;
        s.eyecolor2 = self.pp.eyecolor2;
        s.hairstyle = self.pp.hairstyle;
        s.face = self.pp.face;
        s.beard = self.pp.beard;
        // GetAppearanceValue(_appearance); a feign the client has not yet lain down for is lying too
        s.StandState = if self.combat.feigned && self.combat.appearance == crate::npc::EA_STANDING {
            crate::npc::appearance_value(crate::npc::EA_DEAD) as u8
        } else {
            crate::npc::appearance_value(self.combat.appearance) as u8
        };
        s.drakkin_heritage = self.pp.drakkin_heritage;
        s.drakkin_tattoo = self.pp.drakkin_tattoo;
        s.drakkin_details = self.pp.drakkin_details;
        s.set_to_0xFF = [0xFF; 8];
        s.mount_color = self.texture; // equip_chest2
        if !self.is_in_a_guild() {
            s.guildrank = 0xFF;
            s.guild_show = 0;
        } else {
            // BaseGuildManager::GetDisplayedRank: the rank as it is
            s.guildrank = self.guildrank;
            s.guild_show = if self.guild_show { 1 } else { 0 };
        }
        s.bodytype = 1; // BodyType::Humanoid
        s.flymode = 0;
        // Client::FillSpawnStruct
        s.afk = self.is_afk as u8;
        s.lfg = self.lfg as u8;
        s.anon = self.pp.anon;
        s.gm = self.get_gm() as u8;
        s.guildID = self.guild_id;
        s.trader = self.bazaar.trader as u8;
        s.buyer = self.buyer.active as u8;
        s.show_name = 1;
        strcpy(&mut s.title, &pod::cstr(&self.pp.title));
        strcpy(&mut s.suffix, &pod::cstr(&self.pp.suffix));
        s.NPC = if for_self { 10 } else { 0 };
        s.is_pet = 0;
        s.size = 0.0;
        self.fill_equipment(&mut ns.spawn);
        self.fill_texture(&mut ns.spawn);
        ns
    }

    /// The rest of Mob::FillSpawnStruct (mob.cpp): another race shows no worn armor, and a texture an
    /// illusion left on the mob covers slots head to feet. Upstream quirk: a fade leaves texture 0 and
    /// helmtexture 0xFF, so later spawn packets show the player without armor.
    fn fill_texture(&self, s: &mut Spawn_Struct) {
        let head = s.equipment.Slot[0].HerosForgeModel;
        s.helm = if self.helmtexture != 0xFF && head == 0 {
            self.helmtexture
        } else {
            0
        };
        let player = crate::npc::is_player_race(self.race);
        for m in 0..7 {
            if !player {
                s.equipment.Slot[m] = pod::zeroed();
                s.equipment_tint.Slot[m].Color = 0;
            }
            if self.texture != 0xFF {
                s.equipment.Slot[m].Material = u32::from(match m {
                    0 if self.helmtexture != self.texture => self.helmtexture,
                    _ => self.texture,
                });
            }
        }
    }

    /// Mob::FillSpawnStruct's equipment loop for a client: what the worn items look like
    /// (GetEquipmentMaterial, IsEliteMaterialItem, GetHerosForgeModel, GetEquipmentColor).
    /// An ornamentation augment's weapon model and hero's forge model come first (GetOrnamentationAugment).
    /// A texture the mob was given (Mob::GetTextureProfileMaterial) wins over the item's.
    pub(crate) fn fill_equipment(&self, s: &mut Spawn_Struct) {
        use crate::inventory_profile::InventoryProfile;
        for m in 0..9usize {
            let inst = self
                .items
                .inv
                .get(InventoryProfile::calc_slot_from_material(m as u8));
            let tint = self.pp.item_tint.Slot[m].Color;
            // Mob::GetEquipmentMaterial: a texture the mob was given (its texture profile) comes first
            let profile = self.mob.texture_profile[m];
            let Some(inst) = inst else {
                s.equipment_tint.Slot[m].Color = tint;
                s.equipment.Slot[m].Material = profile;
                continue;
            };
            let item = &inst.item;
            let aug = inst.ornamentation_augment();
            let material = if m >= 7 {
                // the weapon models: the ornamentation augment's IDFile number, else the instance's
                // ornamentation IDFile, else the item's IDFile number
                let file_number = |f: &[i8]| {
                    let file = pod::cstr(f);
                    let numeric = file.len() > 2 && file[2..].iter().all(u8::is_ascii_digit);
                    if numeric {
                        std::str::from_utf8(&file[2..])
                            .ok()
                            .and_then(|n| n.parse().ok())
                            .unwrap_or(0)
                    } else {
                        0
                    }
                };
                match aug.map_or(inst.ornament_idfile, |a| file_number(&a.item.IDFile)) {
                    0 => file_number(&item.IDFile),
                    o => o,
                }
            } else {
                u32::from(item.Material)
            };
            let ornament = match aug {
                Some(a) if m <= 7 => a.item.HerosForgeModel,
                _ => inst.ornament_hero_model(m as i32),
            };
            let mut hero = match ornament {
                0 if m <= 7 => item.HerosForgeModel,
                h => h,
            };
            if (1..=999).contains(&hero) {
                hero = hero * 100 + m as u32;
            }
            let slot = &mut s.equipment.Slot[m];
            slot.Material = if profile != 0 { profile } else { material };
            slot.EliteModel = item.EliteMaterial;
            slot.HerosForgeModel = hero;
            // Mob::GetEquipmentColor: the profile tint, else the item's color
            s.equipment_tint.Slot[m].Color = if tint != 0 { tint } else { item.Color };
        }
    }

    /// Mob::MakeSpawnUpdate
    pub fn make_spawn_update(&self) -> PlayerPositionUpdateServer_Struct {
        let mut u: PlayerPositionUpdateServer_Struct = pod::zeroed();
        u.spawn_id = self.id;
        u.set_x_pos(float_to_eq19(self.position[0]));
        u.set_y_pos(float_to_eq19(self.position[1]));
        u.set_z_pos(float_to_eq19(self.position[2]));
        u.set_delta_x(float_to_eq13(self.delta[0]));
        u.set_delta_y(float_to_eq13(self.delta[1]));
        u.set_delta_z(float_to_eq13(self.delta[2]));
        u.set_heading(float_to_eq12(self.position[3]));
        u.set_animation(self.animation);
        u.set_delta_heading(float_to_eq10(self.delta[3]));
        u
    }

    /// The fields UpdateWho sends (ServerClientList_Struct).
    pub fn who_struct(
        &self,
        remove: u8,
        zone_id: u32,
        instance_id: u32,
    ) -> ServerClientList_Struct {
        let mut s: ServerClientList_Struct = pod::zeroed();
        s.remove = remove;
        s.wid = self.wid;
        s.IP = self.ip;
        s.charid = self.character_id;
        strcpy(&mut s.name, &self.name);
        s.gm = self.get_gm() as u8;
        s.Admin = self.admin;
        s.AccountID = self.account_id;
        strcpy(&mut s.AccountName, &self.account_name);
        s.LSAccountID = self.lsaccountid;
        strn0cpy(&mut s.lskey, &self.lskey);
        s.zone = zone_id;
        s.instance_id = instance_id as u16;
        s.race = self.race;
        s.class_ = self.class_;
        s.level = self.level;
        s.anon = match self.pp.anon {
            0 => 0,
            1 => 1,
            _ => 2,
        };
        s.ClientVersion = CLIENT_VERSION_ROF2;
        s.tellsoff = self.tellsoff as u8;
        s.guild_id = self.guild_id;
        s.guild_rank = self.guildrank as u32;
        s.guild_tribute_opt_in = self.guild_tribute_opt_in as u8;
        s.LFG = self.lfg as u8;
        s.LFGFromLevel = self.lfg_from_level;
        s.LFGToLevel = self.lfg_to_level;
        s.LFGMatchFilter = self.lfg_match_filter;
        let n = self.lfg_comments.len().min(63);
        for (i, b) in self.lfg_comments[..n].iter().enumerate() {
            s.LFGComments[i] = *b as i8;
        }
        s
    }
}

/// GUILD_NONE
pub const GUILD_NONE: u32 = 0xFFFF_FFFF;

/// The OP_SpecialMesg body of Client::Message (SpeakMode::Raw, Journal::Mode::None, language 0).
pub fn special_mesg(typ: u32, msg: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8, 0, 0];
    b.extend(typ.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.push(0); // sender name ""
    b.extend([0u8; 12]); // location
    b.extend_from_slice(msg);
    b.push(0);
    b
}

/// FloatToEQ19: (int)(d * 8)
pub fn float_to_eq19(d: f32) -> i32 {
    (d * 8.0) as i32
}

/// FloatToEQ13: (int)(d * 64)
pub fn float_to_eq13(d: f32) -> i32 {
    (d * 64.0) as i32
}

/// FloatToEQ12: (int)((d + 2048) * 4) % 2048
pub fn float_to_eq12(d: f32) -> i32 {
    ((d + 2048.0) * 4.0) as i32 % 2048
}

/// FloatToEQ10: (int)(d * 20)
pub fn float_to_eq10(d: f32) -> i32 {
    (d * 20.0) as i32
}

/// EQ12toFloat: d / 4
pub fn eq12_to_float(d: i32) -> f32 {
    d as f32 / 4.0
}

/// EQ10toFloat: d / 20
pub fn eq10_to_float(d: i32) -> f32 {
    d as f32 / 20.0
}

impl std::ops::Deref for Client {
    type Target = crate::mob::MobState;
    fn deref(&self) -> &Self::Target {
        &self.mob
    }
}

impl std::ops::DerefMut for Client {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.mob
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_conversions_match_misc_functions_cpp() {
        assert_eq!(float_to_eq19(12.5), 100);
        assert_eq!(float_to_eq19(-1.0), -8);
        assert_eq!(float_to_eq12(0.0), 0);
        assert_eq!(float_to_eq12(128.0), 512);
        assert_eq!(float_to_eq12(-1.0), 2044);
        assert_eq!(float_to_eq13(0.5), 32);
        assert_eq!(float_to_eq10(1.0), 20);
        assert_eq!(eq12_to_float(512), 128.0);
    }

    #[test]
    fn special_mesg_layout() {
        // SerializeBuffer: i8 speak mode, i8 journal mode, i8 language, u32 type, u32 target,
        // string sender, 3 x i32 location, string message
        let b = special_mesg(15, b"hi");
        let mut want = vec![0u8, 0, 0];
        want.extend(15u32.to_le_bytes());
        want.extend([0u8; 4 + 1 + 12]);
        want.extend(b"hi\0");
        assert_eq!(b, want);
    }
}
