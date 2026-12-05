//! shared_memory: loads items and spells from the database and writes the files
//! zone and world map. Port of upstream EQEmu (1d9cb5c) shared_memory/{main,items,spells}.cpp
//! plus SharedDatabase::LoadItems/LoadSpells, FixedMemoryHashSet, MemoryMappedFile and
//! IPCMutex. A fork with another struct layout or other load-time transforms plugs in through
//! [`SharedLayout`]; the `fill_item!`/`fill_spell!` macros assign by field name, so they fit any
//! layout with the upstream field names.
//!
//! Extra flag (not in the C++): `--shared-dir=PATH` writes somewhere other than the
//! config's shared_memory directory.
use crate::config::Config;
use crate::strings::{to_bool, to_int, to_uint};
use eq_db_repos::tables::items::Items;
use eq_db_repos::Repo;
use memmap2::MmapMut;
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Row, Value};
use std::collections::HashMap;
use std::marker::PhantomData;
use std::mem::size_of;
use std::process::ExitCode;

macro_rules! log {
    ($($t:tt)*) => { eq_log::info!($($t)*) };
}
macro_rules! elog {
    ($($t:tt)*) => { eq_log::error!($($t)*) };
}

type Res<T> = Result<T, String>;

// ---------------------------------------------------------------- memory mapped file

/// common/memory_mapped_file.cpp: `struct { uint32 size; uchar data[1]; }`, so the
/// file is 8 bytes longer than the payload and the payload starts at offset 4.
struct Mmf {
    map: MmapMut,
    size: usize,
}

impl Mmf {
    /// Open (OPEN_ALWAYS, never shrinking), map `size + 8` bytes, then ZeroFile().
    fn create(path: &str, size: u32) -> Res<Mmf> {
        let total = size as u64 + 8;
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|e| {
                format!("Could not open a file for this shared memory segment. {path}: {e}")
            })?;
        let len = f.metadata().map_err(|e| e.to_string())?.len();
        if len < total {
            f.set_len(total)
                .map_err(|e| format!("Could not size {path}: {e}"))?;
        }
        // SAFETY: we own the file for the life of the map; nothing else resizes it.
        let mut map = unsafe { memmap2::MmapOptions::new().len(total as usize).map_mut(&f) }
            .map_err(|e| {
                format!("Could not create a file mapping for this shared memory file. {e}")
            })?;
        map[..size as usize + 4].fill(0);
        map[0..4].copy_from_slice(&size.to_le_bytes());
        Ok(Mmf {
            map,
            size: size as usize,
        })
    }

    fn data(&mut self) -> &mut [u8] {
        &mut self.map[4..4 + self.size]
    }
}

/// Typed access to a zeroed, 4-aligned slot inside the mapping. Field stores only
/// touch field bytes, so padding stays zero exactly like the C++ memset + memcpy.
fn slot<T: Pod>(buf: &mut [u8], off: usize) -> Res<&mut T> {
    let end = off
        .checked_add(size_of::<T>())
        .filter(|&e| e <= buf.len())
        .ok_or("write past the end of the shared memory file")?;
    let p = buf[off..end].as_mut_ptr();
    assert_eq!(p as usize % std::mem::align_of::<T>(), 0);
    // SAFETY: in bounds and aligned (checked); T is plain old data for which all-zero bytes are valid.
    Ok(unsafe { &mut *(p as *mut T) })
}

// ---------------------------------------------------------------- FixedMemoryHashSet

/// common/fixed_memory_hash_set.h over raw bytes:
/// u32 offset_count, u32 max_elements, u32 current_elements, u32 offsets[offset_count], T elements[].
pub struct HashSet<'a, T> {
    data: &'a mut [u8],
    offset_count: u32,
    max_elements: u32,
    current: u32,
    elem: usize,
    _t: PhantomData<T>,
}

const NONE: u32 = 0xFFFF_FFFF;

impl<'a, T: Pod> HashSet<'a, T> {
    pub fn estimated_size(element_count: u32, max_id: u32) -> u64 {
        12 + 4 * (max_id as u64 + 1) + size_of::<T>() as u64 * element_count as u64
    }

    pub fn init(data: &'a mut [u8], element_count: u32, max_id: u32) -> Res<Self> {
        let offset_count = max_id.wrapping_add(1);
        let elem = 12 + 4 * offset_count as usize;
        if elem > data.len() {
            return Err("hash set header does not fit the shared memory file".into());
        }
        data[0..4].copy_from_slice(&offset_count.to_le_bytes());
        data[4..8].copy_from_slice(&element_count.to_le_bytes());
        data[8..12].fill(0);
        data[12..elem].fill(0xFF);
        Ok(HashSet {
            data,
            offset_count,
            max_elements: element_count,
            current: 0,
            elem,
            _t: PhantomData,
        })
    }

    fn offset(&self, id: u32) -> u32 {
        let o = 12 + 4 * id as usize;
        u32::from_le_bytes(self.data[o..o + 4].try_into().unwrap())
    }

    pub fn exists(&self, id: u32) -> bool {
        id < self.offset_count && self.offset(id) != NONE
    }

    /// Next free element slot for `id`; Err mirrors the C++ exceptions.
    pub fn insert_slot(&mut self, id: u32) -> Res<&mut T> {
        if id >= self.offset_count {
            return Err("Index out of range.".into());
        }
        if self.offset(id) != NONE {
            return Err(format!("duplicate item id {id}")); // ids are the items primary key
        }
        if self.current >= self.max_elements {
            return Err("Insert pointer out of range.".into());
        }
        let off = self.elem + self.current as usize * size_of::<T>();
        slot::<T>(self.data, off)?; // bounds check before publishing the offset
        let o = 12 + 4 * id as usize;
        self.data[o..o + 4].copy_from_slice(&self.current.to_le_bytes());
        self.current += 1;
        self.data[8..12].copy_from_slice(&self.current.to_le_bytes());
        slot::<T>(self.data, off)
    }

