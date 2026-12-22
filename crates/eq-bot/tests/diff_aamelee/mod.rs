//! The activated-AA differential scenarios: kind `aamelee`, one run per melee / hybrid class (the class is the run's `want_class`). A level 70 character of
//! the class owns every activatable AA of its class at the top rank (the last rank of an `aa_ability` whose rank
//! has a spell and no rank effects), with a target NPC (`Dummy`) in front of it and a group member next to it.
//! Each AA is activated by OP_AAAction (as the client's hotkey does, with the id of the top rank), the packets of
//! the next seconds are kept, and a second activation inside the recast is made and kept too. The same script runs
//! against the C++ and the Rust zone and the two windows of each AA are compared (`compare`).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use eq_bot::diff;
use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use mysql_async::prelude::Queryable;

/// One activatable AA at its top rank.
#[derive(Clone, Debug)]
pub struct Row {
    pub ability: u32,
    pub name: String,
    pub first_rank: u32,
    /// the id of the top rank: what the hotkey sends
    pub rank_id: u32,
    pub ranks: u32,
    pub charges: u32,
    pub spell: u32,
    pub spell_name: String,
    pub target_type: u32,
    pub good: bool,
    pub cast_time: u32,
    pub recast: u32,
    pub effects: String,
}

static ROWS: Mutex<BTreeMap<u32, Vec<Row>>> = Mutex::new(BTreeMap::new());

/// The scratch database and the table prefix of the stack that is running ("" for C++): the group member is made a GM
/// after its account exists.
static DB: Mutex<Option<(mysql_async::Pool, String)>> = Mutex::new(None);

pub fn set_db(db: &(mysql_async::Pool, String)) {
    *DB.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(db.clone());
}

/// The group member of the scenario, `second_bot` with the account made GM 250 before it enters: it nukes the buffs of
/// the character, of itself and of the Dummy before every AA (the character stays a player, as the AAs are meant to run).
async fn gm_member(cfg: Config, spec: &CharSpec) -> Result<(Bot, String), String> {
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
    let (pool, p) = DB
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .expect("diff_aamelee::set_db");
    let mut c = pool.get_conn().await.map_err(|e| format!("db: {e}"))?;
    c.query_drop(format!(
        "UPDATE {p}account SET status = 250 WHERE id = (SELECT account_id FROM {p}character_data WHERE name = '{}')",
        spec.name
    ))
    .await
    .map_err(|e| format!("b status: {e}"))?;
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
    Ok((b, spec.name))
}

/// What one AA left on the wire on one stack: the zone packets of the activation and of the second activation.
#[derive(Clone, Debug, Default)]
struct Window {
    /// the caster's entity id on this stack
    me: u32,
    first: Vec<diff::Entry>,
    second: Option<Vec<diff::Entry>>,
    /// the OP_Damage, OP_HPUpdate and OP_Death of the activation window with the time since the activation (ms), the
    /// Dummy's swings that `zone_rx` leaves out included: the reading aid of a FAIL (`AATIME`)
    timeline: Vec<String>,
}

static WINDOWS: Mutex<BTreeMap<(u32, bool), Vec<Window>>> = Mutex::new(BTreeMap::new());

