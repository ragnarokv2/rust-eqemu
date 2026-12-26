//! The broader Lua surface (zone/lua_mob.cpp, lua_client.cpp, lua_npc.cpp, lua_entity_list.cpp,
//! lua_general.cpp): the Mob/Client/NPC methods and `eq.*` functions the converted quests call most.
//! Reads come from the host's `mob_info` snapshot; changes are `HostAction`s the zone applies after the
//! event returns. A call on a null object returns the type's default, a Client-only method on an NPC
//! is the luabind "nil value" error, like `bindings.rs`.
//!
//! Mob:    GetX GetY GetZ GetHeading GetCleanName ID GetMaxHP GetHPRatio GetRace GetClass GetGender
//!         GetBodyType GetSize GetTarget IsClient IsNPC IsPet IsEngaged IsCorpse CastToClient CastToNPC
//!         CastToMob GetOwner GetHateTop GetHateRandom CountHateList WipeHateList AddToHateList
//!         CalculateDistance GetGrid GetSpawnPointX/Y/Z/H Depop SetHP SetLevel GMMove MoveTo CastSpell
//!         SetAppearance Signal SignalNPC
//! Client: GetGM CharacterID AccountID MovePC GiveCash QuestReward Faction Ding HasItem GotoBind
//! eq:     spawn2 unique_spawn depop depop_all depop_with_timer signal ChooseRandom get_entity_list
//!         say_link silent_say_link set_global get_qglobals delete_global zone_emote world_emote
//!         set_next_hp_event set_next_inc_hp_event get_zone_* debug seconds get_rule split commify
//!         stop_all_timers has_timer attack move_to is_npc_spawned
//! EntityList: GetMobByNpcTypeID IsMobSpawnedByNpcTypeID GetNPCByNPCTypeID GetClientByID GetClientByName
//!         GetNPCList GetClientList GetRandomClient
//! ItemInst: GetID GetCharges GetName IsStackable

mod ent;
mod entity_list;
mod eq;
mod group;
mod inventory;
mod item_inst;
mod raid;
mod spawn;

pub(crate) use ent::add_ent_methods;
pub(crate) use entity_list::EntityList;
pub(crate) use eq::install_eq;
pub(crate) use group::Group;
pub(crate) use inventory::Inventory;
pub(crate) use item_inst::ItemInst;
pub(crate) use raid::Raid;
pub(crate) use spawn::Spawn;

use crate::Inner;
use crate::bindings::Ent;
use crate::host::{
    DataCall, EntKind, EntRef, HostAction, ItemExt, ItemInfo, ItemVal, MobInfo, MobOp, QuestHost,
    SpawnOp,
};
use mlua::{AnyUserData, Lua, UserData, UserDataMethods, Value, Variadic};
use std::rc::{Rc, Weak};

/// `Group:/Raid:DoesAnyMemberHaveExpeditionLockout(expedition, event[, max_check_count])`: some member of the
/// group or raid, in this zone or not, has the lockout (the count is deprecated upstream)
fn any_member_has_lockout(
    host: &Rc<dyn QuestHost>,
    raid: bool,
    id: u32,
    expedition: &str,
    event: &str,
) -> bool {
    id != 0
        && host
            .data_call(DataCall::MembersHaveDzLockout {
                raid,
                id,
                expedition: expedition.to_string(),
                event: event.to_string(),
            })
            .as_deref()
            == Some("1")
}

/// luabind's return_stl_iterator: `for c in list.entries do` works (the table is callable)
pub(crate) fn iterable(lua: &Lua, entries: &mlua::Table) -> mlua::Result<()> {
    let mt = lua.create_table()?;
    let idx = std::cell::Cell::new(0i64);
    mt.set(
        "__call",
        // the table is the first argument: a handle to it kept in here would be a root that keeps
        // the table, this function and the handle alive for good, and the handles run out
        lua.create_function(
            move |_, (this, _state, control): (mlua::Table, Value, Value)| {
                // the control variable is the last element: nil starts again
                let n = if matches!(control, Value::Nil) {
                    0
                } else {
                    idx.get()
                };
                idx.set(n + 1);
                this.get::<Value>(n + 1)
            },
        )?,
    )?;
    entries.set_metatable(Some(mt));
    Ok(())
}