    /// The highest valid key (`max_key()`).
    pub fn max_key(&self) -> u32 {
        self.offset_count.saturating_sub(1)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut T> {
        if !self.exists(id) {
            return None;
        }
        let off = self.elem + self.offset(id) as usize * size_of::<T>();
        slot::<T>(self.data, off).ok()
    }
}

// ---------------------------------------------------------------- database

pub fn bytes(row: &Row, i: usize) -> &[u8] {
    match row.as_ref(i) {
        Some(Value::Bytes(b)) => b,
        _ => b"", // NULL: the C++ would build std::string from nullptr; treat as empty
    }
}

async fn connect(
    charset: &str,
    host: &str,
    port: u16,
    user: &str,
    pass: &str,
    db: &str,
) -> Res<Conn> {
    // The text columns reach the item fields as raw bytes, so the connection charset decides
    // them (items names contain curly quotes: cp1252 on a latin1 link, UTF-8 on a utf8 one).
    let opts = eq_db_repos::conn::opts(host, port, user, pass, db)
        .setup(vec![format!("SET NAMES {charset}")]);
    Conn::new(opts)
        .await
        .map_err(|e| format!("Unable to connect to the database {host}:{port}: {e}"))
}

async fn query(conn: &mut Conn, q: &str) -> Res<Vec<Row>> {
    conn.query(q)
        .await
        .map_err(|e| format!("query failed: {e}"))
}

/// The rules shared_memory reads, with their ruletypes.h defaults; a layout adds its own.
pub struct Rules(HashMap<String, bool>);

const RULES: &[(&str, bool)] = &[
    ("Items:DisableAttuneable", false),
    ("Items:DisableBardFocusEffects", false),
    ("Items:DisableLore", false),
    ("Items:DisableNoDrop", false),
    ("Items:DisableNoPet", false),
    ("Items:DisableNoRent", false),
    ("Items:DisableNoTransfer", false),
    ("Items:DisablePotionBelt", false),
    ("Items:DisableSpellFocusEffects", false),
];

impl Rules {
    pub fn get(&self, name: &str) -> bool {
        self.0[name]
    }

    async fn ruleset_rows(conn: &mut Conn, name: &str) -> Res<Option<Vec<Row>>> {
        let esc = name.replace('\\', "\\\\").replace('\'', "\\'");
        let ids = query(
            conn,
            &format!("SELECT ruleset_id FROM rule_sets WHERE `name` = '{esc}'"),
        )
        .await?;
        let Some(id) = ids.first().map(|r| to_int(bytes(r, 0))) else {
            return Ok(None);
        };
        Ok(Some(
            query(
                conn,
                &format!("SELECT rule_name, rule_value FROM rule_values WHERE ruleset_id = {id}"),
            )
            .await?,
        ))
    }

    /// RuleManager::LoadRules: "default" first when another set is named, then the set.
    async fn load<L: SharedLayout>(conn: &mut Conn, set: &str, layout: &L) -> Res<(Rules, bool)> {
        let all = RULES.iter().chain(layout.extra_rules());
        let mut r = Rules(all.map(|&(n, v)| (n.to_string(), v)).collect());
        let mut sets = vec![set];
        if set != "default" {
            sets.insert(0, "default");
        }
        for s in sets {
            match Self::ruleset_rows(conn, s).await? {
                Some(rows) if !rows.is_empty() => {
                    for row in rows {
                        let (n, v) = (bytes(&row, 0), bytes(&row, 1));
                        if v.is_empty() {
                            continue;
                        }
                        if let Some(slot) = std::str::from_utf8(n).ok().and_then(|n| r.0.get_mut(n))
                        {
                            *slot = to_bool(v);
                        }
                    }
                }
                _ => return Ok((r, false)),
            }
        }
        Ok((r, true))
    }
}

// ---------------------------------------------------------------- layout hooks

/// Plain old data: any bytes are valid, so a zeroed mapped slot can be viewed as `Self`.
///
/// # Safety
/// `repr(C)`, no references, no niches: all-zero is a valid value.
pub unsafe trait Pod {}
// SAFETY: repr(C) integers, floats, bools (zero = false) and arrays of them.
unsafe impl Pod for crate::layout::ItemData {}
// SAFETY: as above.
unsafe impl Pod for crate::layout::SpellData {}

/// The struct layout and load-time behaviour of one build. The defaults are upstream's.
pub trait SharedLayout {
    type Item: Pod;
    type Spell: Pod;

