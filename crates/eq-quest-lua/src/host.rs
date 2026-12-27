//! The zone side of the quest engine. The engine never touches entities itself: every Mob/Client/NPC
//! method a script calls lands here, keyed by entity id. A real zone implements this later; tests use
//! a fake. Methods take `&self` (the engine holds the host in an `Rc` and Lua callbacks re-enter it),
//! so an implementation uses interior mutability.

use std::rc::Rc;

/// What kind of entity a script object wraps (C++: the Lua_Mob / Lua_Client / Lua_NPC / Lua_Corpse class).
/// `Null` is the C++ "Lua_Mob with a null pointer": every method returns its default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntKind {
    Npc,
    Client,
    Corpse,
    Null,
}

/// An entity handed to a script (`e.self`, `e.other`, ...), by entity id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntRef {
    pub id: u32,
    pub kind: EntKind,
}

impl EntRef {
    /// A null Mob (C++'s `nullptr`): a script sees an invalid mob whose `GetID()` is 0
    pub fn null() -> Self {
        Self {
            id: 0,
            kind: EntKind::Null,
        }
    }
    pub fn npc(id: u32) -> Self {
        Self {
            id,
            kind: EntKind::Npc,
        }
    }
    pub fn client(id: u32) -> Self {
        Self {
            id,
            kind: EntKind::Client,
        }
    }
    pub fn corpse(id: u32) -> Self {
        Self {
            id,
            kind: EntKind::Corpse,
        }
    }
}

/// One item of `Client:SummonBaggedItems(bag_id, {{item_id =, charges =, attuned =, augment_one = ..}, ..})`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BagItem {
    pub item_id: u32,
    pub charges: i16,
    pub augments: [u32; 6],
    pub attuned: bool,
}

/// Arguments of `Client:SummonItem(item_id, charges, aug1 .. aug5, attuned, to_slot)`; C++ defaults: charges -1,
/// augs 0, not attuned, the cursor (`to_slot` -1 here).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SummonItem {
    pub item_id: u32,
    pub charges: i16,
    pub augments: [u32; 5],
    pub attuned: bool,
    /// the inventory slot asked for; -1 is the cursor (`EQ::invslot::slotCursor`)
    pub to_slot: i32,
}

/// What a script may read about one entity: a snapshot taken when the event is sent.
#[derive(Clone, Debug, Default)]
pub struct MobInfo {
    pub kind: Option<EntKind>,
    pub name: String,
    pub hp: i64,
    pub max_hp: i64,
    pub level: i32,
    /// npc_types.id (0 for a client)
    pub npc_type_id: u32,
    /// npc_types.name (script file names use it, not the unique spawn name)
    pub type_name: String,
    pub pos: [f32; 4],
    pub spawn_point: [f32; 4],
    pub race: u16,
    pub class: u8,
    pub gender: u8,
    /// `Mob::base_gender`: the gender the mob was made with (an illusion changes `gender`, not this)
    pub base_gender: u8,
    pub deity: u32,
    /// the race before an illusion (Mob::GetBaseRace)
    pub base_race: u16,
    pub bodytype: u8,
    pub size: f32,
    pub engaged: bool,
    /// a dying NPC in its death events: the C++ has set its id to 0 (attack.cpp `SetID(0)`), and `IsMobSpawnedByNpcTypeID` /
    /// `CountSpawnedNPCs` skip an NPC whose id is 0
    pub id_zeroed: bool,
    /// in a dying NPC's death events, the name of its corpse (which has the NPC's entity id)
    pub corpse_name: String,
    /// NPC::IsResumedFromZoneSuspend (a zone state restore's protection time)
    pub resumed_from_suspend: bool,
    /// entity id of the target (0 = none)
    pub target: u32,
    /// entity ids on the hate list, in the order added (NPCs only)
    pub hate_list: Vec<u32>,
    /// an NPC's loot: (item id, corpse slot) in list order, and its loot table id
    pub loot: Vec<(u32, u16)>,
    /// the charges of each loot item, in the order of `loot`
    pub loot_charges: Vec<u16>,
    pub loottable_id: u32,
    /// the same with (entity id, damage, hate)
    pub hate_entries: Vec<(u32, i64, i64)>,
    /// the pet owner's entity id (0 = none)
    pub owner: u32,
    /// `IsPet()`: `HasOwner() && !IsMerc()` (mob.h:1094-1095); a bot's is false (`Bot::IsPet()`, bot.h:325)
    pub is_pet: bool,
    pub grid: i32,
    /// the NPC's current waypoint (x, y, z, heading), its index and its pause
    pub cur_wp: [f32; 4],
    pub cur_wp_id: i32,
    pub cur_wp_pause: i32,
    /// an NPC's texture, helm texture and the entity it follows
    pub texture: u8,
    pub helmtexture: u8,
    pub follow_id: u32,
    pub account_id: u32,
    /// a client's account name (`Client::AccountName`)
    pub account_name: String,
    pub character_id: u32,
    /// a bot's `bot_data.bot_id` and the character id of its owner (0, 0 for everything else): `Mob:IsBot`
    pub bot_id: u32,
    pub bot_owner_character_id: u32,
    /// a bot's expansion bitmask (`Bot::GetExpansionBitmask`)
    pub bot_expansion_bitmask: i32,
    pub gm: bool,
    /// a client's account status (`Client::Admin`)
    pub admin: i32,
    /// a client is feigning death
    pub feigned: bool,
    /// a client's PVP flag (`Client::GetPVP`)
    pub pvp: bool,
    /// a client's personal faction values (`Client::GetCharacterFactionLevel`)
    pub char_factions: Vec<(i32, i32)>,
    /// a client's class mask of a multi-class fork (`ZoneHooks::class_mask`; 0 = the one class)
    pub class_mask: u32,
    /// hair color, hair style, beard color and face (a client's profile, an NPC's type)
    pub look: [u8; 4],
    /// a client's carried copper, silver, gold and platinum, the carried total and all of it (in copper)
    pub lastname: String,
    pub eyes: [u8; 2],
    pub beard: u8,
    pub drakkin: [u32; 3],
    pub running: bool,
    /// a client's AA points spent, `Deity::GetBitmask` of its deity and `GetPlayerRaceBit` of its base race
    pub aa_spent: u32,
    pub deity_bitmask: u32,
    pub race_bit: u16,
    pub coin: [u32; 4],
    pub carried_money: u64,
    pub all_money: u64,
    pub max_mana: i64,
    pub max_end: i64,
    /// a client's guild (0 = none)
    pub guild_id: u32,
    pub primary_faction: i32,
    pub corpse: bool,
    /// a corpse: a player's (`Entity::IsPlayerCorpse`), else an NPC's
    pub player_corpse: bool,
    /// item ids a client carries (worn, bags, cursor)
    pub items: Vec<u32>,
    /// NPC:GetSp2 (spawn group id), GetSpawnPointID (spawn2 id)
    pub spawn_group_id: u32,
    pub spawn_point_id: u32,
    /// the mob is invulnerable (`Mob:GetInvul`)
    pub invul: bool,
    /// the nimbus effects the mob wears (`GetNimbusEffect1` .. `3`)
    pub nimbus: [u32; 3],
    /// NPC:GetGuardPoint*
    pub guard_point: [f32; 4],
    /// NPC:IsTaunting
    pub taunting: bool,
    /// a client's task ids in its slots, the (task, activity) pairs that are active, and the
    /// completed task ids (`IsTaskActive`, `IsTaskActivityActive`, `IsTaskCompleted`)
    pub tasks_active: Vec<u32>,
    pub task_activities_active: Vec<(u32, u32)>,
    pub tasks_completed: Vec<u32>,
    /// `m_completed_tasks` alone, without the completed shared tasks and whatever
    /// `TaskSystem:RecordCompletedTasks` says (`AreTasksCompleted`, `UncompleteTask`)
    pub tasks_completed_solo: Vec<u32>,
    /// a client's group: its id and the entity ids of the members in the zone, in slot order
    /// (0 for a member that is elsewhere), so the length is the member count
    pub group_id: u32,
    pub group_members: Vec<u32>,
    /// a client's raid: its id and the members (name, entity id in this zone or 0, raid group; the
    /// group is 0xFFFFFFFF for a member in none)
    pub raid_id: u32,
    pub raid_members: Vec<(String, u32, u32)>,
    /// a client's items by inventory slot (bag contents included): (slot, item id, augment ids), in slot order
    pub slot_items: Vec<(i16, u32, [u32; 6])>,
    /// the item ids worn in the equipment slots (HasItemEquippedByID)
    pub equipped: Vec<u32>,
    /// a client's skill values by skill id, language skills by language id, the zone ids it has
    /// flags for, and its deity
    pub skills: Vec<u32>,
    pub languages: Vec<u8>,
    pub zone_flags: Vec<u32>,
    /// a cast is under way, the appearance (EmuAppearance) and an NPC's stats by `GetNPCStat` name
    pub casting: bool,
    pub appearance: u8,
    /// what IsSitting / IsStanding / IsCrouching read: a client's `playeraction`, an NPC's appearance
    pub posture: u8,
    pub npc_stats: Vec<(&'static str, f32)>,
    /// the spells of the buffs and the entity id of each one's caster
    pub buffs: Vec<(u16, u16)>,
    /// what the spells and the AI make of the mob: the `STATE_*` bits (`Mob:IsRooted`...)
    pub state: u32,
    /// a client's carried weight (`Client::GetWeight`), hunger and thirst levels
    pub weight: i32,
    pub hunger: i32,
    pub thirst: i32,
    /// a client's guild rank
    pub guild_rank: u8,
}

/// `MobInfo::state` bits
pub const STATE_ROOTED: u32 = 1;
pub const STATE_STUNNED: u32 = 2;
pub const STATE_FEARED: u32 = 4;
pub const STATE_MEZZED: u32 = 8;
pub const STATE_SILENCED: u32 = 16;
pub const STATE_AMNESIAC: u32 = 32;
pub const STATE_DIVINE_AURA: u32 = 64;
pub const STATE_ENRAGED: u32 = 128;
pub const STATE_DEAD: u32 = 256;
pub const STATE_LINKDEAD: u32 = 512;
pub const STATE_IN_GUILD: u32 = 1024;
pub const STATE_DUELING: u32 = 2048;
pub const STATE_EXP_ENABLED: u32 = 4096;
pub const STATE_AUTO_ATTACK: u32 = 8192;
pub const STATE_MELEE_DISABLED: u32 = 16384;

/// An item a script can look at (`trade.item1`, `e.item`): `ItemInst` in Lua.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemInfo {
    pub id: u32,
    pub charges: i32,
    pub name: String,
    pub stackable: bool,
    /// what only an instance has (color, attuned, custom data, the evolving details); None for an item
    /// that is only known by its id
    pub ext: Option<Box<ItemExt>>,
}

/// The instance data of an `ItemInfo` (`ItemInstance`)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemExt {
    pub color: u32,
    pub attuned: bool,
    pub price: u32,
    pub serial_number: i32,
    pub task_delivered_count: i32,
    /// `GetCustomData`, in key order
    pub custom_data: Vec<(String, String)>,
    pub evolve_unique_id: u64,
    pub evolve_character_id: u32,
    pub evolve_item_id: u32,
    pub evolve_activated: bool,
    pub evolve_equipped: bool,
    pub evolve_amount: u64,
    /// the progression as `f64::to_bits`
    pub evolve_progression: u64,
    pub evolve_final_item_id: u32,
    /// the number of items in a bag (the bag itself counts 1) and the unique ids of the evolving augments
    pub total_item_count: u8,
    pub augment_evolve_ids: Vec<u64>,
    /// the engine's own instance, so that a script which hands it back loses nothing of it
    pub instance: WholeItem,
}

/// An opaque copy of the engine's item instance. It takes no part in comparisons.
#[derive(Clone, Default)]
pub struct WholeItem(pub Option<std::sync::Arc<dyn std::any::Any + Send + Sync>>);

impl std::fmt::Debug for WholeItem {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "WholeItem"
        } else {
            "None"
        })
    }
}

impl PartialEq for WholeItem {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for WholeItem {}

/// One field of an item's data (`Lua_Item` getters): numbers, flags and names.
#[derive(Clone, Debug, PartialEq)]
pub enum ItemVal {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
}

/// An item in a client's inventory (`Inventory:GetItem`) and the augments in its sockets (by
/// socket index, `None` where empty; empty for an item that is not a common item).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlotItem {
    pub item: ItemInfo,
    pub augments: Vec<Option<ItemInfo>>,
}

/// A client's spell book (720 slots), the spell gems (12) and the disciplines (100), as saved
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientSpells {
    pub book: Vec<u32>,
    pub mem: Vec<u32>,
    pub disciplines: Vec<u32>,
}

/// `Client:GetFactionLevel(char_id, npc_id, race, class, deity, faction, npc)`'s arguments
/// (`npc_id` is unused upstream); `npc` is the NPC's entity id, None for a null NPC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FactionArgs {
    pub char_id: u32,
    pub race: u32,
    pub class: u32,
    pub deity: u32,
    pub faction: i32,
    pub npc: Option<u32>,
}

/// What was handed to an NPC (`e.trade`): the NPC trade slots 0-3 in order (`None` = an empty
/// slot, which the script sees as a null `ItemInst`, as the C++ passes its 4 slot pointers) and the coin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TradeData {
    pub items: Vec<Option<ItemInfo>>,
    pub platinum: u32,
    pub gold: u32,
    pub silver: u32,
    pub copper: u32,
}