pub(crate) fn npc_stat(i: &MobInfo, name: &str) -> f32 {
    i.npc_stats
        .iter()
        .find(|(k, _)| *k == name)
        .map_or(0.0, |(_, v)| *v)
}

/// `Client::GetIPString`: the dotted address of `GetIP` (in_addr.s_addr, the first octet in the low byte)
fn ip_string(e: &Ent) -> String {
    let ip = e.host.mob_get(e.r.id, "GetIP", [0.0; 2]).unwrap_or(0.0) as u32;
    std::net::Ipv4Addr::from(ip.to_le_bytes()).to_string()
}

pub(crate) fn info(e: &Ent) -> Option<Rc<MobInfo>> {
    if e.r.kind == EntKind::Null {
        None
    } else {
        e.host.mob(e.r.id)
    }
}

/// In a death event `e.corpse` has the dying NPC's id: its entity variables are kept apart under
/// this prefix until the NPC's own are gone
pub const CORPSE_VAR: &str = "\u{1}corpse:";

/// The name `e.corpse` of a death event answers to (the corpse and the dying NPC have one entity id)
pub(crate) fn dying_corpse_name(e: &Ent) -> Option<String> {
    (e.r.kind == EntKind::Corpse)
        .then(|| info(e))
        .flatten()
        .filter(|i| !i.corpse_name.is_empty())
        .map(|i| i.corpse_name.clone())
}

/// `EntityList::npc_list`: the NPCs without the bots (`Bot::IsNPC()` is false; a bot is in `bot_list` and `mob_list`), and
/// without a dying NPC that left a corpse, in its death events (the death code takes it out of `npc_list` and zeroes its id; it
/// stays in `mob_list`)
pub(crate) fn npc_list(h: &Rc<dyn QuestHost>) -> Vec<EntRef> {
    h.entities(EntKind::Npc)
        .into_iter()
        .filter(|r| h.mob(r.id).is_none_or(|i| i.bot_id == 0 && !i.id_zeroed))
        .collect()
}

pub(crate) fn mk(lua: &Lua, host: &Rc<dyn QuestHost>, r: EntRef) -> mlua::Result<AnyUserData> {
    lua.create_userdata(Ent {
        r,
        host: host.clone(),
    })
}

pub(crate) fn null() -> EntRef {
    EntRef {
        id: 0,
        kind: EntKind::Null,
    }
}

/// An entity id as the right kind of script object
pub(crate) fn kind_of(host: &Rc<dyn QuestHost>, id: u32) -> EntRef {
    match host.mob(id).and_then(|i| i.kind) {
        Some(EntKind::Client) => EntRef::client(id),
        Some(EntKind::Corpse) => EntRef::corpse(id),
        Some(EntKind::Npc) => EntRef::npc(id),
        _ => null(),
    }
}

/// the augment keys of an item table (`SummonItemIntoInventory`, `SummonBaggedItems`)
const AUGMENT_KEYS: [&str; 6] = [
    "augment_one",
    "augment_two",
    "augment_three",
    "augment_four",
    "augment_five",
    "augment_six",
];

/// `Client:Fling` and `Bot:Fling`: the speed is worked out from `Fling(x, y, z[, ignore_los[, clip_through_walls]])`,
/// `Fling(value, x, y, z[, ignore_los[, clip_through_walls]])` takes `value` for it.
pub(crate) fn fling_call(e: &Ent, a: Variadic<Value>) -> mlua::Result<()> {
    if e.r.kind != EntKind::Client && !info(e).is_some_and(|i| i.bot_id != 0) {
        return client_only(e, "Fling");
    }
    let f = |i: usize| match a.get(i) {
        Some(Value::Integer(n)) => *n as f32,
        Some(Value::Number(n)) => *n as f32,
        _ => 0.0,
    };
    let b = |i: usize| matches!(a.get(i), Some(Value::Boolean(true)));
    let with_value = matches!(a.get(3), Some(Value::Integer(_) | Value::Number(_)));
    let op = if with_value {
        MobOp::Fling {
            value: f(0),
            pos: [f(1), f(2), f(3)],
            ignore_los: b(4),
            clip_through_walls: b(5),
            calculate_speed: false,
        }
    } else {
        MobOp::Fling {
            value: 0.0,
            pos: [f(0), f(1), f(2)],
            ignore_los: b(3),
            clip_through_walls: b(4),
            calculate_speed: true,
        }
    };
    e.host.act(HostAction::MobOp { id: e.r.id, op });
    Ok(())
}

