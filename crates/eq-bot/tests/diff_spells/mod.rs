//! Spell effects and buff stacking, C++ against Rust (DIFF_SPELLS.md). Kinds `spfx` (one spell per effect id) and
//! `spst` (pairs of buffs cast one after the other on the caster).
//!
//! A level 70 character on a GM account (status 250, so `#castspell` and `#nukebuffs` answer) and a second character
//! grouped with it stand near a `Dummy` NPC (level 1, 100 million hit points, no melee). Each spell is cast with
//! `#castspell <id>` (upstream `SpellFinished`: the effects, resists, buff slots and messages of a cast, not its
//! cast time, mana or casting skill, which the activated-AA and spells scenarios have), on the bot itself or on the
//! Dummy by the spell's target type. The zone packets of the next seconds on both bots are kept, then `#showstats` on
//! the target (a popup with HP, mana, AC, ATK, stats and resists after the effect) is kept; `#nukebuffs` on all three
//! before the next spell. The same script runs on both stacks and each spell's windows are compared per opcode with
//! the masks of `diff_cpp.rs`.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use eq_bot::diff;
use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use mysql_async::prelude::Queryable;

use super::diff_aamelee::{NOISE, compare, sketch, zone_rx};

/// The character's class (a wizard: no class rule in the spells that are cast by command).
pub const CLASS: u32 = 12;