/// The AAs of the class: top rank has a spell that exists and no rank effects (a passive is not activated), the
/// ability is enabled and the class bit (`1 << (class - 1)`) is set. `Origin`-like spells that leave the zone are kept
/// out (the bot would be gone for the rest of the list): they get a scenario of their own.
pub async fn load_rows(c: &mut mysql_async::Conn, class: u32) {
    let q = format!(
        "WITH RECURSIVE ch AS (\
           SELECT a.id aid, a.name, a.classes, a.charges, a.first_rank_id, r.id rid, r.next_id, r.spell, r.recast_time, 1 n \
             FROM aa_ability a JOIN aa_ranks r ON r.id = a.first_rank_id WHERE a.enabled = 1 \
           UNION ALL \
           SELECT ch.aid, ch.name, ch.classes, ch.charges, ch.first_rank_id, r.id, r.next_id, r.spell, r.recast_time, ch.n + 1 \
             FROM ch JOIN aa_ranks r ON r.id = ch.next_id) \
         SELECT t.aid, t.name, t.first_rank_id, t.rid, t.n, t.charges, t.spell, s.name, s.targettype, s.goodEffect, s.cast_time, \
                t.recast_time, \
                CONCAT_WS(',', {fx}) \
           FROM (SELECT * FROM ch WHERE next_id = -1 AND spell > 0) t JOIN spells_new s ON s.id = t.spell \
          WHERE (t.classes >> {sh}) & 1 = 1 \
            AND (SELECT COUNT(*) FROM aa_rank_effects e WHERE e.rank_id = t.rid) = 0 \
            AND NOT {leaves} \
          ORDER BY t.aid",
        fx = (1..=12)
            .map(|i| format!("IF(s.effectid{i} <> 254, s.effectid{i}, NULL)"))
            .collect::<Vec<_>>()
            .join(","),
        sh = class - 1,
        // the effects that move the character out of the zone: Gate, Teleport, Succor, Translocate, Teleport2, GateCastersBindpoint, GateToHomeCity, TeleporttoAnchor
        leaves = "(s.effectid1 IN (26, 83, 88, 100, 102, 104, 145, 309, 322, 437) OR s.effectid2 IN (26, 83, 88, 100, 102, 104, 145, 309, 322, 437) OR s.effectid3 IN (26, 83, 88, 100, 102, 104, 145, 309, 322, 437) OR s.effectid4 IN (26, 83, 88, 100, 102, 104, 145, 309, 322, 437) OR s.effectid5 IN (26, 83, 88, 100, 102, 104, 145, 309, 322, 437) OR s.effectid6 IN (26, 83, 88, 100, 102, 104, 145, 309, 322, 437) OR s.effectid7 IN (26, 83, 88, 100, 102, 104, 145, 309, 322, 437) OR s.effectid8 IN (26, 83, 88, 100, 102, 104, 145, 309, 322, 437) OR s.effectid9 IN (26, 83, 88, 100, 102, 104, 145, 309, 322, 437) OR s.effectid10 IN (26, 83, 88, 100, 102, 104, 145, 309, 322, 437) OR s.effectid11 IN (26, 83, 88, 100, 102, 104, 145, 309, 322, 437) OR s.effectid12 IN (26, 83, 88, 100, 102, 104, 145, 309, 322, 437))",
    );
    let rows: Vec<mysql_async::Row> = c.query(q).await.unwrap();
    let n = |r: &mysql_async::Row, i: usize| r.get::<i64, _>(i).unwrap_or(0) as u32;
    let t = |r: &mysql_async::Row, i: usize| r.get::<String, _>(i).unwrap_or_default();
    let v: Vec<Row> = rows
        .iter()
        .map(|r| Row {
            ability: n(r, 0),
            name: t(r, 1),
            first_rank: n(r, 2),
            rank_id: n(r, 3),
            ranks: n(r, 4),
            charges: n(r, 5),
            spell: n(r, 6),
            spell_name: t(r, 7),
            target_type: n(r, 8),
            good: n(r, 9) == 1,
            cast_time: n(r, 10),
            recast: n(r, 11),
            effects: t(r, 12),
        })
        .collect();
    eprintln!("diff_cpp aamelee: class {class}: {} AAs", v.len());
    ROWS.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(class, v);
}

fn class() -> u32 {
    super::AA_CLASS.load(std::sync::atomic::Ordering::SeqCst)
}

fn rows_of(class: u32) -> Vec<Row> {
    ROWS.lock()
        .unwrap()
        .get(&class)
        .cloned()
        .unwrap_or_default()
}

