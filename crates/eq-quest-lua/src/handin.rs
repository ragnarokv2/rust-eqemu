//! NPC hand-ins: `NPC::CheckHandin`, `NPC::ReturnHandinItems` and `NPC::ResetHandin`
//! (zone/npc.cpp), their Lua bindings (zone/lua_npc.cpp `LuaCheckHandin`, `ReturnHandinItems`) and
//! the calls `Client::FinishTrade` (zone/trading.cpp) makes around EVENT_TRADE. Ported from EQEmu
//! master 57a09d4 (2026-12-01).
//!
//! The bucket of what was handed in lives in the Lua state's app data, keyed by the NPC's entity id
//! (C++ keeps it on the NPC). Before EVENT_TRADE the trade starts the bucket from the trade slots
//! and the coin; `CheckHandin` takes what a requirement needs out of it; after the event whatever is
//! left goes back to the player (`Items:AlwaysReturnHandins`) unless the script already did that
//! through `ReturnHandinItems`, and the bucket is reset.
//!
//! Multi-quest NPCs (`npc_types.multiquest_enabled`, `NPC:MultiQuestEnable`) keep their bucket from one
//! trade to the next; the items a requirement matched stay with the NPC (`HostAction::MultiQuestItems`
//! tells the zone, which drops them with the NPC's loot when it dies). Items of an earlier trade that no
//! requirement matched are not kept (the zone destroys what a trade kept: only with
//! `Items:AlwaysReturnHandins` off do they differ from C++, which returns them with the next trade).
//!
//! Not ported: the NPC_HANDIN player event log, and
//! the `database.GetItem` check on required item ids (see `apply`).

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use mlua::{AnyUserData, Lua, Table, UserDataMethods, Value};

use crate::api::ItemInst;
use crate::bindings::Ent;
use crate::host::{EntKind, EntRef, HostAction, ItemInfo, QuestHost, TradeData};

/// `NPC::HandinMoney`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Money {
    pub platinum: u32,
    pub gold: u32,
    pub silver: u32,
    pub copper: u32,
}

impl Money {
    fn any(&self) -> bool {
        self.platinum > 0 || self.gold > 0 || self.silver > 0 || self.copper > 0
    }
}

/// The item instance of a hand-in entry (`HandinEntry::item`, a clone in C++). `uid` stands for
/// the clone's pointer, which the C++ compares to find an entry again.
#[derive(Clone, Debug, PartialEq)]
struct Inst {
    uid: u64,
    /// the NPC trade slot (0-3) it came from; None for an instance that is not in this trade
    slot: Option<u8>,
    charges: i32,
    stackable: bool,
}

/// `NPC::HandinEntry`
#[derive(Clone, Debug, Default, PartialEq)]
struct Entry {
    item_id: String,
    count: u32,
    item: Option<Inst>,
    is_multiquest_item: bool,
}

/// `NPC::Handin`
#[derive(Clone, Debug, Default)]
struct Handin {
    original_items: Vec<Entry>,
    items: Vec<Entry>,
    original_money: Money,
    money: Money,
}

/// An NPC's `m_hand_in`, `m_handin_started` and `m_has_processed_handin_return`.
#[derive(Debug, Default)]
struct NpcHandin {
    hand_in: Handin,
    started: bool,
    processed_return: bool,
}

/// `Client::m_external_handin_items_returned` and `m_external_handin_money_returned`: what quest
/// calls already gave the player during this trade (so `ReturnHandinItems` does not give it twice).
#[derive(Clone, Debug, Default)]
pub(crate) struct External {
    pub items: Vec<u32>,
    pub money: Money,
}

/// Every NPC's bucket and every client's external returns.
#[derive(Debug, Default)]
pub(crate) struct Handins {
    npcs: HashMap<u32, NpcHandin>,
    pub external: HashMap<u32, External>,
    next_uid: u64,
}

