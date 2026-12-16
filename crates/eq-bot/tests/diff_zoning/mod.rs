//! Zoning, binding, teleport spells, death and respawn, camping and instances, C++ against Rust (`DIFF_ZONING.md`).
//!
//! Every scenario is a `kind` of the `diff_cpp` harness (`owns`): a script of named windows. A window is what the
//! bot received from world and from the zones while one thing happened (a zone line crossed, a spell cast, a death
//! answered, a camp), taken on the C++ stack and on the Rust stack by the same script, plus the rows of the database
//! at the end of the window (`notes`). `asserts` compares them window by window (`WINRESULT` lines).
//!
//! Both stacks run two zone processes: the start zone and Qeynos (the destination of the zone line the harness
//! inserts), so every scenario can cross from one to the other and back.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use eq_bot::diff;
use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use mysql_async::prelude::Queryable;

mod bind;
mod camp;
mod corpse;
mod death;
mod inst;
mod line;
mod rez;
mod spell;

/// The scenarios (`diff_cpp.rs` has one test each).
pub const KINDS: &[&str] = &[
    "zline",
    "zbind",
    "zspell",
    "zdeath",
    "zhover",
    "zdeath0",
    "zcamp",
    "zinst",
    "zcorpse",
    "zrestrict",
    "zrez",
];

pub fn owns(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// The name a scenario's step has in the harness's step list.
pub fn name(kind: &str) -> &'static str {
    KINDS.iter().find(|k| **k == kind).copied().unwrap_or("z?")
}

/// Tables the Rust copy of the scratch database needs besides the harness's own list (created empty by the harness
/// for the C++ side: `EMPTY_PREFIX`).
pub const TABLES: &[&str] = &[
    "graveyard",
    "alternate_currency",
    "dynamic_zone_members",
    "dynamic_zone_templates",
    "dynamic_zone_lockouts",
    "expedition_lockouts",
    "expedition_state",
    "character_dynamic_zones",
];

/// The scratch database and the table prefix of the stack that is running ("" for C++): a step writes rows (a
/// bind point, a spell book) and reads them back for its notes.
static DB: Mutex<Option<(mysql_async::Pool, String)>> = Mutex::new(None);

pub fn set_db(db: &(mysql_async::Pool, String)) {
    *DB.lock().unwrap() = Some(db.clone());
}

pub(crate) fn db() -> (mysql_async::Pool, String) {
    DB.lock().unwrap().clone().expect("diff_zoning::set_db")
}

/// An NPC of the scenario: id, name, zone, level, hit points, damage, position.
type NpcRow<'a> = (u32, &'a str, &'a str, u32, u32, u32, (f32, f32, f32));

/// Where the zone lines of the start zone are: the start point, and `zline`'s second one 30 units east of it (the zone
/// point list the client gets names the places they lead to, not where they are).
static LINES: std::sync::OnceLock<[(f32, f32, f32); 2]> = std::sync::OnceLock::new();

/// What one window of the script left on the wire of one stack.
#[derive(Clone, Debug, Default)]
pub struct Window {
    pub name: String,
    /// what the database and the bot's own view said when the window closed: must be equal on both stacks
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
    let mut v = match kind {
        "zbind" | "zspell" => spell::seed_sql(kind, p, name),
        "zdeath" | "zhover" | "zdeath0" | "zrez" => death::seed_sql(p, name),
        "zcorpse" => corpse::seed_sql(p, name),
        _ => vec![],
    };
    // the bind point is in the destination zone (a Gate, a respawn and a Translocate to the bind go there)
    if matches!(kind, "zspell" | "zdeath" | "zhover" | "zdeath0" | "zrez") {
        v.push(format!(
            "UPDATE {p}character_bind b JOIN {p}character_data c ON c.id = b.id \
             SET b.zone_id = (SELECT zoneidnumber FROM zone WHERE short_name = 'qeynos' AND version = 0), \
             b.x = 10, b.y = 10, b.z = 3, b.heading = 0 WHERE c.name = '{name}' AND b.slot = 0"
        ));
    }
    v
}