/// Which of the script calls writes a character's experience modifier: `Zone::Set*EXPModifier*` (the loaded
/// value, this zone), `Client::Set*EXPModifier(zone, ..)` (the row, then the loaded value is read again) or
/// `QuestManager::Set*EXPModifierByCharID` (the row only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpModScope {
    Loaded,
    Client,
    Row,
}

/// What a script asks the zone to do besides the chat and item calls above. Applied after the
/// event returns.
#[derive(Clone, Debug, PartialEq)]
pub enum HostAction {
    /// A client or NPC call that needs the zone's async parts (zoning, the database, packets)
    ClientOp {
        id: u32,
        op: ClientOp,
    },
    /// `ItemInst:Set*` of an instance that came from `Inventory:GetItem(slot[, bag])`: the change goes back to
    /// that slot of the client's inventory (`bag` -1: none). `key` names the call, `num` and `text` hold its value.
    ItemSet {
        client: u32,
        slot: i32,
        bag: i32,
        key: &'static str,
        num: i64,
        text: String,
    },
    /// `Inventory:DeleteItem(slot[, quantity])` of a client
    InvDelete {
        client: u32,
        slot: i32,
        quantity: i32,
    },
    /// `eq.cross_zone_*` / `eq.world_wide_*`: sent to world as one ServerOP_CZ* / WW* packet
    CrossZone(crate::cz_api::CzMsg),
    /// `eq.signal(npc_type_id, signal[, wait_ms])`: EVENT_SIGNAL for every NPC of that type once
    /// the wait is over (QuestManager::signalwith's STimerList; no wait = the next pass)
    SignalNpcType {
        npc_type: u32,
        signal: i32,
        wait_ms: u32,
    },
    /// `Mob:Signal(signal)` / `NPC:SignalNPC`: EVENT_SIGNAL for one NPC
    SignalNpc {
        npc: u32,
        signal: i32,
    },
    /// `eq.depop(npc_type_id)` / `NPC:Depop()`
    Depop {
        id: u32,
        start_timer: bool,
    },
    /// `eq.depop_all(npc_type_id)`, `eq.depop_with_timer(npc_type_id)`
    DepopType {
        npc_type: u32,
        start_timer: bool,
        all: bool,
    },
    /// `eq.spawn2(npc_type, grid, guard, x, y, z, h)` (`unique`: only when none of that type exists).
    /// `grid` is walked when non-zero; `id` is the entity id `QuestHost::spawn_slot` reserved (the
    /// script already holds it), None when the host reserves none.
    Spawn {
        npc_type: u32,
        pos: [f32; 4],
        unique: bool,
        grid: i32,
        id: Option<u32>,
    },
    ZoneEmote {
        color: u32,
        msg: String,
    },
    /// `Mob:DoAnim(anim, speed)` / `eq.do_anim`: OP_Animation to the clients near that mob
    DoAnim {
        id: u32,
        anim: i32,
        speed: i32,
    },
    /// `Client:SummonBaggedItems(bag_id, items)`: the bag filled with the items, on the cursor
    SummonBaggedItems {
        client: u32,
        bag_id: u32,
        items: Vec<BagItem>,
    },
    /// `Client:SummonItemIntoInventory(table)`: SummonItem to the first free slot
    SummonItemIntoInventory {
        client: u32,
        item_id: u32,
        charges: i16,
        augments: [u32; 6],
        attuned: bool,
    },
    /// `eq.send_mail(to, from, subject, message)`: ServerOP_UCSMailMessage to world (and UCS)
    SendMail {
        to: String,
        from: String,
        subject: String,
        message: String,
    },
    /// `Client:DropItem(slot)`: `Client::DropItem(slot, recurse = true)`: the item leaves the slot as a ground object
    DropItem {
        client: u32,
        slot: i16,
    },
    /// `Inventory:PutItem(slot, inst)`: `InventoryProfile::PutItem` of a copy of the instance, in memory only (no
    /// database row, no packet: what the C++ does)
    InvPut {
        client: u32,
        slot: i16,
        item_id: u32,
        charges: i32,
        augments: [u32; 6],
        attuned: bool,
        data: Option<Box<ItemExt>>,
    },
    /// `Inventory:PushCursor(inst)`: `InventoryProfile::PushCursor`, in memory only
    InvPushCursor {
        client: u32,
        item_id: u32,
        charges: i32,
        augments: [u32; 6],
        attuned: bool,
        data: Option<Box<ItemExt>>,
    },
    /// `Inventory:PopItem(slot)`: `InventoryProfile::PopItem`, in memory only (the instance is dropped)
    InvPop {
        client: u32,
        slot: i16,
    },
    /// `Inventory:SwapItem(source, destination)`: `InventoryProfile::SwapItem` (no race, class, deity or level
    /// checks, as the Lua call passes none), in memory only
    InvSwap {
        client: u32,
        source: i16,
        dest: i16,
    },
    /// `Client:DecreaseByID(item_id, quantity)`
    DecreaseByID {
        client: u32,
        item_id: u32,
        quantity: i16,
    },
    /// `Client:PutItemInInventory(slot, inst)`: the instance's item, charges, augments and attuned flag, put into the slot
    PutItemInInventory {
        client: u32,
        slot: i16,
        item_id: u32,
        charges: i32,
        augments: [u32; 6],
        attuned: bool,
        data: Option<Box<ItemExt>>,
    },
    /// `Client:PushItemOnCursor(inst)`: that instance goes onto the cursor, is saved and is shown
    PushItemOnCursor {
        client: u32,
        item_id: u32,
        charges: i32,
        augments: [u32; 6],
        attuned: bool,
        data: Option<Box<ItemExt>>,
    },
    /// `eq.remove_item(item_id, quantity)`: `Client::RemoveItem` of the initiator
    RemoveItem {
        client: u32,
        item_id: u32,
        quantity: u32,
    },
    /// `eq.send_parcel` once its row is written: ServerOP_ParcelDelivery tells the recipient (`slot`, `to`)
    ParcelDelivery {
        slot: u32,
        to: String,
    },
    /// `eq.create_ground_object(item, x, y, z, heading, decay_ms)` (the entity id is not returned)
    CreateGroundObject {
        item: u32,
        pos: [f32; 4],
        decay_ms: u32,
    },
    /// `eq.create_ground_object_from_model(model, x, y, z, heading[, type[, decay_ms]])` (`entity_id` was reserved
    /// by [`QuestHost::reserve_entity_id`])
    CreateModelObject {
        entity_id: u32,
        model: String,
        pos: [f32; 4],
        kind: u32,
        decay_ms: u32,
    },
    /// `eq.create_npc(table, x, y, z, heading)`: the parsed type and where it goes
    CreateNpc {
        spec: crate::create_npc_api::NpcSpec,
        pos: [f32; 4],
    },
    /// `eq.create_door(model, x, y, z, heading[, open_type[, size]])`
    CreateDoor {
        entity_id: u32,
        model: String,
        pos: [f32; 4],
        open_type: i16,
        size: u16,
    },
    /// `eq.set_next_hp_event(percent)` / `set_next_inc_hp_event` for the running NPC
    SetNextHpEvent {
        npc: u32,
        percent: i32,
        inc: bool,
    },
    SetHp {
        id: u32,
        hp: i64,
    },
    /// `Client:GrantAlternateAdvancementAbility(aa_id, points, ignore_cost)`
    GrantAa {
        id: u32,
        aa_id: i32,
        points: i32,
        ignore_cost: bool,
    },
    /// `Client:GrantAllAAPoints(unlock_level, skip_grant_only)`
    GrantAllAa {
        id: u32,
        unlock_level: u8,
        skip_grant_only: bool,
    },
    SetLevel {
        id: u32,
        level: u8,
    },
    /// `Mob:GMMove` / `NPC:MoveTo`
    Teleport {
        id: u32,
        pos: [f32; 4],
    },
    MovePc {
        client: u32,
        zone_id: u32,
        pos: [f32; 4],
    },
    /// `Expedition:AddLockout` and the other changes of a dynamic zone
    DzOp {
        dz_id: u32,
        op: DzOpKind,
    },
    /// A new expedition (the zone loads it and tells its members)
    DzCreated {
        dz_id: u32,
    },
    /// What the leader of a request is told: (chat colour, string id or 0 for a plain line, arguments)
    DzMessages {
        character_id: u32,
        messages: Vec<(u32, u32, Vec<String>)>,
    },
    /// Client:MovePCDynamicZone(zone[, zone_version = -1 (any)[, msg_if_invalid = false]])
    MovePcDynamicZone {
        client: u32,
        zone: String,
        version: i32,
        msg_if_invalid: bool,
    },
    /// Client:CreateTaskDynamicZone(task_id, dz_info): the dynamic zone of a shared task is made by world
    CreateTaskDynamicZone {
        client: u32,
        task_id: i32,
        /// the instance's zone: a short name or an id
        zone: String,
        version: u32,
        compass: Option<DzLocArg>,
        safe_return: Option<DzLocArg>,
        zone_in: Option<DzLocArg>,
        switch_id: Option<i32>,
    },
    /// ServerOP_InstanceUpdateTime for `eq.update_instance_timer`
    InstanceUpdateTime {
        instance_id: u32,
        seconds: u32,
    },
    /// Client:MovePCInstance(zone_id, instance_id, x, y, z, heading)
    MovePcInstance {
        client: u32,
        zone_id: u32,
        instance_id: u32,
        pos: [f32; 4],
    },
    /// `Client:UpdateLDoNPoints(theme, points)` / `eq.add_ldon_points(theme, points)`
    LdonPoints {
        client: u32,
        theme: u32,
        points: i32,
    },
    /// `eq.add_ldon_win` / `add_ldon_loss` / `remove_ldon_win` / `remove_ldon_loss`:
    /// `Client::UpdateLDoNWinLoss(theme, win, remove)`
    LdonWinLoss {
        client: u32,
        theme: u32,
        win: bool,
        remove: bool,
    },
    /// `eq.bury_player_corpse`, after the row was buried: the corpse in this zone is saved and
    /// depopped, else (the character's client is here) world is told to depop it
    DepopBuriedCorpse {
        char_id: u32,
        corpse_id: u32,
    },
    /// `eq.summon_buried_player_corpse(char_id, x, y, z, h)`: ZoneDatabase::SummonBuriedCharacterCorpses
    SummonBuriedCorpse {
        char_id: u32,
        pos: [f32; 4],
    },
    /// `Corpse:Delete()`: Corpse::Delete (a player corpse's rows go) and the corpse depops
    CorpseDelete {
        corpse: u32,
    },
    /// `Client:SetSkill(skill_id, value)`: `Client::SetSkill` (value cast to uint16)
    SetSkill {
        client: u32,
        skill: u32,
        value: u16,
    },
    /// `Client:AddMoneyToPP(copper, silver, gold, platinum[, update_client])`
    AddMoneyToPP {
        client: u32,
        copper: u32,
        silver: u32,
        gold: u32,
        platinum: u32,
        update_client: bool,
    },
    /// `Client:TakeMoneyFromPP(copper[, update_client])`, after the host said the purse holds it
    TakeMoneyFromPP {
        client: u32,
        copper: u64,
        update_client: bool,
    },
    GiveCash {
        client: u32,
        copper: u32,
        silver: u32,
        gold: u32,
        platinum: u32,
    },
    /// `Client:QueuePacket(packet, ack_req, client_connection_status, filter)` (Client::QueuePacket):
    /// the emu opcode and the packet's bytes; `bypass`, when not 0, is the opcode for the wire.
    /// `required_state` is a `Mob::CLIENT_CONN_STATUS` (1 = connected, 6 = any) and `filter` an
    /// `eqFilterType` (0 = none)
    QueuePacket {
        client: u32,
        opcode: u16,
        bypass: u16,
        data: Vec<u8>,
        required_state: i32,
        filter: i32,
    },
    /// The movement, damage and buff calls of `act_api.rs`
    Act {
        id: u32,
        op: crate::act_api::ActOp,
    },
    /// A call of `EntityList` that changes the zone
    ListOp(ListOp),
    /// A call of `Group` that changes the zone
    GroupOp(GroupOp),
    /// `SendPayload(payload_id, payload_value)` of an NPC (`kind` 0), a client (1) or the zone (2; `id` 0)
    Payload {
        kind: u8,
        id: u32,
        payload_id: i32,
        value: String,
    },
    /// A multi-quest NPC keeps these (item id, charges) from its hand-ins: the items its requirements
    /// matched, which it drops with its loot when it dies (the list replaces the earlier one)
    MultiQuestItems {
        npc: u32,
        items: Vec<(u32, i32)>,
    },
    /// `NPC::ReturnHandinItems`: give back what the hand-in did not use. `items` are trade slots
    /// (0-3) of the trade being handled, each with the charges to set when the item is stackable
    /// (`None` = leave them); they go on the cursor (`PushItemOnCursor(*item, true)`), the coin
    /// through `AddMoneyToPP(c, s, g, p, true)`.
    ReturnHandin {
        npc: u32,
        client: u32,
        items: Vec<(u8, Option<i32>)>,
        copper: u32,
        silver: u32,
        gold: u32,
        platinum: u32,
    },
    /// `Mob:SendBeginCast(spell_id, cast_time)`: OP_BeginCast to the close clients
    BeginCast {
        id: u32,
        spell: u32,
        cast_time: u32,
    },
    /// `Mob:CastSpell(spell_id, target_id[, slot[, cast_time]])`: a cast of the spell (-1 = its own time)
    CastSpell {
        caster: u32,
        target: u32,
        spell: u32,
        cast_time: i32,
    },
    /// `Mob:TypesTemporaryPets(type_id[, target[, name[, duration[, follow[, stick]]]]])`: one temporary
    /// pet of the NPC type (`target` 0 = none, `name` empty = the type's own, `duration` 0 = the default)
    TypesTemporaryPets {
        owner: u32,
        npc_type: u32,
        target: u32,
        name: String,
        duration: u32,
        follow: bool,
        stick: bool,
    },
    /// `Mob:AddToHateList(other, hate = 0, damage = 0, yell_for_help = true)`
    AddToHateList {
        npc: u32,
        target: u32,
        hate: i64,
        damage: i64,
        yell: bool,
    },
    /// `Mob:RemoveFromHateList(mob)`: the entry goes; a target it was moves to the most hated
    RemoveFromHateList {
        npc: u32,
        target: u32,
    },
    WipeHateList {
        npc: u32,
    },
    Attack {
        npc: u32,
        target: u32,
    },
    SetAppearance {
        id: u32,
        value: u32,
        /// the client itself does not hear of it (the C++ default)
        ignore_self: bool,
    },
    /// `Mob:SendSpellEffect(effect, duration, finish_delay, zone_wide, unk020[, perm[, client]])`;
    /// `client` is 0 for everyone (zone wide or close by)
    /// `Client:NotifyNewTitlesAvailable()`
    NotifyNewTitles {
        client: u32,
    },
    SendSpellEffect {
        id: u32,
        effect: u32,
        duration: u32,
        finish_delay: u32,
        zone_wide: bool,
        unk020: u32,
        /// kept as a nimbus effect (Mob::SetNimbusEffect)
        perm_effect: bool,
        client: u32,
    },
    /// `eq.set_proximity(min_x, max_x, min_y, max_y[, min_z, max_z[, enable_say]])` for the running NPC
    SetProximity {
        npc: u32,
        min: [f32; 3],
        max: [f32; 3],
        say: bool,
    },
    /// `eq.clear_proximity()` for the running NPC
    ClearProximity {
        npc: u32,
    },
    /// `eq.enable_proximity_say()` / `eq.disable_proximity_say()`
    ProximitySay {
        enable: bool,
    },
    /// `eq.set_anim(npc_type, anim)`: the first NPC of that type
    SetAnim {
        npc_type: u32,
        anim: i32,
    },
    /// `Mob:SetRunning(bool)`
    SetRunning {
        id: u32,
        running: bool,
    },
    /// `NPC:ModifyNPCStat(stat, value)` / `eq.modify_npc_stat`
    ModifyNpcStat {
        id: u32,
        stat: String,
        value: String,
    },
    /// `Client:UpdateTaskActivity(task, activity, count)`
    TaskActivity {
        client: u32,
        task_id: u32,
        activity_id: u32,
        count: i32,
    },
    /// `Client:SendPath(target)`: the /find path to a mob (None: no mob, an empty reply)
    SendPath {
        client: u32,
        target: Option<u32>,
    },
    /// `Client:GrantPetNameChange()`: the `PetNameChangesAllowed` bucket and the rename window
    GrantPetNameChange {
        client: u32,
    },
    /// `Client:SetPVP(on)` (with the message)
    SetPvp {
        client: u32,
        on: bool,
    },
    /// `Client:CashReward(copper, silver, gold, platinum)`: the coin and the OP_CashReward window
    CashReward {
        client: u32,
        copper: u32,
        silver: u32,
        gold: u32,
        platinum: u32,
    },
    /// `eq.merchant_set_item(npc_type_id, item_id[, quantity])`: the merchant's temporary list
    MerchantSetItem {
        npc_type_id: u32,
        item_id: u32,
        quantity: u32,
    },
    /// `Client:AddLevelBasedExp(percent, max_level, ignore_mods)`
    AddLevelBasedExp {
        client: u32,
        percent: u8,
        max_level: u8,
        ignore_mods: bool,
    },
    /// `Mob:SendIllusionPacket{...}`
    Illusion {
        id: u32,
        args: IllusionArgs,
    },
    /// `Spawn:Repop(delay)` and the other spawn point calls
    SpawnOp {
        spawn2_id: u32,
        op: SpawnOp,
    },
    /// `Mob:SpellFinished(spell_id, target[, slot[, mana_used[, inventory_slot[, resist_adjust[, proc]]]]])`: the spell
    /// lands at once and takes the mana (`mana_used` through the spell's cost foci, not for an item or potion
    /// belt slot) and the endurance cost of a client caster (an NPC pays the mana from its current mana). shortcut: no recast timers, and the inventory slot is not
    /// kept (it only picks the item recast timer). `eq.self_cast` and `eq.cast_spell` finish with the C++ defaults
    /// (item slot 22, no mana, resist adjust 0, no proc).
    SpellFinished {
        caster: u32,
        target: u32,
        spell: u32,
        resist_adjust: i32,
        is_proc: bool,
        slot: i32,
        mana_used: i32,
    },
    /// `Client:DeleteItemInInventory(slot, quantity, update_client)`
    DeleteItem {
        client: u32,
        slot: i32,
        quantity: i32,
        update_client: bool,
    },
    /// `eq.enable_spawn2(id)` / `eq.disable_spawn2(id)`
    Spawn2Enabled {
        spawn2_id: u32,
        enabled: bool,
    },
    /// `Client:SendSound()`
    SendSound {
        client: u32,
    },
    /// `Mob:Signal(signal)` of a client (an NPC's is `SignalNpc`)
    SignalClient {
        client: u32,
        signal: i32,
    },
    /// `Mob:CameraEffect(duration, intensity[, client])`: the one client or every client
    CameraEffect {
        client: Option<u32>,
        duration: u32,
        intensity: f32,
    },
    /// `Client:SetZoneFlag(zone)` / `ClearZoneFlag(zone)`
    ZoneFlag {
        client: u32,
        zone: u32,
        set: bool,
    },
    /// `Client:AddAAPoints(points)`
    AddAaPoints {
        client: u32,
        points: u32,
    },
    /// `Client:AddItem({item_id, charges, augment_one ..., attuned, slot_id})`
    AddItem {
        client: u32,
        item_id: u32,
        charges: i16,
        augments: [u32; 6],
        attuned: bool,
        slot: i32,
    },
    /// `NPC:AddItem(item_id, charges[, equip[, aug1 .. aug6]])`: an item on the NPC's loot list
    NpcAddItem {
        npc: u32,
        item_id: u32,
        charges: u16,
        equip: bool,
        augments: [u32; 6],
    },
    /// `NPC:AddLootTable([id])`: roll a loot table (the NPC's own without an id) onto the NPC
    NpcAddLootTable {
        npc: u32,
        table: Option<u32>,
    },
    /// `NPC:RemoveItem(item_id[, quantity[, slot]])`
    NpcRemoveItem {
        npc: u32,
        item_id: u32,
        quantity: u16,
        slot: u16,
    },
    /// `NPC:ClearLootItems()`
    NpcClearLoot {
        npc: u32,
    },
    /// `NPC:AddLootCash(copper, silver, gold, platinum)` (all zero for `RemoveLootCash`)
    NpcLootCash {
        npc: u32,
        copper: u32,
        silver: u32,
        gold: u32,
        platinum: u32,
    },
    /// A corpse change by its entity id
    CorpseOp {
        id: u32,
        op: CorpseOp,
    },
    /// An object change by its entity id
    ObjectOp {
        id: u32,
        op: ObjectOp,
    },
    /// A door change by its `GetDoorID`
    DoorOp {
        door_id: u32,
        op: DoorOp,
    },
    /// `eq.set_time(hour, minute[, update_world])`: Zone::SetTime (the hour and minute cast to uint8)
    SetTime {
        hour: u8,
        minute: u8,
        /// true unless the script says false: the time goes to world for every zone
        update_world: bool,
    },
    /// `eq.update_spawn_timer(spawn2_id, milliseconds)`
    UpdateSpawnTimer {
        spawn2_id: u32,
        ms: u32,
    },
    /// `eq.depop_zone(start_spawn_timer)`: Zone::Depop
    DepopZone {
        start_timer: bool,
    },
    /// `Zones:SetIsHotzone(bool)` (key "hotzone"), `Zones:SetInstanceTimer(seconds)` (key "instance_timer")
    ZoneSet {
        key: &'static str,
        value: i64,
    },
    /// `eq.create_guild(name, leader)` (`create`) / `eq.set_guild(guild_id, rank)` of the initiator
    Guild {
        client: u32,
        create: bool,
        guild_id: u32,
        rank: u8,
        name: String,
        leader: String,
    },
    /// A write of the expedition lockouts of a character (`character`; 0: nobody):
    /// `kind` 0 add `seconds` (a new lockout), 1 add `seconds` to the lockout (a negative number shortens it),
    /// 2 remove the event's lockout, 3 remove the expedition's lockouts (all of them for an empty name),
    /// 4 as 0 for every client in the zone
    DzLockoutOp {
        character: u32,
        kind: u8,
        expedition: String,
        event: String,
        seconds: i32,
        uuid: String,
    },
    /// A write of `character_exp_modifiers` (`aa`: the AA modifier, else the exp one)
    ExpModifierSet {
        character: u32,
        zone: u32,
        version: i32,
        value: f32,
        aa: bool,
        scope: ExpModScope,
    },
    /// `eq.repop_zone([forced])`: Zone::Repop
    RepopZone {
        forced: bool,
    },
    /// `eq.toggle_spawn_event(event_id, enable, strict, reset_base)`
    ToggleSpawnEvent {
        event_id: u32,
        enabled: bool,
        strict: bool,
        reset_base: bool,
    },
    /// `eq.discord_send(webhook_name, message)`: `Zone::SendDiscordMessage`
    DiscordSend {
        webhook: String,
        message: String,
    },
    /// `eq.spawn_from_spawn2(spawn2_id)`: the NPC of that spawn point of the zone, now
    SpawnFromSpawn2 {
        spawn2_id: u32,
    },
    /// `eq.spawn_condition(zone, instance, condition, value)`
    SpawnCondition {
        zone: String,
        instance: u32,
        condition: u16,
        value: i16,
    },
    /// `Mob:QuestSay(client, text[, opts])`: a journalled NPC line to one client
    QuestSay {
        npc: u32,
        client: u32,
        text: String,
        speak_mode: i32,
        journal_mode: i32,
        language: i32,
        msg_type: u32,
    },
    /// `Mob:SetSpecialAbility` and the other state changes of one mob
    MobOp {
        id: u32,
        op: MobOp,
    },
    /// `EntityList:MessageClose(sender, skip_sender, distance, type, message)`
    MessageClose {
        sender: u32,
        skip_sender: bool,
        dist: f32,
        ty: u32,
        msg: String,
    },
    /// `Client:RewardFaction(faction_id, amount)`
    RewardFaction {
        client: u32,
        faction: i32,
        amount: i32,
    },
    /// `Client:SetFactionLevel(char_id, npc_faction_id, class, race, deity)`: the NPC faction list's hits
    NpcFactionHits {
        client: u32,
        npc_faction: i32,
    },
    /// `Client:Faction(faction_id, value, temp)` (the server's Lua `Client:Faction` is
    /// `SetFactionLevel2` for the client itself): a faction hit
    Faction {
        client: u32,
        faction: i32,
        value: i32,
        temp: u8,
    },
    /// `Client:Popup(title, text, popup_id, negative_id, buttons, duration[, button0, button1[, sound]])`
    /// (Client::SendFullPopup; the button names are "Yes"/"No" unless both are given)
    Popup {
        client: u32,
        title: String,
        text: String,
        popup_id: u32,
        negative_id: u32,
        buttons: u32,
        duration: u32,
        button_names: Option<(String, String)>,
        sound_controls: u32,
    },
    /// `eq.popup(title, text[, popup_id[, buttons[, duration]]])`: Client::SendPopupToClient to
    /// the initiator ("Yes"/"No" buttons, no negative id)
    PopupToClient {
        client: u32,
        title: String,
        text: String,
        popup_id: u32,
        buttons: u32,
        duration: u32,
    },
    /// Something a [`crate::LuaExtension`] asks of the zone: the zone gives it to its
    /// `ZoneHooks::quest_custom_action` (`name` picks the action, `id` is the entity it works on).
    Custom {
        name: String,
        id: u32,
        args: Vec<String>,
    },
    /// `Client:SendMarqueeMessage` / `Marquee` (Client::SendMarqueeMessage)
    Marquee {
        client: u32,
        typ: u32,
        priority: u32,
        fade_in: u32,
        fade_out: u32,
        duration: u32,
        text: String,
    },
    /// `eq.set_rule(name, value)`: RuleManager::SetRule, this zone's rule (not saved)
    SetRule {
        name: String,
        value: String,
    },
    /// `eq.set_content_flag(name, enabled)`: WorldContentService::SetContentFlag, Zone::ReloadContentFlags
    SetContentFlag {
        name: String,
        enabled: bool,
    },
    /// `eq.voice_tell(to, macro, race, gender)`: QuestManager::voicetell from the owner
    VoiceTell {
        owner: u32,
        to: String,
        macro_num: u32,
        voice: u32,
    },
    /// `eq.summon_all_player_corpses(char_id, x, y, z, h)`: QuestManager::summonallplayercorpses
    SummonAllCorpses {
        char_id: u32,
        pos: [f32; 4],
    },
    /// `eq.update_zone_header(type, value)`: QuestManager::UpdateZoneHeader
    UpdateZoneHeader {
        key: String,
        value: String,
    },
    /// `eq.add_spawn_point(table)`: the point with that id is removed (as `eq.remove_spawn_point`), then
    /// `Spawn2(spawn2_id, spawngroup_id, x, y, z, heading, respawn, variance, timeleft, grid,
    /// path_when_zone_idle, condition_id, condition_min_value, enabled, animation)` is added
    AddSpawnPoint {
        spawn2_id: u32,
        spawngroup_id: u32,
        pos: [f32; 4],
        respawn: u32,
        variance: u32,
        timeleft: u32,
        grid: u32,
        path_when_zone_idle: bool,
        condition_id: i32,
        condition_min_value: i32,
        enabled: bool,
        animation: i32,
    },
    /// `eq.rename(name)`: QuestManager::rename of the initiator (Client::ChangeFirstName and its message)
    Rename {
        client: u32,
        name: String,
    },
    /// `eq.send_channel_message([from[, to]], channel, guild_id, language, language_skill, message)`:
    /// WorldServer::SendChannelMessage (from: a client, else "ZServer")
    SendChannelMessage {
        from: u32,
        to: Option<String>,
        channel: u8,
        guild_id: u32,
        language: u8,
        language_skill: u8,
        message: String,
    },
    /// The tail of `Client:QuestReward` after the coin and the items (Client::QuestReward): RewardFaction of
    /// `reward_faction` (faction id, amount), the NPC's faction hit when `faction`, the experience, then the
    /// QuestReward_Struct in OP_Sound (the reward window)
    QuestReward {
        client: u32,
        target: u32,
        coin: [u32; 4],
        items: [i32; 8],
        exp: u32,
        faction: bool,
        reward_faction: (u32, i32),
    },
}