/// Runs `f` on the hand-in state kept in the Lua state's app data.
pub(crate) fn with<T>(lua: &Lua, f: impl FnOnce(&mut Handins) -> T) -> T {
    if lua.app_data_ref::<Handins>().is_none() {
        lua.set_app_data(Handins::default());
    }
    match lua.app_data_mut::<Handins>() {
        Some(mut h) => f(&mut h),
        None => f(&mut Handins::default()),
    }
}

/// `Strings::IsNumber`: every character a digit, except that when the first one is `-`, every `-`
/// passes (upstream quirk). An empty key never gets here (the Lua binding drops it).
fn is_number(s: &str) -> bool {
    let first = s.chars().next();
    s.chars()
        .all(|c| (c == '-' && first == Some('-')) || c.is_ascii_digit())
}

/// One dataset of CheckHandin: item keys only count for the required set; the money keys set the
/// money. Upstream also drops a required item id that `database.GetItem` does not know; the zone's
/// item source loads rows on demand and cannot answer that from the script thread, so every
/// required id is kept (an unknown id fails the hand-in instead of being ignored).
fn apply(data: &BTreeMap<String, u32>, cur: &mut Handin, required: bool) {
    for (key, &value) in data {
        if is_number(key) {
            if required {
                cur.items.push(Entry {
                    item_id: key.clone(),
                    count: value,
                    ..Default::default()
                });
            }
            continue;
        }
        match key.as_str() {
            "platinum" => cur.money.platinum = value,
            "gold" => cur.money.gold = value,
            "silver" => cur.money.silver = value,
            "copper" => cur.money.copper = value,
            _ => {}
        }
    }
}

/// What `check_gm` found: the requirement, the tomes to train, a refusal to say.
#[derive(Default)]
struct Checked {
    met: bool,
    trained: Vec<u32>,
    refused: bool,
}

/// `IsDisciplineTome`: a common spell item named "Tome of " or "Skill: " that no int caster may use, of a
/// discipline (no mana, an endurance cost or upkeep) that not every int caster class can learn.
fn is_discipline_tome(host: &Rc<dyn QuestHost>, item: u32) -> bool {
    use crate::host::ItemVal;
    let int = |n: &str| match host.item_field(item, n) {
        Some(ItemVal::Int(v)) => v,
        _ => 0,
    };
    let Some(ItemVal::Str(name)) = host.item_field(item, "Name") else {
        return false;
    };
    // ItemClassCommon, ItemTypeSpell; necromancer, wizard, magician and enchanter are classes 11-14
    if int("ItemClass") != 0
        || int("ItemType") != 20
        || !(name.starts_with("Tome of ") || name.starts_with("Skill: "))
        || int("Classes") & (0b1111 << 10) != 0
    {
        return false;
    }
    let spell = int("Scroll_Effect") as u32;
    let sp = |n: &str, i: usize| match host.spell_field(spell, n, i) {
        Some(ItemVal::Int(v)) => Some(v),
        _ => None,
    };
    sp("Mana", 0) == Some(0)
        && (sp("EndurCost", 0).unwrap_or(0) != 0 || sp("EndurUpkeep", 0).unwrap_or(0) != 0)
        && (10..14).any(|i| sp("Classes", i) == Some(255))
}

impl Handins {
    /// `NPC::CheckHandin(c, handin, required, items)` of an NPC that is not a guildmaster
    fn check(
        &mut self,
        npc: u32,
        handin: &BTreeMap<String, u32>,
        required: &BTreeMap<String, u32>,
        items: &[(ItemInfo, Option<u8>)],
        multi: bool,
    ) -> bool {
        self.check_gm(npc, handin, required, items, multi, None).met
    }