    /// Rules (bool) this layout reads in its hooks, with their defaults.
    fn extra_rules(&self) -> &'static [(&'static str, bool)] {
        &[]
    }
    /// SharedDatabase::LoadItems row body: usually `fill_item!(item, e, r)`.
    fn fill_item(&self, item: &mut Self::Item, e: &Items, r: &ItemRules);
    /// SharedDatabase::LoadSpells row body: usually `fill_spell!(sp, row, id)`.
    fn fill_spell(&self, sp: &mut Self::Spell, row: &Row, id: i32);
    /// LoadDamageShieldTypes: `damageshieldtypes.type` of a spell.
    fn set_damage_shield_type(&self, sp: &mut Self::Spell, kind: u8);
    /// S2: after the stock fields of one item.
    fn item_after_fill(&self, _item: &mut Self::Item, _row: &Items, _rules: &Rules) {}
    /// S2: after the last item (a pass over the whole set).
    fn items_finish(&self, _set: &mut HashSet<'_, Self::Item>) {}
    /// S3: after the stock fields of one spell.
    fn spell_after_fill(&self, _sp: &mut Self::Spell, _row: &Row, _rules: &Rules) {}
    /// S4: (element count, max id) the items hash set is sized with, from the table's.
    fn items_size(&self, count: u32, max_id: u32) -> (u32, u32) {
        (count, max_id)
    }
    /// S5: the connection charset. Upstream's libmariadb (vcpkg) talks utf8mb4; the older
    /// libmariadb 3.1 of a fork's build talks latin1.
    fn connection_charset(&self) -> &'static str {
        eq_db_repos::conn::connection_charset()
    }
    /// S4: the name of the named mutex that guards the file `name` ("items", "spells").
    /// Windows: the kernel mutex's name. Elsewhere: the lock file, `{shared_dir}/{name}.lock`
    /// (PathManager::GetSharedMemoryPath).
    fn mutex_name(&self, shared_dir: &str, name: &str) -> String {
        #[cfg(windows)]
        {
            let _ = shared_dir;
            format!("EQEmuMutex_{name}")
        }
        #[cfg(not(windows))]
        {
            format!("{}/{name}.lock", shared_dir.trim_end_matches(['/', '\\']))
        }
    }
}

/// Upstream EQEmu's layout and behaviour.
pub struct Vanilla;

impl SharedLayout for Vanilla {
    type Item = crate::layout::ItemData;
    type Spell = crate::layout::SpellData;

    fn fill_item(&self, item: &mut Self::Item, e: &Items, r: &ItemRules) {
        crate::fill_item!(item, e, r);
    }
    fn fill_spell(&self, sp: &mut Self::Spell, row: &Row, id: i32) {
        crate::fill_spell!(sp, row, id);
    }
    fn set_damage_shield_type(&self, sp: &mut Self::Spell, kind: u8) {
        sp.damage_shield_type = kind;
    }
}

// ---------------------------------------------------------------- items

/// The `Items:Disable*` rules `LoadItems` reads, resolved once.
pub struct ItemRules {
    pub attune: bool,
    pub bard_focus: bool,
    pub lore: bool,
    pub no_drop: bool,
    pub no_pet: bool,
    pub no_rent: bool,
    pub no_transfer: bool,
    pub potion_belt: bool,
    pub spell_focus: bool,
}

/// `ItemsRepository` text columns hold latin1 bytes as chars U+0000..=U+00FF.
pub fn latin1(s: &str) -> Vec<u8> {
    eq_db_repos::latin1_encode(s)
}