/// What a script reads about a door (`Lua_Door`): a snapshot of `Doors`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DoorInfo {
    /// the entity id (`EntityList::GetDoorsByID`, what `eq.create_door` returns)
    pub entity_id: u32,
    /// `GetDoorID` (the in-zone number the clients use)
    pub door_id: u32,
    /// `GetDoorDBID`
    pub db_id: u32,
    pub name: String,
    pub open_type: u32,
    pub lockpick: u32,
    pub key_item: u32,
    pub trigger_door: u32,
    pub trigger_type: u32,
    pub pos: [f32; 4],
    pub size: u32,
    pub incline: u32,
    pub open: bool,
    pub invert_state: u32,
    pub disable_timer: bool,
    pub dz_switch_id: i32,
    pub no_keyring: u8,
    pub ldon: bool,
    pub client_version_mask: u32,
    pub door_param: i32,
    pub guild_id: u32,
    /// the destination: has one, is in this zone, the zone's name, the instance and x, y, z, heading
    pub has_dest: bool,
    pub same_dest: bool,
    pub dest_zone: String,
    pub dest_instance: u32,
    pub dest: [f32; 4],
}

/// The table of `Mob:SendIllusionPacket{...}`: what is not given stays what the mob has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IllusionArgs {
    pub race: Option<u16>,
    pub gender: Option<u8>,
    pub texture: Option<u8>,
    pub helmtexture: Option<u8>,
    pub haircolor: Option<u8>,
    pub beardcolor: Option<u8>,
    pub eyecolor1: Option<u8>,
    pub eyecolor2: Option<u8>,
    pub hairstyle: Option<u8>,
    pub luclinface: Option<u8>,
    pub beard: Option<u8>,
    pub drakkin_heritage: Option<u32>,
    pub drakkin_tattoo: Option<u32>,
    pub drakkin_details: Option<u32>,
    pub size: Option<f32>,
}

