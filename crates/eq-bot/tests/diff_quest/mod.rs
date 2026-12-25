//! The quest system (Lua), C++ against Rust (`DIFF_QUEST.md`).
//!
//! Every scenario is a `kind` of the `diff_cpp` harness (`owns`). The scripts of the scenario (`lua/`, written by
//! `write_quests` into both stacks' quest folders) append every line they want compared to a file (`dq.lua`): the
//! events a global player / global NPC / zone / NPC script receives with all their arguments, the return values of
//! API calls, the values read right after a write. The bot drives the zone (say, trade, kill, loot, equip, door,
//! camp) and cuts the file into windows; `asserts` compares the windows of the two stacks line by line (`QWIN` lines)
//! next to the packets of the windows that have a client-visible order (`QPKT`).
//!
//! `EQBOT_RUST_ONLY=1` runs the Rust stack alone (the scenario's lines are printed as `QRUST` lines): the way to
//! develop a probe without the C++ build.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use eq_bot::diff;
use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec};
use mysql_async::prelude::Queryable;

/// The scenarios (`diff_cpp.rs` has one test each).
pub const KINDS: &[&str] = &["qorder", "qevents", "qapi", "qdata"];

pub fn owns(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// The name a scenario's step has in the harness's step list.
pub fn name(kind: &str) -> &'static str {
    KINDS.iter().find(|k| **k == kind).copied().unwrap_or("q?")
}

const EVENTS: &str = include_str!("events.txt");
const DQ: &str = include_str!("lua/dq.lua");
const CMDS: &str = include_str!("lua/dq_cmds.lua");
const DATA_CMDS: &str = include_str!("lua/dq_data.lua");

const GETTERS: &[(&str, &str)] = &[
    ("client", include_str!("getters_client.txt")),
    ("mob", include_str!("getters_mob.txt")),
    ("npc", include_str!("getters_npc.txt")),
    ("entity", include_str!("getters_entity.txt")),
    ("eq", include_str!("getters_eq.txt")),
    ("client_args", include_str!("getters_client_args.txt")),
    ("mob_args", include_str!("getters_mob_args.txt")),
    ("npc_args", include_str!("getters_npc_args.txt")),
    ("eq_args", include_str!("getters_eq_args.txt")),
];

/// The spell the cast step has the probe NPC cast at the player: a short beneficial buff (chosen in `prepare`).
static SPELL: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

/// The quest folder of each stack (`false`: C++, `true`: Rust), where the scripts log.
static DIRS: Mutex<BTreeMap<bool, PathBuf>> = Mutex::new(BTreeMap::new());

/// The scratch database and the table prefix of the stack that is running ("" for C++).
static DB: Mutex<Option<(mysql_async::Pool, String)>> = Mutex::new(None);

pub fn set_db(db: &(mysql_async::Pool, String)) {
    *DB.lock().unwrap() = Some(db.clone());
}

/// What one window of the script left: the lines the scripts logged, the packets the bot saw, the database notes.
#[derive(Clone, Debug, Default)]
pub struct Window {
    pub name: String,
    pub lines: Vec<String>,
    pub packets: Vec<String>,
    pub notes: Vec<String>,
}

static WINDOWS: Mutex<BTreeMap<(String, bool), Vec<Window>>> = Mutex::new(BTreeMap::new());

fn keep(kind: &str, rust: bool, w: Vec<Window>) {
    WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert((kind.into(), rust), w);
}

// ---------------------------------------------------------------------------------------------------------------------
// What the scenario writes into the stacks
// ---------------------------------------------------------------------------------------------------------------------

fn event_names() -> Vec<&'static str> {
    EVENTS.lines().filter(|l| !l.is_empty()).collect()
}

