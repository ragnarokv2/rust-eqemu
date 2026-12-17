//! Death, experience, faction and quest hand-ins, C++ against Rust (`DIFF_DEATH.md`).
//!
//! Every scenario is a `kind` of the `diff_cpp` harness (`owns`): a script of named windows. Each window is the zone
//! packets one bot received while one thing happened (a kill, a death, a rez, a hand-in), taken on the C++ stack and
//! on the Rust stack by the same script, and `asserts` compares them window by window (`WINRESULT` lines) with the
//! rows of the database the scenario wrote (`DBDIFF` lines). Nothing here is random on purpose: NPCs are rows of the
//! scenario's own with a fixed level, one hit point and no damage, the characters are seeded.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use eq_bot::diff;
use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use mysql_async::prelude::Queryable;

mod corpse;
mod death;
mod faction;
mod handin;
mod xp;

/// The scenarios (`diff_cpp.rs` has one test each).
pub const KINDS: &[&str] = &[
    "dxp", "dgroup", "ddeath", "drez", "dfaction", "dhandin", "dcorpse", "dxpaa",
];

pub fn owns(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// The name a scenario's step has in the harness's step list.
pub fn name(kind: &str) -> &'static str {
    KINDS.iter().find(|k| **k == kind).copied().unwrap_or("d?")
}

/// The scratch database and the table prefix of the stack that is running ("" for C++): the second character is
/// made inside a step, after the first one entered, so the step needs to write its rows.
static DB: Mutex<Option<(mysql_async::Pool, String)>> = Mutex::new(None);

pub fn set_db(db: &(mysql_async::Pool, String)) {
    *DB.lock().unwrap() = Some(db.clone());
}

fn db() -> (mysql_async::Pool, String) {
    DB.lock().unwrap().clone().expect("diff_death::set_db")
}

/// What one window of the script left on the wire of one stack.
#[derive(Clone, Debug, Default)]
pub struct Window {
    pub name: String,
    /// what the database said when the window closed (`notes`): rows that must be equal on both stacks
    pub notes: Vec<String>,
    /// one entry per bot that listened (the first is the main character)
    pub bots: Vec<Vec<diff::Entry>>,
}

static WINDOWS: Mutex<BTreeMap<(String, bool), Vec<Window>>> = Mutex::new(BTreeMap::new());

fn keep(kind: &str, rust: bool, w: Vec<Window>) {
    WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert((kind.into(), rust), w);
}

/// The rows the character is seeded with before it enters the world (the `seed_sql` of the harness).
pub fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    match kind {
        "dxp" | "dgroup" | "dxpaa" => xp::seed_sql(kind, p, name),
        "ddeath" | "drez" | "dcorpse" => death::seed_sql(kind, p, name),
        "dfaction" => faction::seed_sql(p, name),
        "dhandin" => handin::seed_sql(p, name),
        _ => vec![],
    }
}