/// What a script does to a spawn point (`Lua_Spawn`)
#[derive(Clone, Debug, PartialEq)]
pub enum SpawnOp {
    /// `Spawn:SetNPCPointer(npc)`: the point's NPC is now this entity (0 clears it)
    SetNpcPointer(u32),
    SetVariance(u32),
    SetRespawnTimer(u32),
    SetCurrentNpcId(u32),
    Repop(u32),
    Depop,
    Reset,
    ForceDespawn,
    Enable(bool),
    /// `Spawn:LoadGrid()`: the point's NPC walks the point's grid from waypoint 0 (`Spawn2::LoadGrid`)
    LoadGrid,
}

/// A client's LDoN counters (`m_pp.ldon_*`), indexed by theme - 1 (GUK, MIR, MMC, RUJ, TAK).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LdonStats {
    pub wins: [i32; 5],
    pub losses: [i32; 5],
    pub points: [i32; 5],
}

/// A spawn point as `Lua_Spawn` reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpawnInfo {
    pub spawn2_id: u32,
    pub pos: [f32; 4],
    pub respawn_time: u32,
    pub variance: u32,
    pub spawn_group_id: u32,
    pub current_npc_id: u32,
    pub condition_id: u32,
    pub kill_count: u32,
    pub enabled: bool,
    /// `Spawn2::npcthis` is set: the point has an NPC (what `Reset` and `Depop` forget)
    pub npc_pointer: bool,
}

/// Which buffs a `Mob:BuffFade*` call takes off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BuffFadeKind {
    Slot(u32),
    /// `BuffFadeBySlot(slot, false)`: no recalculation of the bonuses afterwards
    SlotNoRecalc(u32),
    Beneficial,
    Detrimental,
    DetrimentalByCaster(u32),
    Songs,
}

/// A corpse as `Lua_Corpse` reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CorpseInfo {
    pub char_id: u32,
    pub db_id: u32,
    pub owner: String,
    /// `decay_timer` remaining and its full length (ms)
    pub decay_ms: u32,
    pub decay_total: u32,
    pub rezzed: bool,
    pub locked: bool,
    /// the loot: (item id, equip slot, loot slot)
    pub items: Vec<(u32, i16, u16)>,
    /// the charges of each item of `items`, in the same order
    pub charges: Vec<u16>,
    pub empty: bool,
    /// the characters allowed to loot (0 slots left out)
    pub looters: Vec<u32>,
}

/// What a script changes about one corpse (`HostAction::CorpseOp`).
#[derive(Clone, Debug, PartialEq)]
pub enum CorpseOp {
    Lock(bool),
    SetDecayTimer(u32),
    ResetDecayTimer,
    SetCash {
        copper: u32,
        silver: u32,
        gold: u32,
        platinum: u32,
    },
    RemoveCash,
    /// `RemoveItemByID(item_id[, quantity])`: every entry (0), or that many
    RemoveItemById {
        item_id: u32,
        quantity: u32,
    },
    ResetLooter,
    /// `Corpse:Bury()`: a player corpse's row is buried and the corpse goes
    Bury,
    /// `Corpse:Summon(client, spell, check_distance)`
    Summon {
        client: u32,
        spell: bool,
        check_distance: bool,
    },
    /// `AddLooter` (a character into the first free slot) / `AllowMobLoot(mob, slot)`
    AddLooter(u32),
    AllowLooter {
        slot: u8,
        char_id: u32,
    },
    /// `Corpse:AddItem(item_id, charges[, slot[, aug1 .. aug5]])` (`Corpse::AddItem`)
    AddItem {
        item_id: u32,
        charges: u16,
        slot: i16,
        augs: [u32; 5],
    },
}

/// A ground object or tradeskill container as `Lua_Object` reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjectInfo {
    /// the entity id
    pub id: u32,
    pub db_id: u32,
    pub kind: u32,
    pub icon: u32,
    pub item_id: u32,
    pub model: String,
    pub pos: [f32; 4],
    pub ground_spawn: bool,
}

/// What a script changes about one object (`HostAction::ObjectOp`).
#[derive(Clone, Debug, PartialEq)]
pub enum ObjectOp {
    /// `SetX` / `SetY` / `SetZ` / `SetHeading` / `SetLocation`: None leaves the value; the clients see it respawn
    Pos {
        x: Option<f32>,
        y: Option<f32>,
        z: Option<f32>,
        h: Option<f32>,
    },
    SetType(u32),
    SetIcon(u32),
    SetModel(String),
    /// `SetItemID` (0 empties the object)
    SetItemId(u32),
    /// `DeleteItem(index)`: the item at that bag index leaves a container object (and its contents are saved)
    DeleteItem(u8),
    ClearUser,
    /// `Close`: the user's container closes
    Close,
    StartDecay,
    /// `Depop`: the object leaves the zone
    Depop,
    /// `Delete(reset_state)`: the object's row is deleted; the object stays in the zone (with `reset_state` it is emptied)
    Delete(bool),
    /// `Repop`: the clients get it again
    Repop,
    /// `Save` / `VarSave`: the object row is written (a new one is added), a container's contents too
    Save,
    /// `SetID(id)`: the object's id and drop id (the id the clients click it by)
    SetId(u16),
}

/// What a `Group` call changes (`HostAction::GroupOp`).
#[derive(Clone, Debug, PartialEq)]
pub enum GroupOp {
    /// `Group:DisbandGroup()`
    Disband(u32),
    /// `Group:GroupMessage(sender, [language,] message)`: the group chat of the client `sender`, in the language given
    /// (0, the common tongue, for the form without one)
    Message {
        sender: u32,
        language: u8,
        msg: String,
    },
    /// `Group:SplitMoney(copper, silver, gold, platinum, splitter)` (`coin` in that order)
    SplitMoney { splitter: u32, coin: [u32; 4] },
    /// `Group:SplitExp(exp, mob)` / `Raid:SplitExp`: `mob` is the killed NPC
    SplitExp {
        raid: bool,
        id: u32,
        exp: u64,
        mob: u32,
    },
    /// `Group:SetLeader(mob)`
    SetLeader { gid: u32, mob: u32 },
    /// `Group:CastGroupSpell(caster, spell)` / `Raid:CastGroupSpell(caster, spell, group)`
    CastGroupSpell {
        raid: bool,
        id: u32,
        caster: u32,
        spell: u32,
        group: u32,
    },
    /// `Raid:SplitMoney(group, c, s, g, p[, splitter])`
    RaidSplitMoney {
        rid: u32,
        group: u32,
        coin: [u32; 4],
    },
}

/// `HostAction::ClientOp`
#[derive(Clone, Debug, PartialEq)]
pub enum ClientOp {
    /// `Client:TeleportToPlayerByName` / `ByCharID` (`char_id` != 0)
    /// `scope`: 0 the client, 1 its group (`TeleportGroupToPlayerBy*`), 2 its raid
    GotoPlayer {
        name: String,
        char_id: u32,
        scope: u8,
    },
    /// `Client:SetAATitle` / `SetTitleSuffix`
    Title { text: String, suffix: bool },
    /// `Client:ChangeLastName`, `NPC:ChangeLastName` / `ClearLastName`
    LastName { text: String },
    /// `ItemInst:ItemSay(text[, language])`: the client says it in /say under the item's name
    ItemSay {
        item_name: String,
        language: u8,
        text: Vec<u8>,
    },
}

/// What an `EntityList` call changes (`HostAction::ListOp`).
#[derive(Clone, Debug, PartialEq)]
pub enum ListOp {
    /// `DoubleAggro(who)`: every NPC that hates `who` sets that hate's damage to twice the hate (upstream quirk)
    DoubleAggro(u32),
    /// `HalveAggro(who)`
    HalveAggro(u32),
    /// `RemoveFromHateLists(who)`: every NPC drops `who` from its hate list
    RemoveFromHateLists(u32),
    /// `RemoveFromTargets(who)`
    RemoveFromTargets(u32),
    /// `ReplaceWithTarget(old, new)`: an AI mob that hated `old` hates `new` (1) instead
    ReplaceWithTarget {
        old: u32,
        new: u32,
    },
    /// `DeleteNPCCorpses()` / `DeletePlayerCorpses()`
    DeleteNpcCorpses,
    DeletePlayerCorpses,
    /// `ChannelMessage(from, channel, language, message)`: every client hears it (a say within 200 only)
    ChannelMessage {
        from: u32,
        channel: u8,
        language: u8,
        message: String,
    },
    /// `ClearClientPetitionQueue()`
    ClearClientPetitionQueue,
}

/// `EntityFilterType`: which entries of a hate list a pick takes. A bot is no NPC (`Bot::IsNPC` is false).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HateFilter {
    All,
    Bots,
    Clients,
    Npcs,
}