/// `function event_x(e) dq.ev(tag, "event_x", e) end` for every event of the table: a script that logs whatever reaches it.
fn handlers(tag: &str) -> String {
    let mut seen = std::collections::BTreeSet::new();
    let mut s = String::from("local dq = require(\"dq\")\n");
    for n in event_names() {
        if !seen.insert(n) {
            continue;
        }
        // a timer a script set on something else (the player, the victim) stops after three firings
        let guard = if n == "event_timer" {
            format!(" dq.timer_guard(\"{tag}\", e)")
        } else {
            String::new()
        };
        s += &format!("function {n}(e) dq.ev(\"{tag}\", \"{n}\", e){guard} end\n");
    }
    s
}

/// `getters_*.txt` as one Lua table of name lists.
fn lists_lua() -> String {
    let mut s = String::from("return {\n");
    for (k, text) in GETTERS {
        s += &format!("{k} = {{\n");
        for l in text.lines().filter(|l| !l.is_empty()) {
            s += &format!("  \"{l}\",\n");
        }
        s += "},\n";
    }
    s + "}\n"
}

/// The probe NPC: every event is logged, and a `q:<command> [what]` said to it runs a command of `dq_cmds.lua`.
fn probe_npc_lua() -> String {
    handlers("N:Qprobe")
        + r#"
local C = require("dq_cmds")
local D = require("dq_data")
local base_timer = event_timer
function event_timer(e)
	base_timer(e)
	D.on_timer(e)
end
local base_say = event_say
function event_say(e)
	base_say(e)
	local cmd, arg = e.message:match("^q:(%S+)%s*(.*)$")
	if not cmd then return end
	if C[cmd] then
		C[cmd](e, arg)
	elseif D[cmd] then
		D[cmd](e, arg)
	else
		require("dq").log("unknown command " .. cmd)
	end
end
"#
}

pub fn write_quests(kind: &str, dir: &Path, short: &str) {
    if !owns(kind) {
        return;
    }
    let rust = dir.to_string_lossy().contains("rustlogin");
    DIRS.lock().unwrap().insert(rust, dir.to_path_buf());
    let log = dir.join("qlog.txt");
    let _ = std::fs::remove_file(&log);
    let modules = dir.join("lua_modules");
    std::fs::create_dir_all(&modules).unwrap();
    let w = |p: PathBuf, text: String| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    w(
        modules.join("dq.lua"),
        DQ.replace("__PATH__", &log.to_string_lossy().replace('\\', "/")),
    );
    w(modules.join("dq_cmds.lua"), CMDS.into());
    w(
        modules.join("dq_data.lua"),
        DATA_CMDS.replace("__SPELL__", &SPELL.get().copied().unwrap_or(0).to_string()),
    );
    w(modules.join("dq_lists.lua"), lists_lua());
    let q = dir.join("quests");
    w(q.join("global/global_player.lua"), handlers("GP"));
    w(q.join("global/global_npc.lua"), handlers("GN"));
    w(q.join("global/global_zone.lua"), handlers("GZ"));
    w(q.join(short).join("player.lua"), handlers("ZP"));
    w(q.join(short).join("zone.lua"), handlers("ZZ"));
    w(q.join(short).join("Qprobe.lua"), probe_npc_lua());
    w(q.join(short).join("Qvictim.lua"), handlers("N:Qvictim"));
    w(q.join(short).join("Qspawn.lua"), handlers("N:Qspawn"));
}

/// The rows the character is seeded with before it enters the world.
pub fn seed_sql(_kind: &str, p: &str, name: &str) -> Vec<String> {
    let give = |slot: i32, item: &str, charges: u32| {
        format!(
            "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) \
             SELECT id, {slot}, {item}, {charges} FROM {p}character_data WHERE name = '{name}'"
        )
    };
    vec![
        format!("UPDATE {p}character_data SET level = 20, cur_hp = 99999 WHERE name = '{name}'"),
        format!(
            "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper) \
             SELECT id, 20, 7, 3, 9 FROM {p}character_data WHERE name = '{name}'"
        ),
        // slot 23: an earring anyone can wear (the equip step puts it on); slot 24: the flask the hand-in step gives
        give(
            23,
            &format!(
                "(SELECT MIN(id) FROM {p}items WHERE slots & 2 > 0 AND classes = 65535 AND races = 65535 AND deity = 0 \
                 AND reqlevel = 0 AND itemclass = 0 AND stackable = 0 AND nodrop = 1 AND norent = 1 AND price > 0 \
                 AND weight <= 10 AND clickeffect = -1 AND proceffect = -1 AND worneffect = -1 AND augslot1type = 0)"
            ),
            1,
        ),
        give(24, "13945", 1),
    ]
}