/// SharedDatabase::LoadItems row body (upstream shareddb.cpp): one `ItemsRepository` row `$e`
/// into the zeroed item `$item`. `as _` takes the target field's type, which is the C++
/// implicit/`static_cast` conversion of the repository's typed column.
#[macro_export]
macro_rules! fill_item {
    ($item:expr, $e:expr, $r:expr) => {{
        use $crate::shared_memory::latin1;
        use $crate::strings::{strn0cpy, to_int, to_uint};
        let (item, e, r) = ($item, $e, $r);
        let clamp8 = |v: i32| v.clamp(-128, 127);

        item.ID = e.id as _;
        item.MinStatus = e.minstatus as _;
        strn0cpy(&mut item.Name, &latin1(&e.Name));
        strn0cpy(&mut item.Lore, &latin1(&e.lore));
        strn0cpy(&mut item.Comment, &latin1(&e.comment));

        item.ArtifactFlag = e.artifactflag != 0;
        item.Attuneable = !r.attune && e.attuneable != 0;
        item.BenefitFlag = e.benefitflag != 0;
        item.FVNoDrop = e.fvnodrop as _;
        item.Magic = e.magic != 0;
        item.NoDrop = if r.no_drop { u8::MAX } else { e.nodrop as _ };
        item.NoPet = !r.no_pet && e.nopet != 0;
        item.NoRent = if r.no_rent { u8::MAX } else { e.norent as _ };
        item.NoTransfer = !r.no_transfer && e.notransfer != 0;
        item.PendingLoreFlag = e.pendingloreflag != 0;
        item.QuestItemFlag = e.questitemflag != 0;
        item.Stackable = e.stackable != 0;
        item.Tradeskills = e.tradeskills != 0;
        item.SummonedFlag = e.summonedflag != 0;

        item.LoreGroup = if r.lore { 0 } else { e.loregroup };
        item.LoreFlag = !r.lore && item.LoreGroup != 0;

        item.AugType = e.augtype as _;
        item.ItemType = e.itemtype as _;
        item.SubType = e.subtype;

        item.ExpendableArrow = e.expendablearrow as _;
        item.Light = clamp8(e.light) as _;
        item.MaxCharges = e.maxcharges as _;
        item.Size = e.size as _;
        item.StackSize = e.stacksize as _;
        item.Weight = e.weight;

        item.PotionBelt = !r.potion_belt && e.potionbelt != 0;
        item.PotionBeltSlots = if r.potion_belt { 0 } else { e.potionbeltslots as _ };

        item.Favor = e.favor as _;
        item.GuildFavor = e.guildfavor as _;
        item.Price = e.price as _;
        item.SellRate = e.sellrate;

        item.Color = e.color;
        item.EliteMaterial = e.elitematerial as _;
        item.HerosForgeModel = e.herosforgemodel as _;
        item.Icon = e.icon as _;
        strn0cpy(&mut item.IDFile, &latin1(&e.idfile));
        item.Material = e.material as _;

        item.CR = clamp8(e.cr) as _;
        item.DR = clamp8(e.dr) as _;
        item.FR = clamp8(e.fr) as _;
        item.MR = clamp8(e.mr) as _;
        item.PR = clamp8(e.pr) as _;
        item.SVCorruption = clamp8(e.svcorruption);

        item.HeroicCR = e.heroic_cr as _;
        item.HeroicDR = e.heroic_dr as _;
        item.HeroicFR = e.heroic_fr as _;
        item.HeroicMR = e.heroic_mr as _;
        item.HeroicPR = e.heroic_pr as _;
        item.HeroicSVCorrup = e.heroic_svcorrup as _;

        item.AAgi = clamp8(e.aagi) as _;
        item.ACha = clamp8(e.acha) as _;
        item.ADex = clamp8(e.adex) as _;
        item.AInt = clamp8(e.aint) as _;
        item.ASta = clamp8(e.asta) as _;
        item.AStr = clamp8(e.astr) as _;
        item.AWis = clamp8(e.awis) as _;

        item.HeroicAgi = e.heroic_agi as _;
        item.HeroicCha = e.heroic_cha as _;
        item.HeroicDex = e.heroic_dex as _;
        item.HeroicInt = e.heroic_int as _;
        item.HeroicSta = e.heroic_sta as _;
        item.HeroicStr = e.heroic_str as _;
        item.HeroicWis = e.heroic_wis as _;

        item.HP = e.hp;
        item.Regen = e.regen;
        item.Mana = e.mana;
        item.ManaRegen = e.manaregen;
        item.Endur = e.endur;
        item.EnduranceRegen = e.enduranceregen;

        item.BaneDmgAmt = e.banedmgamt;
        item.BaneDmgBody = e.banedmgbody as _;
        item.BaneDmgRace = e.banedmgrace as _;
        item.BaneDmgRaceAmt = e.banedmgraceamt as _;

        item.ElemDmgType = e.elemdmgtype as _;
        item.ElemDmgAmt = e.elemdmgamt as _;

        item.BackstabDmg = e.backstabdmg as _;
        item.Damage = e.damage as _;
        item.Delay = e.delay as _;
        item.Range = e.range_ as _;

        item.AC = e.ac;
        item.Accuracy = clamp8(e.accuracy) as _;
        item.Attack = e.attack;
        item.Avoidance = clamp8(e.avoidance) as _;
        item.Clairvoyance = e.clairvoyance as _;
        // IsNumber ? clamp(ToInt) : 0 == clamp(ToInt), as ToInt is 0 for a non-number
        item.CombatEffects = clamp8(to_int(&latin1(&e.combateffects))) as _;
        item.DamageShield = e.damageshield;
        item.DotShielding = e.dotshielding;
        item.DSMitigation = e.dsmitigation as _;
        item.Haste = e.haste;
        item.HealAmt = e.healamt as _;
        item.Purity = e.purity as _;
        item.Shielding = clamp8(e.shielding) as _;
        item.SpellDmg = e.spelldmg as _;
        item.SpellShield = clamp8(e.spellshield) as _;
        item.StrikeThrough = clamp8(e.strikethrough) as _;
        item.StunResist = clamp8(e.stunresist) as _;

        item.AugRestrict = e.augrestrict as _;
        item.Classes = e.classes as _;
        item.Deity = e.deity as _;
        item.ItemClass = e.itemclass as _;
        item.Races = e.races as _;
        item.RecLevel = e.reclevel as _;
        item.RecSkill = e.recskill as _;
        item.ReqLevel = e.reqlevel as _;
        item.Slots = e.slots as _;

        item.SkillModValue = e.skillmodvalue;
        item.SkillModMax = e.skillmodmax;
        item.SkillModType = e.skillmodtype as _;

        item.ExtraDmgSkill = e.extradmgskill;
        item.ExtraDmgAmt = e.extradmgamt;

        item.BardType = e.bardtype as _;
        item.BardValue = e.bardvalue;

        item.FactionAmt1 = e.factionamt1;
        item.FactionMod1 = e.factionmod1;
        item.FactionAmt2 = e.factionamt2;
        item.FactionMod2 = e.factionmod2;
        item.FactionAmt3 = e.factionamt3;
        item.FactionMod3 = e.factionmod3;
        item.FactionAmt4 = e.factionamt4;
        item.FactionMod4 = e.factionmod4;

        item.AugDistiller = e.augdistiller;

        item.AugSlotType = [
            e.augslot1type as _,
            e.augslot2type as _,
            e.augslot3type as _,
            e.augslot4type as _,
            e.augslot5type as _,
            e.augslot6type as _,
        ];
        item.AugSlotVisible = [
            e.augslot1visible as _,
            e.augslot2visible as _,
            e.augslot3visible as _,
            e.augslot4visible as _,
            e.augslot5visible as _,
            e.augslot6visible as _,
        ];
        item.AugSlotUnk2 = [0; 6];

        item.LDoNTheme = e.ldontheme as _;
        item.LDoNPrice = e.ldonprice as _;
        item.LDoNSellBackRate = e.ldonsellbackrate as _;
        item.LDoNSold = e.ldonsold as _;
        item.PointType = e.pointtype as _;

        item.BagSize = e.bagsize as _;
        item.BagSlots = e.bagslots.clamp(0, 200) as _; // EQ::invbag::SLOT_COUNT
        item.BagType = e.bagtype as _;
        item.BagWR = e.bagwr.clamp(0, 100) as _;

        let bard = !r.bard_focus;
        item.Bard.Effect = if bard { e.bardeffect } else { 0 };
        item.Bard.Type = if bard { e.bardtype as _ } else { 0 }; // reads bardtype, not bardeffecttype
        item.Bard.Level = if bard { e.bardlevel as _ } else { 0 };
        item.Bard.Level2 = if bard { e.bardlevel2 as _ } else { 0 };

        item.Book = e.book as _;
        item.BookType = e.booktype as _;

        item.CastTime = e.casttime as _;
        item.CastTime_ = e.casttime_;
        item.Click.Effect = e.clickeffect;
        item.Click.Type = e.clicktype as _;
        item.Click.Level = e.clicklevel as _;
        item.Click.Level2 = e.clicklevel2 as _;
        strn0cpy(&mut item.ClickName, &latin1(&e.clickname));
        item.RecastDelay = e.recastdelay as _;
        item.RecastType = e.recasttype;

        let focus = !r.spell_focus;
        item.Focus.Effect = if focus { e.focuseffect } else { 0 };
        item.Focus.Type = if focus { e.focustype as _ } else { 0 };
        item.Focus.Level = if focus { e.focuslevel as _ } else { 0 };
        item.Focus.Level2 = if focus { e.focuslevel2 as _ } else { 0 };
        strn0cpy(
            &mut item.FocusName,
            &if focus { latin1(&e.focusname) } else { Vec::new() },
        );

        item.Proc.Effect = e.proceffect;
        item.Proc.Type = e.proctype as _;
        item.Proc.Level = e.proclevel as _;
        item.Proc.Level2 = e.proclevel2 as _;
        strn0cpy(&mut item.ProcName, &latin1(&e.procname));
        item.ProcRate = e.procrate;

        item.Scroll.Effect = e.scrolleffect;
        item.Scroll.Type = e.scrolltype as _;
        item.Scroll.Level = e.scrolllevel as _;
        item.Scroll.Level2 = e.scrolllevel2 as _;
        strn0cpy(&mut item.ScrollName, &latin1(&e.scrollname));

        item.Worn.Effect = e.worneffect;
        item.Worn.Type = e.worntype as _;
        item.Worn.Level = e.wornlevel as _;
        item.Worn.Level2 = e.wornlevel2 as _;
        strn0cpy(&mut item.WornName, &latin1(&e.wornname));

        item.EvolvingID = e.evoid as _;
        item.EvolvingItem = e.evoitem as _;
        item.EvolvingLevel = e.evolvinglevel as _;
        item.EvolvingMax = e.evomax as _;

        item.CharmFileID = to_uint(&latin1(&e.charmfileid)); // IsNumber ? ToUnsignedInt : 0
        strn0cpy(&mut item.CharmFile, &latin1(&e.charmfile));
        strn0cpy(&mut item.Filename, &latin1(&e.filename));
        item.ScriptFileID = e.scriptfileid as _;
    }};
}

