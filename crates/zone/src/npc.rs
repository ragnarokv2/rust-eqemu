//! NPC (zone/npc.cpp, the Mob parts of zone/mob.cpp and zone/mob_appearance.cpp): an NPC built
//! from its NPCType at a spawn point, its spawn packet (Mob/NPC::FillSpawnStruct,
//! CreateSpawnPacket), the name rules (EntityList::RemoveNumbers/MakeNameUnique) and the race
//! tables movement reads (GetZOffset, GetRaceGenderDefaultHeight).

use std::sync::Arc;

use crate::client::{float_to_eq12, float_to_eq19};
use crate::mob::MobState;
use crate::movement::{Movement, Waypoints};
use crate::npc_types::NpcType;
use crate::pod::{self, strcpy, strn0cpy};
use crate::race_heights::{FEMALE_HEIGHT, MALE_HEIGHT};
use crate::structs::emu::NewSpawn_Struct;
use crate::timer::Timer;

/// EmuAppearance
pub const EA_STANDING: u8 = 0;
pub const EA_SITTING: u8 = 1;
pub const EA_CROUCHING: u8 = 2;
pub const EA_DEAD: u8 = 3;
pub const EA_LOOTING: u8 = 4;

/// GravityBehavior
pub const GRAVITY_GROUND: i8 = 0;
pub const GRAVITY_FLYING: i8 = 1;
pub const GRAVITY_WATER: i8 = 3;
pub const GRAVITY_FLOATING: i8 = 4;

/// AppearanceType::Animation
pub const APPEARANCE_ANIMATION: u16 = 14;

/// Mob::GetAppearanceValue: the Animation value of an EmuAppearance.
pub fn appearance_value(a: u8) -> u32 {
    match a {
        1 => 110, // Sitting
        2 => 111, // Crouching
        3 => 115, // Lying
        4 => 105, // Looting
        _ => 100, // Standing
    }
}

/// IsPlayerRace (common/races.cpp)
pub fn is_player_race(r: u16) -> bool {
    (1..=12).contains(&r) || r == 128 || r == 130 || r == 330 || r == 522
}

/// GetRaceGenderDefaultHeight
pub fn race_gender_default_height(race: i32, gender: i32) -> f32 {
    if race < 0 || race as usize >= MALE_HEIGHT.len() {
        return 6.0;
    }
    if gender == 1 {
        return FEMALE_HEIGHT[race as usize];
    }
    MALE_HEIGHT[race as usize]
}

/// Mob::IsBoat
pub fn is_boat_race(r: u16) -> bool {
    matches!(r, 72 | 73 | 114 | 404 | 550 | 551 | 552 | 533)
}

/// The per-model offset of Mob::GetZOffset (times 0.2 * size there).
pub fn z_offset_factor(model: u16) -> f32 {
    match model {
        436 => 0.577,
        430 => 0.5,
        432 => 1.9,
        435 => 0.93,
        450 => 0.938,
        479 => 0.8,
        451 => 0.816,
        437 => 0.527,
        439 => 1.536,
        415 => 1.0,
        438 | 452 => 0.776,
        441 => 0.816,
        440 => 0.938,
        46 | 468 | 459 => 1.0,
        462 => 1.5,
        530 => 1.2,
        549 | 548 => 0.5,
        547 => 0.5,
        604 => 1.2,
        653 => 5.9,
        658 => 4.0,
        323 | 663 => 5.0,
        147 | 664 => 4.0,
        49 | 703 => 9.0,
        668 => 5.0,
        158 | 669 => 7.0,
        187 | 90 | 190 => 0.5,
        183 => 0.6,
        14 => 1.2,
        8 => 0.7,
        216 => 1.4,
        175 | 63 => 1.75,
        66 => 1.0,
        687 | 686 => 2.0,
        _ => 3.125,
    }
}

/// EntityList::RemoveNumbers: the name without its digits (at most 63 bytes kept).
pub fn remove_numbers(name: &[u8]) -> Vec<u8> {
    let mut v: Vec<u8> = name
        .iter()
        .take(64)
        .copied()
        .filter(|c| !c.is_ascii_digit())
        .collect();
    v.truncate(63);
    v
}

/// Seperator::IsNumber
fn sep_is_number(s: &[u8]) -> bool {
    if s.is_empty() {
        return false;
    }
    let mut seen_dec = false;
    for (i, &c) in s.iter().enumerate() {
        if !c.is_ascii_digit() {
            if c == b'.' && !seen_dec {
                seen_dec = true;
            } else if i == 0 && (c == b'-' || c == b'+') && s.len() > 1 {
            } else {
                return false;
            }
        }
    }
    true
}

/// EntityList::MakeNameUnique: `name` + the first free 3-digit suffix among the mobs whose
/// names start with it (case-insensitive). `names` are every mob's name in the zone.
/// Fixed vs C++: a suffix outside 0..299 is ignored (the C++ indexes `used[300]` with it).
pub fn make_name_unique<'a>(name: &[u8], names: impl Iterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut name = name.to_vec();
    name.truncate(61);
    let mut used = [false; 300];
    let len = name.len();
    for n in names {
        if n.len() >= len && n[..len].eq_ignore_ascii_case(&name) && sep_is_number(&n[len..]) {
            let v = crate::strings::to_int(&String::from_utf8_lossy(&n[len..]));
            if (0..300).contains(&v) {
                used[v as usize] = true;
            }
        }
    }
    match used.iter().position(|u| !u) {
        Some(i) => {
            name.extend(format!("{i:03}").bytes());
            name.truncate(63);
            name
        }
        // all 300 taken: the C++ prefixes '!' and tries again; the caller retries the same way
        None => {
            let mut v = b"!".to_vec();
            v.extend_from_slice(&name);
            v
        }
    }
}

/// Parsed npc_types.special_abilities: only what the spawn packet needs here
/// (SpecialAbility::DestructibleObject = 34; ProcessSpecialAbilities, last entry wins).
pub fn destructible_from_special_abilities(s: &str) -> bool {
    let mut d = false;
    for e in s.split('^') {
        let sub: Vec<&str> = e.split(',').collect();
        if sub.len() >= 2 && crate::strings::is_number(sub[0]) && crate::strings::is_number(sub[1])
        {
            let id = crate::strings::to_int(sub[0]);
            if id == 34 {
                d = crate::strings::to_int(sub[1]) != 0;
            }
        }
    }
    d
}

/// what NPC::GetRoamboxMaxX, NPC::GetRoamboxMaxY, NPC::GetRoamboxMinX, NPC::GetRoamboxMinY, NPC::GetRoamboxDistance, NPC::GetRoamboxDestinationX, NPC::GetRoamboxDestinationY, NPC::GetRoamboxDestinationZ, NPC::GetRoamboxDelay and NPC::GetRoamboxMinDelay return
/// m_roambox
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Roambox {
    pub max_x: f32,
    pub max_y: f32,
    pub min_x: f32,
    pub min_y: f32,
    pub distance: f32,
    pub dest_x: f32,
    pub dest_y: f32,
    pub dest_z: f32,
    pub delay: u32,
    pub min_delay: u32,
}

