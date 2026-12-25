//! Pets, C++ against Rust (`DIFF_PETS.md`): the pets of the pet classes, the pet commands, items given to a pet, buffs on a
//! pet, a pet through a zone line, a charmed NPC, a familiar and a mount.
//!
//! Every scenario is a `kind` of the `diff_cpp` harness (`owns`), a script of named windows run by the same bot on the
//! C++ stack and on the Rust stack, in the machinery of `diff_casting` (`win`, `compare`, `asserts_with`): a window is the
//! zone packets the bot received while one thing happened plus the rows it left (`notes`). What is random is out of the
//! setup: the pet's name is a random draw (`pets:petnaming`, blanked), the NPCs neither fight nor aggro, the casting skills
//! are at 600 (a fizzle is a roll at its floor: the window is run again) and the spells are picked by name.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use eq_bot::diff;
use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use mysql_async::prelude::Queryable;

use super::diff_casting::{Window, asserts_with, keep, rows};

mod charm;
mod commands;
mod give;
mod summon;
mod zoning;

/// The scenarios (`diff_cpp.rs` has one test each) and the class each one plays.
pub const KINDS: &[(&str, u32)] = &[
    ("pmage", 13),
    ("pnec", 11),
    ("pbst", 15),
    ("penc", 14),
    ("pcmd", 13),
    ("pgive", 13),
    ("pbuff", 11),
    ("pzone", 13),
    ("pcharm", 14),
    ("pfam", 12),
];

pub fn owns(kind: &str) -> bool {
    KINDS.iter().any(|k| k.0 == kind)
}

pub fn class_of(kind: &str) -> u32 {
    KINDS.iter().find(|k| k.0 == kind).map_or(0, |k| k.1)
}

pub fn name(kind: &str) -> &'static str {
    KINDS.iter().find(|k| k.0 == kind).map_or("p?", |k| k.0)
}

/// A scenario that ends in a second zone
pub fn zones_twice(kind: &str) -> bool {
    kind == "pzone"
}

/// The pet's sit and stand are `OP_SpawnAppearance`, which the other casting windows leave out as noise.
static KEEP: AtomicBool = AtomicBool::new(false);

pub fn keep_appearance() -> bool {
    KEEP.load(Ordering::SeqCst)
}

/// The spawns of the zone when the script began: a pet is any NPC that is not one of them.
static BEFORE: Mutex<Vec<u16>> = Mutex::new(Vec::new());

pub fn pet_of(bot: &Bot) -> Option<u16> {
    let before = BEFORE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    bot.with_model(|m| {
        m.spawns
            .iter()
            .find(|(k, s)| s.info.is_npc && !before.contains(k))
            .map(|(k, _)| *k)
    })
}

/// Spells and items the scenario picked by name: name -> id.
static PICKS: Mutex<BTreeMap<String, u32>> = Mutex::new(BTreeMap::new());

pub(crate) fn pick(k: &str) -> u32 {
    *PICKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(k)
        .unwrap_or_else(|| panic!("diff_pets: nothing picked for {k}"))
}

/// The pet spells each pet scenario summons with, in gem order (by name, class of the scenario).
fn spells_of(kind: &str) -> &'static [&'static str] {
    match kind {
        "pmage" => &[
            "Elementalkin: Earth",
            "Elemental: Water",
            "Vocarate: Fire",
            "Greater Vocaration: Air",
            "Dyzil's Deafening Decoy",
            "Monster Summoning III",
        ],
        "pnec" => &[
            "Cavorting Bones",
            "Animate Dead",
            "Cackling Bones",
            "Servant of Bones",
            "Emissary of Thule",
        ],
        "pbst" => &[
            "Spirit of Sharik",
            "Spirit of Herikol",
            "Spirit of Kashek",
            "Spirit of Zehkes",
            "Spirit of Khati Sha",
        ],
        "penc" => &[
            "Pendril's Animation",
            "Mircyl's Animation",
            "Kilan's Animation",
            "Yegoreff's Animation",
            "Zumaik's Animation",
        ],
        // the commands, the gifts, the buff window: one earth pet
        "pcmd" | "pgive" => &["Elemental: Earth"],
        // a buff and a damage over time cast on the pet: spells of the necromancer that plays it
        "pbuff" => &["Animate Dead", "Impart Strength", "Disease Cloud"],
        "pzone" => &["Elemental: Earth"],
        "pcharm" => &["Charm"],
        "pfam" => &[],
        _ => &[],
    }
}

