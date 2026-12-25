//! The differential fuzzer (kind `fuzz`): seeded random episodes (`episode.rs`) played by bots on the C++ and on the Rust
//! servers, compared by `analyze.rs`, shrunk and written up by `report.rs`. `FUZZ.md` says how to run it and read it.
//!
//! One batch is one `diff_cpp` scenario run: both stacks boot once, then every episode of the batch is a character of
//! its own (its own account, class, level, gear and NPC), eight at a time. The driver (`diff_fuzz_run`, `EQBOT_FUZZ=1`)
//! runs batches until its time budget is spent, shrinks the best clusters, and writes the report after every batch.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use mysql_async::prelude::Queryable;

mod analyze;
mod episode;
mod report;

use analyze::{EpRes, Pair};
use episode::{
    Action, Catalog, ClassCat, Episode, ItemRow, KIT, KIT_PARTS, KIT_RESULT, SpellRow, TALK,
};

pub fn owns(kind: &str) -> bool {
    kind == "fuzz"
}

/// The task every character is given. Its activities count what a session does anyway; by activity id: a kill, a combine
/// (both sure), then loot, fishing and forage (rolls).
const FUZZ_TASK: u32 = 999_999;

/// Gives [`FUZZ_TASK`] to whoever enters a zone without it.
pub fn write_quests(kind: &str, dir: &std::path::Path, short: &str) {
    if !owns(kind) {
        return;
    }
    super::diff_death::handin::write_quests(dir, short);
    let g = dir.join("quests").join("global");
    std::fs::create_dir_all(&g).unwrap();
    std::fs::write(
        g.join("global_player.lua"),
        format!("function event_enter_zone(e)\n  if not e.self:IsTaskActive({FUZZ_TASK}) and not e.self:IsTaskCompleted({FUZZ_TASK}) then\n    e.self:AssignTask({FUZZ_TASK})\n  end\nend\n"),
    )
    .unwrap();
}

/// `EQBOT_FUZZ_LIVE=1` (with `EQBOT_FUZZ_MAPS=<a folder with base/<zone>.map, the EQEmu/maps layout>`): the NPCs of the episodes
/// aggro, move and cast like the stock ones, and both zones load the zone's map. Without it they stand still, have no spells and
/// are immune to fear and flight, because the C++ zone has no map to flee on and dies in `Map::FindCeiling`.
pub fn live() -> bool {
    std::env::var_os("EQBOT_FUZZ_LIVE").is_some_and(|v| !v.is_empty())
}

/// The map files of the zone (`<kind>/<zone>.*` of the maps folder) into `dst/<kind>/`, for a live run; a live run without its
/// zone's map is a harness error.
pub fn copy_maps(dst: &std::path::Path, zone: &str) {
    if !live() {
        return;
    }
    let src = std::path::PathBuf::from(
        std::env::var("EQBOT_FUZZ_MAPS").expect("EQBOT_FUZZ_LIVE needs EQBOT_FUZZ_MAPS"),
    );
    assert!(
        src.join("base").join(format!("{zone}.map")).exists(),
        "EQBOT_FUZZ_MAPS has no base/{zone}.map"
    );
    for kind in ["base", "water", "nav"] {
        for f in std::fs::read_dir(src.join(kind))
            .into_iter()
            .flatten()
            .flatten()
        {
            if f.file_name()
                .to_string_lossy()
                .starts_with(&format!("{zone}."))
            {
                std::fs::create_dir_all(dst.join(kind)).unwrap();
                std::fs::copy(f.path(), dst.join(kind).join(f.file_name())).unwrap();
            }
        }
    }
    // the Rust zone's own loader takes the copy (it would only log "No map for" and run without one)
    let (map, ..) = rust_zone::zone_npcs::load_geometry(
        dst.parent().unwrap_or(dst),
        dst,
        zone,
        Default::default(),
        0,
    );
    assert!(
        map.is_some(),
        "the Rust zone cannot load {}/base/{zone}.map",
        dst.display()
    );
}

/// A live run's C++ zone loaded the map: its log says so.
pub fn assert_cpp_map_loaded(tmp: &std::path::Path, zone: &str) {
    if !live() {
        return;
    }
    let log = std::fs::read_to_string(tmp.join("zone.log")).unwrap_or_default();
    assert!(
        log.contains(&format!("Loaded V2 Map File [maps/base/{zone}.map]")),
        "the C++ zone did not load maps/base/{zone}.map (see {}/zone.log)",
        tmp.display()
    );
}

/// the episodes of the batch in progress
static BATCH: Mutex<Vec<Episode>> = Mutex::new(Vec::new());
/// the character to create per class (picked before the zone's spawns are taken away)
static SPECS: Mutex<BTreeMap<u32, CharSpec>> = Mutex::new(BTreeMap::new());
/// (zone id, x, y, z): where every character starts and the NPCs are laid out from
static START: Mutex<Option<(u32, f32, f32, f32)>> = Mutex::new(None);
/// the results of the stack that ran: [C++, Rust], one per episode of the batch
static RESULTS: Mutex<[Vec<EpRes>; 2]> = Mutex::new([Vec::new(), Vec::new()]);
/// what the catalog knows of a spell: (target type, cast ms, recovery ms)
static SPELLS: Mutex<BTreeMap<u32, (u32, u32, u32)>> = Mutex::new(BTreeMap::new());
/// the spell an item's click effect casts (items.clickeffect), for the items of the catalog that have one
static CLICKS: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());
/// spells that use up a reagent or make an item: whether one did is the dice's (a fizzle, a resist)
static ITEM_SPELLS: Mutex<std::collections::BTreeSet<u32>> =
    Mutex::new(std::collections::BTreeSet::new());
/// every pair of the run
static PAIRS: Mutex<Vec<Pair>> = Mutex::new(Vec::new());
/// the longest one episode may take on one stack (seconds): the run's budget
static ONE_MAX: AtomicU64 = AtomicU64::new(u64::MAX);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

const NPC_BASE: u32 = 99_980_000;
/// the faction of the live NPCs (npc_faction row), primary faction 265 (Heretics), which every character is seeded to scowl at
const FUZZ_FACTION: u32 = 99_980_000;

/// A name without digits or a letter three times in a row (the name filter): idx 0 -> "bab"
fn letters(n: usize) -> String {
    let (c, v) = (b"bdgklmnprt", b"aeiou");
    [
        c[n % 10],
        v[(n / 10) % 5],
        c[(n / 50) % 10],
        v[(n / 500) % 5],
    ]
    .iter()
    .map(|b| *b as char)
    .collect()
}
fn char_name(i: usize) -> String {
    format!("Fz{}", letters(i))
}
fn npc_name(i: usize) -> String {
    format!("fzmob{}", letters(i))
}

// ---------------------------------------------------------------------------------------------------------------------
// the catalog: what the content tables offer
// ---------------------------------------------------------------------------------------------------------------------

/// gate, teleport, translocate, evacuate, summon corpse, resurrect take the character out of the zone; fear and blind (on an NPC)
/// send the C++ zone to `Map::FindCeiling` through `CalculateNewFearpoint`, and the zone of these scenarios has no map (it
/// dereferences null and dies)
const MOVERS: &[u32] = &[20, 23, 26, 74, 81, 83, 88, 104, 145];
/// what a live run (with a map) still leaves out: blind and fear go through, what takes the character out of the zone does not
const STILL_EXCLUDED: &[u32] = &[26, 74, 81, 83, 88, 104, 145];
/// summon pet, necromancer pet, beastlord pet, familiar
const PET_FX: &[u32] = &[33, 71, 106, 108];
/// backstab, bash, kick, dragon punch, eagle strike, flying kick, round kick, tiger claw, frenzy
const SKILLS: &[u32] = &[8, 10, 30, 21, 23, 26, 38, 52, 74];
const FEIGN_DEATH: u32 = 25;
const GEAR_SLOTS: &[u8] = &[2, 5, 6, 7, 8, 9, 12, 13, 14, 17, 18, 19, 20];

pub async fn load_catalog(p: &mysql_async::Pool) -> Result<Catalog, String> {
    let mut c = p.get_conn().await.map_err(|e| e.to_string())?;
    let any = |list: &[u32]| {
        (1..=12)
            .map(|i| format!("effectid{i} IN ({})", join(list)))
            .collect::<Vec<_>>()
            .join(" OR ")
    };
    let mut cat = Catalog::default();
    for class in 1..=16u32 {
        let mut cc = ClassCat {
            class,
            ..ClassCat::default()
        };
        let q = format!(
            "SELECT id, classes{class}, targettype, goodEffect, cast_time, recovery_time, ({}), mana, EndurCost, EndurUpkeep \
             FROM spells_new WHERE classes{class} BETWEEN 1 AND 60 AND targettype IN (1, 3, 4, 5, 6, 8, 41) \
             AND cast_time <= 10000 AND mana <= 1500 AND NOT ({}) ORDER BY id LIMIT 700",
            any(PET_FX),
            any(if live() { STILL_EXCLUDED } else { MOVERS })
        );
        type Row = (u32, u32, u32, i32, u32, u32, i64, i32, i32, i32);
        let rows: Vec<Row> = c.query(&q).await.map_err(|e| format!("{q}: {e}"))?;
        for r in rows {
            if episode::is_discipline(r.7, r.8, r.9) {
                continue;
            }
            cc.spells.push(SpellRow {
                id: r.0,
                level: r.1,
                target: r.2,
                good: r.3 > 0,
                cast_ms: r.4,
                recovery_ms: r.5,
                pet: r.6 != 0,
            });
            lock(&SPELLS).insert(r.0, (r.2, r.4, r.5));
        }
        let q = format!(
            "SELECT id, classes{class}, targettype, goodEffect, cast_time, recovery_time, ({}) FROM spells_new \
             WHERE classes{class} BETWEEN 1 AND 60 AND targettype IN (1, 5, 6) AND cast_time <= 5000 AND mana = 0 AND EndurCost > 0 \
             AND NOT ({}) ORDER BY id LIMIT 300",
            any(PET_FX),
            any(if live() { STILL_EXCLUDED } else { MOVERS })
        );
        let rows: Vec<(u32, u32, u32, i32, u32, u32, i64)> =
            c.query(&q).await.map_err(|e| format!("{q}: {e}"))?;
        for r in rows {
            cc.discs.push(SpellRow {
                id: r.0,
                level: r.1,
                target: r.2,
                good: r.3 > 0,
                cast_ms: r.4,
                recovery_ms: r.5,
                pet: r.6 != 0,
            });
            lock(&SPELLS).insert(r.0, (r.2, r.4, r.5));
        }
        let q = format!(
            "SELECT skill_id, MIN(level) FROM skill_caps WHERE class_id = {class} AND cap > 0 AND skill_id IN ({}) GROUP BY skill_id",
            join(&[SKILLS, &[FEIGN_DEATH]].concat())
        );
        cc.skills = c.query(&q).await.map_err(|e| format!("{q}: {e}"))?;
        cc.feign = cc.skills.iter().find(|s| s.0 == FEIGN_DEATH).map(|s| s.1);
        cc.skills.retain(|s| s.0 != FEIGN_DEATH);
        let m = 1u32 << (class - 1);
        let mask = GEAR_SLOTS.iter().fold(0u32, |a, s| a | 1 << s);
        let q = format!(
            "SELECT id, reqlevel, slots FROM items WHERE itemclass = 0 AND (classes & {m}) = {m} AND (slots & {mask}) <> 0 AND races = 65535 \
             AND reqlevel <= 60 AND bagslots = 0 AND ((slots & 8192) = 0 OR (damage > 0 AND delay > 0)) \
             ORDER BY MOD(id, 31), id LIMIT 6000"
        );
        let rows: Vec<(u32, u32, u32)> = c.query(&q).await.map_err(|e| format!("{q}: {e}"))?;
        let mut per: BTreeMap<u8, usize> = BTreeMap::new();
        for (id, req, slots) in rows {
            for &s in GEAR_SLOTS.iter().filter(|s| slots & (1 << **s) != 0) {
                let n = per.entry(s).or_default();
                if *n < 40 {
                    *n += 1;
                    cc.gear.push(ItemRow {
                        slot: s,
                        id,
                        req,
                        fx: 0,
                    });
                }
            }
        }
        // the items that do something: a proc, a click, a focus, a worn effect (20 more a slot)
        let q = format!(
            "SELECT id, reqlevel, slots, (proceffect > 0) + 2 * (clickeffect > 0) + 4 * (focuseffect > 0) + 8 * (worneffect > 0), \
             IF(clickeffect > 0, clickeffect, 0) FROM items WHERE itemclass = 0 AND (classes & {m}) = {m} AND (slots & {mask}) <> 0 \
             AND races = 65535 AND reqlevel <= 60 AND bagslots = 0 AND ((slots & 8192) = 0 OR (damage > 0 AND delay > 0)) \
             AND (proceffect > 0 OR clickeffect > 0 OR focuseffect > 0 OR worneffect > 0) \
             AND (clickeffect <= 0 OR clicklevel2 <= reqlevel) ORDER BY MOD(id, 29), id LIMIT 3000"
        );
        let rows: Vec<(u32, u32, u32, u8, u32)> =
            c.query(&q).await.map_err(|e| format!("{q}: {e}"))?;
        let mut per: BTreeMap<u8, usize> = BTreeMap::new();
        for (id, req, slots, fx, click) in rows {
            if click > 0 {
                lock(&CLICKS).insert(id, click);
            }
            for &s in GEAR_SLOTS.iter().filter(|s| slots & (1 << **s) != 0) {
                let n = per.entry(s).or_default();
                if *n < 20 && !cc.gear.iter().any(|g| g.id == id && g.slot == s) {
                    *n += 1;
                    cc.gear.push(ItemRow {
                        slot: s,
                        id,
                        req,
                        fx,
                    });
                }
            }
        }
        cat.classes.push(cc);
    }
    // SummonItem, SummonItemIntoBag, or a reagent
    let q = format!(
        "SELECT id FROM spells_new WHERE GREATEST(components1, components2, components3, components4) > 0 OR {}",
        any(&[32, 109])
    );
    let ids: Vec<u32> = c.query(&q).await.map_err(|e| format!("{q}: {e}"))?;
    *lock(&ITEM_SPELLS) = ids.into_iter().collect();
    // the click spells: their timing for the wait, and none that takes the character out of the zone (or needs a map)
    let spells: Vec<u32> = lock(&CLICKS).values().copied().collect();
    if !spells.is_empty() {
        let q = format!(
            "SELECT id, targettype, cast_time, recovery_time, NOT ({}) FROM spells_new WHERE id IN ({})",
            any(if live() { STILL_EXCLUDED } else { MOVERS }),
            join(&spells)
        );
        let rows: Vec<(u32, u32, u32, u32, i64)> =
            c.query(&q).await.map_err(|e| format!("{q}: {e}"))?;
        let safe: Vec<u32> = rows.iter().filter(|r| r.4 != 0).map(|r| r.0).collect();
        for r in &rows {
            lock(&SPELLS).entry(r.0).or_insert((r.1, r.2, r.3));
        }
        lock(&CLICKS).retain(|_, s| safe.contains(s));
        let kept: Vec<u32> = lock(&CLICKS).keys().copied().collect();
        for g in cat.classes.iter_mut().flat_map(|c| c.gear.iter_mut()) {
            if !kept.contains(&g.id) {
                g.fx &= !episode::FX_CLICK;
            }
        }
    }
    let q = "SELECT id, level FROM npc_types WHERE level BETWEEN 1 AND 65 AND bodytype NOT IN (11, 24, 60, 63, 66, 67) \
             AND hp BETWEEN 10 AND 5000000 AND raid_target = 0 AND untargetable = 0 AND isbot = 0 AND name NOT LIKE '#%' \
             AND merchant_id = 0 AND isquest = 0 ORDER BY MOD(id, 17), id LIMIT 8000";
    cat.npcs = c.query(q).await.map_err(|e| format!("{q}: {e}"))?;
    cat.cut_all = std::env::var_os("EQBOT_FUZZ_CUT").is_some();
    // what it may carry: one item in 101 of any kind, by id (the same list in every run)
    // (the residue moves with the base seed: another run, another 1 in 101)
    let residue = env_u64("EQBOT_FUZZ_SEED", 1) / 1000 % 101;
    let q = format!(
        "SELECT id FROM items WHERE id % 101 = {residue} AND Name <> '' AND itemclass <> 1 ORDER BY id"
    );
    cat.misc = c.query(&q).await.map_err(|e| format!("{q}: {e}"))?;
    let q = "SELECT id, bagslots FROM items WHERE itemclass = 1 AND bagslots BETWEEN 2 AND 10 AND Name <> '' AND id % 5 = 0 ORDER BY id";
    cat.bags = c.query(q).await.map_err(|e| format!("{q}: {e}"))?;
    let q = "SELECT id FROM items WHERE nodrop = 0";
    let nodrop: Vec<u32> = c.query(q).await.map_err(|e| format!("{q}: {e}"))?;
    cat.nodrop = nodrop.into_iter().collect();
    Ok(cat)
}