pub struct Npc {
    /// what every mob has (mob.rs); `Deref` keeps `c.position` and friends working
    pub mob: crate::mob::MobState,
    pub npc_type: Arc<NpcType>,
    /// `EntityList::MobProcess` leaves its `Process()` out this pass (an idle zone): set by `Server::update_sleepers`
    pub asleep: bool,
    /// m_SpawnPoint
    pub spawn_point: [f32; 4],
    /// m_GuardPoint
    pub guard_point: [f32; 4],
    /// `NPC::taunting` (`SetTaunting`)
    pub taunting: bool,
    /// `NPC::SpellFocusDMG` / `SpellFocusHeal` (`SetSpellFocusDMG`): a percent added to the NPC's spell damage / heals
    pub spell_focus: (i32, i32),
    /// the swarm owner link of a temporary pet (pet_kinds.rs)
    pub swarm: Option<crate::pet_kinds::SwarmInfo>,
    /// `Mob::pet_targetlock_id` of a swarm pet that was locked to its target (`Spells:SwarmPetTargetLock`): 0 for none
    pub swarm_target_lock: u16,
    /// a locked swarm pet has had its locked target as its own (so losing it is `SetTarget(nullptr)`, not never having had one)
    pub swarm_lock_engaged: bool,
    /// `Mob::IsHorse`: a rider's mount (horse.rs): never attackable, kept by a zone depop
    pub is_horse: bool,
    /// `NPC::tic_timer` (6 s) and `hp_regen_per_second_timer` (1 s): the hit point regeneration
    pub regen_tic: crate::timer::Timer,
    /// `Mob::last_hp_percent`: the integer percentage the last `SendHPUpdate` sent (0 before the first)
    pub last_hp_percent: i32,
    /// `NPC::taunt_timer` (`TauntReuseTime`): how often a taunting pet taunts
    pub pet_taunt: crate::timer::Timer,
    /// `itembonuses` of what the NPC wears (`NPC::CalcBonuses`), refreshed when `item_key` changes
    pub item_bonuses: Option<Box<eq_formulas::StatBonuses>>,
    pub item_key: u64,
    pub regen_sec: crate::timer::Timer,
    /// the aura state of an `Aura` mob (aura.rs)
    pub aura: Option<Box<crate::aura::AuraState>>,
    /// m_GuardPointSaved (SaveGuardSpotCharm)
    pub guard_point_charm: [f32; 4],
    /// the type as the NPC was made from it: the `default_*` stats and special abilities (`default_ac`,
    /// `default_special_abilities` ...) that `NPC::ModifyStatsOnCharm` puts back when a charm ends. The C++ captures
    /// them in the constructor, so a change made to the NPC afterwards does not come back.
    pub spawn_type: Arc<NpcType>,
    pub base_runspeed: i32,
    pub base_walkspeed: i32,
    pub texture: u8,
    pub helmtexture: u8,
    pub armtexture: u8,
    pub bracertexture: u8,
    pub handtexture: u8,
    pub legtexture: u8,
    pub feettexture: u8,
    pub multitexture: bool,
    pub herosforgemodel: u32,
    /// read where upstream calls NPC::GetMeleeTexture1 and NPC::GetMeleeTexture2
    pub d_melee_texture1: u32,
    pub d_melee_texture2: u32,
    /// `NPC::ModifyStatsOnCharm`'s (base_damage, min_damage) of a charm whose min damage is above its max: the
    /// C++ does not swap them there as the constructor does (None: derived from the type's min and max)
    pub charm_damage: Option<(i64, i64)>,
    pub armor_tint: [u32; 9],
    pub light: u8,
    /// m_Light.Type[LightEquipment] (NPC::UpdateEquipmentLight)
    pub equipment_light: u8,
    pub use_model: u16,
    pub findable: bool,
    pub targetable: bool,
    /// `Mob::invulnerable` (a script's `SetInvul`): the NPC takes no damage
    pub invulnerable: bool,
    /// a multi-quest NPC's kept hand-in items (item id, charges), dropped with its loot on death
    pub multiquest_items: Option<Box<[(u32, i32)]>>,
    /// `NPC::npc_aggro` (the type's flag; a script's `SetNPCAggro` changes it): the NPC scans for NPCs to fight
    pub npc_aggro: bool,
    /// `NPC::merchant_open` (`MerchantOpenShop` / `MerchantCloseShop`): the merchant classes start open
    pub merchant_open: bool,
    pub no_target_hotkey: bool,
    pub destructible: bool,
    pub flymode: i8,
    pub is_boat: bool,
    /// _appearance
    pub appearance: u8,
    pub guard_anim: u8,
    /// respawn2 (the spawn point's id; 0 = not from a spawn point)
    pub spawn2_id: u32,
    pub spawn_group_id: u32,
    /// Mob::follow_id / follow_distance (squared) / follow_can_run: a quest's `eq.follow`
    pub follow_id: u16,
    pub follow_distance: i32,
    pub follow_can_run: bool,
    /// NPC::pet_spell_id: a script's `SetPetSpellID` on any NPC (a pet's own state keeps the spell it was made with)
    pub pet_spell_id: u16,
    /// Mob::extra_haste: what `SetExtraHaste` gave (0 at spawn); the NPC's `attack_speed` is not part of it
    pub extra_haste: i32,
    /// Mob::orig_name: the name before a `TempName` (empty until one)
    pub orig_name: Vec<u8>,
    pub ignore_despawn: bool,
    pub p_depop: bool,
    /// the NPC's `trade->With()`: the client that last opened a give window with it (Trade::Start), kept after the trade
    pub trade_with: Option<u16>,
    pub spawned: bool,
    /// the `modify_stat_<stat>` entity variables `ModifyNPCStat` set, until `Server::take_modified_stats` stores them
    pub modified_stats: Vec<(String, String)>,
    pub spawned_in_water: bool,
    /// Mob::m_PlayerState (PlayerState bits; the AI sets Aggressive while engaged)
    pub player_state: u32,
    pub moved: bool,
    /// `ForcedMovement` (passes left to find a spot) and the pending push `m_Delta` of a spell or a melee hit
    pub forced_movement: u8,
    pub forced_delta: [f32; 3],
    /// `position_update_melee_push_timer` (500 ms)
    pub melee_push_timer: crate::timer::Timer,
    pub turning: bool,
    pub is_running: bool,
    /// NPC::Process `tic_timer` (6 s) for EVENT_TICK
    pub quest_tic: crate::timer::Timer,
    /// `attacked_timer` (`CombatEventTimer_expire`, 12 s): EVENT_ATTACK fires when it has run out since the last hit
    pub attacked_timer: crate::timer::Timer,
    pub roambox: Roambox,
    pub wp: Waypoints,
    pub mv: Movement,
    pub ai_think_timer: Timer,
    /// AI_scan_door_open_timer (1000 ms)
    pub ai_scan_door_timer: Timer,
    pub ai_movement_timer: Timer,
    pub ai_walking_timer: Timer,
    pub time_until_can_move: u64,
    /// `minLastFightingDelayMoving = maxLastFightingDelayMoving = 0`: `NPC:SmartLastFightingDelayMoving` found
    /// feigned death hate on it when it started to go home, so it does not wait again next time
    pub last_fighting_delay_zero: bool,
    /// `Mob::pseudo_rooted`: stands its ground (no walk or run speed); set by the NPCChaseDistance band of
    /// CombatRange or a script's SetPseudoRoot
    pub pseudo_rooted: bool,
    /// the movement stand-in of a feared or charmed client (client_fear.rs): `IsClient()` to the speed formulas
    pub client_stand_in: bool,
    /// `Mob::aa_ranks` a script gave it (`SetAA`): ability id -> (rank value, charges)
    /// (read by `GetAA` and the AA effect lookups); `aa.bonuses` is its `CalcAABonuses`
    /// (boxed and only there once a script sets a rank: an `Npc` is moved by value on deep paths)
    pub aa: Option<Box<crate::aa::ClientAa>>,
    /// m_loot_items (loot.rs)
    pub loot_items: Vec<crate::loot::LootItem>,
    /// m_loot_copper/silver/gold/platinum
    pub loot_coin: crate::loot::Coin,
    /// equipment[]: the item the NPC wears in each invslot 0..=22 (its id is the C++ value)
    pub equipment: [Option<Arc<crate::item_data::ItemData>>; 23],
    /// `can_facestab`: set when a primary weapon with damage came from the loot (`AddLootDrop`)
    pub can_facestab: bool,
    /// Mob::nexthpevent / nextinchpevent (`eq.set_next_hp_event`): -1 = none
    pub next_hp_event: i32,
    pub next_inc_hp_event: i32,
    /// the spell list and casting state (npc_spells.rs)
    pub spell_ai: Option<Box<crate::npc_spells::NpcAi>>,
    /// its spawn path gave it `NpcHooks::extra_spell_lists` (a pet, a swarm pet or a script's `create_npc` gets none)
    pub(crate) gets_extra_spells: bool,
    /// `AIspellsEffects`: (spell effect id, base, limit, max) from `npc_spells_effects`
    pub spell_effects: Vec<(u16, i32, i32, i32)>,
    /// the spell list's attack, ranged and defensive procs (`PermaProcs`, `RangedProcs`, `DefensiveProcs`)
    pub innate_procs: crate::procs::InnateProcs,
    /// the poison a rogue bot put on its weapon (`AddProcToWeapon(.., POISON_PROC)`, `^applypoison`); like `Client::poison_proc`
    pub poison_proc: Option<crate::bandolier::PoisonProc>,
    /// the pet state when a client owns this NPC (pets.rs)
    pub pet: Option<crate::pets::PetState>,
    /// `Some` when this NPC is a `Bot` (bot/mod.rs); None for every NPC with `Bots:Enabled` false
    pub bot: Option<Box<crate::bot::BotState>>,
    /// `Some` when this NPC is a `Merc` (merc.rs); None for every NPC with `Mercs:AllowMercs` false
    pub merc: Option<Box<crate::merc::MercState>>,
    /// `Mob::SetPetType` / `SetPetOrder` on an NPC that is no pet (the C++ keeps both on every mob)
    pub loose_pet_type: Option<u8>,
    pub loose_pet_order: Option<crate::pets::PetOrder>,
    /// the AI state beyond movement and hate (ai.rs)
    pub ai: crate::ai::AiState,
    /// ldon_trapped ... ldon_trap_detected (ldon.rs)
    pub ldon: crate::ldon::LdonChest,
    /// `m_resumed_from_zone_suspend` and its 10 s shut off timer (zone_state.rs)
    pub resumed_from_suspend: bool,
    /// `NPC::ooc_regen` as a script set it (`SetOOCRegen`); unset, the `NPC:OOCRegen` rule
    pub ooc_regen: Option<i64>,
    pub resumed_shutoff: crate::timer::Timer,
    /// `has_bowequipped` / `has_arrowequipped`: a bow and an arrow among its loot (`AddLootDrop`), which lets an NPC shoot with no
    /// RangedAttack ability (mob_ai.cpp:1331)
    pub has_bow: bool,
    pub has_arrow: bool,
}