    /// `NPC::CheckHandin`; `guild` for a guildmaster (`Mob::IsGuildmaster`): whether it is the client's
    /// (`NPC::IsGuildmasterForClient`) and `IsDisciplineTome` by item id. A tome the requirement takes is
    /// trained (and leaves the bucket); a guildmaster of another class refuses and the requirement fails.
    fn check_gm(
        &mut self,
        npc: u32,
        handin: &BTreeMap<String, u32>,
        required: &BTreeMap<String, u32>,
        items: &[(ItemInfo, Option<u8>)],
        multi: bool,
        guild: Option<(bool, &dyn Fn(u32) -> bool)>,
    ) -> Checked {
        let mut next_uid = self.next_uid;
        let st = self.npcs.entry(npc).or_default();
        let mut h = Handin::default();
        let mut r = Handin::default();

        // a multi-quest NPC re-uses the bucket of its earlier trades
        if !st.started && multi {
            h = st.hand_in.clone();
        }
        // a started hand-in keeps using the bucket set up by the first call
        if st.started {
            h = st.hand_in.clone();
        } else {
            apply(handin, &mut h, false);
        }
        apply(required, &mut r, true);

        // pull hand-in items from the item instances
        if !st.started {
            for (i, slot) in items {
                next_uid += 1;
                let count = if i.stackable {
                    u32::from(i.charges as i16 as u16)
                } else {
                    1
                };
                h.items.push(Entry {
                    item_id: i.id.to_string(),
                    count: count.max(1),
                    item: Some(Inst {
                        uid: next_uid,
                        slot: *slot,
                        charges: i.charges,
                        stackable: i.stackable,
                    }),
                    is_multiquest_item: false,
                });
            }
        }
        self.next_uid = next_uid;

        let money_met = h.money == r.money;

        // multi-quest: the held items a requirement matches (item and count) are the NPC's to keep
        if multi {
            for h_item in &mut st.hand_in.items {
                if r.items
                    .iter()
                    .any(|r_item| h_item.item_id == r_item.item_id && h_item.count == r_item.count)
                {
                    h_item.is_multiquest_item = true;
                }
            }
        }

        // entries used up by the requirement (by instance)
        let mut items_to_remove: Vec<u64> = vec![];
        let h_items_empty = h.items.is_empty();
        let handin_items = if st.started {
            &mut st.hand_in.items
        } else {
            &mut h.items
        };

        let mut items_met = true;
        if !handin_items.is_empty() && !r.items.is_empty() {
            let before = handin_items.clone();
            for r_item in &r.items {
                let mut remaining = r_item.count;
                let mut i = 0;
                while i < handin_items.len() && remaining > 0 {
                    let h_item = &mut handin_items[i];
                    if h_item.item_id == r_item.item_id {
                        let used = remaining.min(h_item.count);
                        // a multi-quest item is not used up
                        if !multi {
                            h_item.count -= used;
                        }
                        remaining -= used;
                        if h_item.count == 0
                            && let Some(inst) = &h_item.item
                        {
                            items_to_remove.push(inst.uid);
                        }
                    }
                    i += 1;
                }
                if remaining > 0 {
                    items_met = false;
                    break;
                }
            }
            // A requirement that cannot be met leaves the bucket as it was. Upstream restores the counts only when the
            // items fail: right items with the wrong coin came back short of what the requirement asked for.
            // (`items_to_remove` stays as upstream: a guildmaster trains a tome whatever the coin.)
            if !items_met {
                items_to_remove.clear();
            }
            if !items_met || !money_met {
                *handin_items = before;
            }
        } else if h_items_empty && r.items.is_empty() {
            // no items required, money only
            items_met = true;
        } else {
            items_met = false;
        }

        let mut requirement_met = money_met && items_met;

        // the first call sets the bucket
        if !st.started {
            st.started = true;
            st.hand_in = h.clone();
            st.hand_in.original_items = st.hand_in.items.clone();
            st.hand_in.original_money = st.hand_in.money;
        }

        let mut out = Checked::default();
        if let Some((for_client, is_tome)) = guild {
            for uid in &items_to_remove {
                let has = |e: &Entry| e.item.as_ref().is_some_and(|i| i.uid == *uid);
                let Some(item_id) = st
                    .hand_in
                    .items
                    .iter()
                    .find(|e| has(e))
                    .and_then(|e| e.item_id.parse::<u32>().ok())
                else {
                    continue;
                };
                if !is_tome(item_id) {
                    continue;
                }
                if for_client {
                    out.trained.push(item_id);
                    st.hand_in.items.retain(|e| !has(e));
                } else {
                    out.refused = true;
                    requirement_met = false;
                    break;
                }
            }
        }

        if requirement_met {
            st.hand_in.items.retain(|i| {
                !i.item
                    .as_ref()
                    .is_some_and(|inst| items_to_remove.contains(&inst.uid))
            });
            if h.money.any() {
                let m = &mut st.hand_in.money;
                m.platinum = m.platinum.wrapping_sub(h.money.platinum);
                m.gold = m.gold.wrapping_sub(h.money.gold);
                m.silver = m.silver.wrapping_sub(h.money.silver);
                m.copper = m.copper.wrapping_sub(h.money.copper);
            }
        }
        // NPC::ResetMultiQuest
        // ResetMultiQuest: a met requirement empties the bucket
        if requirement_met && multi {
            st.hand_in = Handin::default();
        }
        out.met = requirement_met;
        out
    }

