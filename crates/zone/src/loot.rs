//! NPC loot: zone/loot.cpp (NPC::AddLootTable, AddLootDropTable, AddLootDrop,
//! CheckTrivialMinMaxLevelDrop) and zone/zone_loot.cpp (Zone::LoadLootTables and the loot table
//! getters). The rolls draw from `zone->random` in the C++ order so a scripted generator can
//! replay them. Global loot (zone/global_loot_manager.cpp, `ZoneDatabase::LoadGlobalLoot`,
//! `NPC::CheckGlobalLootTables`) is here too, with `npc_add_item` for quest AddItem/RemoveItem (quest_api.rs) and
//! the face stab flag of a primary weapon (and the bow and arrow flags); the loot events are quest.rs. Not ported (see
//! PORTING_STATUS.md): NPC light, the NPC's own inventory profile.

use crate::npc_types::NpcType;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eq_db_repos::tables::global_loot::GlobalLoot;
use eq_db_repos::tables::lootdrop::Lootdrop;
use eq_db_repos::tables::lootdrop_entries::LootdropEntries;
use eq_db_repos::tables::loottable::Loottable;
use eq_db_repos::tables::loottable_entries::LoottableEntries;

use crate::Server;
use crate::content::WorldContent;
use crate::db::ok;
use crate::item_data::ItemData;
use crate::log;
use crate::npc::Npc;
use crate::random::ZoneRandom;

/// A NPC's or corpse's coin (m_loot_copper ... m_loot_platinum).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coin {
    pub copper: u32,
    pub silver: u32,
    pub gold: u32,
    pub platinum: u32,
}

impl Coin {
    pub fn is_empty(&self) -> bool {
        self.copper == 0 && self.silver == 0 && self.gold == 0 && self.platinum == 0
    }

    /// NPC::AddLootTable's split of a copper amount.
    pub fn from_copper(mut cash: u32) -> Coin {
        let platinum = cash / 1000;
        cash -= platinum * 1000;
        let gold = cash / 100;
        cash -= gold * 100;
        let silver = cash / 10;
        cash -= silver * 10;
        Coin {
            copper: cash,
            silver,
            gold,
            platinum,
        }
    }
}

/// `LootItem` (common/loot.h)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LootItem {
    pub item_id: u32,
    /// the NPC slot the item is worn in (-1 = SLOT_INVALID)
    pub equip_slot: i16,
    pub charges: u16,
    /// the corpse slot of the current loot session (0xFFFF = none)
    pub lootslot: u16,
    pub augs: [u32; 6],
    pub attuned: bool,
    pub custom_data: String,
    pub ornament_icon: u32,
    pub ornament_idfile: u32,
    pub ornament_hero_model: u32,
    pub trivial_min_level: u16,
    pub trivial_max_level: u16,
    pub lootdrop_id: u32,
}

impl LootItem {
    pub fn new(item_id: u32) -> LootItem {
        LootItem {
            item_id,
            equip_slot: -1,
            charges: 0,
            lootslot: 0xFFFF,
            augs: [0; 6],
            attuned: false,
            custom_data: String::new(),
            ornament_icon: 0,
            ornament_idfile: 0,
            ornament_hero_model: 0,
            trivial_min_level: 0,
            trivial_max_level: 0,
            lootdrop_id: 0,
        }
    }
}

/// Zone::m_loottables, m_loottable_entries, m_lootdrops and m_lootdrop_entries.
#[derive(Default)]
pub struct LootCache {
    pub tables: Vec<Loottable>,
    pub table_entries: Vec<LoottableEntries>,
    pub drops: Vec<Lootdrop>,
    pub drop_entries: Vec<LootdropEntries>,
}

impl LootCache {
    /// The cached row, filtered or not (Zone::LoadLootTables' "already loaded").
    pub fn table(&self, id: u32) -> Option<&Loottable> {
        self.tables.iter().find(|t| t.id == id)
    }

    /// Zone::GetLootTable
    pub fn table_passing(&self, id: u32, content: &WorldContent) -> Option<&Loottable> {
        self.table(id).filter(|t| {
            content.does_pass(
                t.min_expansion,
                t.max_expansion,
                &t.content_flags,
                &t.content_flags_disabled,
            )
        })
    }

    pub fn table_entries(&self, id: u32) -> Vec<LoottableEntries> {
        self.table_entries
            .iter()
            .filter(|e| e.loottable_id == id)
            .cloned()
            .collect()
    }

    /// Zone::GetLootdrop (None where the C++ returns an id 0 row)
    pub fn drop(&self, id: u32, content: &WorldContent) -> Option<&Lootdrop> {
        self.drops.iter().find(|d| d.id == id).filter(|d| {
            content.does_pass(
                d.min_expansion,
                d.max_expansion,
                &d.content_flags,
                &d.content_flags_disabled,
            )
        })
    }

    /// Zone::GetLootdropEntries
    pub fn drop_entries(&self, id: u32, content: &WorldContent) -> Vec<LootdropEntries> {
        self.drop_entries
            .iter()
            .filter(|e| {
                e.lootdrop_id == id
                    && content.does_pass(
                        e.min_expansion,
                        e.max_expansion,
                        &e.content_flags,
                        &e.content_flags_disabled,
                    )
            })
            .cloned()
            .collect()
    }

    /// The merge half of Zone::LoadLootTables: what the rows add to the cache. Kept C++ quirk:
    /// a table whose entries name no lootdrop id at all is not cached (nothing is added).
    pub fn merge(
        &mut self,
        loottables: Vec<Loottable>,
        table_entries: Vec<LoottableEntries>,
        lootdrops: Vec<Lootdrop>,
        drop_entries: Vec<LootdropEntries>,
    ) {
        if table_entries.is_empty() {
            return;
        }
        // a zone's boot merges the rows of all its tables at once: indexed, not scanned per row
        let mut drops: HashMap<u32, Lootdrop> = HashMap::new();
        for g in lootdrops {
            drops.entry(g.id).or_insert(g);
        }
        let mut items: HashMap<u32, Vec<LootdropEntries>> = HashMap::new();
        for h in drop_entries {
            items.entry(h.lootdrop_id).or_default().push(h);
        }
        let mut have: HashSet<(u32, i32)> = self
            .drop_entries
            .iter()
            .map(|i| (i.lootdrop_id, i.item_id))
            .collect();
        for e in loottables {
            if self.tables.iter().any(|l| l.id == e.id) {
                continue;
            }
            let id = e.id;
            self.tables.push(e);
            for f in table_entries.iter().filter(|f| f.loottable_id == id) {
                if !self
                    .table_entries
                    .iter()
                    .any(|g| g.loottable_id == f.loottable_id && g.lootdrop_id == f.lootdrop_id)
                {
                    self.table_entries.push(f.clone());
                }
                // taken out: a drop that a second table names is in the cache already
                let Some(g) = drops.remove(&f.lootdrop_id) else {
                    continue;
                };
                if !self.drops.iter().any(|h| h.id == g.id) {
                    self.drops.push(g);
                }
                for h in items.remove(&f.lootdrop_id).unwrap_or_default() {
                    if have.insert((h.lootdrop_id, h.item_id)) {
                        self.drop_entries.push(h);
                    }
                }
            }
        }
    }
}