/// What `Mob::ImprovedTaunt()` reads: the caster of the buff holding the effect, when the NPC is not
/// above its max level (`None` when no effect applies).
pub(crate) fn improved_taunt_caster(n: &Npc) -> Option<Option<u16>> {
    let [max_lvl, _, slot] = n.buffs.stats.more.improved_taunt;
    if max_lvl == 0 || i32::from(n.level) > max_lvl {
        return None;
    }
    Some(
        usize::try_from(slot)
            .ok()
            .and_then(|s| n.buffs.slots.get(s))
            .and_then(Option::as_ref)
            .map(|b| b.caster),
    )
}

/// `AddToHateList`: an NPC under ImprovedTaunt scales the hate of everyone but the caster of the buff by its
/// aggro modifier percent.
pub(crate) fn improved_taunt_hate(n: &Npc, other: u16, hate: i64) -> i64 {
    let [max_lvl, modifier, slot] = n.buffs.stats.more.improved_taunt;
    if modifier == 0 || i32::from(n.level) >= max_lvl {
        return hate;
    }
    let caster = usize::try_from(slot)
        .ok()
        .and_then(|s| n.buffs.slots.get(s))
        .and_then(Option::as_ref)
        .map(|b| b.caster);
    if caster == Some(other) {
        return hate;
    }
    hate * i64::from(modifier) / 100
}

/// The look of a worn item in material slot `slot` (Mob::GetEquipmentMaterial): a weapon's IDFile
/// number ("IT10" is 10), an armor piece's Material.
pub(crate) fn item_slot_material(item: &crate::item_data::ItemData, slot: u8) -> u32 {
    if (7..=8).contains(&slot) {
        let file = pod::cstr(&item.IDFile);
        let numeric = file.len() > 2 && file[2..].iter().all(u8::is_ascii_digit);
        return if numeric {
            std::str::from_utf8(&file[2..])
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0)
        } else {
            0
        };
    }
    item.Material as u32
}

/// `Mob::GetIntHPRatio`: the whole percentage of hit points, from the float ratio the C++ uses (a hit that takes a millionth of a
/// 1000000000 hit point mob still makes it 99)
pub(crate) fn int_hp_ratio(current: i64, max: i64) -> i32 {
    if max == 0 {
        0
    } else {
        (current as f32 / max as f32 * 100.0) as i32
    }
}

impl Npc {
    /// `Mob::HasTwoHanderEquipped`: a 2H slasher, blunt or piercer in the primary slot
    pub(crate) fn has_two_hander(&self) -> bool {
        self.equipment[13]
            .as_ref()
            .is_some_and(|i| matches!(i.ItemType, 1 | 4 | 35))
    }

    /// What the item bonuses and the light are made from: the NPC's `equipment[]`, but a bot's is the bots's inventory
    /// (`m_inv`), as `Bot::CalcItemBonuses` and `Bot::UpdateEquipmentLight` read it (`equipment[]` of a bot holds
    /// only the slots that show, `Bot::BotAddEquipItem`).
    pub fn item_source(&self) -> [Option<Arc<crate::item_data::ItemData>>; 23] {
        let Some(b) = self.bot.as_deref() else {
            return self.equipment.clone();
        };
        let mut e: [Option<Arc<crate::item_data::ItemData>>; 23] = Default::default();
        for w in &b.worn {
            if let Some(s) = e.get_mut(w.slot as usize) {
                *s = Some(w.item.clone());
            }
        }
        e
    }

    /// Mob::UpdateActiveLight's pick (GetActiveLightType): the innate light, or the equipment's when it is brighter.
    pub fn active_light(&self) -> u8 {
        use crate::inventory_profile::light_type_to_level as lvl;
        let innate = self.light & 0x0F;
        if lvl(self.equipment_light) > lvl(innate) {
            self.equipment_light
        } else {
            innate
        }
    }

    /// `Mob::GetAggroRange`: a Change Frenzy Radius buff replaces the NPC type's range
    pub fn aggro_range(&self) -> f32 {
        let r = self.buffs.stats.aggro_range;
        if r == -1.0 {
            self.npc_type.aggroradius as f32
        } else {
            r
        }
    }

    /// `Mob::GetAssistRange`: a Harmony buff replaces the NPC type's range
    pub fn assist_range(&self) -> f32 {
        let r = self.buffs.stats.assist_range;
        if r == -1.0 {
            self.npc_type.assistradius as f32
        } else {
            r
        }
    }

