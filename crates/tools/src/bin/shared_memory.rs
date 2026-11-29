//! shared_memory: loads items and spells from the database and writes the files
//! zone and world map. Port of shared_memory/{main,items,spells}.cpp plus
//! SharedDatabase::LoadItems/LoadSpells, FixedMemoryHashSet, MemoryMappedFile and
//! IPCMutex from the NMS build tree (C:/eqdev/NMS-Release/Release-NMS-Server).
//!
//! Extra flag (not in the C++): `--shared-dir=PATH` writes somewhere other than the
//! config's shared_memory directory.
use eqemu_tools::config::Config;
use eqemu_tools::layout::{ItemData, SpellData};
use eqemu_tools::strings::{strn0cpy, to_bool, to_float, to_int, to_uint};
use memmap2::MmapMut;
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, OptsBuilder, Row, Value};
use std::collections::HashMap;
use std::mem::size_of;
use std::process::ExitCode;

macro_rules! log {
    ($($t:tt)*) => { println!("[SharedMemory] {}", format!($($t)*)) };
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
fn slot<T>(buf: &mut [u8], off: usize) -> Res<&mut T> {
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
struct HashSet<'a> {
    data: &'a mut [u8],
    offset_count: u32,
    max_elements: u32,
    current: u32,
    elem: usize,
}

const NONE: u32 = 0xFFFF_FFFF;

impl<'a> HashSet<'a> {
    fn estimated_size(element_count: u32, max_id: u32) -> u64 {
        12 + 4 * (max_id as u64 + 1) + size_of::<ItemData>() as u64 * element_count as u64
    }

    fn init(data: &'a mut [u8], element_count: u32, max_id: u32) -> Res<Self> {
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
        })
    }

    fn offset(&self, id: u32) -> u32 {
        let o = 12 + 4 * id as usize;
        u32::from_le_bytes(self.data[o..o + 4].try_into().unwrap())
    }

    fn exists(&self, id: u32) -> bool {
        id < self.offset_count && self.offset(id) != NONE
    }

    /// Next free element slot for `id`; Err mirrors the C++ exceptions.
    fn insert_slot(&mut self, id: u32) -> Res<&mut ItemData> {
        if id >= self.offset_count {
            return Err("Index out of range.".into());
        }
        if self.offset(id) != NONE {
            return Err(format!("duplicate item id {id}")); // ids are the items primary key
        }
        if self.current >= self.max_elements {
            return Err("Insert pointer out of range.".into());
        }
        let off = self.elem + self.current as usize * size_of::<ItemData>();
        slot::<ItemData>(self.data, off)?; // bounds check before publishing the offset
        let o = 12 + 4 * id as usize;
        self.data[o..o + 4].copy_from_slice(&self.current.to_le_bytes());
        self.current += 1;
        self.data[8..12].copy_from_slice(&self.current.to_le_bytes());
        slot::<ItemData>(self.data, off)
    }

    fn get_mut(&mut self, id: u32) -> Option<&mut ItemData> {
        if !self.exists(id) {
            return None;
        }
        let off = self.elem + self.offset(id) as usize * size_of::<ItemData>();
        slot::<ItemData>(self.data, off).ok()
    }
}

// ---------------------------------------------------------------- database

fn bytes(row: &Row, i: usize) -> &[u8] {
    match row.as_ref(i) {
        Some(Value::Bytes(b)) => b,
        _ => b"", // NULL: the C++ would build std::string from nullptr; treat as empty
    }
}

async fn connect(host: &str, port: u16, user: &str, pass: &str, db: &str) -> Res<Conn> {
    let opts = OptsBuilder::default()
        .ip_or_hostname(host)
        .tcp_port(port)
        .user(Some(user))
        .pass(Some(pass))
        .db_name(Some(db))
        // The C++ (libmariadb, no charset option) gets latin1 bytes; items text contains cp1252 quotes.
        .init(vec!["SET NAMES latin1"]);
    Conn::new(opts)
        .await
        .map_err(|e| format!("Unable to connect to the database {host}:{port}: {e}"))
}

