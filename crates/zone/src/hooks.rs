//! Extension points for a server fork (PLAN §5.6, Z1-Z9). Every default method is the upstream
//! behaviour, so [`Vanilla`] is plain EQEmu `zone.exe`. NPC spawning has its own trait
//! ([`crate::npc_hooks::NpcHooks`]).
//!
//! The hook is shared by every client; state that belongs to one client lives inside the hook,
//! keyed by the client id (the entity id), and is dropped in [`ZoneHooks::client_dropped`]. Hooks
//! that need the whole [`Server`] take it by reference and are called through a clone of
//! `Server::hooks`.

use std::future::Future;
use std::pin::Pin;

use eq_rof2::EmuOp;

use crate::Server;
use crate::rules::Rules;
use crate::structs::emu::PlayerProfile_Struct;
use crate::transfer_check::Transfer;
use eq_rof2::structs::emu::AA_Array;

pub type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The bit of a class in a class mask (`1 << class`, `ZoneHooks::class_mask`): none for a class id of 32 and
/// above, which no mask holds. A shift by it panics in debug and wraps to a player class's bit in release
/// (34, `MonkGM`, to the Cleric's).
pub(crate) fn class_mask_bit(class: u8) -> u32 {
    1u32.checked_shl(class.into()).unwrap_or(0)
}

#[allow(unused_variables)]
pub trait ZoneHooks: Send + Sync {
    /// A player to player trade completed (`Client::PlayerTradeEventLog`: what both sides gave).
    /// Stock: nothing; the TRADE player event is recorded by `pe_trade` before the hook.
    fn player_trade(&self, z: &Server, trade: &crate::trade_pc::PlayerTradeLog) {}