/// The character: level 70, the class, full mana and endurance, every skill trained, every AA at its top rank.
pub fn seed_sql(p: &str, name: &str) -> Vec<String> {
    let class = class();
    let mut v = vec![format!(
        "UPDATE {p}character_data SET level = 70, class = {class}, mana = 9999, endurance = 9999, cur_hp = 99999 WHERE name = '{name}'"
    )];
    // not the specializations (43 to 47): upstream resets them to 1 when more than one is above 50, at a time of its own
    for skill in (0..=77).filter(|s| !(43..=47).contains(s)) {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {skill}, 250 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    for r in rows_of(class).iter() {
        v.push(format!(
            "INSERT INTO {p}character_alternate_abilities (id, aa_id, aa_value, charges) \
             SELECT id, {}, {}, {} FROM {p}character_data WHERE name = '{name}'",
            r.first_rank, r.ranks, r.charges
        ));
    }
    v
}

/// ST_Self, the group types and the point-blank area types need no target; a beneficial single target goes on the
/// bot itself; the rest on the NPC.
fn target_of(r: &Row, me: u32, npc: u32) -> u32 {
    match r.target_type {
        3 | 6 | 40 | 41 | 45 | 44 | 4 => me,
        5 if r.good => me,
        _ => npc,
    }
}

pub(super) fn zone_rx(t: &[diff::Entry], npc: u16) -> Vec<diff::Entry> {
    t.iter()
        // the Dummy's own swings (0 damage, but a swing is a packet) when a taunt has it fight: a roll, not an AA effect
        .filter(|e| !(e.op == "OP_Damage" && e.body.len() > 4 && e.body[2..4] == npc.to_le_bytes()))
        .filter(|e| e.link == "zone" && !(e.sent && e.op != "OP_AAAction"))
        .filter(|e| !NOISE.contains(&e.op.as_str()))
        // a skill-up roll of the cast's skill (`CheckIncreaseSkill`): random on both stacks, in a different AA each run
        .filter(|e| e.op != "OP_SkillUpdate")
        // OP_ManaChange of a regen tic (keepcasting 1, no spell): when the tic falls is timing
        .filter(|e| {
            !(e.op == "OP_ManaChange"
                && e.body.len() >= 13
                && e.body[8..12] == [0; 4]
                && e.body[12] == 1)
        })
        // the OP_Buff duration of a hit counter buff (`SendBuffDurationPacket` from `Mob::BuffProcess`): the buff timer
        // sends it on its next 6 s pass, which a 2.5 s window catches or misses by phase, in either stack
        .filter(|e| !is_hit_buff_duration(e))
        // a buff of an earlier AA running out ("Your intensity fades.", spell_fades): when it ends is timing
        .filter(|e| {
            !(e.op == "OP_ColoredText"
                && e.body.get(4..).is_some_and(|t| {
                    let t = String::from_utf8_lossy(t);
                    t.trim_matches('\0').is_empty() || t.contains("fades") || t.contains("wear")
                }))
        })
        .cloned()
        .collect()
}

/// An RoF2 OP_Buff (`SpellBuffPacket_Struct`, 100 bytes) that is not a fade, of a buff with hits left (`num_hits` at 24,
/// the fade at 96 is 1): the duration packet of a hit counter buff. Only this packet is dropped: a fade (no hits) and an
/// OP_Buff of a buff without hits are compared.
fn is_hit_buff_duration(e: &diff::Entry) -> bool {
    let b = &e.body;
    e.op == "OP_Buff" && b.len() == 100 && b[24..28] != [0; 4] && b[96..100] != 1u32.to_le_bytes()
}

/// The buff pass's OP_Buff refresh of the AA's own buff on the caster (not a fade). `Mob::BuffProcess` sends it at the next
/// 6 s pass to a slot flagged `UpdateClient` (spell_effects.cpp:3875-3881): a buff with hit numbers or a lengthened one
/// (`Mob::AddBuff`, spells.cpp:3746-3753), or any buff in a slot whose flag an earlier one left behind when it was nuked
/// before its pass.
fn is_own_buff_refresh(e: &diff::Entry, spell: u32, me: u32) -> bool {
    let b = &e.body;
    e.op == "OP_Buff"
        && b.len() == 100
        && b[0..4] == me.to_le_bytes()
        && b[12..16] == spell.to_le_bytes()
        && b[96..100] != 1u32.to_le_bytes()
}

/// Whether the pass falls inside the window is the phase of the tic: a refresh that one stack's window has and the other's
/// has not is left out. Where both have it, it is compared, less the duration (the tics left). Two on one side and none on
/// the other stays a difference.
fn settle_own_refresh(
    a: &mut Vec<diff::Entry>,
    b: &mut Vec<diff::Entry>,
    spell: u32,
    me: [u32; 2],
) {
    let count = |t: &[diff::Entry], me| {
        t.iter()
            .filter(|e| is_own_buff_refresh(e, spell, me))
            .count()
    };
    match (count(a, me[0]), count(b, me[1])) {
        (1, 0) => a.retain(|e| !is_own_buff_refresh(e, spell, me[0])),
        (0, 1) => b.retain(|e| !is_own_buff_refresh(e, spell, me[1])),
        _ => {
            for (t, me) in [(a, me[0]), (b, me[1])] {
                for e in t.iter_mut() {
                    if is_own_buff_refresh(e, spell, me) {
                        e.body[16..20].fill(0);
                    }
                }
            }
        }
    }
}

/// The caster's own regen report: `Client::CheckManaEndUpdate` after the 2 s mana tic sends OP_ManaChange with keepcasting
/// 1 (carrying the spell being cast, if any). The 6 s tic that heals and ticks buffs falls in the same few seconds.
fn is_regen_report(e: &diff::Entry) -> bool {
    e.link == "zone" && !e.sent && e.op == "OP_ManaChange" && e.body.len() >= 13 && e.body[12] == 1
}

/// Wait for the next regen report of the caster (up to `limit`): the activation that follows starts just after a tic, so
/// its window of about 3 s holds none of its own, on either stack. False when none came (a class with no mana).
async fn wait_for_regen_tic(cap: &Capture, limit: Duration) -> bool {
    let from = cap.lock().unwrap().len();
    let end = tokio::time::Instant::now() + limit;
    while tokio::time::Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let seen = diff::trace(&cap.lock().unwrap()[from..])
            .iter()
            .any(is_regen_report);
        if seen {
            return true;
        }
    }
    false
}