async fn load_items<L: SharedLayout>(
    layout: &L,
    db: &mut Conn,
    rules: &Rules,
    path: &str,
) -> Res<()> {
    let repo = Repo::<Items>::new();
    let max_id = repo.get_max_id(db).await.map_err(|e| e.to_string())?;
    let count = repo.count(db, "").await.map_err(|e| e.to_string())?;
    log!("items: max id {max_id}, count {count}");
    // GetItemsCount: uint32 max id, int32 count
    let (items, max_item) = layout.items_size(count as i32 as u32, max_id as u32);
    let size = HashSet::<L::Item>::estimated_size(items, max_item) as u32; // truncated to 32 bits, as the C++ does
    let mut mmf = Mmf::create(path, size)?;
    let mut hash = HashSet::<L::Item>::init(mmf.data(), items, max_item)?;

    // Variables "disablelore" etc. are read through content_db, whose variable cache the
    // C++ never loads, so they never apply here.
    let r = ItemRules {
        attune: rules.get("Items:DisableAttuneable"),
        bard_focus: rules.get("Items:DisableBardFocusEffects"),
        lore: rules.get("Items:DisableLore"),
        no_drop: rules.get("Items:DisableNoDrop"),
        no_pet: rules.get("Items:DisableNoPet"),
        no_rent: rules.get("Items:DisableNoRent"),
        no_transfer: rules.get("Items:DisableNoTransfer"),
        potion_belt: rules.get("Items:DisablePotionBelt"),
        spell_focus: rules.get("Items:DisableSpellFocusEffects"),
    };

    let rows = repo
        .all(db)
        .await
        .map_err(|e| format!("items query failed: {e}"))?;
    let mut loaded = 0u32;
    for e in &rows {
        match hash.insert_slot(e.id as u32) {
            Ok(item) => {
                layout.fill_item(item, e, &r);
                layout.item_after_fill(item, e, rules);
                loaded += 1;
            }
            Err(err) => {
                elog!("Database::LoadItems: {err}");
                break; // the C++ stops loading at the first failed insert
            }
        }
    }
    drop(rows);
    layout.items_finish(&mut hash);
    log!("Loaded {loaded} items into {path}");
    Ok(())
}

// ---------------------------------------------------------------- spells

const SPELL_LOAD_FIELD_COUNT: usize = 236;