    /// Z1: a packet of a connected client, before the stock dispatch; true = handled
    fn client_packet<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        op: EmuOp,
        d: &'a [u8],
    ) -> Fut<'a, bool> {
        Box::pin(async { false })
    }

    /// Z2: right after LoadCharacterData (OP_ZoneEntry), before the profile is finished
    fn character_loaded<'a>(
        &'a self,
        z: &'a Server,
        client: u16,
        char_id: u32,
        pp: &'a mut PlayerProfile_Struct,
    ) -> Fut<'a, ()> {
        Box::pin(async {})
    }

    /// The classes a character can use abilities of, as `1 << class` bits (a stock character is
    /// its one class). Called after `character_loaded`; the AA rank checks use it.
    fn class_mask(&self, client: u16, class: u8) -> u32 {
        class_mask_bit(class)
    }

    /// Skills a fork adds past the stock ids 0..=`HIGHEST_SKILL` (the profile has `MAX_PP_SKILL` slots), as
    /// (id, name). They are stored, trained, listed by the GM commands and sent like stock skills; the
    /// per-skill bonus arrays stay stock-sized, so a bonus never targets one. Skill caps stop at
    /// `HIGHEST_SKILL + 1`, as upstream's `GetSkillCap` does (skill_caps.cpp:51): an extra skill with an id
    /// above that has no cap from `CombatData::cap`. Stock: none.
    fn extra_skills(&self) -> &'static [(u8, &'static str)] {
        &[]
    }

    /// The skill whose value a client's shot with `range_item` in the range slot uses (to-hit, skill-up
    /// and cap) in place of Archery's; damage, crits and every per-skill bonus stay Archery's. Stock: None.
    fn ranged_skill(&self, z: &Server, client: u16, range_item: u32) -> Option<usize> {
        None
    }

    /// Whether the usable AA ranks past the emu profile's array go into the RoF2 profile's extra
    /// entries (`extra_aa`); stock sends zeros there.
    fn send_extra_aa(&self) -> bool {
        false
    }

    /// Z3: OP_PlayerProfile is about to be queued. `extra_aa` is the RoF2 AA list past the
    /// emu struct's `MAX_PP_AA_ARRAY` entries (eq-rof2 `Context::extra_aa`); stock sends zeros
    fn before_profile_send<'a>(
        &'a self,
        z: &'a Server,
        client: u16,
        pp: &'a mut PlayerProfile_Struct,
        extra_aa: &'a mut Vec<AA_Array>,
    ) -> Fut<'a, ()> {
        Box::pin(async {})
    }

    /// Z4: Client::CompleteConnect starts
    fn complete_connect<'a>(&'a self, z: &'a mut Server, client: u16) -> Fut<'a, ()> {
        Box::pin(async {})
    }
    /// Z4: the client's 6 second tic (Client::Process `tic_timer`), after the stock autosave
    fn client_tick<'a>(&'a self, z: &'a mut Server, client: u16) -> Fut<'a, ()> {
        Box::pin(async {})
    }
    /// The client was sent its own HP (`vitals::STATS_HP`) and/or mana and endurance
    /// (`STATS_MANA_END`) since the last frame (Mob::SendHPUpdate, Client::SendManaUpdate); stock: nothing
    fn self_stats_sent(&self, z: &mut Server, client: u16, mask: u8) {}
    /// Client::AddEXP(ExpSource::Kill, exp, conlevel): a solo or group kill paid the client experience
    /// (a raid kill does not come here, a gray con never does); `consider` is the con level it was paid
    /// at and `xp_rate` the client's XPRate (100 + its XPRateMod bonus). Stock: nothing
    fn kill_exp<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        consider: u8,
        xp_rate: i32,
    ) -> Fut<'a, ()> {
        Box::pin(async {})
    }
    /// Client::AddEXP(ExpSource::Kill) for a solo, group or raid kill (`consider`: the con level it is
    /// paid at): how a fork changes this client's experience for it. Stock: nothing.
    fn kill_exp_mods(&self, z: &Server, client: u16, consider: u8) -> KillExpMods {
        KillExpMods::default()
    }
    /// Z4: the client is gone (`~Client`)
    fn client_dropped<'a>(&'a self, z: &'a mut Server, client: u16) -> Fut<'a, ()> {
        Box::pin(async {})
    }

    /// Tracking skill every class of the client has on top of its Tracking skill (a server may grant extra tracking, e.g. from an
    /// AA); a class that does not track tracks with it alone. Stock: 0.
    fn tracking_base_skill(&self, z: &Server, client: u16) -> i32 {
        0
    }

    /// Z5: Handle_OP_Camp. `Some(ms)` starts the camp timer with that delay before the GM
    /// fast-camp rule is looked at; `None` = stock (GM rule, else 29000 ms)
    fn camp_delay_ms(&self, z: &Server, client: u16) -> Option<u32> {
        None
    }

    /// Z6: the instance version ZoneStore::GetZone / GetZoneWithFallback look up
    fn zone_version(&self, rules: &Rules, zone_id: u32, version: i32) -> i32 {
        version
    }

    /// Zone::LoadGroundSpawns, per `ground_spawns` row read for the zone booting or reloading as
    /// `instance_id`; false = the row is not spawned
    fn load_ground_spawn(&self, instance_id: u32, row_id: u32) -> bool {
        true
    }

    /// Z7: Client::OnDisconnect(hard) calls LeaveGroup()
    fn leave_group_on_disconnect(&self) -> bool {
        true
    }

    /// Z8: Zone::Shutdown, before the stock save and kick of every client
    fn shutdown<'a>(&'a self, z: &'a mut Server) -> Fut<'a, ()> {
        Box::pin(async {})
    }

    /// Client::ActivateAlternateAdvancementAbility: true casts this AA's spell (`rank_spell`) at once
    /// like a bard's instant AA (DoCastingChecksOnCaster + SpellFinished: no cast bar, cast time 0,
    /// even while casting); stock only does that for a bard's 0 cast time AA while casting
    fn aa_instant_cast(&self, z: &Server, client: u16, rank_spell: u16) -> bool {
        false
    }

    /// Mob::HateSummon: seconds a client is immune to another NPC summon after one pulled it (the
    /// C++ `Combat:SummonImmunitySeconds`); stock 0 = no immunity window
    fn summon_immunity_seconds(&self, z: &Server) -> u32 {
        0
    }

    /// Percent of extra experience (and AA experience) a kill pays this client on top of the
    /// stock amount, as Client::SetEXP adds a bonus once the gain is known; stock pays none
    fn exp_bonus_percent(&self, z: &Server, client: u16) -> u32 {
        0
    }

    /// The AA timer slot of each of `abilities` (the abilities with a recast that the AA table lists to this client as
    /// usable by every class: those of all classes, and with a class mask those of its classes) for this
    /// client, as the AA table tells the client; stock uses each rank's `spell_type` (an empty map). Called
    /// when the AA table is sent; the zone keeps the map for activation, resets and the table.
    fn aa_timer_slots(
        &self,
        z: &Server,
        client: u16,
        abilities: &[i32],
    ) -> std::collections::HashMap<i32, i32> {
        std::collections::HashMap::new()
    }

    /// Client::ActivateAlternateAdvancementAbility, after the client is known to own the AA and
    /// before its cooldown: true means the fork handled the activation itself (the stock cast does
    /// not run). `timer_type` is the rank's `spell_type` (the AA timer is `AA_START + timer_type`),
    /// `recast` its recast time in seconds.
    fn aa_activate<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        ability_id: u32,
        timer_type: u32,
        recast: i32,
    ) -> Fut<'a, bool> {
        Box::pin(async { false })
    }

    /// Mob::TryWeaponProc for a client's swing, when neither the weapon nor its augments procced:
    /// a fork may roll one more proc (`proc_chance` is the chance the weapon was rolled against,
    /// `hand` the inventory slot of the attack, `level` the client's level; see
    /// `Server::proc_roll` and `Server::exec_weapon_proc`).
    fn weapon_proc<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        target: u16,
        hand: u16,
        proc_chance: f32,
        level: i32,
    ) -> Fut<'a, ()> {
        Box::pin(async {})
    }

    /// A group or raid invite from `client` to `other` (client entity ids): `Some(message)` refuses
    /// it (the message goes out in red to the inviter, and to the invitee of a group invite).
    fn can_group_with(&self, z: &Server, client: u16, other: u16) -> Option<&'static str> {
        None
    }

    /// OP_LootRequest for a corpse the client may otherwise open: `Some(message)` refuses it (red
    /// message, then the loot request error packet).
    fn can_loot_corpse(&self, z: &Server, client: u16, corpse: u16) -> Option<&'static str> {
        None
    }

    /// OP_LootRequest, like `can_loot_corpse` but with the zone state and the database at hand (a fork
    /// looks at who owns the corpse or who had loot rights): `Some(message)` refuses the request.
    fn corpse_loot_check<'a>(
        &'a self,
        z: &'a Server,
        client: u16,
        corpse: u16,
    ) -> Fut<'a, Option<String>> {
        Box::pin(async { None })
    }

    /// NPC::Death after the corpse and its loot list exist: `killer` is the client entity id that
    /// got the kill (None for a non-client kill). A fork may change the loot list here.
    fn npc_corpse_created<'a>(
        &'a self,
        z: &'a mut Server,
        corpse: u16,
        killer: Option<u16>,
    ) -> Fut<'a, ()> {
        Box::pin(async {})
    }

    /// Extra Lua for the quest engine: registered on every fresh Lua state (see
    /// `eq_quest_lua::LuaExtension`); stock has none
    fn lua_extension(&self) -> Option<eq_quest_lua::LuaExtension> {
        None
    }

    /// Whether Lua's NPC, bot and merc scripts hear `event_aggro`, `event_attack` and `event_npc_slay` under those names,
    /// as the Perl parser calls them (a server whose scripts were converted from Perl). Vanilla (false) is
    /// `LuaParser::ConvertLuaEvent`: the first two run nothing and an NPC's kill runs `event_slay`
    fn lua_own_event_names(&self) -> bool {
        false
    }

    /// A `HostAction::Custom` a `lua_extension` function queued, applied with the other actions of
    /// the event
    fn quest_custom_action<'a>(
        &'a self,
        z: &'a mut Server,
        name: &'a str,
        id: u32,
        args: &'a [String],
    ) -> Fut<'a, ()> {
        Box::pin(async {})
    }

    /// Client::Death after the death packet went out and before the experience loss and the
    /// corpse: `client` is the entity id of the player that died, `killer` the entity id of whatever
    /// dealt the killing blow (a pet is reported as itself; `None` when nothing is known).
    /// Returning true means the fork took the death over: no experience loss, no buff fade, no
    /// corpse and no respawn follow (it may kick the client; see `DbWriter::lock_character`).
    fn client_died<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        killer: Option<u16>,
    ) -> Fut<'a, bool> {
        Box::pin(async { false })
    }

    /// Items or currency are about to move between characters or accounts (`Transfer`): `Some(reason)`
    /// refuses it (the reason goes out in red to `client`, unless the call site is silent). `other` is
    /// the other character's id when there is one (a parcel's recipient or sender, a trader).
    fn transfer_check<'a>(
        &'a self,
        z: &'a Server,
        client: u16,
        what: Transfer,
        other: Option<u32>,
    ) -> Fut<'a, Option<String>> {
        Box::pin(async { None })
    }

    /// Object::HandleAutoCombine: the bags are short of `short` (item id, how many); returns how many of
    /// each a fork can supply from somewhere else (same order, at most the shortfall). Nothing is taken
    /// yet: the combine first checks that everything is there. Stock supplies nothing.
    fn tradeskill_supply<'a>(
        &'a self,
        z: &'a Server,
        client: u16,
        short: &'a [(u32, u32)],
    ) -> Fut<'a, Vec<u32>> {
        Box::pin(async { vec![] })
    }

    /// Object::HandleAutoCombine, once every component is covered: take what `tradeskill_supply`
    /// promised (`taken`: item id, how many). false = the combine fails before anything leaves the bags
    /// (the fork tells the player why).
    fn tradeskill_take_supply<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        taken: &'a [(u32, u32)],
    ) -> Fut<'a, bool> {
        Box::pin(async { true })
    }

    /// Z9: a servertalk message from world, before the stock HandleMessage; true = handled
    fn world_message(&self, z: &mut Server, op: u16, d: &[u8]) -> bool {
        false
    }

    /// The pets that go with `owner` on a move inside the zone (ProcessMovePC); stock: `GetPet()`
    fn pets_moved_with(&self, z: &Server, owner: u16) -> Vec<u16> {
        z.pet_of(owner).into_iter().collect()
    }
}

/// A fork's change to one client's experience for a kill ([`ZoneHooks::kill_exp_mods`])
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KillExpMods {
    /// Times this kill's experience gain (kept within `Character:ExperiencePercentCapPerKill` of the
    /// level) and AA experience gain, before the AA cap and the modern AA scaling; 1 = stock
    pub multiplier: f64,
    /// Replaces the stock AA cap (`AA:MaxAAEXPPerKill`, after the modern AA scaling) with this one,
    /// applied before the scaling and raised by `multiplier` too; a negative cap caps nothing
    pub aa_cap: Option<i64>,
}

impl Default for KillExpMods {
    fn default() -> Self {
        Self {
            multiplier: 1.0,
            aa_cap: None,
        }
    }
}

/// Upstream EQEmu.
pub struct Vanilla;

impl ZoneHooks for Vanilla {}