/// A question about the live zone that one mob's script call asks (answered as a number, a flag is 0 / 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MobQuery {
    /// `Mob::CombatRange(other)`
    CombatRange(u32),
    /// `Mob::FindType(type, offensive, threshold)`
    FindType {
        kind: u16,
        offensive: bool,
        threshold: u16,
    },
    /// `Mob::GetHateDamageTop(other)`: the entity id (0 = none)
    HateDamageTop,
    /// `HateList::GetMobWithMostHateOnList` over the entries the filter takes: the entity id (0 = none)
    HateTop(HateFilter),
    /// `GetActSpellDamage(spell, value[, target])` (0 = no target), and the DoT and heal ones
    ActSpellDamage {
        spell: u32,
        value: i64,
        target: u32,
    },
    ActDotDamage {
        spell: u32,
        value: i64,
        target: u32,
    },
    ActSpellHealing {
        spell: u32,
        value: i64,
        target: u32,
    },
    ActReflectedSpellDamage {
        spell: u32,
        value: i64,
        effectiveness: i32,
    },
    ActSpellCost {
        spell: u32,
        cost: i32,
    },
    CheckAggroAmount {
        spell: u32,
        is_proc: bool,
    },
    CheckHealAggroAmount {
        spell: u32,
        heal: i64,
    },
    /// Lua `CanBuffStack(spell, caster_level, fail_if_overwrite)`: the slot (-1 none, -2 no room); a client that its
    /// Screech check refuses is told, so it is the zone's to answer
    CanBuffStack {
        spell: u32,
        level: u8,
        fail_if_overwrite: bool,
    },
    /// the mob is the target
    IsImmuneToSpell {
        spell: u32,
        caster: u32,
    },
    /// the answer is the f32 bits of the effectiveness
    ResistSpell {
        resist_type: u8,
        spell: u32,
        caster: u32,
        use_resist_override: bool,
        resist_override: i32,
        charisma_check: bool,
    },
    TryFinishingBlow {
        defender: u32,
        damage: i64,
    },
    FcDamageAmtIncoming {
        caster: u32,
        spell: u32,
    },
    /// `GetWeaponDamage(against, weapon)` by the weapon's item id (0 = none)
    WeaponDamage {
        against: u32,
        item_id: u32,
    },
    /// `Client::UseDiscipline(spell_id, target_id)`'s checks: may the client use it now (1) or not (0)
    UseDiscipline {
        spell: u32,
        target: u32,
    },
}

/// What `Mob:CheckLoS` / `Mob:CheckLoSToLoc` look at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LosTarget {
    Mob(u32),
    Loc { pos: [f32; 3], size: f32 },
}

/// What a script changes about one door (`HostAction::DoorOp`).
#[derive(Clone, Debug, PartialEq)]
pub enum DoorOp {
    SetLockPick(u32),
    SetKeyItem(u32),
    SetOpenType(u32),
    /// `SetX` / `SetY` / `SetZ` / `SetLocation`: every client gets the doors again
    SetPos {
        x: Option<f32>,
        y: Option<f32>,
        z: Option<f32>,
    },
    /// `SetHeading(h)`: the door row's heading; every client gets the doors again
    SetHeading(f32),
    SetSize(u32),
    SetIncline(i32),
    SetName(String),
    SetInvertState(i32),
    SetNoKeyring(u8),
    SetDisableTimer(bool),
    /// `Doors:ForceOpen(sender[, alt_mode])`
    ForceOpen {
        sender: u32,
        alt: bool,
    },
    /// `Doors:ForceClose(sender[, alt_mode])`
    ForceClose {
        sender: u32,
        alt: bool,
    },
    /// `Door:CreateDatabaseEntry()`: the door is saved to `doors` (`Doors::CreateDatabaseEntry`)
    CreateDatabaseEntry,
}

/// What a script changes about one mob (`HostAction::MobOp`), applied by the zone after the event.
#[derive(Clone, Debug, PartialEq)]
pub enum MobOp {
    /// `Mob:Damage(from, damage, spell_id, skill[, avoidable[, buffslot[, buff_tic]]])`: `Mob::Damage` with the entity
    /// `from` (0 = none); the defaults of mob.h:553 are `true`, -1 and `false`
    Damage {
        from: u32,
        damage: i64,
        spell_id: i32,
        skill: i32,
        avoidable: bool,
        buffslot: i32,
        buff_tic: bool,
    },
    /// `Mob:BuffFadeBySlot(slot)` and the `BuffFadeBeneficial` / `BuffFadeDetrimental` /
    /// `BuffFadeDetrimentalByCaster(caster)` / `BuffFadeSongs` sweeps
    BuffFade(BuffFadeKind),
    /// `Mob:HealDamage(amount[, caster])`
    HealDamage {
        amount: u64,
        caster: u32,
    },
    /// `Mob:DamageArea*`: `EntityList::DamageArea` around the mob; filter 0 = every mob, 1 = clients, 2 = NPCs (no bots), 3 = bots
    DamageArea {
        damage: i64,
        distance: u32,
        filter: u8,
        percent: bool,
    },
    /// `Client:MarkSingleCompassLoc(x, y, z[, count])` (`ClearCompassMark` is 0, 0, 0 and count 0)
    MarkCompass {
        pos: [f32; 3],
        count: u8,
    },
    /// `Client:EnableAreaHPRegen` .. / `DisableAreaRegens`: which (0 HP, 1 mana, 2 endurance, 3 all) and the
    /// value per mille (None: back to 1000)
    AreaRegen {
        which: u8,
        value: Option<i32>,
    },
    /// `Mob:SetDisableMelee(on)`
    SetDisableMelee(bool),
    /// `Mob:MessageString(type, string_id[, distance])` (`Message_StringID`): the string to a client, or to the
    /// clients within `distance` of it
    MessageString {
        typ: u32,
        string_id: u32,
        distance: u32,
    },
    /// `Mob:AddNimbusEffect(effect)` / `RemoveNimbusEffect(effect)` (`add` false) / `RemoveAllNimbusEffects` (effect 0)
    Nimbus {
        effect: i32,
        add: bool,
    },
    RemoveAllNimbus,
    /// `Mob:SetSpecialAbility(ability, level)`
    SetSpecialAbility {
        ability: i32,
        level: i32,
    },
    /// `Mob:SetSpecialAbilityParam(ability, param, value)`
    SetSpecialAbilityParam {
        ability: i32,
        param: i32,
        value: i32,
    },
    /// `Mob:ModSkillDmgTaken(skill, percent)` (-1 = every skill)
    ModSkillDmgTaken {
        skill: i32,
        value: i32,
    },
    /// `Mob:CloneAppearance(other[, clone_name])`: the other mob's look as an illusion, its nine slots worn, and
    /// with clone_name its name as a temporary one
    CloneAppearance {
        other: u32,
        clone_name: bool,
    },
    /// `Mob:TempName([name])`: None puts the original name back
    TempName(Option<String>),
    /// `NPC:SaveGuardSpot([clear | x, y, z, heading])`
    SaveGuardSpot {
        pos: Option<[f32; 4]>,
        clear: bool,
    },
    /// `eq.start(grid)`: `NPC::AssignWaypoints`
    AssignWaypoints(i32),
    /// `eq.stop()`: `NPC::StopWandering`
    StopWandering,
    /// `Mob:SetInvul(on)`
    SetInvul(bool),
    /// `NPC:MerchantOpenShop()` / `MerchantCloseShop()`
    MerchantOpen(bool),
    /// `Client:Save([commit])`
    ClientSave,
    /// `Client:NukeItem(item_id[, where])`
    NukeItem {
        item_id: u32,
        wh: u8,
    },
    /// `Client:AddAlternateCurrencyValue` (add) / `RemoveAlternateCurrencyValue` (a negative amount)
    AltCurrencyAdd {
        currency: u32,
        amount: i64,
    },
    /// `Client:SetAlternateCurrencyValue`
    AltCurrencySet {
        currency: u32,
        value: u32,
    },
    /// `Client:SetBaseRace(race)`: the character's saved race only
    SetBaseRace(u16),
    /// `Client:SetDeity(deity)`
    SetDeity(u32),
    /// `Mob:SetTarget(mob)` (0 clears it)
    SetTarget(u32),
    /// `Mob:SetHate(other, hate, damage)`: a 0 leaves that value alone
    SetHate {
        target: u32,
        hate: i64,
        damage: i64,
    },
    /// `Mob:SetHeading(h)`
    SetHeading(f32),
    /// `Mob:SetFlyMode(mode)`
    SetFlyMode(i8),
    /// `Client:SendWebLink(site)`: OP_Weblink, nothing for an empty site
    WebLink(String),
    /// `EntityList:FilteredMessageClose(sender, skip_sender, dist, type, filter, text)`: to the clients near
    /// this mob whose filter shows it
    FilteredMessageClose {
        skip_sender: bool,
        dist: f32,
        typ: u32,
        filter: i32,
        text: String,
    },
    /// `Client:FilteredMessage(sender, type, filter, text)`: shown unless the client's filter hides it
    FilteredMessage {
        sender: u32,
        typ: u32,
        filter: i32,
        text: String,
    },
    /// `Mob:SendAppearanceEffect(parm1..5[, client])`: in slot 0, not on the ground
    AppearanceEffect {
        parms: [u32; 5],
        to: Option<u32>,
    },
    /// `eq.fly_mode(mode)` (QuestManager::FlyMode): the FlyMode appearance to everyone, then the mode
    FlyMode(i8),
    /// `NPC:AddAISpell(priority, spell, type, mana_cost, recast_delay, resist_adjust[, min_hp, max_hp])`
    AddAiSpell {
        priority: i16,
        spell_id: u16,
        kind: u32,
        mana_cost: i16,
        recast_delay: i32,
        resist_adjust: i16,
        min_hp: i8,
        max_hp: i8,
    },
    /// `NPC:RemoveAISpell(spell)`
    RemoveAiSpell(u16),
    /// `Mob:CopyHateList(to)`: every entry goes to the NPC `to` (a client gets nothing)
    CopyHateList(u32),
    /// `Mob:SetInvisible(state)` (0 is visible)
    SetInvisible(u8),
    /// `Mob:BuffFadeByEffect(effect[, slot_to_skip])`
    BuffFadeByEffect {
        effect: i32,
        skip: Option<usize>,
    },
    /// `Client:SetGM(on)`
    SetGm(bool),
    /// `NPC:SetWaypointPause()`: the pause of the current waypoint starts (`NPC::SetWaypointPause`)
    SetWaypointPause,
    /// `NPC:SetNPCAggro(on)`: the NPC scans for other NPCs to fight (`npc_aggro`)
    SetNpcAggro(bool),
    /// `Mob:ProcessSpecialAbilities("id,value^...")`: the abilities are replaced
    ProcessSpecialAbilities(String),
    /// `Mob:SetTargetable(on)`
    SetTargetable(bool),
    /// `NPC:SetGrid(grid)`
    SetGrid(i32),
    /// `NPC:PauseWandering(seconds)` (below 1: until resumed)
    PauseWandering(i32),
    /// `Mob:Kill()`: `Death(this, 0, SPELL_UNKNOWN, HandtoHand)` of an NPC
    Kill,
    /// `Mob:ChangeTexture(texture)`: the field only
    ChangeTexture(u8),
    /// `NPC:SetFollowID(id)`: the field only
    SetFollowId(u32),
    /// `Mob:StopNavigation()`
    StopNavigation,
    /// `Client:SetEndurance(endurance)`
    SetEndurance(i64),
    /// `Client:SetBaseGender(gender)`: the profile only
    SetBaseGender(u8),
    /// `Mob:SetGender(gender)`: an illusion with the gender and the race
    SetGender(u8),
    /// `Client:PlayMP3(file)`
    PlayMp3(String),
    /// `Client:SendColoredText(color, message)`
    ColoredText {
        color: u32,
        msg: String,
    },
    /// `Client:AddExpeditionLockout(expedition, event, seconds[, uuid])`
    AddDzLockout {
        expedition: String,
        event: String,
        seconds: u32,
        uuid: String,
    },
    /// `Client:Disconnect()`
    Disconnect,
    /// `Mob:SetCurrentWP(wp)`
    SetCurrentWP(i32),
    /// `NPC:ResumeWandering()`
    ResumeWandering,
    /// `Mob:NavigateTo(x, y, z)` (by the running state), `Mob:RunTo` (run Some(true)), `Mob:WalkTo`
    NavigateTo {
        x: f32,
        y: f32,
        z: f32,
        run: Option<bool>,
    },
    /// `Mob:BuffFadeAll()`
    BuffFadeAll,
    /// `Mob:BuffFadeBySpellID(spell_id)`
    BuffFadeBySpell(u32),
    /// `Mob:ChangeRace(race)`: the field only, no illusion packet
    ChangeRace(u16),
    /// `Mob:ChangeGender(gender)`: the field only, no packet
    ChangeGender(u8),
    /// `NPC:AI_SetRoambox(distance, max_x, min_x, max_y, min_y[, delay, min_delay])`
    SetRoambox {
        distance: f32,
        max_x: f32,
        min_x: f32,
        max_y: f32,
        min_y: f32,
        delay: u32,
        min_delay: u32,
    },
    /// `eq.follow(entity_id[, distance])`: `Mob::SetFollowID` and `SetFollowDistance(distance^2)`
    Follow {
        target: u32,
        distance: i32,
    },
    /// `eq.stop_follow()`: `Mob::SetFollowID(0)`
    StopFollow,
    /// `Mob:SetBodyType(type[, overwrite_orig])`
    SetBodyType {
        bodytype: u8,
        overwrite_orig: bool,
    },
    /// `Mob:ChangeSize(size[, unrestricted])`
    ChangeSize {
        size: f32,
        unrestricted: bool,
    },
    /// `Mob:SetRace(race_id)`: `SendIllusionPacket` with only the race
    SetRace(u16),
    /// `Mob:SetTexture(texture)`: `SendIllusionPacket` with the race it has and the texture
    SetTexture(u8),
    /// `Mob:FaceTarget([mob])`: turn toward the mob (none: the mob's target)
    FaceTarget(Option<u32>),
    /// A table-driven setter (`get_api.rs`): the Lua name and the numeric arguments of the call
    Set {
        key: &'static str,
        args: [f64; 4],
    },
    /// `NPC:SetNPCFactionID(id)`
    SetNpcFaction(i32),
    /// `Mob:TryMoveAlong(distance, angle[, send])`
    TryMoveAlong {
        distance: f32,
        angle: f32,
    },
    /// `Mob:DoMeleeSkillAttackDmg(other, weapon_damage, skill[, chance_mod[, focus[, can_riposte]]])`
    MeleeSkillAttack {
        target: u32,
        weapon_damage: i32,
        skill: i32,
        chance_mod: i32,
        focus: i32,
        can_riposte: bool,
    },
    /// `Client:SetGMStatus(status)`: the account's status is saved, then read back (`Client::SetGMStatus`)
    SetGmStatus(i32),
    /// `Client:UpdateAdmin([from_database])` (`Client::UpdateAdmin`)
    UpdateAdmin(bool),
    /// `Client:QuestReadBook(text, type)`: the text in a book window (`Client::QuestReadBook`)
    QuestReadBook {
        text: Vec<u8>,
        ty: u8,
    },
    /// `Client:ReadBookByName(name, type)`: a row of `books` in a book window (`Client::ReadBookByName`)
    ReadBookByName {
        name: String,
        ty: u8,
    },
    /// `Client:ResetTrade()`: the coin and items of the trade window go back (`Client::ResetTrade`)
    ResetTrade,
    /// `Mob:ProjectileAnimation(to, item_id[, is_arrow[, speed[, angle[, tilt[, arc]]]]])`: 0 is the default
    ProjectileAnimation {
        to: u32,
        item_id: u32,
        is_arrow: bool,
        speed: f32,
        angle: f32,
        tilt: f32,
        arc: f32,
    },
    /// `Mob:DoArcheryAttackDmg(other[, range_weapon[, ammo[, weapon_damage[, chance_mod[, focus]]]]])` and
    /// `Mob:DoThrowingAttackDmg(other[, range_weapon[, item[, ...]]])`: the items by item id (0 = none)
    RangedAttackDmg {
        target: u32,
        throwing: bool,
        range_id: u32,
        ammo_id: u32,
        weapon_damage: i32,
        chance_mod: i32,
        focus: i32,
    },
    /// `Client:ResetAlternateAdvancementRank(aa_id)` (`Client::ResetAlternateAdvancementRank`)
    ResetAaRank(i32),
    /// `Client:SendOPTranslocateConfirm(caster, spell_id)` (`Client::SendOPTranslocateConfirm`)
    TranslocateConfirm {
        caster: u32,
        spell_id: u16,
    },
    /// `Client:UpdateGroupAAs(points, type)`: group (0) or raid (1) leadership points (`Client::UpdateGroupAAs`)
    UpdateGroupAas {
        points: i32,
        kind: u32,
    },
    /// `Client:DialogueWindow(markdown)` / `DiaWind` (`DialogueWindow::Render`)
    DialogueWindow(String),
    /// `Client:SendGMCommand(message[, ignore_status])`: the command runs as if the client typed it
    GmCommand {
        message: String,
        ignore_status: bool,
    },
    /// `Client:Fling([value,] x, y, z[, ignore_los[, clip_through_walls]])` (`Client::Fling`)
    Fling {
        value: f32,
        pos: [f32; 3],
        ignore_los: bool,
        clip_through_walls: bool,
        calculate_speed: bool,
    },
    /// `Bot:Escape()` (`Bot::Escape`)
    BotEscape,
    /// `Bot:SendSpellAnim(target_id, spell_id)` (`Bot::SendSpellAnim`)
    BotSpellAnim {
        target: u16,
        spell: u16,
    },
    /// `Bot:Camp([save_to_database])` (`Bot::Camp`)
    BotCamp {
        save: bool,
    },
    /// `Client:AddEXP(exp, conlevel)`: `Client::AddEXP(Quest, exp, conlevel)`, the con level of the kill for the experience
    /// formulas (0xFF: none, what `AddEXP(exp)` gives)
    AddExpCon {
        exp: u32,
        conlevel: u8,
        /// `resexp`: resurrection experience (no rate, modifiers or AA split)
        resexp: bool,
    },
    /// `Client:CampAllBots([class_id])` (`Bot::BotOrderCampAll`): every bot of the client's (of the class, when given)
    BotCampAll {
        class_id: u8,
    },
    /// `Bot:Sit()` and `Bot:Stand()` (`Bot::Sit`, `Bot::Stand`)
    BotSit {
        sit: bool,
    },
    /// `Bot:OwnerMessage(text)` (`Bot::OwnerMessage`) and `Bot:RaidGroupSay(text)` (`Mob::RaidGroupSay` of the bot)
    BotOwnerMessage(String),
    BotRaidGroupSay(String),
    /// `Bot:SetExpansionBitmask(mask)` (`Bot::SetExpansionBitmask`: the AAs are loaded again)
    BotSetExpansionBitmask(i32),
    /// `Bot:AddBotItem(slot, item_id, charges, attuned, augments)` (`Bot::AddBotItem`): saved in the slot and put on
    BotAddItem {
        slot: u16,
        item_id: u32,
        charges: i16,
        attuned: bool,
        augments: [u32; 6],
    },
    /// `Bot:RemoveBotItem(item_id)` (`Bot::RemoveBotItem`)
    BotRemoveItem(u32),
    /// `Bot:ApplySpell`, `ApplySpellGroup`, `ApplySpellRaid` (`Bot::ApplySpell`) and `SetSpellDuration`, ...`Group`,
    /// ...`Raid` (`Bot::SetSpellDuration`, with `set_duration`): `kind` 0 solo, 1 group, 2 raid
    BotApplySpell {
        spell: i32,
        duration: i32,
        level: i32,
        kind: u8,
        allow_pets: bool,
        raid_group_only: bool,
        set_duration: bool,
    },
    /// `Bot:DeleteBot()` (`Bot::DeleteBot`), `Bot:ReloadBotSpells()` (`AI_AddBotSpells`) and `Bot:ReloadBotSpellSettings()`
    /// (`LoadBotSpellSettings`): `what` 0, 1, 2
    BotReload {
        what: u8,
    },
    /// `Bot:GetSpellRecastTimer` and its siblings (the owner is told of a bad id), `Set...Timer` and `Clear...Timer`:
    /// `op` 0 get (the message only), 1 set, 2 clear; `kind` 0 spell recast, 1 discipline reuse, 2 item reuse; `id` the
    /// spell or item (0: all); `value` the delay in ms (0: the spell's or item's own)
    BotTimer {
        op: u8,
        kind: u8,
        id: u32,
        value: u32,
    },
    /// `Mob:SpellEffect(caster, spell_id, partial)`: the spell's buff and effects on the mob at `partial`
    /// percent (no resist, no action packet); caster 0 is the mob itself
    SpellEffect {
        caster: u32,
        spell: u32,
        partial: f32,
    },
    /// `Zone:ShowZoneGlobalLoot(client)`: the global loot window to the client (`Zone::ShowZoneGlobalLoot`)
    ShowZoneGlobalLoot,
    /// `Client:ShowZoneShardMenu()` (`Client::ShowZoneShardMenu`)
    ShowZoneShardMenu,
    /// `Client:UseAugmentContainer(container_slot)`: the sealer bag in that slot combines (`Client::UseAugmentContainer`)
    UseAugmentContainer(i32),
    /// `Client:LockSharedTask(lock)` / `EndSharedTask([send_fail])`: world is asked about the client's shared task
    SharedTaskLockEnd {
        end: bool,
        flag: bool,
    },
    /// `Client:SetEXP(exp, aa_exp[, resexp])` (`Client::SetEXP` with ExpSource::Quest)
    SetExp {
        exp: u64,
        aa_exp: u64,
        resexp: bool,
    },
    /// `Client:SetBindPoint(to_zone, to_instance, x, y, z, heading)` (`Client::SetBindPoint2`)
    SetBindPoint2 {
        to_zone: i32,
        to_instance: u32,
        loc: [f32; 4],
    },
    /// `NPC:MoveTo(x, y, z, h, save_guard)` / `eq.move_to`: the NPC walks there (`NPC::MoveTo`)
    MoveTo {
        pos: [f32; 4],
        save_guard: bool,
    },
}