    /// `NPC::ReturnHandinItems(c)`: what is left in the bucket goes back, except items or coin a
    /// quest call already gave the player during this trade; the NPC says so when anything went back.
    fn return_items(&mut self, host: &Rc<dyn QuestHost>, npc: u32, client: u32) {
        let multi = is_multi(host, npc);
        let ext = self.external.get(&client).cloned().unwrap_or_default();
        let st = self.npcs.entry(npc).or_default();

        // scripts that returned items their own way (an item of the bucket summoned again)
        let returned_items_already = st
            .hand_in
            .items
            .iter()
            .any(|h| ext.items.iter().any(|id| id.to_string() == h.item_id));

        let mut returned_handin = false;
        let mut items = vec![];
        st.hand_in.items.retain(|i| {
            let Some(inst) = &i.item else { return true };
            if i.is_multiquest_item || returned_items_already {
                return true;
            }
            // a stackable item goes back with the count left in the bucket
            let charges = (inst.stackable && inst.charges as i16 as i32 as u32 != i.count)
                .then_some(i.count as i16 as i32);
            match inst.slot {
                Some(slot) => items.push((slot, charges)),
                None => host.log_quest_error(
                    "ReturnHandinItems: an item that did not come from this trade cannot be returned",
                ),
            }
            returned_handin = true;
            false
        });

        let money_returned_externally = ext.money.any();
        let mut money = Money::default();
        if st.hand_in.money.any() && !money_returned_externally {
            money = st.hand_in.money;
            returned_handin = true;
            // the coin goes back through Client::AddMoneyToPP, which keeps the note: a second return pays nothing
            self.external.entry(client).or_default().money = money;
            // a multi-quest NPC does not keep the coin it gave back
            if multi {
                st.hand_in.money = Money::default();
                st.hand_in.original_money = Money::default();
            }
        }

        st.processed_return = returned_handin;
        // coin alone: the zone says the line, if it pays (a reward given meanwhile keeps the coin)
        let zone_says = items.is_empty() && money.any();

        if !items.is_empty() || money.any() {
            host.act(HostAction::ReturnHandin {
                npc,
                client,
                items,
                copper: money.copper,
                silver: money.silver,
                gold: money.gold,
                platinum: money.platinum,
            });
        }
        if returned_handin && !zone_says {
            let name = crate::api::clean_name(&host.mob_name(client));
            host.mob_say(
                npc,
                &format!("I have no need for this {name}, you can have it back."),
                None,
            );
        }
    }
}

/// `NPC::IsMultiQuestEnabled` (the zone keeps the flag: the type's column or `MultiQuestEnable`)
fn is_multi(host: &Rc<dyn QuestHost>, npc: u32) -> bool {
    host.mob_get(npc, "IsMultiQuestEnabled", [0.0; 2])
        .is_some_and(|v| v != 0.0)
}

/// What FinishTrade puts in the first CheckHandin: the coin (the item counts of the map are
/// ignored by CheckHandin) and the instances in the trade slots.
/// The items of a CheckHandin call with the trade slot each came from.
type SlotItems = Vec<(ItemInfo, Option<u8>)>;