/// The NPCs and rules of the scenario, in the scratch database both stacks start from.
pub async fn prepare(
    c: &mut mysql_async::Conn,
    short: &str,
    spec: &CharSpec,
    kind: &str,
) -> Result<(), String> {
    // a zone with nothing in it but the scenario's own NPCs (nothing assists, aggroes or walks into the bot)
    let (x, y, z, h): (f32, f32, f32, f32) = c
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("the start point")?;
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
    if matches!(kind, "ddeath" | "drez" | "dcorpse") {
        // a dead player waits in the hover window (OP_RespawnWindow) for a rez or the bind point
        c.query_drop("REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:RespawnFromHover', 'true')")
            .await
            .map_err(|e| e.to_string())?;
    }
    let npcs = match kind {
        "dxp" | "dgroup" | "dxpaa" => xp::npcs(kind),
        "ddeath" | "drez" | "dcorpse" => death::npcs(),
        "dfaction" => faction::npcs(),
        "dhandin" => handin::npcs(),
        _ => vec![],
    };
    for (i, n) in npcs.iter().enumerate() {
        let id = 99_990_001 + i as u32;
        // a ring 15 units off, 6 apart: the bot walks to each in turn
        let (nx, ny) = (x + n.dx, y + 15.0 + 6.0 * i as f32 + n.dy);
        let first = match n.clone_of {
            // a real NPC of the PEQ database: nothing that makes it fight or walk, the rest as it is
            Some(real) => format!(
                "CREATE TEMPORARY TABLE t_n{id} SELECT * FROM npc_types WHERE name = '{real}' LIMIT 1"
            ),
            None => format!(
                "INSERT INTO npc_types (id, name, level, maxlevel, race, class, hp, gender, bodytype, mindmg, maxdmg, \
                 aggroradius, assistradius, npc_aggro, npc_faction_id, runspeed, AC, loottable_id, npc_spells_id, \
                 special_abilities, MR, CR, DR, FR, PR) \
                 VALUES ({id}, '{}', {lvl}, {lvl}, 1, 1, {hp}, 0, 1, {dmg}, {dmg}, 1, 0, 0, {fac}, 0, 0, 0, 0, '', 0, 0, 0, 0, 0)",
                n.name,
                lvl = n.level,
                hp = n.hp,
                dmg = n.dmg,
                fac = n.faction
            ),
        };
        let mut qs = vec![first];
        if n.clone_of.is_some() {
            qs.push(format!(
                "UPDATE t_n{id} SET id = {id}, name = '{}', aggroradius = 1, assistradius = 0, npc_aggro = 0, runspeed = 0, \
                 special_abilities = '', npc_spells_id = 0, loottable_id = 0, mindmg = 1, maxdmg = 1{}",
                n.name,
                if n.faction != 0 { format!(", npc_faction_id = {}", n.faction) } else { String::new() }
            ));
            qs.push(format!("INSERT INTO npc_types SELECT * FROM t_n{id}"));
        }
        qs.extend([
            format!("UPDATE t_sg SET id = {id}, name = 'ddeath{id}'"),
            "INSERT INTO spawngroup SELECT * FROM t_sg".to_string(),
            format!("INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)"),
            format!("UPDATE t_sp SET id = {id}, spawngroupID = {id}, x = {nx}, y = {ny}, z = {z}, heading = {h}, respawntime = 640000, variance = 0, pathgrid = 0"),
            "INSERT INTO spawn2 SELECT * FROM t_sp".to_string(),
        ]);
        for q in qs {
            c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
        }
        if let Some((primary, entries)) = &n.fac {
            c.query_drop(format!(
                "REPLACE INTO npc_faction (id, name, primaryfaction, ignore_primary_assist) VALUES ({}, '{}', {primary}, 0)",
                n.faction, n.name
            ))
            .await
            .map_err(|e| e.to_string())?;
            for (f, v, nv, t) in entries {
                c.query_drop(format!(
                    "REPLACE INTO npc_faction_entries (npc_faction_id, faction_id, value, npc_value, temp) VALUES ({}, {f}, {v}, {nv}, {t})",
                    n.faction
                ))
                .await
                .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

/// One NPC row of a scenario.
#[derive(Clone, Debug)]
pub struct Npc {
    pub name: String,
    pub level: u32,
    pub hp: u32,
    pub dmg: u32,
    /// `npc_types.npc_faction_id` (0: none); the rows it names are made from `fac`
    pub faction: u32,
    /// the NPC's faction list: the primary faction and the other factions a kill moves (faction, value, npc_value, temp)
    pub fac: Option<Faction>,
    /// the name of a row of the PEQ `npc_types` to copy (its stats, faction list and looks) instead of a plain row
    pub clone_of: Option<&'static str>,
    pub dx: f32,
    pub dy: f32,
}

pub fn write_quests(kind: &str, dir: &std::path::Path, short: &str) {
    if kind == "dhandin" {
        handin::write_quests(dir, short);
    }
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
    "OP_ManaUpdate",
    "OP_EnduranceUpdate",
    "OP_ManaChange",
    "OP_XTargetResponse",
    // the rolls of a fight: how many swings it took, and the hit points they left
    "OP_Damage",
    "OP_HPUpdate",
    // what the target of the target is, when the NPC's AI ticks
    "OP_TargetHoTT",
    // the NPC's combat state (`Mob::SendAddPlayerState`) and its bash, when it got a swing in before it died: a roll
    // and the AI's timing
    "OP_PlayerStateAdd",
    "OP_PlayerStateRemove",
    "OP_Stun",
    // a skill-up of the cast (a roll)
    "OP_SkillUpdate",
];

fn zone_rx(t: &[diff::Entry]) -> Vec<diff::Entry> {
    let mut rest = 0;
    t.iter()
        .filter(|e| e.link == "zone" && !e.sent && !NOISE.contains(&e.op.as_str()))
        // the logging system's GMSay line of the combat record (`LogCombatRecord`, a log category the C++ database
        // sends to GMs): the log settings of the server, no behaviour
        .filter(|e| {
            !(e.op == "OP_SpecialMesg"
                && String::from_utf8_lossy(&e.body).contains("[CombatRecord]"))
        })
        // OP_RestState: the first two of a window are the start of the fight (1) and its end (0, the rest timer); a
        // second pair is another swing before the bot's auto attack was off, a matter of timing
        .filter(|e| {
            e.op != "OP_RestState" || {
                rest += 1;
                rest <= 2
            }
        })
        .cloned()
        .collect()
}

/// The rows a query gives, one string per row (the database as the scenario sees it so far).
async fn rows(sql: &str) -> Vec<String> {
    let (pool, p) = db();
    let mut c = pool.get_conn().await.expect("diff_death: a connection");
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

fn mark(cap: &Capture) -> usize {
    cap.lock().unwrap().len()
}

fn since(cap: &Capture, from: usize) -> Vec<diff::Entry> {
    let to = mark(cap);
    zone_rx(&diff::trace(&cap.lock().unwrap()[from..to]))
}

/// A second character on its own account (`Eqbotdiffb`), seeded with `sql` (`{p}` = the stack's table prefix, `{name}`
/// = its name) before it enters the world; what it receives is kept in the returned capture.
async fn second_character(
    cfg: Config,
    spec: &CharSpec,
    sql: &[String],
) -> Result<(Bot, String, Capture), String> {
    let cap = Capture::default();
    let mut cfg = cfg;
    cfg.capture = Some(cap.clone());
    let mut spec = spec.clone();
    spec.name = format!("{}b", spec.name);
    let mut b = Bot::connect(cfg)
        .await
        .map_err(|e| format!("b connect: {e}"))?;
    b.login("botuser2", "botpass")
        .await
        .map_err(|e| format!("b login: {e}"))?;
    b.create_character(&spec)
        .await
        .map_err(|e| format!("b create: {e}"))?;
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
        .map_err(|e| format!("b enter: {e}"))?;
    b.wait_until(
        |m| m.spawns.values().any(|s| s.info.is_npc),
        Duration::from_secs(15),
    )
    .await
    .map_err(|e| format!("b npcs: {e}"))?;
    tokio::time::sleep(Duration::from_secs(1)).await;
    Ok((b, spec.name, cap))
}

/// Walk up to the NPC called `name`, attack it until it is dead and wait for what follows. The returned id is the
/// NPC's entity id (the corpse keeps it).
async fn kill(bot: &mut Bot, name: &str) -> Result<u16, String> {
    let id = super::walk_to_npc(bot, name, 2.0).await?;
    bot.target_id(id);
    tokio::time::sleep(Duration::from_millis(300)).await;
    bot.auto_attack(true);
    let dead = bot
        .wait_until(
            |m| m.dead.contains_key(&id) || m.spawns.get(&id).is_none_or(|s| s.info.hp_pct == 0),
            Duration::from_secs(120),
        )
        .await;
    bot.auto_attack(false);
    dead.map_err(|e| format!("{name} did not die: {e}"))?;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    Ok(id)
}

pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<(), String> {
    let r = match kind {
        "dxp" | "dgroup" | "dxpaa" => xp::step(kind, bot, cap, cfg_b, spec).await,
        "ddeath" | "drez" => death::step(kind, bot, cap, cfg_b, spec).await,
        "dfaction" => faction::step(bot, cap).await,
        "dhandin" => handin::step(bot, cap).await,
        "dcorpse" => corpse::step(bot, cap, cfg_b, spec).await,
        _ => Err((vec![], format!("no scenario {kind}"))),
    };
    match r {
        Ok(w) => {
            keep(kind, rust, w);
            Ok(())
        }
        Err((w, e)) => {
            keep(kind, rust, w);
            Err(e)
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The comparison
// ---------------------------------------------------------------------------------------------------------------------

/// Ops whose body holds a roll (the damage, the hit points left): only counted.
const COUNT_ONLY: &[&str] = &[];

/// One line a person can read per packet: what an experience, a message or a death says.
fn describe(e: &diff::Entry) -> String {
    let b = &e.body;
    let u = |at: usize| {
        b.get(at..at + 4)
            .map(|x| u32::from_le_bytes(x.try_into().unwrap()))
            .unwrap_or(0)
    };
    match e.op.as_str() {
        "OP_ExpUpdate" => format!("OP_ExpUpdate(exp {}, aa {})", u(0), u(4)),
        "OP_FormattedMessage" => format!(
            "OP_FormattedMessage(id {} type {} {:?})",
            u(4),
            u(8),
            String::from_utf8_lossy(b.get(12..).unwrap_or_default()).replace('\0', "|")
        ),
        "OP_SimpleMessage" => format!("OP_SimpleMessage(id {} type {})", u(0), u(4)),
        "OP_LevelUpdate" => format!("OP_LevelUpdate(level {} exp {})", u(0), u(8)),
        "OP_DeleteSpawn" => format!(
            "OP_DeleteSpawn(id {} decay {})",
            u(0),
            b.get(4).copied().unwrap_or(0)
        ),
        "OP_Death" => format!(
            "OP_Death(spawn {} killer {} corpse {} skill {} spell {} bind {} dmg {})",
            u(0),
            u(4),
            u(8),
            u(12),
            u(16),
            u(20),
            u(24)
        ),
        "OP_RestState" => format!("OP_RestState({})", hex(b)),
        // the text of a chat line, a special message or a popup: the printable run of the body
        "OP_ChannelMessage" | "OP_SpecialMesg" | "OP_ColoredText" | "OP_OnLevelMessage" => {
            let text: String = b
                .iter()
                .map(|&c| {
                    if (32..127).contains(&c) {
                        c as char
                    } else {
                        '|'
                    }
                })
                .collect();
            let text = text
                .split('|')
                .filter(|p| p.len() > 1)
                .collect::<Vec<_>>()
                .join("|");
            format!("{}({text})", e.op)
        }
        "OP_PlayerStateAdd" => format!("OP_PlayerStateAdd({})", hex(b)),
        op => format!("{op}({} bytes)", b.len()),
    }
}

/// What a window that holds a zone-in is compared on: the zone-in itself (the profile, the doors, the wear changes, the
/// buffs, the extras that are the zoning scenario's) is not the death's.
const RESPAWN_OPS: &[&str] = &[
    "OP_ZonePlayerToBind",
    "OP_ExpUpdate",
    "OP_SpecialMesg",
    "OP_SimpleMessage",
    "OP_DeleteSpawn",
    "OP_Death",
    "OP_BecomeCorpse",
];

/// What the window of an accepted resurrection is compared on: the offer's answer (the actions of the spell, the
/// sickness buff, the experience given back, the zone change that takes the player to the corpse) and not the zone-in.
const ACCEPT_OPS: &[&str] = &[
    "OP_Action",
    "OP_BuffCreate",
    "OP_RequestClientZoneChange",
    "OP_ZonePlayerToBind",
    "OP_ExpUpdate",
    "OP_SpecialMesg",
    "OP_SimpleMessage",
    "OP_Death",
];

/// The ops that differ between two windows, one line each (empty: they agree).
fn compare(a: &[diff::Entry], b: &[diff::Entry], only: &[&str]) -> Vec<String> {
    let keep = |e: &&diff::Entry| only.is_empty() || only.contains(&e.op.as_str());
    let (mut ta, mut tb): (Vec<_>, Vec<_>) = (
        a.iter().filter(keep).cloned().collect(),
        b.iter().filter(keep).cloned().collect(),
    );
    for t in [&mut ta, &mut tb] {
        for e in t.iter_mut() {
            if COUNT_ONLY.contains(&e.op.as_str()) {
                e.body.clear();
            }
            // the damage of the killing blow is a roll; the bind zone a new character got is one too (the start rows
            // of a race, class and deity are picked from at random)
            if e.op == "OP_Death" && e.body.len() >= 28 {
                e.body[20..28].fill(0);
            }
        }
    }
    let rep = diff::compare(&ta, &tb, &super::masks(), &[]);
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

fn hex(b: &[u8]) -> String {
    b.iter().take(48).map(|x| format!("{x:02x}")).collect()
}

fn show(t: &[diff::Entry]) -> String {
    t.iter().map(describe).collect::<Vec<_>>().join(" ; ")
}

/// A faction row set: the faction id and its entries (faction, value, temp, sign).
pub type Faction = (u32, Vec<(u32, i32, i32, u8)>);

type Steps<'a> = &'a [(&'static str, Option<String>)];

/// Scenarios whose differences are understood: (kind, window, why). Anything else fails the test.
const KNOWN: &[(&str, &str, &str)] = &[(
    "dhandin",
    "a flask and 5 platinum to the probe",
    "open: the quest calls act when the script returns here (the Rust engine runs on its own thread and queues them), \
     the C++ acts at once: `GetEXP`, `GetCarriedMoney` and `CountItem` read right after `AddEXP`, `AddMoneyToPP` and \
     `SummonItem` in the same event differ, and the Rust zone sends one more `OP_MoneyUpdate`. The return values \
     (nil), the faction \
     lines and the final experience, money and faction rows agree",
)];

/// The table of `WINRESULT` lines and the failure when a window or a database row differs.
pub fn asserts(
    kind: &str,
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
    assert!(
        cpp_err.is_none(),
        "{kind}: the C++ scenario failed: {cpp_err:?}"
    );
    assert!(
        rust_err.is_none(),
        "{kind}: the Rust scenario failed: {rust_err:?}"
    );
    let w = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cpp = w
        .get(&(kind.to_string(), false))
        .cloned()
        .unwrap_or_default();
    let rust = w
        .get(&(kind.to_string(), true))
        .cloned()
        .unwrap_or_default();
    assert!(!cpp.is_empty(), "{kind}: the C++ run left no windows");
    assert_eq!(
        cpp.len(),
        rust.len(),
        "{kind}: the windows differ in number"
    );
    let mut failed = vec![];
    let (mut same, mut diffs) = (0, 0);
    for (a, b) in cpp.iter().zip(&rust) {
        let mut d = vec![];
        for (n, (ta, tb)) in a.bots.iter().zip(&b.bots).enumerate() {
            let only: &[&str] = if a.name.starts_with("respawn") {
                RESPAWN_OPS
            } else if a.name.starts_with("the player accepts") {
                ACCEPT_OPS
            } else {
                &[]
            };
            d.extend(
                compare(ta, tb, only)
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
                            "WINDETAIL {kind} {:?} bot {n} {side} {}",
                            a.name,
                            describe(e)
                        );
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
            if !KNOWN.iter().any(|(k, n, _)| *k == kind && *n == a.name) {
                failed.push(format!("{}: {}", a.name, d.join(" | ")));
            }
        }
    }
    eprintln!("WINSUM {kind}: {same} SAME, {diffs} DIFF");
    // the rows the scenario wrote: only the ones that are no timing (the harness's list, minus the experience that
    // is what these scenarios measure)
    let db: Vec<&String> = rows
        .iter()
        .filter(|r| {
            // a skill that went up by a roll (the casting skills of a cleric, the weapon skills of a fighter)
            !(r.starts_with("character_skills[") && r.contains("].value:"))
        })
        .filter(|r| {
            // a corpse row rewritten after the first save carries a byte of the C++ corpse's `eye_color_1` that no code
            // ever sets (253, 28 and 0 were seen): uninitialised memory
            !(r.starts_with("character_corpses[") && r.contains("].eye_color_1:"))
        })
        .filter(|r| {
            // the second character (the cleric, the bystander) regenerates while the scenario runs: its saved vitals
            // are the tics so far
            !(r.starts_with("character_data[1].")
                && ["cur_hp:", "mana:", "endurance:"]
                    .iter()
                    .any(|c| r["character_data[1].".len()..].starts_with(c)))
        })
        .filter(|r| {
            // a resurrection's experience is saved by the Rust zone at once and not by the C++ one (`SetEXP` does not
            // save: exp.cpp:996); the window of the accept compares it on the wire
            !(kind == "drez" && r.starts_with("character_data[0].exp:"))
        })
        .filter(|r| {
            r.starts_with("character_data[0].exp:")
                || !super::KNOWN_DB_DIFFS
                    .iter()
                    .any(|(col, _)| r.starts_with(&format!("{col}:")))
        })
        .collect();
    for r in rows {
        eprintln!("DBDIFF {kind}: {r}");
    }
    assert!(
        failed.is_empty(),
        "{kind}: windows that differ:\n{}",
        failed.join("\n")
    );
    assert!(db.is_empty(), "{kind}: database differences: {db:?}");
}