fn join(v: &[u32]) -> String {
    v.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

// ---------------------------------------------------------------------------------------------------------------------
// the scratch database
// ---------------------------------------------------------------------------------------------------------------------

/// The characters' specs, and one NPC per episode of the batch (a copy of the episode's NPC type that stands still and
/// leaves everyone alone) at its own spot; no other spawn in the zone.
pub async fn prepare(
    c: &mut mysql_async::Conn,
    short: &str,
    spec: &CharSpec,
) -> Result<(), String> {
    let eps = lock(&BATCH).clone();
    if eps.is_empty() {
        return Err("no episodes in the batch".into());
    }
    let mut specs = BTreeMap::new();
    for class in eps.iter().flat_map(|e| {
        let cleric = e.actions.contains(&Action::Rez).then_some(CLERIC);
        std::iter::once(e.class)
            .chain(e.mates.iter().copied())
            .chain(cleric)
    }) {
        if let std::collections::btree_map::Entry::Vacant(v) = specs.entry(class) {
            v.insert(super::pick_spec(c, class).await.0);
        }
    }
    *lock(&SPECS) = specs;
    let (x, y, z): (f32, f32, f32) = match c
        .query_first(format!(
            "SELECT x, y, z FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .map_err(|e| e.to_string())?
    {
        Some(p) => p,
        None => c
            .query_first(format!("SELECT safe_x, safe_y, safe_z FROM zone WHERE zoneidnumber = {} AND version = 0", spec.start_zone))
            .await
            .map_err(|e| e.to_string())?
            .ok_or("the start point")?,
    };
    *lock(&START) = Some((spec.start_zone, x, y, z));
    let (dest_id, dest) = super::DEST_ZONE
        .get()
        .cloned()
        .ok_or("no destination zone")?;
    if live() {
        // C++ loads maps/base/<map_file_name, else the short name>.map
        let name: Option<Option<String>> = c
            .query_first(format!(
                "SELECT map_file_name FROM zone WHERE short_name = '{short}' AND version = 0"
            ))
            .await
            .map_err(|e| e.to_string())?;
        assert!(
            name.flatten().is_none_or(|n| n.is_empty() || n == short),
            "{short} has its own map_file_name: copy_maps would copy the wrong file"
        );
        c.query_drop(format!(
            "REPLACE INTO npc_faction (id, name, primaryfaction, ignore_primary_assist) VALUES ({FUZZ_FACTION}, 'fuzzhater', 265, 0)"
        ))
        .await
        .map_err(|e| e.to_string())?;
    }
    for q in [
        format!(
            "CREATE TEMPORARY TABLE t_sg SELECT * FROM spawngroup WHERE id = (SELECT MIN(spawngroupID) FROM spawn2 WHERE zone = '{short}' AND version = 0)"
        ),
        format!(
            "CREATE TEMPORARY TABLE t_sp SELECT * FROM spawn2 WHERE zone = '{short}' AND version = 0 LIMIT 1"
        ),
        // (the second zone is empty: the C++ one has no map, where a fleeing NPC takes it down)
        format!("DELETE FROM spawn2 WHERE zone IN ('{short}', '{dest}')"),
        // zones stay loaded while nobody is in them
        "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Zone:AutoShutdownDelay', '3600000')".to_string(),
        "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Zone:KillProcessOnDynamicShutdown', 'false')".to_string(),
        format!("REPLACE INTO tasks (id, type, title, description, repeatable) VALUES ({FUZZ_TASK}, 2, 'Session task', '', 1)"),
        format!("DELETE FROM task_activities WHERE taskid = {FUZZ_TASK}"),
        // one step: all five count at once (TaskActivityType, common/tasks.h: Kill, TradeSkill, Loot, Fish, Forage)
        format!(
            "INSERT INTO task_activities (taskid, activityid, step, activitytype, goalcount, npc_match_list, item_id_list) VALUES {}",
            [2, 6, 3, 7, 8]
                .iter()
                .enumerate()
                .map(|(i, t)| format!("({FUZZ_TASK}, {i}, 1, {t}, 100, '', '')"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    ] {
        c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    let talk = eps
        .iter()
        .any(|e| e.actions.iter().any(|a| matches!(a, Action::Talk(_))));
    // the stock rows under their own names (a script is found by it), still and calm
    for (k, (who, _)) in TALK.iter().enumerate().filter(|_| talk) {
        let id = NPC_BASE + 3000 + k as u32;
        for q in [
            "DROP TEMPORARY TABLE IF EXISTS t_q".to_string(),
            format!(
                "CREATE TEMPORARY TABLE t_q SELECT * FROM npc_types WHERE name = '{who}' ORDER BY id LIMIT 1"
            ),
            format!(
                "UPDATE t_q SET id = {id}, npc_spells_id = 0, aggroradius = 0, assistradius = 0, npc_aggro = 0, runspeed = 0, walkspeed = 0, loottable_id = 0, version = 0"
            ),
            "INSERT INTO npc_types SELECT * FROM t_q".to_string(),
        ] {
            c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
        }
    }
    let merchant: u32 = c
        .query_first(
            "SELECT n.id FROM npc_types n JOIN merchantlist m ON m.merchantid = n.merchant_id WHERE n.class = 41 \
             GROUP BY n.id HAVING COUNT(*) BETWEEN 8 AND 40 ORDER BY n.id LIMIT 1",
        )
        .await
        .map_err(|e| e.to_string())?
        .ok_or("no merchant with a list of 8 to 40 things")?;
    for (i, e) in eps.iter().enumerate() {
        let id = NPC_BASE + i as u32;
        // (a live NPC aggros what comes within 25 units: the first row is 40 from the start point, the others 50 apart)
        let row = if live() { 40.0 } else { 25.0 };
        // (50 apart in a live run, which has a map to keep them on; a still run puts them 150 apart so that an area spell or song
        // of one episode reaches nobody of its neighbours: concurrent episodes bled into each other through bard songs)
        // shortcut: quest NPCs say to 200 (Mob::QuestJournalledSay); a live batch with talk (50 apart) hears its neighbours
        let gap = if live() {
            50.0
        } else if talk {
            220.0
        } else {
            150.0
        };
        let (nx, ny) = (x + gap * (i % 6) as f32, y + row + gap * (i / 6) as f32);
        // it stands where it is put and hits back when hit, or (live) keeps its own spells, speed and abilities and aggros
        let (calm, ability) = if live() {
            // its own spells, speed, abilities and aggro flag; the faction every episode's characters scowl at (aggro.cpp:491-527
            // wants a faction the character is hated by: faction 0 is indifferent); a radius that reaches its own character only
            (
                format!("npc_faction_id = {FUZZ_FACTION}, aggroradius = 25, assistradius = 0,"),
                String::new(),
            )
        } else {
            (
                "npc_faction_id = 0, npc_spells_id = 0, npc_spells_effects_id = 0, aggroradius = 0, assistradius = 0, npc_aggro = 0, runspeed = 0, walkspeed = 0,".to_string(),
                ", special_abilities = CONCAT(IF(special_abilities = '', '', CONCAT(special_abilities, '^')), '17,1^21,1')".to_string(),
            )
        };
        let qs = [
            "DROP TEMPORARY TABLE IF EXISTS t_n".to_string(),
            format!(
                "CREATE TEMPORARY TABLE t_n SELECT * FROM npc_types WHERE id = {}",
                e.npc
            ),
            // it stands where it is put, hits back when hit, and gives nothing else: no level roll, loot, faction, spells
            format!(
                "UPDATE t_n SET id = {id}, name = '{}', lastname = '', maxlevel = level, loottable_id = 0, merchant_id = 0, \
                 alt_currency_id = 0, adventure_template_id = 0, trap_template = 0, {calm} \
                 emoteid = 0, isquest = 0, raid_target = 0, rare_spawn = 0, version = 0, qglobal = 0{ability}",
                npc_name(i)
            ),
            "INSERT INTO npc_types SELECT * FROM t_n".to_string(),
            format!("UPDATE t_sg SET id = {id}, name = 'fz{id}'"),
            "INSERT INTO spawngroup SELECT * FROM t_sg".to_string(),
            format!(
                "INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)"
            ),
            // (a session's NPC comes back: it is fought again)
            format!(
                "UPDATE t_sp SET id = {id}, spawngroupID = {id}, x = {nx}, y = {ny}, z = {z}, heading = 0, respawntime = {}, variance = 0, pathgrid = 0",
                if e.is_session() { 30 } else { 640_000 }
            ),
            "INSERT INTO spawn2 SELECT * FROM t_sp".to_string(),
        ];
        for q in qs {
            c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
        }
        // a merchant 8 units from it (any one with a list of 8 to 40 things; the same for every episode)
        let mid = NPC_BASE + 1000 + i as u32;
        let shop = merchant;
        let (mx, my) = (nx + 8.0, ny);
        let qs = [
            "DROP TEMPORARY TABLE IF EXISTS t_m".to_string(),
            format!("CREATE TEMPORARY TABLE t_m SELECT * FROM npc_types WHERE id = {shop}"),
            format!(
                "UPDATE t_m SET id = {mid}, name = 'fzshop{}', lastname = '', npc_faction_id = 0, npc_spells_id = 0, \
                 npc_spells_effects_id = 0, aggroradius = 0, assistradius = 0, npc_aggro = 0, runspeed = 0, walkspeed = 0, \
                 loottable_id = 0, emoteid = 0, isquest = 0, raid_target = 0, rare_spawn = 0, version = 0, qglobal = 0, \
                 special_abilities = '17,1^21,1'",
                letters(i)
            ),
            "INSERT INTO npc_types SELECT * FROM t_m".to_string(),
            format!("UPDATE t_sg SET id = {mid}, name = 'fz{mid}'"),
            "INSERT INTO spawngroup SELECT * FROM t_sg".to_string(),
            format!(
                "INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({mid}, {mid}, 100)"
            ),
            format!(
                "UPDATE t_sp SET id = {mid}, spawngroupID = {mid}, x = {mx}, y = {my}, z = {z}, heading = 0, respawntime = 640000, variance = 0, pathgrid = 0"
            ),
            "INSERT INTO spawn2 SELECT * FROM t_sp".to_string(),
        ];
        for q in qs {
            c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
        }
        // the quest NPCs on its other sides
        for (k, (qx, qy)) in [(nx - 8.0, ny), (nx, ny + 8.0)]
            .into_iter()
            .enumerate()
            .filter(|_| talk)
        {
            let (sid, npc) = (
                NPC_BASE + 3010 + (i * 2 + k) as u32,
                NPC_BASE + 3000 + k as u32,
            );
            for q in [
                format!("UPDATE t_sg SET id = {sid}, name = 'fz{sid}'"),
                "INSERT INTO spawngroup SELECT * FROM t_sg".to_string(),
                format!(
                    "INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({sid}, {npc}, 100)"
                ),
                format!(
                    "UPDATE t_sp SET id = {sid}, spawngroupID = {sid}, x = {qx}, y = {qy}, z = {z}, heading = 0, respawntime = 640000, variance = 0, pathgrid = 0"
                ),
                "INSERT INTO spawn2 SELECT * FROM t_sp".to_string(),
            ] {
                c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
            }
        }
        // a zone line on its spot into the second zone, and one there that leads back to beside it
        let tx = 10.0 + 60.0 * i as f32;
        for (zone, number, from, to, target) in [
            (short, 100 + i, (nx, ny, z), (tx, 10.0, 3.0), dest_id),
            (
                dest.as_str(),
                200 + i,
                (tx, 10.0, 3.0),
                (nx - 10.0, ny, z),
                spec.start_zone,
            ),
        ] {
            let q = format!(
                "INSERT INTO zone_points (zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask) \
                 VALUES ('{zone}', {number}, {}, {}, {}, 0, {target}, {}, {}, {}, 0, 4294967295)",
                from.1, from.0, from.2, to.0, to.1, to.2
            );
            c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
        }
    }
    Ok(())
}

/// The experience a character of the level has just reached (`Client::GetEXPForLevel`, exp.cpp:1001-1050, in f32 like it, with the
/// race and class penalties off as in the stock rules): a level set without it makes the C++ zone work the level out from the next
/// kill's experience.
fn exp_for_level(level: u32) -> u64 {
    let m: f32 = match level {
        0..=30 => 1.0,
        31..=35 => 1.1,
        36..=40 => 1.2,
        41..=45 => 1.3,
        46..=51 => 1.4,
        52 => 1.5,
        53 => 1.6,
        54 => 1.7,
        55 => 1.9,
        56 => 2.1,
        57 => 2.3,
        58 => 2.5,
        59 => 2.7,
        60 => 3.0,
        _ => 3.1,
    };
    // f32 all the way, as in the C++ (`float base`, `mod *= 1000`, `uint32(base * mod)`): a value rounded a little under
    // would be the level before
    let b = level.saturating_sub(1);
    ((b * b * b) as f32 * (m * 1000.0)) as u64
}

/// The rows an episode's character is given before it enters the world.
fn seed(ep: &Episode, p: &str, name: &str, at: (u32, f32, f32, f32)) -> Vec<String> {
    let me = format!("SELECT id FROM {p}character_data WHERE name = '{name}'");
    let mut v = vec![format!(
        "UPDATE {p}character_data SET level = {}, exp = {}, mana = 9999, endurance = 99999, cur_hp = 99999, zone_id = {}, zone_instance = 0, x = {}, y = {}, z = {}, heading = 0 WHERE name = '{name}'",
        ep.level,
        exp_for_level(ep.level),
        at.0,
        at.1,
        at.2,
        at.3
    )];
    // (a session dies and goes on: its bind point is in the one zone that is booted)
    if ep.is_session() {
        // the recipe of the session's kit: the kit is its container, nothing is learned and nothing fails
        let id = 99_991_001;
        v.push(format!("REPLACE INTO {p}tradeskill_recipe (id, name, tradeskill, skillneeded, trivial, nofail, replace_container, notes, must_learn, learned_by_item_id, quest, enabled) VALUES ({id}, 'Session recipe', 60, 0, 0, 1, 0, '', 0, 0, 0, 1)"));
        v.push(format!(
            "DELETE FROM {p}tradeskill_recipe_entries WHERE recipe_id = {id}"
        ));
        for (item, success, count, container) in [
            (KIT.1, 0, 0, 1),
            (KIT_PARTS[0], 0, 1, 0),
            (KIT_PARTS[1], 0, 1, 0),
            (KIT_RESULT, 1, 0, 0),
        ] {
            v.push(format!("INSERT INTO {p}tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, iscontainer, salvagecount) VALUES ({id}, {item}, {success}, 0, {count}, {container}, 0)"));
        }
    }
    if ep.is_session() {
        v.extend((0..5).map(|slot| format!(
            "REPLACE INTO {p}character_bind (id, slot, zone_id, instance_id, x, y, z, heading) SELECT id, {slot}, {}, 0, {}, {}, {}, 0 FROM {p}character_data WHERE name = '{name}'",
            at.0, at.1, at.2, at.3
        )));
    }
    // the skills the class has at the level (skill_caps), at 5 a level + 5 or the cap if that is less: a skill the class cannot
    // have stays 0, as upstream's Client::HasSkill wants a cap (the specializations and the skills the zone does not know are left)
    let skill = (ep.level * 5 + 5).min(250);
    v.push(format!(
        "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT c.id, k.skill_id, LEAST({skill}, k.cap) \
         FROM {p}character_data c JOIN {p}skill_caps k ON k.class_id = c.class AND k.level = c.level AND k.cap > 0 \
         WHERE c.name = '{name}' AND k.skill_id <= 77 AND k.skill_id NOT IN (20, 22, 43, 44, 45, 46, 47, 76)"
    ));
    for (gem, s) in ep.spells().iter().enumerate() {
        for t in ["character_spells", "character_memmed_spells"] {
            v.push(format!("REPLACE INTO {p}{t} (id, slot_id, spell_id) SELECT id, {gem}, {s} FROM {p}character_data WHERE name = '{name}'"));
        }
    }
    if live() {
        // scowls at the NPCs' faction (265): they aggro it (aggro.cpp:491-527)
        v.push(format!("REPLACE INTO {p}faction_values (char_id, faction_id, current_value, temp) SELECT id, 265, -1100, 0 FROM {p}character_data WHERE name = '{name}'"));
    }
    // the disciplines it has learned, and the endurance to use them
    for (i, d) in ep.discs().iter().enumerate() {
        v.push(format!("REPLACE INTO {p}character_disciplines (id, slot_id, disc_id) SELECT id, {i}, {d} FROM {p}character_data WHERE name = '{name}'"));
    }
    // coin for the merchant: from nothing (a buy it cannot pay) to a few hundred platinum
    v.push(format!(
        "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper) SELECT id, {}, {}, 3, 7 FROM {p}character_data WHERE name = '{name}'",
        ep.seed % 7 * 120,
        ep.seed % 5
    ));
    v.push(format!(
        "DELETE FROM {p}inventory WHERE character_id = ({me})"
    ));
    for (slot, item) in ep
        .gear
        .iter()
        .map(|g| (u16::from(g.0), g.1))
        .chain(ep.store.iter().copied())
    {
        v.push(format!("REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) SELECT id, {slot}, {item}, 1 FROM {p}character_data WHERE name = '{name}'"));
    }
    v
}

/// `seed` again for one character in the middle of a run, and nothing of what it gathered since: the queries that name it
/// (the recipe of the kits is every episode's) and its buffs and pet.
fn restore(ep: &Episode, p: &str, name: &str, at: (u32, f32, f32, f32)) -> Vec<String> {
    let me = format!("SELECT id FROM {p}character_data WHERE name = '{name}'");
    let mut v: Vec<String> = [
        ("character_buffs", "character_id"),
        ("character_pet_info", "char_id"),
        ("character_pet_buffs", "char_id"),
        ("character_pet_inventory", "char_id"),
    ]
    .iter()
    .map(|(t, col)| format!("DELETE FROM {p}{t} WHERE {col} = ({me})"))
    .collect();
    v.extend(
        seed(ep, p, name, at)
            .into_iter()
            .filter(|q| q.contains(&format!("'{name}'"))),
    );
    v
}

/// What the character left in the database (after it camped): its book, gems and buffs.
async fn char_rows(db: &(mysql_async::Pool, String), name: &str) -> Vec<String> {
    let p = &db.1;
    let id = format!("(SELECT id FROM {p}character_data WHERE name = '{name}')");
    let mut out = vec![];
    let Ok(mut c) = db.0.get_conn().await else {
        return out;
    };
    for (t, q) in [
        (
            "character_spells",
            format!("SELECT slot_id, spell_id FROM {p}character_spells WHERE id = {id}"),
        ),
        (
            "character_memmed_spells",
            format!("SELECT slot_id, spell_id FROM {p}character_memmed_spells WHERE id = {id}"),
        ),
        (
            "character_buffs",
            format!(
                "SELECT slot_id, spell_id, caster_level FROM {p}character_buffs WHERE character_id = {id}"
            ),
        ),
        (
            "character_corpses",
            format!(
                "SELECT platinum, gold, silver, copper FROM {p}character_corpses WHERE charname = '{name}'"
            ),
        ),
        (
            "character_corpse_items",
            format!(
                "SELECT equip_slot, item_id, charges FROM {p}character_corpse_items WHERE corpse_id IN \
                 (SELECT id FROM {p}character_corpses WHERE charname = '{name}') ORDER BY equip_slot"
            ),
        ),
        // where the items ended up after a shop or a trade, and what they paid
        (
            "inventory",
            format!(
                "SELECT slot_id, item_id, charges FROM {p}inventory WHERE character_id = {id} ORDER BY slot_id"
            ),
        ),
        (
            "character_currency",
            format!(
                "SELECT platinum, gold, silver, copper, platinum_cursor, gold_cursor, silver_cursor, copper_cursor \
                 FROM {p}character_currency WHERE id = {id}"
            ),
        ),
        (
            "character_data",
            format!("SELECT level, exp FROM {p}character_data WHERE name = '{name}'"),
        ),
        (
            "character_tasks",
            format!("SELECT taskid, slot, type FROM {p}character_tasks WHERE charid = {id}"),
        ),
        (
            "character_activities",
            format!(
                "SELECT taskid, activityid, donecount FROM {p}character_activities WHERE charid = {id}"
            ),
        ),
        // (not the pet's name, hit points, mana or ticks: a draw, a fight and the clock; the C++ also writes an empty row for no
        // suspended minion)
        (
            "character_pet_info",
            format!(
                "SELECT pet, spell_id, petpower, size FROM {p}character_pet_info WHERE char_id = {id} AND spell_id > 0 ORDER BY pet"
            ),
        ),
        (
            "character_pet_buffs",
            format!(
                "SELECT pet, slot, spell_id, caster_level FROM {p}character_pet_buffs WHERE char_id = {id} ORDER BY pet, slot"
            ),
        ),
        (
            "character_pet_inventory",
            format!(
                "SELECT pet, slot, item_id FROM {p}character_pet_inventory WHERE char_id = {id} ORDER BY pet, slot"
            ),
        ),
    ] {
        if let Ok(rows) = c.query::<mysql_async::Row, _>(q).await {
            for r in rows {
                let cols: Vec<String> = (0..r.len())
                    .map(|i| r.get::<i64, _>(i).map_or("?".into(), |v| v.to_string()))
                    .collect();
                out.push(format!("{t}:{}", cols.join(",")));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// the bots
// ---------------------------------------------------------------------------------------------------------------------

use super::diff_casting::{Act, act, mark, since};

fn parallel() -> usize {
    std::env::var("EQBOT_FUZZ_PAR")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8)
}

/// The batch on the stack `cfg` leads to: the results come back in the order of the episodes.
pub async fn step(rust: bool, cfg: Config, db: &(mysql_async::Pool, String)) -> Result<(), String> {
    let eps = lock(&BATCH).clone();
    let at = (*lock(&START)).ok_or("no start point: prepare did not run")?;
    let mut all: Vec<EpRes> = vec![];
    for (w, chunk) in eps.chunks(parallel()).enumerate() {
        let mut hs = vec![];
        for (k, ep) in chunk.iter().enumerate() {
            let i = w * parallel() + k;
            let spec = lock(&SPECS)
                .get(&ep.class)
                .cloned()
                .ok_or("no character for the class")?;
            hs.push(tokio::spawn(run_episode(
                rust,
                cfg.clone(),
                ep.clone(),
                i,
                spec,
                db.clone(),
                at,
            )));
        }
        for h in hs {
            all.push(h.await.map_err(|e| format!("an episode task: {e}"))?);
        }
    }
    // the rows once everyone camped and saved: a stack that is busy saves a few seconds after its camp
    tokio::time::sleep(Duration::from_secs(10)).await;
    for (i, res) in all.iter_mut().enumerate() {
        if res.err.is_none() && !res.died {
            res.rows = char_rows(db, &char_name(i)).await;
            // a corpse row is a death the bot did not see (the NPC fights on while the character camps), unless the episode
            // ended in a death of its own: then the corpse is what is compared
            // (a session dies and goes on: its corpses are rows to compare)
            let asked = eps.get(i).is_some_and(|e| {
                e.is_session()
                    || matches!(e.actions.last(), Some(Action::Cut(c)) if c % 10 == episode::CUT_DIE)
            });
            if !asked && res.rows.iter().any(|r| r.starts_with("character_corpses:")) {
                res.died = true;
                res.rows.clear();
                continue;
            }
            // what a mate was handed (a trade's receiving side) and paid
            for k in 0..eps.get(i).map_or(0, |e| e.mates.len()) {
                let rows = char_rows(db, &char_name(1000 + i * 4 + k)).await;
                res.rows.extend(
                    rows.into_iter()
                        .filter(|r| {
                            ["inventory:", "character_currency:", "character_corpses:"]
                                .iter()
                                .any(|t| r.starts_with(t))
                        })
                        .map(|r| format!("mate{k} {r}")),
                );
            }
        }
    }
    lock(&RESULTS)[usize::from(rust)] = all;
    Ok(())
}

/// Does a spell of the episode (cast, discipline, a mate's, an item's click) use a reagent or make an item?
fn rolls_items(ep: &Episode) -> bool {
    let items = lock(&ITEM_SPELLS);
    let clicks = lock(&CLICKS);
    ep.actions.iter().any(|a| match a {
        Action::Cast(s)
        | Action::Buff(s)
        | Action::Pet(s)
        | Action::Disc(s)
        | Action::MateCast(s) => items.contains(s),
        Action::Click(slot) => ep
            .gear
            .iter()
            .any(|g| g.0 == *slot && clicks.get(&g.1).is_some_and(|s| items.contains(s))),
        _ => false,
    })
}

/// How long one episode may take. The run's budget bounds it too (its windows until then are compared), but each `Reset` of a
/// session, a camp and a zone-in, comes on top: an episode that runs out of time has no rows to compare.
fn episode_secs(ep: &Episode, budget: u64) -> u64 {
    let resets = ep.actions.iter().filter(|a| **a == Action::Reset).count() as u64;
    (240 + ep
        .actions
        .iter()
        .map(|a| u64::from(a.arg().unwrap_or(0)) + 20)
        .sum::<u64>())
    .min(budget.saturating_add(90 * resets))
}

async fn run_episode(
    rust: bool,
    cfg: Config,
    ep: Episode,
    i: usize,
    spec: CharSpec,
    db: (mysql_async::Pool, String),
    at: (u32, f32, f32, f32),
) -> EpRes {
    let secs = episode_secs(&ep, ONE_MAX.load(Ordering::Relaxed));
    let mut res = EpRes {
        items_roll: rolls_items(&ep),
        ..EpRes::default()
    };
    match tokio::time::timeout(
        Duration::from_secs(secs),
        episode(rust, cfg, &ep, i, spec, &db, at, &mut res),
    )
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(e)) => res.err = Some(e),
        Err(_) => res.err = Some(format!("the episode took more than {secs} s")),
    }
    res
}

/// Wait until a packet of one of these ops came on `cap` after `from` (up to `max`); false when none did.
async fn wait_for(cap: &Capture, from: usize, ops: &[&str], max: Duration) -> bool {
    let end = Instant::now() + max;
    loop {
        let seen = {
            let c = cap
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            eq_bot::diff::trace(&c[from.min(c.len())..])
                .iter()
                .any(|e| e.link == "zone" && !e.sent && ops.contains(&e.op.as_str()))
        };
        if seen {
            tokio::time::sleep(Duration::from_millis(200)).await;
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Another character of an episode that stands by and joins its group.
struct Mate {
    bot: Bot,
    name: String,
    cap: Capture,
    mark: usize,
    /// the spell it has memorized (gem 0) for `Action::MateCast`, 0 for none
    spell: u32,
}

#[allow(clippy::too_many_arguments)]
async fn make_mate(
    cfg: &Config,
    ep: &Episode,
    i: usize,
    k: usize,
    class: u32,
    level: u32,
    spell: u32,
    db: &(mysql_async::Pool, String),
    at: (u32, f32, f32, f32),
    mob: &str,
) -> Result<Mate, String> {
    let mut spec = lock(&SPECS)
        .get(&class)
        .cloned()
        .ok_or("no character for the mate's class")?;
    spec.name = char_name(1000 + i * 4 + k);
    let (mut cfg, cap) = (cfg.clone(), Capture::default());
    cfg.capture = Some(cap.clone());
    cfg.timeout = Duration::from_secs(30);
    let mut bot = sign_in(&cfg, &format!("fzmate{i}x{k}"), Some(&spec)).await?;
    let sp = Some(spell).filter(|s| *s != 0);
    let like = Episode {
        seed: 0,
        class,
        level,
        gear: vec![],
        store: vec![],
        npc: ep.npc,
        mates: vec![],
        mate_spells: vec![],
        actions: sp.map(|s| vec![Action::Buff(s)]).unwrap_or_default(),
    };
    {
        let mut c = db.0.get_conn().await.map_err(|e| format!("db: {e}"))?;
        for q in seed(&like, &db.1, &spec.name, at) {
            c.query_drop(&q)
                .await
                .map_err(|e| format!("seed {q}: {e}"))?;
        }
    }
    bot.enter_world(&spec.name)
        .await
        .map_err(|e| format!("mate enter_world: {e}"))?;
    super::walk_to_npc(&mut bot, mob, 15.0).await?;
    let mark = mark(&cap);
    Ok(Mate {
        bot,
        name: spec.name,
        cap,
        mark,
        spell,
    })
}

/// One login at a time: the login servers (both) close the session of a first login when several come at once.
static LOGINS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Connect, log in and (with a spec) create the character; tried three times.
async fn sign_in(cfg: &Config, acct: &str, create: Option<&CharSpec>) -> Result<Bot, String> {
    let _one = LOGINS.lock().await;
    let mut last = String::new();
    for _ in 0..3 {
        let r = async {
            let mut b = Bot::connect(cfg.clone())
                .await
                .map_err(|e| format!("connect: {e}"))?;
            b.login(acct, "botpass")
                .await
                .map_err(|e| format!("login: {e}"))?;
            if let Some(s) = create {
                b.create_character(s)
                    .await
                    .map_err(|e| format!("create: {e}"))?;
            }
            Ok::<Bot, String>(b)
        }
        .await;
        match r {
            Ok(b) => return Ok(b),
            Err(e) => {
                last = e;
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }
    }
    Err(last)
}

#[allow(clippy::too_many_arguments)]
async fn episode(
    rust: bool,
    mut cfg: Config,
    ep: &Episode,
    i: usize,
    mut spec: CharSpec,
    db: &(mysql_async::Pool, String),
    at: (u32, f32, f32, f32),
    res: &mut EpRes,
) -> Result<(), String> {
    let cap = Capture::default();
    cfg.capture = Some(cap.clone());
    cfg.timeout = Duration::from_secs(30);
    spec.name = char_name(i);
    let acct = format!("fzbot{i}");
    let mut bot = sign_in(&cfg, &acct, Some(&spec)).await?;
    {
        let mut c = db.0.get_conn().await.map_err(|e| format!("db: {e}"))?;
        for q in seed(ep, &db.1, &spec.name, at) {
            c.query_drop(&q)
                .await
                .map_err(|e| format!("seed {q}: {e}"))?;
        }
    }
    bot.enter_world(&spec.name)
        .await
        .map_err(|e| format!("enter_world: {e}"))?;
    let mob = npc_name(i);
    // the first zone-in (the profile, the inventory, the zone's spawns) once the stacks are done sending it
    tokio::time::sleep(Duration::from_secs(3)).await;
    let enter = since(&cap, 0);
    let me_enter = bot.with_model(|m| m.me.id);
    let mut npc = super::walk_to_npc(&mut bot, &mob, 10.0).await?;
    let session = ep.is_session();
    {
        let ids = vec![(0u8, me_enter), (1, npc)];
        let (mine, names): (Vec<u16>, Vec<String>) = (
            ids.iter().map(|i| i.1).collect(),
            vec![spec.name.to_lowercase(), mob.to_lowercase()],
        );
        let mut t = enter;
        t.retain(|e| analyze::about_us(e, &mine, &names));
        let mut w = analyze::record(&Action::Enter, me_enter, t);
        w.ids = ids;
        res.wins.push(w);
    }
    let mut mates: Vec<Mate> = vec![];
    for (k, &class) in ep.mates.iter().enumerate() {
        let spell = ep.mate_spells.get(k).copied().unwrap_or(0);
        mates.push(make_mate(&cfg, ep, i, k, class, ep.level, spell, db, at, &mob).await?);
    }
    // the cleric of `Action::Rez`: level 70 with Resurrection, waiting out of the fight
    let mut cleric = None;
    if ep.actions.contains(&Action::Rez) {
        // (k = 1000: a name and an account no mate has)
        let mut c = make_mate(&cfg, ep, i, 1000, CLERIC, 70, REZ, db, at, &mob).await?;
        walk_away(&mut c.bot, npc).await;
        cleric = Some(c);
    }
    let gems = ep.spells();
    let t0 = Instant::now();
    let mut starts: Vec<(String, f32)> = vec![];
    let before: Vec<u16> = bot.with_model(|m| m.spawns.keys().copied().collect());
    for (n, a) in ep.actions.iter().enumerate() {
        starts.push((a.cell(), t0.elapsed().as_secs_f32()));
        // EQBOT_FUZZ_PROGRESS: each act as it begins (a long session prints nothing else until it is over)
        if std::env::var_os("EQBOT_FUZZ_PROGRESS").is_some() {
            eprintln!(
                "diff_fuzz: at {} {} {n} {} t={:.0}",
                if rust { "Rust" } else { "C++" },
                ep.seed,
                a.cell(),
                t0.elapsed().as_secs_f32()
            );
        }
        // a session's NPC has another id once it respawned (and once the character zoned in again)
        if session && let Some(id) = bot.with_model(|m| find_mob(m, &mob, false)) {
            npc = id;
        }
        let from = mark(&cap);
        for m in mates.iter_mut() {
            m.mark = mark(&m.cap);
        }
        let me_before = u32::from(bot.with_model(|m| m.me.id));
        let mut bound = None;
        let r = if *a == Action::Rez {
            match cleric.as_mut() {
                Some(c) => resurrect(&mut bot, c, &mob)
                    .await
                    .map(|id| bound = Some(id)),
                None => Err("no cleric".into()),
            }
        } else if *a == Action::Reset {
            bot.auto_attack(false);
            walk_away(&mut bot, npc).await;
            let rows = restore(ep, &db.1, &spec.name, at);
            let back = Some((&db.0, rows.as_slice()));
            match rezone(&mut bot, &cap, &cfg, &acct, &spec.name, back).await {
                Ok(()) => super::walk_to_npc(&mut bot, &mob, 10.0).await.map(|_| ()),
                e => e,
            }
        } else {
            do_action(
                &mut bot,
                a,
                me_before,
                u32::from(npc),
                &gems,
                &mob,
                &cap,
                &cfg,
                &spec.name,
                &acct,
                &mates,
                &ep.gear,
            )
            .await
        };
        // a death: give the server the time to send the character home
        let dead = || bot.with_model(|m| m.dead.contains_key(&m.me.id));
        let sent_home = || {
            since(&cap, from)
                .iter()
                .any(|e| !e.sent && e.op == "OP_ZonePlayerToBind")
        };
        let until = std::time::Instant::now() + Duration::from_secs(20);
        while dead() && !sent_home() && std::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        // (a zone-in gives the character another id)
        let me = bot.with_model(|m| m.me.id);
        let t = since(&cap, from);
        // a pet: a spawn that came after the episode began and stands by the character
        let pet = bot.with_model(|m| {
            m.spawns
                .values()
                .find(|s| {
                    s.info.is_npc
                        && !before.contains(&(s.info.id as u16))
                        && ((s.info.x - m.me.x).powi(2) + (s.info.y - m.me.y).powi(2)).sqrt() < 40.0
                })
                .map(|s| s.info.id as u16)
        });
        // (both of our ids: a death and its zone-in inside the window give a new one, and the OP_Death names the old)
        let mut ids = analyze::own_ids(me_before as u16, me);
        ids.push((1, npc));
        ids.extend(pet.map(|p| (2, p)));
        // (the life between a death and its resurrection, and the one who raises)
        ids.extend(bound.map(|b| (0, b)));
        ids.extend(cleric.iter().map(|c| (7, c.bot.with_model(|m| m.me.id))));
        // the merchant that stands by the NPC (its id is in the shop's packets)
        let shop = bot.with_model(|m| {
            m.spawns
                .values()
                .filter(|s| s.info.is_npc && s.info.class == 41)
                .min_by(|a, b| {
                    let d = |s: &eq_bot::model::Spawn| {
                        (s.info.x - m.me.x).powi(2) + (s.info.y - m.me.y).powi(2)
                    };
                    d(a).total_cmp(&d(b))
                })
                .map(|s| s.info.id as u16)
        });
        ids.extend(shop.map(|s| (6, s)));
        // the other characters play in the same zone: what happens to them is not this window
        let (mine, names): (Vec<u16>, Vec<String>) = (
            ids.iter().map(|i| i.1).collect(),
            vec![spec.name.to_lowercase(), mob.to_lowercase()],
        );
        let mut w = analyze::window(a, me_before as u16, &mine, &names, t);
        // what the mates saw (a group buff reaching them, their share of the experience): tokens only
        for mt in &mates {
            let mid = mt.bot.with_model(|m| m.me.id);
            let mut mt_entries = since(&mt.cap, mt.mark);
            let ids = [mid, me, npc];
            let names = [
                mt.name.to_lowercase(),
                spec.name.to_lowercase(),
                mob.to_lowercase(),
            ];
            mt_entries.retain(|e| analyze::about_us(e, &ids, &names));
            analyze::add_mate_tokens(&mut w, analyze::record(a, mid, mt_entries));
        }
        analyze::add_npc_casts(&mut w, npc);
        w.ids = ids;
        // (the mates' ids unify too: a raid's delegate names one by id)
        for (k, mt) in mates.iter().enumerate() {
            w.ids.push((3 + k as u8, mt.bot.with_model(|m| m.me.id)));
        }
        if let Err(e) = r {
            return Err(format!("action {n} ({}): {e}", a.cell()));
        }
        // a dead character does no more (a death is a result like any other: both stacks are compared on it)
        if bot.with_model(|m| m.dead.contains_key(&m.me.id)) {
            w.tokens.insert("died".into());
            res.wins.push(w);
            // a session goes on from the bind point
            if session
                && bot
                    .wait_until(
                        |m| m.zoned_in() && !m.dead.contains_key(&m.me.id),
                        Duration::from_secs(30),
                    )
                    .await
                    .is_ok()
            {
                // back beside the NPC, where the other stack's character stands
                act(&mut bot, Act::Wait(2000)).await;
                if let Some(id) = bot.with_model(|m| find_mob(m, &mob, false)) {
                    approach(&mut bot, id, 10.0).await;
                }
                continue;
            }
            res.died = true;
            return Ok(());
        }
        res.wins.push(w);
    }
    for mt in mates.iter().chain(&cleric) {
        mt.bot.logout();
    }
    // the NPC fights on while the character camps, and a character killed in those 30 s after its last window is a death nobody
    // saw: it walks 200 units straight away from the NPC first (a still NPC does not follow; a live one may)
    bot.auto_attack(false);
    // (EQBOT_FUZZ_NOWALK=1 stays where it is, EQBOT_FUZZ_WAIT=<s> waits before the camp: to watch what a cast leaves behind)
    let walk = std::env::var_os("EQBOT_FUZZ_NOWALK").is_none();
    if let Some(w) = std::env::var("EQBOT_FUZZ_WAIT")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        tokio::time::sleep(Duration::from_secs(w)).await;
    }
    if walk {
        walk_away(&mut bot, npc).await;
    }
    let t_camp = t0.elapsed().as_secs_f32();
    // (the NPC fights on while the character camps: it can die in these 30 s, after the last window)
    let camped = bot.camp(Duration::from_secs(45)).await;
    res.died |= bot.with_model(|m| m.dead.contains_key(&m.me.id));
    // (a dead character may not camp: it died, which is a result)
    if !res.died {
        camped.map_err(|e| format!("camp: {e}"))?;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    // EQBOT_FUZZ_TIMELINE=<seed>: when each action began, when the camp was asked for, and the packets of a cast, a buff, a group,
    // a raid or a trade, per stack, in seconds since the first action (a buff list: the first spell and its ticks)
    if std::env::var("EQBOT_FUZZ_TIMELINE").is_ok_and(|v| v == ep.seed.to_string()) {
        let side = if rust { "Rust" } else { "C++" };
        for (cell, t) in &starts {
            eprintln!("diff_fuzz: tl {side} {} t={t:.1} {cell}", ep.seed);
        }
        eprintln!(
            "diff_fuzz: tl {side} {} t={:.1} camp asked for (end of camp {:.1})",
            ep.seed,
            t_camp,
            t0.elapsed().as_secs_f32()
        );
        let c = cap
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for e in c.iter().filter(|e| e.link == "zone" && !e.sent) {
            let op = eq_bot::diff::trace(std::slice::from_ref(e))
                .pop()
                .map(|x| x.op)
                .unwrap_or_default();
            if op.starts_with("OP_Raid")
                || op.starts_with("OP_Group")
                || matches!(
                    op.as_str(),
                    "OP_CancelTrade"
                        | "OP_PlayerProfile"
                        | "OP_BeginCast"
                        | "OP_InterruptCast"
                        | "OP_Action"
                        | "OP_BuffCreate"
                        | "OP_ManaChange"
                        | "OP_MemorizeSpell"
                        | "OP_RestState"
                )
            {
                let u = |at: usize| {
                    e.body
                        .get(at..at + 4)
                        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                };
                let what = if op == "OP_BuffCreate" {
                    format!(
                        "count {} spell {} ticks {}",
                        e.body.get(9).copied().unwrap_or(0),
                        u(15),
                        u(19)
                    )
                } else {
                    format!("{}", u(0))
                };
                eprintln!(
                    "diff_fuzz: tl {side} {} t={:.1} < {op}:{what}",
                    ep.seed,
                    e.at.saturating_duration_since(t0).as_secs_f32(),
                );
            }
        }
    }
    Ok(())
}

/// 200 units straight away from the NPC, before a camp next to it: a character killed during the 29 s camp is
/// sent to its bind, and the logout the bot sends at the end of the timer is lost there, on both servers.
async fn walk_away(bot: &mut Bot, npc: u16) {
    let (me, at) = bot.with_model(|m| {
        (
            (m.me.x, m.me.y, m.me.z),
            m.spawns
                .get(&npc)
                .map_or((m.me.x, m.me.y), |s| (s.info.x, s.info.y)),
        )
    });
    let away = (me.0 - at.0, me.1 - at.1);
    let len = away.0.hypot(away.1).max(1.0);
    let (x, y) = (me.0 + away.0 / len * 200.0, me.1 + away.1 / len * 200.0);
    let _ = bot
        .move_to_and_wait(x, y, me.2, Duration::from_secs(15))
        .await;
}

/// The world side of a zone change: the server's camp timer ends the session, the same character enters again.
async fn rezone(
    bot: &mut Bot,
    cap: &Capture,
    cfg: &Config,
    acct: &str,
    name: &str,
    restore: Option<(&mysql_async::Pool, &[String])>,
) -> Result<(), String> {
    bot.camp(Duration::from_secs(45))
        .await
        .map_err(|e| format!("camp: {e}"))?;
    tokio::time::sleep(Duration::from_secs(8)).await;
    // (the camp has saved: the rows can be written over)
    if let Some((db, queries)) = restore {
        let mut c = db.get_conn().await.map_err(|e| format!("db: {e}"))?;
        for q in queries {
            c.query_drop(q)
                .await
                .map_err(|e| format!("restore {q}: {e}"))?;
        }
    }
    let mut cfg = cfg.clone();
    cfg.capture = Some(cap.clone());
    cfg.timeout = Duration::from_secs(30);
    let mut b = sign_in(&cfg, acct, None).await?;
    b.enter_world(name)
        .await
        .map_err(|e| format!("enter_world: {e}"))?;
    tokio::time::sleep(Duration::from_secs(3)).await;
    *bot = b;
    Ok(())
}

/// A trade window with the thing of general slot `slot` in it, neither side agreed yet: the first mate, else the merchant
/// (which hands back what it has no use for; the fuzz NPC fights, and C++ answers a trade request of an engaged NPC with
/// nothing, whether it is engaged is a roll). Returns the other party's id and the mate.
async fn offer<'a>(
    bot: &mut Bot,
    mates: &'a [Mate],
    me: u32,
    slot: u32,
) -> Result<(u32, Option<&'a Mate>), String> {
    let (other, mate) = match mates.first() {
        Some(mt) => (
            bot.with_model(|m| m.spawn_by_name(&mt.name).map(|s| s.info.id)),
            Some(mt),
        ),
        None => (nearest_merchant(bot), None),
    };
    let Some(other) = other else {
        return Err("the other party of the trade is not in sight".into());
    };
    let (m0, acks) = (
        mate.map_or(0, |mt| mark(&mt.cap)),
        bot.op_count(eq_rof2::ops::OP_TradeRequestAck),
    );
    bot.trade_request(other);
    match mate {
        Some(mt) => {
            if wait_for(&mt.cap, m0, &["OP_TradeRequest"], Duration::from_secs(5)).await {
                mt.bot.trade_request_ack(me);
            }
        }
        None => {
            // a merchant in a fight does not trade (an area song reaches it): a client has no window to drop an item into, and
            // the stacks handle a move there differently (the port keeps the item on the cursor, the C++ summons it again)
            if !bot
                .wait_op(
                    eq_rof2::ops::OP_TradeRequestAck,
                    acks,
                    Duration::from_secs(5),
                )
                .await
            {
                return Ok((other, mate));
            }
        }
    }
    act(bot, Act::Wait(600)).await;
    // with something already on the cursor (a summoned item) a client picks up nothing: what it holds would go into
    // the window, and a no-drop item there is a kick
    if bot.with_model(|m| m.inv.contains_key(&33)) {
        return Ok((other, mate));
    }
    bot.move_item_slot(slot, 33, 0);
    act(bot, Act::Wait(600)).await;
    bot.move_item_slot(33, 3000, 0);
    act(bot, Act::Wait(600)).await;
    Ok((other, mate))
}

/// The merchant (class 41) nearest to the character: the episode's own, 8 units from its NPC.
fn nearest_merchant(bot: &Bot) -> Option<u32> {
    bot.with_model(|m| {
        let me = m.me.clone();
        m.spawns
            .values()
            .filter(|s| s.info.is_npc && s.info.class == 41)
            .min_by(|a, b| {
                let d = |s: &eq_bot::model::Spawn| {
                    (s.info.x - me.x).powi(2) + (s.info.y - me.y).powi(2)
                };
                d(a).total_cmp(&d(b))
            })
            .map(|s| s.info.id)
    })
}

/// The NPC named `mob` in the zone: the live one, or its corpse.
fn find_mob(m: &eq_bot::model::Model, mob: &str, corpse: bool) -> Option<u16> {
    let want = mob.to_lowercase();
    m.spawns
        .iter()
        .find(|(id, s)| {
            let name = s.info.name.to_lowercase();
            name.contains(&want) && (m.dead.contains_key(id) || name.contains("corpse")) == corpse
        })
        .map(|s| *s.0)
}

/// Walks there; a walk that does not arrive is not an error (both stacks' windows tell).
async fn go(bot: &mut Bot, (x, y, z): (f32, f32, f32)) {
    let far = bot.with_model(|m| (x - m.me.x).hypot(y - m.me.y));
    let limit = Duration::from_secs_f32(far / 28.0 + 15.0);
    if let Err(e) = bot.move_to_and_wait(x, y, z, limit).await {
        eprintln!("diff_fuzz: walk: {e}");
    }
}

/// Walks to `gap` short of the spawn and faces it.
async fn approach(bot: &mut Bot, id: u16, gap: f32) {
    let at = bot.with_model(|m| {
        m.spawns.get(&id).map(|s| {
            let (x, y) = super::stand_before((m.me.x, m.me.y), (s.info.x, s.info.y), gap);
            ((x, y, s.info.z), (s.info.x, s.info.y))
        })
    });
    if let Some((stand, npc)) = at {
        go(bot, stand).await;
        bot.face(npc.0, npc.1);
    }
}

/// The client reports a fall that kills (EnvDamage2_Struct: id, damage at 6, type at 26, 0xFFFF at 33).
async fn fall(bot: &mut Bot, me: u32) {
    let mut fall = [0u8; 39];
    fall[..4].copy_from_slice(&me.to_le_bytes());
    fall[6..10].copy_from_slice(&1_000_000u32.to_le_bytes());
    fall[26] = 0xFC;
    fall[33..35].fill(0xFF);
    bot.send_raw(eq_rof2::ops::OP_EnvDamage, fall.to_vec());
    act(bot, Act::Wait(8000)).await;
}

const CLERIC: u32 = 2;
/// Resurrection.
const REZ: u32 = 392;

/// A death by a fall, the cleric's Resurrection on the corpse, the offer accepted and the corpse looted. The id the
/// character had in between, at its bind point. An offer that never comes is a result, not an error: the windows tell.
async fn resurrect(bot: &mut Bot, cleric: &mut Mate, mob: &str) -> Result<u16, String> {
    // (the dying entity keeps its id as the corpse)
    let corpse = bot.with_model(|m| m.me.id);
    fall(bot, u32::from(corpse)).await;
    bot.wait_until(
        |m| m.zoned_in() && !m.dead.contains_key(&m.me.id),
        Duration::from_secs(30),
    )
    .await
    .map_err(|e| format!("not back from death: {e}"))?;
    act(bot, Act::Wait(2000)).await;
    let bound = bot.with_model(|m| m.me.id);
    let c = &mut cleric.bot;
    c.wait_until(|m| m.spawns.contains_key(&corpse), Duration::from_secs(10))
        .await
        .map_err(|e| format!("the cleric does not see the corpse: {e}"))?;
    approach(c, corpse, 10.0).await;
    let offers = bot.op_count(eq_rof2::ops::OP_RezzRequest);
    let mut offered = false;
    // a cast can fizzle or be hit off: a few tries
    for _ in 0..4 {
        c.target_id(corpse);
        tokio::time::sleep(Duration::from_millis(500)).await;
        c.cast_spell(REZ, u32::from(corpse), 0);
        offered = bot
            .wait_op(
                eq_rof2::ops::OP_RezzRequest,
                offers,
                Duration::from_secs(16),
            )
            .await;
        if offered {
            break;
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    if let Some(npc) = c.with_model(|m| find_mob(m, mob, false)) {
        walk_away(c, npc).await;
    }
    let mut answer = bot.with_model(|m| m.last_rezz_request.clone());
    if offered && answer.len() >= 228 {
        // RoF2 Resurrect_Struct: action at 224
        answer[224..228].copy_from_slice(&1u32.to_le_bytes());
        bot.send_raw(eq_rof2::ops::OP_RezzAnswer, answer);
        tokio::time::sleep(Duration::from_secs(2)).await;
        bot.wait_until(|m| m.zoned_in(), Duration::from_secs(30))
            .await
            .map_err(|e| format!("not back at the corpse: {e}"))?;
        act(bot, Act::Wait(2000)).await;
        bot.loot_request(u32::from(corpse));
        act(bot, Act::Wait(800)).await;
        for slot in 23..31 {
            bot.loot_item(u32::from(corpse), slot);
            act(bot, Act::Wait(300)).await;
        }
        bot.end_loot(u32::from(corpse));
        act(bot, Act::Wait(600)).await;
    }
    if let Some(id) = bot.with_model(|m| find_mob(m, mob, false)) {
        approach(bot, id, 10.0).await;
    }
    Ok(bound)
}

#[allow(clippy::too_many_arguments)]
async fn do_action(
    bot: &mut Bot,
    a: &Action,
    me: u32,
    npc: u32,
    gems: &[u32],
    mob: &str,
    cap: &Capture,
    cfg: &Config,
    name: &str,
    acct: &str,
    mates: &[Mate],
    gear: &[(u8, u32)],
) -> Result<(), String> {
    let alive = |b: &Bot| b.with_model(|m| m.spawns.contains_key(&(npc as u16)));
    let spell_wait = |s: u32| {
        let (_, cast, rec) = lock(&SPELLS).get(&s).copied().unwrap_or((5, 3000, 1000));
        // (the whole of a long cast and its recovery: no cap, or the landing packets cross into the next window)
        u64::from(cast + rec + 1500)
    };
    match a {
        // episode() does these: they need the database, the cleric or the chat server
        Action::Reset | Action::Rez => {}
        Action::Melee(secs) => {
            let end = Instant::now() + Duration::from_secs(u64::from(*secs));
            bot.target_id(npc as u16);
            tokio::time::sleep(Duration::from_millis(300)).await;
            bot.auto_attack(true);
            while Instant::now() < end && alive(bot) {
                // chase: walk to where it is now, or stop and face it
                if let Some((x, y, z)) = bot.with_model(|m| {
                    m.spawns
                        .get(&(npc as u16))
                        .map(|s| (s.info.x, s.info.y, s.info.z))
                }) {
                    let (sx, sy) =
                        bot.with_model(|m| super::stand_before((m.me.x, m.me.y), (x, y), 1.5));
                    let here = bot.with_model(|m| (m.me.x, m.me.y));
                    if (sx - here.0).hypot(sy - here.1) > 0.1 {
                        bot.move_to(sx, sy, z);
                    } else {
                        bot.stop();
                        bot.face(x, y);
                    }
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            bot.auto_attack(false);
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
        Action::Cast(s) | Action::Buff(s) | Action::Pet(s) => {
            let gem = gems.iter().position(|g| g == s).unwrap_or(0) as u32;
            let (target_type, ..) = lock(&SPELLS).get(s).copied().unwrap_or((5, 0, 0));
            let on = if matches!(a, Action::Cast(_)) && target_type != 6 {
                npc
            } else {
                me
            };
            act(bot, Act::Target(on as u16)).await;
            act(bot, Act::Wait(300)).await;
            act(bot, Act::Cast(*s, on, gem)).await;
            act(bot, Act::Wait(spell_wait(*s))).await;
        }
        Action::Skill(skill) => {
            let (nx, ny) = bot
                .with_model(|m| m.spawns.get(&(npc as u16)).map(|s| (s.info.x, s.info.y)))
                .unwrap_or_default();
            bot.face(nx, ny);
            bot.target_id(npc as u16);
            tokio::time::sleep(Duration::from_millis(400)).await;
            let body = [npc, 100, *skill]
                .iter()
                .flat_map(|n| n.to_le_bytes())
                .collect();
            bot.send_raw(eq_rof2::ops::OP_CombatAbility, body);
            tokio::time::sleep(Duration::from_millis(1200)).await;
        }
        Action::PetCmd(c) => {
            bot.pet_command(*c, if *c == 2 { npc } else { 0 });
            tokio::time::sleep(Duration::from_millis(1000)).await;
        }
        Action::Sit => {
            act(bot, Act::Sit(true)).await;
            tokio::time::sleep(Duration::from_millis(900)).await;
        }
        Action::Stand => {
            act(bot, Act::Sit(false)).await;
            tokio::time::sleep(Duration::from_millis(900)).await;
        }
        Action::Med(secs) => {
            act(bot, Act::Sit(true)).await;
            tokio::time::sleep(Duration::from_secs(u64::from(*secs))).await;
        }
        Action::Click(slot) => {
            // the worn item's click effect: at the NPC, or at itself when the spell can only target the caster
            let item = gear.iter().find(|g| g.0 == *slot).map_or(0, |g| g.1);
            let spell = lock(&CLICKS).get(&item).copied().unwrap_or(0);
            let (target_type, cast, rec) = lock(&SPELLS)
                .get(&spell)
                .copied()
                .unwrap_or((5, 3000, 1000));
            let on = if target_type == 6 { me } else { npc };
            act(bot, Act::Target(on as u16)).await;
            act(bot, Act::Wait(300)).await;
            act(bot, Act::Click(on, i16::from(*slot))).await;
            act(bot, Act::Wait(u64::from(cast + rec + 1500))).await;
        }
        Action::Group => {
            for mt in mates {
                // the invite reaches the mate, then the leader hears of the join (a stack that never answers costs 5 s). A mate
                // that was not invited (a raid member: both stacks refuse) does not follow: a bare OP_GroupFollow is not a
                // client's act, and the Rust zone refuses it on purpose
                let (m0, l0) = (mark(&mt.cap), mark(cap));
                bot.group_invite(&mt.name);
                if wait_for(&mt.cap, m0, &["OP_GroupInvite"], Duration::from_secs(5)).await {
                    mt.bot.group_accept(name);
                    wait_for(
                        cap,
                        l0,
                        &["OP_GroupFollow", "OP_GroupUpdateB"],
                        Duration::from_secs(5),
                    )
                    .await;
                }
            }
        }
        Action::Disband => {
            let l0 = mark(cap);
            bot.group_disband();
            wait_for(
                cap,
                l0,
                &["OP_GroupDisbandYou", "OP_GroupUpdateB", "OP_GroupUpdate"],
                Duration::from_secs(3),
            )
            .await;
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        Action::Trade(slot) => {
            let (other, mate) = offer(bot, mates, me, *slot).await?;
            let done = bot.op_count(eq_rof2::ops::OP_FinishTrade);
            bot.trade_accept(other);
            act(bot, Act::Wait(600)).await;
            if let Some(mt) = mate {
                mt.bot.trade_accept(me);
            }
            bot.wait_op(eq_rof2::ops::OP_FinishTrade, done, Duration::from_secs(5))
                .await;
            act(bot, Act::Wait(1000)).await;
        }
        Action::Cut(code) => {
            let (what, how) = (code / 10, code % 10);
            // the window
            let mut trade = None;
            let mut shop = None;
            match what {
                episode::CUT_CAST => {
                    if let Some(&spell) = gems.first() {
                        bot.target_id(npc as u16);
                        tokio::time::sleep(Duration::from_millis(400)).await;
                        bot.cast_spell(spell, npc, 0);
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                }
                episode::CUT_TRADE => {
                    let slot = gear.iter().find(|g| g.0 >= 23).map(|g| u32::from(g.0));
                    trade = Some(offer(bot, mates, me, slot.ok_or("nothing to hand over")?).await?);
                }
                _ => {
                    let id = nearest_merchant(bot).ok_or("no merchant")?;
                    act(bot, Act::Target(id as u16)).await;
                    act(bot, Act::Wait(400)).await;
                    bot.open_shop(id);
                    act(bot, Act::Wait(1200)).await;
                    bot.buy_item(id, 1);
                    act(bot, Act::Wait(1000)).await;
                    shop = Some(id);
                }
            }
            // the cut
            match how {
                episode::CUT_DIE => {
                    fall(bot, me).await;
                }
                episode::CUT_CAMP => rezone(bot, cap, cfg, acct, name, None).await?,
                _ => {
                    bot.send_raw(eq_rof2::ops::OP_FeignDeath, vec![]);
                    act(bot, Act::Wait(1500)).await;
                }
            }
            // what a client still sends for the window it had (after a camp there is none)
            if how != episode::CUT_CAMP {
                if let Some((other, mate)) = trade {
                    bot.trade_accept(other);
                    act(bot, Act::Wait(600)).await;
                    if let Some(mt) = mate {
                        mt.bot.trade_accept(me);
                    }
                }
                if let Some(id) = shop {
                    bot.buy_item(id, 1);
                    act(bot, Act::Wait(800)).await;
                    bot.close_shop();
                }
            }
            act(bot, Act::Wait(1500)).await;
        }
        Action::Disc(spell) => {
            let (target_type, ..) = lock(&SPELLS).get(spell).copied().unwrap_or((6, 0, 0));
            let on = if target_type == 5 || target_type == 1 {
                npc
            } else {
                me
            };
            act(bot, Act::Target(on as u16)).await;
            act(bot, Act::Wait(300)).await;
            // the discipline slot of CastingSlot (emu_constants.h:421)
            act(bot, Act::Cast(*spell, on, 23)).await;
            act(bot, Act::Wait(spell_wait(*spell))).await;
        }
        Action::MateCast(spell) => {
            let Some(mt) = mates.iter().find(|m| m.spell == *spell) else {
                return Err("no mate has the spell".into());
            };
            // it faces the leader and casts the gem it has the spell in
            mt.bot.target_id(me as u16);
            tokio::time::sleep(Duration::from_millis(400)).await;
            mt.bot.cast_spell(*spell, me, 0);
            tokio::time::sleep(Duration::from_millis(spell_wait(*spell))).await;
        }
        // (the harness's own window, never an act of an episode)
        Action::Enter => {}
        Action::Walk(n) => {
            let angle = *n as f32 * std::f32::consts::FRAC_PI_4;
            let (x, y, z) = bot.with_model(|m| {
                m.spawns
                    .get(&(npc as u16))
                    .map_or((m.me.x, m.me.y, m.me.z), |s| (s.info.x, s.info.y, s.info.z))
            });
            go(bot, (x + 40.0 * angle.cos(), y + 40.0 * angle.sin(), z)).await;
        }
        Action::Consider => {
            // RoF2 Consider_Struct: who asks, about whom
            let mut b = vec![0u8; 20];
            b[..4].copy_from_slice(&me.to_le_bytes());
            b[4..8].copy_from_slice(&npc.to_le_bytes());
            bot.send_raw(eq_rof2::ops::OP_Consider, b);
            act(bot, Act::Wait(1000)).await;
        }
        Action::Loot => {
            if let Some(c) = bot.with_model(|m| find_mob(m, mob, true)) {
                approach(bot, c, 5.0).await;
                act(bot, Act::Target(c)).await;
                bot.loot_request(u32::from(c));
                act(bot, Act::Wait(1200)).await;
                for slot in 23..27 {
                    bot.loot_item(u32::from(c), slot);
                    act(bot, Act::Wait(300)).await;
                }
                bot.end_loot(u32::from(c));
                act(bot, Act::Wait(600)).await;
            }
        }
        Action::Die => {
            fall(bot, me).await;
            let back = bot.wait_until(
                |m| m.zoned_in() && !m.dead.contains_key(&m.me.id),
                Duration::from_secs(30),
            );
            if let Err(e) = back.await {
                eprintln!("diff_fuzz: not back from death: {e}");
            }
            act(bot, Act::Wait(2000)).await;
            if let Some(id) = bot.with_model(|m| find_mob(m, mob, false)) {
                approach(bot, id, 10.0).await;
            }
        }
        Action::Talk(n) => {
            let (who, lines) = TALK[*n as usize % TALK.len()];
            // the nearest of that name: every episode of a batch has its own
            let near = bot.with_model(|m| {
                let d = |s: &eq_bot::model::Spawn| (s.info.x - m.me.x).hypot(s.info.y - m.me.y);
                m.spawns
                    .values()
                    .filter(|s| s.info.name.starts_with(who))
                    .min_by(|a, b| d(a).total_cmp(&d(b)))
                    .map(|s| s.info.id as u16)
            });
            let id = near.ok_or_else(|| format!("no {who} in sight"))?;
            approach(bot, id, 5.0).await;
            act(bot, Act::Target(id)).await;
            act(bot, Act::Wait(300)).await;
            for line in lines {
                bot.say(line);
                act(bot, Act::Wait(1500)).await;
            }
            // (Baxok's book)
            if bot.with_model(|m| m.inv.contains_key(&33)) {
                bot.destroy_cursor();
                act(bot, Act::Wait(600)).await;
            }
        }
        Action::Forage => {
            bot.send_raw(eq_rof2::ops::OP_Forage, vec![]);
            act(bot, Act::Wait(1500)).await;
        }
        Action::Fish => {
            // general slot 31 (the session's pole) and the primary hand
            bot.move_item((0, 31), (0, 13), 0);
            act(bot, Act::Wait(500)).await;
            bot.send_raw(eq_rof2::ops::OP_Fishing, vec![]);
            act(bot, Act::Wait(1500)).await;
            bot.move_item((0, 13), (0, 31), 0);
            act(bot, Act::Wait(500)).await;
        }
        Action::Craft => {
            bot.send_raw(
                eq_rof2::ops::OP_TradeSkillCombine,
                eq_bot::wire::combine(i16::from(KIT.0)),
            );
            act(bot, Act::Wait(1000)).await;
            // the result off the cursor, into the slot the kit's neighbour leaves free
            if bot.with_model(|m| m.inv.contains_key(&33) && !m.inv.contains_key(&29)) {
                bot.move_item_slot(33, 29, 1);
                act(bot, Act::Wait(500)).await;
            }
        }
        Action::Door(n) => {
            let back = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
            // one of the four nearest doors that does not teleport (only the episode's zone is booted)
            let door = bot.with_model(|m| {
                let d = |x: f32, y: f32| (x - m.me.x).hypot(y - m.me.y);
                let mut all: Vec<_> = m
                    .doors
                    .values()
                    .filter(|o| !matches!(o.open_type, 57 | 58))
                    .map(|o| (d(o.x, o.y), o.id, (o.x, o.y, o.z)))
                    .collect();
                all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                all.truncate(4);
                all.get(*n as usize % all.len().max(1)).copied()
            });
            if let Some((far, id, at)) = door
                && far < 600.0
            {
                go(bot, at).await;
                bot.click_door(id);
                act(bot, Act::Wait(1500)).await;
                go(bot, back).await;
            }
        }
        Action::Shop(n) => {
            // the merchant that stands next to the NPC (class 41, the nearest)
            let shop = nearest_merchant(bot).ok_or("no merchant")?;
            act(bot, Act::Target(shop as u16)).await;
            act(bot, Act::Wait(400)).await;
            bot.open_shop(shop);
            act(bot, Act::Wait(1200)).await;
            bot.buy_item(shop, *n);
            act(bot, Act::Wait(1000)).await;
            // what came of the buy lands in the first free bag slot
            bot.sell_item(shop, 23);
            act(bot, Act::Wait(1000)).await;
            if *n >= 5
                && let Some((slot, _)) = gear.first()
            {
                bot.sell_item(shop, u32::from(*slot));
                act(bot, Act::Wait(1000)).await;
            }
            bot.close_shop();
            act(bot, Act::Wait(700)).await;
        }
        Action::Raid => {
            for mt in mates {
                // the invite reaches the mate (OP_RaidUpdate, action 20), then the leader hears of the join
                let (m0, l0) = (mark(&mt.cap), mark(cap));
                bot.raid_invite(&mt.name);
                if wait_for(&mt.cap, m0, &["OP_RaidUpdate"], Duration::from_secs(5)).await {
                    mt.bot.raid_accept(name);
                    wait_for(cap, l0, &["OP_RaidUpdate"], Duration::from_secs(5)).await;
                }
            }
        }
        Action::Lead(n) => {
            let first = mates.first().map(|m| m.name.clone()).unwrap_or_default();
            let l0 = mark(cap);
            match n {
                1 => bot.raid_move(&first, 2),
                2 => bot.raid_delegate_assist(&first),
                3 | 5 => {
                    act(bot, Act::Target(npc as u16)).await;
                    act(bot, Act::Wait(300)).await;
                    if *n == 3 {
                        bot.raid_mark_npc(1);
                    } else {
                        bot.group_mark_npc(1);
                    }
                }
                4 => bot.group_role(&first, 1, 1),
                6 => bot.group_say("fuzz hello"),
                _ => bot.raid_say("fuzz hello"),
            }
            wait_for(
                cap,
                l0,
                &[
                    "OP_RaidUpdate",
                    "OP_GroupRoles",
                    "OP_ChannelMessage",
                    "OP_GroupUpdateB",
                    "OP_DoGroupLeadershipAbility",
                    "OP_RaidClearNPCMarks",
                ],
                Duration::from_secs(2),
            )
            .await;
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Action::Cross => {
            // next to the NPC: the line on its spot is then the closest one
            if let Some(id) = bot.with_model(|m| find_mob(m, mob, false)) {
                approach(bot, id, 10.0).await;
            }
            let (home, dest) = super::diff_zoning::zone_ids(bot)?;
            for zone in [dest, home] {
                bot.zone_to(zone, 0);
                super::diff_zoning::in_zone(bot, zone, 0, 60).await?;
            }
        }
        Action::Zone => {
            let at = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
            bot.auto_attack(false);
            walk_away(bot, npc as u16).await;
            rezone(bot, cap, cfg, acct, name, None).await?;
            // the later actions need the same range again
            go(bot, at).await;
            let _ = mob;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// the result of a batch
// ---------------------------------------------------------------------------------------------------------------------

/// Called once both stacks ran: pairs the results and keeps them. It never fails the test: what differs is the report's.
pub fn asserts(cpp_err: &Option<String>, rust_err: &Option<String>) {
    let eps = std::mem::take(&mut *lock(&BATCH));
    let mut r = std::mem::take(&mut *lock(&RESULTS));
    let (rust, cpp) = (std::mem::take(&mut r[1]), std::mem::take(&mut r[0]));
    eprintln!(
        "diff_fuzz: batch of {}: C++ {} results (error {cpp_err:?}), Rust {} results (error {rust_err:?})",
        eps.len(),
        cpp.len(),
        rust.len()
    );
    let mut pairs = lock(&PAIRS);
    for (k, ep) in eps.into_iter().enumerate() {
        let none = || EpRes {
            err: Some("the stack gave no result".into()),
            ..EpRes::default()
        };
        let p = Pair {
            ep,
            cpp: cpp.get(k).cloned().unwrap_or_else(none),
            rust: rust.get(k).cloned().unwrap_or_else(none),
        };
        eprintln!(
            "diff_fuzz: seed {} {}: {} actions, C++ {} windows {:?}, Rust {} windows {:?}",
            p.ep.seed,
            if p.ok() { "ok" } else { "failed" },
            p.ep.actions.len(),
            p.cpp.wins.len(),
            p.cpp.err,
            p.rust.wins.len(),
            p.rust.err
        );
        if std::env::var("EQBOT_FUZZ_DEBUG").is_ok() {
            eprintln!(
                "diff_fuzz:   rows C++ {:?} Rust {:?}",
                p.cpp.rows, p.rust.rows
            );
            for (side, r) in [("C++", &p.cpp), ("Rust", &p.rust)] {
                for (i, w) in r.wins.iter().enumerate() {
                    eprintln!(
                        "diff_fuzz:   {side} {i} {}: {:?} swings {:?}",
                        w.cell, w.tokens, w.swings
                    );
                    // the packets of a raid or group window in order: op and the first word (the raid action)
                    let seq: Vec<String> = w
                        .entries
                        .iter()
                        .filter(|e| e.op.starts_with("OP_Raid") || e.op.starts_with("OP_Group"))
                        .map(|e| {
                            let a = e
                                .body
                                .get(..4)
                                .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                            format!("{}:{a}", e.op.trim_start_matches("OP_"))
                        })
                        .collect();
                    if !seq.is_empty() {
                        eprintln!("diff_fuzz:     seq {side} {i} {seq:?}");
                    }
                    for e in w.entries.iter().filter(|e| e.op == "OP_InterruptCast") {
                        let h: String =
                            e.body.iter().take(40).map(|b| format!("{b:02x}")).collect();
                        eprintln!("diff_fuzz:     interrupt {side} {i} {h}");
                    }
                }
            }
        }
        pairs.push(p);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// the driver
// ---------------------------------------------------------------------------------------------------------------------

fn env_u64(k: &str, d: u64) -> u64 {
    std::env::var(k)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(d)
}

/// One batch through the whole `diff_cpp` scenario; false when it blew up before the results were kept.
fn run_batch(eps: Vec<Episode>) -> bool {
    *lock(&BATCH) = eps;
    *lock(&RESULTS) = [vec![], vec![]];
    let r = std::panic::catch_unwind(|| super::agree_class_seeded("fuzz", 0));
    if let Err(e) = r {
        let why = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        eprintln!("diff_fuzz: the batch failed: {why}");
        lock(&BATCH).clear();
        return false;
    }
    true
}

fn known() -> Vec<(String, String)> {
    analyze::parse_known(include_str!("known.tsv")).expect("known.tsv")
}

fn masks() -> Vec<eq_bot::diff::Mask> {
    let mut m = super::masks();
    m.extend(super::diff_melee::masks());
    // byte ranges, not known.tsv lines: a line keyed by the first differing byte would hide everything after it too
    let range = |op, from, len, why| eq_bot::diff::Mask {
        op,
        from,
        len,
        after_name: false,
        custom: None,
        why,
    };
    m.extend([
        range(
            "OP_Action",
            18,
            4,
            "hit_heading: the stacks' characters stand a fraction of a unit apart",
        ),
        range(
            "OP_Death",
            24,
            4,
            "the damage of the blow that killed: a roll",
        ),
        // (944, 4616 and 13313 are compared at the first zone-in: `analyze::after_camp_only`)
        range("OP_PlayerProfile", 944, 4, "mana after a fight and a camp"),
        range(
            "OP_PlayerProfile",
            4616,
            400,
            "the skills: every cast and swing rolls a skill-up",
        ),
        range(
            "OP_PlayerProfile",
            13313,
            8,
            "thirst and hunger: the stamina timer has ticked a different number of times",
        ),
        range(
            "OP_PlayerProfile",
            14360,
            4,
            "minutes played: the sessions are not as long",
        ),
        range(
            "OP_PlayerProfile",
            15731,
            4,
            "the character id: each stack counts its own",
        ),
        eq_bot::diff::Mask {
            custom: Some(corpse_number),
            ..range("OP_RezzRequest", 0, 0, "the corpse's entity id in its name")
        },
        eq_bot::diff::Mask {
            custom: Some(reuse_seconds),
            ..range(
                "OP_LinkedReuse",
                0,
                0,
                "timestamps of each server's clock: end - start is compared",
            )
        },
    ]);
    m
}

/// `LinkedSpellReuseTimer_Struct` (timer id, end time, start time): the times become the seconds between them.
/// Resurrect_Struct.corpse_name ("<name>'s corpse<entity id>", zone/corpse.cpp CalcCorpseName): each stack numbers
/// its own entities.
fn corpse_number(b: &mut [u8]) {
    for c in b.iter_mut().skip(160).take(64) {
        if c.is_ascii_digit() {
            *c = b'0';
        }
    }
}

fn reuse_seconds(b: &mut [u8]) {
    if b.len() == 12 {
        let at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let seconds = at(4).wrapping_sub(at(8));
        b[4..8].copy_from_slice(&seconds.to_le_bytes());
        b[8..12].fill(0);
    }
}

fn current(run: &report::Run) {
    let pairs = lock(&PAIRS).clone();
    let out = std::env::var("EQBOT_FUZZ_OUT").unwrap_or_else(|_| "target/fuzz".into());
    if let Err(e) = report::write(
        std::path::Path::new(&out),
        &pairs,
        &masks(),
        super::UNORDERED,
        &known(),
        run,
    ) {
        eprintln!("diff_fuzz: the report: {e}");
    }
}

/// The shards of a night added up: every `tallies.json` under `EQBOT_FUZZ_MERGE` is summed and the rates and means are tested
/// on the sums (a cell that is too thin in one shard may have enough in three). Writes `merged.md` into that folder.
/// `EQBOT_FUZZ_SHARDS` ("[1, 2, 3]") names the shards that ran: it fails when one of them left no episodes.
#[test]
fn diff_fuzz_merge() {
    let Ok(dir) = std::env::var("EQBOT_FUZZ_MERGE") else {
        return;
    };
    let shards: Vec<u64> = std::env::var("EQBOT_FUZZ_SHARDS").map_or(vec![], |s| {
        serde_json::from_str(&s).expect("EQBOT_FUZZ_SHARDS: a list of shard numbers")
    });
    if let Err(e) = merge(std::path::Path::new(&dir), &shards) {
        panic!("diff_fuzz: {e}");
    }
}

fn merge(dir: &std::path::Path, shards: &[u64]) -> Result<(), String> {
    let mut missing: std::collections::BTreeSet<u64> = shards.iter().copied().collect();
    let mut reports = 0;
    // [still NPCs, live NPCs]: the two kinds of shard are different populations, summed apart
    let mut modes = [
        (analyze::Tallies::new(), analyze::Tallies::new(), 0),
        (analyze::Tallies::new(), analyze::Tallies::new(), 0),
    ];
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for f in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = f.path();
            if p.is_dir() {
                todo.push(p);
            } else if p.file_name().is_some_and(|n| n == "tallies.json") {
                let j: serde_json::Value = std::fs::read_to_string(&p)
                    .map_err(|e| e.to_string())
                    .and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
                    .map_err(|e| format!("{}: {e}", p.display()))?;
                // a shard that ran no episode has a file and nothing in it
                if j["cpp"].as_object().is_none_or(serde_json::Map::is_empty) {
                    continue;
                }
                reports += 1;
                if let Some(s) = j["shard"].as_u64() {
                    missing.remove(&s);
                }
                let mode = &mut modes[usize::from(j["live"].as_bool().unwrap_or(false))];
                for (side, into) in [("cpp", &mut mode.0), ("rust", &mut mode.1)] {
                    let t: BTreeMap<String, analyze::Tally> =
                        serde_json::from_value(j[side].clone()).unwrap();
                    let bad = analyze::add_tallies(into, &t);
                    assert_eq!(
                        bad,
                        0,
                        "{}: keys that are not `cell TAB metric`",
                        p.display()
                    );
                }
                mode.2 += 1;
            }
        }
    }
    let n = |t: &analyze::Tallies| {
        t.get(&("episode:*".to_string(), "windows".to_string()))
            .map_or(0, |t| t.n)
    };
    let (mut md, known) = (String::new(), known());
    let no_report = if reports == 0 && missing.is_empty() {
        Some(format!("no tallies.json under {}", dir.display()))
    } else if missing.is_empty() {
        None
    } else {
        let list: Vec<String> = missing.iter().map(u64::to_string).collect();
        Some(format!(
            "no report from shard {}: see that shard's job",
            list.join(", ")
        ))
    };
    if let Some(e) = &no_report {
        md.push_str(&format!("**{e}**\n\n"));
    }
    let mut known_hits = String::new();
    for (live, (a, b, shards)) in modes.iter().enumerate() {
        if *shards == 0 {
            continue;
        }
        md.push_str(&format!(
            "# Fuzz rates of {shards} {} shards\n\n{} episodes on the C++ stack, {} on the Rust stack.\n\n",
            if live == 1 { "live" } else { "still" },
            n(a),
            n(b)
        ));
        for s in analyze::stats_of(a, b) {
            match known
                .iter()
                .find(|(p, _)| analyze::glob(p, &analyze::stat_sig(&s)))
            {
                Some((_, why)) => known_hits.push_str(&format!("- {} ({why})\n", s.line())),
                None => md.push_str(&format!("- {}\n", s.line())),
            }
        }
        md.push('\n');
    }
    md.push_str("## Known differences (not reported)\n\n");
    md.push_str(&known_hits);
    // (with no artifact to download the folder is not there)
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(dir.join("merged.md"), &md))
        .map_err(|e| format!("{}: merged.md: {e}", dir.display()))?;
    eprintln!("{md}");
    no_report.map_or(Ok(()), Err)
}

#[test]
fn diff_fuzz_run() {
    fuzz(0, 90, 24);
}

/// The five-minute run of Acceptance: one short play session (FUZZ.md, "Play sessions").
#[test]
fn diff_fuzz_sessions_run() {
    fuzz(4, 5, 1);
}

/// The fuzzer: batches of episodes (of play sessions of `session` or more acts, if not 0) for `minutes`; each is a
/// default that its `EQBOT_FUZZ_*` variable replaces.
fn fuzz(session: u64, minutes: u64, batch: u64) {
    if std::env::var("EQBOT_FUZZ").is_err() {
        eprintln!("EQBOT_FUZZ not set: skipping the fuzzer");
        return;
    }
    let (Ok(dir), Ok(_), Ok(_)) = (
        std::env::var("EQEMU_SERVER_DIR"),
        std::env::var("EQBOT_CPP_BIN"),
        std::env::var("EQBOT_CPP_SRC"),
    ) else {
        eprintln!(
            "EQEMU_SERVER_DIR, EQBOT_CPP_BIN and EQBOT_CPP_SRC not all set, skipping the fuzzer"
        );
        return;
    };
    // (`diff_cpp` writes its own report next to `EQBOT_DIFF_OUT` and needs the folder)
    let out = std::env::var("EQBOT_FUZZ_OUT").unwrap_or_else(|_| "target/fuzz".into());
    std::fs::create_dir_all(&out).expect("the report folder");
    let started = Instant::now();
    let budget = Duration::from_secs(60 * env_u64("EQBOT_FUZZ_MINUTES", minutes));
    ONE_MAX.store(budget.as_secs(), Ordering::Relaxed);
    let (base, size) = (
        env_u64("EQBOT_FUZZ_SEED", 1),
        env_u64("EQBOT_FUZZ_BATCH", batch),
    );
    let creds = super::creds(&dir);
    let cat = rust_world::run_big_stack(async move {
        let p = super::pool(&creds, &creds.db);
        let cat = load_catalog(&p).await;
        p.disconnect().await.ok();
        cat
    })
    .expect("the catalog");
    eprintln!(
        "diff_fuzz: {} classes, {} NPC types, base seed {base}, batch of {size}, {} minutes",
        cat.classes.len(),
        cat.npcs.len(),
        budget.as_secs() / 60
    );
    let mut run = report::Run {
        base_seed: base,
        live: live(),
        ..report::Run::default()
    };
    // replay: the episodes of a file, once
    if let Ok(f) = std::env::var("EQBOT_FUZZ_REPLAY") {
        let eps = Episode::parse_all(&std::fs::read_to_string(&f).expect("the replay file"))
            .expect("a replay file");
        run.batches += usize::from(run_batch(eps));
        current(&run);
        let share = analyze::share(&lock(&PAIRS));
        assert_compared(("the replay".into(), share), || None);
        return;
    }
    let (mut next, mut slowest) = (base, Duration::ZERO);
    let episodes = |from: u64| -> Vec<Episode> {
        (0..size)
            // (EQBOT_FUZZ_SESSION=<n>: play sessions of n acts instead of short episodes)
            .filter_map(|k| match env_u64("EQBOT_FUZZ_SESSION", session) {
                0 => episode::generate(from + k, &cat),
                n => episode::session(from + k, &cat, n as usize),
            })
            .collect()
    };
    // the last fifth of the time is for shrinking
    while started.elapsed() + slowest < budget.mul_f64(0.8) {
        let eps = episodes(next);
        next += size;
        let t = Instant::now();
        if run_batch(eps) {
            run.batches += 1;
        } else {
            run.harness_errors += 1;
        }
        slowest = slowest.max(t.elapsed());
        current(&run);
        // a stack that cannot run anything is a harness error, not a finding
        if run.batches == 0 && run.harness_errors >= 2 {
            panic!("diff_fuzz: two batches in a row failed to run");
        }
    }
    shrink(&mut run, started, budget, slowest, batch);
    current(&run);
    assert!(run.batches > 0, "diff_fuzz: no batch ran");
    let seeds = |from: u64, to: u64| format!("seeds {from} to {}", to - 1);
    let first = (seeds(base, next), analyze::share(&lock(&PAIRS)));
    assert_compared(first, || {
        let before = lock(&PAIRS).len();
        if run_batch(episodes(next)) {
            run.batches += 1;
        } else {
            run.harness_errors += 1;
        }
        current(&run);
        let share = analyze::share(&lock(&PAIRS)[before..]);
        Some((seeds(next, next + size), share))
    });
}

/// The least share of the windows both stacks finished that has to have been compared. A death only one stack had costs the
/// windows to the next reset (`episode::RESET_EVERY`, 10 at most), so half of a run lost takes one in every second stretch
/// of every session: that is a harness that no longer brings the two back together, or a difference that kills.
const FLOOR: usize = 50;

/// Fails a run that compared nothing (every episode failed at its first act) or under `FLOOR`: it found nothing, which is
/// not a pass. A death only one stack had, early, does that by chance (about one session in 16), so `again` plays one more
/// batch and the run fails only when that one is under it too. Each share comes with the seeds it is of.
fn assert_compared(
    first: (String, (usize, usize)),
    again: impl FnOnce() -> Option<(String, (usize, usize))>,
) {
    let line =
        |(of, (n, c)): &(String, (usize, usize))| format!("{c} of {n} windows compared ({of})");
    let enough = |&(_, (n, c)): &(String, (usize, usize))| n > 0 && c * 100 >= n * FLOOR;
    eprintln!("diff_fuzz: {}", line(&first));
    if enough(&first) {
        return;
    }
    let second = again();
    let then = second.as_ref().map(|s| format!(", then {}", line(s)));
    let then = then.unwrap_or_default();
    eprintln!("diff_fuzz: under {FLOOR}%: {}{then}", line(&first));
    assert!(
        second.as_ref().is_some_and(enough),
        "diff_fuzz: under {FLOOR}% of the windows compared: {}{then}",
        line(&first)
    );
}

/// Drop actions from the episodes of the best deterministic clusters while the difference stays; three rounds at most.
fn shrink(
    run: &mut report::Run,
    started: Instant,
    budget: Duration,
    slowest: Duration,
    batch: u64,
) {
    let known = known();
    let top = |pairs: &[Pair]| {
        let cl = analyze::clusters(pairs, &masks(), super::UNORDERED);
        let (new, _) = analyze::split_known(cl, &known);
        new.into_iter()
            .filter(|c| c.deterministic)
            .take(env_u64("EQBOT_FUZZ_SHRINK", 5) as usize)
            .collect::<Vec<_>>()
    };
    let pairs = lock(&PAIRS).clone();
    let mut best: BTreeMap<String, Episode> = BTreeMap::new();
    for c in top(&pairs) {
        if let Some(p) = pairs.iter().find(|p| p.ep.seed == c.seed) {
            best.insert(c.sig.clone(), p.ep.clone());
        }
    }
    // a wave of candidates costs about what a wave of a batch did (the batch's boot included: rather long than short)
    let waves = env_u64("EQBOT_FUZZ_BATCH", batch)
        .div_ceil(parallel() as u64)
        .max(1);
    let wave_time = slowest.div_f64(waves as f64);
    // (a long session halves many times: the budget and a round without progress end it)
    for round in 0..40 {
        let left = budget.saturating_sub(started.elapsed());
        let fit = (left.as_secs_f64() / wave_time.as_secs_f64().max(1.0)) as usize;
        if fit < 2 || best.is_empty() {
            break;
        }
        let mut cands: Vec<(String, Episode)> = vec![];
        for (sig, e) in &best {
            cands.extend(e.smaller().into_iter().map(|c| (sig.clone(), c)));
        }
        // the halves first, then the single drops: what does not fit in the time left is not tried
        cands.truncate((fit - 1) * parallel());
        if cands.is_empty() {
            break;
        }
        eprintln!(
            "diff_fuzz: shrink round {round}: {} candidates for {} clusters",
            cands.len(),
            best.len()
        );
        let before = lock(&PAIRS).len();
        if !run_batch(cands.iter().map(|c| c.1.clone()).collect()) {
            break;
        }
        // the candidates are runs of their own: keep them out of the statistics
        let ran: Vec<Pair> = lock(&PAIRS).split_off(before);
        let mut improved = false;
        for (k, p) in ran.iter().enumerate() {
            let sig = &cands[k].0;
            let found = analyze::det_diffs(p, &masks(), super::UNORDERED)
                .iter()
                .any(|d| format!("det {}", d.sig) == *sig);
            if found && best[sig].actions.len() > p.ep.actions.len() {
                best.insert(sig.clone(), p.ep.clone());
                improved = true;
            }
        }
        if !improved {
            break;
        }
    }
    run.minimal = best.into_iter().collect();
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_reset_does_not_eat_the_minutes_of_its_session() {
        use super::episode::{Action, Episode};
        let ep = |actions| Episode {
            actions,
            ..Episode::parse("class 1\nnpc 1").expect("an episode")
        };
        let long = vec![Action::Melee(1000)];
        assert_eq!(super::episode_secs(&ep(long.clone()), 300), 300);
        let reset = [long, vec![Action::Reset]].concat();
        assert_eq!(super::episode_secs(&ep(reset.clone()), 300), 390);
        assert_eq!(super::episode_secs(&ep(reset), u64::MAX), 1280);
    }

    #[test]
    fn a_run_under_the_floor_gets_one_more_batch() {
        let run = |of: &str, n, c| (of.to_string(), (n, c));
        super::assert_compared(run("a", 10, 5), || panic!("not needed"));
        super::assert_compared(run("a", 10, 4), || Some(run("b", 10, 5)));
        let twice = std::panic::catch_unwind(|| {
            super::assert_compared(run("a", 10, 4), || Some(run("b", 0, 0)));
        });
        assert_eq!(
            twice.unwrap_err().downcast_ref::<String>().unwrap(),
            "diff_fuzz: under 50% of the windows compared: \
             4 of 10 windows compared (a), then 0 of 0 windows compared (b)"
        );
    }

    #[test]
    fn experience_of_a_level() {
        assert_eq!(super::exp_for_level(1), 0);
        assert_eq!(super::exp_for_level(2), 1000);
        assert_eq!(super::exp_for_level(31), 29_700_000);
        // the C++ rounds to f32: 164708600 and 616137000 in exact arithmetic are not what it has
        assert_eq!(super::exp_for_level(50), 164_708_608);
        assert_eq!(super::exp_for_level(60), 616_137_024);
    }

    #[test]
    fn a_shard_without_a_report_is_named_and_the_rest_is_still_written() {
        let dir = std::env::temp_dir().join(format!("eqbot-fuzz-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // nothing was downloaded: not even the folder is there
        assert_eq!(
            super::merge(&dir, &[1, 2, 3]),
            Err("no report from shard 1, 2, 3: see that shard's job".into())
        );
        assert!(dir.join("merged.md").is_file());
        let put = |shard: u64, cpp: &str| {
            let d = dir.join(format!("fuzz-report-{shard}"));
            std::fs::create_dir_all(&d).unwrap();
            let json =
                format!(r#"{{"shard": {shard}, "live": false, "cpp": {cpp}, "rust": {cpp}}}"#);
            std::fs::write(d.join("tallies.json"), json).unwrap();
        };
        put(
            2,
            r#"{"episode:*\twindows": {"k": 0, "n": 7, "sum": 0.0, "sumsq": 0.0}}"#,
        );
        // shard 3 wrote its file but ran no episode
        put(3, "{}");
        assert_eq!(
            super::merge(&dir, &[1, 2, 3]),
            Err("no report from shard 1, 3: see that shard's job".into())
        );
        let md = std::fs::read_to_string(dir.join("merged.md")).unwrap();
        assert!(md.contains("no report from shard 1, 3"), "{md}");
        assert!(md.contains("7 episodes on the C++ stack"), "{md}");
        assert_eq!(super::merge(&dir, &[2]), Ok(()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
