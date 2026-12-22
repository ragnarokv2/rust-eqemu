//! common/item_data.cpp (the `EQ::ItemData` checks), the item constants of item_data.h, and the
//! item part of common/shareddb.cpp: `GetItem` and the `LoadItems` row fill.
//!
//! The C++ zone maps every item from shared memory (`items_hash`). Here items come from an
//! [`ItemSource`]; the stock one, [`DbItems`], reads the `items` table through eq-db-repos and keeps
//! the rows it has read. A shared-memory source (the `crates/tools` items layout) can implement the
//! same trait later.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use eq_db_repos::latin1_encode;
use eq_db_repos::tables::items::Items;

pub use eq_rof2::structs::emu::ItemData;

use crate::db::{Db, R};
use crate::pod::strn0cpy;
use crate::rules::Rules;
use crate::{log, strings};

/// EQ::item enums (item_data.h)
pub mod item {
    pub const ITEM_CLASS_COMMON: u8 = 0;
    pub const ITEM_CLASS_BAG: u8 = 1;
    pub const ITEM_CLASS_BOOK: u8 = 2;
    pub const ITEM_TYPE_LARGE_THROWING: u8 = 7;
    pub const ITEM_TYPE_SMALL_THROWING: u8 = 19;
    pub const ITEM_TYPE_POTION: u8 = 21;
    pub const ITEM_TYPE_ARROW: u8 = 27;
    pub const ITEM_TYPE_ALCOHOL: u8 = 38;
    pub const BAG_TYPE_QUIVER: u8 = 2;
    pub const BAG_TYPE_BANDOLIER: u8 = 8;
    pub const BAG_TYPE_TRADERS_SATCHEL: u8 = 51;
    pub const ITEM_EFFECT_EXPENDABLE: u8 = 3;
    pub const AUG_TYPE_NONE: u8 = 0;
    /// RECAST_TYPE_UNLINKED_ITEM
    pub const RECAST_TYPE_UNLINKED_ITEM: i32 = -1;
}

/// Deity::GetBitmask
pub fn deity_bitmask(deity_id: u32) -> u32 {
    match deity_id {
        140 | 396 => 1,
        201..=216 => 1 << (deity_id - 200),
        _ => u32::MAX,
    }
}

/// GetPlayerRaceBit
pub fn player_race_bit(race_id: u16) -> u16 {
    match race_id {
        1..=12 => 1 << (race_id - 1),
        128 => 4096,  // Iksar
        130 => 8192,  // VahShir
        330 => 16384, // Froglok2
        522 => 32768, // Drakkin
        _ => 0,
    }
}

/// GetPlayerClassBit(GetPlayerClassValue(class_id))
pub fn player_class_bit(class_id: u16) -> u16 {
    // GetPlayerClassValue takes a uint8, so the class is narrowed first
    match class_id as u8 {
        c @ 1..=16 => 1 << (c - 1),
        _ => 0,
    }
}

/// The `EQ::ItemData` member functions.
pub trait ItemDataExt {
    fn is_class_common(&self) -> bool;
    fn is_class_bag(&self) -> bool;
    fn is_class_book(&self) -> bool;
    fn is_equipable(&self, race: u16, class: u16) -> bool;
    /// IsEquipable with a class mask (`1 << class` bits, `ZoneHooks::class_mask`): any class of the mask may use
    /// the item; mask 0 = the one `class`.
    fn is_equipable_mask(&self, race: u16, class: u16, class_mask: u32) -> bool;
    fn name(&self) -> String;
}

impl ItemDataExt for ItemData {
    fn is_class_common(&self) -> bool {
        self.ItemClass == item::ITEM_CLASS_COMMON
    }
    fn is_class_bag(&self) -> bool {
        self.ItemClass == item::ITEM_CLASS_BAG
    }
    fn is_class_book(&self) -> bool {
        self.ItemClass == item::ITEM_CLASS_BOOK
    }
    /// ItemData::IsEquipable(race_id, class_id)
    fn is_equipable(&self, race: u16, class: u16) -> bool {
        let (races, classes) = (self.Races, self.Classes);
        races & player_race_bit(race) as u32 != 0 && classes & player_class_bit(class) as u32 != 0
    }
    fn is_equipable_mask(&self, race: u16, class: u16, class_mask: u32) -> bool {
        if class_mask == 0 {
            return self.is_equipable(race, class);
        }
        self.Races & player_race_bit(race) as u32 != 0 && self.Classes & (class_mask >> 1) != 0
    }
    fn name(&self) -> String {
        eq_db_repos::latin1_decode(&crate::pod::cstr(&self.Name))
    }
}