fn trade_args(trade: &TradeData) -> (BTreeMap<String, u32>, SlotItems) {
    let mut handin = BTreeMap::new();
    handin.insert("copper".to_string(), trade.copper);
    handin.insert("silver".to_string(), trade.silver);
    handin.insert("gold".to_string(), trade.gold);
    handin.insert("platinum".to_string(), trade.platinum);
    let items = trade
        .items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| it.clone().map(|it| (it, Some(i as u8))))
        .collect();
    (handin, items)
}

/// FinishTrade before EVENT_TRADE: `handin_npc->CheckHandin(this, handin, {}, items)` starts the
/// bucket the script's hand-in checks use.
pub(crate) fn begin(lua: &Lua, host: &Rc<dyn QuestHost>, npc: u32, trade: &TradeData) {
    let (handin, items) = trade_args(trade);
    let multi = is_multi(host, npc);
    with(lua, |h| {
        h.check(npc, &handin, &BTreeMap::new(), &items, multi)
    });
}

/// FinishTrade after EVENT_TRADE: when the script did not give anything back itself, start the
/// bucket if no script did (an NPC without EVENT_TRADE) and, with `Items:AlwaysReturnHandins`,
/// return what is left; then `ResetHandin`.
pub(crate) fn end(lua: &Lua, host: &Rc<dyn QuestHost>, npc: u32, client: u32, trade: &TradeData) {
    let multi = is_multi(host, npc);
    let always_return = host
        .rule("Items:AlwaysReturnHandins")
        .is_none_or(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "false" | "0"));
    with(lua, |h| {
        let (processed, started) = h
            .npcs
            .get(&npc)
            .map_or((false, false), |s| (s.processed_return, s.started));
        if !processed {
            if !started {
                let (handin, items) = trade_args(trade);
                h.check(npc, &handin, &BTreeMap::new(), &items, multi);
            }
            if always_return {
                h.return_items(host, npc, client);
            }
        }
        // NPC::ResetHandin: a multi-quest NPC keeps its bucket, whose items are no longer in the trade
        if multi {
            if let Some(st) = h.npcs.get_mut(&npc) {
                st.started = false;
                st.processed_return = false;
                let mut kept = vec![];
                for i in &mut st.hand_in.items {
                    if let Some(inst) = &mut i.item {
                        if i.is_multiquest_item {
                            kept.push((i.item_id.parse().unwrap_or(0), inst.charges));
                        }
                        inst.slot = None;
                    }
                }
                host.act(HostAction::MultiQuestItems { npc, items: kept });
            }
        } else {
            h.npcs.remove(&npc);
        }
    });
}

/// The mob left the zone: its hand-in bucket goes (a multi-quest NPC keeps it until then).
pub(crate) fn forget(lua: &Lua, npc: u32) {
    with(lua, |h| {
        h.npcs.remove(&npc);
        h.external.remove(&npc);
    });
}

/// The client has a new entity id: what is noted for it goes there.
pub(crate) fn rekey(lua: &Lua, old: u32, new: u32) {
    with(lua, |h| {
        if let Some(e) = h.external.remove(&old) {
            h.external.insert(new, e);
        }
    });
}

/// `m_external_handin_items_returned.emplace_back(id)` (Client::SummonItem).
pub(crate) fn note_summoned(lua: &Lua, client: u32, item_id: u32) {
    with(lua, |h| {
        h.external.entry(client).or_default().items.push(item_id);
    });
}

/// `m_external_handin_money_returned = {...}` (Client::AddMoneyToPP: called by the script, or through AddPlatinum,
/// CashReward, and givecash and QuestReward, which only call it for a non-zero amount).
pub(crate) fn note_money(
    lua: &Lua,
    client: u32,
    copper: u32,
    silver: u32,
    gold: u32,
    platinum: u32,
) {
    with(lua, |h| {
        h.external.entry(client).or_default().money = Money {
            platinum,
            gold,
            silver,
            copper,
        };
    });
}