/// What a loot roll reads besides the NPC and the generator.
pub struct RollCtx<'a> {
    /// Zone:GlobalLootMultiplier
    pub global_multiplier: u32,
    /// WorldContentService: the expansion and flags the loot rows are filtered by
    pub content: &'a WorldContent,
    pub item: &'a dyn Fn(u32) -> Option<Arc<ItemData>>,
    /// `NpcHooks::loot_item`: another item for a drop (the NPC, the item id, the generator)
    #[allow(clippy::type_complexity)]
    pub upgrade: Option<&'a dyn Fn(&NpcType, u32, &mut dyn ZoneRandom) -> Option<u32>>,
}

/// The item a drop becomes: the hook's choice when that item is known, else the item itself
fn dropped_item(
    n: &Npc,
    item: &Arc<ItemData>,
    rng: &mut dyn ZoneRandom,
    ctx: &RollCtx,
) -> Arc<ItemData> {
    ctx.upgrade
        .and_then(|up| up(&n.npc_type, item.ID, rng))
        .filter(|id| *id != item.ID)
        .and_then(|id| (ctx.item)(id))
        .unwrap_or_else(|| item.clone())
}

/// NPC::MeetsLootDropLevelRequirements
pub fn meets_level_requirements(level: u8, e: &LootdropEntries) -> bool {
    if e.npc_min_level > 0 && u16::from(level) < e.npc_min_level {
        return false;
    }
    if e.npc_max_level > 0 && u16::from(level) > e.npc_max_level {
        return false;
    }
    true
}

/// What a global loot rule asks of an NPC (GlobalLootEntry::PassesRules).
pub struct GlobalLootMob {
    pub level: u8,
    pub raid: bool,
    pub rare: bool,
    pub race: u16,
    pub class: u8,
    pub body_type: u8,
    pub hotzone: bool,
}

/// GlobalLoot::RuleTypes
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalLootRule {
    LevelMin,
    LevelMax,
    Race,
    Class,
    BodyType,
    Rare,
    Raid,
    HotZone,
}

/// GlobalLootEntry: a loot table and the rules an NPC must pass to get it.
#[derive(Clone, Debug, PartialEq)]
pub struct GlobalLootEntry {
    pub id: u32,
    pub description: String,
    pub loottable_id: u32,
    pub rules: Vec<(GlobalLootRule, i32)>,
}

impl GlobalLootEntry {
    /// The rules ZoneDatabase::LoadGlobalLoot adds for a row, in its order.
    pub fn from_row(e: &GlobalLoot) -> Self {
        use GlobalLootRule as R;
        let mut rules = vec![];
        for (rule, v) in [
            (R::LevelMin, e.min_level),
            (R::LevelMax, e.max_level),
            (R::Rare, i32::from(e.rare)),
            (R::Raid, i32::from(e.raid)),
        ] {
            if v != 0 {
                rules.push((rule, v));
            }
        }
        for (rule, list) in [
            (R::Race, &e.race),
            (R::Class, &e.class_),
            (R::BodyType, &e.bodytype),
        ] {
            if !list.is_empty() {
                rules.extend(list.split('|').map(|s| (rule, crate::strings::to_int(s))));
            }
        }
        if e.hot_zone != 0 {
            rules.push((R::HotZone, i32::from(e.hot_zone)));
        }
        GlobalLootEntry {
            id: e.id as u32,
            description: e.description.clone(),
            loottable_id: e.loottable_id as u32,
            rules,
        }
    }

    /// GlobalLootEntry::PassesRules
    pub fn passes(&self, m: &GlobalLootMob) -> bool {
        use GlobalLootRule as R;
        let (mut race, mut race_ok) = (false, false);
        let (mut class, mut class_ok) = (false, false);
        let (mut body, mut body_ok) = (false, false);
        for &(rule, v) in &self.rules {
            match rule {
                R::LevelMin if i32::from(m.level) < v => return false,
                R::LevelMax if i32::from(m.level) > v => return false,
                R::Raid if m.raid != (v != 0) => return false,
                R::Rare if m.rare != (v != 0) => return false,
                R::HotZone if m.hotzone != (v != 0) => return false,
                R::Race => {
                    race = true;
                    race_ok |= i32::from(m.race) == v;
                }
                R::Class => {
                    class = true;
                    class_ok |= i32::from(m.class) == v;
                }
                R::BodyType => {
                    body = true;
                    body_ok |= i32::from(m.body_type) == v;
                }
                _ => {}
            }
        }
        !(race && !race_ok) && !(class && !class_ok) && !(body && !body_ok)
    }
}

/// GlobalLootManager::GetGlobalLootTables
pub fn global_loot_tables(entries: &[GlobalLootEntry], m: &GlobalLootMob) -> Vec<u32> {
    entries
        .iter()
        .filter(|e| e.passes(m))
        .map(|e| e.loottable_id)
        .collect()
}

/// NPC::AddLootTable(loottable_id, is_global = false). The table must be in `cache`.
pub fn add_loot_table(
    n: &mut Npc,
    cache: &LootCache,
    loottable_id: u32,
    rng: &mut dyn ZoneRandom,
    ctx: &RollCtx,
) {
    add_loot_table_ex(n, cache, loottable_id, false, rng, ctx);
}

/// NPC::AddLootTable(loottable_id, is_global): a global table keeps the coin the NPC has and rolls
/// no cash of its own.
pub fn add_loot_table_ex(
    n: &mut Npc,
    cache: &LootCache,
    loottable_id: u32,
    is_global: bool,
    rng: &mut dyn ZoneRandom,
    ctx: &RollCtx,
) {
    // a GM spawn (no npc type) gets no loot
    if n.npc_type.npc_id == 0 {
        return;
    }
    // an NPC that resumes from a zone suspend keeps what it was saved with (loot.cpp:38-41)
    if n.resumed_from_suspend {
        return;
    }
    if !is_global {
        n.loot_coin = Coin::default();
    }
    let Some(l) = cache.table_passing(loottable_id, ctx.content) else {
        return;
    };
    let (mut min_cash, mut max_cash) = (l.mincash, l.maxcash);
    if min_cash > max_cash {
        std::mem::swap(&mut min_cash, &mut max_cash);
    }
    let avg = l.avgcoin;
    let cash = if is_global {
        0
    } else if max_cash > 0 && avg > 0 && (min_cash..=max_cash).contains(&avg) {
        let upper_chance = (avg - min_cash) as f32 / (max_cash - min_cash) as f32;
        let roll = rng.real(0.0, 1.0) as f32;
        if roll < upper_chance {
            rng.int(avg as i32, max_cash as i32)
        } else {
            rng.int(min_cash as i32, avg as i32)
        }
    } else {
        rng.int(min_cash as i32, max_cash as i32)
    } as u32;
    if cash != 0 {
        n.loot_coin = Coin::from_copper(cash);
    }
    for lte in cache.table_entries(loottable_id) {
        for _ in 1..=(u32::from(lte.multiplier).wrapping_mul(ctx.global_multiplier)) {
            let probability = lte.probability;
            let mut drop_chance = 0.0f32;
            if (0.0..=100.0).contains(&probability) {
                drop_chance = rng.real(0.0, 100.0) as f32;
            }
            if probability != 0.0 && (probability == 100.0 || drop_chance <= probability) {
                add_loot_drop_table(
                    n,
                    cache,
                    lte.lootdrop_id,
                    lte.droplimit,
                    lte.mindrop,
                    rng,
                    ctx,
                );
            }
        }
    }
    update_equipment_light(n, ctx.item);
}