/// What a server fork changes about items. Every method has the vanilla behaviour as its default;
/// a fork registers its own with [`register_hooks`] once at startup.
pub trait ItemHooks: Send + Sync {
    /// SharedDatabase::LoadItems, after the vanilla fill of one `items` row (a fork may change prices, stack
    /// sizes, slots or ids here).
    fn on_item_loaded(&self, _row: &Items, _item: &mut ItemData) {}
    /// The race/class test of InventoryProfile::SwapItem for an equipment slot (a fork may test other classes).
    fn is_equipable(&self, item: &ItemData, race: u16, class: u16, class_mask: u32) -> bool {
        item.is_equipable_mask(race, class, class_mask)
    }
    /// ItemInstance::IsEquipable(slot_id)'s slot mask (a fork may widen it).
    fn equip_slots(&self, inst: &crate::item_instance::ItemInstance) -> u32 {
        inst.item.Slots
    }
    /// Client::SwapItem after the slot, stack and no-drop checks, before the move: a fork's own
    /// move rules.
    /// Some(result) ends the move there; the fork then saves what it changed.
    fn on_swap(
        &self,
        _inv: &mut crate::inventory_profile::InventoryProfile,
        _from: i16,
        _to: i16,
        _number_in_stack: u32,
    ) -> Option<bool> {
        None
    }
}

struct Vanilla;
impl ItemHooks for Vanilla {}

static HOOKS: OnceLock<Box<dyn ItemHooks>> = OnceLock::new();

/// Installs a fork's item hooks; call once at startup, before any item is loaded. False when hooks
/// were already set (the first registration wins).
pub fn register_hooks(h: Box<dyn ItemHooks>) -> bool {
    HOOKS.set(h).is_ok()
}

pub fn hooks() -> &'static dyn ItemHooks {
    HOOKS
        .get()
        .map_or(&Vanilla as &dyn ItemHooks, |b| b.as_ref())
}

pub type Fut<'a> = Pin<Box<dyn Future<Output = R<()>> + Send + 'a>>;

/// Where `SharedDatabase::GetItem` finds item data.
pub trait ItemSource: Send + Sync {
    /// SharedDatabase::GetItem (None for 0 and unknown ids).
    fn get_item(&self, id: u32) -> Option<Arc<ItemData>>;
    /// Makes `ids` available to [`get_item`](Self::get_item). A source that already holds every
    /// item (shared memory) has nothing to do. An error means the ids may be missing for a reason
    /// other than not existing.
    fn load<'a>(&'a mut self, _db: &'a Db, _rules: &'a Rules, _ids: Vec<u32>) -> Fut<'a> {
        Box::pin(async { Ok(()) })
    }
    /// Item rows another task read (`item_rows`): the ones this source does not hold yet are kept.
    fn absorb(&mut self, _rows: &[Items], _rules: &Rules) {}
    /// Hot reload: the ids this source holds (a source with every item has nothing to refresh).
    fn cached_ids(&self) -> Vec<u32> {
        vec![]
    }
    /// Hot reload: replaces the held items by these rows; returns the ids whose data changed.
    fn refresh(&mut self, _rows: &[Items], _rules: &Rules) -> Vec<u32> {
        vec![]
    }
}

/// The `items` rows of these ids (0 and duplicates skipped), for a task that reads them off the zone loop.
pub async fn item_rows(db: &Db, ids: Vec<u32>) -> R<Vec<Items>> {
    let mut want: Vec<u32> = ids.into_iter().filter(|&i| i != 0).collect();
    want.sort_unstable();
    want.dedup();
    if want.is_empty() {
        return Ok(vec![]);
    }
    let list: Vec<String> = want.iter().map(|i| i.to_string()).collect();
    let mut c = db.conn().await?;
    db.repo::<Items>()
        .get_where(&mut c, &format!("`id` IN ({})", list.join(",")))
        .await
}

/// The `items` table, read on demand and kept: the rows the C++ shared_memory.exe would have put in
/// `items_hash`, for the ids this zone has needed.
/// shortcut: reads rows by id instead of mapping the shared memory file (the C++ maps all ~345k
/// items); upgrade with a shared-memory ItemSource.
#[derive(Default)]
pub struct DbItems {
    /// Found rows only: a miss is not kept (unknown ids come from clients), and is read again.
    cache: HashMap<u32, Arc<ItemData>>,
}

impl DbItems {
    /// For tests: an item set without a database.
    pub fn insert(&mut self, item: ItemData) {
        self.cache.insert(item.ID, Arc::new(item));
    }
}

impl ItemSource for DbItems {
    fn get_item(&self, id: u32) -> Option<Arc<ItemData>> {
        if id == 0 {
            return None;
        }
        self.cache.get(&id).cloned()
    }

    fn absorb(&mut self, rows: &[Items], rules: &Rules) {
        let lr = LoadRules::from(rules);
        for row in rows {
            if self.cache.contains_key(&(row.id as u32)) {
                continue;
            }
            let it = fill_item(row, &lr);
            self.cache.insert(it.ID, Arc::new(it));
        }
    }