/// A window longer than this cannot stay clear of a tic (the mana tic is 2 s, the other 6 s): its keepcasting 1 reports
/// are regen and are left out by content (coverage lost: a cost report that is keepcasting 1 as well; the cast's own
/// report is keepcasting 0).
const TIC_FREE_MS: u64 = 5500;

/// What the second activation (inside the recast) is compared on.
const SECOND_OPS: &[&str] = &[
    "OP_AAAction",
    "OP_SpecialMesg",
    "OP_SimpleMessage",
    "OP_FormattedMessage",
    "OP_BeginCast",
    "OP_Action",
    "OP_InterruptCast",
];

/// Packets that are no part of what an AA does (timing: movement; or the bot's own movement packets).
pub(super) const NOISE: &[&str] = &[
    "OP_ClientUpdate",
    "OP_SpawnAppearance",
    "OP_TimeOfDay",
    "OP_Weather",
    "OP_ZoneEntry",
    "OP_MobHealth",
    "OP_Animation",
    // the Dummy's target and hate state: when the zone's AI tic comes (timing)
    // food and drink tics
    "OP_Stamina",
    "OP_AggroMeterTargetInfo",
    "OP_AggroMeterUpdate",
    // the vitals of the group member and the target, sent by their regen tics (timing)
    "OP_MobManaUpdate",
    "OP_MobEnduranceUpdate",
    // the regen tics of the caster's own mana and endurance (the AA's cost is in the OP_ManaChange of its spell)
    "OP_ManaUpdate",
    "OP_EnduranceUpdate",
];