    /// Mob::SetSpecialAbility keeps the type's `special_abilities` in step with the AI state
    /// (the combat code reads the column)
    pub fn sync_special_abilities(&mut self) {
        let s = crate::quest_mob_ops::encode_abilities(&self.ai.special, &self.ai.special_param);
        Arc::make_mut(&mut self.npc_type).special_abilities = s;
    }

    /// A swarm pet (`GetSwarmInfo()`): it has no owner id in C++ (aa.cpp never calls `SetOwnerID`), so `HasOwner()`, `IsPet()` and
    /// `GetOwnerOrSelf()` see no owner; only `GetOwner()` finds its swarm owner. A client's has the pet link of type `SWARM` here.
    pub fn is_swarm_pet(&self) -> bool {
        self.swarm.is_some()
            && self
                .pet
                .as_ref()
                .is_none_or(|p| p.pet_type == crate::pets::pet_type::SWARM)
    }

    /// `IsPet()` (an owner id that names a mob, and no merc): the pet link, which is not a swarm pet's: `IsPet()` is false for it because
    /// `HasOwner()` is.
    pub fn is_pet(&self) -> bool {
        self.pet
            .as_ref()
            .is_some_and(|p| p.pet_type != crate::pets::pet_type::SWARM)
    }

    /// `NPC::TryDepopTargetLockedPets` after a `SetTarget` that changed the target (npc.cpp:534-538, pets.cpp:319-331): a swarm pet
    /// locked to a target leaves when the target it has now is another one, or none.
    /// shortcut: not the `IsCorpse()` arm (pets.cpp:321): only a quest's `SetTarget` can give an NPC a corpse as its target
    /// (`clear_combat_target` takes it off when the target dies), and there the pet stays where C++ depops it unless the corpse is the lock; and not the owner's `SetTempPetCount(-1)` (pets.cpp:325-328): Rust keeps no temp pet count.
    pub fn try_depop_target_locked(&mut self) {
        let lock = self.swarm_target_lock;
        if lock != 0
            && self.swarm.as_ref().is_some_and(|s| s.target != 0)
            && self.combat.target != Some(lock)
        {
            self.p_depop = true;
        }
    }

    /// `GetSpecialAbility(SpecialAbility::Rampage)`: the rampage list only fills for these
    pub fn rampage_ability(&self) -> bool {
        crate::combat_data::ability(
            &self.npc_type.special_abilities,
            crate::special_attacks::spec::RAMPAGE,
        )
        .0 != 0
    }

    /// NPC::IsTaunting: a pet's own flag, which the taunt button moves (C++ keeps one for both)
    pub fn is_taunting(&self) -> bool {
        self.pet.as_ref().map_or(self.taunting, |p| p.taunting)
    }

    /// NPC::SetTaunting without the owner's button
    pub fn set_taunting(&mut self, on: bool) {
        self.taunting = on;
        if let Some(p) = self.pet.as_mut() {
            p.taunting = on;
        }
    }

    /// NPC::IsEngaged: something is on the hate list
    pub fn is_engaged(&self) -> bool {
        !self.combat.hate.is_empty()
    }

    /// NPC::NPC(npc_type, respawn2, position, GravityBehavior::Water) up to AI_Start: the
    /// fields the spawn packet and movement read. `level_roll` is LevelScale's
    /// zone->random.Int(level, maxlevel) when maxlevel > level. The name is made unique by
    /// the caller (it needs the entity list).
    pub fn new(t: Arc<NpcType>, spawn2_id: u32, position: [f32; 4], level_roll: Option<u8>) -> Npc {
        // Mob::Mob speeds
        let mut runspeed = t.runspeed;
        if !(0.0..=20.0).contains(&runspeed) {
            runspeed = 1.25;
        }
        let mut base_runspeed = (runspeed * 40.0) as i32;
        let (base_walkspeed, walkspeed);
        if runspeed == 0.7 {
            base_runspeed = 28;
            walkspeed = 0.3;
            base_walkspeed = 12;
        } else {
            base_walkspeed = base_runspeed * 100 / 265;
            walkspeed = base_walkspeed as f32 * 0.025;
        }
        let multitexture = t.armtexture != 0
            || t.bracertexture != 0
            || t.handtexture != 0
            || t.legtexture != 0
            || t.feettexture != 0;
        let mut size = t.size;
        if size <= 0.0 {
            size = race_gender_default_height(t.race as i32, t.gender as i32);
        }
        if t.race == 49 {
            size = 5.0; // LavaDragon
        }
        if t.race == 158 {
            size = 15.0; // Wurm
        }
        let is_boat = is_boat_race(t.race);
        let mut flymode = GRAVITY_WATER;
        if t.flymode >= 0 {
            flymode = t.flymode;
        } else if is_boat {
            flymode = GRAVITY_FLOATING;
        }
        let mut level = t.level;
        if let Some(r) = level_roll
            && t.maxlevel > t.level
        {
            // LevelScale: the scaled stats come with the type (`NpcType::level_scaled`)
            level = r;
        }
        let mut name = eq_db_repos::latin1_encode(&t.name);
        name.truncate(63);
        let mut lastname = eq_db_repos::latin1_encode(&t.lastname);
        lastname.truncate(63);
        let mut n = Npc {
            mob: MobState {
                clear_wearchange_cache_timer: crate::timer::Timer::new(60 * 10 * 1000),
                last_seen_wearchange: Default::default(),
                last_wearchange_race: 0,
                texture_profile: [0; 9],
                appearance_effects: [(0, 0); 20],
                id: 0,
                name: remove_numbers(&name),
                lastname,
                position,
                delta: [0.0; 4],
                moving: false,
                race: t.race,
                gender: t.gender,
                class_: t.class_,
                level,
                bodytype: t.bodytype,
                orig_bodytype: t.bodytype,
                nobuff_invisible: 0,
                invisible: 0,
                invisible_undead: 0,
                invisible_animals: 0,
                allow_beneficial: false,
                vulnerability_mod: [0; 11],
                see_invis: 0,
                innate_see_invis: 0,
                see_invis_undead: 0,
                deity: t.deity,
                size,
                runspeed,
                walkspeed,
                perma_rooted: runspeed <= 0.0,
                current_hp: t.max_hp,
                combat_record: Default::default(),
                max_hp: t.max_hp,
                mana: 0,
                max_mana: 0,
                endurance: 0,
                max_end: 0,
                buffs: Default::default(),
                casting: Default::default(),
                spell_power_distance_mod: 0,
                combat: Default::default(),
            },
            npc_type: t.clone(),
            spawn_point: position,
            guard_point: [-1.0, -1.0, -1.0, 0.0],
            taunting: false,
            spell_focus: (0, 0),
            swarm: None,
            swarm_target_lock: 0,
            swarm_lock_engaged: false,
            is_horse: false,
            regen_tic: crate::timer::Timer::new(6000),
            last_hp_percent: 0,
            pet_taunt: crate::timer::Timer::new(5000),
            item_bonuses: None,
            item_key: 0,
            regen_sec: crate::timer::Timer::new(1000),
            aura: None,
            guard_point_charm: [-1.0, -1.0, -1.0, 0.0],
            spawn_type: t.clone(),
            base_runspeed,
            base_walkspeed,
            texture: t.texture,
            helmtexture: t.helmtexture,
            armtexture: t.armtexture,
            bracertexture: t.bracertexture,
            handtexture: t.handtexture,
            legtexture: t.legtexture,
            feettexture: t.feettexture,
            multitexture,
            herosforgemodel: t.herosforgemodel,
            d_melee_texture1: t.d_melee_texture1,
            d_melee_texture2: t.d_melee_texture2,
            charm_damage: None,
            armor_tint: t.armor_tint,
            light: t.light,
            equipment_light: 0,
            use_model: t.use_model,
            findable: t.findable,
            targetable: !t.untargetable,
            invulnerable: false,
            multiquest_items: None,
            npc_aggro: t.npc_aggro,
            merchant_open: matches!(t.class_, 41 | 59 | 61 | 67 | 68 | 70),
            no_target_hotkey: t.no_target_hotkey,
            destructible: false,
            flymode,
            is_boat,
            appearance: EA_STANDING,
            guard_anim: EA_STANDING,
            spawn2_id,
            spawn_group_id: 0,
            orig_name: Vec::new(),
            follow_id: 0,
            asleep: false,
            follow_distance: 100,
            follow_can_run: true,
            pet_spell_id: 0,
            extra_haste: 0,
            ignore_despawn: t.ignore_despawn,
            p_depop: false,
            trade_with: None,
            spawned: false,
            modified_stats: vec![],
            spawned_in_water: false,
            player_state: 0,
            moved: false,
            forced_movement: 0,
            forced_delta: [0.0; 3],
            melee_push_timer: Timer::new(500),
            turning: false,
            is_running: false,
            quest_tic: crate::timer::Timer::new(6000),
            attacked_timer: crate::timer::Timer::new(12000),
            // NPC::AI_Init (after the constructor's -2 defaults)
            roambox: Roambox {
                delay: 2500,
                min_delay: 2500,
                ..Roambox::default()
            },
            wp: Waypoints::default(),
            mv: Movement::default(),
            // Mob::AI_Start: think 50 ms (triggered), walking 0 (disabled), movement 100 ms
            ai_think_timer: Timer::new(50),
            ai_scan_door_timer: Timer::new(1000),
            ai_movement_timer: Timer::new(100),
            ai_walking_timer: Timer::new(0),
            time_until_can_move: 0,
            last_fighting_delay_zero: false,
            pseudo_rooted: false,
            client_stand_in: false,
            aa: None,
            loot_items: vec![],
            loot_coin: Default::default(),
            equipment: Default::default(),
            can_facestab: false,
            next_hp_event: -1,
            next_inc_hp_event: -1,
            spell_ai: None,
            gets_extra_spells: false,
            spell_effects: vec![],
            innate_procs: Default::default(),
            poison_proc: None,
            pet: None,
            bot: None,
            merc: None,
            loose_pet_type: None,
            loose_pet_order: None,
            ai: crate::ai::AiState::new(&t.special_abilities),
            ldon: crate::ldon::LdonChest::default(),
            resumed_from_suspend: false,
            ooc_regen: None,
            resumed_shutoff: crate::timer::Timer::new(10000),
            has_bow: false,
            has_arrow: false,
        };
        n.ai_think_timer.trigger();
        n.destructible = destructible_from_special_abilities(&t.special_abilities);
        n
    }

