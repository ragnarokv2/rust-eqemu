//! Casting mechanics and focus effects, C++ against Rust (`DIFF_CASTING.md`).
//!
//! Every scenario is a `kind` of the `diff_cpp` harness (`owns`), a script of named windows run by the same bot on the
//! C++ stack and on the Rust stack. A window is the zone packets the bot received while one thing happened (a
//! memorize, a refused cast, a click of an item, ...) plus the database rows it left (`notes`); `asserts` compares them
//! window by window (`WINRESULT` lines). The statistical scenarios (`stat.rs`) count rolls over many casts instead.
//! Nothing is random on purpose: the spells are picked from the database by their properties, the skills seeded at 200
//! and the NPCs are rows of the scenario's own.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use eq_bot::diff;
use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use mysql_async::prelude::Queryable;

mod items;
mod stat;

/// The scenarios (`diff_cpp.rs` has one test each) and the class each one plays.
pub const KINDS: &[(&str, u32)] = &[
    ("cmem", 2),
    ("crefuse", 2),
    ("cmana", 2),
    ("cclick", 2),
    ("cbard", 8),
    ("cfocus", 2),
    ("cfizzle", 8),
    ("cchannel", 2),
    ("cskill", 8),
];

pub fn owns(kind: &str) -> bool {
    KINDS.iter().any(|k| k.0 == kind)
}

pub fn class_of(kind: &str) -> u32 {
    KINDS.iter().find(|k| k.0 == kind).map_or(0, |k| k.1)
}

pub fn name(kind: &str) -> &'static str {
    KINDS.iter().find(|k| k.0 == kind).map_or("c?", |k| k.0)
}

/// The scratch database and the table prefix of the stack that is running ("" for C++).
static DB: Mutex<Option<(mysql_async::Pool, String)>> = Mutex::new(None);

pub fn set_db(db: &(mysql_async::Pool, String)) {
    *DB.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(db.clone());
}

fn db() -> (mysql_async::Pool, String) {
    DB.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .expect("diff_casting::set_db")
}

/// What one window of the script left on the wire and in the database.
#[derive(Clone, Debug, Default)]
pub struct Window {
    pub name: String,
    pub notes: Vec<String>,
    pub bots: Vec<Vec<diff::Entry>>,
}

static WINDOWS: Mutex<BTreeMap<(String, bool), Vec<Window>>> = Mutex::new(BTreeMap::new());

pub(crate) fn keep(kind: &str, rust: bool, w: Vec<Window>) {
    WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert((kind.into(), rust), w);
}

/// Spells and items the scenario picked from the database (by what they do, not by id): name -> id.
static PICKS: Mutex<BTreeMap<&'static str, u32>> = Mutex::new(BTreeMap::new());

fn pick(k: &str) -> u32 {
    *PICKS
        .lock()
        .unwrap()
        .get(k)
        .unwrap_or_else(|| panic!("diff_casting: nothing picked for {k}"))
}

/// The `npc_faction` row of the hitter of `cchannel` (primary faction 265, Heretics)
const HITTER_FACTION: u32 = 99_990_100;

/// The character's level in every scenario: spells of level 30 and below are in reach.
const LEVEL: u32 = 30;

/// The rows the character is seeded with before it enters the world.
pub fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    let me = format!("(SELECT id FROM {p}character_data WHERE name = '{name}')");
    let mut v = vec![format!(
        "UPDATE {p}character_data SET level = {LEVEL}, mana = {}, cur_hp = 99999 WHERE name = '{name}'",
        if kind == "cmana" { 10 } else { 9999 }
    )];
    // trained casting skills (and the five specializations at 0): the fizzle chance sits at its floor
    let skill = stat::skill_of(kind);
    // (4 abjuration, 5 alteration, 13 channeling, 14 conjuration, 18 divination, 24 evocation; 41 singing and the instruments)
    for s in [4, 5, 13, 14, 18, 24, 41, 12, 49, 54, 70] {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT {me}, {s}, {skill}"
        ));
    }
    let picks = PICKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    // the book (slot 0 up) and the gems: the first two picks memorised, the rest only scribed
    let book: &[&str] = if picks.contains_key("song1") {
        &["song1", "song2", "song3", "song4"]
    } else {
        &[
            "nuke", "heal", "selfbuff", "recast", "longcast", "cheap", "bigheal", "selfonly",
        ]
    };
    let memmed = if kind == "cmem" { 2 } else { book.len() };
    for (i, b) in book.iter().enumerate() {
        let Some(id) = picks.get(b) else { continue };
        v.push(format!(
            "REPLACE INTO {p}character_spells (id, slot_id, spell_id) SELECT {me}, {i}, {id}"
        ));
        if i < memmed {
            v.push(format!(
                "REPLACE INTO {p}character_memmed_spells (id, slot_id, spell_id) SELECT {me}, {i}, {id}"
            ));
        }
    }
    if kind == "cchannel" {
        v.push(format!(
            "REPLACE INTO {p}faction_values (char_id, faction_id, current_value, temp) SELECT {me}, 265, -1100, 0"
        ));
    }
    v.extend(items::seed_sql(kind, p, &me));
    v
}