/// Spells per run (`EQBOT_SPELL_BATCH_SIZE`).
fn batch_size() -> usize {
    std::env::var("EQBOT_SPELL_BATCH_SIZE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(45)
}

/// The batch (spfx) or the group of pairs (spst) of the run.
static BATCH: AtomicU32 = AtomicU32::new(0);

/// One run: a spell, or in the stacking kind two (`second` is the one cast after it).
#[derive(Clone, Debug)]
pub struct Row {
    /// the effect id the spell was picked for (spfx), or the pair's reason (spst)
    pub why: String,
    pub spell: u32,
    pub name: String,
    pub target_type: u32,
    pub good: bool,
    pub fx: String,
    pub second: Option<(u32, String)>,
    /// cast and recast time (ms), for `cast_mode`
    pub cast_ms: u32,
    pub recast_ms: u32,
}

static ROWS: Mutex<Vec<Row>> = Mutex::new(Vec::new());

/// What one spell left on the wire on one stack.
#[derive(Clone, Debug, Default)]
struct Window {
    cast: Vec<diff::Entry>,
    stats: Vec<diff::Entry>,
    member: Vec<diff::Entry>,
    /// the HP and buff packets of the spell's windows with the time since the cast (ms), and the marks
    /// (second cast, #showstats, end): the reading aid of a FAIL (`SPTIME`)
    timeline: Vec<String>,
    /// (spell, tics left) of the buff lists, before `rx` blanks them
    tics: Vec<(u32, i32)>,
}

static WINDOWS: Mutex<BTreeMap<bool, Vec<Window>>> = Mutex::new(BTreeMap::new());

fn kind_is_stack(kind: &str) -> bool {
    kind == "spst"
}

/// The sweep (`spell-sweep.py`): the spells are given by id, and the targets a spell needs are put in the zone.
fn by_id() -> bool {
    std::env::var("EQBOT_SPELL_IDS").is_ok_and(|v| !v.is_empty())
}

/// `EQBOT_SPELL_FAST=1`: short windows for a first pass over thousands of spells; a difference is run again without it.
fn fast() -> bool {
    std::env::var("EQBOT_SPELL_FAST").is_ok_and(|v| v == "1")
}

/// The target types that want a body type of their own (spdat.h `ST_Animal`, `ST_Undead`, `ST_Summoned` and the AE ones
/// of the last two): (NPC name, npc_types id, body type, target types).
const BODIES: &[(&str, u32, u8, &[u32])] = &[
    ("Beast", 99990002, 21, &[9]),
    ("Ghoul", 99990003, 3, &[10, 24]),
    ("Elemental", 99990004, 24, &[11, 25]),
];

/// A magician's pet (Greater Vocaration: Water), for the spells that are cast on the caster's pet (`ST_Pet`).
/// `EQBOT_SPELL_CAST=1`, with `EQBOT_SPELL_IDS`: a real cast from a gem instead of `#castspell`, so that the cast
/// time, the mana, the reagents and the recast timer are on the wire too.
fn cast_mode() -> bool {
    by_id() && std::env::var("EQBOT_SPELL_CAST").is_ok_and(|v| v == "1")
}

const PET_SPELL: u32 = 1676;

/// The effects that leave the caster a pet: the next spell starts without it.
const PET_EFFECTS: &[&str] = &["33", "71", "106", "108"];

/// The effect ids no worker of this area covers: pets, and the effects that take the character out of the zone
/// (Gate, Teleport, Evacuate, Translocate, ...).
const SKIP_EFFECTS: &str = "26, 33, 71, 83, 88, 100, 102, 104, 106, 108, 113, 145, 309, 322, 437";

fn any_slot(cond: &str) -> String {
    (1..=12)
        .map(|i| cond.replace("{}", &format!("s.effectid{i}")))
        .collect::<Vec<_>>()
        .join(" OR ")
}

const CASTABLE: &str = "LEAST(s.classes1, s.classes2, s.classes3, s.classes4, s.classes5, s.classes6, s.classes7, s.classes8, s.classes9, s.classes10, s.classes11, s.classes12, s.classes13, s.classes14, s.classes15, s.classes16) <= 70";

/// The rows of a run: `spfx` takes, for each effect id, the first spell that has it (a player's spell first, the effect
/// in the first slot first, a spell with one effect first); `spst` the pairs below.
pub async fn load_rows(c: &mut mysql_async::Conn, kind: &str) {
    let batch = BATCH.load(Ordering::SeqCst) as usize;
    let fx_list = (1..=12)
        .map(|i| format!("IF(s.effectid{i} <> 254, s.effectid{i}, NULL)"))
        .collect::<Vec<_>>()
        .join(",");
    // EQBOT_SPELL_IDS=35,143: only these spells (any spell by its id), for working on a difference
    let only: Vec<u32> = std::env::var("EQBOT_SPELL_IDS")
        .unwrap_or_default()
        .split(',')
        .filter_map(|x| x.trim().parse().ok())
        .collect();
    let rows: Vec<Row> = if kind_is_stack(kind) {
        stack_pairs(c, batch).await
    } else if !only.is_empty() {
        let list = only
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let all: Vec<mysql_async::Row> = c
            .query(format!(
                "SELECT s.id, s.name, s.targettype, s.goodEffect, CONCAT_WS(',', {fx_list}), s.cast_time, s.recast_time \
                 FROM spells_new s WHERE s.id IN ({list}) ORDER BY s.id"
            ))
            .await
            .unwrap();
        all.iter()
            .map(|r| Row {
                why: "by id".into(),
                spell: r.get::<i64, _>(0).unwrap_or(0) as u32,
                name: r.get::<String, _>(1).unwrap_or_default(),
                target_type: r.get::<i64, _>(2).unwrap_or(0) as u32,
                good: r.get::<i64, _>(3).unwrap_or(0) == 1,
                fx: r.get::<String, _>(4).unwrap_or_default(),
                second: None,
                cast_ms: r.get::<i64, _>(5).unwrap_or(0) as u32,
                recast_ms: r.get::<i64, _>(6).unwrap_or(0) as u32,
            })
            .collect()
    } else {
        let q = format!(
            "SELECT t.seq, s.id, s.name, s.targettype, s.goodEffect, CONCAT_WS(',', {fx_list}) FROM \
               (SELECT n.seq, (SELECT s.id FROM spells_new s WHERE ({hit}) AND NOT ({skip}) \
                 ORDER BY ({castable}) DESC, (s.effectid1 = n.seq) DESC, (s.effectid2 = 254) DESC, \
                          (s.buffduration BETWEEN 1 AND 3) ASC, s.id LIMIT 1) AS id \
                FROM seq_0_to_600 n WHERE n.seq NOT IN ({SKIP_EFFECTS})) t \
             JOIN spells_new s ON s.id = t.id ORDER BY t.seq",
            hit = any_slot("{} = n.seq"),
            skip = any_slot(&format!("{{}} IN ({SKIP_EFFECTS})")),
            castable = CASTABLE,
        );
        let all: Vec<mysql_async::Row> = c.query(q).await.unwrap();
        let n = |r: &mysql_async::Row, i: usize| r.get::<i64, _>(i).unwrap_or(0) as u32;
        let t = |r: &mysql_async::Row, i: usize| r.get::<String, _>(i).unwrap_or_default();
        let (skip, take) = (batch * batch_size(), batch_size());
        all.iter()
            .skip(skip)
            .take(take)
            .map(|r| Row {
                why: format!("effect {}", n(r, 0)),
                spell: n(r, 1),
                name: t(r, 2),
                target_type: n(r, 3),
                good: n(r, 4) == 1,
                fx: t(r, 5),
                second: None,
                cast_ms: 0,
                recast_ms: 0,
            })
            .collect()
    };
    eprintln!("diff_cpp {kind}: batch {batch}: {} runs", rows.len());
    *ROWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = rows;
}

/// Pairs of beneficial spells with a duration that a player casts on itself: the same effect in the first slot (the
/// stacking check compares the effects slot by slot), the same spell group (a line of ranks), and two unrelated ones.
/// Each pair is run in both orders (the group number says which half it is: even, A then B; odd, B then A).
async fn stack_pairs(c: &mut mysql_async::Conn, group: usize) -> Vec<Row> {
    let buff = format!(
        "s.goodEffect = 1 AND s.buffduration > 0 AND s.targettype IN (3, 5, 6, 41) AND ({CASTABLE}) AND s.effectid2 = 254 \
         AND NOT ({skip})",
        skip = any_slot(&format!("{{}} IN ({SKIP_EFFECTS})"))
    );
    // (a) the same first effect: the lowest spells of the effects with at least two (up to 40 effects)
    let same_fx = format!(
        "SELECT a.id, b.id FROM spells_new a JOIN spells_new b ON b.effectid1 = a.effectid1 AND b.id > a.id \
           AND b.effect_base_value1 <> a.effect_base_value1 \
         WHERE a.id = (SELECT MIN(s.id) FROM spells_new s WHERE {buff} AND s.effectid1 = a.effectid1) \
           AND b.id = (SELECT MIN(s.id) FROM spells_new s WHERE {buff} AND s.effectid1 = a.effectid1 AND s.id > a.id \
                        AND s.effect_base_value1 <> a.effect_base_value1) \
           AND a.effectid1 NOT IN (254, 0, 21, 22, 23, 24, 25, 40, 44, 55, 56, 57, 58, 59, 63, 64, 71, 72, 73, 74, 75) \
         ORDER BY a.effectid1 LIMIT 40"
    );
    // (b) the same spell group
    let same_grp = format!(
        "SELECT a.id, b.id FROM spells_new a JOIN spells_new b ON b.spellgroup = a.spellgroup AND b.id > a.id \
         WHERE a.spellgroup > 0 AND a.id = (SELECT MIN(s.id) FROM spells_new s WHERE {buff} AND s.spellgroup = a.spellgroup) \
           AND b.id = (SELECT MIN(s.id) FROM spells_new s WHERE {buff} AND s.spellgroup = a.spellgroup AND s.id > a.id) \
         ORDER BY a.spellgroup LIMIT 20"
    );
    // (c) different first effects
    let apart = format!(
        "SELECT a.id, b.id FROM spells_new a JOIN spells_new b ON b.effectid1 > a.effectid1 \
         WHERE a.id = (SELECT MIN(s.id) FROM spells_new s WHERE {buff} AND s.effectid1 = a.effectid1) \
           AND b.id = (SELECT MIN(s.id) FROM spells_new s WHERE {buff} AND s.effectid1 = b.effectid1) \
           AND a.effectid1 IN (1, 2, 3, 4, 5, 11, 12, 15, 79, 92) AND b.effectid1 IN (6, 7, 8, 9, 10, 13, 14, 55, 65, 78) \
           AND a.id MOD 7 = b.id MOD 7 LIMIT 12"
    );
    let mut pairs: Vec<(String, u32, u32)> = vec![];
    for (why, q) in [
        ("same effect", same_fx),
        ("same group", same_grp),
        ("apart", apart),
    ] {
        let r: Vec<(u32, u32)> = c.query(q).await.unwrap();
        pairs.extend(r.into_iter().map(|(a, b)| (why.to_string(), a, b)));
    }
    // half a run's worth of pairs each, in both orders
    let per = batch_size() / 2;
    let mine: Vec<(String, u32, u32)> = pairs.into_iter().skip(group / 2 * per).take(per).collect();
    let mut out = vec![];
    for (why, a, b) in mine {
        let (first, second) = if group.is_multiple_of(2) {
            (a, b)
        } else {
            (b, a)
        };
        let q = |id: u32| {
            format!(
                "SELECT s.name, s.targettype, s.goodEffect, CONCAT_WS(',', {}) FROM spells_new s WHERE s.id = {id}",
                (1..=12)
                    .map(|i| format!("IF(s.effectid{i} <> 254, s.effectid{i}, NULL)"))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        };
        let f: Option<(String, u32, i32, String)> = c.query_first(q(first)).await.unwrap();
        let s: Option<(String, u32, i32, String)> = c.query_first(q(second)).await.unwrap();
        let ((n1, tt, good, fx), (n2, ..)) = (f.unwrap(), s.unwrap());
        out.push(Row {
            why,
            spell: first,
            name: n1,
            target_type: tt,
            good: good == 1,
            fx,
            second: Some((second, n2)),
            cast_ms: 0,
            recast_ms: 0,
        });
    }
    out
}

/// The character: level 70 wizard on a GM account, full mana, every skill trained.
pub fn seed_sql(p: &str, name: &str) -> Vec<String> {
    let mut v = vec![
        format!(
            "UPDATE {p}character_data SET level = 70, class = {CLASS}, mana = 99999, endurance = 9999, cur_hp = 99999 WHERE name = '{name}'"
        ),
        format!(
            "UPDATE {p}account SET status = 250 WHERE id = (SELECT account_id FROM {p}character_data WHERE name = '{name}')"
        ),
    ];
    for skill in (0..=77).filter(|s| !(43..=47).contains(s)) {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {skill}, 250 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    if cast_mode() {
        // the reagents of the run's spells, one stack each in the general slots, as far as those go
        let ids: Vec<String> = ROWS
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.spell.to_string())
            .collect();
        let items = (1..=4)
            .map(|i| {
                format!(
                    "SELECT components{i} AS item FROM {p}spells_new WHERE id IN ({})",
                    ids.join(",")
                )
            })
            .collect::<Vec<_>>()
            .join(" UNION ");
        v.push(format!(
            "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) \
             SELECT c.id, 22 + ROW_NUMBER() OVER (ORDER BY x.item), x.item, 20 FROM {p}character_data c \
             JOIN ({items}) x ON x.item > 0 WHERE c.name = '{name}' ORDER BY x.item LIMIT 10"
        ));
    }
    v
}

/// Where the new character starts: the floor of the sweep's map lies under it.
pub static START_Z: Mutex<f32> = Mutex::new(0.0);

/// The C++ zone without a map file dereferences a null `zonemap` in `Map::FindCeiling` (a feared or blinded mob,
/// `Mob::CalculateNewFearpoint`), so the sweep gives both zones the same one: a flat floor under the start point, as a
/// V1 file (`Map::LoadV1`).
pub fn write_floor(maps: &std::path::Path, zone: &str) {
    if !by_id() {
        return;
    }
    const R: f32 = 30000.0;
    let z = *START_Z.lock().unwrap() - 4.0;
    let mut b = vec![];
    b.extend(0x0100_0000u32.to_le_bytes());
    b.extend(2u32.to_le_bytes()); // faces, then the node and face list counts nothing reads
    b.extend([0u8; 6]);
    for tri in [[(-R, -R), (R, -R), (R, R)], [(-R, -R), (R, R), (-R, R)]] {
        let verts = tri.iter().flat_map(|&(x, y)| [x, y, z]);
        // the normal of the plane and its distance
        for v in verts.chain([0.0, 0.0, 1.0, -z]) {
            b.extend(v.to_le_bytes());
        }
    }
    std::fs::create_dir_all(maps.join("base")).unwrap();
    std::fs::write(maps.join("base").join(format!("{zone}.map")), b).unwrap();
}

/// The Dummy: nothing else in the zone, a lot of hit points, no melee (a swing would interrupt nothing here but is a
/// packet), no aggro.
pub fn dummy_sql(short: &str) -> Vec<String> {
    // the effects are the subject here, not the resist roll (the resist statistics test has that): every spell of the run
    // is unresistable (`no_resist`, ResistSpell returns 100 at spells.cpp:5370) in the scratch database both stacks read
    let ids: Vec<String> = ROWS
        .lock()
        .unwrap()
        .iter()
        .flat_map(|r| [Some(r.spell), r.second.as_ref().map(|s| s.0)])
        .flatten()
        .map(|i| i.to_string())
        .collect();
    let mut v = vec![];
    if !ids.is_empty() {
        v.push(format!(
            "UPDATE spells_new SET field209 = 1 WHERE id IN ({})",
            ids.join(",")
        ));
    }
    let mut bodies = vec![];
    if by_id() {
        let rows = ROWS.lock().unwrap();
        for (name, id, body, types) in BODIES {
            if rows.iter().any(|r| types.contains(&r.target_type)) {
                let (t_b, t_s) = (format!("t_b{id}"), format!("t_s{id}"));
                bodies.extend([
                    format!("CREATE TEMPORARY TABLE {t_b} SELECT * FROM npc_types WHERE id = 99990001"),
                    format!("UPDATE {t_b} SET id = {id}, name = '{name}', bodytype = {body}, special_abilities = '39,1', hp = 100000000"),
                    format!("INSERT INTO npc_types SELECT * FROM {t_b}"),
                    format!("INSERT INTO spawngroup (id, name) VALUES ({id}, 'sweep{id}')"),
                    format!("INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)"),
                    format!("CREATE TEMPORARY TABLE {t_s} SELECT * FROM spawn2 WHERE id = 99990001"),
                    format!("UPDATE {t_s} SET id = {id}, spawngroupID = {id}"),
                    format!("INSERT INTO spawn2 SELECT * FROM {t_s}"),
                ]);
            }
        }
    }
    v.extend(vec![
        format!("DELETE FROM spawn2 WHERE zone = '{short}' AND id <> 99990001"),
        // freeportwest is a no combat zone: upstream refuses a detrimental spell there (spells.cpp:698), which the
        // restrictions unit test of the Rust zone has; the effect scenarios want the effects
        format!("UPDATE zone SET cancombat = 1 WHERE short_name = '{short}'"),
        "UPDATE npc_types SET special_abilities = '39,1', hp = 100000000 WHERE id = 99990001"
            .into(),
        // no base hit point regen: after a buff that raises the maximum, the 6 s tic (a phase of its own on each stack)
        // puts the wizard's 9 points into the headroom inside one stack's window and not the other's (Verse of Vesagran,
        // Major Shielding: one OP_HPUpdate of 2571 + 9 on one side). Regen a buff itself gives stays
        format!("UPDATE base_data SET hp_regen = 0 WHERE class = {CLASS}"),
    ]);
    v.extend(bodies);
    v
}

/// ST_Self, the group types and the point-blank area types need no target; a beneficial single target goes on the
/// bot itself; the rest on the NPC.
fn target_of(r: &Row, me: u32, npc: u32) -> u32 {
    match r.target_type {
        3 | 6 | 40 | 41 | 45 | 44 | 4 | 14 => me,
        5 if r.good => me,
        _ => npc,
    }
}

/// `zone_rx`, less the damage lines of a damage over time tic (YOUR_HIT_DOT 9072, OTHER_HIT_DOT 13327): the buff timer
/// of a mob runs on its own clock (6 s from the mob's making), so whether the first tic falls in a 2.5 s window is a
/// roll of the phase.
fn rx(t: &[diff::Entry], npc: u16, mobs: &[u16]) -> Vec<diff::Entry> {
    zone_rx(t, npc)
        .into_iter()
        .map(|mut e| {
            if e.op == "OP_OnLevelMessage" {
                e.body = blank_vitals(&e.body);
            }
            // the buff list (OP_BuffCreate, OP_TargetBuffs): each entry's tics left, which the 6 s buff timer takes one off
            // at a phase of its own on each stack
            if matches!(e.op.as_str(), "OP_BuffCreate" | "OP_TargetBuffs") {
                blank_buff_tics(&mut e.body);
            }
            // Action_Struct's hit_heading (bytes 18..22, packed) is the caster's heading, which the two stacks decode from
            // the bot's last position update with a different float rounding (456.5667 against 456.5632): not the spell
            if e.op == "OP_Action" && e.body.len() >= 22 {
                e.body[18..22].fill(0);
            }
            // {timer id, end, start}: seconds since the zone started, so only the length of the timer compares
            if e.op == "OP_LinkedReuse" && e.body.len() >= 12 {
                let at = |i: usize, b: &[u8]| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
                let left = at(4, &e.body).wrapping_sub(at(8, &e.body));
                e.body[4..8].copy_from_slice(&left.to_le_bytes());
                e.body[8..12].fill(0);
            }
            // a summoned pet's entity id (any that is not one of the run's mobs): each stack hands ids out its own way
            let ids: &[usize] = match e.op.as_str() {
                "OP_Action" | "OP_Damage" => &[0, 2],
                "OP_PetBuffWindow" | "OP_BuffCreate" | "OP_TargetBuffs" => &[0],
                _ => &[],
            };
            for &at in ids {
                if let Some(id) = e.body.get_mut(at..at + 2) {
                    let n = u16::from_le_bytes([id[0], id[1]]);
                    if n != 0 && !mobs.contains(&n) {
                        id.copy_from_slice(&u16::MAX.to_le_bytes());
                    }
                }
            }
            e
        })
        // the combat record's "[Stop]" line comes when the zone's combat timer runs out: timing
        .filter(|e| {
            !(e.op == "OP_SpecialMesg"
                && String::from_utf8_lossy(e.body.get(24..).unwrap_or_default())
                    .starts_with("[CombatRecord]"))
        })
        .filter(|e| {
            !(e.op == "OP_FormattedMessage"
                && e.body.len() >= 8
                && matches!(
                    u32::from_le_bytes(e.body[4..8].try_into().unwrap()),
                    9072 | 13327
                ))
        })
        .collect()
}

/// The stats popup (`SendStatsWindow`) with its current hit points, mana and endurance taken out: `<c "#FF0000">1,957</c> / `
/// becomes `V / ` and the text is padded to the length of the packet again. Those are the regen tics' business (the
/// phase of the 6 s timer, a mana or endurance cost); the maximums and every other stat stay.
fn blank_vitals(body: &[u8]) -> Vec<u8> {
    let end = body.iter().position(|&b| b == 0).unwrap_or(body.len());
    let text = String::from_utf8_lossy(&body[..end]).into_owned();
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(i) = rest.find("</c> / ") {
        // the tag before the number: `<c "#rrggbb">`
        let head = &rest[..i];
        match head.rfind("<c \"#") {
            Some(j) => {
                out.push_str(&head[..j]);
                out.push_str("V / ");
            }
            None => {
                out.push_str(head);
                out.push_str("</c> / ");
            }
        }
        rest = &rest[i + "</c> / ".len()..];
    }
    out.push_str(rest);
    let mut v = out.into_bytes();
    v.resize(body.len(), 0);
    v
}

/// `BuffIcon_Struct`: entity id, 4 bytes, 1 byte, the count (u16), 1 byte, then per buff slot, spell id, tics, hits and
/// the caster's name. Zeroes the tics.
fn blank_buff_tics(b: &mut [u8]) {
    if b.len() < 11 {
        return;
    }
    let count = u16::from_le_bytes([b[9], b[10]]) as usize;
    let mut at = 11;
    for _ in 0..count {
        if at + 16 > b.len() {
            return;
        }
        b[at + 8..at + 12].fill(0);
        let name = b[at + 16..].iter().position(|&x| x == 0).unwrap_or(0);
        at += 16 + name + 1;
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(350)).await;
}

/// Drop every buff of the three mobs and heal them. A mob a spell of the run before hurt regenerates at the 6 s tic, whose
/// phase is a stack's own: an OP_HPUpdate of the tic is in the window of one stack or the other (Placate, Shrink, Cloak
/// and the like came up with one more or less). At full health the tic sends nothing. (A heal is cast at a mob at full
/// health, so the size of a heal is not compared: DIFF_SPELLS.md.)
async fn clear(bot: &Bot, ids: &[u16]) {
    let gap = Duration::from_millis(if fast() { 80 } else { 350 });
    for &id in ids {
        bot.target_id(id);
        tokio::time::sleep(gap).await;
        bot.say("#nukebuffs");
        tokio::time::sleep(gap).await;
        bot.say("#set hp_full");
        tokio::time::sleep(gap).await;
    }
    if fast() {
        settle().await;
    }
}

/// The bot's mana and endurance back to full, so that both stacks cast from the same pool.
async fn refill(bot: &Bot, me: u16) {
    bot.target_id(me);
    settle().await;
    bot.say("#set mana_full");
    bot.say("#set endurance_full");
    settle().await;
}

/// The tics of the buffs a window's buff lists name (the layout `blank_buff_tics` reads).
fn buff_tics(t: &[diff::Entry]) -> Vec<(u32, i32)> {
    let mut out = BTreeMap::new();
    for e in t {
        if !matches!(e.op.as_str(), "OP_BuffCreate" | "OP_TargetBuffs") || e.body.len() < 11 {
            continue;
        }
        let b = &e.body;
        let mut at = 11;
        for _ in 0..u16::from_le_bytes([b[9], b[10]]) {
            if at + 16 > b.len() {
                break;
            }
            let spell = u32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap());
            let tics = i32::from_le_bytes(b[at + 8..at + 12].try_into().unwrap());
            out.entry(spell).or_insert(tics);
            let name = b[at + 16..].iter().position(|&x| x == 0).unwrap_or(0);
            at += 16 + name + 1;
        }
    }
    out.into_iter().collect()
}

pub async fn step(
    bot: &mut Bot,
    cap: &Capture,
    kind: &str,
    rust: bool,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<(), String> {
    let rows = ROWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let cap_b = Capture::default();
    let (b, name_b) = super::second_bot_capturing(cfg_b, spec, Some(cap_b.clone())).await?;
    let name_a = bot.with_model(|m| m.me.name.clone());
    let mut ev_b = b.events();
    bot.group_invite(&name_b);
    ev_b.wait_for(
        |e| matches!(e, eq_bot::Event::GroupInvite { .. }),
        Duration::from_secs(5),
    )
    .await
    .map_err(|e| format!("no invite: {e}"))?;
    b.group_accept(&name_a);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let npc = super::walk_to_npc(bot, "Dummy", 4.0).await?;
    let me = u32::from(bot.with_model(|m| m.me.id));
    let id_b = b.with_model(|m| m.me.id);
    let stack = kind_is_stack(kind);
    // the extra NPCs of the sweep, by target type
    let mut bodies: Vec<(u16, &[u32])> = vec![];
    for (name, _, _, types) in BODIES {
        if by_id() && rows.iter().any(|r| types.contains(&r.target_type)) {
            let id = bot.with_model(|m| {
                m.spawns
                    .iter()
                    .find(|(_, s)| s.info.is_npc && s.info.name.starts_with(name))
                    .map(|(k, _)| *k)
            });
            bodies.push((id.ok_or_else(|| format!("no {name}"))?, types));
        }
    }
    let mut mobs = vec![me as u16, npc, id_b];
    mobs.extend(bodies.iter().map(|b| b.0));
    WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(rust, vec![]);
    let mut pet = false;
    for r in rows.iter() {
        if by_id() && pet {
            bot.pet_command(29, 0); // /pet get lost
            settle().await;
            pet = false;
        }
        clear(bot, &mobs).await;
        if cast_mode() {
            refill(bot, me as u16).await;
        }
        if by_id() && r.target_type == 14 {
            bot.say(&format!("#castspell {PET_SPELL}"));
            tokio::time::sleep(Duration::from_millis(1500)).await;
            pet = true;
        }
        pet |= r.fx.split(',').any(|f| PET_EFFECTS.contains(&f));
        let t = if stack {
            me
        } else if let Some(b) = bodies.iter().find(|b| b.1.contains(&r.target_type)) {
            u32::from(b.0)
        } else {
            target_of(r, me, u32::from(npc))
        };
        bot.target_id(t as u16);
        settle().await;
        let (mut start, mut start_b) = (cap.lock().unwrap().len(), cap_b.lock().unwrap().len());
        let mut t0 = std::time::Instant::now();
        if cast_mode() {
            bot.say(&format!("#memspell {} 0", r.spell));
            settle().await;
            for attempt in 1.. {
                bot.cast_spell(r.spell, t, 0);
                let after = if fast() { 1000 } else { 2200 };
                tokio::time::sleep(Duration::from_millis(u64::from(r.cast_ms) + after)).await;
                let got = diff::trace(&cap.lock().unwrap()[start..]);
                if attempt == 4 || !super::diff_casting::fizzled(&got) {
                    break;
                }
                // a fizzle is a roll: the window starts again, with the mana it cost back
                refill(bot, me as u16).await;
                bot.target_id(t as u16);
                settle().await;
                (start, start_b) = (cap.lock().unwrap().len(), cap_b.lock().unwrap().len());
                t0 = std::time::Instant::now();
            }
            // pressed again while the recast timer runs: the refusal
            if r.recast_ms >= 6000 {
                bot.cast_spell(r.spell, t, 0);
            }
        } else {
            bot.say(&format!("#castspell {}", r.spell));
        }
        let wait = if stack {
            1800
        } else if fast() {
            1300
        } else {
            2500
        };
        tokio::time::sleep(Duration::from_millis(wait)).await;
        let t_second = t0.elapsed().as_millis();
        if let Some((second, _)) = &r.second {
            bot.say(&format!("#castspell {second}"));
            tokio::time::sleep(Duration::from_millis(1800)).await;
        }
        let (mid, mid_b) = (cap.lock().unwrap().len(), cap_b.lock().unwrap().len());
        // the numbers after the effect
        let t_stats = t0.elapsed().as_millis();
        bot.say("#showstats");
        tokio::time::sleep(Duration::from_millis(if fast() { 450 } else { 800 })).await;
        let end = cap.lock().unwrap().len();
        let (c, cb) = (cap.lock().unwrap(), cap_b.lock().unwrap());
        let cast = rx(&diff::trace(&c[start..mid]), npc, &mobs);
        // the second window is the stats popup: the regen tics (HP, mana and endurance updates) and the damage of a
        // damage over time tic that fall in it are the buff and regen timers' phase, not the effect
        let stats: Vec<diff::Entry> = rx(&diff::trace(&c[mid..end]), npc, &mobs)
            .into_iter()
            .filter(|e| {
                !matches!(
                    e.op.as_str(),
                    "OP_HPUpdate"
                        | "OP_Damage"
                        | "OP_ManaUpdate"
                        | "OP_EnduranceUpdate"
                        | "OP_Action"
                )
            })
            .collect();
        let member = rx(&diff::trace(&cb[start_b..mid_b]), npc, &mobs);
        let mut timeline = vec![format!(
            "marks: second cast {t_second} ms, #showstats {t_stats} ms, end {} ms",
            t0.elapsed().as_millis()
        )];
        for (e, at) in diff::trace(&c[start..end])
            .iter()
            .zip(c[start..end].iter().map(|x| x.at))
        {
            if e.link == "zone"
                && !e.sent
                && matches!(
                    e.op.as_str(),
                    "OP_HPUpdate" | "OP_BuffCreate" | "OP_Buff" | "OP_TargetBuffs"
                )
            {
                let hex: String = e.body.iter().take(64).map(|x| format!("{x:02x}")).collect();
                timeline.push(format!(
                    "+{} ms {} {hex}",
                    at.saturating_duration_since(t0).as_millis(),
                    e.op
                ));
            }
        }
        let tics = buff_tics(&diff::trace(&c[start..mid]));
        drop((c, cb));
        WINDOWS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(rust)
            .or_default()
            .push(Window {
                cast,
                stats,
                member,
                timeline,
                tics,
            });
    }
    clear(bot, &mobs).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let _ = b.camp(Duration::from_millis(300)).await;
    Ok(())
}

/// Runs whose difference is understood: (kind, spell, why). Anything else fails the test.
const KNOWN: &[(&str, u32, &str)] = &[
    // DIFF_SPELLS.md, "Left open": real or probably real, not traced to a cause
    (
        "spfx",
        141,
        "Beguile Animals: C++ sends two OP_PlayerStateRemove, an OP_TargetBuffs and no OP_TargetHoTT",
    ),
    (
        "spfx",
        303,
        "Whirl till you hurl: C++ announces one player state of the Dummy, Rust two",
    ),
    (
        "spfx",
        276,
        "Serpent Sight: OP_PlayerStateAdd C++ 1, Rust 0 (the illusion spells)",
    ),
    (
        "spfx",
        4013,
        "Phantasmal Shift: the wear changes and illusion packets differ (SE_IllusionCopy on oneself)",
    ),
    (
        "spfx",
        192,
        "Mind Wipe: the memory blur roll (spell_effects.cpp:1547) takes the Dummy out of combat and tells the caster \"Your mind fogs\" or not (random)",
    ),
    (
        "spfx",
        29,
        "Ice: whether the Dummy is still fighting carries over from the Feign Death roll two spells before (random)",
    ),
    (
        "spfx",
        1447,
        "Aegolism (an HP buff with a heal): two OP_HPUpdate in C++, one in Rust",
    ),
    (
        "spfx",
        1432,
        "Focus of Spirit (an HP buff with a heal): two OP_HPUpdate in C++, one in Rust",
    ),
    (
        "spfx",
        310,
        "Flare: a float of the spawned object differs in its last digits",
    ),
    (
        "spfx",
        366,
        "Feign Death: the member's OP_XTargetResponse has the NPC's name in C++ and none in Rust",
    ),
    (
        "spfx",
        5045,
        "Test1: the member's OP_XTargetResponse has the NPC's name in C++ and none in Rust",
    ),
    // DIFF_SPELLS.md, "Timing": a buff or DoT tic, a fade, or a regen tic falls in or out of the window
    (
        "spfx",
        73,
        "Gravity Flux: the count of damage or health packets of a tic (timing)",
    ),
    (
        "spfx",
        76,
        "Ensnaring Roots: the count of damage or health packets of a tic (timing)",
    ),
    (
        "spfx",
        359,
        "Vampiric Embrace: the count of damage or health packets of a tic (timing)",
    ),
    (
        "spfx",
        3252,
        "Divine Arbitration: the count of damage or health packets of a tic (timing)",
    ),
    (
        "spfx",
        5410,
        "Pure Spirit: the count of damage or health packets of a tic (timing)",
    ),
    (
        "spfx",
        5233,
        "Rampage: the count of damage or health packets of a tic (timing)",
    ),
    (
        "spfx",
        8021,
        "Bestial Empathy: the count of damage or health packets of a tic (timing)",
    ),
    (
        "spfx",
        1292,
        "Complete Heal: the amount depends on the hit points the bot has at that moment (timing)",
    ),
    (
        "spfx",
        4552,
        "Doppelganger: OP_PlayerStateAdd C++ 1, Rust 0 (the illusion spells; the state upstream adds is not traced)",
    ),
    (
        "spfx",
        42073,
        "Blessing of Tarew Marr: the OP_BuffCreate entry's hit counter is 1 in Rust, 0 in C++",
    ),
    (
        "spfx",
        5396,
        "Wunshi's Focusing (an HP buff with a heal): two OP_HPUpdate in C++, one in Rust",
    ),
    (
        "spfx",
        8468,
        "Champion's Aura: the order of the cast actions on the aura's targets differs; not traced",
    ),
    (
        "spfx",
        32200,
        "Visage of the Daft Trickster: a float of the illusion differs in its last digits or a texture byte; not traced",
    ),
    (
        "spfx",
        6901,
        "Fire of Solusek Ro: a message in the stats window in Rust only",
    ),
    (
        "spfx",
        6194,
        "Rapid Kick Discipline: a one tic buff that fades in the window in C++ (timing)",
    ),
    (
        "spfx",
        15919,
        "SPA 400: the count of damage or health packets of a tic (timing)",
    ),
    (
        "spfx",
        8450,
        "Mana Burn: the count of damage or health packets of a tic (timing)",
    ),
    (
        "spfx",
        8494,
        "Puratus: an OP_Buff of a fade or a refresh that is in one window or the next (timing)",
    ),
    (
        "spfx",
        8032,
        "Mana Flare: an OP_Buff of a fade or a refresh that is in one window or the next (timing)",
    ),
    (
        "spfx",
        25886,
        "Surge of Bonebriars: an OP_Buff of a fade or a refresh that is in one window or the next (timing)",
    ),
    // the first tick of a buff: its OP_Buff falls in the cast window on one stack and in the next (stats) window on the other
    // (traced upstream-side: the phase of the first tick; both directions are seen, Concordia Discors in both windows at once)
    (
        "spfx",
        15927,
        "Concordia Discors (a DoT buff): the OP_Buff of the first tick of the buff and the count of damage packets of its tics (C++ 2 / Rust 3 in the cast window, C++ 3 / Rust 2 in another run) are in the cast window on one stack and in the next on the other: the direction flips between runs, so timing (a row of the spell covers every op)",
    ),
    (
        "spfx",
        5234,
        "Area Taunt: the taunt is a roll, its message comes with the hit",
    ),
    (
        "spfx",
        4501,
        "Precision Discipline: a one tic buff that fades in the window in C++ (\"You lose the rapport with your weapons.\": OP_Buff, OP_BuffCreate, OP_ColoredText, OP_TargetBuffs), where the tic falls is timing (DIFF_SPELLS.md); still failing after the #castspell endurance fix",
    ),
    (
        "spfx",
        4504,
        "Leechcurse Discipline: the OP_Buff of the first tick of the buff is in the cast window on one stack and in the next window on the other (timing)",
    ),
    // the stacking pairs: the spell of the row is the first of the pair
    (
        "spst",
        6201,
        "Unflinching Will Discipline then Sanctification Discipline: an extra OP_Buff in C++ (a buff fading inside the window: timing)",
    ),
    (
        "spst",
        10605,
        "the Drakkin illusion pair: a texture byte of the illusion differs; not traced",
    ),
    (
        "spst",
        10606,
        "the Drakkin illusion pair: a texture byte of the illusion differs; not traced",
    ),
];

/// The ops of a spell whose count or bytes differ by the phase of a timer, not by what the spell does: only that op of
/// that spell is left out of the verdict (the rest of the spell is compared). `Mob::BuffProcess` and the regen timer
/// run on a 6 s clock of their own on each stack, and the HP update of a tic is in the cast window or not.
const PHASE_OPS: &[(&str, u32, &str, &str)] = &[
    (
        "spfx",
        13077,
        "OP_HPUpdate",
        "Resurrection Effects - Test 1: C++ sends a second OP_HPUpdate of the caster whose hit points are 9 more (514, then 523, the same maximum): a regen tic in the window (Client::DoHPRegen sends SendHPUpdate on the 6 s regen tic, client_process.cpp:1933-1936)",
    ),
    (
        "spfx",
        16490,
        "OP_Buff",
        "Brell's Personal Blessing: the refresh that an earlier buff of the slot asked for (8032 Mana Flare, 20 hits: `UpdateClient`). BuffFadeBySlot and AddBuff leave the flag of the slot (spells.cpp:3748-3753), so the first buff tic that finds a buff there sends it (spell_effects.cpp:3877), in whichever row that tic falls. Rust keeps the flag too (`the_refresh_flag_of_a_faded_buff_stays_with_its_slot`): its tic comes some rows earlier",
    ),
];

/// A `compare` line (`zone < OP_x: C++ n Rust m ...`) of an op that `PHASE_OPS` leaves out for this spell.
fn phase_op(kind: &str, spell: u32, line: &str) -> bool {
    let op = line.split(' ').nth(2).map(|o| o.trim_end_matches(':'));
    PHASE_OPS
        .iter()
        .any(|(k, s, o, _)| *k == kind && *s == spell && Some(*o) == op)
}

/// The per-spell table (`SPRESULT` lines) and the failure when any spell differs.
pub fn asserts(kind: &str, cpp_err: &Option<String>, rust_err: &Option<String>) {
    let rows = ROWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let w = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cpp = w.get(&false).cloned().unwrap_or_default();
    let rust = w.get(&true).cloned().unwrap_or_default();
    let mut failed = vec![];
    // the rows both stacks finished: the table of a run that stopped early still says how far it got
    for (i, r) in rows.iter().take(cpp.len().min(rust.len())).enumerate() {
        let mut d = vec![];
        for (what, a, b) in [
            ("cast", &cpp[i].cast, &rust[i].cast),
            ("stats", &cpp[i].stats, &rust[i].stats),
            ("member", &cpp[i].member, &rust[i].member),
        ] {
            let mut x = compare(a, b);
            x.retain(|l| !phase_op(kind, r.spell, l));
            // the stacking rows compare slots and buff packets. Every OP_HPUpdate line of the cast window is dropped here (it
            // is the bot's own that shows): the 2 s hit point timer finding `last_hp` stale (mob.cpp:1527,
            // client_process.cpp:108-111), and whether it is stale is the state the row before left (#nukebuffs, #set
            // hp_full), not the spells (cur is the same in every packet, only max shows the buff). The stats window drops
            // it for the same reason; the effect kind keeps it
            if kind_is_stack(kind) && what == "cast" {
                x.retain(|l| {
                    l.split(' ').nth(2).map(|o| o.trim_end_matches(':')) != Some("OP_HPUpdate")
                });
            }
            if !x.is_empty() {
                detail(kind, r, what, a, b, &x);
            }
            d.extend(x.into_iter().map(|x| format!("{what}: {x}")));
        }
        let (a, b) = (&cpp[i].tics, &rust[i].tics);
        // a tic of the 6 s buff timer may fall in one window and not the other
        if a.len() != b.len()
            || a.iter()
                .zip(b)
                .any(|(x, y)| x.0 != y.0 || x.1.abs_diff(y.1) > 1)
        {
            d.push(format!("tics: C++ {a:?} Rust {b:?}"));
        }
        let verdict = if d.is_empty() { "PASS" } else { "FAIL" };
        if !d.is_empty() {
            for (side, w) in [("C++", &cpp[i]), ("Rust", &rust[i])] {
                for l in &w.timeline {
                    eprintln!("SPTIME {kind} {} {side} {l}", r.spell);
                }
            }
        }
        eprintln!(
            "SPRESULT {kind} {} spell {} {:?}{} target {} fx [{}] {verdict} C++ [{}] {}",
            r.why,
            r.spell,
            r.name,
            r.second
                .as_ref()
                .map(|(s, n)| format!(" then {s} {n:?}"))
                .unwrap_or_default(),
            r.target_type,
            r.fx,
            sketch(&cpp[i].cast),
            d.join(" | ")
        );
        if !d.is_empty() && !KNOWN.iter().any(|(k, id, _)| *k == kind && *id == r.spell) {
            failed.push(format!("{} {:?}: {}", r.spell, r.name, d.join(" | ")));
        }
    }
    assert!(
        cpp_err.is_none(),
        "{kind}: C++ scenario failed: {cpp_err:?}"
    );
    assert!(
        rust_err.is_none(),
        "{kind}: Rust scenario failed: {rust_err:?}"
    );
    assert_eq!(cpp.len(), rows.len(), "{kind}: the C++ run stopped early");
    assert_eq!(rust.len(), rows.len(), "{kind}: the Rust run stopped early");
    assert!(
        failed.is_empty(),
        "{kind}: spells that differ:\n{}",
        failed.join("\n")
    );
}

/// The packets of the ops that differ, both sides, as hex (the first 96 bytes): the reading aid of a FAIL line.
fn detail(
    kind: &str,
    r: &Row,
    which: &str,
    a: &[diff::Entry],
    b: &[diff::Entry],
    diffs: &[String],
) {
    let ops: std::collections::BTreeSet<&str> = diffs
        .iter()
        .filter_map(|d| d.split(' ').nth(2).map(|o| o.trim_end_matches(':')))
        .collect();
    for (side, t) in [("C++", a), ("Rust", b)] {
        for e in t {
            if ops.contains(e.op.as_str()) {
                let hex: String = e
                    .body
                    .iter()
                    .take(160)
                    .map(|x| format!("{x:02x}"))
                    .collect();
                eprintln!("SPDETAIL {kind} {} {which} {side} {} {hex}", r.spell, e.op);
                // a popup (the stats window) as text, one line per tag
                if e.op == "OP_OnLevelMessage" {
                    let text: String = e
                        .body
                        .iter()
                        .map(|&b| {
                            if (32..127).contains(&b) {
                                b as char
                            } else {
                                ' '
                            }
                        })
                        .collect();
                    eprintln!("SPTEXT {kind} {} {side} {text}", r.spell);
                }
            }
        }
    }
}

// The tests: one per batch. Without the PEQ database and the C++ build (`EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN`,
// `EQBOT_CPP_SRC`) `agree_class` returns at once, as for the other kinds.

fn run_batch(kind: &'static str, batch: u32) {
    BATCH.store(batch, Ordering::SeqCst);
    let _ = NOISE.len();
    super::agree_class(kind, CLASS);
}

macro_rules! batches {
    ($($name:ident: $kind:literal $n:literal,)*) => { $(
        #[test]
        fn $name() { run_batch($kind, $n); }
    )* };
}

batches! {
    cpp_and_rust_agree_on_spell_effects_batch_0: "spfx" 0,
    cpp_and_rust_agree_on_spell_effects_batch_1: "spfx" 1,
    cpp_and_rust_agree_on_spell_effects_batch_2: "spfx" 2,
    cpp_and_rust_agree_on_spell_effects_batch_3: "spfx" 3,
    cpp_and_rust_agree_on_spell_effects_batch_4: "spfx" 4,
    cpp_and_rust_agree_on_spell_effects_batch_5: "spfx" 5,
    cpp_and_rust_agree_on_spell_effects_batch_6: "spfx" 6,
    cpp_and_rust_agree_on_spell_effects_batch_7: "spfx" 7,
    cpp_and_rust_agree_on_buff_stacking_a_then_b: "spst" 0,
    cpp_and_rust_agree_on_buff_stacking_b_then_a: "spst" 1,
    cpp_and_rust_agree_on_buff_stacking_more_pairs_a_then_b: "spst" 2,
    cpp_and_rust_agree_on_buff_stacking_more_pairs_b_then_a: "spst" 3,
}

// ---------------------------------------------------------------------------------------------------------------
// Resist rates (DIFF_COMBAT's method): a level 60 wizard on a GM account casts a nuke of each resist type at NPCs of
// another level and resist value, `#castspell` every half second, 100 million hit points (nothing dies).

use super::combatstats::{Fighter, Mode, Npc, Table, enabled, play, swings};

/// The nukes: (resist type, name, spell id), a plain `CurrentHP` effect and no second one, no resist adjustment
/// (`ResistDiff` 0 or -10) except the fire and cold ones that the table has no better.
const NUKES: &[(&str, u32)] = &[
    ("magic", 1639),
    ("fire", 1637),
    ("cold", 1641),
    ("poison", 7995),
    ("disease", 5334),
    ("chromatic", 8006),
];

/// (npc level, resist value) of each config.
const CONFIGS: &[(u32, u32)] = &[(50, 0), (60, 0), (70, 0), (60, 100), (60, 200)];

fn cast_secs() -> u64 {
    std::env::var("EQBOT_RESIST_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(240)
}

#[test]
fn resist_rates_by_resist_type_level_gap_and_resist_value() {
    if !enabled() {
        eprintln!("diff_spells: EQBOT_COMBAT=1 not set, skipping the resist statistics");
        return;
    }
    let mut fighters = vec![];
    let mut labels = vec![];
    let mut spells_of: Vec<u32> = vec![];
    // EQBOT_RESIST_ONLY=magic,chromatic: only these resist types
    let only = std::env::var("EQBOT_RESIST_ONLY").unwrap_or_default();
    for &(kind, spell) in NUKES {
        if !only.is_empty() && !only.split(',').any(|o| o == kind) {
            continue;
        }
        for &(level, resist) in CONFIGS {
            let cmd: &'static str = Box::leak(format!("#castspell {spell}").into_boxed_str());
            labels.push(format!(
                "{kind} spell {spell}, NPC level {level} resist {resist}"
            ));
            spells_of.push(spell);
            fighters.push(Fighter {
                label: labels.last().unwrap().clone(),
                class: CLASS,
                level: 60,
                npc: Npc {
                    level,
                    class: 1,
                    hp: 100_000_000,
                    dmg: (1, 2),
                    delay: 30,
                    resist,
                    aggro_radius: 1,
                    ..Default::default()
                },
                mode: Mode::Cast(cmd, 500),
                tank: true,
                secs: cast_secs(),
                slot: fighters.len(),
            });
        }
    }
    let Some(p) = play("resist", fighters.clone(), vec![]) else {
        return;
    };
    for (side, runs) in [("C++", &p.cpp), ("Rust", &p.rust)] {
        for r in runs {
            assert!(r.err.is_none(), "{side} {}: {:?}", r.label, r.err);
        }
    }
    let mut t = Table::new(
        "resists: a level 60 wizard's nuke by resist type against NPCs of level 50, 60, 70 and resist 0, 100, 200",
    );
    for (i, f) in fighters.iter().enumerate() {
        let spell = spells_of[i];
        let tally = |r: &super::combatstats::CharRun| {
            // one cast per mark: the damage packets of that spell from the bot to its NPC until the next mark
            let (mut casts, mut landed, mut dmg) = (0u64, 0u64, vec![]);
            let sw: Vec<_> = swings(&r.cap)
                .into_iter()
                .filter(|s| s.spell == spell && s.source == r.me && s.target == r.npc)
                .collect();
            for (k, m) in r.marks.iter().enumerate() {
                let end = r.marks.get(k + 1);
                let hits: Vec<_> = sw
                    .iter()
                    .filter(|s| s.at >= *m && end.is_none_or(|e| s.at < *e))
                    .collect();
                casts += 1;
                if hits.iter().any(|s| s.dmg > 0) {
                    landed += 1;
                    dmg.push(hits.iter().map(|s| f64::from(s.dmg)).sum::<f64>());
                }
            }
            (casts, landed, dmg)
        };
        let (a, b) = (tally(&p.cpp[i]), tally(&p.rust[i]));
        if std::env::var("EQBOT_RESIST_DEBUG").is_ok() {
            for (side, r) in [("C++", &p.cpp[i]), ("Rust", &p.rust[i])] {
                let sw: Vec<_> = swings(&r.cap)
                    .into_iter()
                    .filter(|s| s.spell == spell && s.source == r.me && s.target == r.npc)
                    .collect();
                let line: String = r
                    .marks
                    .iter()
                    .enumerate()
                    .map(|(k, m)| {
                        let end = r.marks.get(k + 1);
                        if sw
                            .iter()
                            .any(|s| s.at >= *m && end.is_none_or(|e| s.at < *e) && s.dmg > 0)
                        {
                            '1'
                        } else {
                            '0'
                        }
                    })
                    .collect();
                eprintln!("RESISTDEBUG {} {side} {line}", f.label);
            }
        }
        t.prop(
            &f.label,
            "landed (not fully resisted)",
            (a.1, b.1),
            (a.0, b.0),
        );
        t.values(&f.label, "damage of a landed nuke", &a.2, &b.2);
    }
    t.finish(p.secs, 20);
}

#[test]
fn the_stats_popup_loses_its_current_vitals_and_keeps_its_length() {
    let text = b"HP: <c \"#FF0000\">1,957</c> / <c \"#00FF00\">2,077</c><br>AC: 5\0\0\0\0\0\0\0\0";
    let out = blank_vitals(text);
    assert_eq!(out.len(), text.len());
    let end = out.iter().position(|&b| b == 0).unwrap();
    assert_eq!(
        &out[..end],
        b"HP: V / <c \"#00FF00\">2,077</c><br>AC: 5".as_slice()
    );
}

#[test]
fn the_buff_list_loses_its_tics_only() {
    let mut b = vec![0x38, 0, 0, 0, 0x5d, 1, 0, 0, 1, 2, 0];
    b.extend([0, 0, 0, 0, 0xcd, 2, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
    b.extend(b"Bot\0");
    b.extend([1, 0, 0, 0, 0x96, 0, 0, 0, 0xc2, 1, 0, 0, 0, 0, 0, 0]);
    b.extend(b"Bot\0");
    blank_buff_tics(&mut b);
    assert_eq!(&b[19..23], [0; 4]);
    assert_eq!(&b[15..19], [0xcd, 2, 0, 0]);
    let second = 11 + 16 + 4;
    assert_eq!(&b[second + 8..second + 12], [0; 4]);
    assert_eq!(&b[second + 4..second + 8], [0x96, 0, 0, 0]);
}

#[test]
fn a_phase_op_leaves_out_its_spell_and_op_only() {
    assert!(phase_op("spfx", 13077, "zone < OP_HPUpdate: C++ 2 Rust 1"));
    assert!(!phase_op("spfx", 13077, "zone < OP_Buff: C++ 0 Rust 1"));
    assert!(!phase_op("spfx", 643, "zone < OP_HPUpdate: C++ 1 Rust 0"));
    assert!(!phase_op("spst", 13077, "zone < OP_HPUpdate: C++ 2 Rust 1"));
}