    pub fn get_model(&self) -> u16 {
        if self.use_model == 0 {
            self.race
        } else {
            self.use_model
        }
    }

    /// Mob::GetZOffset
    pub fn z_offset(&self) -> f32 {
        let s = if self.size > 0.0 {
            self.size
        } else {
            race_gender_default_height(self.race as i32, self.gender as i32)
        };
        (0.2 * s as f64 * z_offset_factor(self.get_model()) as f64) as f32
    }

    /// Rooted, stunned, mezzed or pseudo rooted: no walk, run or fear speed.
    pub(crate) fn immobile(&self) -> bool {
        self.held() || self.pseudo_rooted
    }
    /// What also stops a fleeing NPC (`_GetFearSpeed`, mob.cpp:892-896, does not ask for a pseudo root)
    pub(crate) fn held(&self) -> bool {
        self.is_rooted() || self.combat.stun.is_active() || self.mob.buffs.mezzed
    }
    /// `Mob::_GetWalkSpeed` of an NPC or a bot: the movement buffs take their percent of
    /// the run speed, at most -85. shortcut: a bot's run speed cap is not applied.
    pub fn walkspeed_int(&self) -> i32 {
        if self.immobile() {
            return 0;
        }
        let movemod = self.mob.buffs.speed.max(-85);
        (self.base_walkspeed + self.base_runspeed * movemod / 100).max(0)
    }
    /// `Mob::_GetRunSpeed`: a client or a bot scales by the percent; an NPC loses half the percent
    /// (not below 8), or gains its walk speed and 3 or 7 more.
    pub fn runspeed_int(&self) -> i32 {
        if self.immobile() {
            return 0;
        }
        let movemod = self.mob.buffs.speed.max(-85);
        let mut speed = self.base_runspeed;
        if movemod != 0 {
            if self.bot.is_some() || self.client_stand_in {
                speed += speed * movemod / 100;
            } else if movemod < 0 {
                speed += 50 * movemod / 100;
                if speed < 1 {
                    return 0;
                }
                if speed < 8 {
                    return 8;
                }
            } else {
                speed += self.base_walkspeed;
                if movemod > 50 {
                    speed += 4;
                }
                if movemod > 40 {
                    speed += 3;
                }
            }
        }
        speed.max(0)
    }
    /// Mob::GetMovespeed
    pub fn movespeed(&self) -> f32 {
        // _GetRunSpeed / _GetWalkSpeed: 0 while pseudo rooted
        if self.pseudo_rooted {
            return 0.0;
        }
        if self.is_running {
            self.runspeed_int() as f32
        } else {
            self.walkspeed_int() as f32
        }
    }

    /// Mob::GetHPRatio, as the uint8 the spawn packet holds.
    pub fn hp_ratio(&self) -> u8 {
        if self.max_hp == 0 {
            return 0;
        }
        (self.current_hp as f32 / self.max_hp as f32 * 100.0) as u8
    }

    /// Mob::GetHerosForgeModel for an NPC (no items).
    pub fn heros_forge_model(&self, slot: u8) -> u32 {
        let mut h = 0;
        if slot <= 7 {
            h = self.herosforgemodel;
            if h > 1000 && !matches!(slot, 1 | 2 | 3 | 5) {
                h = 0;
            }
        }
        if (1..=999).contains(&h) {
            h = h * 100 + slot as u32;
        }
        h
    }

    /// Mob::GetEquipmentColor: the NPC type's tint of the texture slot, else the colour of the item worn there
    pub fn equipment_color(&self, slot: u8) -> u32 {
        let tint = self.armor_tint.get(usize::from(slot)).copied().unwrap_or(0);
        if tint != 0 {
            return tint;
        }
        let inv = crate::inventory_profile::InventoryProfile::calc_slot_from_material(slot);
        usize::try_from(inv)
            .ok()
            .and_then(|i| self.equipment.get(i))
            .and_then(|e| e.as_ref())
            .map_or(0, |item| item.Color)
    }

    /// NPC::GetEquipmentMaterial: the texture profile's material first, then a worn loot item goes to
    /// Mob::GetEquipmentMaterial: the weapon IDFile number or the armor Material.
    pub fn equipment_material(&self, slot: u8) -> u32 {
        if let Some(&t) = self.mob.texture_profile.get(usize::from(slot))
            && t != 0
        {
            return t;
        }
        // NPC::GetEquippedItemFromTextureSlot
        let inv = crate::inventory_profile::InventoryProfile::calc_slot_from_material(slot);
        if let Some(item) = usize::try_from(inv)
            .ok()
            .and_then(|i| self.equipment.get(i))
            .and_then(|e| e.as_ref())
        {
            return item_slot_material(item, slot);
        }
        match slot {
            0 => self.helmtexture as u32,
            1 => self.texture as u32,
            2 => self.armtexture as u32,
            3 => self.bracertexture as u32,
            4 => self.handtexture as u32,
            5 => self.legtexture as u32,
            6 => self.feettexture as u32,
            7 => self.d_melee_texture1,
            8 => self.d_melee_texture2,
            _ => 0,
        }
    }