/// `Client:AddItem(table)`, `NPC:AddItem(item_id, charges[, equip[, augments]])` and `Corpse:AddItem(...)`.
pub(crate) fn add_item(e: &Ent, args: mlua::MultiValue) -> mlua::Result<()> {
    if e.r.kind == EntKind::Npc {
        // NPC:AddItem(item_id, charges[, equip[, aug1 .. aug6]])
        let n = |i: usize| match args.iter().nth(i) {
            Some(Value::Integer(v)) => *v,
            Some(Value::Number(v)) => *v as i64,
            _ => 0,
        };
        let equip = match args.iter().nth(2) {
            Some(Value::Boolean(b)) => *b,
            // the Lua binding's overloads without the flag leave it at the C++ default (true)
            None => true,
            _ => false,
        };
        let item_id = u32::try_from(n(0)).unwrap_or(0);
        if item_id != 0 {
            let mut augments = [0u32; 6];
            for (k, a) in augments.iter_mut().enumerate() {
                *a = u32::try_from(n(3 + k)).unwrap_or(0);
            }
            e.host.act(HostAction::NpcAddItem {
                npc: e.r.id,
                item_id,
                // a script's number is not trusted: it fits the 16 bits of the C++ argument
                charges: u16::try_from(n(1)).unwrap_or(0),
                equip,
                augments,
            });
        }
        return Ok(());
    }
    if e.r.kind == EntKind::Corpse {
        // Corpse:AddItem(item_id, charges[, slot[, aug1 .. aug5]])
        let n = |i: usize| match args.iter().nth(i) {
            Some(Value::Integer(v)) => *v,
            Some(Value::Number(v)) => *v as i64,
            _ => 0,
        };
        e.host.act(HostAction::CorpseOp {
            id: e.r.id,
            op: crate::host::CorpseOp::AddItem {
                item_id: n(0) as u32,
                charges: n(1) as u16,
                slot: n(2) as i16,
                augs: [
                    n(3) as u32,
                    n(4) as u32,
                    n(5) as u32,
                    n(6) as u32,
                    n(7) as u32,
                ],
            },
        });
        return Ok(());
    }
    client_only(e, "AddItem")?;
    let t = match args.into_iter().next() {
        Some(Value::Table(t)) => Some(t),
        _ => None,
    };
    let Some(t) = t else { return Ok(()) };
    let get = |k: &str| t.get::<Option<u32>>(k).ok().flatten();
    let Some(item_id) = get("item_id") else {
        return Ok(());
    };
    let names = [
        "augment_one",
        "augment_two",
        "augment_three",
        "augment_four",
        "augment_five",
        "augment_six",
    ];
    let mut augments = [0u32; 6];
    for (a, n) in augments.iter_mut().zip(names) {
        *a = get(n).unwrap_or(0);
    }
    e.host.act(HostAction::AddItem {
        client: e.r.id,
        item_id,
        charges: i16::try_from(get("charges").unwrap_or(0)).unwrap_or(i16::MAX),
        augments,
        attuned: t
            .get::<Option<bool>>("attuned")
            .ok()
            .flatten()
            .unwrap_or(false),
        // EQ::invslot::slotCursor
        slot: t.get::<Option<i32>>("slot_id").ok().flatten().unwrap_or(33),
    });
    Ok(())
}

/// `Mob::Signal` of an NPC (a bot's too: `Bot::Signal` raises EVENT_SIGNAL for a bot script) and of a client.
pub(crate) fn signal_call(e: &Ent, signal: i32) -> mlua::Result<()> {
    match e.r.kind {
        EntKind::Npc => e.host.act(HostAction::SignalNpc {
            npc: e.r.id,
            signal,
        }),
        EntKind::Client => e.host.act(HostAction::SignalClient {
            client: e.r.id,
            signal,
        }),
        _ => {}
    }
    Ok(())
}