async fn query(conn: &mut Conn, q: &str) -> Res<Vec<Row>> {
    conn.query(q)
        .await
        .map_err(|e| format!("query failed: {e}"))
}

/// The rules shared_memory reads, with their ruletypes.h defaults.
struct Rules(HashMap<&'static str, bool>);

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
    ("Custom:UseDynamicItemDiscoveryTags", true),
    ("Custom:UseNMSItemMutations", true),
    ("Custom:PowerSourceItemUpgrade", true),
    ("Custom:MulticlassingEnabled", true),
];

impl Rules {
    fn get(&self, name: &str) -> bool {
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
    async fn load(conn: &mut Conn, set: &str) -> Res<(Rules, bool)> {
        let mut r = Rules(RULES.iter().copied().collect());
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

// ---------------------------------------------------------------- items

/// common/item_fieldlist.h, in order; the query is `source, <these>, updated, minstatus, comment`.
const ITEM_FIELDS: &[&str] = &[
    "itemclass",
    "name",
    "lore",
    "idfile",
    "id",
    "weight",
    "norent",
    "nodrop",
    "size",
    "slots",
    "price",
    "icon",
    "benefitflag",
    "tradeskills",
    "cr",
    "dr",
    "pr",
    "mr",
    "fr",
    "astr",
    "asta",
    "aagi",
    "adex",
    "acha",
    "aint",
    "awis",
    "hp",
    "mana",
    "ac",
    "deity",
    "skillmodvalue",
    "skillmodmax",
    "skillmodtype",
    "banedmgrace",
    "banedmgamt",
    "banedmgbody",
    "magic",
    "casttime_",
    "reqlevel",
    "bardtype",
    "bardvalue",
    "light",
    "delay",
    "reclevel",
    "recskill",
    "elemdmgtype",
    "elemdmgamt",
    "range",
    "damage",
    "color",
    "classes",
    "races",
    "maxcharges",
    "itemtype",
    "material",
    "herosforgemodel",
    "sellrate",
    "casttime",
    "elitematerial",
    "procrate",
    "combateffects",
    "shielding",
    "stunresist",
    "strikethrough",
    "extradmgskill",
    "extradmgamt",
    "spellshield",
    "avoidance",
    "accuracy",
    "charmfileid",
    "factionmod1",
    "factionmod2",
    "factionmod3",
    "factionmod4",
    "factionamt1",
    "factionamt2",
    "factionamt3",
    "factionamt4",
    "charmfile",
    "augtype",
    "augslot1type",
    "augslot1visible",
    "augslot2type",
    "augslot2visible",
    "augslot3type",
    "augslot3visible",
    "augslot4type",
    "augslot4visible",
    "augslot5type",
    "augslot5visible",
    "augslot6type",
    "augslot6visible",
    "ldontheme",
    "ldonprice",
    "ldonsold",
    "bagtype",
    "bagslots",
    "bagsize",
    "bagwr",
    "book",
    "booktype",
    "filename",
    "banedmgraceamt",
    "augrestrict",
    "loregroup",
    "pendingloreflag",
    "artifactflag",
    "summonedflag",
    "favor",
    "fvnodrop",
    "endur",
    "dotshielding",
    "attack",
    "regen",
    "manaregen",
    "enduranceregen",
    "haste",
    "damageshield",
    "recastdelay",
    "recasttype",
    "guildfavor",
    "augdistiller",
    "attuneable",
    "nopet",
    "pointtype",
    "potionbelt",
    "potionbeltslots",
    "stacksize",
    "notransfer",
    "stackable",
    "clickeffect",
    "clicktype",
    "clicklevel",
    "clicklevel2",
    "proceffect",
    "proctype",
    "proclevel",
    "proclevel2",
    "worneffect",
    "worntype",
    "wornlevel",
    "wornlevel2",
    "focuseffect",
    "focustype",
    "focuslevel",
    "focuslevel2",
    "scrolleffect",
    "scrolltype",
    "scrolllevel",
    "scrolllevel2",
    "bardeffect",
    "bardeffecttype",
    "bardlevel2",
    "bardlevel",
    "questitemflag",
    "svcorruption",
    "purity",
    "evoitem",
    "evoid",
    "evolvinglevel",
    "evomax",
    "backstabdmg",
    "dsmitigation",
    "heroic_str",
    "heroic_int",
    "heroic_wis",
    "heroic_agi",
    "heroic_dex",
    "heroic_sta",
    "heroic_cha",
    "heroic_mr",
    "heroic_fr",
    "heroic_cr",
    "heroic_dr",
    "heroic_pr",
    "heroic_svcorrup",
    "healamt",
    "spelldmg",
    "ldonsellbackrate",
    "scriptfileid",
    "expendablearrow",
    "clairvoyance",
    "clickname",
    "procname",
    "wornname",
    "focusname",
    "scrollname",
    "subtype",
];

fn items_query() -> String {
    let fields: String = ITEM_FIELDS.iter().map(|f| format!("`{f}`,")).collect();
    format!("SELECT source,{fields}updated, minstatus, comment FROM items ORDER BY id")
}

fn clamp8(v: i32) -> i8 {
    v.clamp(-128, 127) as i8
}

/// The NMS "Custom:UseNMSItemMutations" price formula, in f32 like the MSVC build.
fn nms_price(i: &ItemData) -> u32 {
    let mut rv = 0.0f32;
    rv += i.HP as f32 / 5.0;
    rv += i.Mana as f32 / 5.0;
    if i.Delay > 0 {
        let dps = i.Damage as f32 / i.Delay as f32;
        rv += dps * 10.0;
    }
    rv += (i.AStr as i32
        + i.ASta as i32
        + i.ADex as i32
        + i.AAgi as i32
        + i.AInt as i32
        + i.AWis as i32) as f32;
    rv += (i.MR as i32 + i.FR as i32 + i.CR as i32 + i.DR as i32 + i.PR as i32) as f32;
    let w = |v: i32| v.wrapping_mul(2);
    rv += w(i.HeroicStr)
        .wrapping_add(w(i.HeroicSta))
        .wrapping_add(w(i.HeroicAgi))
        .wrapping_add(w(i.HeroicDex))
        .wrapping_add(w(i.HeroicWis))
        .wrapping_add(w(i.HeroicInt))
        .wrapping_add(w(i.HeroicCha)) as f32;
    rv += w(i.HeroicMR)
        .wrapping_add(w(i.HeroicFR))
        .wrapping_add(w(i.HeroicCR))
        .wrapping_add(w(i.HeroicDR))
        .wrapping_add(w(i.HeroicPR)) as f32;
    rv += i
        .HealAmt
        .wrapping_mul(5)
        .wrapping_add(i.SpellDmg.wrapping_mul(5)) as f32;
    if rv > 0.0 {
        for e in [i.Click.Effect, i.Worn.Effect, i.Focus.Effect] {
            if e > 0 {
                rv += 25.0;
            }
        }
    }
    if i.ItemType == 54 {
        rv *= 5.0; // ItemTypeAugmentation
    }
    if i.BagSlots > 0 {
        rv = (i.BagSlots as i32 * i.BagWR as i32 * i.BagSize as i32) as f32;
    }
    rv *= 50.0;
    rv = if 1.0 < rv { rv } else { 1.0 }; // std::max(1.0f, rv)
    rv as u32
}

struct ItemRules {
    attune: bool,
    bard_focus: bool,
    lore: bool,
    no_drop: bool,
    no_pet: bool,
    no_rent: bool,
    no_transfer: bool,
    potion_belt: bool,
    spell_focus: bool,
    discovery_tags: bool,
    nms_mutations: bool,
    power_source: bool,
}

/// SharedDatabase::LoadItems row body. `f(name)` gives the column text.
fn fill_item(item: &mut ItemData, row: &Row, col: &HashMap<&str, usize>, r: &ItemRules) {
    let f = |n: &str| bytes(row, col[n]);
    let u = |n| to_uint(f(n));
    let i = |n| to_int(f(n));
    let b = |n| to_bool(f(n));
    let u8_ = |n| to_uint(f(n)) as u8;
    let i8c = |n| clamp8(to_int(f(n)));

    item.ID = u("id");
    item.OriginalID = item.ID;
    item.Season = 0;
    item.MinStatus = u8_("minstatus");
    strn0cpy(&mut item.Name, f("name"));
    strn0cpy(&mut item.Lore, f("lore"));
    strn0cpy(&mut item.Comment, f("comment"));

    item.ArtifactFlag = b("artifactflag");
    item.Attuneable = !r.attune && b("attuneable");
    item.BenefitFlag = b("benefitflag");
    item.FVNoDrop = u8::from(b("fvnodrop"));
    item.Magic = b("magic");
    item.NoDrop = if r.no_drop { 255 } else { u8_("nodrop") };
    item.NoPet = !r.no_pet && b("nopet");
    item.NoRent = if r.no_rent { 255 } else { u8_("norent") };
    item.NoTransfer = !r.no_transfer && b("notransfer");
    item.PendingLoreFlag = b("pendingloreflag");
    item.QuestItemFlag = b("questitemflag");
    item.Stackable = b("stackable");
    item.Tradeskills = b("tradeskills");
    item.SummonedFlag = b("summonedflag");

    item.LoreGroup = if r.lore { 0 } else { i("loregroup") };
    item.LoreFlag = !r.lore && item.LoreGroup != 0;

    item.AugType = u("augtype");
    item.ItemType = u8_("itemtype");
    item.SubType = i("subtype");

    item.ExpendableArrow = u("expendablearrow") as u16;
    item.Light = i("light") as i8;
    item.MaxCharges = i("maxcharges") as i16;
    item.Size = u8_("size");
    item.StackSize = i("stacksize") as i16;
    item.Weight = i("weight");

    item.PotionBelt = !r.potion_belt && b("potionbelt");
    item.PotionBeltSlots = if r.potion_belt {
        0
    } else {
        u8_("potionbeltslots")
    };

    item.Favor = u("favor");
    item.GuildFavor = u("guildfavor");
    item.Price = u("price");
    item.SellRate = to_float(f("sellrate"));

    item.Color = u("color");
    item.EliteMaterial = u("elitematerial");
    item.HerosForgeModel = u("herosforgemodel");
    item.Icon = u("icon");
    strn0cpy(&mut item.IDFile, f("idfile"));
    item.Material = u8_("material");

    item.CR = i8c("cr");
    item.DR = i8c("dr");
    item.FR = i8c("fr");
    item.MR = i8c("mr");
    item.PR = i8c("pr");
    item.SVCorruption = i8c("svcorruption") as i32;

    item.HeroicCR = i("heroic_cr");
    item.HeroicDR = i("heroic_dr");
    item.HeroicFR = i("heroic_fr");
    item.HeroicMR = i("heroic_mr");
    item.HeroicPR = i("heroic_pr");
    item.HeroicSVCorrup = i("heroic_svcorrup");

    item.AAgi = i8c("aagi");
    item.ACha = i8c("acha");
    item.ADex = i8c("adex");
    item.AInt = i8c("aint");
    item.ASta = i8c("asta");
    item.AStr = i8c("astr");
    item.AWis = i8c("awis");

    item.HeroicAgi = i("heroic_agi");
    item.HeroicCha = i("heroic_cha");
    item.HeroicDex = i("heroic_dex");
    item.HeroicInt = i("heroic_int");
    item.HeroicSta = i("heroic_sta");
    item.HeroicStr = i("heroic_str");
    item.HeroicWis = i("heroic_wis");

    item.HP = i("hp");
    item.Regen = i("regen");
    item.Mana = i("mana");
    item.ManaRegen = i("manaregen");
    item.Endur = i("endur");
    item.EnduranceRegen = i("enduranceregen");

    item.BaneDmgAmt = i("banedmgamt");
    item.BaneDmgBody = u("banedmgbody");
    item.BaneDmgRace = u("banedmgrace");
    item.BaneDmgRaceAmt = u("banedmgraceamt");

    item.ElemDmgType = u8_("elemdmgtype");
    item.ElemDmgAmt = u8_("elemdmgamt");

    item.BackstabDmg = u("backstabdmg");
    item.Damage = u("damage");
    item.Delay = u8_("delay");
    item.Range = u8_("range");

    item.AC = i("ac");
    item.Accuracy = i8c("accuracy");
    item.Attack = i("attack");
    item.Avoidance = i8c("avoidance");
    item.Clairvoyance = u("clairvoyance");
    item.CombatEffects = i8c("combateffects"); // IsNumber ? clamp(ToInt) : 0 == clamp(ToInt)
    item.DamageShield = i("damageshield");
    item.DotShielding = i("dotshielding");
    item.DSMitigation = u("dsmitigation");
    item.Haste = i("haste");
    item.HealAmt = i("healamt");
    item.Purity = u("purity");
    item.Shielding = i8c("shielding");
    item.SpellDmg = i("spelldmg");
    item.SpellShield = i8c("spellshield");
    item.StrikeThrough = i8c("strikethrough");
    item.StunResist = i8c("stunresist");

    item.AugRestrict = u("augrestrict");
    item.Classes = u("classes");
    item.Deity = u("deity");
    item.ItemClass = u8_("itemclass");
    item.Races = u("races");
    item.RecLevel = u8_("reclevel");
    item.RecSkill = u8_("recskill");
    item.ReqLevel = u8_("reqlevel");
    item.Slots = u("slots");

    item.SkillModValue = i("skillmodvalue");
    item.SkillModMax = i("skillmodmax");
    item.SkillModType = u("skillmodtype");

    item.ExtraDmgSkill = i("extradmgskill");
    item.ExtraDmgAmt = i("extradmgamt");

    item.BardType = u("bardtype");
    item.BardValue = i("bardvalue");

    item.FactionAmt1 = i("factionamt1");
    item.FactionMod1 = i("factionmod1");
    item.FactionAmt2 = i("factionamt2");
    item.FactionMod2 = i("factionmod2");
    item.FactionAmt3 = i("factionamt3");
    item.FactionMod3 = i("factionmod3");
    item.FactionAmt4 = i("factionamt4");
    item.FactionMod4 = i("factionmod4");

    item.AugDistiller = u("augdistiller");
    for s in 0..6 {
        item.AugSlotType[s] = u8_([
            "augslot1type",
            "augslot2type",
            "augslot3type",
            "augslot4type",
            "augslot5type",
            "augslot6type",
        ][s]);
        item.AugSlotVisible[s] = u8_([
            "augslot1visible",
            "augslot2visible",
            "augslot3visible",
            "augslot4visible",
            "augslot5visible",
            "augslot6visible",
        ][s]);
        item.AugSlotUnk2[s] = 0;
    }

    item.LDoNTheme = u("ldontheme");
    item.LDoNPrice = u("ldonprice");
    item.LDoNSellBackRate = u("ldonsellbackrate");
    item.LDoNSold = u("ldonsold");
    item.PointType = u("pointtype");

    item.BagSize = u8_("bagsize");
    item.BagSlots = i("bagslots").clamp(0, 200) as u8; // EQ::invbag::SLOT_COUNT (NMS: 200)
    item.BagType = u8_("bagtype");
    item.BagWR = i("bagwr").clamp(0, 100) as u8;

    let bard = !r.bard_focus;
    item.Bard.Effect = if bard { i("bardeffect") } else { 0 };
    item.Bard.Type = if bard { u8_("bardtype") } else { 0 }; // the C++ reads bardtype, not bardeffecttype
    item.Bard.Level = if bard { u8_("bardlevel") } else { 0 };
    item.Bard.Level2 = if bard { u8_("bardlevel2") } else { 0 };

    item.Book = u8_("book");
    item.BookType = u("booktype");

    item.CastTime = u("casttime");
    item.CastTime_ = i("casttime_");
    item.Click.Effect = i("clickeffect");
    item.Click.Type = u8_("clicktype");
    item.Click.Level = u8_("clicklevel");
    item.Click.Level2 = u8_("clicklevel2");
    strn0cpy(&mut item.ClickName, f("clickname"));
    item.RecastDelay = u("recastdelay");
    item.RecastType = i("recasttype");

    let focus = !r.spell_focus;
    item.Focus.Effect = if focus { i("focuseffect") } else { 0 };
    item.Focus.Type = if focus { u8_("focustype") } else { 0 };
    item.Focus.Level = if focus { u8_("focuslevel") } else { 0 };
    item.Focus.Level2 = if focus { u8_("focuslevel2") } else { 0 };
    strn0cpy(
        &mut item.FocusName,
        if focus { f("focusname") } else { b"" },
    );

    item.Proc.Effect = i("proceffect");
    item.Proc.Type = u8_("proctype");
    item.Proc.Level = u8_("proclevel");
    item.Proc.Level2 = u8_("proclevel2");
    strn0cpy(&mut item.ProcName, f("procname"));
    item.ProcRate = i("procrate");

    item.Scroll.Effect = i("scrolleffect");
    item.Scroll.Type = u8_("scrolltype");
    item.Scroll.Level = u8_("scrolllevel");
    item.Scroll.Level2 = u8_("scrolllevel2");
    strn0cpy(&mut item.ScrollName, f("scrollname"));

    item.Worn.Effect = i("worneffect");
    item.Worn.Type = u8_("worntype");
    item.Worn.Level = u8_("wornlevel");
    item.Worn.Level2 = u8_("wornlevel2");
    strn0cpy(&mut item.WornName, f("wornname"));

    item.EvolvingID = u("evoid");
    item.EvolvingItem = u8_("evoitem");
    item.EvolvingLevel = u8_("evolvinglevel");
    item.EvolvingMax = u8_("evomax");

    item.CharmFileID = u("charmfileid"); // IsNumber ? ToUnsignedInt : 0 == ToUnsignedInt
    strn0cpy(&mut item.CharmFile, f("charmfile"));
    strn0cpy(&mut item.Filename, f("filename"));
    item.ScriptFileID = u("scriptfileid");

    if r.discovery_tags {
        let mut tag = format!("{}#", item.ID).into_bytes();
        let cf = f("charmfile");
        tag.extend_from_slice(&cf[..cf.iter().position(|&c| c == 0).unwrap_or(cf.len())]);
        strn0cpy(&mut item.CharmFile, &tag);
    }

    if r.nms_mutations {
        let mut skip = false;
        if item.ID > 999_999 && item.HP < 0 {
            item.HP = 0;
        }
        if item.Stackable && item.StackSize < 100 && item.ID != 9554 {
            item.StackSize = 100;
        }
        if item.SellRate <= 1.0 {
            item.SellRate = 1.5;
        }
        if item.NoRent == 0 || item.NoDrop == 0 || item.SummonedFlag {
            item.SellRate = 1.5;
            skip = true;
        }
        if !skip && item.Price == 0 && item.ID % 1_000_000 != 150_000 {
            item.Price = nms_price(item);
            item.SellRate = 2.0;
        }
    }

    // Bard instrument that is not a weapon but fits primary/secondary -> also range.
    if item.Slots & (8192 | 16384) != 0
        && item.Classes & 128 != 0
        && item.Damage == 0
        && item.BardValue > 0
    {
        item.Slots |= 2048;
    }

    if r.power_source
        && item.Slots > 0
        && item.Classes > 0
        && item.ID < 2_000_000
        && !item.Stackable
    {
        item.Slots |= 2_097_152;
    }
}

async fn load_items(db: &mut Conn, rules: &Rules, path: &str) -> Res<()> {
    let counts = query(db, "SELECT MAX(id), count(*) FROM items").await?;
    let Some(row) = counts.first() else {
        return Err("Unable to get any items from the database.".into());
    };
    log!(
        "items: max id {}, count {}",
        to_uint(bytes(row, 0)),
        to_uint(bytes(row, 1))
    );
    // NMS shared_memory/items.cpp ignores the counts: room for every client link id.
    let (items, max_item) = (0x0FFF_FFFFu32, 0x0FFF_FFFFu32);
    let size = HashSet::estimated_size(items, max_item) as u32; // truncated to 32 bits, as the C++ does
    let mut mmf = Mmf::create(path, size)?;
    let mut hash = HashSet::init(mmf.data(), items, max_item)?;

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
        discovery_tags: rules.get("Custom:UseDynamicItemDiscoveryTags"),
        nms_mutations: rules.get("Custom:UseNMSItemMutations"),
        power_source: rules.get("Custom:PowerSourceItemUpgrade"),
    };
    let mut col: HashMap<&str, usize> = ITEM_FIELDS
        .iter()
        .enumerate()
        .map(|(k, &n)| (n, k + 1))
        .collect();
    col.insert("minstatus", ITEM_FIELDS.len() + 2);
    col.insert("comment", ITEM_FIELDS.len() + 3);

    let mut loaded = 0u32;
    let mut stopped = false;
    db.query_iter(items_query())
        .await
        .map_err(|e| format!("items query failed: {e}"))?
        .for_each(|row| {
            if stopped {
                return;
            }
            match hash.insert_slot(to_uint(bytes(&row, col["id"]))) {
                Ok(item) => {
                    fill_item(item, &row, &col, &r);
                    loaded += 1;
                }
                Err(e) => {
                    log!("Database::LoadItems: {e}");
                    stopped = true; // the C++ stops loading at the first failed insert
                }
            }
        })
        .await
        .map_err(|e| format!("items row: {e}"))?;

    // Items without a +1000000 upgrade lose the power source slot again.
    for id in 0..max_item {
        if hash.exists(id) && !hash.exists(id.wrapping_add(1_000_000)) {
            if let Some(item) = hash.get_mut(id) {
                item.Slots &= !2_097_152;
            }
        }
    }
    log!("Loaded {loaded} items into {path}");
    Ok(())
}

// ---------------------------------------------------------------- spells

const SPELL_LOAD_FIELD_COUNT: usize = 236;

/// SharedDatabase::LoadSpells row body (columns by position, `SELECT *`).
fn fill_spell(sp: &mut SpellData, r: &Row, id: i32, multiclass: bool) {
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
    sp.timer_id = i(167) as i16;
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

    if multiclass {
        if !sp.is_discipline {
            sp.timer_id = -1;
            if sp.target_type == 0x2b {
                sp.target_type = 0x05; // ST_GroupClientAndPet -> ST_Target
            }
        } else {
            let eligible: Vec<usize> = (0..16).filter(|&c| sp.classes[c] <= 70).collect();
            if eligible.len() == 1 {
                sp.timer_id = sp.timer_id.wrapping_add(20 * (eligible[0] as i16 + 1));
            }
        }
    }
}

async fn load_spells(db: &mut Conn, rules: &Rules, path: &str) -> Res<()> {
    let max = query(db, "SELECT MAX(id) FROM spells_new").await?;
    let records = max
        .first()
        .map_or(0, |r| to_int(bytes(r, 0)))
        .wrapping_add(1);
    if records <= 0 {
        return Err("Unable to get any spells from the database.".into());
    }
    let size = (records as u32)
        .wrapping_mul(size_of::<SpellData>() as u32)
        .wrapping_add(4);
    let mut mmf = Mmf::create(path, size)?;
    let data = mmf.data();
    data[0..4].copy_from_slice(&(records as u32).to_le_bytes());
    let multiclass = rules.get("Custom:MulticlassingEnabled");
    let spell_off = |id: i32| 4 + id as usize * size_of::<SpellData>();

    let rows = query(db, "SELECT * FROM spells_new ORDER BY id ASC").await?;
    if rows
        .first()
        .is_some_and(|r| r.len() <= SPELL_LOAD_FIELD_COUNT)
    {
        log!("Fatal error loading spells: Spell field count < SPELL_LOAD_FIELD_COUNT({SPELL_LOAD_FIELD_COUNT})");
        return Ok(());
    }
    let mut counter = 0;
    for row in &rows {
        let id = to_int(bytes(row, 0));
        if id >= records || id < 0 {
            log!("Non fatal error: spell.id >= max_spells, ignoring");
            continue;
        }
        counter += 1;
        let sp = slot::<SpellData>(data, spell_off(id))?;
        fill_spell(sp, row, id, multiclass);
    }
    drop(rows);

    // LoadDamageShieldTypes; the C++ also accepts spellid == records (one past the end), we skip it.
    let ds = query(db, &format!("SELECT `spellid`, `type` FROM `damageshieldtypes` WHERE `spellid` > 0 AND `spellid` <= {records}")).await?;
    for row in &ds {
        let id = to_int(bytes(row, 0));
        if id > 0 && id < records {
            slot::<SpellData>(data, spell_off(id))?.damage_shield_type =
                to_uint(bytes(row, 1)) as u8;
        }
    }
    log!("Loaded {counter} spells ({records} records) into {path}");
    Ok(())
}

// ---------------------------------------------------------------- IPC mutex

/// common/ipc_mutex.cpp on Windows: a named kernel mutex shared with zone/world.
struct IpcMutex(windows_sys::Win32::Foundation::HANDLE);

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

async fn run() -> Res<()> {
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

    log!("Connecting to database");
    let mut db = connect(
        &cfg.db_host,
        cfg.db_port,
        &cfg.db_user,
        &cfg.db_password,
        &cfg.db_name,
    )
    .await?;
    let mut content = if cfg.content_db_host.is_empty() {
        None
    } else {
        Some(
            connect(
                &cfg.content_db_host,
                cfg.content_db_port,
                &cfg.content_db_user,
                &cfg.content_db_password,
                &cfg.content_db_name,
            )
            .await?,
        )
    };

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
    let (rules, ok) = Rules::load(&mut db, set.as_deref().unwrap_or("default")).await?;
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
        let _m = IpcMutex::lock(&format!("{shared_dir}/EQEmuMutex_items"))?;
        load_items(cdb, &rules, &format!("{shared_dir}{hotfix}items")).await?;
    }
    if load_all || load_spells_ {
        log!("Loading spells");
        let _m = IpcMutex::lock(&format!("{shared_dir}/EQEmuMutex_spells"))?;
        load_spells(cdb, &rules, &format!("{shared_dir}{hotfix}spells")).await?;
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log!("{e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_set_size_matches_the_live_file_header() {
        // C:/eqdev/server/shared/items starts with u32 2147482328: the truncated estimated_size.
        assert_eq!(
            HashSet::estimated_size(0x0FFF_FFFF, 0x0FFF_FFFF) as u32,
            2_147_482_328
        );
    }

    #[test]
    fn hash_set_layout() {
        let mut buf = vec![0u8; 12 + 4 * 4 + size_of::<ItemData>() * 2];
        let mut h = HashSet::init(&mut buf, 2, 3).unwrap();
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
        assert_eq!(&buf[28 + 440..28 + 444], &2u32.to_le_bytes());
    }

    #[test]
    fn nms_price_formula() {
        // SAFETY: all-zero is a valid ItemData.
        let mut it: ItemData = unsafe { std::mem::zeroed() };
        assert_eq!(nms_price(&it), 1); // max(1, 0 * 50)
        it.HP = 7;
        it.Damage = 10;
        it.Delay = 3;
        it.Click.Effect = 1;
        // ((7/5) + (10/3)*10 + 25) * 50 in f32
        let want = ((0.0f32 + 7.0 / 5.0 + (10.0f32 / 3.0) * 10.0) + 25.0) * 50.0;
        assert_eq!(nms_price(&it), want as u32);
        it.BagSlots = 10;
        it.BagWR = 50;
        it.BagSize = 3;
        assert_eq!(nms_price(&it), 75_000);
    }

    #[test]
    fn query_matches_cpp_column_order() {
        let q = items_query();
        assert!(q.starts_with("SELECT source,`itemclass`,`name`,"));
        assert!(q.ends_with(
            "`scrollname`,`subtype`,updated, minstatus, comment FROM items ORDER BY id"
        ));
        assert_eq!(ITEM_FIELDS.len(), 188); // F(...) entries in item_fieldlist.h
    }
}