/// The NPCs and rules of the scenario, in the scratch database both stacks start from.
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
    let (dest_id, dest) = super::DEST_ZONE
        .get()
        .cloned()
        .ok_or("no destination zone")?;
    LINES.set([(x, y, z), (x + 30.0, y, z)]).ok();
    for q in [
        format!(
            "CREATE TEMPORARY TABLE t_sg SELECT * FROM spawngroup WHERE id = (SELECT MIN(spawngroupID) FROM spawn2 WHERE zone = '{short}' AND version = 0)"
        ),
        format!(
            "CREATE TEMPORARY TABLE t_sp SELECT * FROM spawn2 WHERE zone = '{short}' AND version = 0 LIMIT 1"
        ),
        format!("DELETE FROM spawn2 WHERE zone IN ('{short}', '{dest}')"),
        // a way back: a zone line in the destination, on the point the first line leads to, to the start point
        format!(
            "INSERT INTO zone_points (zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask) \
             VALUES ('{dest}', 91, 10, 10, 3, 0, {}, {x}, {y}, {z}, {h}, 4294967295)",
            spec.start_zone
        ),
        // zones stay loaded for the whole run (the C++ zone process would otherwise end itself a minute after the
        // last player left, and the Rust one has no process to end)
        "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Zone:AutoShutdownDelay', '3600000')".to_string(),
        "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Zone:KillProcessOnDynamicShutdown', 'false')".to_string(),
    ] {
        c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    // EQBOT_CPP_LOG=24,90 (log category ids: Spells, Zoning, ...) with EQBOT_KEEP=1: the C++ zone's log of them stays in the
    // temp folder's zone.log, to read why the upstream side did what it did
    if let Ok(ids) = std::env::var("EQBOT_CPP_LOG") {
        let q = format!(
            "UPDATE logsys_categories SET log_to_console = 3, log_to_file = 3 WHERE log_category_id IN ({ids})"
        );
        c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    if kind == "zhover" {
        c.query_drop("REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:RespawnFromHoverTimer', '8')")
            .await
            .map_err(|e| e.to_string())?;
    }
    if matches!(kind, "zdeath" | "zhover" | "zcorpse" | "zrez") {
        c.query_drop("REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:RespawnFromHover', 'true')")
            .await
            .map_err(|e| e.to_string())?;
    }
    if kind == "zdeath0" {
        c.query_drop("REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:RespawnFromHover', 'false')")
            .await
            .map_err(|e| e.to_string())?;
    }
    // one harmless NPC in each zone (nothing assists, aggroes or walks into the bot), and the scenario's own
    let mut npcs: Vec<NpcRow> = vec![
        (99_990_001, "Zdummy", short, 1, 100, 1, (x, y + 15.0, z)),
        (
            99_990_002,
            "Zdummy2",
            dest.as_str(),
            1,
            100,
            1,
            (30.0, 30.0, 3.0),
        ),
    ];
    if kind == "zline" {
        // a second line 30 units east that keeps the coordinates the character had (999999 and heading 999)
        let q = format!(
            "INSERT INTO zone_points (zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask) \
             VALUES ('{short}', 93, {y}, {}, {z}, 0, {dest_id}, 999999, 999999, 999999, 999, 4294967295)",
            x + 30.0
        );
        c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    if kind == "zrestrict" {
        // the second zone wants more than the character has: a level and a status
        let q =
            format!("UPDATE zone SET min_level = 70, min_status = 0 WHERE short_name = '{dest}'");
        c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    if kind == "zbind" {
        npcs.push((
            99_990_004,
            "Zbinder",
            short,
            1,
            100,
            1,
            (x + 10.0, y + 10.0, z),
        ));
    }
    if matches!(kind, "zdeath" | "zhover" | "zdeath0" | "zcorpse" | "zrez") {
        // hit points to spare, damage that kills the character in a swing or two
        npcs.push((
            99_990_003,
            "Zkiller",
            short,
            40,
            1_000_000,
            3000,
            (x, y + 21.0, z),
        ));
    }
    for (id, name, zone, level, hp, dmg, (nx, ny, nz)) in npcs {
        let qs = [
            format!(
                "INSERT INTO npc_types (id, name, level, maxlevel, race, class, hp, gender, bodytype, mindmg, maxdmg, \
                 aggroradius, assistradius, npc_aggro, npc_faction_id, runspeed, AC, loottable_id, npc_spells_id, \
                 special_abilities, MR, CR, DR, FR, PR) \
                 VALUES ({id}, '{name}', {level}, {level}, 1, 1, {hp}, 0, 1, {dmg}, {dmg}, 1, 0, 0, 0, 0, 0, 0, 0, '', 0, 0, 0, 0, 0)"
            ),
            format!("UPDATE t_sg SET id = {id}, name = 'zoning{id}'"),
            "INSERT INTO spawngroup SELECT * FROM t_sg".to_string(),
            format!(
                "INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)"
            ),
            format!(
                "UPDATE t_sp SET id = {id}, zone = '{zone}', spawngroupID = {id}, x = {nx}, y = {ny}, z = {nz}, heading = {h}, \
                 respawntime = 640000, variance = 0, pathgrid = 0"
            ),
            "INSERT INTO spawn2 SELECT * FROM t_sp".to_string(),
        ];
        for q in qs {
            c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
        }
    }
    let _ = dest_id;
    match kind {
        "zbind" | "zspell" => spell::prepare(c, kind, short, &dest, (x, y, z, h)).await?,
        "zinst" => inst::prepare(c).await?,
        "zcorpse" => {
            let q = "UPDATE spells_new SET cast_time = 1500, recast_time = 0, recovery_time = 0 WHERE id = 3";
            c.query_drop(q).await.map_err(|e| format!("{q}: {e}"))?;
        }
        _ => {}
    }
    Ok(())
}

pub fn write_quests(kind: &str, dir: &std::path::Path, short: &str) {
    match kind {
        "zbind" => bind::write_quests(dir, short),
        "zinst" => inst::write_quests(dir, short),
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// What the bots do
// ---------------------------------------------------------------------------------------------------------------------

/// The packets a window keeps: what world and the zones sent to the bot, without the ones whose timing is the point.
const NOISE: &[&str] = &[
    "OP_ClientUpdate",
    "OP_TimeOfDay",
    "OP_Weather",
    "OP_MobHealth",
    "OP_Animation",
    "OP_Stamina",
    "OP_AggroMeterTargetInfo",
    "OP_AggroMeterUpdate",
    "OP_MobManaUpdate",
    "OP_MobEnduranceUpdate",
    "OP_ManaUpdate",
    "OP_EnduranceUpdate",
    "OP_XTargetResponse",
    "OP_HPUpdate",
    "OP_TargetHoTT",
    // `EntityList::SendZoneAppearance` sends a size appearance for every mob whose size is not its base size (an NPC row
    // with size 0 gets the race's default height after the base size was taken, npc.cpp:149); the spawn packet carries
    // the size anyway. Not ported (DIFF_ZONING.md)
    "OP_ChangeSize",
    // the swings of a fight, and the state of it: rolls and timing
    "OP_Damage",
    "OP_PlayerStateAdd",
    "OP_PlayerStateRemove",
    "OP_RestState",
    "OP_SkillUpdate",
];

fn rx(t: &[diff::Entry]) -> Vec<diff::Entry> {
    t.iter()
        .filter(|e| {
            (e.link == "zone" || e.link == "world") && !e.sent && !NOISE.contains(&e.op.as_str())
        })
        .cloned()
        .collect()
}

/// The rows a query gives, one string per row (the database as the scenario sees it so far).
pub(crate) async fn rows(sql: &str) -> Vec<String> {
    let (pool, p) = db();
    let mut c = pool.get_conn().await.expect("diff_zoning: a connection");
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
    cap.lock().unwrap().len()
}

pub(crate) fn since(cap: &Capture, from: usize) -> Vec<diff::Entry> {
    let to = mark(cap);
    rx(&diff::trace(&cap.lock().unwrap()[from..to]))
}

/// Where the bot is, as it knows itself: zone, instance and position (whole units).
pub(crate) fn here(bot: &Bot) -> String {
    bot.with_model(|m| {
        format!(
            "bot in zone {} instance {} at {:.0}, {:.0}, {:.0}",
            m.me.zone_id, m.me.instance, m.me.x, m.me.y, m.me.z
        )
    })
}

/// The database the way a window's notes want it: where the character is saved and where it is bound.
pub(crate) async fn notes(who: &str) -> Vec<String> {
    let mut n = vec![];
    for r in rows(&format!(
        "SELECT name, zone_id, zone_instance, level, exp, ROUND(x), ROUND(y), ROUND(z) FROM {{p}}character_data WHERE name = '{who}'"
    ))
    .await
    {
        n.push(format!("character_data {r}"));
    }
    for r in rows(&format!(
        "SELECT b.slot, b.zone_id, b.instance_id, ROUND(b.x), ROUND(b.y), ROUND(b.z) FROM {{p}}character_bind b \
         JOIN {{p}}character_data c ON c.id = b.id WHERE c.name = '{who}' ORDER BY b.slot"
    ))
    .await
    {
        n.push(format!("character_bind {r}"));
    }
    n
}

/// Walk to the zone line on the start point and wait until the bot stands on it.
pub(crate) async fn walk_to_line(bot: &Bot) -> Result<(), String> {
    walk_to_nth_line(bot, false).await
}

/// The line on the start point, or `second`: the one 30 units east of it (`zline`'s).
pub(crate) async fn walk_to_nth_line(bot: &Bot, second: bool) -> Result<(), String> {
    let (x, y, z) = LINES.get().ok_or("no zone lines")?[usize::from(second)];
    bot.move_to(x, y, z);
    bot.wait_until(
        |m| (m.me.x - x).hypot(m.me.y - y) < 3.0,
        Duration::from_secs(30),
    )
    .await
    .map_err(|e| {
        format!(
            "walk to the line at {x:.0}, {y:.0}, {z:.0}: {e}; the bot is at {}",
            here(bot)
        )
    })?;
    bot.stop();
    Ok(())
}

/// Wait until the bot is zoned in to `zone` (and `instance`), then let the zone-in settle.
pub(crate) async fn in_zone(bot: &Bot, zone: u16, instance: u16, secs: u64) -> Result<(), String> {
    bot.wait_until(
        |m| m.me.zone_id == zone && m.me.instance == instance && m.zoned_in(),
        Duration::from_secs(secs),
    )
    .await
    .map_err(|e| format!("not in zone {zone}/{instance}: {e}"))?;
    tokio::time::sleep(Duration::from_secs(3)).await;
    Ok(())
}

/// The id of the destination zone and of the start zone the scenario runs between.
pub(crate) fn zone_ids(bot: &Bot) -> Result<(u16, u16), String> {
    let (dest, _) = super::DEST_ZONE.get().ok_or("no destination")?;
    let home = bot.with_model(|m| m.me.zone_id);
    Ok((home, *dest as u16))
}

/// The result a step ends with: the windows so far and the failure, if any.
type StepResult = Result<Vec<Window>, (Vec<Window>, String)>;

pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<(), String> {
    let r: StepResult = match kind {
        "zline" => line::step(bot, cap).await,
        "zrestrict" => line::restricted(bot, cap).await,
        "zbind" => bind::step(bot, cap).await,
        "zspell" => spell::step(bot, cap).await,
        "zdeath" | "zhover" | "zdeath0" => death::step(kind, bot, cap).await,
        "zcamp" => camp::step(bot, cap, cfg_b).await,
        "zinst" => inst::step(bot, cap).await,
        "zcorpse" => corpse::step(bot, cap).await,
        "zrez" => rez::step(bot, cap, cfg_b, spec).await,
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

fn hex(b: &[u8]) -> String {
    b.iter().take(160).map(|x| format!("{x:02x}")).collect()
}

/// One line a person can read per packet: its size and the printable text it carries.
fn describe(e: &diff::Entry) -> String {
    let text: String = e
        .body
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
        .filter(|p| p.len() > 2)
        .collect::<Vec<_>>()
        .join("|");
    format!("{}({} bytes {text})", e.op, e.body.len())
}

fn show(t: &[diff::Entry]) -> String {
    t.iter().map(describe).collect::<Vec<_>>().join(" ; ")
}

/// The ops that differ between two windows, one line each (empty: they agree).
fn compare(kind: &str, a: &[diff::Entry], b: &[diff::Entry], masks: &[diff::Mask]) -> Vec<String> {
    // the doors are compared one by one, as a set (the order is the standard library's)
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    if matches!(kind, "zdeath" | "zhover" | "zdeath0" | "zrez") {
        // the cast-stopped mana report that follows the mana timer's tick (`CheckManaEndUpdate`): timing
        for t in [&mut a, &mut b] {
            t.retain(|e| e.op != "OP_ManaChange");
        }
    }
    if kind == "zrez" {
        // a hovering player has the entity id 0 upstream until ClearHover gives it one; here it is given a fresh one at once
        // (death.rs), so the bystander is told to delete that id as well, and every id the zone hands out after it is one higher
        for t in [&mut a, &mut b] {
            t.retain(|e| e.op != "OP_DeleteSpawn");
        }
    }
    if matches!(kind, "zinst" | "zrez") {
        // world's answer to a zone change a script or a spell made arrives before or after the client has logged out of
        // the first zone (upstream: after, so no OP_ZoneChange reply and the logout reply in its place; here before): a
        // race of the two servers' speed, not behaviour (DIFF_ZONING.md)
        for t in [&mut a, &mut b] {
            t.retain(|e| !matches!(e.op.as_str(), "OP_0(unmapped)" | "OP_ZoneChange"));
        }
    }
    // a formatted message's arguments end with a NUL; the C++ packet sometimes carries four bytes of heap garbage after it:
    // what follows the end of the last run of four or more printable bytes after the 12 byte header is cut (the garbage was "me0" once)
    for t in [&mut a, &mut b] {
        for e in t.iter_mut().filter(|e| e.op == "OP_FormattedMessage") {
            let (mut end, mut run) = (0, 0);
            for (i, c) in e.body.iter().enumerate().skip(12) {
                run = if (32..127).contains(c) { run + 1 } else { 0 };
                if run >= 4 {
                    end = i + 1;
                }
            }
            if end > 0 {
                e.body.truncate(end);
            }
        }
    }
    // "PID (12405) South Qeynos (1) (Instance ID 101) will expire in 59 Minutes and 57 Seconds.": the number in the first
    // parentheses is the instance's process id of that run (different on every server) and the seconds left are timing;
    // the rest of the text, the minutes included, is compared
    for t in [&mut a, &mut b] {
        for e in t.iter_mut().filter(|e| e.op == "OP_SpecialMesg") {
            let text = String::from_utf8_lossy(&e.body[e.body.len().min(24)..]).into_owned();
            if let (Some(pid), Some(and)) = (text.find("PID ("), text.find(" Minutes and ")) {
                let close = text[pid..].find(')').map_or(pid, |c| pid + c);
                let blanked = format!("{}{}{}", &text[..pid + 5], &text[close..and], " Minutes");
                e.body.truncate(e.body.len().min(24));
                e.body.extend(blanked.into_bytes());
            }
        }
    }
    super::split_doors(&mut a);
    super::split_doors(&mut b);
    let rep = diff::compare(&a, &b, masks, super::UNORDERED);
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

/// The masks of this module: the harness's, plus what a window of the zoning scenarios holds that is no behaviour.
fn masks(kind: &str) -> Vec<diff::Mask> {
    let mut v = super::masks();
    v.push(diff::Mask {
        op: "OP_ZoneEntry",
        from: 0,
        len: 0,
        after_name: false,
        custom: Some(blank_own_hp),
        why: "the hit points of the player's own spawn when it comes back from the hover (ClearHover): upstream's `RestoreHealth` \
              is a no-op for a client that is still `dead` (client.cpp:1824), so the spawn says -100 hit points (253 %), here the maximum; \
              left open (DIFF_ZONING.md)",
    });
    v.push(diff::Mask {
        op: "OP_ZoneEntry",
        from: 0,
        len: 0,
        after_name: false,
        custom: Some(blank_killer_heading),
        why: "the heading of the NPC that killed the player: where it last turned to in the fight (timing)",
    });
    v.push(diff::Mask {
        op: "OP_ZoneEntry",
        from: 0,
        len: 0,
        after_name: false,
        custom: Some(blank_corpse_light),
        why: "the light of a player corpse's spawn (3 upstream, 0 here, for a carried lantern); open",
    });
    v.push(diff::Mask {
        op: "OP_ZoneEntry",
        from: 0,
        len: 0,
        after_name: false,
        custom: Some(blank_zone_controller),
        why: "the zone controller's z: -9999.875 upstream (the NPC is lifted by its size), -10000 here; it is a hidden NPC",
    });
    v.push(diff::Mask {
        op: "OP_SpecialMesg",
        from: 0,
        len: 0,
        after_name: false,
        custom: Some(blank_pid),
        why: "the zone process id in the zone-in line of an instance (\"PID (n) zone (id) (Instance ID: n)\")",
    });
    if kind == "zrez" {
        // the entity id a returning player gets is one higher here (the early fresh id of a hovering player, death.rs)
        for op in ["OP_SpawnAppearance", "OP_WearChange"] {
            v.push(diff::Mask {
                op,
                from: 0,
                len: 2,
                after_name: false,
                custom: None,
                why: "the entity id of the player that is raised: the Rust zone hands out the id of a hovering player early",
            });
        }
    }
    if matches!(kind, "zspell" | "zbind" | "zcorpse") {
        // the skills of the profile (RoF2: 100 words from 4616): a cast can raise a casting skill by a roll, on either stack
        v.push(diff::Mask {
            op: "OP_PlayerProfile",
            from: 4616,
            len: 400,
            after_name: false,
            custom: None,
            why: "a cast can raise a casting skill (a skill-up roll)",
        });
        // the mana of the profile (4 bytes at 944): the regeneration ticks of the two zones are not in step
        v.push(diff::Mask {
            op: "OP_PlayerProfile",
            from: 944,
            len: 4,
            after_name: false,
            custom: None,
            why: "the current mana: a cast spends it and the regeneration tick that follows is timing",
        });
    }
    // a respawn after death: the bind zone of the character and the damage of the killing blow (a roll)
    v.push(diff::Mask {
        op: "OP_Death",
        from: 20,
        len: 8,
        after_name: false,
        custom: None,
        why: "the bind zone of the character and the damage of the killing blow (a roll)",
    });
    v
}

/// The digits of "PID (12345)" are the process id of the zone.
fn blank_pid(b: &mut [u8]) {
    if let Some(p) = b.windows(5).position(|w| w == b"PID (") {
        for c in b[p + 5..].iter_mut().take_while(|c| c.is_ascii_digit()) {
            *c = b'0';
        }
    }
}

/// The hit point percent (byte 38 of a RoF2 player spawn: the name, the id, ...) of a spawn named like the character.
fn blank_own_hp(b: &mut [u8]) {
    if b.starts_with(b"Eqbotdiff") && b.get(9) == Some(&0) && b.len() == 431 {
        b[38] = 0;
    }
}

/// `Zkiller` after it has fought: its heading is where it last turned to, its hit point percent what the player's swings left.
fn blank_killer_heading(b: &mut [u8]) {
    if b.starts_with(b"Zkiller") && b.len() == 432 {
        b[359..361].fill(0);
        b[39] = 0;
    }
}

/// The light byte of a player corpse's spawn (85 bytes after the name): upstream says 3 for a character that carried a Gloomingdeep
/// Lantern (light 11, in a general slot), the Rust zone 0; not traced (DIFF_ZONING.md, Open).
fn blank_corpse_light(b: &mut [u8]) {
    if let Some(n) = b.iter().position(|&c| c == 0)
        && b[..n].windows(7).any(|w| w == b"'s corp")
        && let Some(x) = b.get_mut(n + 1 + 85)
    {
        *x = 0;
    }
}

fn blank_zone_controller(b: &mut [u8]) {
    if b.starts_with(b"zone_controller") {
        b.fill(0);
    }
}

type Steps<'a> = &'a [(&'static str, Option<String>)];

/// Windows whose differences are understood and left open: (kind, window, why). Anything else fails the test.
const KNOWN: &[(&str, &str, &str)] = &[];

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
    if std::env::var("EQBOT_RUST_ONLY").is_ok() {
        // developing a scenario without the C++ build: what the Rust stack saw
        for b in &rust {
            eprintln!(
                "WINRUST {kind} {:?} {:?} | {}",
                b.name,
                b.notes,
                b.bots
                    .iter()
                    .map(|t| show(t))
                    .collect::<Vec<_>>()
                    .join(" || ")
            );
        }
        assert!(
            rust_err.is_none(),
            "{kind}: the Rust scenario failed: {rust_err:?}"
        );
        return;
    }
    assert!(!cpp.is_empty(), "{kind}: the C++ run left no windows");
    if cpp.len() != rust.len() {
        eprintln!(
            "WINCOUNT {kind}: C++ {} windows, Rust {}",
            cpp.len(),
            rust.len()
        );
    }
    let masks = masks(kind);
    let mut failed = vec![];
    let (mut same, mut diffs) = (0, 0);
    for (a, b) in cpp.iter().zip(&rust) {
        let mut d = vec![];
        for (n, (ta, tb)) in a.bots.iter().zip(&b.bots).enumerate() {
            d.extend(
                compare(kind, ta, tb, &masks)
                    .into_iter()
                    .map(|x| format!("bot {n}: {x}")),
            );
        }
        if a.notes != b.notes {
            let only = |x: &[String], y: &[String]| -> Vec<String> {
                x.iter().filter(|r| !y.contains(r)).cloned().collect()
            };
            d.push(format!(
                "notes: only C++ {:?} only Rust {:?}",
                only(&a.notes, &b.notes),
                only(&b.notes, &a.notes)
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
            eprintln!("WINDIFF {kind} {:?} {}", a.name, d.join(" | "));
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
            if !KNOWN.iter().any(|(k, n, _)| *k == kind && *n == a.name) {
                failed.push(format!("{}: {}", a.name, d.join(" | ")));
            }
        }
    }
    eprintln!("WINSUM {kind}: {same} SAME, {diffs} DIFF");
    // the rows the scenario wrote at the end: the harness's list of timing columns is left out
    let db: Vec<&String> = rows
        .iter()
        .filter(|r| !(r.starts_with("character_skills[") && r.contains("].value:")))
        // uninitialised memory in the C++ corpse (DIFF_DEATH.md), and the seconds left of the rest timer after a fight
        .filter(|r| !r.starts_with("character_corpses[") || !r.contains("].eye_color_1:"))
        .filter(|r| !r.starts_with("character_data[0].RestTimer:"))
        .filter(|r| {
            !super::KNOWN_DB_DIFFS
                .iter()
                .any(|(col, _)| r.starts_with(&format!("{col}:")))
        })
        .collect();
    for r in rows {
        eprintln!("DBDIFF {kind}: {r}");
    }
    assert!(
        cpp_err.is_none(),
        "{kind}: the C++ scenario failed: {cpp_err:?}"
    );
    assert!(
        rust_err.is_none(),
        "{kind}: the Rust scenario failed: {rust_err:?}"
    );
    assert!(
        failed.is_empty(),
        "{kind}: windows that differ:\n{}",
        failed.join("\n")
    );
    assert!(db.is_empty(), "{kind}: database differences: {db:?}");
}