    /// NPC::FillSpawnStruct (Mob::FillSpawnStruct then the NPC fields). `for_who_class` is the
    /// receiving client's class when the C++ passes ForWho (the zone-in bulk), else None.
    pub fn fill_spawn_struct(
        &self,
        for_who_class: Option<u8>,
        cross_class_trainers: bool,
    ) -> NewSpawn_Struct {
        let mut ns: NewSpawn_Struct = pod::zeroed();
        let s = &mut ns.spawn;
        strcpy(&mut s.name, &self.name);
        s.set_heading(float_to_eq12(self.position[3]));
        s.set_x(float_to_eq19(self.position[0]));
        s.set_y(float_to_eq19(self.position[1]));
        s.set_z(float_to_eq19(self.position[2]));
        s.spawnId = self.id as u32;
        s.curHp = self.hp_ratio();
        s.max_hp = 100;
        s.race = self.get_model() as u32;
        s.runspeed = self.runspeed;
        s.walkspeed = self.walkspeed;
        s.class_ = self.class_;
        s.gender = self.gender;
        s.level = self.level;
        s.PlayerState = self.player_state;
        s.deity = self.deity as u16;
        s.set_animation(0);
        s.findable = self.findable as u8;
        s.npc_tint_id = self.npc_type.m_npc_tint_id;
        s.light = self.active_light();
        s.showhelm = (self.helmtexture != 0xFF) as u8;
        s.invis = if self.npc_type.npc_id == crate::zone_controller::ZONE_CONTROLLER_NPC_ID {
            255 // gm invis
        } else {
            u8::from(self.invisible != 0)
        };
        s.NPC = 1;
        s.IsMercenary = 0;
        s.targetable_with_hotkey = if self.no_target_hotkey { 0 } else { 1 };
        s.untargetable = self.targetable as u8;
        s.petOwnerId = self.pet.as_ref().map_or(0, |p| u32::from(p.owner));
        let t = &self.npc_type;
        s.haircolor = t.haircolor;
        s.beardcolor = t.beardcolor;
        s.eyecolor1 = t.eyecolor1;
        s.eyecolor2 = t.eyecolor2;
        s.hairstyle = t.hairstyle;
        s.face = t.luclinface;
        s.beard = t.beard;
        s.StandState = appearance_value(self.appearance) as u8;
        s.drakkin_heritage = t.drakkin_heritage;
        s.drakkin_tattoo = t.drakkin_tattoo;
        s.drakkin_details = t.drakkin_details;
        // equip_chest2 (a union with mount_color)
        s.mount_color = if self.heros_forge_model(1) != 0 || self.multitexture {
            0xFF
        } else {
            self.texture
        };
        s.helm = if self.helmtexture != 0
            && self.helmtexture != 0xFF
            && self.heros_forge_model(0) == 0
        {
            self.helmtexture
        } else {
            0
        };
        s.guildrank = 0xFF;
        s.size = self.size;
        s.bodytype = self.bodytype;
        s.flymode = self.flymode as u8;
        strn0cpy(&mut s.lastName, &self.lastname);
        let player_race = is_player_race(self.race);
        for i in 0..9u8 {
            if player_race || i > 6 {
                let sl = &mut s.equipment.Slot[i as usize];
                sl.Material = self.equipment_material(i);
                sl.EliteModel = 0;
                sl.HerosForgeModel = self.heros_forge_model(i);
                s.equipment_tint.Slot[i as usize].Color = self.equipment_color(i);
            }
        }
        #[allow(clippy::needless_range_loop)]
        for i in 0..7usize {
            if self.texture == 0xFF {
                continue;
            }
            let m = match i {
                0 if self.helmtexture != self.texture => self.helmtexture,
                2 if self.armtexture != 0 => self.armtexture,
                3 if self.bracertexture != 0 => self.bracertexture,
                4 if self.handtexture != 0 => self.handtexture,
                5 if self.legtexture != 0 => self.legtexture,
                6 if self.feettexture != 0 => self.feettexture,
                _ => self.texture,
            };
            s.equipment.Slot[i].Material = m as u32;
        }
        s.set_to_0xFF = [0xFF; 8];
        if self.destructible {
            s.DestructibleObject = 1;
            strcpy(&mut s.DestructibleModel, &self.lastname);
            let name = pod::cstr(&s.name);
            strcpy(&mut s.DestructibleName2, &name);
            s.DestructibleString[0] = 0;
            s.DestructibleAppearance = t.luclinface as u32;
            s.DestructibleUnk1 = 0x0000_0224;
            s.DestructibleID1 = 1968;
            s.DestructibleID2 = 1969;
            s.DestructibleID3 = 1970;
            s.DestructibleID4 = 1971;
            s.DestructibleUnk2 = 0x13f7_9d00;
            s.DestructibleUnk3 = 0;
            s.DestructibleUnk4 = 0x13f7_9d58;
            s.DestructibleUnk5 = 0x13c5_5b00;
            s.DestructibleUnk6 = 0x0012_8860;
            s.DestructibleUnk7 = 0x005a_8f66;
            s.DestructibleUnk8 = 0x01;
            s.DestructibleUnk9 = 0x0000_0002;
            s.flymode = 0;
        }
        if cross_class_trainers
            && let Some(c) = for_who_class
            && (20..=35).contains(&s.class_)
        {
            s.class_ = 20u8.wrapping_add(c.wrapping_sub(1));
        }
        // NPC::FillSpawnStruct: PetOnSpawn: a pet has is_pet 1, a swarm pet (its own branch) leaves it 0 (npc.cpp:2186-2224)
        s.is_pet = u8::from(self.is_pet());
        s.is_npc = 1;
        s.light = self.active_light();
        s.show_name = t.show_name as u8;
        s.trader = 0;
        s.npc_tint_id = t.m_npc_tint_id;
        if let Some(b) = self.bot.as_deref() {
            self.bot_fill_spawn_struct(b, &mut ns);
        }
        if self.merc.is_some() {
            self.merc_fill_spawn_struct(&mut ns);
        }
        ns
    }

    /// Merc::FillSpawnStruct (zone/merc.cpp:801): what a merc sets after Mob::FillSpawnStruct (the wear slots
    /// are not set up for mercs upstream).
    fn merc_fill_spawn_struct(&self, ns: &mut NewSpawn_Struct) {
        let s = &mut ns.spawn;
        s.afk = 0;
        s.lfg = 0;
        s.anon = 0;
        s.gm = 0;
        s.guildID = 0xFFFF_FFFF;
        s.is_npc = 1;
        s.is_pet = 0;
        s.guildrank = 0;
        s.showhelm = 1;
        s.flymode = 0;
        s.NPC = 1;
        s.IsMercenary = 1;
        s.show_name = 1;
        s.light = self.active_light();
    }