/// NPC::UpdateEquipmentLight: the brightest worn item (not the ammo), or a lit common item carried
/// when that is brighter.
pub fn update_equipment_light(n: &mut Npc, item: &dyn Fn(u32) -> Option<Arc<ItemData>>) {
    use crate::inventory_profile::{light_level_greater, light_type_to_level};
    let mut light = 0u8;
    // a bot's light comes from its inventory (`m_inv.FindBrightestLightType`)
    for (i, e) in n.item_source().iter().enumerate() {
        if i as i16 == crate::inventory_profile::invslot::slotAmmo {
            continue;
        }
        if let Some(e) = e
            && light_level_greater(e.Light as u8, light)
        {
            light = e.Light as u8;
        }
    }
    let mut general = 0u8;
    for l in &n.loot_items {
        if let Some(it) = item(l.item_id)
            && it.ItemClass == 0
            && (9..=13).contains(&it.Light)
            && light_type_to_level(it.Light as u8) != 0
        {
            general = it.Light as u8;
        }
    }
    if light_level_greater(general, light) {
        light = general;
    }
    n.equipment_light = light;
}

/// NPC::AddLootDropTable
pub fn add_loot_drop_table(
    n: &mut Npc,
    cache: &LootCache,
    lootdrop_id: u32,
    mut drop_limit: u8,
    min_drop: u8,
    rng: &mut dyn ZoneRandom,
    ctx: &RollCtx,
) {
    let le = cache.drop_entries(lootdrop_id, ctx.content);
    if cache
        .drop(lootdrop_id, ctx.content)
        .is_none_or(|d| d.id == 0)
        || le.is_empty()
    {
        return;
    }
    if drop_limit == 0 && min_drop == 0 {
        for e in &le {
            for _ in 0..e.multiplier {
                if rng.real(0.0, 100.0) <= f64::from(e.chance)
                    && meets_level_requirements(n.level, e)
                    && let Some(item) = (ctx.item)(e.item_id as u32)
                {
                    let item = dropped_item(n, &item, rng, ctx);
                    add_loot_drop(n, &item, e);
                }
            }
        }
        return;
    }
    if le.len() > 100 && drop_limit == 0 {
        drop_limit = 10;
    }
    if drop_limit < min_drop {
        drop_limit = min_drop;
    }
    let mut roll_t = 0.0f32;
    let mut no_loot_prob = 1.0f32;
    let mut roll_table_chance_bypass = false;
    let mut active_item_list = false;
    for e in &le {
        if (ctx.item)(e.item_id as u32).is_some() && meets_level_requirements(n.level, e) {
            roll_t += e.chance;
            if e.chance >= 100.0 {
                roll_table_chance_bypass = true;
            } else {
                no_loot_prob *= (100.0 - e.chance) / 100.0;
            }
            active_item_list = true;
        }
    }
    if !active_item_list {
        return;
    }
    let mut drops = 0u32;
    for _ in 0..drop_limit {
        if drops < u32::from(min_drop)
            || roll_table_chance_bypass
            || rng.real(0.0, 1.0) as f32 >= no_loot_prob
        {
            let mut roll = rng.real(0.0, f64::from(roll_t)) as f32;
            for e in &le {
                let Some(item) = (ctx.item)(e.item_id as u32) else {
                    continue;
                };
                if !meets_level_requirements(n.level, e) {
                    continue;
                }
                if roll < e.chance {
                    let first = dropped_item(n, &item, rng, ctx);
                    add_loot_drop(n, &first, e);
                    drops += 1;
                    for _ in 1..e.multiplier.max(1) {
                        let c_roll = rng.real(0.0, 100.0) as f32;
                        if c_roll <= e.chance {
                            let again = dropped_item(n, &item, rng, ctx);
                            add_loot_drop(n, &again, e);
                        }
                    }
                    break;
                }
                roll -= e.chance;
            }
        }
    }
}

/// NPC::AddLootDrop (wear_change = false: the spawn packet shows what the NPC wears).
pub fn add_loot_drop(n: &mut Npc, item: &Arc<ItemData>, e: &LootdropEntries) {
    // an NPC that resumes from a zone suspend keeps what it was saved with (loot.cpp:296-299)
    if n.resumed_from_suspend {
        return;
    }
    // "unsure if required to equip, YOLO for now" (loot.cpp:348-355): a bow and an arrow in the loot are enough to shoot
    match item.ItemType {
        5 => n.has_bow = true,
        27 => n.has_arrow = true,
        _ => {}
    }
    let mut li = LootItem::new(item.ID);
    li.charges = e.item_charges;
    li.trivial_min_level = e.trivial_min_level;
    li.trivial_max_level = e.trivial_max_level;
    li.lootdrop_id = e.lootdrop_id;
    let mut found = false;
    let mut found_slot = -1i16;
    if e.equip_item > 0 {
        // Equip rules: NoPet items are never worn; an empty slot comes first, then AC (then HP)
        // upgrades; an item that fits several slots takes the last one where it is better.
        if item.NoPet == 0 {
            let slots = item.Slots;
            let (ac, hp) = (item.AC, item.HP);
            let mut i = 0usize;
            while !found && i < n.equipment.len() {
                let bit = 1u32 << i;
                if slots & bit != 0 {
                    match n.equipment[i].clone() {
                        Some(comp) => {
                            let (cac, chp) = (comp.AC, comp.HP);
                            if ac > cac || (ac == cac && hp > chp) {
                                if slots != bit {
                                    found_slot = i as i16;
                                } else {
                                    let Some(old) =
                                        n.loot_items.iter_mut().find(|l| l.equip_slot == i as i16)
                                    else {
                                        i += 1;
                                        continue;
                                    };
                                    old.equip_slot = -1;
                                    n.equipment[i] = Some(item.clone());
                                    found_slot = i as i16;
                                    found = true;
                                }
                            }
                        }
                        None => {
                            n.equipment[i] = Some(item.clone());
                            found_slot = i as i16;
                            found = true;
                        }
                    }
                }
                i += 1;
            }
        }
        if !found && found_slot >= 0 {
            n.equipment[found_slot as usize] = Some(item.clone());
            found = true;
        }
        // SetFacestab(true) unless Combat:ClassicNPCBackstab (the rule is read when the NPC backstabs)
        if found_slot == 13 && item.Damage > 0 {
            n.can_facestab = true;
        }
        if found {
            li.equip_slot = found_slot;
        }
    }
    n.loot_items.push(li);
}