/// What a script reads about a dynamic zone (the Expedition object's getters).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DzInfo {
    pub name: String,
    pub leader: String,
    pub zone_id: u32,
    pub instance_id: u32,
    pub version: u32,
    pub min_players: u32,
    pub max_players: u32,
    pub seconds_remaining: u32,
    pub locked: bool,
    /// name and character id of each member
    pub members: Vec<(String, u32)>,
    /// the event names of its lockouts, expired ones too
    pub lockouts: Vec<String>,
    /// the uuid, and the seconds each lockout has left (`Expedition:GetLockouts`)
    pub uuid: String,
    pub lockout_secs: Vec<(String, u32)>,
}

/// What a script asks of the dynamic zone database (answered at once: the script uses the answer).
#[derive(Clone, Debug, PartialEq)]
pub enum ExpCall {
    Create {
        requester: u32,
        character_id: u32,
        character_name: String,
        gm: bool,
        zone: String,
        version: i32,
        duration: u32,
        name: String,
        min_players: u32,
        max_players: u32,
        /// `disable_messages`: no request or "available" messages to the leader
        disable_messages: bool,
    },
    Info(u32),
    Exists(u32),
    ByCharacter(u32),
    ByZoneInstance {
        zone: u32,
        instance: u32,
    },
    /// `Client:CreateExpeditionFromTemplate(template_id)`: an expedition from a `dynamic_zone_templates` row
    CreateFromTemplate {
        requester: u32,
        character_id: u32,
        character_name: String,
        gm: bool,
        template_id: u32,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExpReply {
    /// the dynamic zone id (0 = none)
    pub id: u32,
    pub info: Option<DzInfo>,
}

/// A location table of a dynamic zone description: `{zone = name or id, x, y, z, h}`
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DzLocArg {
    pub zone: String,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub h: f32,
}

/// What a script changes in a dynamic zone (applied by the zone after the event).
#[derive(Clone, Debug, PartialEq)]
pub enum DzOpKind {
    AddLockout {
        event: String,
        seconds: u32,
    },
    /// `Expedition:AddReplayLockoutDuration(seconds[, members_only])`: seconds added to the
    /// lockout (a negative number shortens it)
    AddLockoutDuration {
        event: String,
        seconds: i32,
        members_only: bool,
    },
    /// locked, then the lock message (0 none, 1 closing, 2 trial begun) and its colour
    SetLocked(bool, u8, u32),
    SetReplayOnJoin(bool),
    /// `Expedition:RemoveLockout(event)`
    RemoveLockout(String),
    /// `Expedition:UpdateLockoutDuration(event, seconds[, members_only])`: the lockout of the event lasts `seconds` from its start
    UpdateLockoutDuration {
        event: String,
        seconds: u32,
        members_only: bool,
    },
    /// `Expedition:SetSwitchID(id)`
    SetSwitchId(i32),
    SetCompass {
        zone: String,
        x: f32,
        y: f32,
        z: f32,
    },
    SetSafeReturn {
        zone: String,
        x: f32,
        y: f32,
        z: f32,
        heading: f32,
    },
    SetZoneIn {
        x: f32,
        y: f32,
        z: f32,
        heading: f32,
    },
    RemoveAllMembers,
    SetDuration(u32),
    /// `Expedition:SetLootEventByNPCTypeID` (kind 0) / `SetLootEventBySpawnID` (kind 1)
    SetLootEvent {
        id: u32,
        kind: u8,
        event: String,
    },
}

/// A database call of the instance functions (create_instance and the like), answered at once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstanceCall {
    Create {
        zone: String,
        version: i32,
        duration: u32,
    },
    Destroy(u32),
    SetDuration {
        instance: u32,
        duration: u32,
    },
    IdOf {
        zone: String,
        character: u32,
        version: i32,
    },
    TimerSeconds(u32),
    Version(u32),
    ZoneId(u32),
    Assign {
        instance: u32,
        character: u32,
    },
    AssignGroup {
        instance: u32,
        character: u32,
    },
    AssignRaid {
        instance: u32,
        character: u32,
    },
    Remove {
        instance: u32,
        character: u32,
    },
    RemoveAll(u32),
    /// 1 = the character is assigned to the instance
    CheckByChar {
        instance: u32,
        character: u32,
    },
}

/// Whose data bucket: the non-zero ids of the key (`DataBucketKey`); all zero = a global bucket.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BucketScope {
    pub account_id: u32,
    pub character_id: u32,
    pub npc_id: u32,
    pub bot_id: u32,
    pub zone_id: u32,
    pub instance_id: u32,
}