    fn cached_ids(&self) -> Vec<u32> {
        self.cache.keys().copied().collect()
    }

    fn refresh(&mut self, rows: &[Items], rules: &Rules) -> Vec<u32> {
        let lr = LoadRules::from(rules);
        let mut changed = vec![];
        for row in rows {
            let it = fill_item(row, &lr);
            let item_id = { it.ID };
            let same = self
                .cache
                .get(&item_id)
                .is_some_and(|old| eq_rof2::pod::bytes(&**old) == eq_rof2::pod::bytes(&it));
            if !same {
                changed.push(item_id);
                self.cache.insert(item_id, Arc::new(it));
            }
        }
        changed
    }

    fn load<'a>(&'a mut self, db: &'a Db, rules: &'a Rules, ids: Vec<u32>) -> Fut<'a> {
        Box::pin(async move {
            let mut want: Vec<u32> = ids
                .into_iter()
                .filter(|&i| i != 0 && !self.cache.contains_key(&i))
                .collect();
            want.sort_unstable();
            want.dedup();
            if want.is_empty() {
                return Ok(());
            }
            let list: Vec<String> = want.iter().map(|i| i.to_string()).collect();
            let mut c = db.conn().await?;
            let rows = db
                .repo::<Items>()
                .get_where(&mut c, &format!("`id` IN ({})", list.join(",")))
                .await?;
            let lr = LoadRules::from(rules);
            for row in &rows {
                let it = fill_item(row, &lr);
                self.cache.insert(it.ID, Arc::new(it));
            }
            Ok(())
        })
    }
}

/// The pooled items by the `LoadRules::key` their rows were converted under.
type Pooled = HashMap<[bool; 9], HashMap<u32, Arc<ItemData>>>;

/// The items the zone threads of one process hold between them (`rust-server`): the C++ zones all map
/// the one `items` file shared_memory.exe wrote, and so here one `ItemData` serves every zone that needs
/// the item, read from the database by whichever zone asked first.
///
/// As with that file, a pooled item is what the table said when it was read: a zone that starts later
/// takes it as it is, and `#reload items` is what brings an edit in (the pool is emptied then, so every
/// item is read again where it is next needed).
#[derive(Default)]
pub struct ItemPool {
    /// by the Items:Disable* rules the rows were converted under: zones of one process have the same
    /// rules, except between a `#reload rules` in one of them and in the next
    items: std::sync::Mutex<Pooled>,
}