/// The level of the characters.
const LEVEL: u32 = 60;

pub fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    let me = format!("(SELECT id FROM {p}character_data WHERE name = '{name}')");
    let mut v = vec![format!(
        "UPDATE {p}character_data SET level = {LEVEL}, mana = 9999, endurance = 9999, cur_hp = 99999 WHERE name = '{name}'"
    )];
    for s in [4, 5, 13, 14, 18, 24] {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT {me}, {s}, 600"
        ));
    }
    let picks = PICKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    // the book and the gems, in the order of `spells_of` (then the extras the scenario asks for)
    let mut gem = 0;
    for key in spells_of(kind).iter().map(|s| s.to_string()) {
        let Some(id) = picks.get(&key) else { continue };
        for t in ["character_spells", "character_memmed_spells"] {
            v.push(format!(
                "REPLACE INTO {p}{t} (id, slot_id, spell_id) SELECT {me}, {gem}, {id}"
            ));
        }
        gem += 1;
    }
    // the reagents and focus items the pet spells ask for, a stack each in the general slots (23 up)
    for (i, item) in picks
        .iter()
        .filter(|(k, _)| k.starts_with("reagent"))
        .map(|(_, v)| *v)
        .enumerate()
    {
        v.push(format!(
            "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) SELECT {me}, {}, {item}, 100",
            23 + i
        ));
    }
    if kind == "pzone" {
        // the AA "Suspended Minion" (first rank 526, level 62)
        v.push(format!(
            "REPLACE INTO {p}character_alternate_abilities (id, aa_id, aa_value, charges) SELECT {me}, 526, 1, 0"
        ));
        v.push(format!(
            "UPDATE {p}character_data SET level = 62 WHERE name = '{name}'"
        ));
    }
    if kind == "pfam" {
        // the wizard's AA "Improved Familiar" (first rank 155) and a bridle that casts Summon Horse (clicked from the bag)
        v.push(format!(
            "REPLACE INTO {p}character_alternate_abilities (id, aa_id, aa_value, charges) SELECT {me}, 155, 1, 0"
        ));
        v.push(format!(
            "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) SELECT {me}, 27, {}, 1",
            pick("bridle")
        ));
    }
    v.extend(give::seed_sql(kind, p, &me));
    v
}