/// What a script asks of the data tables (answered at once: the script uses the answer).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataCall {
    /// `GetBucket` / `get_data`: the value ("" = none)
    BucketGet { scope: BucketScope, key: String },
    /// `GetBucketExpires`: the unix time the bucket runs out as text ("" = no such bucket)
    BucketExpires { scope: BucketScope, key: String },
    /// `GetBucketRemaining`: the seconds left as text ("0" = no such bucket)
    BucketRemaining { scope: BucketScope, key: String },
    /// `SetBucket` / `set_data`: `expires` is seconds or "30m", "1h" ... ("" = never)
    BucketSet {
        scope: BucketScope,
        key: String,
        value: String,
        expires: String,
    },
    /// `DeleteBucket` / `delete_data`: "1" when something was deleted
    BucketDelete { scope: BucketScope, key: String },
    /// `GetGlobal`: the quest global visible to this npc / character / zone (None = undefined)
    GlobalGet {
        name: String,
        npc_id: u32,
        char_id: i32,
        zone_id: u32,
    },
    /// `SetGlobal` after the options were applied; `duration` is the format of QGVarDuration
    GlobalSet {
        name: String,
        value: String,
        npc_id: u32,
        char_id: i32,
        zone_id: u32,
        duration: String,
    },
    /// `eq.get_item_name(item_id)`
    ItemName { item_id: u32 },
    /// `eq.get_char_name_by_id` / `get_char_id_by_name` / `get_guild_id_by_char_id` / `get_guild_name_by_id` /
    /// `get_group_id_by_char_id` / `get_raid_id_by_char_id` / `get_npc_name_by_id` /
    /// `get_clean_npc_name_by_id`: one database lookup, the value as text ("" = none).
    /// `what` names the lookup, `id` is the id, `name` the name for the by-name lookup.
    NameLookup {
        what: &'static str,
        id: u32,
        name: String,
    },
    /// `eq.send_parcel(table)`: the parcel row of `lua_send_parcel`. Answers "slot", a tab and "name" (the new row's slot and the
    /// recipient's name) when the row was written, nothing when the call was refused (no such character, a full
    /// mailbox of `max_items`).
    ParcelInsert {
        name: String,
        character_id: u32,
        item_id: u32,
        quantity: i32,
        augments: [u32; 6],
        from_name: String,
        note: String,
        max_items: i32,
    },
    /// `Client:LearnRecipe(recipe_id)`: the recipe's name when it was learned now (None = unknown
    /// recipe or known already)
    LearnRecipe { char_id: u32, recipe_id: u32 },
    /// `Client:GetAlternateCurrencyValue(currency)`: the saved balance as text
    AltCurrencyValue { char_id: u32, currency_id: u32 },
    /// `Group::AnyMemberHasDzLockout` / `Raid::AnyMemberHasDzLockout` (`raid`): "1" when a member of group
    /// (raid) `id`, in this zone or not, has the unexpired lockout
    MembersHaveDzLockout {
        raid: bool,
        id: u32,
        expedition: String,
        event: String,
    },
    /// `Client:HasExpeditionLockout(expedition, event)`: "1" or "0"
    HasDzLockout {
        char_id: u32,
        expedition: String,
        event: String,
    },
    /// `Client:HasItemOnCorpse(item_id)`: "1" when one of the character's corpses holds the item
    /// or has it in an augment slot
    ItemOnCorpse { char_id: u32, item_id: u32 },
    /// `eq.get_player_buried_corpse_count(char_id)` (buried) / `eq.get_player_corpse_count(char_id)`:
    /// the character's corpse rows
    CorpseCount { char_id: u32, buried: bool },
    /// `eq.bury_player_corpse(char_id)`: ZoneDatabase::GetFirstCorpseID (the oldest unburied) and
    /// BuryCharacterCorpse; the corpse's id, "0" when there is none
    BuryFirstCorpse { char_id: u32 },
    /// `eq.get_characters_in_instance(id)`: the character ids, comma separated
    InstanceCharacters { instance: u32 },
    /// `Database::GetIPExemption(ip)`: the `ip_exemptions` row's amount, None without a row
    IpExemption { ip: String },
    /// `Database::SetIPExemption(ip, amount)`: the row's amount, the row made when missing
    SetIpExemption { ip: String, amount: i32 },
    /// `Saylink::Create(phrase, silent, link_name)`: the phrase's `saylink` row (made when missing)
    /// and the link the client shows as `link_name` and says (or, silent, only sends) the phrase
    /// on a click
    Saylink {
        phrase: String,
        silent: bool,
        link_name: String,
    },
    /// `eq.get_spawn_condition(zone, instance, condition)`: the value as a decimal string
    SpawnConditionGet {
        zone: String,
        instance: u32,
        condition: u16,
    },
    /// `eq.check_name_filter(name)`: Database::CheckNameFilter(name, surname = false), "1" when it passes
    NameFilter { name: String },
    /// `eq.check_title(title_set)` of a character: "1" when it has that title set
    TitleCheck { char_id: u32, title_set: i32 },
    /// `eq.enable_title(title_set)`: the title set is given (not twice)
    TitleEnable { char_id: u32, title_set: i32 },
    /// `Client:KeyRingCheck(item_id)`: "1" when the character's key ring has it
    KeyRingCheck { char_id: u32, item_id: u32 },
    /// `Client:KeyRingAdd(item_id)`: "1" when it was added
    KeyRingAdd { char_id: u32, item_id: u32 },
    /// `Client::KeyRingLoad` / `GetKeyRing`: the item ids, ascending, comma separated
    KeyRingList { char_id: u32 },
    /// `Client:GetExpeditionLockouts` / `GetLockoutExpeditionUUID` / `eq.get_expedition_lockout*_by_char_id`: the
    /// character's unexpired lockouts, one per line: expedition, event, seconds left and uuid, tab separated
    DzLockouts { char_id: u32 },
    /// `Client:KeyRingClear()`: "1" when the delete ran
    KeyRingClear { char_id: u32 },
    /// `Client:KeyRingRemove(item_id)`: "1" when the delete ran
    KeyRingRemove { char_id: u32, item_id: u32 },
    /// `DelGlobal` / `eq.delete_global`
    GlobalDelete {
        name: String,
        npc_id: u32,
        char_id: i32,
        zone_id: u32,
    },
    /// `eq.get_qglobals`: every unexpired global visible to the npc type / character / zone (0 =
    /// none given), the npc's first, then the character's, then the zone's; answered as
    /// `name\0value\0name\0value...`
    GlobalsAll {
        npc_id: u32,
        char_id: i32,
        zone_id: u32,
    },
    /// `Client:GetGuildPublicNote`: the character's note of `guild_members` (`Client::GetGuildPublicNote`)
    GuildPublicNote { char_id: u32 },
    /// `eq.get_dz_task_id()`: the task of the shared task that has this dynamic zone (TaskManager::GetCurrentDzTaskID)
    DzTaskId { dz_id: u32 },
}

/// What `QuestHost::spawn_slot` answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnSlot {
    /// `unique_spawn`: this NPC of the type is there already (nothing is spawned)
    Existing(u32),
    /// the id the new NPC gets
    Reserved(u32),
    /// the type cannot be loaded: the call answers nil and spawns nothing
    Refused,
}

/// Which connection a script's `Database` uses.
#[derive(Clone, Debug, PartialEq)]
pub enum SqlConn {
    Default,
    Content,
    Custom {
        host: String,
        user: String,
        pass: String,
        name: String,
        port: u32,
    },
}

/// One bound parameter of a statement (a Lua value).
#[derive(Clone, Debug, PartialEq)]
pub enum SqlParam {
    Null,
    Bool(bool),
    Num(f64),
    Str(Vec<u8>),
}

/// One cell of a result row (numbers for the small numeric columns, text for the rest, as the C++).
#[derive(Clone, Debug, PartialEq)]
pub enum SqlVal {
    Null,
    Num(f64),
    Str(Vec<u8>),
}

/// The connection of one `Database` object (`QuestDB`), shared by its statements.
pub trait SqlSession {
    /// `Database:prepare`. `Err` is the text the script's error carries.
    fn prepare(&self, query: &str) -> Result<(), String>;
    /// `execute(args)`.
    fn execute(&self, query: &str, params: Vec<SqlParam>) -> Result<SqlReply, String>;
    /// `Database:close`: a connection of the object's own ends here, the server's stays.
    fn close(&self) {}
}

/// What an executed statement gave back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SqlReply {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<SqlVal>>,
    pub affected: u64,
    pub insert_id: u64,
}

pub trait QuestHost {
    /// A handler may have appeared (registration, reload, a script defining an `event_*` function):
    /// cached `HasQuestSub` answers of "none" are stale.
    fn handlers_changed(&self) {}
    /// `EntityList:FindDoor(door_id)` (None = no such door).
    /// The ids of the doors of the zone, in id order (`EntityList:GetDoorsList`).
    fn door_ids(&self) -> Vec<u32> {
        vec![]
    }
    fn door_info(&self, _door_id: u32) -> Option<DoorInfo> {
        None
    }
    /// `Mob::IsInvisible(other)`: `me` is invisible to `other`.
    fn is_invisible_to(&self, _me: u32, _other: u32) -> bool {
        false
    }
    /// `Zone::IsSpellBlocked(spell_id, location)`
    fn zone_spell_blocked(&self, _spell_id: u32, _at: [f32; 3]) -> bool {
        false
    }
    /// A `Lua_Zone` getter of the running zone (None = not bound).
    fn zone_field(&self, _name: &str) -> Option<ItemVal> {
        None
    }
    /// A `Lua_Spell` getter of a spell (`index` is the effect, class or component slot).
    fn spell_field(&self, _spell_id: u32, _name: &str, _index: usize) -> Option<ItemVal> {
        None
    }
    /// A `Lua_Item` getter of an item (None = no such item or getter).
    fn item_field(&self, _item_id: u32, _name: &str) -> Option<ItemVal> {
        None
    }
    /// `Mob:GetEntityVariable` (None = not set): kept by the host for the life of the mob.
    fn entity_var(&self, _id: u32, _name: &str) -> Option<String> {
        None
    }
    /// `Mob:SetEntityVariable`.
    fn set_entity_var(&self, _id: u32, _name: &str, _value: &str) {}
    /// `Mob:DeleteEntityVariable`: whether it existed.
    fn delete_entity_var(&self, _id: u32, _name: &str) -> bool {
        false
    }

    /// `Zone::GetVariable` (None = not set): the zone's variable store, shared with the GM commands.
    fn zone_var(&self, _name: &str) -> Option<String> {
        None
    }
    /// `Zone::SetVariable` (an empty name is ignored by the caller).
    fn set_zone_var(&self, _name: &str, _value: &str) {}
    /// `Zone::DeleteVariable`: whether it existed.
    fn delete_zone_var(&self, _name: &str) -> bool {
        false
    }
    /// `Mob:GetEntityVariables`: the names, sorted (a std::map upstream).
    fn entity_var_names(&self, _id: u32) -> Vec<String> {
        vec![]
    }
    /// `Mob:ClearEntityVariables`: whether there was any.
    fn clear_entity_vars(&self, _id: u32) -> bool {
        false
    }
    /// `Zone::ClearVariables`: whether there was any.
    fn clear_zone_vars(&self) -> bool {
        false
    }
    /// `Zone::GetVariables`: the names, in the store's order.
    fn zone_var_names(&self) -> Vec<String> {
        vec![]
    }