/// One NPC row of the scenario.
struct Npc {
    id: u32,
    name: &'static str,
    level: u32,
    hp: u32,
    /// placed in the zone (a spawn point 15 units off, 6 more for each); `Qspawn` is only a type
    placed: bool,
    loot: bool,
}

const NPCS: &[Npc] = &[
    Npc {
        id: 99_990_001,
        name: "Qprobe",
        level: 30,
        hp: 1_000_000,
        placed: true,
        loot: false,
    },
    Npc {
        id: 99_990_002,
        name: "Qvictim",
        level: 1,
        hp: 5,
        placed: true,
        loot: true,
    },
    Npc {
        id: 99_990_003,
        name: "Qspawn",
        level: 5,
        hp: 100,
        placed: false,
        loot: false,
    },
];

/// A zone with nothing in it but the scenario's own NPCs (nothing assists, aggroes or walks into the bot).
pub async fn prepare(
    c: &mut mysql_async::Conn,
    short: &str,
    spec: &CharSpec,
    _kind: &str,
) -> Result<(), String> {
    let (x, y, z, h): (f32, f32, f32, f32) = c
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("the start point")?;
    for q in [
        format!("CREATE TEMPORARY TABLE t_sg SELECT * FROM spawngroup WHERE id = (SELECT MIN(spawngroupID) FROM spawn2 WHERE zone = '{short}' AND version = 0)"),
        format!("CREATE TEMPORARY TABLE t_sp SELECT * FROM spawn2 WHERE zone = '{short}' AND version = 0 LIMIT 1"),
        format!("DELETE FROM spawn2 WHERE zone = '{short}'"),
        "INSERT INTO loottable (id, name) VALUES (99990002, 'dq')".to_string(),
        "INSERT INTO lootdrop (id, name) VALUES (99990002, 'dq')".to_string(),
        format!("INSERT INTO lootdrop_entries (lootdrop_id, item_id, chance) SELECT 99990002, MIN(id), 100 FROM items WHERE {}", super::LOOT_ITEM),
        "INSERT INTO loottable_entries (loottable_id, lootdrop_id, multiplier, probability) VALUES (99990002, 99990002, 1, 100)".to_string(),
    ] {
        c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    // a beneficial single-target buff of a few ticks: it lands, ticks and fades inside the cast window
    let spell: Option<u32> = c
        .query_first(
            "SELECT id FROM spells_new WHERE targettype = 5 AND goodEffect = 1 AND buffduration BETWEEN 1 AND 3 \
             AND buffdurationformula = 11 AND cast_time <= 3000 ORDER BY id LIMIT 1",
        )
        .await
        .map_err(|e| e.to_string())?;
    SPELL.set(spell.unwrap_or(0)).ok();
    let mut at = 0.0;
    for n in NPCS {
        let mut qs = vec![format!(
            "INSERT INTO npc_types (id, name, level, maxlevel, race, class, hp, gender, bodytype, mindmg, maxdmg, \
             aggroradius, assistradius, npc_aggro, npc_faction_id, runspeed, AC, loottable_id, npc_spells_id, \
             special_abilities, MR, CR, DR, FR, PR) \
             VALUES ({id}, '{name}', {lvl}, {lvl}, 1, 1, {hp}, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, {loot}, 0, '', 0, 0, 0, 0, 0)",
            id = n.id,
            name = n.name,
            lvl = n.level,
            hp = n.hp,
            loot = if n.loot { n.id } else { 0 }
        )];
        if n.placed {
            qs.extend([
                format!("UPDATE t_sg SET id = {id}, name = 'dq{id}'", id = n.id),
                "INSERT INTO spawngroup SELECT * FROM t_sg".to_string(),
                format!("INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)", id = n.id),
                format!("UPDATE t_sp SET id = {id}, spawngroupID = {id}, x = {x}, y = {}, z = {z}, heading = {h}, respawntime = 640000, variance = 0, pathgrid = 0", y + 15.0 + at, id = n.id),
                "INSERT INTO spawn2 SELECT * FROM t_sp".to_string(),
            ]);
            at += 6.0;
        }
        for q in qs {
            c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// What the bot does
// ---------------------------------------------------------------------------------------------------------------------

fn log_path(rust: bool) -> PathBuf {
    DIRS.lock()
        .unwrap()
        .get(&rust)
        .expect("write_quests ran")
        .join("qlog.txt")
}

fn log_lines(rust: bool) -> Vec<String> {
    std::fs::read_to_string(log_path(rust))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// The ops whose body is a line of text or a change the player sees, in the order the player got them: the chat a
/// script produced and what its calls did.
const WATCHED: &[&str] = &[
    "OP_SpecialMesg",
    "OP_FormattedMessage",
    "OP_SimpleMessage",
    "OP_ChannelMessage",
    "OP_ExpUpdate",
    "OP_LevelUpdate",
    "OP_MoneyUpdate",
    "OP_MoneyOnCorpse",
    "OP_ItemPacket",
    "OP_MoveItem",
    "OP_DeleteItem",
    "OP_DeleteCharge",
    "OP_AAExpUpdate",
    "OP_SkillUpdate",
    "OP_ZoneEntry",
];

fn text(b: &[u8]) -> String {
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
    t.split('|')
        .filter(|p| p.len() > 1)
        .collect::<Vec<_>>()
        .join("|")
}

fn describe(e: &diff::Entry) -> String {
    let u = |at: usize| {
        e.body
            .get(at..at + 4)
            .map(|x| u32::from_le_bytes(x.try_into().unwrap()))
            .unwrap_or(0)
    };
    match e.op.as_str() {
        "OP_ExpUpdate" => format!("OP_ExpUpdate(exp {}, aa {})", u(0), u(4)),
        "OP_LevelUpdate" => format!("OP_LevelUpdate(level {})", u(0)),
        "OP_SpecialMesg" | "OP_FormattedMessage" | "OP_ChannelMessage" | "OP_SimpleMessage" => {
            format!("{}({})", e.op, text(&e.body))
        }
        op => format!("{op}({} bytes)", e.body.len()),
    }
}

fn mark(cap: &Capture) -> usize {
    cap.lock().unwrap().len()
}

fn packets_since(cap: &Capture, from: usize) -> Vec<String> {
    let to = mark(cap);
    diff::trace(&cap.lock().unwrap()[from..to])
        .iter()
        .filter(|e| e.link == "zone" && !e.sent && WATCHED.contains(&e.op.as_str()))
        .map(describe)
        // the zone-in's own bytes and the ground are not what a window is about
        .filter(|l| !l.starts_with("OP_ZoneEntry"))
        .collect()
}

/// The rows a query gives, one string per row (the database as the scenario sees it).
async fn rows(sql: &str) -> Vec<String> {
    let (pool, p) = DB.lock().unwrap().clone().expect("diff_quest::set_db");
    let mut c = pool.get_conn().await.expect("diff_quest: a connection");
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

struct Run<'a> {
    kind: &'a str,
    rust: bool,
    cap: &'a Capture,
    windows: Vec<Window>,
    log_at: usize,
    pkt_at: usize,
}

impl Run<'_> {
    /// Everything the scripts logged and the bot saw since the last window closed, under `name`.
    async fn close(&mut self, name: &str, notes: &[&str]) {
        let lines = log_lines(self.rust);
        let mut w = Window {
            name: name.into(),
            lines: lines[self.log_at.min(lines.len())..].to_vec(),
            packets: packets_since(self.cap, self.pkt_at),
            notes: vec![],
        };
        // the zone-in's own packets are the zoning scenarios' (a seeded level with no experience reads differently on
        // the two stacks)
        if name == "zone-in" {
            w.packets.clear();
        }
        for n in notes {
            w.notes.extend(rows(n).await);
        }
        eprintln!(
            "QWINDOW {} {} {}: {} lines, {} packets",
            self.kind,
            if self.rust { "Rust" } else { "C++" },
            name,
            w.lines.len(),
            w.packets.len()
        );
        if self.rust && std::env::var("EQBOT_RUST_ONLY").is_ok() {
            for l in &w.lines {
                eprintln!("QRUST {} {name:?} {l}", self.kind);
            }
            for l in &w.packets {
                eprintln!("QRUST-PKT {} {name:?} {l}", self.kind);
            }
        }
        self.log_at = lines.len();
        self.pkt_at = mark(self.cap);
        self.windows.push(w);
    }
}

async fn settle(ms: u64) {
    eq_bot::time::sleep(Duration::from_millis(ms)).await;
}

/// Face the NPC and say `text` to it (the harness's targeting: the zone sends `say` to the target).
async fn say_to(bot: &mut Bot, npc: &str, text: &str) -> Result<(), String> {
    let id = super::walk_to_npc(bot, npc, 5.0).await?;
    bot.target_id(id);
    settle(400).await;
    bot.say(text);
    Ok(())
}

pub async fn step(kind: &str, bot: &mut Bot, cap: &Capture, rust: bool) -> Result<(), String> {
    let mut r = Run {
        kind,
        rust,
        cap,
        windows: vec![],
        log_at: 0,
        pkt_at: 0,
    };
    let res = run(kind, bot, &mut r).await;
    keep(kind, rust, r.windows);
    res
}

async fn run(kind: &str, bot: &mut Bot, r: &mut Run<'_>) -> Result<(), String> {
    // what the zone-in raised: connect, enter_zone, the spawns of the NPCs, the timers of the zone
    r.close("zone-in", &[]).await;
    match kind {
        "qorder" => {
            // the client calls one to an event (the script says `order done` after the last), then the spawn, data
            // and chat commands, and the NPC calls last: one of them leaves the probe NPC deaf for the rest of the run
            one_to_an_event(bot, r, "client calls", "q:order_client").await?;
            for (name, cmd, wait) in [
                ("spawn calls", "q:order_spawn", 3000),
                ("data calls", "q:order_data", 3000),
                ("chat order", "q:order_chat", 3000),
            ] {
                say_to(bot, "Qprobe", cmd).await?;
                settle(wait).await;
                r.close(name, &[]).await;
            }
            one_to_an_event(bot, r, "npc calls", "q:order_npc").await?;
        }
        "qapi" => {
            for what in ["client", "mob", "npc", "eq"] {
                say_to(bot, "Qprobe", &format!("q:api {what}")).await?;
                settle(4000).await;
                r.close(&format!("api {what}"), &[]).await;
            }
        }
        "qevents" => events(bot, r).await?,
        "qdata" => data(bot, r).await?,
        _ => return Err(format!("no scenario {kind}")),
    }
    Ok(())
}

/// `cmd 1`, `cmd 2` ... said to the probe NPC until its script logs `order done`; one window.
async fn one_to_an_event(
    bot: &mut Bot,
    r: &mut Run<'_>,
    name: &str,
    cmd: &str,
) -> Result<(), String> {
    for k in 1..=200 {
        say_to(bot, "Qprobe", &format!("{cmd} {k}")).await?;
        settle(450).await;
        if log_lines(r.rust)
            .iter()
            .rev()
            .take(10)
            .any(|l| l.contains("order done"))
        {
            break;
        }
    }
    settle(1500).await;
    r.close(name, &[]).await;
    Ok(())
}

async fn events(bot: &mut Bot, r: &mut Run<'_>) -> Result<(), String> {
    say_to(bot, "Qprobe", "Hail, Qprobe").await?;
    settle(1500).await;
    r.close("hail", &[]).await;
    // a target change
    let id = super::walk_to_npc(bot, "Qvictim", 5.0).await?;
    bot.target_id(id);
    settle(1000).await;
    r.close("target", &[]).await;
    // equip and unequip: slot 23 to the left ear (slot 1) and back
    bot.move_item_slot(23, 1, 1);
    settle(1200).await;
    bot.move_item_slot(1, 23, 1);
    settle(1200).await;
    r.close("equip", &[]).await;
    // the hand-in: a flask to Qprobe
    say_to(bot, "Qprobe", "q:timers").await?;
    settle(7000).await;
    r.close("timers", &[]).await;
    say_to(bot, "Qprobe", "q:level").await?;
    settle(2000).await;
    r.close("level", &[]).await;
    say_to(bot, "Qprobe", "q:cast").await?;
    settle(4000).await;
    r.close("spell", &[]).await;
    // the kill and the loot
    let id = super::walk_to_npc(bot, "Qvictim", 2.0).await?;
    bot.target_id(id);
    settle(300).await;
    bot.auto_attack(true);
    let dead = bot
        .wait_until(
            |m| m.dead.contains_key(&id) || m.spawns.get(&id).is_none_or(|s| s.info.hp_pct == 0),
            Duration::from_secs(25),
        )
        .await;
    bot.auto_attack(false);
    if dead.is_err() {
        // the oracle's known flake (DIFF.md: the C++ fight sometimes never kills): the script kills it, so that the
        // events of the death and the loot are still compared
        eprintln!("diff_quest qevents: the melee did not kill Qvictim: Qprobe does");
        say_to(bot, "Qprobe", "q:kill").await?;
        settle(2500).await;
    }
    settle(2500).await;
    r.close("kill", &[]).await;
    let _ = bot.camp(Duration::from_secs(40)).await;
    settle(1500).await;
    r.close("camp", &[]).await;
    Ok(())
}

async fn data(bot: &mut Bot, r: &mut Run<'_>) -> Result<(), String> {
    for (name, cmd, wait) in [
        ("timers", "q:timers", 9000),
        ("signals", "q:signals", 3000),
        ("buckets", "q:buckets", 9000),
        ("spawns", "q:spawns", 4000),
        ("globals", "q:globals", 3000),
    ] {
        say_to(bot, "Qprobe", cmd).await?;
        settle(wait).await;
        r.close(
            name,
            &["SELECT `key`, value, IF(expires = 0, 'never', 'timed'), character_id > 0 FROM {p}data_buckets ORDER BY `key`"],
        )
        .await;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// The comparison
// ---------------------------------------------------------------------------------------------------------------------

/// `17xxxxxxxx` (a unix time of this decade) becomes `<time>`.
fn epoch(l: &str) -> String {
    let b = l.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        let digit = |k: usize| b.get(k).is_some_and(u8::is_ascii_digit);
        if b[i] == b'1'
            && b.get(i + 1) == Some(&b'7')
            && (i == 0 || !digit(i - 1))
            && (2..10).all(|k| digit(i + k))
            && !digit(i + 10)
        {
            out += "<time>";
            i += 10;
        } else {
            out.push(b[i] as char);
            i += 1;
        }
    }
    out
}

/// A line with what is no behaviour taken out: the entity ids a corpse's name carries.
fn mask(l: &str) -> String {
    // a time of day (10 digits from 17xxxxxxxx: login, combat and bucket times) is when the scenario ran
    let l = &epoch(l);
    let mut out = String::new();
    let mut digits = false;
    let b = l.as_bytes();
    let mut i = 0;
    while i < b.len() {
        // `Qvictim`s_corpse123`: the id after "corpse"
        if l[i..].starts_with("corpse") {
            out += "corpse";
            i += 6;
            while i < b.len() && b[i].is_ascii_digit() {
                digits = true;
                i += 1;
            }
            if digits {
                out += "#";
                digits = false;
            }
            continue;
        }
        out.push(b[i] as char);
        i += 1;
    }
    out
}

/// Scenarios whose differences are understood: (kind, window, why). Anything else fails the test.
const KNOWN: &[(&str, &str, &str)] = &[];

type Steps<'a> = &'a [(&'static str, Option<String>)];

/// The result of one window pair: "SAME", "ORDER" (the same lines in another order) or the differing lines.
fn compare(a: &[String], b: &[String]) -> (String, Vec<String>) {
    // EVENT_TICK is the NPC's six second timer: when it falls in a window is timing, not behaviour
    let keep = |l: &&String| !l.contains(" event_tick ");
    let (ma, mb): (Vec<String>, Vec<String>) = (
        a.iter().filter(keep).map(|l| mask(l)).collect(),
        b.iter().filter(keep).map(|l| mask(l)).collect(),
    );
    if ma == mb {
        return ("SAME".into(), vec![]);
    }
    let (mut sa, mut sb) = (ma.clone(), mb.clone());
    sa.sort();
    sb.sort();
    let mut diffs = vec![];
    // the lines only one side has, in the order they come
    let mut rest = mb.clone();
    for l in &ma {
        if let Some(p) = rest.iter().position(|x| x == l) {
            rest.remove(p);
        } else {
            diffs.push(format!("C++ only: {l}"));
        }
    }
    for l in rest {
        diffs.push(format!("Rust only: {l}"));
    }
    if sa == sb {
        // the same lines: where does the order differ
        let at = ma.iter().zip(&mb).position(|(x, y)| x != y).unwrap_or(0);
        diffs.push(format!(
            "first order difference at line {at}: C++ {:?} / Rust {:?}",
            ma.get(at),
            mb.get(at)
        ));
        ("ORDER".into(), diffs)
    } else {
        ("DIFF".into(), diffs)
    }
}

pub fn asserts(
    kind: &str,
    cpp_err: &Option<String>,
    rust_err: &Option<String>,
    steps: (Steps, Steps),
) {
    for (side, s) in [("C++", steps.0), ("Rust", steps.1)] {
        let failed: Vec<_> = s.iter().filter(|(_, e)| e.is_some()).collect();
        if !failed.is_empty() {
            eprintln!("STEPFAIL {kind} {side}: {failed:?}");
        }
    }
    // the camp at the end can run past its 30 seconds after a fight (not what is compared)
    let fatal = |e: &Option<String>| e.as_ref().is_some_and(|e| !e.starts_with("camp:"));
    assert!(
        !fatal(rust_err),
        "{kind}: the Rust scenario failed: {rust_err:?}"
    );
    if std::env::var("EQBOT_RUST_ONLY").is_ok() {
        return;
    }
    assert!(
        !fatal(cpp_err),
        "{kind}: the C++ scenario failed: {cpp_err:?}"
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
    let (mut same, mut order, mut diff) = (0, 0, 0);
    let mut failed = vec![];
    for (a, b) in cpp.iter().zip(&rust) {
        let (mut verdict, mut d) = compare(&a.lines, &b.lines);
        // the packets: the player's order is what it is
        let (pv, pd) = compare(&a.packets, &b.packets);
        if pv != "SAME" {
            d.extend(pd.into_iter().map(|x| format!("packets {pv}: {x}")));
            if verdict == "SAME" {
                verdict = format!("PKT-{pv}");
            }
        }
        if a.notes != b.notes {
            d.push(format!(
                "database notes: C++ {:?} Rust {:?}",
                a.notes, b.notes
            ));
            verdict = "DIFF".into();
        }
        eprintln!(
            "QWIN {kind} {:?} {verdict} ({} lines, {} packets)",
            a.name,
            a.lines.len(),
            a.packets.len()
        );
        for x in &d {
            eprintln!("QDIFF {kind} {:?} {x}", a.name);
        }
        match verdict.as_str() {
            "SAME" => same += 1,
            "ORDER" => order += 1,
            _ => diff += 1,
        }
        if verdict != "SAME" && !KNOWN.iter().any(|(k, n, _)| *k == kind && *n == a.name) {
            failed.push(format!("{}: {verdict}: {}", a.name, d.join(" | ")));
        }
    }
    eprintln!("QSUM {kind}: {same} SAME, {order} ORDER, {diff} DIFF");
    assert!(
        failed.is_empty(),
        "{kind}: windows that differ:\n{}",
        failed.join("\n")
    );
}
