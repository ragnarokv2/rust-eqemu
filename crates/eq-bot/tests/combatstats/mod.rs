//! "combatstats": statistical comparison of combat between the vanilla C++ zone and the Rust zone (DIFF_COMBAT.md).
//!
//! Combat is random, so nothing here compares packets one by one. A number of bots (warrior and monk at levels 20
//! and 60) each fight a fixed NPC row inserted into the scratch copy of the database, on the C++ stack and then on
//! the Rust stack, and what the bots receive (OP_Damage, the combat messages, OP_HPUpdate, OP_Action...) is counted.
//! The counts are compared with a two-proportion z-test, a chi-square test on histograms or Welch's test on means,
//! all at p < 0.001 (`stats::ALPHA`); a row below `MIN_SAMPLE` samples is reported and not judged.
//!
//! Opt-in: `EQBOT_COMBAT=1` (the scenarios take minutes), with the variables of diff_cpp. Nothing is seeded: both
//! stacks roll their own dice. Tuning: `EQBOT_COMBAT_SECS` (the length of a fight, default 240) and
//! `EQBOT_COMBAT_BOTS` (bots per class and level, default 3); `EQBOT_COMBAT_FIGHTERS=1` keeps only the first
//! fighter (one player, one monster). Each test prints its table (the rows of
//! DIFF_COMBAT.md) and writes it to `$EQBOT_COMBAT_OUT/<area>.md` when that is set.

pub mod stats;

use super::*;
use eq_clock::Instant;
use stats::*;

/// Below this many samples a row is shown and not judged (the test has no power there).
const MIN_SAMPLE: u64 = 200;

pub fn enabled() -> bool {
    std::env::var("EQBOT_COMBAT").is_ok_and(|v| v == "1")
}