    fn data_call(&self, _call: DataCall) -> Option<String> {
        None
    }
    /// `BotDatabase::GetBot{Class,Gender,Level,Name,Race}ByID`: the row of `bot_data`, None for no bot
    fn bot_row(&self, _bot_id: u32) -> Option<BotRow> {
        None
    }
    /// `BotDatabase::GetBotIDsByCharacterID(character_id, class_id)` (class 0: every class)
    fn bot_ids(&self, _character_id: u32, _class_id: u8) -> Vec<u32> {
        vec![]
    }
    /// A script makes a `Database`: with `own` a new connection, else the one the server's scripts share.
    fn sql_open(&self, _conn: SqlConn, _own: bool) -> Result<Rc<dyn SqlSession>, String> {
        Err("Failed to connect to db type [0]".into())
    }
    /// The outermost handler returned: what it left open on a shared connection is rolled back.
    fn sql_end_event(&self) {}
    /// The expedition functions that read or create (see ExpCall).
    fn expedition_call(&self, _call: ExpCall) -> ExpReply {
        ExpReply::default()
    }
    /// The instance functions: the result is the instance id, a count or a flag by call (0 = nothing).
    fn instance_call(&self, _call: InstanceCall) -> u32 {
        0
    }
    /// `Mob::GetItemBonuses` (0), `GetSpellBonuses` (1), `GetAABonuses` (2) of a mob; None: no such mob.
    fn stat_bonuses(&self, _id: u32, _kind: u8) -> Option<Rc<eq_formulas::StatBonuses>> {
        None
    }
    /// `zone->GetShortName()`.
    fn zone_short_name(&self) -> String;
    /// `zone->GetInstanceVersion()`.
    fn instance_version(&self) -> u32;
    /// `zone->IsLoaded()` (player scripts are only looked up once the zone is loaded).
    fn zone_loaded(&self) -> bool;
    /// `Inventory:GetItem(slot[, bag_index])` of a client (the live inventory); None: no item.
    fn client_item_at(&self, _client: u32, _slot: i16, _bag: Option<u8>) -> Option<SlotItem> {
        None
    }
    /// `Bot:GetBotItem(slot)` / `GetItemAt(slot)`: the item a bot holds in a slot (`Bot::GetInv`); None: no item.
    fn bot_item_at(&self, _bot: u32, _slot: i16) -> Option<SlotItem> {
        None
    }
    /// `GetClassIDName(class, level)` (the title by level).
    fn class_name_level(&self, class: u8, _level: u8) -> String {
        self.class_name(class)
    }
    /// `quest::varlink(item_id, ...)`: the item's chat link ("" for an unknown item).
    fn item_link(&self, _item_id: u32) -> String {
        String::new()
    }
    /// `Mob::FindGroundZ(x, y, z_offset)` of an entity: the best z on the zone map or BEST_Z_INVALID.
    fn find_ground_z(&self, _id: u32, _x: f32, _y: f32, _z_offset: f32) -> f32 {
        -999_999.0
    }
    /// A client's LDoN counters from its profile, by theme GUK, MIR, MMC, RUJ, TAK: (wins, losses,
    /// points). None for no such client.
    fn client_ldon_stats(&self, _client: u32) -> Option<LdonStats> {
        None
    }
    /// `Mob::CheckLosFN`: from mob `id` to another mob (its position and size) or to a point with
    /// a size; false without a zone map.
    fn check_los(&self, _id: u32, _to: LosTarget) -> bool {
        false
    }
    /// `Client::CountItem(item_id)` on the live inventory (a stack counts its charges).
    fn client_count_item(&self, _client: u32, _item_id: u32) -> u32 {
        0
    }
    /// `Client::GetSTR` .. `GetCHA` (0 STR, 1 STA, 2 DEX, 3 AGI, 4 INT, 5 WIS, 6 CHA): the base plus the item bonuses
    fn client_stat(&self, _client: u32, _stat: usize) -> i32 {
        0
    }
    /// `Mob::GetDefaultRaceSize(race, gender)` (GetRaceGenderDefaultHeight).
    fn default_race_size(&self, _race: i32, _gender: i32) -> f32 {
        6.0
    }
    /// `Client::TakeMoneyFromPP(copper, update_client)`: whether the purse (less what this event
    /// already took) holds `copper`; when it does the take is queued.
    fn client_take_money(&self, _client: u32, _copper: u64, _update_client: bool) -> bool {
        false
    }
    /// `Client::CanHaveSkill`: the client's class has a cap above 0 for the skill.
    fn client_can_have_skill(&self, _client: u32, _skill: u32) -> bool {
        false
    }
    /// `Client::GetModCharacterFactionLevel(faction_id)`
    fn client_mod_faction_level(&self, _client: u32, _faction: i32) -> i32 {
        0
    }
    /// The spell book, gems and disciplines of a client (`MemmedCount`, `HasSpellScribed`, ...).
    fn client_spells(&self, _client: u32) -> ClientSpells {
        ClientSpells::default()
    }
    /// `GetSpellName(spell_id)`; None for a spell that does not exist
    fn spell_name(&self, _spell_id: u32) -> Option<String> {
        None
    }
    /// A live read of one mob by name: the zone matches the key (`None`: not known for this mob).
    fn mob_get(&self, _id: u32, _key: &'static str, _args: [f64; 2]) -> Option<f64> {
        None
    }
    /// `mob_get` for a getter that answers a list of numbers.
    fn mob_get_list(&self, _id: u32, _key: &'static str) -> Option<Vec<u32>> {
        None
    }
    /// `mob_get` for a getter that answers text.
    fn mob_get_str(&self, _id: u32, _key: &'static str, _args: [f64; 2]) -> Option<String> {
        None
    }
    /// The answer to a `MobQuery` about the mob `id` (0 when it cannot be answered).
    fn mob_query(&self, _id: u32, _q: MobQuery) -> i64 {
        0
    }
    /// command_dispatch's answer for a client's GM command before it runs: 0 runs, -1 refused, -2 not a
    /// command; None when the zone cannot tell yet (the commands are not loaded).
    fn gm_command_check(&self, _client: u32, _message: &str, _ignore_status: bool) -> Option<i32> {
        None
    }
    /// The spawn points of the zone (`EntityList:GetSpawnList`) and one by its spawn2 id.
    fn spawn_ids(&self) -> Vec<u32> {
        Vec::new()
    }
    fn spawn_info(&self, _spawn2_id: u32) -> Option<SpawnInfo> {
        None
    }
    /// `InventoryProfile::CalcSlotId(a)` (0), `CalcSlotId(a, b)` (1), `CalcBagIdx(a)` (2), `CalcSlotFromMaterial(a)`
    /// (3), `CalcMaterialFromSlot(a)` (4): the slot arithmetic of the inventory.
    fn inventory_calc(&self, _kind: u8, _a: i32, _b: i32) -> i32 {
        0
    }
    /// A corpse by entity id.
    fn corpse_info(&self, _id: u32) -> Option<CorpseInfo> {
        None
    }
    /// The objects of the zone by entity id (`EntityList:GetObjectList`) and one of them.
    fn object_ids(&self) -> Vec<u32> {
        Vec::new()
    }
    fn object_info(&self, _id: u32) -> Option<ObjectInfo> {
        None
    }
    /// `IsBeneficialSpell(spell_id)` (false for a spell that does not exist)
    fn spell_is_beneficial(&self, _spell_id: u32) -> bool {
        false
    }
    /// `Client::MaxSkill(skill)` at the level the client is at (0 = it cannot have the skill)
    fn client_max_skill(&self, _client: u32, _skill: u32) -> u32 {
        0
    }
    /// `Client::GetFactionLevel` with these arguments (FACTION_VALUE; 5 = indifferently).
    fn client_faction_level(&self, _client: u32, _args: FactionArgs) -> i32 {
        5
    }
    /// `eq.spawn2` / `unique_spawn` while the script runs: the entity id the new NPC will have
    /// (reserved now, the NPC is made when the actions are applied), or for `unique` an NPC of that
    /// type that exists or is already on its way. None: no id (the script gets a null NPC).
    fn spawn_slot(&self, _npc_type: u32, _unique: bool) -> Option<SpawnSlot> {
        None
    }
    /// An entity id for a door or object a script creates (made when the actions are applied); 0: none
    fn reserve_entity_id(&self) -> u32 {
        0
    }
    /// `content_db.LoadNPCTypesData(id)->name`; `None` when the npc_types row does not exist.
    fn npc_type_name(&self, npc_type_id: u32) -> Option<String>;
    /// `npc->GetNPCTypeID()` for a spawned NPC entity (0 for anything else).
    fn npc_type_id(&self, entity_id: u32) -> u32;
    /// Monotonic milliseconds; quest timers (`eq.set_timer`) are measured against it.
    fn now_ms(&self) -> u64;
    /// `IsValidSpell(id)`.
    fn is_valid_spell(&self, spell_id: u32) -> bool;

    fn mob_name(&self, id: u32) -> String;
    fn mob_hp(&self, id: u32) -> i64;
    fn mob_level(&self, id: u32) -> i32;
    /// `Mob:Say(msg[, language])`.
    fn mob_say(&self, id: u32, msg: &str, language: Option<u8>);
    /// `Mob:Shout(msg[, language])`.
    fn mob_shout(&self, id: u32, msg: &str, language: Option<u8>);
    fn mob_emote(&self, id: u32, msg: &str);
    /// `Mob:Message(type, msg)` (a client gets a chat line of that color/type).
    fn mob_message(&self, id: u32, msg_type: u32, msg: &str);
    /// `Client:AddEXP(exp)` (ExpSource::Quest).
    fn client_add_exp(&self, id: u32, exp: u32);
    fn client_summon_item(&self, id: u32, item: &SummonItem);
    fn task_selector(&self, client_id: u32, mob_id: u32, tasks: &[u32], ignore_cooldown: bool) {
        let _ = (client_id, mob_id, tasks, ignore_cooldown);
    }
    fn assign_task(
        &self,
        client_id: u32,
        mob_id: u32,
        task_id: u32,
        enforce_level_requirement: bool,
    ) {
        let _ = (client_id, mob_id, task_id, enforce_level_requirement);
    }

    /// The snapshot of one entity (None when it is not in the zone).
    fn mob_info(&self, _id: u32) -> Option<MobInfo> {
        None
    }
    /// [`QuestHost::mob_info`] behind an `Rc`: what the script API reads, once per call on an
    /// entity. A host that keeps its snapshot as `Rc<MobInfo>` answers this without a copy; the
    /// default copies, as `mob_info` does.
    fn mob(&self, id: u32) -> Option<Rc<MobInfo>> {
        self.mob_info(id).map(Rc::new)
    }
    /// Every entity of a kind in the zone (entity list calls).
    fn entities(&self, _kind: EntKind) -> Vec<EntRef> {
        vec![]
    }
    /// `Client:HasItem(item_id)`: the client carries that item (worn, bags, cursor).
    fn client_has_item(&self, _id: u32, _item_id: u32) -> bool {
        false
    }
    /// `Lua_Inventory::HasItem(item_id, quantity, where)` of a client: the slot found or -1
    /// (EQ::InventoryProfile::HasItem on the live inventory).
    fn client_inv_has_item(&self, _id: u32, _item_id: u32, _quantity: u8, _where: u8) -> i32 {
        -1
    }
    /// `InventoryProfile::HasItemByLoreGroup(loregroup, where)`: the slot, -1 for none
    fn client_inv_has_lore_group(&self, _id: u32, _loregroup: u32, _where: u8) -> i32 {
        -1
    }
    /// A client's bind point `index` (`m_pp.binds[index]`): (zone id, x, y, z, heading).
    fn client_bind(&self, _id: u32, _index: u32) -> Option<(u32, [f32; 4])> {
        None
    }
    /// `ZoneStore::GetZone<name>(zone_id[, slot], version)` (`eq.get_zone_<name>`): a column of the zone
    /// table row, the upstream default when the zone is not there. None: not a name that is bound.
    fn zone_row_field(
        &self,
        _zone_id: u32,
        _version: i32,
        _slot: u8,
        _name: &str,
    ) -> Option<ItemVal> {
        None
    }
    /// `ZoneStore::GetZoneSafeCoordinates(zone_id, version)`.
    fn zone_safe_coords(&self, _zone_id: u32, _version: i32) -> [f32; 4] {
        [0.0; 4]
    }
    /// `ZoneID(short_name)` (0 = unknown).
    fn zone_id_by_name(&self, _name: &str) -> u32 {
        0
    }
    /// `ZoneLongName(zone_id)` (None = unknown).
    /// `ZoneName(zone_id, true)`: the short name of the zone id
    fn zone_short_name_by_id(&self, _zone_id: u32) -> Option<String> {
        None
    }
    /// `zone->zone_weather`: 0 none, 1 raining, 2 snowing
    fn zone_weather(&self) -> i32 {
        0
    }
    fn zone_long_name_by_id(&self, _zone_id: u32) -> Option<String> {
        None
    }
    /// A zone side effect a script asked for.
    fn act(&self, _action: HostAction) {}
    /// `GetRaceIDName(race)`.
    fn race_name(&self, _race: u16) -> String {
        String::new()
    }
    /// `GetClassIDName(class)`.
    fn class_name(&self, _class: u8) -> String {
        String::new()
    }
    /// `Mob::CalculateHeadingToTarget`: the heading (0..512) from one point to another.
    fn heading_angle(&self, _from: [f32; 2], _to: [f32; 2]) -> f32 {
        0.0
    }
    /// The zone's EQ clock: (hour 1..=24, minute).
    fn eq_time(&self) -> (u8, u8) {
        (1, 0)
    }
    /// `eq.get_rule(name)`.
    fn rule(&self, _name: &str) -> Option<String> {
        None
    }
    /// `RuleI/RuleR/RuleB/RuleS.Get(index)`: the value of the `index`-th rule of that kind ('I', 'R', 'B',
    /// 'S') in ruletypes.h order, the C++ enum value the script passes.
    fn rule_at(&self, _kind: char, _index: i64) -> Option<String> {
        None
    }
    /// Zone facts for `eq.get_zone_*`: (zone id, instance id, long name).
    fn zone_ids(&self) -> (u32, u32, String) {
        (0, 0, String::new())
    }
    /// Where script errors go (C++ `LogQuests` + `LogQuestErrors`). Default: stderr.
    /// `eq.log` / `log_combat` / `log_spells`: a line of the log category (`"quests"` for the others)
    fn log_line(&self, category: &str, msg: &str) {
        let _ = category;
        self.log_quest_error(msg);
    }
    /// `eq.debug`: the QuestDebug category at this log level (1 general, 2 detail; any other is dropped)
    fn log_debug(&self, level: i32, msg: &str) {
        let _ = level;
        self.log_line("quest_debug", msg);
    }
    fn log_quest_error(&self, msg: &str) {
        eprintln!("[quests] {}", msg.trim());
    }
    /// Rust-only: true when `quest_timing` wants the time of each event handler (metrics).
    fn timing_on(&self) -> bool {
        false
    }
    /// Rust-only: one handler of `event` (the Lua function name) ran in `script` (the package:
    /// `npc_<type id>`, `global_npc`, `player`, `global_player`, `encounter_<name>`); `failed` when
    /// the script raised an error. Only called when `timing_on`.
    fn quest_timing(&self, script: &str, event: &str, elapsed: std::time::Duration, failed: bool) {
        let _ = (script, event, elapsed, failed);
    }
}

/// What `eq.get_bot_*_by_id` read of a bot's `bot_data` row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BotRow {
    pub class: u8,
    pub gender: u8,
    pub level: u8,
    pub name: String,
    pub race: u16,
}