/// SharedDatabase::LoadSpells row body (columns by position, `SELECT *`), without the
/// damage shield type (a later query).
#[macro_export]
macro_rules! fill_spell {
    ($sp:expr, $r:expr, $id:expr) => {{
        use $crate::shared_memory::bytes;
        use $crate::strings::{strn0cpy, to_bool, to_float, to_int, to_uint};
        let (sp, r, id) = ($sp, $r, $id);
        let row = |n| bytes(r, n);
        let i = |n| to_int(row(n));
        let u = |n| to_uint(row(n));
        let fl = |n| to_float(row(n));
        let b = |n| to_bool(row(n));

        sp.id = id;
        strn0cpy(&mut sp.name, row(1));
        strn0cpy(&mut sp.player_1, row(2));
        strn0cpy(&mut sp.teleport_zone, row(3));
        strn0cpy(&mut sp.you_cast, row(4));
        strn0cpy(&mut sp.other_casts, row(5));
        strn0cpy(&mut sp.cast_on_you, row(6));
        strn0cpy(&mut sp.cast_on_other, row(7));
        strn0cpy(&mut sp.spell_fades, row(8));

        sp.range = fl(9);
        sp.aoe_range = fl(10);
        sp.push_back = fl(11);
        sp.push_up = fl(12);
        sp.cast_time = u(13);
        sp.recovery_time = u(14);
        sp.recast_time = u(15);
        sp.buff_duration_formula = u(16);
        sp.buff_duration = u(17);
        sp.aoe_duration = u(18);
        sp.mana = i(19);

        for y in 0..12 {
            sp.base_value[y] = i(20 + y);
            sp.limit_value[y] = i(32 + y);
            sp.max_value[y] = i(44 + y);
            sp.formula[y] = u(70 + y);
            sp.effect_id[y] = i(86 + y);
        }
        for y in 0..4 {
            sp.component[y] = i(58 + y);
            sp.component_count[y] = i(62 + y);
            sp.no_expend_reagent[y] = i(66 + y);
        }

        sp.good_effect = i(83) as i8;
        sp.activated = i(84);
        sp.resist_type = i(85);
        sp.target_type = i(98);
        sp.base_difficulty = i(99);
        let skill = i(100);
        sp.skill = if !(0..=77).contains(&skill) {
            67
        } else {
            skill
        }; // HIGHEST_SKILL = Skill2HPiercing, else SkillBegging
        sp.zone_type = i(101) as i8;
        sp.environment_type = i(102) as i8;
        sp.time_of_day = i(103) as i8;
        for y in 0..16 {
            sp.classes[y] = i(104 + y) as u8;
            sp.deities[y] = i(126 + y) as i8;
        }
        sp.casting_animation = i(120) as u8;
        sp.spell_affect_index = i(123) as u16;
        sp.disallow_sit = i(124) as i8;
        sp.deity_agnostic = i(125) as i8;

        sp.new_icon = i(144) as i16;
        sp.uninterruptable = b(146);
        sp.resist_difficulty = i(147) as i16;
        sp.unstackable_dot = b(148);
        sp.recourse_link = u(150) as u16;
        sp.no_partial_resist = b(151);
        sp.short_buff_box = i(154) as i8;
        sp.description_id = i(155);
        sp.type_description_id = i(156);
        sp.effect_description_id = i(157);
        sp.npc_no_los = b(159);
        sp.feedbackable = b(160);
        sp.reflectable = b(161);
        sp.bonus_hate = i(162);
        sp.ldon_trap = b(165);
        sp.endurance_cost = i(166);
        sp.timer_id = i(167) as _;
        sp.is_discipline = b(168);
        sp.hate_added = i(173);
        sp.endurance_upkeep = i(174);
        sp.hit_number_type = i(175);
        sp.hit_number = i(176);
        sp.pvp_resist_base = i(177);
        sp.pvp_resist_per_level = i(178);
        sp.pvp_resist_cap = i(179);
        sp.spell_category = i(180);
        sp.pvp_duration = i(181);
        sp.pvp_duration_cap = i(182);
        sp.pcnpc_only_flag = i(183);
        sp.cast_not_standing = i(184) != 0;
        sp.can_mgb = b(185);
        sp.dispel_flag = i(186);
        sp.min_resist = i(189);
        sp.max_resist = i(190);
        sp.viral_targets = i(191) as u8;
        sp.viral_timer = i(192) as u8;
        sp.nimbus_effect = i(193);
        sp.directional_start = fl(194);
        sp.directional_end = fl(195);
        sp.sneak = b(196);
        sp.not_focusable = b(197);
        sp.no_detrimental_spell_aggro = b(198);
        sp.suspendable = b(200);
        sp.viral_range = i(201);
        sp.song_cap = i(202);
        sp.no_block = i(205) != 0;
        sp.spell_group = i(207);
        sp.rank = i(208);
        sp.no_resist = i(209);
        sp.cast_restriction = i(211);
        sp.allow_rest = b(212);
        sp.can_cast_in_combat = b(213);
        sp.can_cast_out_of_combat = b(214);
        sp.override_crit_chance = i(217);
        sp.aoe_max_targets = i(218);
        sp.no_heal_damage_item_mod = i(219);
        sp.caster_requirement_id = i(220);
        sp.spell_class = i(221);
        sp.spell_subclass = i(222);
        sp.persist_death = b(224);
        sp.min_distance = fl(227);
        sp.min_distance_mod = fl(228);
        sp.max_distance = fl(229);
        sp.max_distance_mod = fl(230);
        sp.min_range = fl(231);
        sp.no_remove = b(232);
        sp.damage_shield_type = 0;
    }};
}