/// A key of a CheckHandin table: a string, or a number as `fmt::format("{}", (int)key)`.
fn handin_key(k: &Value) -> Option<String> {
    match k {
        Value::String(s) => Some(s.to_string_lossy()),
        Value::Integer(i) => Some((*i as i32).to_string()),
        Value::Number(n) => Some((*n as i32).to_string()),
        _ => None,
    }
}

/// `luabind::object_cast<uint32>`: a number, anything else is a cast error.
fn handin_value(v: &Value) -> mlua::Result<u32> {
    match v {
        Value::Integer(i) => Ok(*i as u32),
        Value::Number(n) => Ok(*n as i64 as u32),
        _ => Err(mlua::Error::runtime("unable to make cast")),
    }
}

fn handin_map(
    host: &Rc<dyn QuestHost>,
    t: &Table,
    what: &str,
) -> mlua::Result<BTreeMap<String, u32>> {
    let mut out = BTreeMap::new();
    for pair in t.pairs::<Value, Value>() {
        let (k, v) = pair?;
        match handin_key(&k) {
            Some(key) if !key.is_empty() => {
                out.insert(key, handin_value(&v)?);
            }
            Some(_) => {}
            // LogError (lua_general.cpp:5684, lua_npc.cpp:903), not a quest error
            None => host.log_line(
                "error",
                &format!("{what} key type [{}] not supported", k.type_name()),
            ),
        }
    }
    Ok(out)
}

fn client_id(c: &AnyUserData) -> mlua::Result<u32> {
    c.borrow::<Ent>()
        .map(|e| e.r.id)
        .map_err(|_| mlua::Error::runtime("No matching overload found"))
}

/// `eq.handin(required)`: `QuestManager::handin`, the running NPC's `CheckHandin(initiator, {},
/// required, {})`; false without an owner NPC or an initiator (a table that is not a table: false).
pub(crate) fn eq_handin(
    lua: &Lua,
    host: &Rc<dyn QuestHost>,
    owner: Option<EntRef>,
    initiator: Option<EntRef>,
    required: Value,
) -> mlua::Result<bool> {
    let (Some(owner), Some(initiator)) = (owner, initiator) else {
        return Ok(false);
    };
    if owner.kind != EntKind::Npc {
        return Ok(false);
    }
    let Value::Table(t) = required else {
        return Ok(false);
    };
    let required = handin_map(host, &t, "Handin")?;
    let multi = is_multi(host, owner.id);
    Ok(check_handin(
        lua,
        host,
        owner.id,
        initiator.id,
        &BTreeMap::new(),
        &required,
        &[],
        multi,
    ))
}

/// `NPC::CheckHandin` with the guildmaster part: the tomes it takes are trained by the client
/// (`Client::TrainDiscipline`), or the guildmaster of another class says it will not train.
#[allow(clippy::too_many_arguments)]
fn check_handin(
    lua: &Lua,
    host: &Rc<dyn QuestHost>,
    npc: u32,
    client: u32,
    handin: &BTreeMap<String, u32>,
    required: &BTreeMap<String, u32>,
    list: &[(ItemInfo, Option<u8>)],
    multi: bool,
) -> bool {
    // Mob::IsGuildmaster: the guildmaster classes 20-35; NPC::IsGuildmasterForClient: class + 19
    let class = |id| host.mob(id).map_or(0, |m| m.class);
    let gm = class(npc);
    let is_tome = |item| is_discipline_tome(host, item);
    let guild = (20..=35)
        .contains(&gm)
        .then(|| (class(client) + 19 == gm, &is_tome as &dyn Fn(u32) -> bool));
    let r = with(lua, |h| {
        h.check_gm(npc, handin, required, list, multi, guild)
    });
    for item in r.trained {
        host.act(HostAction::MobOp {
            id: client,
            op: crate::MobOp::Set {
                key: "TrainDisc",
                args: [f64::from(item), 0.0, 0.0, 0.0],
            },
        });
    }
    if r.refused {
        host.mob_say(
            npc,
            "You are not a member of my guild. I will not train you!",
            None,
        );
    }
    r.met
}