/// NPC::AddItem(item, charges, equip_item, augments): an item on the loot list that no table rolled
/// (a quest script's). The wear change packet is not sent: the spawn packet shows what is worn.
pub fn npc_add_item(n: &mut Npc, item: &Arc<ItemData>, charges: u16, equip: bool, augs: [u32; 6]) {
    let e = LootdropEntries {
        item_charges: charges,
        equip_item: u8::from(equip),
        ..LootdropEntries::default()
    };
    add_loot_drop(n, item, &e);
    if let Some(l) = n.loot_items.last_mut() {
        l.augs = augs;
    }
}

/// NPC::RemoveItem(item_id, quantity, slot): without a quantity and a slot the first such item goes; with
/// a quantity the stack worn in that slot shrinks, or goes when it is that small.
pub fn npc_remove_item(n: &mut Npc, item_id: u32, quantity: u16, slot: u16) {
    let found = n.loot_items.iter().position(|i| {
        i.item_id == item_id
            && ((slot == 0 && quantity == 0) || (i.equip_slot as u16 == slot && quantity >= 1))
    });
    let Some(p) = found else { return };
    if slot == 0 && quantity == 0 || n.loot_items[p].charges <= quantity {
        n.loot_items.remove(p);
    } else {
        n.loot_items[p].charges -= quantity;
    }
}

/// NPC::CheckTrivialMinMaxLevelDrop: items the killer's level makes trivial are dropped from
/// the loot (the worn item stays on the NPC: the C++ only re-sends the same wear change).
pub fn check_trivial_min_max_level_drop(n: &mut Npc, killer_level: u16) {
    n.loot_items.retain(|i| {
        !((i.trivial_min_level > 0 && killer_level < i.trivial_min_level)
            || (i.trivial_max_level > 0 && killer_level > i.trivial_max_level))
    });
}

impl Server {
    /// NPC::UpdateEquipmentLight, then `if (UpdateActiveLight()) SendAppearancePacket(Light, ...)`: what the
    /// NPC's loot changed is shown to everybody when its light did.
    pub(crate) fn npc_update_light(&mut self, id: u16) {
        let source = &self.items.source;
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let old = n.active_light();
        update_equipment_light(n, &|i| source.get_item(i));
        let new = n.active_light();
        if crate::inventory_profile::light_type_to_level(new)
            != crate::inventory_profile::light_type_to_level(old)
        {
            // AppearanceType::Light
            self.send_appearance(id, 5, u32::from(new), false);
        }
    }

    /// `Zone::ReloadLootTables` (ClearLootTables, then the loot tables of the NPCs in the zone) for #reload loot.
    pub(crate) async fn reload_loot_tables(&mut self) {
        if let Some(z) = self.zone.as_mut() {
            z.spawns.loot = LootCache::default();
        }
        let mut ids: Vec<u32> = self
            .entity
            .npcs
            .values()
            .map(|n| n.npc_type.loottable_id)
            .filter(|&id| id != 0)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        self.load_loot_tables(&ids).await;
    }

    /// Zone::LoadLootTables(loottable_ids) into the zone cache: the ones it does not have, in one set of queries. With one id it is
    /// Zone::LoadLootTable(loottable_id).
    pub(crate) async fn load_loot_tables(&mut self, ids: &[u32]) {
        let Some(z) = self.zone.as_ref() else { return };
        let join = |ids: &[u32]| ids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        let missing: Vec<u32> = ids
            .iter()
            .copied()
            .filter(|&id| id != 0 && z.spawns.loot.table(id).is_none())
            .collect();
        if missing.is_empty() {
            return;
        }
        let id = join(&missing);
        let db = self.db.clone();
        let rows = ok(
            async {
                let mut c = db.conn().await?;
                let tables = db
                    .repo::<Loottable>()
                    .get_where(&mut c, &format!("id IN ({id})"))
                    .await?;
                let entries = db
                    .repo::<LoottableEntries>()
                    .get_where(&mut c, &format!("loottable_id IN ({id})"))
                    .await?;
                let mut ids: Vec<u32> = entries.iter().map(|e| e.lootdrop_id).collect();
                ids.sort_unstable();
                ids.dedup();
                if ids.is_empty() {
                    log!(Loot, "No lootdrops to load for loottable(s) [{id}]");
                    return Ok((tables, entries, vec![], vec![]));
                }
                let list = join(&ids);
                let drops = db
                    .repo::<Lootdrop>()
                    .get_where(&mut c, &format!("id IN ({list})"))
                    .await?;
                let drop_entries = db
                    .repo::<LootdropEntries>()
                    .get_where(&mut c, &format!("lootdrop_id IN ({list})"))
                    .await?;
                Ok((tables, entries, drops, drop_entries))
            }
            .await,
            "LoadLootTables",
        );
        let item_ids: Vec<u32> = rows.3.iter().map(|e| e.item_id as u32).collect();
        // Guard: without the items a cached table would drop nothing until a reload (the C++ has them in shared memory). Not cached,
        // the next NPC that has the table reads it again (this one gets no coin either).
        let rules = self.rules.clone();
        if let Err(e) = self.items.source.load(&self.db, &rules, item_ids).await {
            crate::db::note_err(&e);
            log!(Error, "MySQL query failed (LoadLootTables, items): {e}");
            return;
        }
        if let Some(z) = self.zone.as_mut() {
            z.spawns.loot.merge(rows.0, rows.1, rows.2, rows.3);
        }
    }

    /// NPC::AddLootTable() for a freshly spawned NPC (Spawn2::Process), then the global loot tables
    /// the NPC passes (`CheckGlobalLootTables`) unless its type skips them.
    pub(crate) async fn npc_add_loot_table(&mut self, n: &mut Npc) {
        if n.npc_type.npc_id == 0 {
            return;
        }
        let id = n.npc_type.loottable_id;
        self.roll_loot_table(n, id, false).await;
        if n.npc_type.skip_global_loot {
            return;
        }
        let hotzone = self.zone.as_ref().is_some_and(|z| z.is_hotzone);
        let mob = GlobalLootMob {
            level: n.level,
            raid: n.npc_type.raid_target,
            rare: n.npc_type.rare_spawn,
            race: n.race,
            class: n.class_,
            body_type: n.npc_type.bodytype,
            hotzone,
        };
        let tables = self
            .zone
            .as_ref()
            .map(|z| global_loot_tables(&z.spawns.global_loot, &mob))
            .unwrap_or_default();
        for t in tables {
            self.roll_loot_table(n, t, true).await;
        }
    }