async fn load_spells<L: SharedLayout>(
    layout: &L,
    db: &mut Conn,
    rules: &Rules,
    path: &str,
) -> Res<()> {
    let max = query(db, "SELECT MAX(id) FROM spells_new").await?;
    let records = max
        .first()
        .map_or(0, |r| to_int(bytes(r, 0)))
        .wrapping_add(1);
    if records <= 0 {
        return Err("Unable to get any spells from the database.".into());
    }
    let size = (records as u32)
        .wrapping_mul(size_of::<L::Spell>() as u32)
        .wrapping_add(4);
    let mut mmf = Mmf::create(path, size)?;
    let data = mmf.data();
    data[0..4].copy_from_slice(&(records as u32).to_le_bytes());
    let spell_off = |id: i32| 4 + id as usize * size_of::<L::Spell>();

    let rows = query(db, "SELECT * FROM spells_new ORDER BY id ASC").await?;
    if rows
        .first()
        .is_some_and(|r| r.len() <= SPELL_LOAD_FIELD_COUNT)
    {
        elog!("Fatal error loading spells: Spell field count < SPELL_LOAD_FIELD_COUNT({SPELL_LOAD_FIELD_COUNT})");
        return Ok(());
    }
    let mut counter = 0;
    for row in &rows {
        let id = to_int(bytes(row, 0));
        if id >= records || id < 0 {
            elog!("Non fatal error: spell.id >= max_spells, ignoring");
            continue;
        }
        counter += 1;
        let sp = slot::<L::Spell>(data, spell_off(id))?;
        layout.fill_spell(sp, row, id);
        layout.spell_after_fill(sp, row, rules);
    }
    drop(rows);

    // LoadDamageShieldTypes; the C++ also accepts spellid == records (one past the end), we skip it.
    let ds = query(db, &format!("SELECT `spellid`, `type` FROM `damageshieldtypes` WHERE `spellid` > 0 AND `spellid` <= {records}")).await?;
    for row in &ds {
        let id = to_int(bytes(row, 0));
        if id > 0 && id < records {
            let sp = slot::<L::Spell>(data, spell_off(id))?;
            layout.set_damage_shield_type(sp, to_uint(bytes(row, 1)) as u8);
        }
    }
    log!("Loaded {counter} spells ({records} records) into {path}");
    Ok(())
}

// ---------------------------------------------------------------- IPC mutex

/// common/ipc_mutex.cpp on Windows: a named kernel mutex shared with zone/world.
#[cfg(windows)]
struct IpcMutex(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl IpcMutex {
    fn lock(name: &str) -> Res<IpcMutex> {
        use windows_sys::Win32::System::Threading::{CreateMutexA, WaitForSingleObject, INFINITE};
        let cname = std::ffi::CString::new(name).map_err(|_| "bad mutex name")?;
        // SAFETY: plain Win32 calls with a valid NUL terminated name.
        unsafe {
            let h = CreateMutexA(std::ptr::null(), 0, cname.as_ptr() as *const u8);
            if h.is_null() {
                return Err("Could not create mutex.".into());
            }
            WaitForSingleObject(h, INFINITE);
            Ok(IpcMutex(h))
        }
    }
}

/// common/ipc_mutex.cpp elsewhere: `lockf(fd, F_LOCK, 0)` on a lock file.
#[cfg(not(windows))]
struct IpcMutex(std::fs::File);

#[cfg(not(windows))]
impl IpcMutex {
    fn lock(name: &str) -> Res<IpcMutex> {
        use std::os::fd::AsRawFd;
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(name)
            .map_err(|_| "Could not create mutex.")?;
        // SAFETY: lockf on a descriptor we own; F_LOCK blocks until the lock is ours.
        if unsafe { libc::lockf(f.as_raw_fd(), libc::F_LOCK, 0) } != 0 {
            return Err("Could not lock mutex.".into());
        }
        Ok(IpcMutex(f))
    }
}

#[cfg(not(windows))]
impl Drop for IpcMutex {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // SAFETY: we hold the lock on this descriptor; closing it would release it anyway.
        unsafe { libc::lockf(self.0.as_raw_fd(), libc::F_ULOCK, 0) };
    }
}