/// The activation: walk to the NPC, group with the second bot, then each AA in turn.
pub async fn step(
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<(), String> {
    let class = class();
    let rows = rows_of(class);
    let (b, name_b) = gm_member(cfg_b, spec).await?;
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
    let (home, npc_pos) = bot.with_model(|m| {
        let s = &m.spawns[&npc].info;
        ((m.me.x, m.me.y, m.me.z), (s.x, s.y, s.z, s.heading))
    });
    let rogue_like = class == 9;
    // a rogue stands behind the NPC (heading 0 = +y, clockwise toward +x), 3 units off
    let spot = if rogue_like {
        let a = (npc_pos.3 * 360.0 / 512.0).to_radians();
        (
            npc_pos.0 - 3.0 * a.sin(),
            npc_pos.1 - 3.0 * a.cos(),
            npc_pos.2,
        )
    } else {
        home
    };
    let mut windows = vec![];
    // does this class show regen tics at all (a warrior has no mana to regen: waiting for one would cost 7 s per AA)
    let mut tics = true;
    let id_b = b.with_model(|m| m.me.id);
    for (i, r) in rows.iter().enumerate() {
        // the buffs of the earlier AAs fade and refresh at the 6 s buff tic, whose phase is a stack's own: every AA starts
        // from none (the member, a GM, nukes them by target: the character, itself, the Dummy)
        for who in [me as u16, id_b, npc] {
            b.target_id(who);
            tokio::time::sleep(Duration::from_millis(350)).await;
            b.say("#nukebuffs");
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
        if let Err(e) = bot
            .move_to_and_wait(spot.0, spot.1, spot.2, Duration::from_secs(20))
            .await
        {
            eprintln!(
                "diff_cpp aamelee{class}: AA {i} {}: could not go to its spot: {e}",
                r.name
            );
        }
        bot.face(npc_pos.0, npc_pos.1);
        let t = target_of(r, me, u32::from(npc));
        bot.target_id(t as u16);
        tokio::time::sleep(Duration::from_millis(300)).await;
        // start just after a regen tic: the tics of the two stacks fall at their own phases, and a tic inside the window
        // is a mana report with the casting spell id, a buff tic (offset 19 of OP_BuffCreate), an HP update
        if tics {
            tics = wait_for_regen_tic(cap, Duration::from_secs(7)).await;
        }
        let start = cap.lock().unwrap().len();
        let t0 = std::time::Instant::now();
        bot.aa_activate(r.rank_id, t);
        let wait = 3000 + u64::from(r.cast_time);
        tokio::time::sleep(Duration::from_millis(wait)).await;
        let mid = cap.lock().unwrap().len();
        let timeline: Vec<String> = {
            let c = cap.lock().unwrap();
            let raw = &c[start..mid];
            diff::trace(raw)
                .iter()
                .zip(raw.iter().map(|x| x.at))
                .filter(|(e, _)| {
                    e.link == "zone"
                        && !e.sent
                        && matches!(e.op.as_str(), "OP_Damage" | "OP_HPUpdate" | "OP_Death")
                })
                .map(|(e, at)| {
                    let hex: String = e.body.iter().take(32).map(|x| format!("{x:02x}")).collect();
                    format!(
                        "+{} ms {} {hex}",
                        at.saturating_duration_since(t0).as_millis(),
                        e.op
                    )
                })
                .collect()
        };
        let first = zone_rx(&diff::trace(&cap.lock().unwrap()[start..mid]), npc)
            .into_iter()
            .filter(|e| !(wait > TIC_FREE_MS && is_regen_report(e)))
            .collect::<Vec<_>>();
        let second = if r.recast >= 10 {
            bot.aa_activate(r.rank_id, t);
            tokio::time::sleep(Duration::from_millis(1200)).await;
            let end = cap.lock().unwrap().len();
            // a refused activation is a message; regen tics and fades inside a second are no part of it
            Some(
                zone_rx(&diff::trace(&cap.lock().unwrap()[mid..end]), npc)
                    .into_iter()
                    .filter(|e| SECOND_OPS.contains(&e.op.as_str()))
                    .collect(),
            )
        } else {
            None
        };
        windows.push(Window {
            me,
            first,
            second,
            timeline,
        });
    }
    WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert((class, rust), windows);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let _ = b.camp(Duration::from_millis(300)).await;
    Ok(())
}

/// Ops whose bodies hold a roll (damage, health after it): only counted.
const COUNT_ONLY: &[&str] = &[
    "OP_Damage",
    "OP_HPUpdate",
    "OP_ExpUpdate",
    "OP_Death",
    "OP_DeleteSpawn",
    "OP_BecomeCorpse",
    "OP_SpecialMesg",
];

/// The tics left of each buff of an OP_BuffCreate / OP_TargetBuffs (RoF2: entity id, tic timer, all_buffs u8, count u16, then
/// per buff slot, spell, tics remaining, hits as u32 and the caster's name with its NUL): the 6 s tic that counts them
/// down falls at a phase of its own on each stack, and the window cannot be aligned to it (it sends nothing of its own), so
/// a buff shows one tic more or less. What the buff is, its slot and its hits are compared.
fn blank_buff_tics(body: &mut [u8]) {
    let Some(count) = body
        .get(9..11)
        .map(|c| usize::from(u16::from_le_bytes([c[0], c[1]])))
    else {
        return;
    };
    let mut at = 11;
    for _ in 0..count {
        if body.len() < at + 17 {
            return;
        }
        body[at + 8..at + 12].fill(0);
        let name = body[at + 16..].iter().position(|&b| b == 0);
        match name {
            Some(n) => at += 16 + n + 1,
            None => return,
        }
    }
}

/// Compare two windows: the ops that differ, one line each (empty = agree).
pub(super) fn compare(a: &[diff::Entry], b: &[diff::Entry]) -> Vec<String> {
    let (mut ta, mut tb) = (a.to_vec(), b.to_vec());
    for t in [&mut ta, &mut tb] {
        for e in t.iter_mut() {
            if COUNT_ONLY.contains(&e.op.as_str()) {
                e.body.clear();
            }
            if matches!(e.op.as_str(), "OP_BuffCreate" | "OP_TargetBuffs") {
                blank_buff_tics(&mut e.body);
            }
            // OP_AAAction the zone sends (SendAlternateAdvancementTimer: begin, ability, end): an expendable AA's
            // timer carries the wall clock of the run
            if e.op == "OP_AAAction" && !e.sent && e.body.len() >= 12 {
                e.body[8..12].fill(0);
            }
            // OP_RespondAA (SendAlternateAdvancementPoints): the 24 byte header, then (aa, value, charges) in the order
            // of the client's table, which upstream fills from an unordered map: compared as a set of the AAs that have a value
            if e.op == "OP_RespondAA" && e.body.len() > 24 {
                let mut rows: Vec<&[u8]> = e.body[24..]
                    .chunks(12)
                    .filter(|r| r.len() == 12 && r[4..8] != [0; 4])
                    .collect();
                rows.sort();
                let mut b = e.body[..24].to_vec();
                for r in rows {
                    b.extend_from_slice(r);
                }
                e.body = b;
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

/// The packets of the ops that differ, both sides, as hex (the first 64 bytes): the reading aid of a FAIL line.
fn detail(
    class: u32,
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
                let hex: String = e.body.iter().take(64).map(|x| format!("{x:02x}")).collect();
                eprintln!(
                    "AADETAIL aamelee{class} {} {which} {side} {} {hex}",
                    r.ability, e.op
                );
            }
        }
    }
}

/// A one-line sketch of what the C++ window holds, for the report.
pub(super) fn sketch(t: &[diff::Entry]) -> String {
    let mut c: BTreeMap<&str, usize> = BTreeMap::new();
    for e in t {
        *c.entry(e.op.as_str()).or_default() += 1;
    }
    c.iter()
        .map(|(k, n)| format!("{k}x{n}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The per-AA table (`AARESULT` lines, one per AA) and the failure when any AA differs.
pub fn asserts(class: u32, cpp_err: &Option<String>, rust_err: &Option<String>) {
    assert!(
        cpp_err.is_none(),
        "aamelee{class}: C++ scenario failed: {cpp_err:?}"
    );
    assert!(
        rust_err.is_none(),
        "aamelee{class}: Rust scenario failed: {rust_err:?}"
    );
    let rows = rows_of(class);
    let w = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cpp = w.get(&(class, false)).cloned().unwrap_or_default();
    let rust = w.get(&(class, true)).cloned().unwrap_or_default();
    assert_eq!(
        cpp.len(),
        rows.len(),
        "aamelee {class}: the C++ run stopped early"
    );
    assert_eq!(
        rust.len(),
        rows.len(),
        "aamelee {class}: the Rust run stopped early"
    );
    let mut failed = vec![];
    for (i, r) in rows.iter().enumerate() {
        let (mut a, mut b) = (cpp[i].first.clone(), rust[i].first.clone());
        settle_own_refresh(&mut a, &mut b, r.spell, [cpp[i].me, rust[i].me]);
        let mut d = compare(&a, &b);
        detail(class, r, "first", &a, &b, &d);
        if let (Some(a), Some(b)) = (&cpp[i].second, &rust[i].second) {
            let d2 = compare(a, b);
            detail(class, r, "second", a, b, &d2);
            d.extend(d2.into_iter().map(|x| format!("recast: {x}")));
        }
        let verdict = if d.is_empty() { "PASS" } else { "FAIL" };
        if !d.is_empty() {
            for (side, w) in [("C++", &cpp[i]), ("Rust", &rust[i])] {
                for l in &w.timeline {
                    eprintln!("AATIME aamelee{class} {} {side} {l}", r.ability);
                }
            }
        }
        eprintln!(
            "AARESULT aamelee{class} {} {:?} spell {} {:?} target {} recast {} fx [{}] {verdict} C++ [{}] second [{}] {}",
            r.ability,
            r.name,
            r.spell,
            r.spell_name,
            r.target_type,
            r.recast,
            r.effects,
            sketch(&cpp[i].first),
            cpp[i].second.as_deref().map(sketch).unwrap_or_default(),
            d.join(" | ")
        );
        if !d.is_empty() {
            failed.push(format!("{} {:?}: {}", r.ability, r.name, d.join(" | ")));
        }
    }
    assert!(
        failed.is_empty(),
        "aamelee {class}: AAs that differ:\n{}",
        failed.join("\n")
    );
}

#[cfg(test)]
mod tests {
    use super::{blank_buff_tics, is_hit_buff_duration, settle_own_refresh};
    use crate::diff;

    #[test]
    fn the_tics_of_every_buff_are_blanked_and_the_rest_stays() {
        let entry = |slot: u32, spell: u32, tics: u32, name: &[u8]| {
            let mut e = vec![];
            for v in [slot, spell, tics, 7] {
                e.extend(v.to_le_bytes());
            }
            e.extend(name);
            e.push(0);
            e
        };
        let mut body = vec![0u8; 9];
        body.extend(2u16.to_le_bytes());
        body.extend(entry(0, 6880, 133, b"Eqbotdiff"));
        body.extend(entry(1, 6881, 9, b""));
        body.push(0);
        let mut want = body.clone();
        want[19..23].fill(0);
        let second = 11 + 16 + 10 + 8;
        want[second..second + 4].fill(0);
        blank_buff_tics(&mut body);
        assert_eq!(body, want);
        // a cut packet is left alone, not a panic
        let mut short = vec![0u8; 12];
        short[9] = 3;
        blank_buff_tics(&mut short);
    }

    #[test]
    fn only_a_one_sided_refresh_of_the_casters_own_buff_is_left_out() {
        let op_buff = |me: u32, spell: u32, tics: u32, fade: u32| {
            let mut body = vec![0u8; 100];
            body[0..4].copy_from_slice(&me.to_le_bytes());
            body[12..16].copy_from_slice(&spell.to_le_bytes());
            body[16..20].copy_from_slice(&tics.to_le_bytes());
            body[96..100].copy_from_slice(&fade.to_le_bytes());
            diff::Entry {
                link: "zone",
                sent: false,
                op: "OP_Buff".into(),
                body,
            }
        };
        let settled = |a: &[diff::Entry], b: &[diff::Entry]| {
            let (mut a, mut b) = (a.to_vec(), b.to_vec());
            settle_own_refresh(&mut a, &mut b, 16995, [5, 6]);
            (a, b)
        };
        let (mine, theirs) = (op_buff(5, 16995, 99, 2), op_buff(6, 16995, 98, 2));
        let (a, b) = settled(std::slice::from_ref(&mine), &[]);
        assert!(a.is_empty() && b.is_empty());
        let (a, b) = settled(&[], std::slice::from_ref(&theirs));
        assert!(a.is_empty() && b.is_empty());
        // both sent it: kept, without the duration
        let (a, b) = settled(std::slice::from_ref(&mine), std::slice::from_ref(&theirs));
        assert_eq!((a.len(), b.len()), (1, 1));
        assert_eq!(a[0].body[16..20], [0; 4]);
        assert_eq!(a[0].body[16..], b[0].body[16..]);
        // two against none, a fade, another spell and another entity stay
        for other in [
            vec![mine.clone(), mine.clone()],
            vec![op_buff(5, 16995, 99, 1)],
            vec![op_buff(5, 6881, 99, 2)],
            vec![op_buff(7, 16995, 99, 2)],
        ] {
            assert_eq!(settled(&other, &[]).0.len(), other.len());
        }
    }

    #[test]
    fn only_the_duration_packet_of_a_hit_counter_buff_is_timing() {
        let op_buff = |hits: u32, fade: u32| {
            let mut body = vec![0u8; 100];
            body[24..28].copy_from_slice(&hits.to_le_bytes());
            body[96..100].copy_from_slice(&fade.to_le_bytes());
            diff::Entry {
                link: "zone",
                sent: false,
                op: "OP_Buff".into(),
                body,
            }
        };
        assert!(is_hit_buff_duration(&op_buff(4, 2)));
        assert!(!is_hit_buff_duration(&op_buff(0, 2)));
        assert!(!is_hit_buff_duration(&op_buff(4, 1)));
    }
}