/// `NPC:CheckHandin` and `NPC:ReturnHandinItems` (Lua_NPC).
pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    // CheckHandin(client, handin, required, items) -> bool
    m.add_method(
        "CheckHandin",
        |lua, e, (c, handin, required, items): (AnyUserData, Value, Value, Value)| {
            match e.r.kind {
                EntKind::Npc => {}
                // Lua_Safe_Call_Bool on a null NPC
                EntKind::Null => return Ok(false),
                _ => {
                    return Err(mlua::Error::runtime(
                        "attempt to call method 'CheckHandin' (a nil value)",
                    ));
                }
            }
            client_id(&c)?;
            let (Value::Table(ht), Value::Table(rt), Value::Table(it)) = (handin, required, items)
            else {
                return Ok(false);
            };
            let handin = handin_map(&e.host, &ht, "Handin")?;
            let required = handin_map(&e.host, &rt, "Required")?;
            let mut list = vec![];
            for pair in it.pairs::<Value, Value>() {
                let (_, v) = pair?;
                let Value::UserData(ud) = v else {
                    return Err(mlua::Error::runtime("unable to make cast"));
                };
                let inst = ud
                    .borrow::<ItemInst>()
                    .map_err(|_| mlua::Error::runtime("unable to make cast"))?;
                if let Some(info) = &inst.info {
                    list.push((info.clone(), inst.trade_slot));
                }
            }
            let multi = is_multi(&e.host, e.r.id);
            let client = client_id(&c)?;
            Ok(check_handin(
                lua, &e.host, e.r.id, client, &handin, &required, &list, multi,
            ))
        },
    );
    m.add_method("ReturnHandinItems", |lua, e, c: AnyUserData| {
        match e.r.kind {
            EntKind::Npc => {}
            EntKind::Null => return Ok(()),
            _ => {
                return Err(mlua::Error::runtime(
                    "attempt to call method 'ReturnHandinItems' (a nil value)",
                ));
            }
        }
        let client = client_id(&c)?;
        with(lua, |h| h.return_items(&e.host, e.r.id, client));
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u32, charges: i32, stackable: bool, slot: u8) -> (ItemInfo, Option<u8>) {
        (
            ItemInfo {
                id,
                charges,
                name: format!("item {id}"),
                stackable,
                ..Default::default()
            },
            Some(slot),
        )
    }

    fn map(kv: &[(&str, u32)]) -> BTreeMap<String, u32> {
        kv.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    fn started(h: &mut Handins, items: &[(ItemInfo, Option<u8>)], money: &[(&str, u32)]) {
        // FinishTrade's first call: the coin and the trade slots, nothing required
        h.check(1, &map(money), &BTreeMap::new(), items, false);
        assert!(h.npcs[&1].started);
    }

    #[test]
    fn is_number_is_the_upstream_digit_check() {
        assert!(is_number("13073"));
        assert!(is_number("-1"));
        // upstream: when the first char is '-', every '-' passes
        assert!(is_number("-1-2"));
        assert!(!is_number("1-2"));
        assert!(!is_number("platinum"));
        assert!(!is_number("1.5"));
    }

    #[test]
    fn a_requirement_takes_its_items_and_leaves_the_rest() {
        let mut h = Handins::default();
        started(
            &mut h,
            &[item(100, 1, false, 0), item(200, 1, false, 1)],
            &[],
        );
        assert!(h.check(1, &BTreeMap::new(), &map(&[("100", 1)]), &[], false));
        let st = &h.npcs[&1];
        assert_eq!(st.hand_in.items.len(), 1);
        assert_eq!(st.hand_in.items[0].item_id, "200");
        // a second requirement for the same item fails and changes nothing
        assert!(!h.check(1, &BTreeMap::new(), &map(&[("100", 1)]), &[], false));
        assert_eq!(h.npcs[&1].hand_in.items.len(), 1);
    }

    #[test]
    fn two_of_one_item_across_slots_and_a_stack() {
        let mut h = Handins::default();
        started(
            &mut h,
            &[item(100, 1, false, 0), item(100, 1, false, 2)],
            &[],
        );
        assert!(h.check(1, &BTreeMap::new(), &map(&[("100", 2)]), &[], false));
        assert!(h.npcs[&1].hand_in.items.is_empty());

        // a stack of 5 pays for 3 and keeps 2 in the bucket
        let mut h = Handins::default();
        started(&mut h, &[item(300, 5, true, 0)], &[]);
        assert!(h.check(1, &BTreeMap::new(), &map(&[("300", 3)]), &[], false));
        assert_eq!(h.npcs[&1].hand_in.items[0].count, 2);
    }

    #[test]
    fn money_must_match_exactly() {
        // the coin in the bucket must equal the coin required: extra coin fails the hand-in
        let mut h = Handins::default();
        started(&mut h, &[item(100, 1, false, 0)], &[("platinum", 5)]);
        assert!(!h.check(1, &BTreeMap::new(), &map(&[("100", 1)]), &[], false));
        // (that failed check left item 100 used, see the next test: start a fresh bucket)
        let mut h = Handins::default();
        started(&mut h, &[item(100, 1, false, 0)], &[("platinum", 5)]);
        assert!(h.check(
            1,
            &BTreeMap::new(),
            &map(&[("100", 1), ("platinum", 5)]),
            &[],
            false
        ));
        let st = &h.npcs[&1];
        assert!(st.hand_in.items.is_empty());
        assert_eq!(st.hand_in.money, Money::default());

        // money only
        let mut h = Handins::default();
        started(&mut h, &[], &[("gold", 3)]);
        assert!(h.check(1, &BTreeMap::new(), &map(&[("gold", 3)]), &[], false));
    }

    /// Right items with the wrong coin: nothing is used up, so all of it goes back (upstream keeps what was asked for)
    #[test]
    fn items_met_but_money_not_leaves_the_items() {
        let mut h = Handins::default();
        started(
            &mut h,
            &[item(100, 5, true, 0), item(200, 1, false, 1)],
            &[("gold", 3)],
        );
        let none = BTreeMap::new();
        let counts = |h: &Handins| {
            let items = &h.npcs[&1].hand_in.items;
            items.iter().map(|i| i.count).collect::<Vec<_>>()
        };
        for _ in 0..2 {
            assert!(!h.check(1, &none, &map(&[("100", 2), ("200", 1)]), &[], false));
            assert_eq!(counts(&h), [5, 1]);
        }
        // the same with its coin is met and takes what it asks for
        let right = map(&[("100", 2), ("200", 1), ("gold", 3)]);
        assert!(h.check(1, &none, &right, &[], false));
        assert_eq!(counts(&h), [3]);
    }

    #[test]
    fn a_multi_quest_bucket_keeps_matched_items_and_empties_when_met() {
        // two trades: the first hands 3 of an item for a requirement of 5 (not met, nothing used)
        let mut h = Handins::default();
        h.check(
            1,
            &map(&[]),
            &BTreeMap::new(),
            &[item(300, 3, true, 0)],
            true,
        );
        assert!(!h.check(1, &BTreeMap::new(), &map(&[("300", 5)]), &[], true));
        // the count is not consumed
        assert_eq!(h.npcs[&1].hand_in.items[0].count, 3);
        // the trade ends: the bucket stays, the slot is no longer valid
        h.npcs.get_mut(&1).unwrap().started = false;
        h.npcs.get_mut(&1).unwrap().hand_in.items[0]
            .item
            .as_mut()
            .unwrap()
            .slot = None;
        // a second trade adds 2 more of the same item: the old entry is kept next to the new one
        h.check(
            1,
            &map(&[]),
            &BTreeMap::new(),
            &[item(300, 2, true, 1)],
            true,
        );
        assert_eq!(h.npcs[&1].hand_in.items.len(), 2);
        // the requirement of 5 is met by 3 + 2 and the bucket is emptied (ResetMultiQuest)
        assert!(h.check(1, &BTreeMap::new(), &map(&[("300", 5)]), &[], true));
        assert!(h.npcs[&1].hand_in.items.is_empty());
    }
}