/// `Lua_Client::GetGroup`, `Lua_Merc::GetGroup` and `Lua_Bot::GetGroup`.
pub(crate) fn get_group(lua: &Lua, e: &Ent) -> mlua::Result<Value> {
    if e.host.mob_get(e.r.id, "IsMerc", [0.0; 2]) != Some(1.0) {
        client_or_bot(e, "GetGroup")?;
    }
    group_call(lua, e)
}

/// The group of a client, a merc or a bot (a null group for none).
pub(crate) fn group_call(lua: &Lua, e: &Ent) -> mlua::Result<Value> {
    let g = info(e).filter(|i| i.group_id != 0);
    match g {
        Some(i) => Ok(Value::UserData(lua.create_userdata(Group {
            host: e.host.clone(),
            id: i.group_id,
            members: i.group_members.clone(),
        })?)),
        None => Ok(Value::UserData(lua.create_userdata(Group {
            host: e.host.clone(),
            id: 0,
            members: vec![],
        })?)),
    }
}

/// A client or a bot (`Client::GetInv` and `Bot::GetInv` answer the same Lua calls).
pub(crate) fn client_or_bot(e: &Ent, method: &str) -> mlua::Result<()> {
    if e.r.kind == EntKind::Client || info(e).is_some_and(|i| i.bot_id != 0) {
        Ok(())
    } else {
        Err(mlua::Error::runtime(format!(
            "attempt to call method '{method}' (a nil value)"
        )))
    }
}

pub(crate) fn count_item_equipped(e: &Ent, id: u32) -> mlua::Result<u32> {
    client_or_bot(e, "CountItemEquippedByID")?;
    Ok(worn_of(e).iter().filter(|s| s.1 == id).count() as u32)
}

pub(crate) fn count_augment_equipped(e: &Ent, id: u32) -> mlua::Result<u32> {
    client_or_bot(e, "CountAugmentEquippedByID")?;
    Ok(worn_of(e)
        .iter()
        .flat_map(|s| s.2)
        .filter(|&a| a == id && id != 0)
        .count() as u32)
}

pub(crate) fn has_augment_equipped(e: &Ent, id: u32) -> mlua::Result<bool> {
    client_or_bot(e, "HasAugmentEquippedByID")?;
    Ok(id != 0 && worn_of(e).iter().any(|s| s.2.contains(&id)))
}

pub(crate) fn has_item_equipped(e: &Ent, item: u32) -> mlua::Result<bool> {
    client_or_bot(e, "HasItemEquippedByID")?;
    Ok(info(e).is_some_and(|i| i.equipped.contains(&item)))
}

/// `MobInfo::slot_items` is in slot order: `client_ext.lua`'s `HasItem` asks some 52,000 times for an item that is nowhere.
fn slot_item(i: &crate::MobInfo, slot: i32) -> Option<&(i16, u32, [u32; 6])> {
    let slot = i16::try_from(slot).ok()?;
    let at = i.slot_items.binary_search_by_key(&slot, |s| s.0).ok()?;
    Some(&i.slot_items[at])
}

/// The item id in the slot, -1 for none.
pub(crate) fn item_id_at(e: &Ent, slot: i32) -> mlua::Result<i64> {
    client_or_bot(e, "GetItemIDAt")?;
    Ok(info(e).map_or(-1i64, |i| {
        slot_item(&i, slot).map_or(-1, |s| i64::from(s.1))
    }))
}

/// The augment id in a socket of the item in the slot, -1 for none.
pub(crate) fn augment_id_at(e: &Ent, slot: i32, aug: usize) -> mlua::Result<i64> {
    client_or_bot(e, "GetAugmentIDAt")?;
    Ok(info(e).map_or(-1i64, |i| {
        slot_item(&i, slot)
            .and_then(|s| s.2.get(aug))
            .filter(|a| **a != 0)
            .map_or(-1, |a| i64::from(*a))
    }))
}

/// The six sockets' item ids (0 for an empty one), none without an item.
pub(crate) fn augment_ids_by_slot(lua: &Lua, e: &Ent, slot: i32) -> mlua::Result<mlua::Table> {
    client_or_bot(e, "GetAugmentIDsBySlotID")?;
    let augs = info(e).and_then(|i| {
        i.slot_items
            .iter()
            .find(|s| i32::from(s.0) == slot)
            .map(|s| s.2)
    });
    lua.create_sequence_from(augs.into_iter().flatten())
}