impl ItemPool {
    fn lock(&self) -> std::sync::MutexGuard<'_, Pooled> {
        self.items.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How many items the pool holds.
    pub fn len(&self) -> usize {
        self.lock().values().map(|m| m.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// One zone's items when the process has an [`ItemPool`]: the zone's own table of the items it has
/// needed (looked up without a lock, as `DbItems`), filled from the pool before the database.
pub struct PooledItems {
    own: DbItems,
    pool: Arc<ItemPool>,
}

impl PooledItems {
    pub fn new(pool: Arc<ItemPool>) -> PooledItems {
        PooledItems {
            own: DbItems::default(),
            pool,
        }
    }

    /// Keeps the rows this zone lacks, as the pool's item where another zone already read it.
    fn keep(&mut self, rows: &[Items], rules: &Rules) {
        let lr = LoadRules::from(rules);
        let mut pool = self.pool.lock();
        let pooled = pool.entry(lr.key()).or_default();
        for row in rows {
            let id = row.id as u32;
            if self.own.cache.contains_key(&id) {
                continue;
            }
            let it = pooled
                .entry(id)
                .or_insert_with(|| Arc::new(fill_item(row, &lr)));
            self.own.cache.insert(id, it.clone());
        }
    }
}

impl ItemSource for PooledItems {
    fn get_item(&self, id: u32) -> Option<Arc<ItemData>> {
        self.own.get_item(id)
    }

    fn absorb(&mut self, rows: &[Items], rules: &Rules) {
        self.keep(rows, rules);
    }

    fn cached_ids(&self) -> Vec<u32> {
        self.own.cached_ids()
    }

    fn refresh(&mut self, rows: &[Items], rules: &Rules) -> Vec<u32> {
        let changed = self.own.refresh(rows, rules);
        // what the other zones pooled may be as old as what was just replaced here: only what was
        // read now is known to be current
        let mut pool = self.pool.lock();
        pool.clear();
        let pooled = pool.entry(LoadRules::from(rules).key()).or_default();
        for row in rows {
            let id = row.id as u32;
            if let Some(it) = self.own.cache.get(&id) {
                pooled.insert(id, it.clone());
            }
        }
        changed
    }

    fn load<'a>(&'a mut self, db: &'a Db, rules: &'a Rules, ids: Vec<u32>) -> Fut<'a> {
        Box::pin(async move {
            let mut want: Vec<u32> = ids
                .into_iter()
                .filter(|&i| i != 0 && !self.own.cache.contains_key(&i))
                .collect();
            want.sort_unstable();
            want.dedup();
            if want.is_empty() {
                return Ok(());
            }
            {
                let pool = self.pool.lock();
                if let Some(pooled) = pool.get(&LoadRules::from(rules).key()) {
                    want.retain(|id| match pooled.get(id) {
                        Some(it) => {
                            self.own.cache.insert(*id, it.clone());
                            false
                        }
                        None => true,
                    });
                }
            }
            let rows = item_rows(db, want).await?;
            self.keep(&rows, rules);
            Ok(())
        })
    }
}

/// The Items:Disable* rules LoadItems reads. (The `disablelore`/`disablenodrop`/... variables are
/// read from content_db, whose variable cache shared_memory.exe never loads, so they never apply.)
pub struct LoadRules {
    pub attuneable: bool,
    pub bard_focus: bool,
    pub lore: bool,
    pub no_drop: bool,
    pub no_pet: bool,
    pub no_rent: bool,
    pub no_transfer: bool,
    pub potion_belt: bool,
    pub spell_focus: bool,
}

impl LoadRules {
    /// What tells two sets apart: rows converted under equal keys are equal items.
    fn key(&self) -> [bool; 9] {
        [
            self.attuneable,
            self.bard_focus,
            self.lore,
            self.no_drop,
            self.no_pet,
            self.no_rent,
            self.no_transfer,
            self.potion_belt,
            self.spell_focus,
        ]
    }
}

impl From<&Rules> for LoadRules {
    fn from(r: &Rules) -> Self {
        LoadRules {
            attuneable: r.b("Items:DisableAttuneable"),
            bard_focus: r.b("Items:DisableBardFocusEffects"),
            lore: r.b("Items:DisableLore"),
            no_drop: r.b("Items:DisableNoDrop"),
            no_pet: r.b("Items:DisableNoPet"),
            no_rent: r.b("Items:DisableNoRent"),
            no_transfer: r.b("Items:DisableNoTransfer"),
            potion_belt: r.b("Items:DisablePotionBelt"),
            spell_focus: r.b("Items:DisableSpellFocusEffects"),
        }
    }
}

fn clamp8(v: i32) -> i8 {
    v.clamp(-128, 127) as i8
}

fn s(dst: &mut [i8], v: &str) {
    strn0cpy(dst, &latin1_encode(v));
}

/// SharedDatabase::LoadItems(data, size, items, max_item_id): one ItemsRepository row to ItemData.
pub fn fill_item(e: &Items, r: &LoadRules) -> ItemData {
    let mut it: ItemData = eq_rof2::pod::zeroed();
    it.ID = e.id as u32;
    it.MinStatus = e.minstatus as u8;
    s(&mut it.Name, &e.Name);
    s(&mut it.Lore, &e.lore);
    s(&mut it.Comment, &e.comment);

    it.ArtifactFlag = (e.artifactflag != 0) as u8;
    it.Attuneable = (!r.attuneable && e.attuneable != 0) as u8;
    it.BenefitFlag = (e.benefitflag != 0) as u8;
    it.FVNoDrop = e.fvnodrop as u8;
    it.Magic = (e.magic != 0) as u8;
    it.NoDrop = if r.no_drop { 255 } else { e.nodrop as u8 };
    it.NoPet = (!r.no_pet && e.nopet != 0) as u8;
    it.NoRent = if r.no_rent { 255 } else { e.norent as u8 };
    it.NoTransfer = (!r.no_transfer && e.notransfer != 0) as u8;
    it.PendingLoreFlag = (e.pendingloreflag != 0) as u8;
    it.QuestItemFlag = (e.questitemflag != 0) as u8;
    it.Stackable = (e.stackable != 0) as u8;
    it.Tradeskills = (e.tradeskills != 0) as u8;
    it.SummonedFlag = (e.summonedflag != 0) as u8;

    it.LoreGroup = if r.lore { 0 } else { e.loregroup };
    it.LoreFlag = (!r.lore && it.LoreGroup != 0) as u8;

    it.AugType = e.augtype as u32;
    it.ItemType = e.itemtype as u8;
    it.SubType = e.subtype;

    it.ExpendableArrow = e.expendablearrow as u16;
    it.Light = clamp8(e.light);
    it.MaxCharges = e.maxcharges as i16;
    it.Size = e.size as u8;
    it.StackSize = e.stacksize as i16;
    it.Weight = e.weight;

    it.PotionBelt = (!r.potion_belt && e.potionbelt != 0) as u8;
    it.PotionBeltSlots = if r.potion_belt {
        0
    } else {
        e.potionbeltslots as u8
    };

    it.Favor = e.favor as u32;
    it.GuildFavor = e.guildfavor as u32;
    it.Price = e.price as u32;
    it.SellRate = e.sellrate;

    it.Color = e.color;
    it.EliteMaterial = e.elitematerial as i32 as u32;
    it.HerosForgeModel = e.herosforgemodel as u32;
    it.Icon = e.icon as u32;
    s(&mut it.IDFile, &e.idfile);
    it.Material = e.material as u8;

    it.CR = clamp8(e.cr);
    it.DR = clamp8(e.dr);
    it.FR = clamp8(e.fr);
    it.MR = clamp8(e.mr);
    it.PR = clamp8(e.pr);
    it.SVCorruption = clamp8(e.svcorruption) as i32;

    it.HeroicCR = e.heroic_cr as i32;
    it.HeroicDR = e.heroic_dr as i32;
    it.HeroicFR = e.heroic_fr as i32;
    it.HeroicMR = e.heroic_mr as i32;
    it.HeroicPR = e.heroic_pr as i32;
    it.HeroicSVCorrup = e.heroic_svcorrup as i32;

    it.AAgi = clamp8(e.aagi);
    it.ACha = clamp8(e.acha);
    it.ADex = clamp8(e.adex);
    it.AInt = clamp8(e.aint);
    it.ASta = clamp8(e.asta);
    it.AStr = clamp8(e.astr);
    it.AWis = clamp8(e.awis);

    it.HeroicAgi = e.heroic_agi as i32;
    it.HeroicCha = e.heroic_cha as i32;
    it.HeroicDex = e.heroic_dex as i32;
    it.HeroicInt = e.heroic_int as i32;
    it.HeroicSta = e.heroic_sta as i32;
    it.HeroicStr = e.heroic_str as i32;
    it.HeroicWis = e.heroic_wis as i32;

    it.HP = e.hp;
    it.Regen = e.regen;
    it.Mana = e.mana;
    it.ManaRegen = e.manaregen;
    it.Endur = e.endur;
    it.EnduranceRegen = e.enduranceregen;

    it.BaneDmgAmt = e.banedmgamt;
    it.BaneDmgBody = e.banedmgbody as u32;
    it.BaneDmgRace = e.banedmgrace as u32;
    it.BaneDmgRaceAmt = e.banedmgraceamt as u32;

    it.ElemDmgType = e.elemdmgtype as u8;
    it.ElemDmgAmt = e.elemdmgamt as u8;

    it.BackstabDmg = e.backstabdmg as i32 as u32;
    it.Damage = e.damage as u32;
    it.Delay = e.delay as u8;
    it.Range = e.range_ as u8;

    it.AC = e.ac;
    it.Accuracy = clamp8(e.accuracy);
    it.Attack = e.attack;
    it.Avoidance = clamp8(e.avoidance);
    it.Clairvoyance = e.clairvoyance as i32 as u32;
    it.CombatEffects = if strings::is_number(&e.combateffects) {
        clamp8(strings::to_int(&e.combateffects))
    } else {
        0
    };
    it.DamageShield = e.damageshield;
    it.DotShielding = e.dotshielding;
    it.DSMitigation = e.dsmitigation as i32 as u32;
    it.Haste = e.haste;
    it.HealAmt = e.healamt as i32;
    it.Purity = e.purity as u32;
    it.Shielding = clamp8(e.shielding);
    it.SpellDmg = e.spelldmg as i32;
    it.SpellShield = clamp8(e.spellshield);
    it.StrikeThrough = clamp8(e.strikethrough);
    it.StunResist = clamp8(e.stunresist);

    it.AugRestrict = e.augrestrict as u32;
    it.Classes = e.classes as u32;
    it.Deity = e.deity as u32;
    it.ItemClass = e.itemclass as u8;
    it.Races = e.races as u32;
    it.RecLevel = e.reclevel as u8;
    it.RecSkill = e.recskill as u8;
    it.ReqLevel = e.reqlevel as u8;
    it.Slots = e.slots as u32;

    it.SkillModValue = e.skillmodvalue;
    it.SkillModMax = e.skillmodmax;
    it.SkillModType = e.skillmodtype as u32;

    it.ExtraDmgSkill = e.extradmgskill;
    it.ExtraDmgAmt = e.extradmgamt;

    it.BardType = e.bardtype as u32;
    it.BardValue = e.bardvalue;

    it.FactionAmt1 = e.factionamt1;
    it.FactionMod1 = e.factionmod1;
    it.FactionAmt2 = e.factionamt2;
    it.FactionMod2 = e.factionmod2;
    it.FactionAmt3 = e.factionamt3;
    it.FactionMod3 = e.factionmod3;
    it.FactionAmt4 = e.factionamt4;
    it.FactionMod4 = e.factionmod4;

    it.AugDistiller = e.augdistiller;
    let types = [
        e.augslot1type,
        e.augslot2type,
        e.augslot3type,
        e.augslot4type,
        e.augslot5type,
        e.augslot6type,
    ];
    let vis = [
        e.augslot1visible,
        e.augslot2visible,
        e.augslot3visible,
        e.augslot4visible,
        e.augslot5visible,
        e.augslot6visible,
    ];
    for i in 0..6 {
        it.AugSlotType[i] = types[i] as u8;
        it.AugSlotVisible[i] = vis[i] as u8;
        it.AugSlotUnk2[i] = 0;
    }

    it.LDoNTheme = e.ldontheme as u32;
    it.LDoNPrice = e.ldonprice as u32;
    it.LDoNSellBackRate = e.ldonsellbackrate as i32 as u32;
    it.LDoNSold = e.ldonsold as u32;
    it.PointType = e.pointtype as u32;

    it.BagSize = e.bagsize as u8;
    it.BagSlots = e
        .bagslots
        .clamp(0, crate::inventory_profile::invbag::SLOT_COUNT as i32) as u8;
    it.BagType = e.bagtype as u8;
    it.BagWR = e.bagwr.clamp(0, 100) as u8;

    let bard = !r.bard_focus;
    it.Bard.Effect = if bard { e.bardeffect } else { 0 };
    it.Bard.Type = if bard { e.bardtype as u8 } else { 0 }; // kept: reads bardtype, not bardeffecttype
    it.Bard.Level = if bard { e.bardlevel as u8 } else { 0 };
    it.Bard.Level2 = if bard { e.bardlevel2 as u8 } else { 0 };

    it.Book = e.book as u8;
    it.BookType = e.booktype as u32;

    it.CastTime = e.casttime as u32;
    it.CastTime_ = e.casttime_;
    it.Click.Effect = e.clickeffect;
    it.Click.Type = e.clicktype as u8;
    it.Click.Level = e.clicklevel as u8;
    it.Click.Level2 = e.clicklevel2 as u8;
    s(&mut it.ClickName, &e.clickname);
    it.RecastDelay = e.recastdelay as u32;
    it.RecastType = e.recasttype;

    let focus = !r.spell_focus;
    it.Focus.Effect = if focus { e.focuseffect } else { 0 };
    it.Focus.Type = if focus { e.focustype as u8 } else { 0 };
    it.Focus.Level = if focus { e.focuslevel as u8 } else { 0 };
    it.Focus.Level2 = if focus { e.focuslevel2 as u8 } else { 0 };
    s(&mut it.FocusName, if focus { &e.focusname } else { "" });

    it.Proc.Effect = e.proceffect;
    it.Proc.Type = e.proctype as u8;
    it.Proc.Level = e.proclevel as u8;
    it.Proc.Level2 = e.proclevel2 as u8;
    s(&mut it.ProcName, &e.procname);
    it.ProcRate = e.procrate;

    it.Scroll.Effect = e.scrolleffect;
    it.Scroll.Type = e.scrolltype as u8;
    it.Scroll.Level = e.scrolllevel as u8;
    it.Scroll.Level2 = e.scrolllevel2 as u8;
    s(&mut it.ScrollName, &e.scrollname);

    it.Worn.Effect = e.worneffect;
    it.Worn.Type = e.worntype as u8;
    it.Worn.Level = e.wornlevel as u8;
    it.Worn.Level2 = e.wornlevel2 as u8;
    s(&mut it.WornName, &e.wornname);

    it.EvolvingID = e.evoid as u32;
    it.EvolvingItem = e.evoitem as u8;
    it.EvolvingLevel = e.evolvinglevel as u8;
    it.EvolvingMax = e.evomax as u8;

    it.CharmFileID = if strings::is_number(&e.charmfileid) {
        strings::to_unsigned_int(&e.charmfileid)
    } else {
        0
    };
    s(&mut it.CharmFile, &e.charmfile);
    s(&mut it.Filename, &e.filename);
    it.ScriptFileID = e.scriptfileid as u32;

    hooks().on_item_loaded(e, &mut it);
    if it.ID != e.id as u32 {
        log!(Error, "item hook changed the id of item [{}]", e.id);
    }
    it
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> LoadRules {
        LoadRules::from(&Rules::default())
    }

    /// shareddb.cpp:928-936 and :1018-1209: each Items:Disable* rule takes its own property off every loaded item.
    #[test]
    fn the_disable_rules_strip_the_property_they_name() {
        let e = Items {
            id: 1001,
            attuneable: 1,
            bardeffect: 700,
            loregroup: -1,
            nodrop: 0,
            nopet: 1,
            norent: 0,
            notransfer: 1,
            potionbelt: 1,
            focuseffect: 800,
            ..Items::default()
        };
        // what a player meets: attuneable, bard focus, lore, no drop, no pet, no rent, no transfer, potion belt, focus
        let marks = |it: &ItemData| {
            [
                it.Attuneable != 0,
                it.Bard.Effect != 0,
                it.LoreFlag != 0,
                it.NoDrop == 0,
                it.NoPet != 0,
                it.NoRent == 0,
                it.NoTransfer != 0,
                it.PotionBelt != 0,
                it.Focus.Effect != 0,
            ]
        };
        assert_eq!(marks(&fill_item(&e, &rules())), [true; 9]);
        for (i, name) in [
            "Items:DisableAttuneable",
            "Items:DisableBardFocusEffects",
            "Items:DisableLore",
            "Items:DisableNoDrop",
            "Items:DisableNoPet",
            "Items:DisableNoRent",
            "Items:DisableNoTransfer",
            "Items:DisablePotionBelt",
            "Items:DisableSpellFocusEffects",
        ]
        .into_iter()
        .enumerate()
        {
            let mut r = Rules::default();
            assert!(r.set(name, "true"), "{name}");
            let got = marks(&fill_item(&e, &LoadRules::from(&r)));
            assert_eq!(got, std::array::from_fn(|k| k != i), "{name}");
        }
    }

    /// The conversions of the C++ row fill (shareddb.cpp LoadItems).
    #[test]
    fn row_fill_matches_load_items() {
        let mut e = Items {
            id: 1001,
            Name: "Rusty Short Sword".into(),
            cr: 300,
            mr: -300,
            light: 200,
            bagslots: 250,
            bagwr: 150,
            combateffects: "12".into(),
            charmfileid: "x7".into(),
            loregroup: -1,
            stackable: 1,
            stacksize: 70000,
            maxcharges: -1,
            ..Items::default()
        };
        let it = fill_item(&e, &rules());
        assert_eq!({ it.ID }, 1001);
        assert_eq!(it.name(), "Rusty Short Sword");
        assert_eq!((it.CR, it.MR, it.Light), (127, -128, 127));
        assert_eq!((it.BagSlots, it.BagWR), (200, 100));
        assert_eq!((it.CombatEffects, it.CharmFileID), (12, 0));
        assert_eq!((it.LoreGroup, it.LoreFlag, it.Stackable), (-1, 1, 1));
        assert_eq!({ it.StackSize }, 70000i32 as i16);
        assert_eq!({ it.MaxCharges }, -1);
        e.combateffects = "abc".into();
        assert_eq!(fill_item(&e, &rules()).CombatEffects, 0);
        let mut r = rules();
        r.lore = true;
        r.no_drop = true;
        let it = fill_item(&e, &r);
        assert_eq!((it.LoreGroup, it.LoreFlag, it.NoDrop), (0, 0, 255));
    }

    #[test]
    fn class_mask_equips_any_class_of_the_mask() {
        let mut it: ItemData = eq_rof2::pod::zeroed();
        it.Races = 0xFFFF;
        it.Classes = 1 << 2; // paladin only (class 3)
        // paladin/monk/warrior mask, bits `1 << class`
        let multi = (1u32 << 3) | (1 << 7) | (1 << 1);
        assert!(!it.is_equipable(1, 1), "the base warrior cannot");
        assert!(
            it.is_equipable_mask(1, 1, multi),
            "a mask with a paladin can"
        );
        assert!(
            !it.is_equipable_mask(1, 1, (1 << 7) | (1 << 1)),
            "a mask without one cannot"
        );
        assert!(it.is_equipable_mask(1, 3, 0), "mask 0 = the one class");
        assert!(!it.is_equipable_mask(1, 1, 0));
    }

    #[test]
    fn race_class_deity_bits() {
        assert_eq!(player_race_bit(1), 1);
        assert_eq!(player_race_bit(12), 2048);
        assert_eq!(player_race_bit(128), 4096);
        assert_eq!(player_race_bit(330), 16384);
        assert_eq!(player_race_bit(522), 32768);
        assert_eq!(player_race_bit(13), 0);
        assert_eq!(player_class_bit(1), 1);
        assert_eq!(player_class_bit(16), 32768);
        assert_eq!(player_class_bit(17), 0);
        assert_eq!(player_class_bit(257), 1); // narrowed to uint8 like the C++
        assert_eq!(deity_bitmask(140), 1);
        assert_eq!(deity_bitmask(396), 1);
        assert_eq!(deity_bitmask(201), 2);
        assert_eq!(deity_bitmask(216), 65536);
        assert_eq!(deity_bitmask(0), u32::MAX);
    }

    /// GetItem of an id the items table lacks allocates nothing (the C++ looks it up in shared
    /// memory): asking about many unknown ids, as OP_ItemLinkResponse lets a client, must not grow
    /// the zone-wide cache.
    #[tokio::test]
    async fn unknown_ids_are_not_cached() {
        crate::itest::with_scratch_at(
            crate::itest::Scratch("zz_rustitems_"),
            &[("items", "")],
            |db| async move {
                let mut src = DbItems::default();
                let rules = Rules::default();
                for id in 5000..5100 {
                    src.load(&db, &rules, vec![id]).await.unwrap();
                    assert!(src.get_item(id).is_none());
                }
                assert_eq!(src.cache.len(), 0);
            },
        )
        .await;
    }

    fn row(id: i32, name: &str) -> Items {
        Items {
            id,
            Name: name.into(),
            ..Items::default()
        }
    }

    /// Two zones of one process hold one `ItemData` for an item, a zone with other Items:Disable* rules
    /// its own, and `#reload items` in one zone empties the pool of what it did not read again.
    #[test]
    fn zones_of_one_process_share_their_items() {
        let pool = Arc::new(ItemPool::default());
        let rules = Rules::default();
        let mut a = PooledItems::new(pool.clone());
        let mut b = PooledItems::new(pool.clone());
        a.absorb(&[row(5, "Rusty Sword"), row(6, "Rusty Axe")], &rules);
        assert_eq!(pool.len(), 2);
        // the row b read is dropped for the item a already made of it
        b.absorb(&[row(5, "Rusty Sword")], &rules);
        assert!(Arc::ptr_eq(
            &a.get_item(5).unwrap(),
            &b.get_item(5).unwrap()
        ));
        assert!(b.get_item(6).is_none());
        assert_eq!(pool.len(), 2);

        // a zone whose rules convert the rows differently does not take these
        let mut other = Rules::default();
        other.set("Items:DisableLore", "true");
        assert_ne!(
            LoadRules::from(&other).key(),
            LoadRules::from(&rules).key(),
            "the rule changes the conversion"
        );
        let mut c = PooledItems::new(pool.clone());
        c.absorb(&[row(5, "Rusty Sword")], &other);
        assert!(!Arc::ptr_eq(
            &a.get_item(5).unwrap(),
            &c.get_item(5).unwrap()
        ));

        // #reload items in b: its item changes, a keeps what it has until its own reload, and the pool
        // holds only what b read now (item 6 may be as old)
        assert_eq!(b.refresh(&[row(5, "Keen Sword")], &rules), vec![5]);
        assert_eq!(b.get_item(5).unwrap().name(), "Keen Sword");
        assert_eq!(a.get_item(5).unwrap().name(), "Rusty Sword");
        assert_eq!(pool.len(), 1);
        let mut d = PooledItems::new(pool.clone());
        d.absorb(&[row(5, "never read: the pool has it")], &rules);
        assert!(Arc::ptr_eq(
            &b.get_item(5).unwrap(),
            &d.get_item(5).unwrap()
        ));
    }

    /// A zone takes from the pool what another zone read and asks the database for the rest only.
    #[tokio::test]
    async fn a_pooled_item_is_not_read_again() {
        crate::itest::with_scratch_at(
            crate::itest::Scratch("zz_rustitems_"),
            &[("items", "")],
            |db| async move {
                let mut c = db.conn().await.unwrap();
                for (id, name) in [(5, "Rusty Sword"), (6, "Rusty Axe")] {
                    db.repo::<Items>()
                        .insert_one(&mut c, row(id, name))
                        .await
                        .unwrap();
                }
                let pool = Arc::new(ItemPool::default());
                let rules = Rules::default();
                let mut a = PooledItems::new(pool.clone());
                a.load(&db, &rules, vec![5, 0, 5, 77]).await.unwrap();
                assert_eq!(a.get_item(5).unwrap().name(), "Rusty Sword");
                assert!(a.get_item(77).is_none());
                assert_eq!(pool.len(), 1);
                // the row changes; without a reload the pool's item is what a second zone gets, the way
                // the C++ zones all see the one shared memory file
                mysql_async::prelude::Queryable::query_drop(
                    &mut c,
                    format!(
                        "UPDATE {} SET Name = 'Keen Sword' WHERE id = 5",
                        db.t("items")
                    ),
                )
                .await
                .unwrap();
                let mut b = PooledItems::new(pool.clone());
                b.load(&db, &rules, vec![5, 6]).await.unwrap();
                assert!(Arc::ptr_eq(
                    &a.get_item(5).unwrap(),
                    &b.get_item(5).unwrap()
                ));
                assert_eq!(b.get_item(6).unwrap().name(), "Rusty Axe");
                assert_eq!(pool.len(), 2);
                // #reload items in a
                let rows = item_rows(&db, a.cached_ids()).await.unwrap();
                assert_eq!(a.refresh(&rows, &rules), vec![5]);
                let mut d = PooledItems::new(pool.clone());
                d.load(&db, &rules, vec![5]).await.unwrap();
                assert_eq!(d.get_item(5).unwrap().name(), "Keen Sword");
            },
        )
        .await;
    }
}