    pub(crate) async fn roll_loot_table(&mut self, n: &mut Npc, id: u32, is_global: bool) {
        self.load_loot_tables(&[id]).await;
        // the items a fork may swap a drop for have to be known before the roll
        let candidates: Vec<u32> = {
            let hooks = self.npc_hooks.clone();
            let rules = &self.rules;
            self.zone.as_ref().map_or(vec![], |z| {
                let cache = &z.spawns.loot;
                cache
                    .table_entries(id)
                    .iter()
                    .flat_map(|lte| cache.drop_entries(lte.lootdrop_id, &self.content))
                    .flat_map(|e| hooks.loot_item_candidates(rules, e.item_id as u32))
                    .collect()
            })
        };
        if !candidates.is_empty() {
            self.load_items(candidates).await;
        }
        let Some(z) = self.zone.as_mut() else { return };
        let spawns = &mut *z.spawns;
        let items = &self.items;
        let hooks = self.npc_hooks.clone();
        let rules = &self.rules;
        let exists = |i: u32| items.source.get_item(i).is_some();
        let upgrade = |t: &NpcType, id: u32, rng: &mut dyn ZoneRandom| {
            hooks.loot_item(rules, t, id, rng, &exists)
        };
        let ctx = RollCtx {
            global_multiplier: self.rules.i("Zone:GlobalLootMultiplier").max(0) as u32,
            content: &self.content,
            item: &|i| items.source.get_item(i),
            upgrade: Some(&upgrade),
        };
        add_loot_table_ex(n, &spawns.loot, id, is_global, spawns.random.as_mut(), &ctx);
    }