#[cfg(windows)]
impl Drop for IpcMutex {
    fn drop(&mut self) {
        // SAFETY: we own the handle and hold the mutex.
        unsafe {
            windows_sys::Win32::System::Threading::ReleaseMutex(self.0);
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

// ---------------------------------------------------------------- main

async fn run<L: SharedLayout>(layout: &L) -> Res<()> {
    log!("Shared Memory Loader Program");
    let cfg = Config::load().map_err(|e| format!("Unable to load configuration file: {e}"))?;

    let (mut load_all, mut load_items_, mut load_spells_) = (true, false, false);
    let mut hotfix = String::new();
    let mut shared_dir = cfg.shared_mem_dir.clone();
    for a in std::env::args().skip(1) {
        if a.eq_ignore_ascii_case("items") {
            load_items_ = true;
            load_all = false;
        } else if a.eq_ignore_ascii_case("spells") {
            load_spells_ = true;
            load_all = false;
        } else if let Some((cmd, arg)) = a.split_once('=') {
            if cmd.eq_ignore_ascii_case("-hotfix") {
                hotfix = arg.split('=').next().unwrap_or("").to_string();
                load_all = true;
            } else if cmd == "--shared-dir" {
                shared_dir = arg.to_string();
            }
        }
    }

    eq_log::init(eq_log::Platform::SharedMemory);
    log!("Connecting to database");
    let charset = layout.connection_charset();
    let mut db = connect(
        charset,
        &cfg.db_host,
        cfg.db_port,
        &cfg.db_user,
        &cfg.db_password,
        &cfg.db_name,
    )
    .await?;
    // main.cpp: SetDatabase()->SetLogPath()->LoadLogDatabaseSettings()->StartFileLogs() (no file: shared_memory has no log name)
    let logs = eq_log::resolve_log_path(&crate::config::server_dir(), &cfg.logs_dir);
    eq_log::start(eq_log::Platform::SharedMemory, &logs, &mut db, false).await;
    let mut content = if cfg.content_db_host.is_empty() {
        None
    } else {
        Some(
            connect(
                charset,
                &cfg.content_db_host,
                cfg.content_db_port,
                &cfg.content_db_user,
                &cfg.content_db_password,
                &cfg.content_db_name,
            )
            .await?,
        )
    };

    // MakeDirectory
    if std::fs::metadata(&shared_dir).is_err() {
        std::fs::create_dir(&shared_dir).map_err(|e| format!("create {shared_dir}: {e}"))?;
        log!("Shared Memory folder doesn't exist, so we created it [{shared_dir}]");
    }

    let vars: HashMap<String, Vec<u8>> = query(&mut db, "SELECT varname, value FROM variables")
        .await?
        .iter()
        .map(|r| {
            (
                String::from_utf8_lossy(bytes(r, 0)).to_lowercase(),
                bytes(r, 1).to_vec(),
            )
        })
        .collect();
    if vars
        .get("hotfix_name")
        .is_some_and(|v| v.eq_ignore_ascii_case(b"hotfix_"))
    {
        // The C++ clears this variable with an UPDATE; this port only reads the database.
        log!("hotfix_name is the default [hotfix_]; the C++ would clear it, this port leaves the database untouched");
    }
    let set = vars
        .get("ruleset")
        .map(|v| String::from_utf8_lossy(v).into_owned());
    let (rules, ok) = Rules::load(&mut db, set.as_deref().unwrap_or("default"), layout).await?;
    if !ok {
        log!(
            "Failed to load rule set [{}], using defaults where missing",
            set.as_deref().unwrap_or("default")
        );
    }

    if !hotfix.is_empty() {
        log!("Writing data for hotfix [{hotfix}]");
    }
    let cdb = content.as_mut().unwrap_or(&mut db);
    if load_all || load_items_ {
        log!("Loading items");
        let _m = IpcMutex::lock(&layout.mutex_name(&shared_dir, "items"))?;
        load_items(layout, cdb, &rules, &format!("{shared_dir}{hotfix}items")).await?;
    }
    if load_all || load_spells_ {
        log!("Loading spells");
        let _m = IpcMutex::lock(&layout.mutex_name(&shared_dir, "spells"))?;
        load_spells(layout, cdb, &rules, &format!("{shared_dir}{hotfix}spells")).await?;
    }
    Ok(())
}

/// The shared_memory program's `main` (shared_memory/main.cpp) for one layout.
pub fn main<L: SharedLayout>(layout: L) -> ExitCode {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    match rt.block_on(run(&layout)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            elog!("{e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::ItemData;
    use std::mem::offset_of;

    #[test]
    fn hash_set_size_for_the_vanilla_layout() {
        // 12 + 4 * (max_id + 1) + sizeof(ItemData) * count
        assert_eq!(
            HashSet::<ItemData>::estimated_size(3, 9),
            12 + 4 * 10 + 1324 * 3
        );
    }

    #[test]
    fn hash_set_layout() {
        let mut buf = vec![0u8; 12 + 4 * 4 + size_of::<ItemData>() * 2];
        let mut h = HashSet::<ItemData>::init(&mut buf, 2, 3).unwrap();
        h.insert_slot(2).unwrap().ID = 2;
        h.insert_slot(0).unwrap().ID = 7;
        assert!(h.insert_slot(4).is_err()); // out of range
        assert!(h.insert_slot(1).is_err()); // full
        assert!(h.exists(2) && h.exists(0) && !h.exists(1) && !h.exists(9));
        assert_eq!(&buf[0..12], &[4, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(
            &buf[12..28],
            &[1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]
        );
        let id = offset_of!(ItemData, ID);
        assert_eq!(&buf[28 + id..][..4], &2u32.to_le_bytes());
        assert_eq!(
            &buf[28 + size_of::<ItemData>() + id..][..4],
            &7u32.to_le_bytes()
        );
    }

    #[test]
    fn fill_item_converts_like_the_cpp() {
        let mut e = Repo::<Items>::new().new_entity();
        e.id = 7;
        e.Name = "A\u{93}b".into(); // latin1 byte 0x93 as a char
        (e.cr, e.bagslots, e.bagwr, e.light) = (300, 999, -5, -300);
        (e.nodrop, e.heroic_str, e.dsmitigation) = (1, -2, -1);
        e.combateffects = "-200".into();
        e.charmfileid = "x".into();
        let mut r = ItemRules {
            attune: false,
            bard_focus: false,
            lore: false,
            no_drop: false,
            no_pet: false,
            no_rent: false,
            no_transfer: false,
            potion_belt: false,
            spell_focus: false,
        };
        // SAFETY: all-zero is a valid ItemData.
        let mut it: ItemData = unsafe { std::mem::zeroed() };
        Vanilla.fill_item(&mut it, &e, &r);
        assert_eq!((it.ID, it.CR, it.BagSlots, it.BagWR), (7, 127, 200, 0));
        assert_eq!((it.Light, it.NoDrop, it.HeroicStr), (-128, 1, -2));
        assert_eq!(
            (it.DSMitigation, it.CombatEffects, it.CharmFileID),
            (u32::MAX, -128, 0)
        );
        assert_eq!(&it.Name[..4], b"A\x93b\0");
        r.no_drop = true;
        Vanilla.fill_item(&mut it, &e, &r);
        assert_eq!(it.NoDrop, 255);
    }

    #[test]
    fn upstream_mutex_name_ignores_the_directory() {
        #[cfg(windows)]
        assert_eq!(Vanilla.mutex_name("shared/", "items"), "EQEmuMutex_items");
        #[cfg(not(windows))]
        assert_eq!(Vanilla.mutex_name("shared/", "items"), "shared/items.lock");
    }
}