/// The scratch database's rows both stacks start from: the picks, and the NPCs.
pub async fn prepare(
    c: &mut mysql_async::Conn,
    short: &str,
    spec: &CharSpec,
    kind: &str,
) -> Result<(), String> {
    let (x, y, z, h): (f32, f32, f32, f32) = c
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("the start point")?;
    let class = spec.class;
    let mut picks: BTreeMap<String, u32> = BTreeMap::new();
    let mut reagents: Vec<u32> = vec![];
    for s in spells_of(kind) {
        let (id, comp): (u32, Vec<i64>) = c
            .query_first::<(u32, i64, i64, i64, i64, i64, i64), _>(format!(
                "SELECT id, components1, components2, NoexpendReagent1, NoexpendReagent2, 0, 0 FROM spells_new \
                 WHERE name = '{}' ORDER BY classes{class} BETWEEN 1 AND {LEVEL} DESC, id LIMIT 1",
                s.replace('\'', "''")
            ))
            .await
            .map_err(|e| e.to_string())?
            .map(|r| (r.0, vec![r.1, r.2, r.3, r.4]))
            .ok_or(format!("no spell {s} for class {class}"))?;
        picks.insert((*s).to_string(), id);
        for i in comp.into_iter().filter(|i| *i > 0) {
            if !reagents.contains(&(i as u32)) {
                reagents.push(i as u32);
            }
        }
    }
    if kind == "pcharm" {
        // the charm lasts two ticks (12 s), and no roll breaks it earlier (`Mob::PassCharismaCheck`'s
        // `Spells:CharmBreakCheckChance`)
        for q in [
            "UPDATE spells_new SET buffduration = 5, buffdurationformula = 5 WHERE id = 300",
            "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Spells:CharmBreakCheckChance', '0')",
        ] {
            c.query_drop(q).await.map_err(|e| format!("{q}: {e}"))?;
        }
    }
    if kind == "pbuff" {
        // the buff and the damage over time last two ticks (12 s): they wear off inside a window
        c.query_drop("UPDATE spells_new SET buffduration = 5, buffdurationformula = 5 WHERE name IN ('Impart Strength', 'Disease Cloud')")
            .await
            .map_err(|e| e.to_string())?;
    }
    for (i, r) in reagents.iter().enumerate() {
        picks.insert(format!("reagent{i:02}"), *r);
    }
    if kind == "pfam" {
        let id: u32 = c
            .query_first("SELECT MIN(id) FROM items WHERE clickeffect = 2864 AND clicktype = 1")
            .await
            .map_err(|e| e.to_string())?
            .flatten()
            .ok_or("a bridle")?;
        picks.insert("bridle".into(), id);
    }
    give::pick_items(c, kind, &mut picks).await?;
    eprintln!("diff_cpp {kind}: class {class}, picks {picks:?}");
    *PICKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = picks;

    // a zone with nothing in it but the scenario's own NPCs
    for q in [
        format!(
            "CREATE TEMPORARY TABLE t_sg SELECT * FROM spawngroup WHERE id = (SELECT MIN(spawngroupID) FROM spawn2 WHERE zone = '{short}' AND version = 0)"
        ),
        format!(
            "CREATE TEMPORARY TABLE t_sp SELECT * FROM spawn2 WHERE zone = '{short}' AND version = 0 LIMIT 1"
        ),
        format!("DELETE FROM spawn2 WHERE zone = '{short}'"),
    ] {
        c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    for (i, (name, dy, spell)) in npcs(kind).iter().enumerate() {
        let id = 99_990_001 + i as u32;
        let qs = [
            // a dummy that does not fight back (special ability 39) and lasts; the charm target has a level the spell reaches
            format!(
                "INSERT INTO npc_types (id, name, level, maxlevel, race, class, hp, gender, bodytype, mindmg, maxdmg, \
                 aggroradius, assistradius, npc_aggro, npc_faction_id, runspeed, AC, loottable_id, npc_spells_id, \
                 special_abilities, attack_delay, MR, CR, DR, FR, PR) \
                 VALUES ({id}, '{name}', 1, 1, 1, 1, 100000000, 0, 1, {}, {}, 1, 0, 0, 0, 0, 0, 0, 0, '{}', 20, 0, 0, 0, 0, 0)",
                if *spell { 1 } else { 0 },
                if *spell { 3 } else { 0 },
                if *spell { "" } else { "39,1" }
            ),
            format!("UPDATE t_sg SET id = {id}, name = 'pets{id}'"),
            "INSERT INTO spawngroup SELECT * FROM t_sg".to_string(),
            format!(
                "INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)"
            ),
            format!(
                "UPDATE t_sp SET id = {id}, spawngroupID = {id}, x = {x}, y = {}, z = {z}, heading = {h}, respawntime = 640000, variance = 0, pathgrid = 0",
                y + dy
            ),
            "INSERT INTO spawn2 SELECT * FROM t_sp".to_string(),
        ];
        for q in qs {
            c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
        }
    }
    Ok(())
}

/// The NPCs of a scenario: (name, y offset from the start point, hits back).
fn npcs(kind: &str) -> Vec<(&'static str, f32, bool)> {
    let mut v = vec![("Pdummy", 15.0, false), ("Pfar", 215.0, false)];
    if kind == "pcharm" {
        v.push(("Pcharmed", 25.0, true));
    }
    v
}

// ---------------------------------------------------------------------------------------------------------------------
// What the bot does
// ---------------------------------------------------------------------------------------------------------------------

pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<(), String> {
    let mut w = vec![];
    let before = bot.with_model(|m| m.spawns.keys().copied().collect());
    *BEFORE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = before;
    KEEP.store(true, Ordering::SeqCst);
    SECOND_ZONE.store(false, Ordering::SeqCst);
    let r = script(kind, bot, cap, &mut w, cfg_b, spec).await;
    KEEP.store(false, Ordering::SeqCst);
    keep(kind, rust, w);
    r
}

/// The ids a script works with: the dummy to fight, the one far away, the bot itself.
pub(crate) struct Ids {
    pub dummy: u32,
    pub far: u32,
    pub me: u32,
}

async fn script(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    w: &mut Vec<Window>,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<(), String> {
    let dummy = super::walk_to_npc(bot, "Pdummy", 10.0).await?;
    let far = bot
        .with_model(|m| m.spawn_by_name("Pfar").map(|s| s.info.id as u16))
        .ok_or("Pfar is not in the zone")?;
    let me = u32::from(bot.with_model(|m| m.me.id));
    let ids = Ids {
        dummy: u32::from(dummy),
        far: u32::from(far),
        me,
    };
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let _ = (cfg_b, spec);
    match kind {
        "pmage" | "pnec" | "pbst" | "penc" => summon::script(kind, bot, cap, w, &ids).await,
        "pcmd" => commands::script(bot, cap, w, &ids).await,
        "pgive" => give::script(bot, cap, w, &ids).await,
        "pbuff" => summon::buffs(bot, cap, w, &ids).await,
        "pzone" => zoning::script(bot, cap, w, &ids).await?,
        "pcharm" => charm::script(bot, cap, w, &ids).await,
        "pfam" => charm::familiar(bot, cap, w, &ids).await,
        _ => return Err(format!("unknown pet scenario {kind}")),
    }
    Ok(())
}

/// The rows a pet leaves in the database, one string per row: what is saved of the pet and its buffs.
/// (not the name, a random draw, and not the empty suspended-minion row upstream writes whenever a pet zones)
pub(crate) const PET_ROWS: &str =
    "SELECT pet, spell_id, hp, mana, size, taunting FROM {p}character_pet_info WHERE spell_id > 0";

pub(crate) async fn pet_rows() -> Vec<String> {
    let mut r = rows(PET_ROWS).await;
    r.extend(rows("SELECT slot, spell_id, caster_level, ticsremaining FROM {p}character_pet_buffs ORDER BY slot").await);
    r
}

// ---------------------------------------------------------------------------------------------------------------------
// The comparison
// ---------------------------------------------------------------------------------------------------------------------

/// The name the pet last had in the bot's model (clean, without its numbered suffix): a pet's name is a random draw.
static NAME: Mutex<String> = Mutex::new(String::new());

/// Take the pet's name out of a window's packets (spawn, chat lines, the buff list's title, "worn off" lines): the name is
/// replaced by "pet" wherever it is in a body, on both stacks alike.
/// The entity id the pet last had (a window that ends with the pet gone still has to know it), and whether the bot is in the
/// scenario's second zone, where other NPCs live and die by themselves.
static LAST_PET: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
static SECOND_ZONE: AtomicBool = AtomicBool::new(false);

/// The bot just came into the second zone: its NPCs are not the pet's (`pet_of` finds the pet by its saved name, which a
/// pet keeps through a zone line), and what the others do is not what is compared.
pub(crate) fn entered_second_zone(bot: &Bot) {
    let name = NAME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let others: Vec<u16> = bot.with_model(|m| {
        m.spawns
            .iter()
            .filter(|(_, s)| name.is_empty() || !s.info.name.starts_with(&name))
            .map(|(k, _)| *k)
            .collect()
    });
    *BEFORE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = others;
    SECOND_ZONE.store(true, Ordering::SeqCst);
}

pub fn scrub(bot: &Bot, t: &mut Vec<diff::Entry>) {
    // only while a pet scenario runs (the casting scenarios share `win`)
    if !keep_appearance() {
        return;
    }
    // PROC_PETTOOLOW (127), "Your pet's will is not sufficient to command its weapon.": said when a weapon's proc comes up
    // (a roll) for a pet too low for it
    t.retain(|e| {
        !(e.op == "OP_SimpleMessage" && e.body.get(..4) == Some(&127u32.to_le_bytes()[..]))
    });
    if let Some(p) = pet_of(bot) {
        LAST_PET.store(p, Ordering::SeqCst);
    }
    if SECOND_ZONE.load(Ordering::SeqCst) {
        let pet = LAST_PET.load(Ordering::SeqCst);
        t.retain(|e| match e.op.as_str() {
            "OP_Death" => false,
            "OP_DeleteSpawn" => e.body.get(..2) == Some(&pet.to_le_bytes()[..]),
            _ => true,
        });
    }
    let seen =
        pet_of(bot).and_then(|p| bot.with_model(|m| m.spawns.get(&p).map(|s| s.info.name.clone())));
    let mut name = NAME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(n) = seen {
        *name = n.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
    }
    if name.len() < 3 {
        return;
    }
    for pat in [name.clone(), name.replace('_', " ")] {
        // (the buff list is a fixed size packet: `normalize` blanks its title in place)
        for e in t.iter_mut().filter(|e| e.op != "OP_OnLevelMessage") {
            while let Some(at) = e.body.windows(pat.len()).position(|w| w == pat.as_bytes()) {
                e.body.splice(at..at + pat.len(), *b"pet");
            }
        }
    }
}

pub fn normalize(kind: &str, e: &mut diff::Entry) {
    if !owns(kind) || e.sent {
        return;
    }
    super::diff_cast::normalize(e);
    // the buff list's title ends with the pet's entity id ("Buffs on pet (8)": in the second zone of a scenario a zone
    // numbers its mobs in spawn order, which the random spawn picks change) and its text says how many seconds each buff
    // has left, counted from the NPC's own 6 second tick: a run of digits becomes one "0" in both fields (the 128 byte title,
    // and the 4096 byte text after its 4 byte count)
    // (the pet's name in the title, a random draw, becomes "pet" in place: the field is 128 bytes, the rest of the packet
    // keeps its places)
    if e.op == "OP_OnLevelMessage" && e.body.len() > 4232 && &e.body[4..13] == b"Buffs on " {
        let title = &e.body[4..132];
        let end = title.iter().position(|b| *b == 0).unwrap_or(title.len());
        if let Some(at) = title[..end].windows(2).position(|w| w == b" (") {
            let mut t = b"Buffs on pet".to_vec();
            t.extend(&title[at..end]);
            t.resize(128, 0);
            e.body[4..132].copy_from_slice(&t);
        }
    }
    if e.op == "OP_OnLevelMessage" && e.body.len() > 4232 {
        for (from, to) in [(4, 132), (136, 4232)] {
            let field = &mut e.body[from..to];
            let mut out: Vec<u8> = Vec::with_capacity(field.len());
            for &b in field.iter() {
                if b.is_ascii_digit() && out.last() == Some(&b'0') {
                    continue;
                }
                out.push(if b.is_ascii_digit() { b'0' } else { b });
            }
            out.resize(field.len(), 0);
            field.copy_from_slice(&out);
        }
    }
    if matches!(e.op.as_str(), "OP_DeleteSpawn" | "OP_PetBuffWindow")
        && kind == "pzone"
        && e.body.len() >= 2
    {
        e.body[..2].fill(0);
    }
}

pub fn masks(kind: &str) -> Vec<diff::Mask> {
    if !owns(kind) {
        return vec![];
    }
    let mut m = super::diff_cast::masks();
    m.extend(super::diff_melee::masks());
    if kind == "pfam" {
        m.push(diff::Mask {
            op: "OP_ZoneEntry",
            from: 196,
            len: 12,
            after_name: false,
            custom: None,
            why: "the mount spawns where the rider stands, and the packed position of the rider is a sliver apart on the two \
                  stacks (the bot's last step ends a hair differently); the pets that spawn beside their owner agree to the bit",
        });
    }
    m
}

/// Windows whose differences are understood: (kind, window, why). Anything else fails the test.
pub const KNOWN: &[(&str, &str, &str)] = &[
    (
        "pcmd",
        "stop",
        "timing: NPC::Process's 3 s assist timer (npc.cpp:773-778) gives the stopped pet the dummy it hates as its target again \
         (OP_PetHoTT), on both stacks (`pets_tick`); which of the windows `stop`, `stop on` and `stop off` it fires in is the \
         timer's phase on each stack",
    ),
    (
        "pcmd",
        "stop on",
        "timing: NPC::Process's 3 s assist timer (npc.cpp:773-778) gives the stopped pet the dummy it hates as its target again \
         (OP_PetHoTT), on both stacks (`pets_tick`); which of the windows `stop`, `stop on` and `stop off` it fires in is the \
         timer's phase on each stack",
    ),
    (
        "pcmd",
        "stop off",
        "timing: NPC::Process's 3 s assist timer (npc.cpp:773-778) gives the stopped pet the dummy it hates as its target again \
         (OP_PetHoTT), on both stacks (`pets_tick`); which of the windows `stop`, `stop on` and `stop off` it fires in is the \
         timer's phase on each stack",
    ),
    (
        "pcharm",
        "charm the NPC",
        "open: the two OP_RestState of the charmer (Client::IncrementAggroCount when the cast puts the charmer on the NPC's hate \
         list, DecrementAggroCount when the charm wipes it): the Rust zone derives a client's aggro count from the hate lists \
         once per NPC cycle (`sync_aggro`), so a hate entry that comes and goes inside one cycle tells the client nothing",
    ),
];

pub fn asserts(
    kind: &str,
    cpp_err: &Option<String>,
    rust_err: &Option<String>,
    rows: &[String],
    steps: (super::diff_casting::Steps, super::diff_casting::Steps),
) {
    asserts_with(kind, KNOWN, cpp_err, rust_err, rows, steps);
}