    /// ZoneDatabase::LoadGlobalLoot: the enabled `global_loot` rows of this zone.
    pub(crate) async fn load_global_loot(&mut self) {
        let Some(z) = self.zone.as_ref() else { return };
        let zone_id = z.zone_id.to_string();
        let w = format!("`enabled` = 1 {}", self.content.filter_criteria());
        let db = self.db.clone();
        let rows: Vec<GlobalLoot> = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<GlobalLoot>().get_where(&mut c, &w).await
            }
            .await,
            "LoadGlobalLoot",
        );
        if rows.is_empty() {
            return;
        }
        log!(
            Info,
            "Loaded [{}] Global Loot Entr{}.",
            rows.len(),
            if rows.len() != 1 { "ies" } else { "y" }
        );
        let entries: Vec<GlobalLootEntry> = rows
            .iter()
            .filter(|e| e.zone.is_empty() || e.zone.split('|').any(|z| z == zone_id))
            .map(GlobalLootEntry::from_row)
            .collect();
        if let Some(z) = self.zone.as_mut() {
            z.spawns.global_loot = entries;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::npc_types::NpcType;
    use crate::random::Scripted;

    /// #reload loot (Zone::ReloadLootTables): the cache is emptied, then refilled from the NPCs' tables only.
    #[tokio::test]
    async fn reloading_the_loot_tables_drops_what_no_npc_uses() {
        let (mut s, _): (Server, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.zone.as_mut().unwrap().spawns.loot.tables.push(Loottable {
            id: 99,
            ..Default::default()
        });
        s.reload_loot_tables().await;
        assert!(s.zone.as_ref().unwrap().spawns.loot.table(99).is_none());
    }

    fn item(id: u32, slots: u32, ac: i32) -> Arc<ItemData> {
        let mut it: ItemData = eq_rof2::pod::zeroed();
        it.ID = id;
        it.Slots = slots;
        it.AC = ac;
        Arc::new(it)
    }

    fn items() -> Vec<Arc<ItemData>> {
        vec![
            item(1001, 0, 0),
            item(1002, 0, 0),
            item(2001, 1 << 17, 5),
            item(2002, 1 << 17, 9),
            item(2003, (1 << 2) | (1 << 3), 1),
        ]
    }

    fn npc(level: u8) -> Npc {
        let t = NpcType {
            npc_id: 7,
            level,
            ..NpcType::default()
        };
        Npc::new(Arc::new(t), 0, [0.0; 4], None)
    }

    fn table(mincash: u32, maxcash: u32, avgcoin: u32) -> Loottable {
        Loottable {
            id: 1,
            mincash,
            maxcash,
            avgcoin,
            ..Loottable::default()
        }
    }

    fn lte(multiplier: u8, droplimit: u8, mindrop: u8, probability: f32) -> LoottableEntries {
        LoottableEntries {
            loottable_id: 1,
            lootdrop_id: 10,
            multiplier,
            droplimit,
            mindrop,
            probability,
        }
    }

    fn lde(item_id: i32, chance: f32, multiplier: u8) -> LootdropEntries {
        LootdropEntries {
            lootdrop_id: 10,
            item_id,
            chance,
            multiplier,
            ..LootdropEntries::default()
        }
    }

    fn cache(t: Loottable, e: LoottableEntries, d: Vec<LootdropEntries>) -> LootCache {
        let mut c = LootCache::default();
        c.merge(
            vec![t],
            vec![e],
            vec![Lootdrop {
                id: 10,
                ..Lootdrop::default()
            }],
            d,
        );
        c
    }

    /// A zone's boot merges the rows of all its loot tables at once (`Zone::LoadLootTables`): the cache is what one merge per table
    /// gives, with a drop two tables share, one whose row is missing and an entry listed twice. One difference, the C++'s own: a
    /// table without entries is cached (its coin is rolled) only when another table of the load has some.
    /// Before, the boot read each table by itself.
    #[test]
    fn all_the_tables_at_once_give_what_one_at_a_time_gives() {
        let table = |id| Loottable {
            id,
            ..Loottable::default()
        };
        let entry = |loottable_id, lootdrop_id| LoottableEntries {
            loottable_id,
            lootdrop_id,
            ..lte(1, 0, 0, 100.0)
        };
        let drop = |id| Lootdrop {
            id,
            ..Lootdrop::default()
        };
        let item = |lootdrop_id, item_id, chance| LootdropEntries {
            lootdrop_id,
            ..lde(item_id, chance, 1)
        };
        let entries = [
            entry(1, 10),
            entry(1, 11),
            entry(2, 11),
            entry(2, 12),
            entry(2, 13),
        ];
        let drops = [10, 11, 12].map(drop);
        let items = [
            item(10, 1001, 5.0),
            item(11, 1002, 6.0),
            item(11, 1001, 7.0),
            item(11, 1002, 8.0),
            item(12, 2001, 9.0),
            item(13, 2002, 10.0),
        ];
        let mut one = LootCache::default();
        for id in 1..=3 {
            let e: Vec<_> = entries
                .iter()
                .filter(|e| e.loottable_id == id)
                .cloned()
                .collect();
            let has = |d: u32| e.iter().any(|e| e.lootdrop_id == d);
            one.merge(
                vec![table(id)],
                e.clone(),
                drops.iter().filter(|d| has(d.id)).cloned().collect(),
                items
                    .iter()
                    .filter(|i| has(i.lootdrop_id))
                    .cloned()
                    .collect(),
            );
        }
        let mut all = LootCache::default();
        all.merge(
            (1..=3).map(table).collect(),
            entries.to_vec(),
            drops.to_vec(),
            items.to_vec(),
        );
        assert!(all.table(3).is_some() && one.table(3).is_none());
        for id in 1..=2 {
            assert!(all.table(id).is_some() && one.table(id).is_some());
            assert_eq!(all.table_entries(id).len(), id as usize + 1);
            assert_eq!(
                format!("{:?}", all.table_entries(id)),
                format!("{:?}", one.table_entries(id))
            );
        }
        for id in 10..=13 {
            assert_eq!(all.drop(id, &Default::default()).is_some(), id != 13);
            assert_eq!(
                format!("{:?}", all.drop_entries(id, &Default::default())),
                format!("{:?}", one.drop_entries(id, &Default::default()))
            );
        }
        assert_eq!(
            all.drop_entries(11, &Default::default()).len(),
            2,
            "the entry listed twice"
        );
        assert!(
            all.drop_entries(13, &Default::default()).is_empty(),
            "no lootdrop row"
        );
    }

    /// Zone::GetLootdrop and GetLootdropEntries leave out what the expansion or the flags rule out.
    #[test]
    fn lootdrops_and_their_entries_are_content_filtered() {
        use eq_db_repos::tables::content_flags::ContentFlags;
        let row = |min_expansion, flags: &str| {
            let e = LootdropEntries {
                min_expansion,
                max_expansion: -1,
                content_flags: flags.into(),
                ..lde(1002, 100.0, 1)
            };
            cache(
                table(0, 0, 0),
                lte(1, 0, 0, 100.0),
                vec![lde(1001, 100.0, 1), e],
            )
        };
        let dropped = |c: &LootCache, content: &WorldContent| {
            let all = items();
            let lookup = move |id: u32| all.iter().find(|i| i.ID == id).cloned();
            let ctx = RollCtx {
                upgrade: None,
                global_multiplier: 1,
                content,
                item: &lookup,
            };
            let mut n = npc(10);
            add_loot_table(&mut n, c, 1, &mut Scripted::new(&[0.0; 8]), &ctx);
            ids(&n)
        };
        let mut content = WorldContent {
            current_expansion: 3,
            ..Default::default()
        };
        // an entry of a later expansion, or behind a flag that is off
        assert_eq!(dropped(&row(4, ""), &content), [1001]);
        assert_eq!(dropped(&row(-1, "on"), &content), [1001]);
        // the lootdrop row itself
        let mut later = row(-1, "");
        later.drops[0].min_expansion = 4;
        assert!(dropped(&later, &content).is_empty());
        let mut flagged = row(-1, "");
        flagged.drops[0].content_flags = "on".into();
        assert!(dropped(&flagged, &content).is_empty());
        // expansion -1 lifts the expansion limits, not the flags
        content.current_expansion = -1;
        assert_eq!(dropped(&row(4, ""), &content), [1001, 1002]);
        assert_eq!(dropped(&later, &content), [1001, 1002]);
        assert_eq!(dropped(&row(-1, "on"), &content), [1001]);
        content.content_flags = vec![ContentFlags {
            flag_name: "on".into(),
            enabled: 1,
            ..Default::default()
        }];
        assert_eq!(dropped(&row(-1, "on"), &content), [1001, 1002]);
        assert_eq!(dropped(&flagged, &content), [1001, 1002]);
    }

    fn roll(n: &mut Npc, c: &LootCache, mult: u32, script: &[f64]) -> Scripted {
        let all = items();
        let lookup = move |id: u32| all.iter().find(|i| i.ID == id).cloned();
        let ctx = RollCtx {
            upgrade: None,
            global_multiplier: mult,
            content: &WorldContent::default(),
            item: &lookup,
        };
        let mut rng = Scripted::new(script);
        add_loot_table(n, c, 1, &mut rng, &ctx);
        rng
    }

    fn ids(n: &Npc) -> Vec<u32> {
        n.loot_items.iter().map(|i| i.item_id).collect()
    }

    #[test]
    fn a_hook_can_swap_a_drop_for_a_known_item() {
        let c = cache(
            table(0, 0, 0),
            lte(1, 0, 0, 100.0),
            vec![lde(1001, 100.0, 1), lde(1002, 100.0, 1)],
        );
        let all = items();
        let lookup = move |id: u32| all.iter().find(|i| i.ID == id).cloned();
        // 1001 becomes 2001 (known), 1002 becomes 9999 (unknown: stays)
        let up = |_: &NpcType, id: u32, _: &mut dyn ZoneRandom| match id {
            1001 => Some(2001),
            1002 => Some(9999),
            _ => None,
        };
        let ctx = RollCtx {
            upgrade: Some(&up),
            global_multiplier: 1,
            content: &WorldContent::default(),
            item: &lookup,
        };
        let mut n = npc(10);
        let mut rng = Scripted::new(&[0.0, 0.0, 0.0, 0.0]);
        add_loot_table(&mut n, &c, 1, &mut rng, &ctx);
        let mut got = ids(&n);
        got.sort_unstable();
        assert_eq!(got, vec![1002, 2001]);
    }

    fn global_row() -> GlobalLoot {
        GlobalLoot {
            id: 1,
            loottable_id: 1,
            enabled: 1,
            ..GlobalLoot::default()
        }
    }

    fn mob(level: u8, race: u16, class: u8) -> GlobalLootMob {
        GlobalLootMob {
            level,
            raid: false,
            rare: false,
            race,
            class,
            body_type: 1,
            hotzone: false,
        }
    }

    #[test]
    fn global_loot_rules_follow_passes_rules() {
        let mut r = global_row();
        r.min_level = 10;
        r.max_level = 20;
        r.race = "1|2".into();
        r.class_ = "5".into();
        let e = GlobalLootEntry::from_row(&r);
        assert_eq!(
            e.rules,
            vec![
                (GlobalLootRule::LevelMin, 10),
                (GlobalLootRule::LevelMax, 20),
                (GlobalLootRule::Race, 1),
                (GlobalLootRule::Race, 2),
                (GlobalLootRule::Class, 5)
            ]
        );
        assert!(e.passes(&mob(15, 2, 5)), "any of the races");
        assert!(!e.passes(&mob(9, 2, 5)), "below the minimum level");
        assert!(!e.passes(&mob(21, 2, 5)), "above the maximum level");
        assert!(!e.passes(&mob(15, 3, 5)), "none of the races");
        assert!(!e.passes(&mob(15, 1, 6)), "not the class");
        // rare, raid and hot zone are must-be / must-not-be
        let mut r = global_row();
        r.rare = 1;
        r.hot_zone = 1;
        let e = GlobalLootEntry::from_row(&r);
        let mut m = mob(1, 1, 1);
        assert!(!e.passes(&m));
        m.rare = true;
        assert!(!e.passes(&m), "not a hot zone");
        m.hotzone = true;
        assert!(e.passes(&m));
        // a row without rules is every NPC's, and the tables come back in entry order
        let all = GlobalLootEntry::from_row(&global_row());
        let mut second = all.clone();
        second.loottable_id = 9;
        assert_eq!(
            global_loot_tables(&[all, second], &mob(1, 1, 1)),
            vec![1, 9]
        );
    }

    #[test]
    fn a_global_table_adds_items_and_keeps_the_coin() {
        let c = cache(
            table(500, 500, 0),
            lte(1, 0, 0, 100.0),
            vec![lde(1001, 100.0, 1)],
        );
        let mut n = npc(10);
        n.loot_coin = Coin::from_copper(77);
        let all = items();
        let lookup = move |id: u32| all.iter().find(|i| i.ID == id).cloned();
        let ctx = RollCtx {
            upgrade: None,
            global_multiplier: 1,
            content: &WorldContent::default(),
            item: &lookup,
        };
        let mut rng = Scripted::new(&[100.0, 100.0]);
        add_loot_table_ex(&mut n, &c, 1, true, &mut rng, &ctx);
        assert_eq!(
            n.loot_coin,
            Coin::from_copper(77),
            "no cash is rolled and the coin stays"
        );
        assert_eq!(ids(&n), vec![1001]);
    }

    #[test]
    fn coin_is_split_into_denominations() {
        assert_eq!(
            Coin::from_copper(1234),
            Coin {
                platinum: 1,
                gold: 2,
                silver: 3,
                copper: 4
            }
        );
        let c = cache(
            table(10, 2000, 0),
            lte(1, 0, 0, 0.0),
            vec![lde(1001, 100.0, 1)],
        );
        let mut n = npc(10);
        // no average coin: Int(min, max) once
        let rng = roll(&mut n, &c, 1, &[1234.0]);
        assert_eq!(n.loot_coin, Coin::from_copper(1234));
        assert_eq!(rng.calls[0], ("int", 10.0, 2000.0, 1234.0));
    }

    #[test]
    fn average_coin_picks_a_half_with_the_real_roll() {
        // avg 500 of 100..1100: upper half chance 0.4; roll 0.3 < 0.4 takes Int(avg, max)
        let c = cache(
            table(100, 1100, 500),
            lte(1, 0, 0, 0.0),
            vec![lde(1001, 100.0, 1)],
        );
        let mut n = npc(10);
        let rng = roll(&mut n, &c, 1, &[0.3, 900.0]);
        assert_eq!(rng.calls[1], ("int", 500.0, 1100.0, 900.0));
        assert_eq!(n.loot_coin, Coin::from_copper(900));
        // roll 0.5 takes Int(min, avg)
        let mut n = npc(10);
        let rng = roll(&mut n, &c, 1, &[0.5, 200.0]);
        assert_eq!(rng.calls[1], ("int", 100.0, 500.0, 200.0));
        // min > max swaps
        let c = cache(
            table(50, 10, 0),
            lte(1, 0, 0, 0.0),
            vec![lde(1001, 100.0, 1)],
        );
        let mut n = npc(10);
        let rng = roll(&mut n, &c, 1, &[25.0]);
        assert_eq!(rng.calls[0], ("int", 10.0, 50.0, 25.0));
    }

    #[test]
    fn probability_gate_and_droplimit_zero_scan_each_entry() {
        let d = vec![lde(1001, 60.0, 1), lde(1002, 40.0, 2)];
        let c = cache(table(0, 0, 0), lte(1, 0, 0, 50.0), d.clone());
        // cash Int(0,0), gate 30 <= 50, entry 1 59 <= 60, entry 2: 41 > 40, then 40 <= 40
        let mut n = npc(10);
        roll(&mut n, &c, 1, &[0.0, 30.0, 59.0, 41.0, 40.0]);
        assert_eq!(ids(&n), [1001, 1002]);
        // gate 51 > 50 drops nothing
        let mut n = npc(10);
        roll(&mut n, &c, 1, &[0.0, 51.0]);
        assert!(n.loot_items.is_empty());
        // probability 100 always passes (its gate roll is still drawn); 0 never does
        let c = cache(table(0, 0, 0), lte(1, 0, 0, 100.0), d.clone());
        let mut n = npc(10);
        let rng = roll(&mut n, &c, 1, &[0.0, 99.0, 0.0, 0.0, 0.0]);
        assert_eq!(rng.calls.len(), 5, "cash, gate and 3 entry rolls");
        assert_eq!(ids(&n), [1001, 1002, 1002]);
        let c = cache(table(0, 0, 0), lte(1, 0, 0, 0.0), d);
        let mut n = npc(10);
        let rng = roll(&mut n, &c, 1, &[]);
        assert_eq!(rng.calls.len() - 1, 1, "only the gate roll after the cash");
        assert!(n.loot_items.is_empty());
    }

    #[test]
    fn global_multiplier_and_table_multiplier_repeat_the_gate() {
        let d = vec![lde(1001, 100.0, 1)];
        let c = cache(table(0, 0, 0), lte(2, 0, 0, 100.0), d);
        let mut n = npc(10);
        roll(&mut n, &c, 3, &[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        // 2 * 3 passes, each rolls the single entry (100 chance, roll 0)
        assert_eq!(ids(&n), [1001; 6]);
    }

    #[test]
    fn mindrop_forces_picks_and_the_no_loot_roll_decides_the_rest() {
        let d = vec![lde(1001, 30.0, 1), lde(1002, 70.0, 1)];
        let c = cache(table(0, 0, 0), lte(1, 2, 1, 100.0), d);
        // cash, then pick 1 (below mindrop): Real(0,100)=75: A 75<30 no, 45<70 -> B.
        // pick 2: Real(0,1)=0.5 >= no-loot .21 -> Real(0,100)=10 -> A
        let mut n = npc(10);
        let rng = roll(&mut n, &c, 1, &[0.0, 0.0, 75.0, 0.5, 10.0]);
        assert_eq!(ids(&n), [1002, 1001]);
        assert_eq!(rng.calls[2], ("real", 0.0, 100.0, 75.0));
        // pick 2 with 0.1 < .21: nothing more
        let mut n = npc(10);
        roll(&mut n, &c, 1, &[0.0, 0.0, 75.0, 0.1]);
        assert_eq!(ids(&n), [1002]);
    }

    #[test]
    fn extra_charges_roll_against_the_chance() {
        // one entry of multiplier 3: the pick, then two more rolls against 100 * chance
        let c = cache(
            table(0, 0, 0),
            lte(1, 1, 0, 100.0),
            vec![lde(1001, 100.0, 3)],
        );
        let mut n = npc(10);
        // cash, gate, bypass pick Real(0,100)=0 -> item; extra rolls 50 <= 100 yes, 100 <= 100 yes
        roll(&mut n, &c, 1, &[0.0, 0.0, 0.0, 50.0, 100.0]);
        assert_eq!(ids(&n), [1001; 3]);
    }

    #[test]
    fn npc_level_limits_and_missing_items_are_skipped() {
        let mut a = lde(1001, 100.0, 1);
        a.npc_min_level = 20;
        let mut b = lde(1002, 100.0, 1);
        b.npc_max_level = 5;
        let missing = lde(9999, 100.0, 1);
        let c = cache(table(0, 0, 0), lte(1, 0, 0, 100.0), vec![a, b, missing]);
        let mut n = npc(10);
        roll(&mut n, &c, 1, &[0.0, 0.0, 0.0, 0.0]);
        assert!(n.loot_items.is_empty());
        let mut n = npc(25);
        roll(&mut n, &c, 1, &[0.0, 0.0, 0.0, 0.0]);
        assert_eq!(ids(&n), [1001]);
    }

    #[test]
    fn a_looted_primary_weapon_with_damage_lets_the_npc_facestab() {
        let mut sword: ItemData = eq_rof2::pod::zeroed();
        sword.ID = 3001;
        sword.Slots = 1 << 13;
        sword.Damage = 9;
        let mut stick = sword;
        stick.ID = 3002;
        stick.Damage = 0;
        let e = LootdropEntries {
            equip_item: 1,
            ..lde(3001, 100.0, 1)
        };
        let mut n = npc(10);
        add_loot_drop(&mut n, &Arc::new(stick), &e);
        assert!(!n.can_facestab);
        let mut n = npc(10);
        add_loot_drop(&mut n, &Arc::new(sword), &e);
        assert!(n.can_facestab);
    }

    /// NPC::UpdateEquipmentLight: a worn torch, and then a carried lightstone that is brighter, light the
    /// NPC; an innate light stays when it is the brightest. Before, an NPC's light was only its npc_types one.
    #[test]
    fn worn_and_carried_lights_light_the_npc() {
        let mut torch: ItemData = eq_rof2::pod::zeroed();
        torch.ID = 4001;
        torch.Slots = 1 << 14; // secondary
        torch.Light = 1; // candle: level 1
        let mut stone: ItemData = eq_rof2::pod::zeroed();
        stone.ID = 4002;
        stone.Light = 11; // greater lightstone: level 9
        let (torch, stone) = (Arc::new(torch), Arc::new(stone));
        let get = |id| [&torch, &stone].into_iter().find(|i| i.ID == id).cloned();
        let mut n = npc(10);
        add_loot_drop(
            &mut n,
            &torch,
            &LootdropEntries {
                equip_item: 1,
                ..lde(4001, 100.0, 1)
            },
        );
        update_equipment_light(&mut n, &get);
        assert_eq!((n.equipment_light, n.active_light()), (1, 1));
        add_loot_drop(&mut n, &stone, &lde(4002, 100.0, 1));
        update_equipment_light(&mut n, &get);
        assert_eq!(n.active_light(), 11);
        n.loot_items.clear();
        n.equipment = Default::default();
        n.light = 4; // innate lantern
        update_equipment_light(&mut n, &get);
        assert_eq!((n.equipment_light, n.active_light()), (0, 4));
    }

    #[test]
    fn equipment_rules_follow_the_cpp() {
        let all = items();
        let get = |id| all.iter().find(|i| i.ID == id).cloned().unwrap();
        let eq = |id: i32| LootdropEntries {
            equip_item: 1,
            ..lde(id, 100.0, 1)
        };
        let mut n = npc(10);
        add_loot_drop(&mut n, &get(2001), &eq(2001));
        assert_eq!(n.loot_items[0].equip_slot, 17);
        let worn = n.equipment[17].clone().unwrap();
        assert_eq!({ worn.ID }, 2001);
        // a better chest piece takes the slot and unequips the old one
        add_loot_drop(&mut n, &get(2002), &eq(2002));
        assert_eq!(n.loot_items[0].equip_slot, -1);
        assert_eq!(n.loot_items[1].equip_slot, 17);
        // a worse one is only carried
        add_loot_drop(&mut n, &get(2001), &eq(2001));
        assert_eq!(n.loot_items[2].equip_slot, -1);
        // a two-slot item (head or face) takes the first empty slot
        add_loot_drop(&mut n, &get(2003), &eq(2003));
        assert_eq!(n.loot_items[3].equip_slot, 2);
        // no equip_item flag: carried only
        let mut m = npc(10);
        add_loot_drop(&mut m, &get(2001), &lde(2001, 100.0, 1));
        assert_eq!(m.loot_items[0].equip_slot, -1);
        assert!(m.equipment.iter().all(Option::is_none));
    }

    #[test]
    fn worn_loot_shows_in_the_spawn_materials() {
        let mut it: ItemData = eq_rof2::pod::zeroed();
        it.ID = 3000;
        it.Slots = 1 << 17;
        it.Material = 42;
        let mut n = npc(10);
        n.texture = 3;
        assert_eq!(n.equipment_material(1), 3);
        n.equipment[17] = Some(Arc::new(it));
        assert_eq!(n.equipment_material(1), 42);
        let mut w: ItemData = eq_rof2::pod::zeroed();
        w.ID = 3001;
        w.IDFile[0] = b'I' as i8;
        w.IDFile[1] = b'T' as i8;
        w.IDFile[2] = b'1' as i8;
        w.IDFile[3] = b'7' as i8;
        n.equipment[13] = Some(Arc::new(w));
        assert_eq!(n.equipment_material(7), 17);
    }

    #[test]
    fn trivial_levels_drop_items_for_the_killer() {
        let mut n = npc(10);
        for (id, lo, hi) in [(1, 0, 0), (2, 20, 0), (3, 0, 5), (4, 5, 15)] {
            let mut i = LootItem::new(id);
            i.trivial_min_level = lo;
            i.trivial_max_level = hi;
            n.loot_items.push(i);
        }
        check_trivial_min_max_level_drop(&mut n, 10);
        assert_eq!(ids(&n), [1, 4]);
    }

    #[test]
    fn content_filter_and_missing_lootdrops_give_nothing() {
        let c = cache(
            Loottable {
                min_expansion: 1,
                ..table(5, 5, 0)
            },
            lte(1, 0, 0, 100.0),
            vec![lde(1001, 100.0, 1)],
        );
        let all = items();
        let lookup = move |id: u32| all.iter().find(|i| i.ID == id).cloned();
        let ctx = RollCtx {
            upgrade: None,
            global_multiplier: 1,
            content: &WorldContent {
                current_expansion: 0,
                ..Default::default()
            },
            item: &lookup,
        };
        let mut n = npc(10);
        add_loot_table(&mut n, &c, 1, &mut Scripted::new(&[]), &ctx);
        assert!(n.loot_items.is_empty() && n.loot_coin.is_empty());
        // a table without any loottable_entries rows is not cached at all (the C++ returns early)
        let mut empty = LootCache::default();
        empty.merge(vec![table(0, 0, 0)], vec![], vec![], vec![]);
        assert!(empty.table(1).is_none());
    }
}