    /// Bot::FillSpawnStruct (bot.cpp:3816): what a bot sets after Mob::FillSpawnStruct (the worn items'
    /// materials and tints come with B4).
    fn bot_fill_spawn_struct(&self, b: &crate::bot::BotState, ns: &mut NewSpawn_Struct) {
        let s = &mut ns.spawn;
        s.afk = 0;
        s.lfg = 0;
        s.anon = 0;
        s.gm = 0;
        // no guild: 0xFFFFFFFF
        s.guildID = 0xFFFF_FFFF;
        s.is_npc = 0;
        s.is_pet = 0;
        s.guildrank = 0;
        s.showhelm = u8::from(b.show_helm);
        s.flymode = 0;
        s.size = 0.0;
        s.NPC = 0;
        s.light = self.active_light();
        s.helm = self.helmtexture;
        s.mount_color = self.texture; // equip_chest2
        s.show_name = 1;
        strcpy(&mut s.lastName, b.surname.as_bytes());
        strcpy(&mut s.title, b.title.as_bytes());
        strcpy(&mut s.suffix, b.suffix.as_bytes());
        // slots 0..6 by inventory slot number (the C++ passes the texture index to GetBotItem: upstream quirk)
        for i in 0..7usize {
            if let Some(w) = b.worn.iter().find(|w| w.slot == i as i16) {
                let sl = &mut s.equipment.Slot[i];
                sl.Material = u32::from(w.item.Material);
                sl.EliteModel = w.item.EliteMaterial;
                sl.HerosForgeModel = w.item.HerosForgeModel;
                let tint = self.armor_tint[i];
                s.equipment_tint.Slot[i].Color = if tint != 0 { tint } else { w.item.Color };
            }
        }
        // the weapons: the digits after the two letters of the IDFile ("IT63" -> 63)
        for (slot, i) in [(13i16, 7usize), (14, 8)] {
            if let Some(w) = b.worn.iter().find(|w| w.slot == slot) {
                let file = pod::cstr(&w.item.IDFile);
                if file.len() > 2 {
                    let d = file[2..].iter().take_while(|c| c.is_ascii_digit()).count();
                    s.equipment.Slot[i].Material = std::str::from_utf8(&file[2..2 + d])
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                }
                let tint = self.armor_tint[i];
                s.equipment_tint.Slot[i].Color = if tint != 0 { tint } else { w.color };
            }
        }
    }

    /// `Mob::RemoveFromFeignMemory`: when the list empties the last-fighting delays go back to the rules (aggro.cpp:1617-1635); the
    /// AI's own erasures from the list (mob_ai.cpp:845, :1371) do not
    pub fn remove_feign_memory(&mut self, id: u16) {
        self.combat.remove_feign_memory(id);
        if self.combat.feign_memory.is_empty() {
            self.last_fighting_delay_zero = false;
        }
    }

    /// NPC::SaveGuardSpot(position): a heading of 0 is stored as 0.0001 (0 means "no guard spot")
    pub fn save_guard_spot(&mut self, mut p: [f32; 4]) {
        if p[3] == 0.0 {
            p[3] = 0.0001;
        }
        self.guard_point = p;
    }

    /// Mob::CreateSpawnPacket(app, ForWho): FillSpawnStruct then the class last name.
    pub fn create_spawn_packet(&self, rules: &crate::rules::Rules) -> NewSpawn_Struct {
        let mut ns = self.fill_spawn_struct(None, rules.b("Character:AllowCrossClassTrainers"));
        class_last_name(&mut ns, rules);
        ns
    }
}

/// Mob::SetSpawnLastNameByClass when NPC:UseClassAsLastName and the last name is empty.
pub fn class_last_name(ns: &mut NewSpawn_Struct, rules: &crate::rules::Rules) {
    if rules.b("NPC:DisableLastNames")
        || !rules.b("NPC:UseClassAsLastName")
        || ns.spawn.lastName[0] != 0
    {
        return;
    }
    let n: &[u8] = match ns.spawn.class_ {
        63 => b"Tribute Master",
        64 => b"Guild Tribute Master",
        66 => b"Guild Banker",
        60 => b"Adventure Recruiter",
        61 => b"Adventure Merchant",
        40 => b"Banker",
        20 => b"Warrior Guildmaster",
        21 => b"Cleric Guildmaster",
        22 => b"Paladin Guildmaster",
        23 => b"Ranger Guildmaster",
        24 => b"Shadow Knight Guildmaster",
        25 => b"Druid Guildmaster",
        26 => b"Monk Guildmaster",
        27 => b"Bard Guildmaster",
        28 => b"Rogue Guildmaster",
        29 => b"Shaman Guildmaster",
        30 => b"Necromancer Guildmaster",
        31 => b"Wizard Guildmaster",
        32 => b"Magician Guildmaster",
        33 => b"Enchanter Guildmaster",
        34 => b"Beastlord Guildmaster",
        35 => b"Berserker Guildmaster",
        71 => b"Mercenary Liaison",
        _ => return,
    };
    strcpy(&mut ns.spawn.lastName, n);
}

impl std::ops::Deref for Npc {
    type Target = crate::mob::MobState;
    fn deref(&self) -> &Self::Target {
        &self.mob
    }
}

impl std::ops::DerefMut for Npc {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.mob
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn npc_type() -> NpcType {
        NpcType {
            npc_id: 1,
            name: "a_rat".into(),
            race: 36,
            gender: 2,
            class_: 1,
            level: 3,
            bodytype: 1,
            texture: 0,
            helmtexture: 0,
            max_hp: 20,
            current_hp: 20,
            runspeed: 1.25,
            show_name: true,
            light: 0,
            flymode: -1,
            ..NpcType::default()
        }
    }

    #[test]
    fn names_follow_entity_cpp() {
        assert_eq!(remove_numbers(b"a_rat012"), b"a_rat");
        let names: Vec<&[u8]> = vec![
            b"a_rat000",
            b"A_RAT001",
            b"a_ratx002",
            b"a_rat-1",
            b"a_rat999",
        ];
        assert_eq!(make_name_unique(b"a_rat", names.into_iter()), b"a_rat002");
        assert_eq!(make_name_unique(b"guard", std::iter::empty()), b"guard000");
        assert!(
            sep_is_number(b"12")
                && sep_is_number(b"1.5")
                && !sep_is_number(b"")
                && !sep_is_number(b"1x")
        );
    }

    #[test]
    fn constructor_speeds_size_and_flymode() {
        let n = Npc::new(Arc::new(npc_type()), 0, [1.0, 2.0, 3.0, 4.0], None);
        // runspeed 1.25: base_runspeed 50, base_walkspeed 50*100/265 = 18, walkspeed 0.45
        assert_eq!((n.base_runspeed, n.base_walkspeed), (50, 18));
        assert_eq!(n.walkspeed, 18.0 * 0.025);
        assert_eq!(n.size, race_gender_default_height(36, 2));
        assert_eq!(
            n.flymode, GRAVITY_WATER,
            "GravityBehavior::Water unless the type sets one"
        );
        let mut t = npc_type();
        t.runspeed = 0.7;
        t.race = 72;
        t.size = 0.0;
        t.maxlevel = 9;
        let n = Npc::new(Arc::new(t), 0, [0.0; 4], Some(7));
        assert_eq!(
            (n.base_runspeed, n.base_walkspeed, n.walkspeed),
            (28, 12, 0.3)
        );
        assert_eq!((n.flymode, n.is_boat, n.level), (GRAVITY_FLOATING, true, 7));
        let mut t = npc_type();
        t.runspeed = 25.0;
        assert_eq!(Npc::new(Arc::new(t), 0, [0.0; 4], None).runspeed, 1.25);
    }