/// A level `LEVEL` spell of the class with the properties `w` (the lowest id that fits).
async fn pick_spell(c: &mut mysql_async::Conn, class: u32, w: &str) -> Result<u32, String> {
    let q = format!(
        "SELECT id FROM spells_new WHERE classes{class} BETWEEN 1 AND {LEVEL} AND {w} ORDER BY id LIMIT 1"
    );
    c.query_first::<u32, _>(&q)
        .await
        .map_err(|e| format!("{q}: {e}"))?
        .ok_or(format!("no spell for {q}"))
}

/// The NPCs and the picks of the scenario, in the scratch database both stacks start from.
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
    // the spells: one of each kind a window needs
    let mut picks: BTreeMap<&'static str, u32> = BTreeMap::new();
    if class != 8 {
        for (k, w) in [
            // single target nuke, a short cast, the stock global recast
            (
                "nuke",
                "targettype = 5 AND goodEffect = 0 AND mana > 0 AND cast_time BETWEEN 1000 AND 3000 AND recast_time <= 3000",
            ),
            (
                "heal",
                "targettype = 5 AND goodEffect = 1 AND mana > 0 AND cast_time BETWEEN 1000 AND 3000 AND recast_time <= 3000 AND effectid1 = 0",
            ),
            (
                "selfonly",
                "targettype = 6 AND goodEffect = 1 AND mana > 0 AND cast_time BETWEEN 500 AND 3000 AND recast_time <= 3000",
            ),
            (
                "selfbuff",
                "targettype = 5 AND goodEffect = 1 AND mana > 0 AND cast_time BETWEEN 500 AND 3000 AND recast_time <= 3000 AND buffduration > 0",
            ),
            (
                "recast",
                "targettype = 6 AND mana > 0 AND cast_time <= 3000 AND recast_time >= 12000",
            ),
            (
                "longcast",
                "targettype IN (5, 6) AND mana > 0 AND cast_time >= 5000 AND recast_time <= 3000",
            ),
            (
                "cheap",
                "targettype = 5 AND goodEffect = 0 AND mana BETWEEN 1 AND 9 AND cast_time <= 2000",
            ),
            (
                "bigheal",
                "targettype = 5 AND goodEffect = 1 AND mana >= 50 AND cast_time <= 3500 AND recast_time <= 3000 AND effectid1 = 0",
            ),
        ] {
            picks.insert(k, pick_spell(c, class, w).await?);
        }
        // a spell of the class above the level, and one in range that the book does not hold
        let above: u32 = c
            .query_first(format!(
                "SELECT id FROM spells_new WHERE classes{class} BETWEEN {} AND 60 ORDER BY id LIMIT 1",
                LEVEL + 10
            ))
            .await
            .map_err(|e| e.to_string())?
            .ok_or("a spell above the level")?;
        picks.insert("above", above);
        let known: Vec<u32> = picks.values().copied().collect();
        let unscribed: u32 = c
            .query_first(format!(
                "SELECT s.id FROM spells_new s JOIN items i ON i.scrolleffect = s.id AND i.itemclass = 0 \
                 WHERE s.classes{class} BETWEEN 1 AND {LEVEL} AND s.id NOT IN ({}) ORDER BY s.id DESC LIMIT 1",
                known.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
            ))
            .await
            .map_err(|e| e.to_string())?
            .ok_or("a spell with a scroll")?;
        picks.insert("unscribed", unscribed);
        let scroll: u32 = c
            .query_first(format!(
                "SELECT MIN(id) FROM items WHERE scrolleffect = {unscribed} AND itemclass = 0"
            ))
            .await
            .map_err(|e| e.to_string())?
            .ok_or("a scroll")?;
        picks.insert("scroll", scroll);
    }
    items::pick_all(c, kind, class, &mut picks).await?;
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
    for (i, (name, dy, hits)) in npcs(kind).iter().enumerate() {
        let id = 99_990_001 + i as u32;
        let qs = [
            // a dummy that does not fight back (special ability 39) and lasts; a hitter swings every 2 s at whoever is near
            format!(
                "INSERT INTO npc_types (id, name, level, maxlevel, race, class, hp, gender, bodytype, mindmg, maxdmg, \
                 aggroradius, assistradius, npc_aggro, npc_faction_id, runspeed, AC, loottable_id, npc_spells_id, \
                 special_abilities, attack_delay, MR, CR, DR, FR, PR) \
                 VALUES ({id}, '{name}', {}, {}, 1, 1, 100000000, 0, 1, {}, {}, {}, 0, {}, {}, 0, 0, 0, 0, '{}', 20, 0, 0, 0, 0, 0)",
                if *hits { 30 } else { 1 },
                if *hits { 30 } else { 1 },
                if *hits { 3 } else { 0 },
                if *hits { 3 } else { 0 },
                if *hits { 60 } else { 1 },
                u8::from(*hits),
                if *hits { HITTER_FACTION } else { 0 },
                if *hits { "" } else { "39,1" }
            ),
            // the hitter's faction is one the seeded characters scowl at (`seed_sql`), so it attacks them
            format!(
                "REPLACE INTO npc_faction (id, name, primaryfaction, ignore_primary_assist) VALUES ({HITTER_FACTION}, 'chitter', 265, 0)"
            ),
            format!("UPDATE t_sg SET id = {id}, name = 'ccast{id}'"),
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

/// The NPCs of a scenario: (name, y offset from the start point, hits the player).
fn npcs(kind: &str) -> Vec<(&'static str, f32, bool)> {
    let mut v = vec![("Cdummy", 15.0, false), ("Cfar", 215.0, false)];
    if kind == "cchannel" {
        v.push(("Chitter", 2.0, true));
    }
    v
}

// ---------------------------------------------------------------------------------------------------------------------
// What the bots do
// ---------------------------------------------------------------------------------------------------------------------

/// The packets a window keeps: what the zone sent to the bot, without the ones whose timing is the point.
const NOISE: &[&str] = &[
    "OP_ClientUpdate",
    "OP_SpawnAppearance",
    "OP_TimeOfDay",
    "OP_Weather",
    "OP_ZoneEntry",
    "OP_MobHealth",
    "OP_Animation",
    "OP_Stamina",
    "OP_AggroMeterTargetInfo",
    "OP_AggroMeterUpdate",
    "OP_MobManaUpdate",
    "OP_MobEnduranceUpdate",
    // the regeneration tick (every 6 s): timing
    "OP_ManaUpdate",
    "OP_EnduranceUpdate",
    "OP_HPUpdate",
    "OP_XTargetResponse",
    "OP_TargetHoTT",
    "OP_PlayerStateAdd",
    "OP_PlayerStateRemove",
    // a skill-up of the cast is a roll (the `cskill` scenario counts them)
    "OP_SkillUpdate",
];

fn zone_rx(t: &[diff::Entry]) -> Vec<diff::Entry> {
    t.iter()
        .filter(|e| {
            e.link == "zone"
                && !e.sent
                && (!NOISE.contains(&e.op.as_str())
                    // (a pet scenario also keeps the spawn packet of a pet, `OP_ZoneEntry` to a client in the zone)
                    || (matches!(e.op.as_str(), "OP_SpawnAppearance" | "OP_ZoneEntry")
                        && super::diff_pets::keep_appearance()))
        })
        // OP_ManaChange with `keepcasting` 1 is Client::CheckManaEndUpdate's report, made by the 2 s mana timer when the
        // mana or endurance moved: which window it falls in is the timer's phase (the ones that end a cast, `keepcasting`
        // 0, are compared)
        .filter(|e| !(e.op == "OP_ManaChange" && e.body.get(12) == Some(&1)))
        // OP_Buff with `bufffade` 2 is the duration update of the 6 s buff tic (Mob::SendBuffDurationPacket): the tic's phase
        .filter(|e| !(e.op == "OP_Buff" && e.body.len() == 100 && u32_at(&e.body, 96) == 2))
        // the logging system's GMSay line of the combat record: the log settings of the server, no behaviour
        .filter(|e| {
            !(e.op == "OP_SpecialMesg"
                && String::from_utf8_lossy(&e.body).contains("[CombatRecord]"))
        })
        .cloned()
        .collect()
}

/// The rows a query gives, one string per row (the database as the scenario sees it so far).
pub(crate) async fn rows(sql: &str) -> Vec<String> {
    let (pool, p) = db();
    let mut c = pool.get_conn().await.expect("diff_casting: a connection");
    let q = sql.replace("{p}", &p);
    let rows: Vec<mysql_async::Row> = c.query(&q).await.unwrap_or_else(|e| panic!("{q}: {e}"));
    rows.iter()
        .map(|r| {
            (0..r.len())
                .map(|i| match r.as_ref(i) {
                    Some(mysql_async::Value::NULL) | None => "NULL".to_string(),
                    Some(v) => v.as_sql(true).trim_matches('\'').to_string(),
                })
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect()
}

pub(crate) fn mark(cap: &Capture) -> usize {
    cap.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .len()
}

pub(crate) fn since(cap: &Capture, from: usize) -> Vec<diff::Entry> {
    let to = mark(cap);
    zone_rx(&diff::trace(
        &cap.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)[from..to],
    ))
}

pub(crate) fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4)
        .map(|x| u32::from_le_bytes(x.try_into().unwrap()))
        .unwrap_or(0)
}

/// A line of the client's `eqstr_us.txt` that says "your spell fizzles": `SPELL_FIZZLE`.
const SPELL_FIZZLE: u32 = 173;
/// `MISS_NOTE` (zone/string_ids.h:71): a song that fizzles
const MISS_NOTE: u32 = 180;

/// Did the cast of this window fizzle (the one roll the script cannot control)?
pub(crate) fn fizzled(t: &[diff::Entry]) -> bool {
    t.iter().any(|e| {
        e.op == "OP_SimpleMessage" && matches!(u32_at(&e.body, 0), SPELL_FIZZLE | MISS_NOTE)
    })
}

/// One thing the bot does inside a window.
#[derive(Clone, Copy, Debug)]
pub enum Act {
    /// OP_PetCommands: command, target (`diff_pets`)
    Pet(u32, u32),
    /// activate an AA: rank id, target
    Aa(u32, u32),
    /// cast a spell on the pet: spell, gem
    CastPet(u32, u32),
    /// a function of the bot (a step that needs what the model says now)
    Fn(fn(&Bot)),
    /// target the pet (the NPC that was not in the zone when the script began)
    TargetPet,
    /// OP_CastSpell: spell, target spawn id, gem
    Cast(u32, u32, u32),
    /// OP_ItemVerifyRequest (the click of an item): target, the item's slot
    Click(u32, i16),
    /// OP_MemorizeSpell: slot, spell, 0 scribe / 1 memorize / 2 forget
    Mem(u32, u32, u32),
    /// target a spawn
    Target(u16),
    /// walk by (dx, dy) from where the bot stands
    Walk(f32, f32),
    /// move an item of the possession slots (from, to)
    Move(u32, u32),
    /// sit down or stand up (`OP_SpawnAppearance`, `AT_Anim` 110 / 100)
    Sit(bool),
    Wait(u64),
}

pub(crate) async fn act(bot: &mut Bot, a: Act) {
    use eq_rof2::ops::OP_MemorizeSpell;
    match a {
        Act::Cast(s, t, g) => bot.cast_spell(s, t, g),
        Act::Click(t, slot) => {
            // a RoF2 client clicks an item with OP_ItemVerifyRequest: InventorySlot_Struct (type 0, slot), target
            let mut b = Vec::with_capacity(16);
            for v in [0i16, 0, slot, -1, -1, -1] {
                b.extend(v.to_le_bytes());
            }
            b.extend(t.to_le_bytes());
            bot.send_raw(eq_rof2::ops::OP_ItemVerifyRequest, b);
        }
        Act::Mem(slot, s, how) => {
            let mut b = vec![];
            for v in [slot, s, how, 0] {
                b.extend(v.to_le_bytes());
            }
            bot.send_raw(OP_MemorizeSpell, b);
        }
        Act::Pet(c, t) => bot.pet_command(c, t),
        Act::CastPet(s, g) => {
            if let Some(p) = super::diff_pets::pet_of(bot) {
                bot.cast_spell(s, u32::from(p), g)
            }
        }
        Act::Aa(r, t) => bot.aa_activate(r, t),
        Act::Fn(f) => f(bot),
        Act::TargetPet => {
            if let Some(p) = super::diff_pets::pet_of(bot) {
                bot.target_id(p)
            }
        }
        Act::Target(id) => bot.target_id(id),
        Act::Walk(dx, dy) => {
            let (x, y, z) = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
            let _ = bot
                .move_to_and_wait(x + dx, y + dy, z, Duration::from_secs(8))
                .await;
        }
        Act::Move(from, to) => bot.move_item_slot(from, to, 0),
        Act::Sit(down) => {
            let me = bot.with_model(|m| m.me.id);
            let mut b = me.to_le_bytes().to_vec();
            b.extend(14u16.to_le_bytes());
            b.extend((if down { 110u32 } else { 100 }).to_le_bytes());
            bot.send_raw(eq_rof2::ops::OP_SpawnAppearance, b);
        }
        Act::Wait(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
    }
}

/// Run `acts` as one window; a window that holds a fizzle (a roll) is run again, up to three more times.
pub(crate) async fn win(
    bot: &mut Bot,
    cap: &Capture,
    w: &mut Vec<Window>,
    name: &str,
    note: &str,
    acts: &[Act],
) {
    for _ in 0..4 {
        let from = mark(cap);
        for a in acts {
            act(bot, *a).await;
        }
        let mut t = since(cap, from);
        super::diff_pets::scrub(bot, &mut t);
        if fizzled(&t) {
            continue;
        }
        let notes = if note.is_empty() {
            vec![]
        } else {
            rows(note).await
        };
        w.push(Window {
            name: name.into(),
            notes,
            bots: vec![t],
        });
        return;
    }
    let notes = vec!["four fizzles in a row".to_string()];
    w.push(Window {
        name: name.into(),
        notes,
        bots: vec![vec![]],
    });
}

const SPELL_ROWS: &str = "SELECT slot_id, spell_id FROM {p}character_spells ORDER BY slot_id";
const MEM_ROWS: &str = "SELECT slot_id, spell_id FROM {p}character_memmed_spells ORDER BY slot_id";

pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<(), String> {
    let mut w = vec![];
    let r = script(kind, bot, cap, &mut w, cfg_b, spec).await;
    keep(kind, rust, w);
    r
}

async fn script(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    w: &mut Vec<Window>,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<(), String> {
    let dummy = super::walk_to_npc(bot, "Cdummy", 10.0).await?;
    let far = bot
        .with_model(|m| m.spawn_by_name("Cfar").map(|s| s.info.id as u16))
        .ok_or("Cfar is not in the zone")?;
    let me = u32::from(bot.with_model(|m| m.me.id));
    let (d, f) = (u32::from(dummy), u32::from(far));
    tokio::time::sleep(Duration::from_secs(1)).await;
    match kind {
        "cmem" => mem(bot, cap, w, me).await,
        "crefuse" => refuse(bot, cap, w, d, f, me).await,
        "cmana" => mana(bot, cap, w, d).await,
        "cclick" | "cfocus" | "cbard" => items::script(kind, bot, cap, w, (d, f, me)).await,
        _ => return stat::script(kind, bot, cap, w, cfg_b, spec, d).await,
    }
    Ok(())
}

/// Scribe and memorize: what the zone answers, and the book and gem rows it saves.
async fn mem(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>, me: u32) {
    let (selfbuff, recast, heal, nuke) =
        (pick("selfbuff"), pick("recast"), pick("heal"), pick("nuke"));
    let (above, unscribed, scroll) = (pick("above"), pick("unscribed"), pick("scroll"));
    let _ = scroll;
    let both = format!("{SPELL_ROWS};{MEM_ROWS}");
    let _ = both;
    for (name, acts) in [
        (
            "memorize a spell of the book into a free gem",
            vec![Act::Mem(3, selfbuff, 1), Act::Wait(700)],
        ),
        (
            "memorize the same spell into a second gem",
            vec![Act::Mem(4, selfbuff, 1), Act::Wait(700)],
        ),
        (
            "memorize another spell over a taken gem",
            vec![Act::Mem(3, recast, 1), Act::Wait(700)],
        ),
        (
            "forget a gem",
            vec![Act::Mem(4, selfbuff, 2), Act::Wait(700)],
        ),
        (
            "forget an empty gem",
            vec![Act::Mem(6, heal, 2), Act::Wait(700)],
        ),
        (
            "memorize a spell the book does not hold",
            vec![Act::Mem(5, unscribed, 1), Act::Wait(700)],
        ),
        (
            "memorize a spell above the level",
            vec![Act::Mem(5, above, 1), Act::Wait(700)],
        ),
        (
            "memorize into gem 12",
            vec![Act::Mem(12, nuke, 1), Act::Wait(700)],
        ),
        (
            "memorize into gem 20",
            vec![Act::Mem(20, nuke, 1), Act::Wait(700)],
        ),
        (
            "a spell id that does not exist",
            vec![Act::Mem(5, 99_999_999, 1), Act::Wait(700)],
        ),
    ] {
        win(bot, cap, w, name, "", &acts).await;
        // the rows each step leaves: book and gems
        let notes = [rows(SPELL_ROWS).await, rows(MEM_ROWS).await].concat();
        if let Some(last) = w.last_mut() {
            last.notes = notes;
        }
    }
    // the scroll of `unscribed` has been on the cursor since the character entered: wrong spell, the right one, then none
    super::nap().await;
    for (name, acts) in [
        (
            "scribe with a scroll of another spell",
            vec![Act::Mem(10, nuke, 0), Act::Wait(700)],
        ),
        (
            "scribe the scroll",
            vec![Act::Mem(10, unscribed, 0), Act::Wait(1000)],
        ),
        (
            "memorize the scribed spell",
            vec![Act::Mem(5, unscribed, 1), Act::Wait(700)],
        ),
        (
            "scribe with nothing on the cursor",
            vec![Act::Mem(11, unscribed, 0), Act::Wait(700)],
        ),
        (
            "cast a spell memorized into gem 3",
            vec![Act::Cast(recast, me, 3), Act::Wait(4500)],
        ),
        (
            "cast from a gem that was forgotten",
            vec![Act::Cast(selfbuff, me, 4), Act::Wait(1500)],
        ),
    ] {
        win(bot, cap, w, name, "", &acts).await;
        let notes = [rows(SPELL_ROWS).await, rows(MEM_ROWS).await].concat();
        if let Some(last) = w.last_mut() {
            last.notes = notes;
        }
    }
}

/// Casts that are refused or cut short, one window each.
async fn refuse(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>, d: u32, f: u32, me: u32) {
    let (nuke, heal, selfonly, recast, longcast) = (
        pick("nuke"),
        pick("heal"),
        pick("selfonly"),
        pick("recast"),
        pick("longcast"),
    );
    // gems: 0 nuke, 1 heal, 2 selfbuff, 3 recast, 4 longcast
    let t = Act::Target(d as u16);
    let s = |n: &'static str, a: Vec<Act>| (n, a);
    for (name, acts) in [
        s(
            "a nuke on the target",
            vec![t, Act::Wait(300), Act::Cast(nuke, d, 0), Act::Wait(4500)],
        ),
        s(
            "a heal on an NPC",
            vec![Act::Cast(heal, d, 1), Act::Wait(4500)],
        ),
        s(
            "a nuke with no target",
            vec![Act::Cast(nuke, 0, 0), Act::Wait(3500)],
        ),
        s(
            "a nuke on oneself",
            vec![Act::Cast(nuke, me, 0), Act::Wait(3500)],
        ),
        s(
            "a nuke out of range",
            vec![
                Act::Target(f as u16),
                Act::Wait(300),
                Act::Cast(nuke, f, 0),
                Act::Wait(3500),
                t,
            ],
        ),
        s("an empty gem", vec![Act::Cast(nuke, d, 9), Act::Wait(1500)]),
        s(
            "a gem that holds another spell",
            vec![Act::Cast(heal, d, 0), Act::Wait(1500)],
        ),
        s(
            "a self spell aimed at the dummy",
            vec![Act::Cast(selfonly, d, 7), Act::Wait(4500)],
        ),
        s(
            "a spell with a recast time",
            vec![Act::Cast(recast, me, 3), Act::Wait(4500)],
        ),
        s(
            "the same spell again at once",
            vec![Act::Cast(recast, me, 3), Act::Wait(2500)],
        ),
        s(
            "a cast while casting",
            vec![
                Act::Cast(longcast, d, 4),
                Act::Wait(800),
                Act::Cast(nuke, d, 0),
                Act::Wait(7500),
            ],
        ),
        s(
            "a cast that moving interrupts",
            vec![
                Act::Cast(longcast, d, 4),
                Act::Wait(1000),
                Act::Walk(0.0, -6.0),
                Act::Wait(7000),
            ],
        ),
        s("walk back", vec![Act::Walk(0.0, 6.0), Act::Wait(500)]),
        s("sit down", vec![Act::Sit(true), Act::Wait(1000)]),
        s(
            "a nuke while sitting",
            vec![Act::Cast(nuke, d, 0), Act::Wait(4000)],
        ),
        s("stand up", vec![Act::Sit(false), Act::Wait(1000)]),
        s(
            "sit down in the middle of a cast",
            vec![
                Act::Cast(longcast, d, 4),
                Act::Wait(1000),
                Act::Sit(true),
                Act::Wait(6500),
                Act::Sit(false),
                Act::Wait(500),
            ],
        ),
        s(
            "the gem right after the interrupt",
            vec![Act::Cast(nuke, d, 0), Act::Wait(4000)],
        ),
    ] {
        win(bot, cap, w, name, "", &acts).await;
    }
}

/// Mana: too little for a spell, exactly enough, and the cost taken.
async fn mana(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>, d: u32) {
    let (nuke, cheap, bigheal) = (pick("nuke"), pick("cheap"), pick("bigheal"));
    let mem_rows = "SELECT mana FROM {p}character_data";
    for (name, acts) in [
        (
            "a spell that costs more than the mana",
            vec![Act::Cast(bigheal, d, 6), Act::Wait(1500)],
        ),
        (
            "a cheap nuke",
            vec![Act::Cast(cheap, d, 5), Act::Wait(3500)],
        ),
        (
            "a nuke for the rest",
            vec![Act::Cast(nuke, d, 0), Act::Wait(3500)],
        ),
        (
            "a nuke with no mana left",
            vec![Act::Cast(nuke, d, 0), Act::Wait(1500)],
        ),
    ] {
        win(bot, cap, w, name, mem_rows, &acts).await;
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The comparison
// ---------------------------------------------------------------------------------------------------------------------

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().take(120).map(|x| format!("{x:02x}")).collect()
}

/// One line a person can read per packet.
fn describe(e: &diff::Entry) -> String {
    let b = &e.body;
    match e.op.as_str() {
        "OP_SimpleMessage" => format!(
            "OP_SimpleMessage(id {} type {})",
            u32_at(b, 0),
            u32_at(b, 4)
        ),
        "OP_FormattedMessage" => format!(
            "OP_FormattedMessage(id {} type {} {:?})",
            u32_at(b, 4),
            u32_at(b, 8),
            String::from_utf8_lossy(b.get(12..).unwrap_or_default()).replace('\0', "|")
        ),
        // BeginCast_Struct: spell (u32), caster (u16), cast time in ms (u32, packed)
        "OP_BeginCast" => format!(
            "OP_BeginCast(spell {} caster {} time {})",
            u32_at(b, 0),
            u16::from_le_bytes([b[4], b[5]]),
            u32_at(b, 6)
        ),
        "OP_InterruptCast" => format!(
            "OP_InterruptCast(msg {} {:?})",
            u32_at(b, 4),
            String::from_utf8_lossy(b.get(8..).unwrap_or_default()).replace('\0', "|")
        ),
        "OP_SpecialMesg" | "OP_ChannelMessage" => {
            let t: String = b
                .iter()
                .map(|&c| {
                    if (32..127).contains(&c) {
                        c as char
                    } else {
                        '|'
                    }
                })
                .collect();
            format!(
                "{}({})",
                e.op,
                t.split('|')
                    .filter(|p| p.len() > 1)
                    .collect::<Vec<_>>()
                    .join("|")
            )
        }
        op => format!("{op}({}: {})", b.len(), hex(b)),
    }
}

pub(crate) fn show(t: &[diff::Entry]) -> String {
    t.iter().map(describe).collect::<Vec<_>>().join(" ; ")
}

/// The ops that differ between two windows, one line each (empty: they agree).
pub(crate) fn compare(kind: &str, a: &[diff::Entry], b: &[diff::Entry]) -> Vec<String> {
    // OP_ItemRecastDelay carries the seconds left of a timer that runs while the bot waits: one second apart is the
    // moment the packet was made, not behaviour
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    for e in a.iter_mut().chain(b.iter_mut()) {
        super::diff_pets::normalize(kind, e);
    }
    for (x, y) in a
        .iter_mut()
        .filter(|e| e.op == "OP_ItemRecastDelay")
        .zip(b.iter_mut().filter(|e| e.op == "OP_ItemRecastDelay"))
    {
        let (p, q) = (u32_at(&x.body, 0), u32_at(&y.body, 0));
        if p.abs_diff(q) <= 1 && x.body.len() >= 4 && y.body.len() >= 4 {
            y.body[..4].copy_from_slice(&x.body[..4]);
        }
    }
    // the item's recast timestamp (a unix time at byte 56 of the serialized item after the 4 byte packet type) is
    // the wall clock of the run, and the two stacks run one after the other
    for e in a.iter_mut().chain(b.iter_mut()) {
        if e.op == "OP_ItemPacket" && e.body.len() >= 60 {
            e.body[56..60].fill(0);
        }
    }
    // a focus of damage or healing is a roll between its two values: the packets of the hit are counted, and the
    // damage message loses its number
    if kind == "cfocus" {
        for e in a.iter_mut().chain(b.iter_mut()) {
            match e.op.as_str() {
                "OP_Damage" => e.body.clear(),
                "OP_FormattedMessage" if u32_at(&e.body, 4) == 9073 => e.body.truncate(12),
                _ => {}
            }
        }
    }
    // a pet's swings per window are its attack timer's phase: that it swung is compared
    if super::diff_pets::owns(kind) {
        for t in [&mut a, &mut b] {
            let mut seen = false;
            t.retain(|e| e.op != "OP_Damage" || !std::mem::replace(&mut seen, true));
        }
    }
    let (a, b) = (&a[..], &b[..]);
    let mut masks = super::masks();
    masks.extend(super::diff_pets::masks(kind));
    let rep = diff::compare(a, b, &masks, &[]);
    let mut out = vec![];
    for (k, d) in &rep.ops {
        if d.count_a != d.count_b {
            out.push(format!("{k}: C++ {} Rust {}", d.count_a, d.count_b));
        }
        for (n, off, la, lb, ha, hb) in d.unexplained.iter().take(2) {
            out.push(format!(
                "{k} #{n} at {off:?} len {la}/{lb} C++ {ha} Rust {hb}"
            ));
        }
    }
    out
}

/// A further character on its own account (`botuser{i + 1}`, the name plus a letter), seeded with `sql` (`{p}` = the
/// stack's table prefix, `{name}` = its name) before it enters the world.
pub(crate) async fn second_character(
    cfg: Config,
    spec: &CharSpec,
    i: u32,
    sql: &[String],
) -> Result<(Bot, String, Capture), String> {
    let cap = Capture::default();
    let mut cfg = cfg;
    cfg.capture = Some(cap.clone());
    let mut spec = spec.clone();
    spec.name = format!("{}{}", spec.name, b"bcdegh"[(i as usize - 1) % 6] as char);
    let mut b = Bot::connect(cfg)
        .await
        .map_err(|e| format!("connect: {e}"))?;
    b.login(&format!("botuser{}", i + 1), "botpass")
        .await
        .map_err(|e| format!("login: {e}"))?;
    b.create_character(&spec)
        .await
        .map_err(|e| format!("create: {e}"))?;
    let (pool, p) = db();
    let mut c = pool.get_conn().await.map_err(|e| format!("db: {e}"))?;
    for q in sql {
        let q = q.replace("{p}", &p).replace("{name}", &spec.name);
        c.query_drop(&q)
            .await
            .map_err(|e| format!("seed {q}: {e}"))?;
    }
    b.enter_world(&spec.name)
        .await
        .map_err(|e| format!("enter: {e}"))?;
    b.wait_until(
        |m| m.spawns.values().any(|s| s.info.is_npc),
        Duration::from_secs(15),
    )
    .await
    .map_err(|e| format!("npcs: {e}"))?;
    tokio::time::sleep(Duration::from_secs(1)).await;
    Ok((b, spec.name, cap))
}

pub(crate) type Steps<'a> = &'a [(&'static str, Option<String>)];

/// Windows whose differences are understood: (kind, window, why). Anything else fails the test.
const KNOWN: &[(&str, &str, &str)] = &[(
    "cfocus",
    "[\"nuke\"] with the focus 132 mana, detrimental",
    "open, order only: SpellFinished spends the mana (GetActSpellCost, and the \"feels alive\" line of a mana focus) after \
     SpellOnTarget, so upstream sends that line after the damage message; the Rust zone asks every focus as the cast \
     finishes and sends it before. Both lines arrive, with the same text",
)];

/// The table of `WINRESULT` lines and the failure when a window or a database row differs.
pub fn asserts(
    kind: &str,
    cpp_err: &Option<String>,
    rust_err: &Option<String>,
    rows: &[String],
    steps: (Steps, Steps),
) {
    asserts_with(kind, KNOWN, cpp_err, rust_err, rows, steps)
}

/// `asserts` with the known differences of the module that owns `kind`.
pub(crate) fn asserts_with(
    kind: &str,
    known: &[(&str, &str, &str)],
    cpp_err: &Option<String>,
    rust_err: &Option<String>,
    rows: &[String],
    steps: (Steps, Steps),
) {
    for (side, s) in [("C++", steps.0), ("Rust", steps.1)] {
        let failed: Vec<_> = s.iter().filter(|(_, e)| e.is_some()).collect();
        if !failed.is_empty() {
            eprintln!("STEPFAIL {kind} {side}: {failed:?}");
        }
    }
    // a scenario that failed still gets its windows compared and printed (the failure is asserted at the end)
    let scenario_failed = cpp_err.is_some() || rust_err.is_some();
    if scenario_failed {
        eprintln!("SCENARIOFAIL {kind}: C++ {cpp_err:?} Rust {rust_err:?}");
    }
    let all = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cpp = all
        .get(&(kind.to_string(), false))
        .cloned()
        .unwrap_or_default();
    let rust = all
        .get(&(kind.to_string(), true))
        .cloned()
        .unwrap_or_default();
    assert!(
        !scenario_failed || !cpp.is_empty() || !rust.is_empty(),
        "{kind}: the scenario failed before its first window: C++ {cpp_err:?} Rust {rust_err:?}"
    );
    assert!(
        scenario_failed || !cpp.is_empty(),
        "{kind}: the C++ run left no windows"
    );
    assert!(
        scenario_failed || cpp.len() == rust.len(),
        "{kind}: the windows differ in number ({} and {})",
        cpp.len(),
        rust.len()
    );
    if matches!(kind, "cfizzle" | "cskill" | "cchannel") {
        eprintln!(
            "STATRAW {kind} C++ {:?} Rust {:?}",
            cpp[0].notes, rust[0].notes
        );
        let (lines, bad) = stat::judge(kind, &cpp[0], &rust[0]);
        for l in &lines {
            eprintln!("{l}");
        }
        assert!(
            bad.is_empty(),
            "{kind}: rates that differ:\n{}",
            bad.join("\n")
        );
        return;
    }
    let mut failed = vec![];
    let (mut same, mut diffs) = (0, 0);
    for (a, b) in cpp.iter().zip(&rust) {
        let mut d = vec![];
        for (n, (ta, tb)) in a.bots.iter().zip(&b.bots).enumerate() {
            d.extend(
                compare(kind, ta, tb)
                    .into_iter()
                    .map(|x| format!("bot {n}: {x}")),
            );
        }
        if a.notes != b.notes {
            d.push(format!(
                "database notes: C++ {:?} Rust {:?}",
                a.notes, b.notes
            ));
        }
        eprintln!(
            "WINRESULT {kind} {:?} {} C++ {} | Rust {} | {}",
            a.name,
            if d.is_empty() { "SAME" } else { "DIFF" },
            a.bots
                .iter()
                .map(|t| show(t))
                .collect::<Vec<_>>()
                .join(" || "),
            b.bots
                .iter()
                .map(|t| show(t))
                .collect::<Vec<_>>()
                .join(" || "),
            d.join(" | ")
        );
        if !d.is_empty() {
            // the packets of the ops that differ, both sides, as hex: the reading aid of a DIFF line
            let ops: std::collections::BTreeSet<&str> = d
                .iter()
                .filter_map(|x| x.split(' ').find(|p| p.starts_with("OP_")))
                .map(|o| o.trim_end_matches(':'))
                .collect();
            for (n, (ta, tb)) in a.bots.iter().zip(&b.bots).enumerate() {
                for (side, t) in [("C++", ta), ("Rust", tb)] {
                    for e in t.iter().filter(|e| ops.contains(e.op.as_str())) {
                        eprintln!(
                            "WINHEX {kind} {:?} bot {n} {side} {} {}",
                            a.name,
                            e.op,
                            hex(&e.body)
                        );
                    }
                }
            }
        }
        if d.is_empty() {
            same += 1;
        } else {
            diffs += 1;
            if !known.iter().any(|(k, n, _)| *k == kind && *n == a.name) {
                failed.push(format!("{}: {}", a.name, d.join(" | ")));
            }
        }
    }
    eprintln!("WINSUM {kind}: {same} SAME, {diffs} DIFF");
    let db: Vec<&String> = rows
        .iter()
        .filter(|r| !(r.starts_with("character_skills[") && r.contains("].value:")))
        .filter(|r| {
            !super::KNOWN_DB_DIFFS
                .iter()
                .any(|(col, _)| r.starts_with(&format!("{col}:")))
        })
        // the saved mana and hit points follow the regeneration tics of a run
        .filter(|r| !r.starts_with("character_data[0].mana:"))
        .collect();
    for r in rows {
        eprintln!("DBDIFF {kind}: {r}");
    }
    assert!(
        !scenario_failed,
        "{kind}: the scenario failed: C++ {cpp_err:?} Rust {rust_err:?}"
    );
    assert!(
        failed.is_empty(),
        "{kind}: windows that differ:\n{}",
        failed.join("\n")
    );
    assert!(db.is_empty(), "{kind}: database differences: {db:?}");
}