/// The worn items (slots 0 to 22) as the Inventory calls read them
pub(crate) fn worn_of(e: &Ent) -> Vec<(i16, u32, [u32; 6])> {
    info(e)
        .map(|m| {
            m.slot_items
                .iter()
                .filter(|s| (0..=22).contains(&s.0))
                .copied()
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn client_only(e: &Ent, method: &str) -> mlua::Result<()> {
    if e.r.kind == EntKind::Client {
        Ok(())
    } else {
        Err(mlua::Error::runtime(format!(
            "attempt to call method '{method}' (a nil value)"
        )))
    }
}

fn dist(a: [f32; 4], x: f32, y: f32, z: Option<f32>) -> f32 {
    let (dx, dy) = (a[0] - x, a[1] - y);
    let dz = z.map_or(0.0, |z| a[2] - z);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// GetClassIDName(class_id) for the player classes (level 1 titles).
pub(crate) fn class_name(class: u8) -> &'static str {
    match class {
        1 => "Warrior",
        2 => "Cleric",
        3 => "Paladin",
        4 => "Ranger",
        5 => "Shadow Knight",
        6 => "Druid",
        7 => "Monk",
        8 => "Bard",
        9 => "Rogue",
        10 => "Shaman",
        11 => "Necromancer",
        12 => "Wizard",
        13 => "Magician",
        14 => "Enchanter",
        15 => "Beastlord",
        16 => "Berserker",
        _ => "UNKNOWN CLASS",
    }
}

pub(crate) fn clean_name(name: &str) -> String {
    name.chars()
        .filter_map(|c| match c {
            '_' => Some(' '),
            c if c.is_ascii_alphabetic() || c == '`' => Some(c),
            _ => None,
        })
        .collect()
}

fn num(v: &Value) -> f64 {
    match v {
        Value::Integer(i) => *i as f64,
        Value::Number(n) => *n,
        Value::String(s) => s
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0.0),
        _ => 0.0,
    }
}

/// `eq.seconds("1h30m")` style strings: the number of seconds.
fn seconds(s: &str) -> u64 {
    let mut total = 0u64;
    let mut n = 0u64;
    for c in s.chars() {
        match c {
            '0'..='9' => {
                n = n
                    .saturating_mul(10)
                    .saturating_add(u64::from(c as u8 - b'0'))
            }
            'd' => (total, n) = (total.saturating_add(n.saturating_mul(86400)), 0),
            'h' => (total, n) = (total.saturating_add(n.saturating_mul(3600)), 0),
            'm' => (total, n) = (total.saturating_add(n.saturating_mul(60)), 0),
            's' => (total, n) = (total.saturating_add(n), 0),
            _ => {}
        }
    }
    total.saturating_add(n)
}

/// `EQ::SayLinkEngine::GenerateQuestSaylink` through the zone (`Saylink::Create` / `Silent`).
fn say_link(inn: &crate::Inner, phrase: String, silent: bool, link_name: Option<String>) -> String {
    let link_name = link_name
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| phrase.clone());
    inn.host
        .data_call(DataCall::Saylink {
            phrase,
            silent,
            link_name: link_name.clone(),
        })
        .unwrap_or(link_name)
}

/// QuestManager::setglobal / delglobal ids: (owner's npc type, initiator's character or minus the
/// npc type, this zone)
fn qg_ids(inn: &crate::Inner) -> (u32, i32, u32) {
    let (owner, initiator) = inn
        .st
        .borrow()
        .running
        .last()
        .map_or((None, None), |r| (r.owner, r.initiator));
    let npc_id = owner
        .and_then(|o| inn.host.mob(o.id))
        .map_or(0, |i| i.npc_type_id);
    let char_id = match initiator.filter(|i| i.kind == EntKind::Client) {
        Some(i) => inn.host.mob(i.id).map_or(0, |m| m.character_id as i32),
        None => -(npc_id as i32),
    };
    (npc_id, char_id, inn.host.zone_ids().0)
}

/// A Lua value as the `const char *` luabind hands the C++ function
fn lua_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.to_string_lossy().to_string(),
        Value::Integer(n) => n.to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// `IsValidSpell`, without the spell table: not 0, not 0xFFFFFFFF, below 65536
fn valid_spell(id: u32) -> bool {
    id != 0 && id < 0x1_0000
}