    /// The find-list entry (OP_SendFindableNPCs) the client colours merchant, banker and guildmaster
    /// names from; without it they stay plain red.
    #[test]
    fn findable_packet_layout() {
        let mut t = npc_type();
        t.race = 1;
        t.class_ = 41;
        t.findable = true;
        t.name = "Merchant_Bob00".into();
        t.lastname = "Wares".into();
        let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        n.id = 77;
        let p = crate::zone_npcs::findable_packet(&n, false);
        assert_eq!(p.len(), 112);
        assert_eq!(p[0..4], 0u32.to_le_bytes());
        assert_eq!(p[4..8], 77u32.to_le_bytes());
        assert_eq!(&p[8..19], b"Merchant Bo");
        assert_eq!(&p[72..77], b"Wares");
        assert_eq!(p[104..108], 1u32.to_le_bytes());
        assert_eq!(p[108..112], [41, 0x16, 0x06, 0x24]);
        assert_eq!(crate::zone_npcs::findable_packet(&n, true)[0], 1);
    }

    /// `Mob::GetEquipmentColor` (mob_appearance.cpp:255): an NPC without a tint wears its items' colours, in the spawn and
    /// in a wear change. Before, both sent no colour (the differential run: `ff07` in the C++ against `0007`).
    #[test]
    fn an_untinted_npc_shows_the_colour_of_what_it_wears() {
        let mut t = npc_type();
        t.race = 1;
        let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        n.equipment[13] = Some(crate::item_instance::test_item(5, |d| {
            d.Color = 0xFF12_3456
        }));
        assert_eq!(
            { n.fill_spawn_struct(None, false).spawn.equipment_tint.Slot[7].Color },
            0xFF12_3456
        );
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let id = s.add_npc(n);
        let w = s.npc_wear_change_packet(id, 7, None).expect("an NPC");
        let w: eq_rof2::structs::emu::WearChange_Struct = eq_rof2::pod::read(&w).unwrap();
        assert_eq!({ w.color.Color }, 0xFF12_3456);
        s.entity.npcs.get_mut(&id).unwrap().armor_tint[7] = 0xFF00_0001;
        assert_eq!(s.entity.npcs[&id].equipment_color(7), 0xFF00_0001);
    }

    #[test]
    fn spawn_struct_npc_fields() {
        let mut t = npc_type();
        t.race = 1; // a player race: every slot filled
        t.texture = 3;
        t.helmtexture = 2;
        t.legtexture = 5;
        t.d_melee_texture1 = 11;
        t.herosforgemodel = 12;
        t.armor_tint = [0xFF00_0001; 9];
        t.class_ = 26;
        t.special_abilities = "34,1^1,1".into();
        t.lastname = "Tent".into();
        let mut n = Npc::new(Arc::new(t), 0, [10.0, -20.0, 5.0, 128.0], None);
        n.id = 42;
        n.name = b"a_rat000".to_vec();
        let ns = n.fill_spawn_struct(Some(4), true);
        let s = &ns.spawn;
        assert_eq!(pod::cstr(&s.name), b"a_rat000");
        assert_eq!((s.x(), s.y(), s.z(), s.heading()), (80, -160, 40, 512));
        assert_eq!(
            ({ s.spawnId }, s.curHp, s.max_hp, s.NPC, s.is_npc),
            (42, 100, 100, 1, 1)
        );
        let eq = s.equipment;
        let m: Vec<u32> = eq.Slot.iter().map(|x| x.Material).collect();
        // slots 0..6 from the texture rule (helm 2 != texture 3, legs 5), weapons from d_melee
        assert_eq!(m, vec![2, 3, 3, 3, 3, 5, 3, 11, 0]);
        let h: Vec<u32> = eq.Slot.iter().map(|x| x.HerosForgeModel).collect();
        assert_eq!(h, vec![1200, 1201, 1202, 1203, 1204, 1205, 1206, 1207, 0]);
        assert_eq!({ s.equipment_tint.Slot[8].Color }, 0xFF00_0001);
        assert_eq!(
            (s.mount_color, s.helm, s.showhelm),
            (0xFF, 0, 1),
            "HF model blanks the helm"
        );
        // cross-class trainer: a monk GM (26) shown to a ranger (4) is a ranger GM (23)
        assert_eq!(s.class_, 23);
        assert_eq!((s.DestructibleObject, s.flymode), (1, 0));
        assert_eq!(pod::cstr(&s.DestructibleModel), b"Tent");
        assert_eq!(s.set_to_0xFF, [0xFF; 8]);
        assert_eq!(
            (s.targetable_with_hotkey, s.untargetable, s.show_name),
            (1, 1, 1)
        );
        assert_eq!(s.StandState, 100);
    }

    /// The bytes the connection delivers reach the packet unchanged. On a latin1 link (the
    /// `set_connection_charset("latin1")` option) a latin1 column's E9 stays E9; on upstream's
    /// utf8mb4 link the same column arrives as C3 A9 and goes out as C3 A9, as in an upstream zone.
    #[test]
    fn non_ascii_names_keep_their_bytes_utf8mb4() {
        let mut t = npc_type();
        t.name = eq_db_repos::latin1_decode(b"Gu\xc3\xa9rd");
        t.lastname = eq_db_repos::latin1_decode(b"Tent\xc3\xa9");
        t.special_abilities = "34,1".into();
        let n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        let s = n.fill_spawn_struct(None, true).spawn;
        assert_eq!(pod::cstr(&s.name), b"Gu\xc3\xa9rd");
        assert_eq!(pod::cstr(&s.lastName), b"Tent\xc3\xa9");
    }

    /// latin1 link: see `non_ascii_names_keep_their_bytes_utf8mb4`.
    #[test]
    fn non_ascii_names_keep_their_bytes() {
        let mut t = npc_type();
        t.name = eq_db_repos::latin1_decode(b"Gu\xe9rd");
        t.lastname = eq_db_repos::latin1_decode(b"Tent\xe9");
        t.special_abilities = "34,1".into();
        let n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        let ns = n.fill_spawn_struct(None, true);
        let s = &ns.spawn;
        assert_eq!(pod::cstr(&s.name), b"Gu\xe9rd");
        assert_eq!(pod::cstr(&s.lastName), b"Tent\xe9");
        assert_eq!(pod::cstr(&s.DestructibleModel), b"Tent\xe9");
        assert_eq!(pod::cstr(&s.DestructibleName2), b"Gu\xe9rd");
    }

    #[test]
    fn class_last_names() {
        let mut ns: NewSpawn_Struct = pod::zeroed();
        ns.spawn.class_ = 40;
        let r = crate::rules::Rules::default();
        class_last_name(&mut ns, &r);
        assert_eq!(pod::cstr(&ns.spawn.lastName), b"Banker");
    }

    /// `Mob::_GetRunSpeed` / `_GetWalkSpeed` of an NPC: a snare takes half its percent off the run speed
    /// (not below 8), haste adds the walk speed, a walk loses the percent of the run speed. Before, both
    /// speeds were scaled by the percent.
    #[test]
    fn npc_speed_under_movement_buffs() {
        let mut t = npc_type();
        t.runspeed = 2.25;
        let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        assert_eq!((n.runspeed_int(), n.walkspeed_int()), (90, 33));
        for (buff, run, walk) in [
            (-55, 63, 0),
            (-85, 48, 0),
            (-100, 48, 0),
            (-10, 85, 24),
            (45, 126, 73),
        ] {
            n.mob.buffs.speed = buff;
            assert_eq!((n.runspeed_int(), n.walkspeed_int()), (run, walk), "{buff}");
        }
        n.mob.buffs.speed = 0;
        n.mob.buffs.rooted = true;
        assert_eq!((n.runspeed_int(), n.walkspeed_int()), (0, 0));
    }

    #[test]
    fn z_offset_uses_size_and_model() {
        let mut t = npc_type();
        t.race = 415; // Rat
        t.size = 2.0;
        let n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        assert_eq!(n.z_offset(), (0.2f64 * 2.0 * 1.0) as f32);
    }
}