fn env_num(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn fight_secs() -> u64 {
    env_num("EQBOT_COMBAT_SECS", 240)
}

fn bots_per_config() -> usize {
    env_num("EQBOT_COMBAT_BOTS", 3) as usize
}

// ---------------------------------------------------------------------------------------------------------------
// what a scenario is made of

/// The fixed NPC row: every field of `npc_types` that matters to combat, the others cloned from a stock row.
#[derive(Clone, Debug, Default)]
pub struct Npc {
    pub level: u32,
    pub class: u32,
    pub hp: u64,
    pub ac: u32,
    pub dmg: (u32, u32),
    /// `attack_delay`, tenths of a second (the zone takes 400 ms as the smallest)
    pub delay: u32,
    /// `special_abilities`, "id,value^id,value"
    pub special: String,
    pub mana: u64,
    /// `npc_spells_id`, `loottable_id`, `npc_faction_id` (0: none); rows of those ids come from `play`'s setup SQL
    pub spells: u32,
    pub loot: u32,
    pub faction: u32,
    /// seconds until the spawn point makes another one
    pub respawn: u32,
    /// `runspeed`: 0 (the default) is a stationary NPC, which upstream roots for good (it fights the closest of its
    /// haters, whatever the hate); a mobile one picks its target by hate
    pub runspeed: f32,
    /// `aggroradius` and `assistradius`: 0 (the default) is the zone's 70 (a type with 0 or less gets 70, zonedb.cpp:1783),
    /// which for NPCs 7 units apart puts a neighbour's bot on the hate list
    pub aggro_radius: u32,
    /// the six resists (`MR` ... `Corrup`, and physical): 0 is the default
    pub resist: u32,
}

/// What the bot does with its NPC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// auto attack for the whole fight
    Melee,
    /// auto attack for the first seconds to start the fight, then stand and let the NPC swing
    Provoke(u64),
    /// (second, auto attack on or off) from the start of the fight, for fights of two players
    Script(&'static [(u64, bool)]),
    /// kill the NPC as it respawns and look into its corpse each time, up to this many kills (or the fight's seconds)
    Kills(u32),
    /// a GM account: the bot says this command every so many milliseconds for the whole fight (`#castspell <id>`, which
    /// the zone casts on the bot's target at once), and notes each in `CharRun::marks`
    Cast(&'static str, u64),
}

#[derive(Clone, Debug)]
pub struct Fighter {
    pub label: String,
    pub class: u32,
    pub level: u32,
    pub npc: Npc,
    pub mode: Mode,
    /// a worn item with 20000 hit points, so that the NPC's damage cannot kill the bot
    pub tank: bool,
    pub secs: u64,
    /// the arena slot (the NPC) this bot fights: bots of one slot fight the same NPC (the first one's row is used)
    pub slot: usize,
}

/// The weapon (a 1H slashing sword, damage 12, no delay worth the name) and the hit point item.
const WEAPON_ID: u32 = 99_990_001;
const TANK_ID: u32 = 99_990_002;

/// What one bot saw.
#[derive(Default)]
pub struct CharRun {
    pub label: String,
    /// the character's name and its NPC's
    pub name: String,
    pub npc_name: String,
    pub cap: Vec<Captured>,
    pub me: u16,
    pub npc: u16,
    pub err: Option<String>,
    /// when the fight started and ended, as the bot saw it
    pub window: Option<(Instant, Instant)>,
    /// `Mode::Kills`: when each corpse was looked into
    pub marks: Vec<Instant>,
    /// `Mode::Kills`: the character's experience and faction values after it camped (from the database)
    pub exp_db: u64,
    pub factions: Vec<(u32, i64)>,
}

pub struct Played {
    pub cpp: Vec<CharRun>,
    pub rust: Vec<CharRun>,
    /// seconds of wall clock each stack took, start to finish (stack start included)
    pub secs: (f64, f64),
}

// ---------------------------------------------------------------------------------------------------------------
// running the two stacks

/// A bot finds its NPC by name, so two slots must never share one (letters only: a spawn's name gets digits).
fn npc_name(i: usize) -> String {
    let letter = |n: usize| (b'a' + (n % 26) as u8) as char;
    let first = letter(i);
    format!("Cb{first}{first}{}", letter(i / 26))
}

#[test]
fn every_arena_slot_has_its_own_npc_name() {
    let names: std::collections::HashSet<String> = (0..26 * 26).map(npc_name).collect();
    assert_eq!(names.len(), 26 * 26);
}

/// The scratch database's rows for the scenario: the weapon and the hit point item, one NPC per fighter on its
/// own spawn point around the start point, nothing else in the zone.
async fn make_arena(
    c: &mut mysql_async::Conn,
    short: &str,
    start: (f32, f32, f32, f32),
    fighters: &[Fighter],
    setup: &[String],
) {
    let (x, y, z, h) = start;
    let mut qs: Vec<String> = vec![
        format!(
            "CREATE TEMPORARY TABLE t_tpl SELECT * FROM npc_types WHERE id = (SELECT MIN(npcID) FROM spawnentry WHERE spawngroupID IN (SELECT spawngroupID FROM spawn2 WHERE zone = '{short}' AND version = 0))"
        ),
        format!(
            "CREATE TEMPORARY TABLE t_sgtpl SELECT * FROM spawngroup WHERE id = (SELECT MIN(spawngroupID) FROM spawn2 WHERE zone = '{short}' AND version = 0)"
        ),
        format!(
            "CREATE TEMPORARY TABLE t_sptpl SELECT * FROM spawn2 WHERE zone = '{short}' AND version = 0 LIMIT 1"
        ),
        // nothing else in the zone: a wandering NPC would take a bot's fight
        format!("DELETE FROM spawn2 WHERE zone = '{short}'"),
        "CREATE TEMPORARY TABLE t_wpn SELECT * FROM items WHERE id = 5644".to_string(),
        format!(
            "UPDATE t_wpn SET id = {WEAPON_ID}, Name = 'Test Sword', itemtype = 0, damage = 12, delay = 4, classes = 65535, races = 65535, slots = 24576, magic = 0, nodrop = 1, proceffect = 0, proctype = 0, clickeffect = 0, worneffect = 0, focuseffect = 0, ac = 0, attack = 0, haste = 0, hp = 0, mana = 0, astr = 0, asta = 0, aagi = 0, adex = 0, acha = 0, aint = 0, awis = 0, augslot1type = 0, augslot2type = 0, augslot3type = 0, augslot4type = 0, augslot5type = 0, augslot6type = 0, banedmgamt = 0, banedmgraceamt = 0, elemdmgamt = 0, extradmgamt = 0, backstabdmg = 0, reqlevel = 0, reclevel = 0, bagslots = 0, loregroup = 0, `lore` = 'Test Sword'"
        ),
        "INSERT INTO items SELECT * FROM t_wpn".to_string(),
        "CREATE TEMPORARY TABLE t_tank SELECT * FROM items WHERE id = 5644".to_string(),
        format!(
            "UPDATE t_tank SET id = {TANK_ID}, Name = 'Test Plate', itemtype = 10, damage = 0, delay = 0, classes = 65535, races = 65535, slots = 131072, magic = 0, nodrop = 1, proceffect = 0, proctype = 0, clickeffect = 0, worneffect = 0, focuseffect = 0, ac = 0, attack = 0, haste = 0, hp = 20000, mana = 0, astr = 0, asta = 0, aagi = 0, adex = 0, acha = 0, aint = 0, awis = 0, augslot1type = 0, augslot2type = 0, augslot3type = 0, augslot4type = 0, augslot5type = 0, augslot6type = 0, banedmgamt = 0, banedmgraceamt = 0, elemdmgamt = 0, extradmgamt = 0, backstabdmg = 0, reqlevel = 0, reclevel = 0, bagslots = 0, loregroup = 0, `lore` = 'Test Plate'"
        ),
        "INSERT INTO items SELECT * FROM t_tank".to_string(),
        // four things a corpse can hold, told apart by their names in the item packet
        "CREATE TEMPORARY TABLE t_loot SELECT * FROM items WHERE id = 5644".to_string(),
        "UPDATE t_loot SET id = 99990011 + (SELECT 0), Name = 'TestLootAlpha', `lore` = 'TestLootAlpha', damage = 0, delay = 0, nodrop = 1, norent = 1, slots = 0, itemtype = 11, proceffect = 0, proctype = 0, clickeffect = 0, worneffect = 0, focuseffect = 0, weight = 1".to_string(),
        "INSERT INTO items SELECT * FROM t_loot".to_string(),
        "UPDATE t_loot SET id = 99990012, Name = 'TestLootBeta', `lore` = 'TestLootBeta'".to_string(),
        "INSERT INTO items SELECT * FROM t_loot".to_string(),
        "UPDATE t_loot SET id = 99990013, Name = 'TestLootGamma', `lore` = 'TestLootGamma'".to_string(),
        "INSERT INTO items SELECT * FROM t_loot".to_string(),
        "UPDATE t_loot SET id = 99990014, Name = 'TestLootDelta', `lore` = 'TestLootDelta'".to_string(),
        "INSERT INTO items SELECT * FROM t_loot".to_string(),
    ];
    qs.extend(setup.iter().cloned());
    // one NPC per slot, from the first fighter of the slot
    let mut slots: Vec<(usize, &Fighter)> = vec![];
    for f in fighters {
        if !slots.iter().any(|(s, _)| *s == f.slot) {
            slots.push((f.slot, f));
        }
    }
    let n = slots.len();
    for (k, (i, f)) in slots.into_iter().enumerate() {
        let id = 99_990_001 + i as u32;
        let ang = std::f32::consts::TAU * k as f32 / n as f32;
        let (nx, ny) = (x + 20.0 * ang.cos(), y + 20.0 * ang.sin());
        let nm = npc_name(i);
        let t = format!("t_n{i}");
        qs.extend([
            format!("CREATE TEMPORARY TABLE {t} SELECT * FROM t_tpl"),
            format!(
                "UPDATE {t} SET id = {id}, name = '{nm}', lastname = '', level = {l}, maxlevel = {l}, race = 1, gender = 0, \
                 class = {cl}, bodytype = 1, hp = {hp}, mana = {mana}, hp_regen_rate = 0, hp_regen_per_second = 0, mana_regen_rate = 0, \
                 AC = {ac}, mindmg = {mn}, maxdmg = {mx}, attack_delay = {dl}, attack_count = -1, npcspecialattks = '', \
                 special_abilities = '{sp}', runspeed = {rs}, walkspeed = 0, aggroradius = {ar}, assistradius = {ar}, npc_aggro = 0, always_aggro = 0, \
                 loottable_id = {lt}, merchant_id = 0, npc_faction_id = {fa}, npc_spells_id = {sps}, npc_spells_effects_id = 0, \
                 MR = {res}, CR = {res}, DR = {res}, FR = {res}, PR = {res}, Corrup = {res}, PhR = {res}, ATK = 0, Accuracy = 0, Avoidance = 0, slow_mitigation = 0, \
                 STR = 100, STA = 100, DEX = 100, AGI = 100, _INT = 100, WIS = 100, CHA = 100, size = 6, see_invis = 0, see_invis_undead = 0, \
                 exp_mod = 100, scalerate = 100, spellscale = 100, healscale = 100, heroic_strikethrough = 0, adventure_template_id = 0, trap_template = 0, emoteid = 0",
                l = f.npc.level,
                cl = f.npc.class,
                hp = f.npc.hp,
                ac = f.npc.ac,
                mn = f.npc.dmg.0,
                mx = f.npc.dmg.1,
                dl = f.npc.delay,
                sp = f.npc.special,
                mana = f.npc.mana,
                lt = f.npc.loot,
                fa = f.npc.faction,
                sps = f.npc.spells,
                rs = f.npc.runspeed,
                ar = f.npc.aggro_radius,
                res = f.npc.resist,
            ),
            format!("INSERT INTO npc_types SELECT * FROM {t}"),
            format!("CREATE TEMPORARY TABLE t_g{i} SELECT * FROM t_sgtpl"),
            format!("UPDATE t_g{i} SET id = {id}, name = 'cbstats{i}'"),
            format!("INSERT INTO spawngroup SELECT * FROM t_g{i}"),
            format!("INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)"),
            format!("CREATE TEMPORARY TABLE t_s{i} SELECT * FROM t_sptpl"),
            format!("UPDATE t_s{i} SET id = {id}, spawngroupID = {id}, x = {nx}, y = {ny}, z = {z}, heading = {h}, respawntime = {resp}, variance = 0, pathgrid = 0", resp = if f.npc.respawn > 0 { f.npc.respawn } else { 640000 }),
            format!("INSERT INTO spawn2 SELECT * FROM t_s{i}"),
        ]);
    }
    for q in qs {
        c.query_drop(&q)
            .await
            .unwrap_or_else(|e| panic!("{q}: {e}"));
    }
}

/// `Client::GetEXPForLevel` without the race and class penalties (off by default): what the experience of a character
/// of level `l` must at least be, or its first kill takes it down to the level its experience fits.
fn exp_floor(l: u32) -> u64 {
    let m = match l {
        0..=30 => 1.0f32,
        31..=35 => 1.1,
        36..=40 => 1.2,
        41..=45 => 1.3,
        _ => 1.4,
    };
    let c = (l - 1) as f32;
    (c * c * c * m * 1000.0) as u64
}

/// The rows of one bot, run on its tables (`p` is the table prefix: empty for the C++ stack).
fn char_sql(p: &str, name: &str, f: &Fighter, zone: (u32, f32, f32, f32, f32)) -> Vec<String> {
    let (zid, x, y, z, h) = zone;
    let mut v = vec![
        format!(
            "UPDATE {p}character_data SET level = {}, cur_hp = 999999, mana = 999999, endurance = 999999, zone_id = {zid}, zone_instance = 0, \
             x = {x}, y = {y}, z = {z}, heading = {h} WHERE name = '{name}'",
            f.level
        ),
        // every skill of the class at the cap of the level
        format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT cd.id, sc.skill_id, sc.cap FROM {p}character_data cd \
             JOIN {p}skill_caps sc ON sc.class_id = cd.class AND sc.level = cd.level WHERE cd.name = '{name}'"
        ),
    ];
    if matches!(f.mode, Mode::Cast(..)) {
        v.push(format!(
            "UPDATE {p}account SET status = 250 WHERE id = (SELECT account_id FROM {p}character_data WHERE name = '{name}')"
        ));
    }
    if matches!(f.mode, Mode::Kills(_)) {
        v.push(format!(
            "UPDATE {p}character_data SET exp = {} WHERE name = '{name}'",
            exp_floor(f.level)
        ));
    }
    // a monk fights with its fists
    if f.class != 7 {
        v.push(format!(
            "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) SELECT id, 13, {WEAPON_ID}, 1 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    if f.tank {
        v.push(format!(
            "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) SELECT id, 17, {TANK_ID}, 1 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    v
}

/// The bots of one stack, all at once: the same script for each fighter. `Ok` bots return what they saw.
async fn flow(
    cfg: Config,
    specs: &[CharSpec],
    fighters: &[Fighter],
    db: (mysql_async::Pool, String),
    zone: (u32, f32, f32, f32, f32),
) -> Vec<CharRun> {
    let bars = (
        Arc::new(tokio::sync::Barrier::new(fighters.len())),
        Arc::new(tokio::sync::Barrier::new(fighters.len())),
    );
    let mut hs = vec![];
    for (i, f) in fighters.iter().cloned().enumerate() {
        let (cfg, spec, db, bars) = (cfg.clone(), specs[i].clone(), db.clone(), bars.clone());
        hs.push(tokio::spawn(one_bot(cfg, i, spec, f, db, zone, bars)));
    }
    let mut out = vec![];
    for h in hs {
        out.push(h.await.expect("bot task"));
    }
    out
}

async fn one_bot(
    mut cfg: Config,
    i: usize,
    spec: CharSpec,
    f: Fighter,
    db: (mysql_async::Pool, String),
    zone: (u32, f32, f32, f32, f32),
    bars: (Arc<tokio::sync::Barrier>, Arc<tokio::sync::Barrier>),
) -> CharRun {
    let cap = Capture::default();
    cfg.capture = Some(cap.clone());
    cfg.timeout = Duration::from_secs(30);
    let mut run = CharRun {
        label: f.label.clone(),
        name: spec.name.clone(),
        npc_name: npc_name(f.slot),
        ..Default::default()
    };
    let ready = async {
        // a dozen bots log in at once: the login server answers one now and then late, so a second try
        let mut bot = None;
        let mut last = String::new();
        for _ in 0..3 {
            let mut b = match Bot::connect(cfg.clone()).await {
                Ok(b) => b,
                Err(e) => {
                    last = format!("connect: {e}");
                    continue;
                }
            };
            match b.login(&format!("cbstats{i}"), "botpass").await {
                Ok(_) => {
                    bot = Some(b);
                    break;
                }
                Err(e) => last = format!("login: {e}"),
            }
        }
        let mut bot = bot.ok_or(last)?;
        bot.create_character(&spec)
            .await
            .map_err(|e| format!("create: {e}"))?;
        {
            let mut c = db.0.get_conn().await.map_err(|e| format!("db: {e}"))?;
            for q in char_sql(&db.1, &spec.name, &f, zone) {
                c.query_drop(&q)
                    .await
                    .map_err(|e| format!("seed {q}: {e}"))?;
            }
        }
        bot.enter_world(&spec.name)
            .await
            .map_err(|e| format!("enter_world: {e}"))?;
        let nm = npc_name(f.slot);
        bot.wait_until(|m| m.spawn_by_name(&nm).is_some(), Duration::from_secs(20))
            .await
            .map_err(|e| format!("{nm} did not spawn: {e}"))?;
        eq_bot::time::sleep(Duration::from_secs(1)).await;
        Ok::<Bot, String>(bot)
    }
    .await;
    // every bot gets to the barriers, a failed one too, or the others would wait for it forever
    bars.0.wait().await;
    let walked: Result<(Bot, u16), String> = async {
        let mut bot = ready?;
        run.me = bot.with_model(|m| m.me.id);
        let id = walk_to_npc(&mut bot, &npc_name(f.slot), 2.0).await?;
        run.npc = id;
        bot.target_id(id);
        nap().await;
        Ok((bot, id))
    }
    .await;
    bars.1.wait().await;
    let r: Result<(), String> = async {
        let (bot, id) = walked?;
        let t0 = eq_clock::Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        match f.mode {
            Mode::Melee => {
                bot.auto_attack(true);
                eq_clock::sleep_until(at(f.secs)).await;
            }
            Mode::Provoke(open) => {
                bot.auto_attack(true);
                eq_clock::sleep_until(at(open)).await;
                bot.auto_attack(false);
                eq_clock::sleep_until(at(f.secs)).await;
            }
            Mode::Script(steps) => {
                for (when, on) in steps {
                    eq_clock::sleep_until(at(*when)).await;
                    bot.auto_attack(*on);
                }
                eq_clock::sleep_until(at(f.secs)).await;
            }
            Mode::Cast(cmd, every) => {
                while eq_clock::Instant::now() < at(f.secs) {
                    bot.say(cmd);
                    run.marks.push(eq_clock::Instant::now());
                    eq_bot::time::sleep(Duration::from_millis(every)).await;
                }
            }
            Mode::Kills(max) => {
                // Deaths and respawns are read from the packets: the bot's model keeps a dead NPC's entry (the Rust
                // zone sends no rename to the corpse's name), and a zone may give the next spawn the same id.
                let nm = npc_name(f.slot);
                let mut id = id;
                let mut seen = cap.lock().unwrap().len();
                while eq_clock::Instant::now() < at(f.secs) && run.marks.len() < max as usize {
                    bot.target_id(id);
                    nap().await;
                    bot.auto_attack(true);
                    let give_up = eq_clock::Instant::now() + Duration::from_secs(30);
                    let mut dead = false;
                    while !dead && eq_clock::Instant::now() < give_up {
                        eq_bot::time::sleep(Duration::from_millis(100)).await;
                        let c = cap.lock().unwrap();
                        dead = c[seen..].iter().any(|p| {
                            !p.sent
                                && p.body.len() >= 4
                                && op_of(p) == "OP_Death"
                                && u16::from_le_bytes([p.body[0], p.body[1]]) == id
                        });
                    }
                    bot.auto_attack(false);
                    if !dead {
                        continue;
                    }
                    eq_bot::time::sleep(Duration::from_millis(400)).await;
                    run.marks.push(eq_clock::Instant::now());
                    // the corpse keeps the entity id of the NPC that died
                    bot.loot_request(u32::from(id));
                    eq_bot::time::sleep(Duration::from_millis(900)).await;
                    bot.end_loot(u32::from(id));
                    seen = cap.lock().unwrap().len();
                    // the next spawn of the NPC: a new OP_ZoneEntry with its name
                    let respawned = eq_clock::Instant::now() + Duration::from_secs(20);
                    let mut next = None;
                    while next.is_none() && eq_clock::Instant::now() < respawned {
                        eq_bot::time::sleep(Duration::from_millis(100)).await;
                        let c = cap.lock().unwrap();
                        next = c[seen..].iter().find_map(|p| {
                            if p.sent || op_of(p) != "OP_ZoneEntry" || !p.body.starts_with(nm.as_bytes()) {
                                return None;
                            }
                            let z = p.body.iter().position(|&x| x == 0)?;
                            let b = p.body.get(z + 1..z + 5)?;
                            Some(u16::from_le_bytes([b[0], b[1]]))
                        });
                    }
                    match next {
                        Some(n) => id = n,
                        None => continue,
                    }
                    seen = cap.lock().unwrap().len();
                }
            }
        }
        bot.auto_attack(false);
        let t1 = eq_clock::Instant::now();
        // the last packets of the fight
        eq_bot::time::sleep(Duration::from_secs(1)).await;
        run.window = Some((t0, t1));
        if matches!(f.mode, Mode::Kills(_)) {
            // camped: experience and faction are in the database
            let _ = bot.camp(Duration::from_secs(25)).await;
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let mut c = db.0.get_conn().await.map_err(|e| format!("db: {e}"))?;
            run.exp_db = c
                .query_first(format!(
                    "SELECT exp FROM {p}character_data WHERE name = '{}'",
                    spec.name,
                    p = db.1
                ))
                .await
                .map_err(|e| format!("exp: {e}"))?
                .unwrap_or(0);
            run.factions = c
                .query(format!(
                    "SELECT fv.faction_id, fv.current_value FROM {p}faction_values fv JOIN {p}character_data cd ON cd.id = fv.char_id WHERE cd.name = '{}'",
                    spec.name,
                    p = db.1
                ))
                .await
                .map_err(|e| format!("faction: {e}"))?;
        }
        Ok(())
    }
    .await;
    run.err = r.err();
    run.cap = cap.lock().unwrap().clone();
    run
}

/// Both stacks, one after the other, on the same scratch database. None when the C++ servers are not configured.
pub fn play(tag: &'static str, fighters: Vec<Fighter>, setup: Vec<String>) -> Option<Played> {
    let (Ok(dir), Ok(bin), Ok(src)) = (
        std::env::var("EQEMU_SERVER_DIR"),
        std::env::var("EQBOT_CPP_BIN"),
        std::env::var("EQBOT_CPP_SRC"),
    ) else {
        eprintln!(
            "combatstats {tag}: EQEMU_SERVER_DIR, EQBOT_CPP_BIN and EQBOT_CPP_SRC not all set, skipping"
        );
        return None;
    };
    Some(rust_world::run_big_stack(play_async(
        tag, dir, bin, src, fighters, setup,
    )))
}

async fn play_async(
    tag: &'static str,
    dir: String,
    bin: String,
    src: String,
    fighters: Vec<Fighter>,
    setup: Vec<String>,
) -> Played {
    let c = creds(&dir);
    let scratch = format!("test_eqbot_diff_{}_{tag}", std::process::id());
    let admin = pool(&c, &c.db);
    if admin.get_conn().await.is_err() {
        eq_db_repos::conn::database_unreachable("the combat statistics");
    }
    let res = tokio::spawn({
        let scratch = scratch.clone();
        async move { play_inner(tag, &c, &scratch, &bin, &src, &fighters, &setup).await }
    })
    .await;
    // the scratch database goes whatever happened
    if let Ok(mut conn) = admin.get_conn().await {
        let _ = conn
            .query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
            .await;
    }
    admin.disconnect().await.ok();
    match res {
        Ok(p) => p,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

async fn play_inner(
    tag: &'static str,
    c: &Creds,
    scratch: &str,
    bin: &str,
    src: &str,
    fighters: &[Fighter],
    setup: &[String],
) -> Played {
    let admin = pool(c, &c.db);
    let kind = "combat";
    seed_database(&admin, &c.db, scratch, true).await;
    let sp = pool(c, scratch);
    let mut conn = sp.get_conn().await.unwrap();
    // one start zone for all: the first start zone with NPCs (the warrior's); a character of another class is
    // put on the same spot by its rows
    let (wspec, short) = pick_spec(&mut conn, 1).await;
    let start: (f32, f32, f32, f32) = conn
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            wspec.start_zone, wspec.race, wspec.class, wspec.deity
        ))
        .await
        .unwrap()
        .expect("the start point");
    let zone = (wspec.start_zone, start.0, start.1, start.2, start.3);
    let mut specs = vec![];
    for (i, f) in fighters.iter().enumerate() {
        let (mut s, _) = pick_spec(&mut conn, f.class).await;
        assert_eq!(s.class, f.class, "no character of class {}", f.class);
        // letters only, at most 15, and never three of one in a row (the name filter): "Cb", the index in two
        // letters with an "s" and an "x" between them and after
        let l = |d: usize| (b'a' + (d % 26) as u8) as char;
        s.name = format!("Cb{}s{}x", l(i), l(i / 26));
        specs.push(s);
    }
    eprintln!(
        "combatstats {tag}: start zone {short}, {} fighters",
        fighters.len()
    );
    make_arena(&mut conn, &short, start, fighters, setup).await;

    // ---- C++
    let t0 = eq_clock::Instant::now();
    let tmp = std::env::temp_dir().join(format!("eqbot-cpp-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let patches = Path::new(src).join("utils/patches");
    // EQBOT_COMBAT_CPP_LOG=<folder>: the C++ zone logs its hate list (category 80) and aggro (3) to its log folder,
    // which is copied there afterwards
    let cpp_log = std::env::var("EQBOT_COMBAT_CPP_LOG").ok();
    if cpp_log.is_some() {
        // EQBOT_COMBAT_CPP_LOG_CATS="80, 3": the categories (default: hate list and aggro)
        let cats = std::env::var("EQBOT_COMBAT_CPP_LOG_CATS").unwrap_or("80, 3".into());
        conn.query_drop(format!(
            "UPDATE logsys_categories SET log_to_file = 3 WHERE log_category_id IN ({cats})"
        ))
        .await
        .unwrap();
    }
    // EQBOT_COMBAT_ONLY=rust|cpp runs one stack (to look at a side while the other is not at hand)
    let only = std::env::var("EQBOT_COMBAT_ONLY").unwrap_or_default();
    let cpp_runs = if only == "rust" {
        vec![]
    } else {
        let cpp = start_cpp(Path::new(bin), &tmp, c, scratch, &patches, 1);
        flow(
            cpp.cfg.clone(),
            &specs,
            fighters,
            (sp.clone(), String::new()),
            zone,
        )
        .await
    };
    let t_cpp = t0.elapsed().as_secs_f64();
    for r in &cpp_runs {
        eprintln!(
            "combatstats {tag}: C++ {}: {} packets, error {:?}",
            r.label,
            r.cap.len(),
            r.err
        );
    }

    // ---- Rust
    let t1 = eq_clock::Instant::now();
    if let Some(to) = &cpp_log {
        let _ = std::fs::create_dir_all(to);
        let _ = Command::new("cp")
            .arg("-r")
            .arg(tmp.join("logs"))
            .arg(to)
            .status();
    }
    let rust_runs = if only == "cpp" {
        vec![]
    } else {
        let rust = start_rust(kind, 0, &wspec, &short, c, scratch, &sp, &mut conn).await;
        let r = flow(
            rust.cfg.clone(),
            &specs,
            fighters,
            (sp.clone(), rust.prefix.clone()),
            zone,
        )
        .await;
        rust.world_task.abort();
        let _ = std::fs::remove_dir_all(&rust.ztmp);
        r
    };
    let t_rust = t1.elapsed().as_secs_f64();
    for r in &rust_runs {
        eprintln!(
            "combatstats {tag}: Rust {}: {} packets, error {:?}",
            r.label,
            r.cap.len(),
            r.err
        );
    }
    let _ = std::fs::remove_dir_all(&tmp);
    if std::env::var("EQBOT_COMBAT_DEBUG").is_ok() {
        for (side, runs) in [("C++", &cpp_runs), ("Rust", &rust_runs)] {
            if let Some(r) = runs.first() {
                let mut h = std::collections::BTreeMap::<String, usize>::new();
                for c in r.cap.iter().filter(|c| !c.sent) {
                    *h.entry(op_of(c)).or_default() += 1;
                }
                eprintln!("combatstats {tag}: {side} {} received: {h:?}", r.label);
                let mut pairs = std::collections::BTreeMap::<(u16, u16, u32, bool), usize>::new();
                for sw in swings(&r.cap) {
                    let inside = r.window.is_some_and(|(a, b)| sw.at >= a && sw.at <= b);
                    *pairs
                        .entry((sw.source, sw.target, sw.spell, inside))
                        .or_default() += 1;
                }
                eprintln!(
                    "combatstats {tag}: {side} {} me {} npc {} (source, target, spell, in window): {pairs:?}",
                    r.label, r.me, r.npc
                );
            }
        }
    }
    Played {
        cpp: cpp_runs,
        rust: rust_runs,
        secs: (t_cpp, t_rust),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// reading what the bots saw

/// One OP_Damage as the bot received it (RoF2 CombatDamage_Struct).
#[derive(Clone, Copy, Debug)]
pub struct Swing {
    pub at: Instant,
    pub target: u16,
    pub source: u16,
    /// the damage type byte (the skill's)
    pub kind: u8,
    /// 0 primary hand, 1 secondary
    pub hand: u8,
    pub spell: u32,
    pub dmg: i32,
    pub special: u32,
}

fn op_of(c: &Captured) -> String {
    if c.link != "zone" || c.wire == 0 {
        return String::new();
    }
    let e = eq_rof2::opcodes().eq_to_emu(c.wire);
    if e.0 == 0 {
        String::new()
    } else {
        e.name().to_string()
    }
}

pub fn swings(cap: &[Captured]) -> Vec<Swing> {
    cap.iter()
        .filter(|c| !c.sent && c.body.len() >= 30 && op_of(c) == "OP_Damage")
        .map(|c| {
            let d = &c.body;
            Swing {
                at: c.at,
                target: u16::from_le_bytes([d[0], d[1]]),
                source: u16::from_le_bytes([d[2], d[3]]),
                kind: d[4],
                spell: u32::from_le_bytes([d[5], d[6], d[7], d[8]]),
                dmg: i32::from_le_bytes([d[9], d[10], d[11], d[12]]),
                hand: d[25],
                special: u32::from_le_bytes([d[26], d[27], d[28], d[29]]),
            }
        })
        .collect()
}

/// (string id, time, first argument) of the OP_FormattedMessage and OP_SimpleMessage packets. The first argument of a
/// combat message is the name of whoever it is about: the bots stand close to each other and hear one another's.
pub fn messages(cap: &[Captured]) -> Vec<(u32, Instant, String)> {
    cap.iter()
        .filter(|c| !c.sent)
        .filter_map(|c| match op_of(c).as_str() {
            "OP_SimpleMessage" if c.body.len() >= 4 => Some((
                u32::from_le_bytes(c.body[0..4].try_into().unwrap()),
                c.at,
                String::new(),
            )),
            "OP_FormattedMessage" if c.body.len() >= 8 => {
                let arg0 = c.body.get(12..).map_or(String::new(), |a| {
                    String::from_utf8_lossy(a.split(|&x| x == 0).next().unwrap_or(&[])).into_owned()
                });
                Some((
                    u32::from_le_bytes(c.body[4..8].try_into().unwrap()),
                    c.at,
                    arg0,
                ))
            }
            _ => None,
        })
        .collect()
}

const CRIT_MESSAGES: &[u32] = &[1023, 1024, 1021, 1009]; // critical hit, deadly strike, crippling blow, finishing blow

/// What one direction of a fight came to (attacker `from` swinging at `to`).
#[derive(Clone, Debug, Default)]
pub struct Tally {
    pub n: u64,
    pub hit: u64,
    pub miss: u64,
    pub block: u64,
    pub parry: u64,
    pub riposte: u64,
    pub dodge: u64,
    pub other: u64,
    pub dmg: Vec<f64>,
    /// swings that came in one tick: [1, 2, 3, 4+] at index 0..3
    pub ticks: [u64; 4],
    pub crit: u64,
    pub special: u64,
    /// swings of the secondary hand (inside n)
    pub off: u64,
    /// every message id the bot received in the window, counted
    pub msgs: std::collections::BTreeMap<u32, u64>,
    pub secs: f64,
}

impl Tally {
    pub fn add(&mut self, o: &Tally) {
        self.n += o.n;
        self.hit += o.hit;
        self.miss += o.miss;
        self.block += o.block;
        self.parry += o.parry;
        self.riposte += o.riposte;
        self.dodge += o.dodge;
        self.other += o.other;
        self.dmg.extend(&o.dmg);
        for i in 0..4 {
            self.ticks[i] += o.ticks[i];
        }
        self.crit += o.crit;
        self.special += o.special;
        self.off += o.off;
        for (k, v) in &o.msgs {
            *self.msgs.entry(*k).or_default() += v;
        }
        self.secs += o.secs;
    }
    pub fn rounds(&self) -> u64 {
        self.ticks.iter().sum()
    }
}

/// Swings of `from` at `to` inside the fight window (white damage only: no spell).
pub fn tally(r: &CharRun, from: u16, to: u16, owner: &str) -> Tally {
    let mut t = Tally::default();
    let Some((t0, t1)) = r.window else { return t };
    t.secs = t1.duration_since(t0).as_secs_f64();
    let mine: Vec<Swing> = swings(&r.cap)
        .into_iter()
        .filter(|s| {
            s.source == from
                && s.target == to
                && (s.spell == 0 || s.spell >= 0xFFFF)
                && s.at >= t0
                && s.at <= t1
        })
        .collect();
    for s in &mine {
        t.n += 1;
        match s.dmg {
            d if d > 0 => {
                t.hit += 1;
                t.dmg.push(d as f64);
            }
            0 => t.miss += 1,
            -1 => t.block += 1,
            -2 => t.parry += 1,
            -3 => t.riposte += 1,
            -4 => t.dodge += 1,
            _ => t.other += 1,
        }
        if s.special != 0 {
            t.special += 1;
        }
        if s.hand != 0 {
            t.off += 1;
        }
    }
    // swings of one tick: the same attacker's packets less than 100 ms apart (the shortest attack delay is 400 ms)
    let mut size = 0usize;
    let mut last: Option<Instant> = None;
    for s in mine.iter().filter(|s| s.hand == 0) {
        match last {
            Some(l) if s.at.duration_since(l) < Duration::from_millis(100) => size += 1,
            _ => {
                if size > 0 {
                    t.ticks[(size - 1).min(3)] += 1;
                }
                size = 1;
            }
        }
        last = Some(s.at);
    }
    if size > 0 {
        t.ticks[(size - 1).min(3)] += 1;
    }
    for (id, at, who) in messages(&r.cap) {
        if at >= t0 && at <= t1 && who.starts_with(owner) {
            *t.msgs.entry(id).or_default() += 1;
        }
    }
    t.crit = CRIT_MESSAGES
        .iter()
        .map(|id| t.msgs.get(id).copied().unwrap_or(0))
        .sum();
    t
}

// ---------------------------------------------------------------------------------------------------------------
// the table

pub struct Table {
    pub area: String,
    pub rows: Vec<String>,
    pub failed: Vec<String>,
    pub judged: usize,
}

impl Table {
    pub fn new(area: &str) -> Table {
        Table {
            area: area.into(),
            rows: vec![
                "| config | statistic | C++ | Rust | test | p | smallest difference seen 4 times in 5 | verdict |".into(),
                "|---|---|---|---|---|---|---|---|".into(),
            ],
            failed: vec![],
            judged: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        cfg: &str,
        stat: &str,
        a: String,
        b: String,
        test: &str,
        p: Option<f64>,
        det: String,
    ) {
        let verdict = match p {
            None => "not judged (too few)".to_string(),
            Some(p) if p < ALPHA => {
                self.failed
                    .push(format!("{cfg} {stat}: {a} vs {b}, p = {p:.2e}"));
                self.judged += 1;
                "**DIFFERS**".into()
            }
            Some(_) => {
                self.judged += 1;
                "pass".into()
            }
        };
        let ps = p.map_or("-".to_string(), |p| format!("{p:.3}"));
        self.rows.push(format!(
            "| {cfg} | {stat} | {a} | {b} | {test} | {ps} | {det} | {verdict} |"
        ));
    }

    /// `k` of `n` on each stack as a rate, two-proportion z test.
    pub fn prop(&mut self, cfg: &str, stat: &str, k: (u64, u64), n: (u64, u64)) {
        let fmt = |k: u64, n: u64| {
            format!(
                "{k}/{n} = {:.2} %",
                if n == 0 {
                    0.0
                } else {
                    100.0 * k as f64 / n as f64
                }
            )
        };
        let judged = n.0 >= MIN_SAMPLE && n.1 >= MIN_SAMPLE;
        let (_, p) = two_prop(k.0, n.0, k.1, n.1);
        let pooled = (k.0 + k.1) as f64 / (n.0 + n.1).max(1) as f64;
        let det = if judged {
            format!("{:.1} points", 100.0 * detectable_diff(pooled, n.0, n.1))
        } else {
            "-".into()
        };
        self.push(
            cfg,
            stat,
            fmt(k.0, n.0),
            fmt(k.1, n.1),
            "z (2 proportions)",
            judged.then_some(p),
            det,
        );
    }

    /// One rate per pair of fighters on each stack, permutation test: for a rate the swings of a pair share.
    pub fn pairs(&mut self, cfg: &str, stat: &str, a: &[f64], b: &[f64]) {
        let fmt = |v: &[f64]| format!("{} pairs, mean {:.2} %", v.len(), 100.0 * moments(v).mean);
        // below 7 pairs no split is rare enough to be judged (2 of C(12, 6) = 0.002)
        let judged = a.len() >= 7 && b.len() >= 7;
        let p = judged.then(|| permutation(a, b));
        self.push(
            cfg,
            stat,
            fmt(a),
            fmt(b),
            "permutation (pairs)",
            p,
            "-".into(),
        );
    }

    /// Chi-square on `bins`-wide histograms of the same range, plus Welch on the means.
    pub fn values(&mut self, cfg: &str, stat: &str, a: &[f64], b: &[f64]) {
        let (ma, mb) = (moments(a), moments(b));
        let judged = ma.n >= MIN_SAMPLE && mb.n >= MIN_SAMPLE;
        let fmt = |m: Moments, v: &[f64]| {
            format!(
                "n {} min {} max {} mean {:.2}",
                m.n,
                v.iter().cloned().fold(f64::INFINITY, f64::min),
                v.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
                m.mean
            )
        };
        let (_, pm) = welch(ma, mb);
        let det = if judged {
            format!(
                "{:.2} of the mean",
                Z_MEAN * (ma.var / ma.n as f64 + mb.var / mb.n as f64).sqrt()
            )
        } else {
            "-".into()
        };
        self.push(
            cfg,
            &format!("{stat}: mean"),
            fmt(ma, a),
            fmt(mb, b),
            "Welch",
            judged.then_some(pm),
            det,
        );
        // 10 buckets over the range of both, as a chi-square on the counts
        let lo = a.iter().chain(b).cloned().fold(f64::INFINITY, f64::min);
        let hi = a.iter().chain(b).cloned().fold(f64::NEG_INFINITY, f64::max);
        if judged && hi > lo {
            let bins = 10usize;
            let hist = |v: &[f64]| {
                let mut h = vec![0u64; bins];
                for x in v {
                    let k = (((x - lo) / (hi - lo)) * bins as f64) as usize;
                    h[k.min(bins - 1)] += 1;
                }
                h
            };
            let (ha, hb) = (hist(a), hist(b));
            let (_, df, p) = chi2_hist(&ha, &hb);
            let join = |h: &[u64]| {
                h.iter()
                    .map(|x| x.to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            self.push(
                cfg,
                &format!("{stat}: histogram of 10 buckets over {lo}..{hi}"),
                join(&ha),
                join(&hb),
                &format!("chi-square, {df} df"),
                Some(p),
                "-".into(),
            );
        }
    }

    /// Events per second on each stack: with the same exposure the two counts are halves of one binomial (the
    /// conditional test of two Poisson rates; casts cluster a little, so a failing row is looked at, not believed).
    pub fn rate(&mut self, cfg: &str, stat: &str, k: (u64, u64), secs: (f64, f64)) {
        let n = k.0 + k.1;
        let p0 = secs.0 / (secs.0 + secs.1);
        let sd = (n as f64 * p0 * (1.0 - p0)).sqrt();
        let p = if n < MIN_SAMPLE / 2 || sd == 0.0 {
            None
        } else {
            Some(normal_p((k.0 as f64 - n as f64 * p0) / sd))
        };
        let f = |k: u64, s: f64| format!("{k} in {s:.0} s = {:.3} per s", k as f64 / s.max(1.0));
        self.push(
            cfg,
            stat,
            f(k.0, secs.0),
            f(k.1, secs.1),
            "z (2 Poisson rates)",
            p,
            "-".into(),
        );
    }

    /// A per-kill number that has no dice in it (experience, faction): equal within `tol` of the C++ value.
    pub fn exact(&mut self, cfg: &str, stat: &str, a: f64, b: f64, tol: f64) {
        let ok = (a - b).abs() <= tol * a.abs().max(1.0);
        self.push(
            cfg,
            stat,
            format!("{a:.3}"),
            format!("{b:.3}"),
            &format!("equal within {:.1} %", tol * 100.0),
            Some(if ok { 1.0 } else { 0.0 }),
            "-".into(),
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_info_p(
        &mut self,
        cfg: &str,
        stat: &str,
        a: String,
        b: String,
        test: &str,
        p: Option<f64>,
    ) {
        self.push(cfg, stat, a, b, test, p, "-".into());
    }

    pub fn note(&mut self, cfg: &str, stat: &str, a: String, b: String) {
        self.rows
            .push(format!("| {cfg} | {stat} | {a} | {b} | - | - | - | info |"));
    }

    /// Print, write, and fail the test when a judged row differs.
    pub fn finish(self, secs: (f64, f64), min_judged: usize) {
        let mut text = format!("### {}\n\n", self.area);
        text.push_str(&self.rows.join("\n"));
        text.push_str(&format!(
            "\n\nWall clock: C++ {:.0} s, Rust {:.0} s (stack start, {} s fights).\n",
            secs.0,
            secs.1,
            fight_secs()
        ));
        eprintln!("{text}");
        if let Ok(dir) = std::env::var("EQBOT_COMBAT_OUT") {
            let _ = std::fs::create_dir_all(&dir);
            // "area 1: player melee..." is written to area-1.md
            let slug = self
                .area
                .split(':')
                .next()
                .unwrap_or("area")
                .replace(' ', "-");
            let _ = std::fs::write(format!("{dir}/{slug}.md"), &text);
        }
        assert!(
            self.judged >= min_judged,
            "{}: only {} rows had samples enough to be judged (needed {min_judged}); lengthen EQBOT_COMBAT_SECS or raise EQBOT_COMBAT_BOTS",
            self.area,
            self.judged
        );
        assert!(
            self.failed.is_empty(),
            "{}: the stacks differ in:\n{}",
            self.area,
            self.failed.join("\n")
        );
    }
}

/// Z of ALPHA and 80 % power for a difference of means (the same constant as `detectable_diff`).
const Z_MEAN: f64 = 4.1321;

/// Every run must have ended well: a bot that died or never reached its NPC taints the numbers.
fn assert_runs_ok(p: &Played) {
    for (side, runs) in [("C++", &p.cpp), ("Rust", &p.rust)] {
        for r in runs {
            assert!(r.err.is_none(), "{side} {}: {:?}", r.label, r.err);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// area 1 and 2: melee

/// Warrior and monk at levels 20 and 60, `bots_per_config` of each.
fn fighters(npc: impl Fn(u32, u32) -> Npc, mode: Mode, tank: bool) -> Vec<Fighter> {
    let mut v = vec![];
    for (class, name) in [(1u32, "warrior"), (7, "monk")] {
        for level in [20u32, 60] {
            // fists are slow (a swing in two seconds or so): four times the bots for about the same number of swings
            for _ in 0..bots_per_config() * if class == 7 { 4 } else { 1 } {
                v.push(Fighter {
                    label: format!("{name}{level}"),
                    class,
                    level,
                    npc: npc(level, class),
                    mode,
                    tank,
                    secs: fight_secs(),
                    slot: v.len(),
                });
            }
        }
    }
    v.truncate(env_num("EQBOT_COMBAT_FIGHTERS", u64::MAX) as usize);
    v
}

fn configs(p: &Played) -> Vec<String> {
    let mut l: Vec<String> = vec![];
    for r in p.cpp.iter().chain(&p.rust) {
        if !l.contains(&r.label) {
            l.push(r.label.clone());
        }
    }
    l
}

/// The tally of one direction, summed over the bots of one config.
fn sum_dir(runs: &[CharRun], label: &str, player_attacks: bool) -> Tally {
    let mut t = Tally::default();
    for r in runs.iter().filter(|r| r.label == label) {
        let (from, to, owner) = if player_attacks {
            (r.me, r.npc, r.name.as_str())
        } else {
            (r.npc, r.me, r.npc_name.as_str())
        };
        t.add(&tally(r, from, to, owner));
    }
    t
}

/// The rows of one direction of the fight.
fn direction_rows(t: &mut Table, cfg: &str, a: &Tally, b: &Tally, player_attacks: bool) {
    t.note(
        cfg,
        "swings per second per bot",
        format!("{:.2}", a.n as f64 / a.secs.max(1.0)),
        format!("{:.2}", b.n as f64 / b.secs.max(1.0)),
    );
    let (n, hit) = ((a.n, b.n), (a.hit, b.hit));
    t.prop(cfg, "hit rate (damage > 0 of all swings)", hit, n);
    t.prop(cfg, "miss (damage 0)", (a.miss, b.miss), n);
    let who = if player_attacks { "NPC" } else { "player" };
    t.prop(cfg, &format!("blocked by the {who}"), (a.block, b.block), n);
    t.prop(cfg, &format!("parried by the {who}"), (a.parry, b.parry), n);
    t.prop(
        cfg,
        &format!("riposted by the {who}"),
        (a.riposte, b.riposte),
        n,
    );
    t.prop(cfg, &format!("dodged by the {who}"), (a.dodge, b.dodge), n);
    t.values(cfg, "damage of a hit", &a.dmg, &b.dmg);
    if player_attacks {
        t.prop(
            cfg,
            "critical hits (messages per hit)",
            (a.crit, b.crit),
            hit,
        );
    }
    // a round: the swings of one tick
    let (ra, rb) = (a.rounds(), b.rounds());
    t.prop(
        cfg,
        "double attack (a tick of 2 or more swings per tick)",
        (a.ticks[1..].iter().sum(), b.ticks[1..].iter().sum()),
        (ra, rb),
    );
    t.prop(
        cfg,
        "triple attack (a tick of 3 or more swings per tick)",
        (a.ticks[2..].iter().sum(), b.ticks[2..].iter().sum()),
        (ra, rb),
    );
    t.note(
        cfg,
        "swings per tick: 1 / 2 / 3 / 4+",
        format!("{:?}", a.ticks),
        format!("{:?}", b.ticks),
    );
    t.note(
        cfg,
        "swings with the rampage flag",
        a.special.to_string(),
        b.special.to_string(),
    );
}

#[test]
fn player_melee_against_a_fixed_npc() {
    if !enabled() {
        eprintln!("combatstats: EQBOT_COMBAT=1 not set, skipping");
        return;
    }
    let f = fighters(
        |level, _| Npc {
            level,
            class: 1,
            hp: 100_000_000,
            ac: level * 5,
            dmg: (1, 2),
            delay: 30,
            ..Default::default()
        },
        Mode::Melee,
        false,
    );
    let Some(p) = play("melee", f, vec![]) else {
        return;
    };
    assert_runs_ok(&p);
    let mut t = Table::new(
        "area 1: player melee against a fixed NPC (a level 20 / 60 warrior-class NPC of 100 million HP, AC 5 x level)",
    );
    for cfg in configs(&p) {
        let (a, b) = (sum_dir(&p.cpp, &cfg, true), sum_dir(&p.rust, &cfg, true));
        direction_rows(&mut t, &cfg, &a, &b, true);
    }
    t.finish(p.secs, 4);
}

/// The NPC's special attacks as the player's client announces them: enrage starts and ends, rampage, flurry
/// (string ids of zone/string_ids.h).
const NPC_SPECIAL_MESSAGES: &[(u32, &str)] = &[
    (1042, "enrage start"),
    (1043, "enrage end"),
    (1044, "rampage"),
    (1045, "flurry"),
];

#[test]
fn npc_melee_against_the_player() {
    if !enabled() {
        eprintln!("combatstats: EQBOT_COMBAT=1 not set, skipping");
        return;
    }
    let plain = |level: u32, _| Npc {
        level,
        class: 1,
        hp: 100_000_000,
        ac: level * 5,
        dmg: (1, 30),
        delay: 4,
        ..Default::default()
    };
    let mut f = fighters(plain, Mode::Provoke(2), true);
    // one more config: the level 60 NPC with enrage, rampage and flurry
    for _ in 0..bots_per_config() {
        f.push(Fighter {
            label: "warrior60special".into(),
            class: 1,
            level: 60,
            npc: Npc {
                special: "2,1^3,1^5,1".into(),
                delay: 10,
                ..plain(60, 1)
            },
            mode: Mode::Provoke(2),
            tank: true,
            secs: fight_secs(),
            slot: f.len(),
        });
    }
    let Some(p) = play("npcmelee", f, vec![]) else {
        return;
    };
    assert_runs_ok(&p);
    if std::env::var("EQBOT_COMBAT_DEBUG").is_ok() {
        // per bot: the NPC's swings at it in the window, when the first and the last came
        for (side, runs) in [("C++", &p.cpp), ("Rust", &p.rust)] {
            for r in runs {
                let Some((t0, t1)) = r.window else { continue };
                let v: Vec<f64> = swings(&r.cap)
                    .into_iter()
                    .filter(|s| s.source == r.npc && s.target == r.me && s.at >= t0 && s.at <= t1)
                    .map(|s| s.at.duration_since(t0).as_secs_f64())
                    .collect();
                // swings per 20 s of the fight
                let mut bins = [0u32; 12];
                for x in &v {
                    bins[((*x / 20.0) as usize).min(11)] += 1;
                }
                // the first swings of either side, who at whom
                let first: Vec<String> = swings(&r.cap)
                    .into_iter()
                    .filter(|s| {
                        (s.source == r.npc && s.target == r.me)
                            || (s.source == r.me && s.target == r.npc)
                    })
                    .filter(|s| s.at >= t0)
                    .take(6)
                    .map(|s| {
                        format!(
                            "{:.2}s {}->{} {}",
                            s.at.duration_since(t0).as_secs_f64(),
                            if s.source == r.me { "me" } else { "npc" },
                            if s.target == r.me { "me" } else { "npc" },
                            s.dmg
                        )
                    })
                    .collect();
                eprintln!(
                    "combatstats npcmelee: {side} {} first swings {first:?}",
                    r.label
                );
                eprintln!(
                    "combatstats npcmelee: {side} {} swings {} first {:.1} last {:.1} per 20 s {bins:?}",
                    r.label,
                    v.len(),
                    v.first().copied().unwrap_or(0.0),
                    v.last().copied().unwrap_or(0.0)
                );
            }
        }
    }
    let mut t = Table::new(
        "area 2: NPC melee against the player (a warrior-class NPC, damage 1-30, AC 5 x level; the player starts the fight and stops swinging after 2 s)",
    );
    for cfg in configs(&p) {
        let (a, b) = (sum_dir(&p.cpp, &cfg, false), sum_dir(&p.rust, &cfg, false));
        direction_rows(&mut t, &cfg, &a, &b, false);
        if cfg.ends_with("special") {
            let (ra, rb) = (a.rounds(), b.rounds());
            for (id, what) in NPC_SPECIAL_MESSAGES {
                let n = |t: &Tally| t.msgs.get(id).copied().unwrap_or(0);
                t.prop(
                    &cfg,
                    &format!("message '{what}' ({id}) per NPC round"),
                    (n(&a), n(&b)),
                    (ra, rb),
                );
            }
        }
    }
    t.finish(p.secs, 4);
}

// ---------------------------------------------------------------------------------------------------------------
// area 3: NPC spell casting

/// (time, caster, spell) of the OP_BeginCast packets (RoF2 BeginCast_Struct: spell u32, caster u16, cast time u32).
fn begin_casts(cap: &[Captured]) -> Vec<(Instant, u16, u32)> {
    cap.iter()
        .filter(|c| !c.sent && c.body.len() >= 10 && op_of(c) == "OP_BeginCast")
        .map(|c| {
            (
                c.at,
                u16::from_le_bytes([c.body[4], c.body[5]]),
                u32::from_le_bytes([c.body[0], c.body[1], c.body[2], c.body[3]]),
            )
        })
        .collect()
}

/// The NPC's list: three single target nukes of a wizard (magic, fire and cold), all the same priority, type 1.
fn spell_setup() -> Vec<String> {
    vec![
        "CREATE TEMPORARY TABLE t_spl SELECT * FROM npc_spells WHERE id = 1".into(),
        "UPDATE t_spl SET id = 99990001, name = 'cbstats', parent_list = 0, attack_proc = -1, proc_chance = 0, range_proc = -1, rproc_chance = 0, defensive_proc = -1, dproc_chance = 0, fail_recast = 500, engaged_no_sp_recast_min = 500, engaged_no_sp_recast_max = 1000, engaged_b_self_chance = 0, engaged_b_other_chance = 0, engaged_d_chance = 0".into(),
        "INSERT INTO npc_spells SELECT * FROM t_spl".into(),
        "INSERT INTO npc_spells_entries (npc_spells_id, spellid, type, minlevel, maxlevel, manacost, recast_delay, priority, resist_adjust, min_hp, max_hp) VALUES \
         (99990001, 1639, 1, 1, 255, -1, -1, 1, NULL, 0, 0), (99990001, 1637, 1, 1, 255, -1, -1, 1, NULL, 0, 0), (99990001, 464, 1, 1, 255, -1, -1, 1, NULL, 0, 0)".into(),
    ]
}

const NUKES: [u32; 3] = [1639, 1637, 464];

#[test]
fn npc_spell_casting() {
    if !enabled() {
        eprintln!("combatstats: EQBOT_COMBAT=1 not set, skipping");
        return;
    }
    let mut f = vec![];
    for i in 0..bots_per_config() * 3 {
        f.push(Fighter {
            label: "caster60".into(),
            class: 1,
            level: 60,
            npc: Npc {
                level: 60,
                class: 12,
                hp: 100_000_000,
                dmg: (0, 1),
                delay: 30,
                mana: 10_000_000,
                spells: 99_990_001,
                ..Default::default()
            },
            mode: Mode::Provoke(2),
            tank: true,
            secs: fight_secs(),
            slot: i,
        });
    }
    let Some(p) = play("npcspells", f, spell_setup()) else {
        return;
    };
    assert_runs_ok(&p);
    let mut t = Table::new(
        "area 3: NPC spell casting (a level 60 wizard NPC with a list of three nukes: 1639 magic, 1637 fire, 464 cold; a level 60 warrior with 20000 extra HP as the target)",
    );
    // per stack: casts per spell, landed per spell (damage packets of that spell at the player), seconds
    let count = |runs: &[CharRun]| {
        let mut casts = [0u64; 3];
        let mut landed = [0u64; 3];
        let mut dmg: Vec<f64> = vec![];
        let mut secs = 0.0;
        for r in runs {
            let Some((t0, t1)) = r.window else { continue };
            secs += t1.duration_since(t0).as_secs_f64();
            for (at, who, sp) in begin_casts(&r.cap) {
                if who == r.npc
                    && at >= t0
                    && at <= t1
                    && let Some(k) = NUKES.iter().position(|n| *n == sp)
                {
                    casts[k] += 1;
                }
            }
            for sw in swings(&r.cap) {
                if sw.source == r.npc
                    && sw.target == r.me
                    && sw.at >= t0
                    && sw.at <= t1
                    && let Some(k) = NUKES.iter().position(|n| *n == sw.spell)
                {
                    landed[k] += 1;
                    dmg.push(sw.dmg as f64);
                }
            }
        }
        (casts, landed, dmg, secs)
    };
    let (ca, la, da, sa) = count(&p.cpp);
    let (cb, lb, db, sb) = count(&p.rust);
    let cfg = "caster60";
    let (ta, tb): (u64, u64) = (ca.iter().sum(), cb.iter().sum());
    t.rate(
        cfg,
        "nuke casts (OP_BeginCast of the NPC)",
        (ta, tb),
        (sa, sb),
    );
    let (_, df, pv) = chi2_hist(&ca, &cb);
    let mixed = ta >= MIN_SAMPLE && tb >= MIN_SAMPLE;
    t.push_info_p(
        cfg,
        "which spell: casts of 1639 / 1637 / 464",
        format!("{ca:?}"),
        format!("{cb:?}"),
        &format!("chi-square, {df} df"),
        mixed.then_some(pv),
    );
    for (k, id) in NUKES.iter().enumerate() {
        t.prop(
            cfg,
            &format!("spell {id} landed (damage packets per cast)"),
            (la[k], lb[k]),
            (ca[k], cb[k]),
        );
    }
    t.prop(
        cfg,
        "any nuke landed",
        (la.iter().sum(), lb.iter().sum()),
        (ta, tb),
    );
    t.values(cfg, "damage of a landed nuke", &da, &db);
    t.finish(p.secs, 3);
}

// ---------------------------------------------------------------------------------------------------------------
// area 4: hate and aggro

/// Six phases of 30 s. A swings for the first 30 s, B from then on: the NPC's hate for A is ahead at first, B's grows as
/// fast and passes it some 30 s into B's fight.
const SCRIPT_A: &[(u64, bool)] = &[(0, true), (30, false)];
const SCRIPT_B: &[(u64, bool)] = &[(30, true)];
const PHASES: [(u64, u64); 6] = [
    (0, 30),
    (30, 60),
    (60, 90),
    (90, 120),
    (120, 150),
    (150, 180),
];

#[test]
fn hate_and_aggro_of_two_players() {
    if !enabled() {
        eprintln!("combatstats: EQBOT_COMBAT=1 not set, skipping");
        return;
    }
    let npc = Npc {
        level: 60,
        class: 1,
        hp: 100_000_000,
        ac: 100,
        dmg: (1, 2),
        delay: 4,
        // a mobile NPC: it takes its target by hate
        runspeed: 1.25,
        ..Default::default()
    };
    let mut f = vec![];
    for slot in 0..bots_per_config() * 3 {
        // EQBOT_HATE_CLASSES="1,7": the classes of A and B (to see whether the class matters)
        let cls: Vec<u32> = std::env::var("EQBOT_HATE_CLASSES")
            .unwrap_or_else(|_| "1,1".into())
            .split(',')
            .map(|c| c.parse().unwrap())
            .collect();
        for (label, class, script) in [("hateA", cls[0], SCRIPT_A), ("hateB", cls[1], SCRIPT_B)] {
            f.push(Fighter {
                label: label.into(),
                class,
                level: 60,
                npc: npc.clone(),
                mode: Mode::Script(script),
                tank: true,
                secs: 180,
                slot,
            });
        }
    }
    let Some(p) = play("hate", f, vec![]) else {
        return;
    };
    assert_runs_ok(&p);
    let mut t = Table::new(
        "area 4: hate and aggro (two level 60 warriors on one mobile level 60 NPC; A swings 0-30 s, B from 30 s on; the table counts whom the NPC swings at, in phases of 30 s)",
    );
    // per pair and phase: (NPC swings at A or B, of them at A)
    let share = |runs: &[CharRun]| {
        let mut pairs = vec![];
        for a in runs.iter().filter(|r| r.label == "hateA") {
            let Some(b) = runs.iter().find(|r| r.label == "hateB" && r.npc == a.npc) else {
                continue;
            };
            let Some((t0, _)) = a.window else { continue };
            let mut out = [(0u64, 0u64); PHASES.len()];
            for sw in swings(&a.cap) {
                if sw.source != a.npc || (sw.target != a.me && sw.target != b.me) {
                    continue;
                }
                let dt = sw.at.saturating_duration_since(t0).as_secs();
                if let Some(k) = PHASES
                    .iter()
                    .position(|(from, to)| (*from..*to).contains(&dt))
                {
                    out[k].0 += 1;
                    if sw.target == a.me {
                        out[k].1 += 1;
                    }
                }
            }
            pairs.push(out);
        }
        pairs
    };
    if std::env::var("EQBOT_COMBAT_DEBUG").is_ok() {
        // the first pair on each stack: when the NPC changes whom it swings at
        for (side, runs) in [("C++", &p.cpp), ("Rust", &p.rust)] {
            let Some(a) = runs.iter().find(|r| r.label == "hateA") else {
                continue;
            };
            let Some(b) = runs.iter().find(|r| r.label == "hateB" && r.npc == a.npc) else {
                continue;
            };
            let Some((t0, _)) = a.window else { continue };
            let mut last = 0u16;
            let mut line = vec![];
            for sw in swings(&a.cap) {
                if sw.source == a.npc
                    && (sw.target == a.me || sw.target == b.me)
                    && sw.target != last
                {
                    last = sw.target;
                    line.push(format!(
                        "{}{}",
                        sw.at.saturating_duration_since(t0).as_secs(),
                        if sw.target == a.me { "A" } else { "B" }
                    ));
                }
            }
            eprintln!(
                "combatstats hate: {side} NPC target changes (second, whom): {}",
                line.join(" ")
            );
        }
    }
    let (a, b) = (share(&p.cpp), share(&p.rust));
    let names = ["A alone", "B starts", "B passes A", "B", "B", "B"];
    for k in 0..PHASES.len() {
        let stat = format!(
            "phase {} ({}-{} s): NPC swings at A",
            names[k], PHASES[k].0, PHASES[k].1
        );
        // while B is catching up, a pair's share is decided by the moment its NPC turns: one number a pair
        if k == 1 || k == 2 {
            let rates = |pairs: &[[(u64, u64); PHASES.len()]]| -> Vec<f64> {
                pairs
                    .iter()
                    .filter(|x| x[k].0 > 0)
                    .map(|x| x[k].1 as f64 / x[k].0 as f64)
                    .collect()
            };
            t.pairs("pair", &stat, &rates(&a), &rates(&b));
        } else {
            let sum = |pairs: &[[(u64, u64); PHASES.len()]]| {
                pairs
                    .iter()
                    .fold((0, 0), |s, x| (s.0 + x[k].0, s.1 + x[k].1))
            };
            let (a, b) = (sum(&a), sum(&b));
            t.prop("pair", &stat, (a.1, b.1), (a.0, b.0));
        }
    }
    t.finish(p.secs, 2);
}

// ---------------------------------------------------------------------------------------------------------------
// area 5: what a kill gives

/// The corpse's loot table (coin between 100 and 2000 copper around an average of 500; four items at 100, 50, 25
/// and 10 percent) and the NPC's faction (a hit of 5 with the lowest faction id above 10).
fn kill_setup() -> Vec<String> {
    vec![
        "INSERT INTO loottable (id, name, mincash, maxcash, avgcoin) VALUES (99990001, 'cbstats', 100, 2000, 500)".into(),
        "INSERT INTO lootdrop (id, name) VALUES (99990001, 'cbstats')".into(),
        "INSERT INTO lootdrop_entries (lootdrop_id, item_id, item_charges, equip_item, chance) VALUES \
         (99990001, 99990011, 1, 0, 100), (99990001, 99990012, 1, 0, 50), (99990001, 99990013, 1, 0, 25), (99990001, 99990014, 1, 0, 10)".into(),
        "INSERT INTO loottable_entries (loottable_id, lootdrop_id, multiplier, droplimit, mindrop, probability) VALUES (99990001, 99990001, 1, 0, 0, 100)".into(),
        "INSERT INTO npc_faction (id, name, primaryfaction, ignore_primary_assist) SELECT 99990001, 'cbstats', MIN(id), 0 FROM faction_list WHERE id > 10".into(),
        "INSERT INTO npc_faction_entries (npc_faction_id, faction_id, value, npc_value, temp) SELECT 99990001, MIN(id), -5, 1, 0 FROM faction_list WHERE id > 10".into(),
    ]
}

const LOOT_NAMES: [&str; 4] = [
    "TestLootAlpha",
    "TestLootBeta",
    "TestLootGamma",
    "TestLootDelta",
];

/// One corpse looked into: the coin in copper and which of the four items it held.
#[derive(Clone, Debug)]
struct Corpse {
    copper: f64,
    items: [bool; 4],
}

/// The deaths the character's client saw with the character as the killer (OP_Death: spawn id, killer id): what
/// experience and faction were given for.
fn kills_of(r: &CharRun) -> usize {
    r.cap
        .iter()
        .filter(|c| !c.sent && c.body.len() >= 8 && op_of(c) == "OP_Death")
        .filter(|c| u16::from_le_bytes([c.body[4], c.body[5]]) == r.me)
        .count()
}

/// Seconds from each of the player's kills to the next spawn of its NPC (OP_ZoneEntry with the NPC's name).
fn respawn_delays(r: &CharRun) -> Vec<f64> {
    let nm = r.npc_name.as_bytes();
    let mut out = vec![];
    let mut died: Option<Instant> = None;
    for c in r.cap.iter().filter(|c| !c.sent) {
        match op_of(c).as_str() {
            "OP_Death"
                if c.body.len() >= 8 && u16::from_le_bytes([c.body[4], c.body[5]]) == r.me =>
            {
                died = Some(c.at)
            }
            "OP_ZoneEntry" if c.body.starts_with(nm) => {
                if let Some(d) = died.take() {
                    out.push(c.at.duration_since(d).as_secs_f64());
                }
            }
            _ => {}
        }
    }
    out
}

/// Seconds from each spawn of the player's NPC (OP_ZoneEntry with its name) to its death by the player's hand: the bot
/// walks up, swings until a hit (the NPC has 5 HP).
fn kill_times(r: &CharRun) -> Vec<f64> {
    let nm = r.npc_name.as_bytes();
    let mut out = vec![];
    let mut born: Option<Instant> = None;
    for c in r.cap.iter().filter(|c| !c.sent) {
        match op_of(c).as_str() {
            "OP_ZoneEntry" if c.body.starts_with(nm) => born = Some(c.at),
            "OP_Death"
                if c.body.len() >= 8 && u16::from_le_bytes([c.body[4], c.body[5]]) == r.me =>
            {
                if let Some(b) = born.take() {
                    out.push(c.at.duration_since(b).as_secs_f64());
                }
            }
            _ => {}
        }
    }
    out
}

fn corpses(r: &CharRun) -> Vec<Corpse> {
    let mut out = vec![];
    for (i, from) in r.marks.iter().enumerate() {
        let to = r
            .marks
            .get(i + 1)
            .copied()
            .unwrap_or(*from + Duration::from_secs(3));
        let mut c = Corpse {
            copper: 0.0,
            items: [false; 4],
        };
        for cap in r
            .cap
            .iter()
            .filter(|c| !c.sent && c.at >= *from && c.at < to)
        {
            match op_of(cap).as_str() {
                // MoneyOnCorpse_Struct: response, 3 bytes, then platinum, gold, silver, copper
                // the answer to the request (response 1); the one after the loot (6) is empty
                "OP_MoneyOnCorpse" if cap.body.len() >= 20 && cap.body[0] == 1 => {
                    let u = |o: usize| {
                        u32::from_le_bytes(cap.body[o..o + 4].try_into().unwrap()) as f64
                    };
                    c.copper = u(4) * 1000.0 + u(8) * 100.0 + u(12) * 10.0 + u(16);
                }
                "OP_ItemPacket" => {
                    for (k, n) in LOOT_NAMES.iter().enumerate() {
                        if cap.body.windows(n.len()).any(|w| w == n.as_bytes()) {
                            c.items[k] = true;
                        }
                    }
                }
                _ => {}
            }
        }
        out.push(c);
    }
    out
}

#[test]
fn what_a_kill_gives() {
    if !enabled() {
        eprintln!("combatstats: EQBOT_COMBAT=1 not set, skipping");
        return;
    }
    let mut f = vec![];
    for slot in 0..bots_per_config() * 6 {
        f.push(Fighter {
            label: "warrior40".into(),
            class: 1,
            level: 40,
            npc: Npc {
                level: 40,
                class: 1,
                hp: 5,
                dmg: (0, 1),
                delay: 30,
                loot: 99_990_001,
                faction: 99_990_001,
                respawn: 3,
                // only its own bot can be on the NPC's hate list: the faction hit and the experience of a kill go to
                // everyone on it
                aggro_radius: 1,
                ..Default::default()
            },
            // 28 kills: the faction hit of a kill grows after some 30 of them (on both stacks), so the same
            // number of kills is what the totals can be compared at
            mode: Mode::Kills(28),
            tank: false,
            secs: fight_secs(),
            slot,
        });
    }
    let Some(p) = play("kills", f, kill_setup()) else {
        return;
    };
    assert_runs_ok(&p);
    let mut t = Table::new(
        "area 5: what a kill gives (a level 40 warrior kills a level 40 NPC of 5 HP over and over; it respawns after 3 s; the corpse is looked into, not emptied)",
    );
    let cfg = "warrior40";
    if std::env::var("EQBOT_COMBAT_DEBUG").is_ok() {
        // per bot: kills, experience gained since the level's floor, per kill, the faction values
        for (side, runs) in [("C++", &p.cpp), ("Rust", &p.rust)] {
            for r in runs {
                let k = kills_of(r);
                let gain = r.exp_db as i64 - exp_floor(40) as i64;
                // deaths of the player, and what hit it: (source id, swings) of the top three
                let died = r
                    .cap
                    .iter()
                    .filter(|c| !c.sent && c.body.len() >= 8 && op_of(c) == "OP_Death")
                    .filter(|c| u16::from_le_bytes([c.body[0], c.body[1]]) == r.me)
                    .count();
                // how it died: OP_Death (spawn id u32, killer u32, corpse u32, bind zone u32, spell u32, skill u32, damage u32)
                let how: Vec<String> = r
                    .cap
                    .iter()
                    .filter(|c| !c.sent && c.body.len() >= 28 && op_of(c) == "OP_Death")
                    .filter(|c| u16::from_le_bytes([c.body[0], c.body[1]]) == r.me)
                    .map(|c| {
                        let u = |o: usize| u32::from_le_bytes(c.body[o..o + 4].try_into().unwrap());
                        format!(
                            "killer {} spell {:#x} skill {} damage {} at {:.1}s",
                            u(4),
                            u(16),
                            u(20),
                            u(24),
                            r.window.map_or(0.0, |(t0, _)| c
                                .at
                                .saturating_duration_since(t0)
                                .as_secs_f64())
                        )
                    })
                    .collect();
                let env = r
                    .cap
                    .iter()
                    .filter(|c| !c.sent && op_of(c) == "OP_EnvDamage")
                    .count();
                eprintln!(
                    "combatstats kills per bot: {side} {} died: {how:?} env damage packets {env}",
                    r.name
                );
                if !how.is_empty() {
                    // the last hits it took before the end
                    let t0 = r.window.map(|w| w.0);
                    let mine: Vec<_> = swings(&r.cap)
                        .into_iter()
                        .filter(|s| s.target == r.me)
                        .collect();
                    let tail: Vec<String> = mine
                        .iter()
                        .rev()
                        .take(12)
                        .rev()
                        .map(|s| {
                            format!(
                                "{:.1}s src {} type {} dmg {} spell {:#x}",
                                t0.map_or(0.0, |t| s.at.saturating_duration_since(t).as_secs_f64()),
                                s.source,
                                s.kind,
                                s.dmg,
                                s.spell
                            )
                        })
                        .collect();
                    eprintln!(
                        "combatstats kills per bot: {side} {} last hits {tail:?}",
                        r.name
                    );
                }
                let mut from = std::collections::BTreeMap::<u16, u32>::new();
                for sw in swings(&r.cap)
                    .into_iter()
                    .filter(|s| s.target == r.me && s.dmg > 0)
                {
                    *from.entry(sw.source).or_default() += 1;
                }
                let mut from: Vec<(u16, u32)> = from.into_iter().collect();
                from.sort_by_key(|f| std::cmp::Reverse(f.1));
                from.truncate(3);
                eprintln!(
                    "combatstats kills per bot: {side} {} kills {k} exp gain {gain} per kill {:.0} factions {:?} deaths {died} hit by (id, hits) {from:?} (npc {})",
                    r.name,
                    gain as f64 / k.max(1) as f64,
                    r.factions,
                    r.npc
                );
            }
        }
        for (side, runs) in [("C++", &p.cpp), ("Rust", &p.rust)] {
            let Some(r) = runs.iter().find(|r| r.marks.len() > 2) else {
                continue;
            };
            for (i, from) in r.marks.iter().take(3).enumerate() {
                let to = r
                    .marks
                    .get(i + 1)
                    .copied()
                    .unwrap_or(*from + Duration::from_secs(3));
                for c in r
                    .cap
                    .iter()
                    .filter(|c| !c.sent && c.at >= *from && c.at < to)
                {
                    let op = op_of(c);
                    if matches!(
                        op.as_str(),
                        "OP_Damage"
                            | "OP_Animation"
                            | "OP_ClientUpdate"
                            | "OP_HPUpdate"
                            | "OP_MobHealth"
                    ) {
                        continue;
                    }
                    let hex: String = c.body.iter().take(48).map(|b| format!("{b:02x}")).collect();
                    eprintln!(
                        "combatstats kills: {side} corpse {i} {op} len {} {hex}",
                        c.body.len()
                    );
                }
            }
            eprintln!(
                "combatstats kills: {side} exp updates {:?}",
                r.cap
                    .iter()
                    .filter(|c| !c.sent && op_of(c) == "OP_ExpUpdate")
                    .map(|c| c
                        .body
                        .iter()
                        .take(8)
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>())
                    .collect::<Vec<_>>()
            );
            eprintln!(
                "combatstats kills: {side} db exp {} factions {:?} kills {}",
                r.exp_db,
                r.factions,
                r.marks.len()
            );
        }
    }
    let all = |runs: &[CharRun]| runs.iter().flat_map(corpses).collect::<Vec<_>>();
    let (ka, kb) = (all(&p.cpp), all(&p.rust));
    t.note(
        cfg,
        "kills (corpses looked into)",
        ka.len().to_string(),
        kb.len().to_string(),
    );
    let deaths = |runs: &[CharRun]| runs.iter().map(kills_of).sum::<usize>();
    t.note(
        cfg,
        "kills (OP_Death with the player as the killer)",
        deaths(&p.cpp).to_string(),
        deaths(&p.rust).to_string(),
    );
    let (na, nb) = (ka.len() as u64, kb.len() as u64);
    for (k, chance) in [100, 50, 25, 10].iter().enumerate() {
        let c = |v: &[Corpse]| v.iter().filter(|c| c.items[k]).count() as u64;
        t.prop(
            cfg,
            &format!("{} held ({chance} % in the table)", LOOT_NAMES[k]),
            (c(&ka), c(&kb)),
            (na, nb),
        );
    }
    let delays = |runs: &[CharRun]| runs.iter().flat_map(respawn_delays).collect::<Vec<_>>();
    t.values(
        cfg,
        "seconds from a kill to the NPC's next spawn",
        &delays(&p.cpp),
        &delays(&p.rust),
    );
    let times = |runs: &[CharRun]| runs.iter().flat_map(kill_times).collect::<Vec<_>>();
    t.values(
        cfg,
        "seconds from the NPC's spawn to its death",
        &times(&p.cpp),
        &times(&p.rust),
    );
    let coin = |v: &[Corpse]| v.iter().map(|c| c.copper).collect::<Vec<_>>();
    t.values(cfg, "coin per corpse, copper", &coin(&ka), &coin(&kb));
    // experience and faction per kill: no dice in them, so equal within 2 %
    let per = |runs: &[CharRun], f: &dyn Fn(&CharRun) -> f64| {
        let (mut v, mut k) = (0.0, 0.0);
        for r in runs {
            v += f(r);
            k += kills_of(r) as f64;
        }
        v / k.max(1.0)
    };
    t.exact(
        cfg,
        "experience per kill (character_data.exp after camping)",
        per(&p.cpp, &|r| r.exp_db as f64 - exp_floor(40) as f64),
        per(&p.rust, &|r| r.exp_db as f64 - exp_floor(40) as f64),
        0.02,
    );
    let fac = |r: &CharRun| r.factions.iter().map(|(_, v)| *v as f64).sum::<f64>();
    t.exact(
        cfg,
        "faction change per kill (all faction values summed)",
        per(&p.cpp, &fac),
        per(&p.rust, &fac),
        0.02,
    );
    t.finish(p.secs, 3);
}
