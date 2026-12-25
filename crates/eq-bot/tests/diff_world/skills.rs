//! The non-combat skills, by the real client opcodes, many attempts on each stack (DIFF_WORLD.md).
//!
//! Each (skill, skill value) is a group of bots of the skill's class. A bot tries the skill every time its reuse timer
//! allows (a skill with a long timer: once per login, the timers of the character are cleared between logins), and
//! every attempt is classified from what the zone sent back: success or failure (a message or a response packet), the
//! item or coin that came, and whether the skill went up (`OP_SkillUpdate`). The rates are compared between the
//! stacks (two-proportion test) and with what the C++ formulas give (a z-score over the attempts).

use super::stats::*;
use super::*;
use eq_bot::wire;
use eq_rof2::ops;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Hide,
    Sneak,
    Forage,
    Fish,
    Beg,
    Pick,
    Fd,
    Mend,
    Track,
    Bind,
    Sense,
    Alcohol,
}

pub struct Spec {
    pub kind: Kind,
    pub key: &'static str,
    pub class: u32,
    pub skill: u32,
    /// the `chancemodi` the C++ handler passes to CheckIncreaseSkill
    pub modi: i32,
    /// the reuse timer of the skill in seconds (whole seconds): the bot waits this long and a second more
    pub timer: u64,
    /// attempts per login (a long timer is cleared by the next login)
    pub per_login: usize,
    /// target NPC level (begging, pick pockets)
    pub npc_level: u32,
}

pub const SPECS: &[Spec] = &[
    Spec {
        kind: Kind::Hide,
        key: "hide",
        class: 9,
        skill: 29,
        modi: 5,
        timer: 7,
        per_login: 99,
        npc_level: 0,
    },
    Spec {
        kind: Kind::Sneak,
        key: "sneak",
        class: 9,
        skill: 42,
        modi: 5,
        timer: 6,
        per_login: 99,
        npc_level: 0,
    },
    Spec {
        kind: Kind::Beg,
        key: "begging",
        class: 9,
        skill: 67,
        modi: -10,
        timer: 8,
        per_login: 99,
        npc_level: 20,
    },
    Spec {
        kind: Kind::Pick,
        key: "pick pockets (level 10 NPC)",
        class: 9,
        skill: 48,
        modi: 5,
        timer: 8,
        per_login: 99,
        npc_level: 10,
    },
    Spec {
        kind: Kind::Pick,
        key: "pick pockets (level 40 NPC)",
        class: 9,
        skill: 48,
        modi: 5,
        timer: 8,
        per_login: 99,
        npc_level: 40,
    },
    Spec {
        kind: Kind::Pick,
        key: "pick pockets (level 66 NPC)",
        class: 9,
        skill: 48,
        modi: 5,
        timer: 8,
        per_login: 99,
        npc_level: 66,
    },
    Spec {
        kind: Kind::Fd,
        key: "feign death",
        class: 7,
        skill: 25,
        modi: 5,
        timer: 8,
        per_login: 99,
        npc_level: 0,
    },
    Spec {
        kind: Kind::Mend,
        key: "mend",
        class: 7,
        skill: 32,
        modi: 10,
        timer: 360,
        per_login: 1,
        npc_level: 0,
    },
    Spec {
        kind: Kind::Forage,
        key: "forage",
        class: 4,
        skill: 27,
        modi: 5,
        timer: 49,
        per_login: 1,
        npc_level: 0,
    },
    Spec {
        kind: Kind::Fish,
        key: "fishing",
        class: 1,
        skill: 55,
        modi: 5,
        timer: 10,
        per_login: 3,
        npc_level: 0,
    },
    Spec {
        kind: Kind::Bind,
        key: "bind wound",
        class: 1,
        skill: 9,
        modi: 5,
        timer: 10,
        per_login: 3,
        npc_level: 0,
    },
    Spec {
        kind: Kind::Alcohol,
        key: "alcohol tolerance",
        class: 1,
        skill: 66,
        modi: 25,
        timer: 0,
        per_login: 1,
        npc_level: 0,
    },
    Spec {
        kind: Kind::Sense,
        key: "sense heading",
        class: 1,
        skill: 40,
        modi: 0,
        timer: 0,
        per_login: 99,
        npc_level: 0,
    },
    Spec {
        kind: Kind::Track,
        key: "tracking",
        class: 4,
        skill: 53,
        modi: 15,
        timer: 0,
        per_login: 4,
        npc_level: 0,
    },
];

/// One bot of a group.
#[derive(Clone, Debug)]
pub struct Plan {
    pub idx: usize,
    pub spec: usize,
    /// 0 low, 1 high
    pub tier: usize,
    pub skill: u32,
    pub cap: u32,
    /// where the bot stands (and its NPC)
    pub x: f32,
    pub y: f32,
}

const LEVEL: u32 = 60;

pub fn plans(
    caps: &BTreeMap<usize, u32>,
    arena: &Arena,
    per_group: usize,
    only: &[String],
) -> Vec<Plan> {
    let mut v = vec![];
    for (si, sp) in SPECS.iter().enumerate() {
        if !only.is_empty() && !only.iter().any(|o| sp.key.starts_with(o.as_str())) {
            continue;
        }
        let cap = caps.get(&si).copied().unwrap_or(0);
        if cap < 8 {
            continue;
        }
        for tier in 0..2 {
            // a quarter and three quarters of what the class can have at this level
            let mut skill = if tier == 0 {
                (cap / 4).max(2)
            } else {
                cap * 3 / 4
            };
            if SPECS[si].kind == Kind::Pick && tier == 0 {
                // platinum is only taken from skill 125 (gold from 60) and an NPC has 9 gold, 9 silver and 9 copper to give
                // at most: a thief below that runs out of coin after a dozen steals
                skill = 130.min(cap);
            }
            for _ in 0..per_group {
                let idx = v.len();
                v.push(Plan {
                    idx,
                    spec: si,
                    tier,
                    skill,
                    cap,
                    x: arena.x + 8.0 * idx as f32,
                    y: arena.y + 40.0,
                });
            }
        }
    }
    v
}

/// What the scenario needs in the database: no other NPCs in the zone, one NPC per bot that wants a target, the loot
/// table with the coin, the fishing and bind wound items' rows are the stock ones.
pub fn prep(arena: &Arena, plans: &[Plan]) -> Vec<String> {
    let mut q = arena_head(&arena.short);
    q.extend([
        // Sense Heading trains on every use
        "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Skills:TrainSenseHeading', 'true')".into(),
        // a loot table with plenty of coin: a thief takes some and the NPC has more
        "INSERT INTO loottable (id, name, mincash, maxcash, avgcoin) VALUES (99990001, 'diffworld', 999999, 999999, 0)".into(),
        // a loot table without a loot drop is not loaded at all (Zone::LoadLootTables returns before the cash is kept): one
        // drop that never drops anything
        "INSERT INTO lootdrop (id, name) VALUES (99990001, 'diffworld')".into(),
        "INSERT INTO lootdrop_entries (lootdrop_id, item_id, chance) VALUES (99990001, 13019, 0)".into(),
        "INSERT INTO loottable_entries (loottable_id, lootdrop_id, multiplier, droplimit, mindrop, probability) VALUES (99990001, 99990001, 1, 0, 0, 0)".into(),
    ]);
    // the zone's forage and fishing rows (the stock zone has none): a table pick comes from these, weighted by chance, and
    // only the rows whose level is within the skill
    let z = arena.zone_id;
    for (item, level, chance) in [(13015, 0, 1), (13020, 0, 3), (13022, 100, 6)] {
        q.push(format!(
            "INSERT INTO forage (zoneid, Itemid, level, chance) VALUES ({z}, {item}, {level}, {chance})"
        ));
    }
    for (item, level, chance) in [(13021, 0, 1), (13050, 0, 2), (13049, 100, 3)] {
        q.push(format!(
            "INSERT INTO fishing (zoneid, Itemid, skill_level, chance, npc_id, npc_chance) VALUES ({z}, {item}, {level}, {chance}, 0, 0)"
        ));
    }
    for p in plans {
        let sp = &SPECS[p.spec];
        if matches!(sp.kind, Kind::Beg | Kind::Pick) {
            q.extend(npc_rows(
                p.idx,
                &format!("Wn{}", letters(p.idx)),
                sp.npc_level,
                (p.x, p.y + 4.0, arena.z),
                (640000, 0),
                99990001,
            ));
        }
        if sp.kind == Kind::Pick {
            // 5 in 100 attempts are noticed and the NPC hates the thief: a level 40 one killed it, and a dead thief's
            // attempts get no answer (special ability 39, DisableMelee, on both servers)
            q.push(format!(
                "UPDATE npc_types SET special_abilities = '39,1' WHERE id = {}",
                99_990_001 + p.idx
            ));
        }
    }
    q
}

#[test]
fn what_came_is_judged_on_the_successes_only() {
    // `fails` of 32 attempts came to nothing, the rest gave `coin` (type * 1000) 1..=8
    let side = |coin: i64, fails: usize| {
        let recs = (0..32)
            .map(|i| Rec {
                ok: Some(i >= fails),
                tag: if i < fails {
                    0
                } else {
                    coin + (i % 8) as i64 + 1
                },
                ..Default::default()
            })
            .collect::<Vec<_>>();
        Results::from([((3, 1), recs)])
    };
    // a success rate alone is two_prop's to judge (23 of 32 against 32 of 32 is chance at this ALPHA)
    let bad = compare(&side(1000, 9), &side(1000, 0));
    assert!(bad.is_empty(), "{bad:?}");
    // gold where the other gives platinum
    let bad = compare(&side(1000, 3), &side(2000, 3));
    assert!(bad.iter().any(|b| b.contains("what came")), "{bad:?}");
}

#[test]
fn a_pick_pocket_target_cannot_kill_the_thief() {
    let arena = Arena {
        short: "arena".into(),
        zone_id: 1,
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    let caps = (0..SPECS.len()).map(|i| (i, 200)).collect();
    let plans = plans(&caps, &arena, 2, &["pick".into()]);
    let q = prep(&arena, &plans);
    assert!(!plans.is_empty());
    for p in &plans {
        let id = format!("WHERE id = {}", 99_990_001 + p.idx);
        assert!(
            q.iter()
                .any(|s| s.contains("special_abilities = '39,1'") && s.ends_with(&id)),
            "{id}"
        );
    }
}

fn letters(i: usize) -> String {
    let l = |d: usize| (b'a' + (d % 26) as u8) as char;
    format!("{}{}x", l(i), l(i / 26))
}

/// The rows of one bot before it enters: level, place, the skill, no timers, the items it needs.
fn seed(plan: &Plan, arena: &Arena, p: &str, name: &str) -> Vec<String> {
    let sp = &SPECS[plan.spec];
    let cid = format!("(SELECT id FROM {p}character_data WHERE name = '{name}')");
    let hp = if matches!(sp.kind, Kind::Bind | Kind::Mend) {
        50
    } else {
        999_999
    };
    let mut v = vec![
        format!(
            "UPDATE {p}character_data SET level = {LEVEL}, cur_hp = {hp}, mana = 9999, endurance = 9999, zone_id = {}, zone_instance = 0, \
             x = {}, y = {}, z = {}, heading = 0 WHERE name = '{name}'",
            arena.zone_id, plan.x, plan.y, arena.z
        ),
        format!("DELETE FROM {p}timers WHERE char_id = {cid}"),
        format!("DELETE FROM {p}character_skills WHERE id = {cid}"),
        format!(
            "INSERT INTO {p}character_skills (id, skill_id, value) SELECT {cid}, {}, {}",
            sp.skill, plan.skill
        ),
        format!("DELETE FROM {p}inventory WHERE character_id = {cid}"),
    ];
    match sp.kind {
        Kind::Fish => {
            // a fishing pole in the primary hand and twenty bait in the first bag slot
            v.push(format!("INSERT INTO {p}inventory (character_id, slot_id, item_id, charges) SELECT {cid}, 13, 13100, 1"));
            v.push(format!("INSERT INTO {p}inventory (character_id, slot_id, item_id, charges) SELECT {cid}, 23, 13106, 20"));
        }
        Kind::Alcohol => {
            v.push(format!(
                "UPDATE {p}character_data SET intoxication = 0 WHERE name = '{name}'"
            ));
            v.push(format!("INSERT INTO {p}inventory (character_id, slot_id, item_id, charges) SELECT {cid}, 23, 2441, 20"));
        }
        Kind::Bind => {
            v.push(format!("INSERT INTO {p}inventory (character_id, slot_id, item_id, charges) SELECT {cid}, 23, (SELECT MIN(id) FROM items WHERE itemtype = 18 AND stackable = 1 AND name LIKE '%Bandage%'), 20"));
        }
        _ => {}
    }
    v
}

/// One classified attempt.
#[derive(Clone, Debug, Default)]
pub struct Rec {
    /// success (None: the zone refused, or nothing came back in the time)
    pub ok: Option<bool>,
    /// the item id, the coin (type * 1000 + amount), the hit points healed, the list size
    pub tag: i64,
    /// the skill value the roll used (the C++ formulas say which: before or after the skill-up)
    pub skill: u32,
    /// the probability of `ok` from the C++ formula (None: not a rate)
    pub p: Option<f64>,
    /// the skill went up; the probability it had
    pub up: bool,
    pub p_up: f64,
    /// extra text for a difference (the message ids)
    pub note: String,
    /// the bytes after the skill and its value in the OP_SkillUpdate (RoF2 adds 01 50 88 36)
    pub up_tail: Vec<u8>,
    /// the same skill used again at once: refused with "Ability recovery time not yet met."
    pub refused_again: Option<bool>,
}

/// `CheckIncreaseSkill`: the chance of a skill-up at `skill` with `modi` (rules at their defaults), as a probability
/// of `Real(0, 99) < chance`.
pub fn p_skill_up(skill: u32, cap: u32, modi: i32) -> f64 {
    if skill >= cap {
        return 0.0;
    }
    let (max, min) = (25.0, 2.0);
    let chance = if max + modi as f64 - min <= min {
        min
    } else {
        (max - min + modi as f64) * 0.99f64.powi(skill as i32) + min
    };
    (chance / 99.0).min(1.0)
}

struct State {
    skill: u32,
    sneaking: bool,
    /// which way the last step went
    flip: bool,
}

fn op_names(pk: &[(String, Vec<u8>)]) -> String {
    let mut m = BTreeMap::<&str, usize>::new();
    for (n, _) in pk {
        *m.entry(n.as_str()).or_default() += 1;
    }
    format!("{m:?}")
}

fn has_refusal(pk: &[(String, Vec<u8>)]) -> bool {
    pk.iter()
        .any(|(n, b)| n == "OP_SpecialMesg" && String::from_utf8_lossy(b).contains("recovery time"))
}

/// Send the client's opcode for the skill (`me` is the bot's entity id, `npc` its target).
fn send_action(bot: &Bot, sp: &Spec, me: u16, npc: Option<u16>) {
    match sp.kind {
        Kind::Hide => bot.send_raw(ops::OP_Hide, vec![]),
        Kind::Sneak => bot.send_raw(ops::OP_Sneak, vec![]),
        Kind::Fd => bot.send_raw(ops::OP_FeignDeath, vec![]),
        Kind::Mend => bot.send_raw(ops::OP_Mend, vec![]),
        Kind::Forage => bot.send_raw(ops::OP_Forage, vec![]),
        Kind::Fish => bot.send_raw(ops::OP_Fishing, vec![]),
        Kind::Sense => bot.send_raw(ops::OP_SenseHeading, vec![]),
        Kind::Alcohol => {
            // the client drinks and then deletes the bottle: DeleteItem_Struct from slot 23 (the first bag slot), one
            let mut b = Vec::with_capacity(28);
            for v in [0i16, 0, 23, -1, -1, 0, -1, 0, -1, -1, -1, 0] {
                b.extend(v.to_le_bytes());
            }
            b.extend(1u32.to_le_bytes());
            bot.send_raw(ops::OP_DeleteItem, b);
        }
        Kind::Track => bot.send_raw(ops::OP_Track, vec![]),
        Kind::Beg => bot.send_raw(ops::OP_Begging, vec![0; 20]),
        Kind::Pick => {
            let mut b = vec![0u8; 18];
            b[0..4].copy_from_slice(&u32::from(npc.unwrap_or(0)).to_le_bytes());
            b[4..8].copy_from_slice(&u32::from(me).to_le_bytes());
            bot.send_raw(ops::OP_PickPocket, b);
        }
        Kind::Bind => {
            let mut b = vec![0u8; 8];
            b[0..2].copy_from_slice(&me.to_le_bytes());
            bot.send_raw(ops::OP_Bind_Wound, b);
        }
    }
}

/// Do one attempt of `plan`'s skill and say what came of it.
async fn attempt(bot: &Bot, cap: &Capture, plan: &Plan, st: &mut State, npc: Option<u16>) -> Rec {
    let sp = &SPECS[plan.spec];
    let before = st.skill;
    let mut rec = Rec {
        skill: before,
        ..Default::default()
    };
    // how long the zone gets to answer
    let wait = match sp.kind {
        Kind::Fish => Duration::from_secs(20),
        Kind::Bind => Duration::from_secs(13),
        Kind::Sense => Duration::from_millis(400),
        _ => Duration::from_millis(1500),
    };
    if let Some(n) = npc {
        bot.target_id(n);
        eq_bot::time::sleep(Duration::from_millis(300)).await;
    }
    let me = bot.with_model(|m| m.me.id);
    if sp.kind == Kind::Hide {
        // `hidden` stays set after a hide that worked and a failed one still says "you have hidden yourself": a step
        // clears it (Handle_OP_ClientUpdate, a change of x or y), so every try starts unhidden
        let (x, y, z) = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
        st.flip = !st.flip;
        let _ = bot
            .move_to_and_wait(
                if st.flip { x + 3.0 } else { x - 3.0 },
                y,
                z,
                Duration::from_secs(3),
            )
            .await;
        eq_bot::time::sleep(Duration::from_millis(300)).await;
    }
    let from = cap_len(cap);
    send_action(bot, sp, me, npc);
    // the outcome packets: wait for them (fishing and bind wound take seconds)
    let t0 = eq_clock::Instant::now();
    let mut pk;
    loop {
        eq_bot::time::sleep(Duration::from_millis(250)).await;
        pk = received(cap, from);
        let done = match sp.kind {
            Kind::Fish => string_ids(&pk)
                .iter()
                .any(|i| matches!(i, 168 | 169 | 170 | 171 | 172 | 421 | 160 | 161 | 162)),
            Kind::Bind => pk.iter().any(|(n, b)| {
                n == "OP_Bind_Wound" && b.len() >= 6 && u16::from_le_bytes([b[4], b[5]]) == 1
            }),
            _ => false,
        };
        if done || t0.elapsed() >= wait {
            break;
        }
    }
    if matches!(sp.kind, Kind::Bind | Kind::Fish) {
        // a second for what follows the message (the hit points, the pole)
        eq_bot::time::sleep(Duration::from_millis(800)).await;
        pk = received(cap, from);
    }
    let ups: Vec<u32> = skill_updates(&pk)
        .iter()
        .filter(|(s, _)| *s == sp.skill)
        .map(|(_, v)| *v)
        .collect();
    let after = ups.last().copied().unwrap_or(before);
    rec.up = !ups.is_empty();
    rec.up_tail = pk
        .iter()
        .find(|(n, b)| {
            n == "OP_SkillUpdate"
                && b.len() > 8
                && u32::from_le_bytes(b[0..4].try_into().unwrap()) == sp.skill
        })
        .map(|(_, b)| b[8..].to_vec())
        .unwrap_or_default();
    rec.p_up = p_skill_up(before, plan.cap, sp.modi);
    st.skill = after;
    let ids = string_ids(&pk);
    let texts: Vec<String> = pk
        .iter()
        .filter(|(n, _)| n == "OP_SpecialMesg")
        .map(|(_, b)| {
            String::from_utf8_lossy(b)
                .chars()
                .filter(|c| c.is_ascii_graphic() || *c == ' ')
                .collect::<String>()
        })
        .collect();
    rec.note = format!("{ids:?} {texts:?}");
    if ids.is_empty() && texts.is_empty() {
        let (there, dead, target) = bot.with_model(|m| {
            (
                npc.is_some_and(|n| m.spawns.contains_key(&n)),
                npc.is_some_and(|n| m.dead.contains_key(&n)),
                m.target,
            )
        });
        rec.note = format!(
            "ops {} (npc {npc:?} in the model {there}, dead {dead}, my target {target:?})",
            op_names(&pk)
        );
    }
    if has_refusal(&pk) {
        rec.note = format!("refused {}", rec.note);
        return rec;
    }
    match sp.kind {
        Kind::Hide => {
            rec.ok = if ids.contains(&346) {
                Some(true)
            } else if ids.contains(&345) {
                Some(false)
            } else {
                None
            };
            rec.p = Some(((before as f64 / 250.0 + 0.25) * 100.0).min(100.0) / 100.0);
        }
        Kind::Sneak => {
            // a second use while sneaking stops it (and says 348): not a roll to count
            if st.sneaking {
                st.sneaking = false;
                rec.note = format!("stop {}", rec.note);
                return Rec {
                    up: false,
                    p_up: 0.0,
                    ..rec
                };
            }
            rec.ok = if ids.contains(&347) {
                Some(true)
            } else if ids.contains(&348) {
                Some(false)
            } else {
                None
            };
            st.sneaking = rec.ok == Some(true);
            rec.skill = after;
            rec.p = Some(((after as f64 / 300.0 + 0.25) * 100.0).min(100.0) / 100.0);
        }
        Kind::Fd => {
            // success is silence, a failure says "has fallen to the ground" (1456) to everyone near
            // everyone within 200 units hears a failure, with the name of the one who failed first: only mine count
            let mine = bot.with_model(|m| m.me.name.clone());
            let says = |who: &str| {
                pk.iter().any(|(n, b)| {
                    n == "OP_FormattedMessage"
                        && b.len() > 12
                        && u32::from_le_bytes(b[4..8].try_into().unwrap()) == 1456
                        && formatted_args(b).first().is_some_and(|a| a == who)
                })
            };
            rec.ok = Some(!says(&mine));
            let heard = pk
                .iter()
                .filter(|(n, b)| {
                    n == "OP_FormattedMessage"
                        && b.len() > 12
                        && u32::from_le_bytes(b[4..8].try_into().unwrap()) == 1456
                })
                .count();
            rec.tag = heard as i64;
            let s = before;
            let total = if s > 100 { 100 + (s - 100) / 2 } else { s };
            rec.p = Some(f64::from(total.min(160)) / 160.0);
        }
        Kind::Mend => {
            rec.ok = if ids.contains(&349) || ids.contains(&350) {
                Some(true)
            } else if ids.contains(&351) || ids.contains(&352) {
                Some(false)
            } else {
                None
            };
            rec.p = Some(f64::from(before.min(200)) / 200.0);
            rec.tag = ids
                .iter()
                .find(|i| (349..=352).contains(*i))
                .copied()
                .unwrap_or(0) as i64;
        }
        Kind::Forage => {
            rec.ok = if ids.contains(&155) {
                Some(false)
            } else if ids.iter().any(|i| (150..=154).contains(i)) {
                Some(true)
            } else {
                None
            };
            rec.p = Some(f64::from(before.min(200)) / 200.0);
            rec.tag = pk
                .iter()
                .filter(|(n, b)| {
                    n == "OP_ItemPacket" && wire::u32_at(b, 0).is_some_and(|t| t == 103 || t == 106)
                })
                .flat_map(|(_, b)| wire::item_refs(&b[4..]))
                .find(|r| r.slot_type == 0 && r.slot == 33)
                .map_or(0, |r| i64::from(r.item_id));
        }
        Kind::Fish => {
            let caught = ids.iter().any(|i| matches!(i, 170 | 421));
            rec.ok = if caught {
                Some(true)
            } else if ids.iter().any(|i| matches!(i, 168 | 171 | 172)) {
                Some(false)
            } else {
                None
            };
            let fs = if before > 100 {
                100 + (before - 100) / 2
            } else {
                before
            };
            rec.p = Some(f64::from(fs.min(176)) / 176.0);
            // what came: the outcome message and, for a catch, the item
            rec.tag = pk
                .iter()
                .filter(|(n, b)| {
                    n == "OP_ItemPacket" && wire::u32_at(b, 0).is_some_and(|t| t == 103 || t == 106)
                })
                .flat_map(|(_, b)| wire::item_refs(&b[4..]))
                .find(|r| r.slot_type == 0 && r.slot == 33)
                .map_or(0, |r| i64::from(r.item_id));
            if ids.contains(&169) {
                rec.note = format!("pole broke {}", rec.note);
            }
        }
        Kind::Beg => {
            let r = pk.iter().find(|(n, b)| n == "OP_Begging" && b.len() >= 20);
            if let Some((_, b)) = r {
                let (res, amt) = (
                    u32::from_le_bytes(b[12..16].try_into().unwrap()),
                    u32::from_le_bytes(b[16..20].try_into().unwrap()),
                );
                rec.ok = Some(matches!(res, 3 | 4));
                rec.tag = i64::from(res) * 1000 + i64::from(amt);
            }
            // my level 60 against a level 20 NPC: ChanceToAttack is Int(0, 15); one roll 0..100 decides both
            let b = (before as f32 / 700.0 + 0.15) * 100.0;
            let mut ok = 0.0;
            for a in 0..=15 {
                for rc in 0..=100 {
                    if rc >= a && (rc as f32) < b {
                        ok += 1.0;
                    }
                }
            }
            rec.p = Some(ok / (16.0 * 101.0));
        }
        Kind::Pick => {
            let r = pk
                .iter()
                .find(|(n, b)| n == "OP_PickPocket" && b.len() >= 20);
            if let Some((_, b)) = r {
                let (ty, coin) = (
                    u32::from_le_bytes(b[12..16].try_into().unwrap()),
                    u32::from_le_bytes(b[16..20].try_into().unwrap()),
                );
                rec.ok = Some((1..=4).contains(&ty));
                rec.tag = i64::from(ty) * 1000 + i64::from(coin);
            }
            // the skill-up check comes first: the roll uses the skill after it
            rec.skill = after;
            let c = (after * 100 / (5 * sp.npc_level + 5)) as f64;
            // an NPC more than 5 levels above the thief ("You are too inexperienced to pick pocket this target") is
            // refused before any roll
            rec.p = Some(if sp.npc_level > LEVEL + 5 {
                0.0
            } else {
                0.95 * (c.min(100.0) / 100.0)
            });
        }
        Kind::Track => {
            // the list: (name, level, npc) of the entries, as one number for the table and the text for a difference
            let list = pk
                .iter()
                .find(|(n, _)| n == "OP_Track")
                .map(|(_, b)| track_list(b))
                .unwrap_or_default();
            // the players in the zone come and go: only the NPCs are the same on both stacks
            let list: Vec<_> = list.into_iter().filter(|e| e.2 != 0).collect();
            rec.ok = Some(!list.is_empty());
            rec.tag = list.len() as i64;
            rec.note = format!("{list:?}");
        }
        Kind::Bind => {
            let done = pk.iter().any(|(n, b)| {
                n == "OP_Bind_Wound" && b.len() >= 6 && u16::from_le_bytes([b[4], b[5]]) == 1
            });
            rec.ok = Some(done);
            // the first hit point update about me after the bandages came off
            let hp: Vec<u32> = pk
                .iter()
                .filter(|(n, _)| n == "OP_HPUpdate")
                .filter_map(|(_, b)| wire::hp_update(b))
                .filter(|(id, _, _)| *id == me)
                .map(|(_, cur, _)| cur)
                .collect();
            rec.tag =
                hp.last().copied().unwrap_or(0) as i64 - hp.first().copied().unwrap_or(0) as i64;
            rec.note = format!("hp {hp:?} {}", rec.note);
        }
        Kind::Sense => {
            rec.ok = Some(rec.up);
        }
        Kind::Alcohol => {
            // the skill after the skill-up: the intoxication it adds is read from the database when the bot is gone
            rec.ok = Some(true);
            rec.tag = i64::from(after);
        }
    }
    // the same thing again at once: the reuse timer says no ("Ability recovery time not yet met.")
    if matches!(
        sp.kind,
        Kind::Hide | Kind::Sneak | Kind::Fd | Kind::Mend | Kind::Forage | Kind::Beg | Kind::Pick
    ) && rec.ok.is_some()
    {
        let again = cap_len(cap);
        send_action(bot, sp, me, npc);
        eq_bot::time::sleep(Duration::from_millis(900)).await;
        rec.refused_again = Some(has_refusal(&received(cap, again)));
    }
    rec
}

/// The arguments of an OP_FormattedMessage body: {i32 0, i32 string id, i32 type, args each ended by a NUL}.
pub fn formatted_args(b: &[u8]) -> Vec<String> {
    b.get(12..)
        .unwrap_or(&[])
        .split(|c| *c == 0)
        .filter(|a| !a.is_empty())
        .map(|a| String::from_utf8_lossy(a).to_string())
        .collect()
}

/// OP_Track body (RoF2): u16 count, then per entry u32 id, f32 distance, u8 level, u8 is_npc, name, u8 pet, u8 merc.
pub fn track_list(b: &[u8]) -> Vec<(String, u8, u8)> {
    let mut out = vec![];
    if b.len() < 2 {
        return out;
    }
    let n = u16::from_le_bytes([b[0], b[1]]) as usize;
    let mut i = 2;
    for _ in 0..n {
        if i + 10 > b.len() {
            break;
        }
        let (lvl, npc) = (b[i + 8], b[i + 9]);
        i += 10;
        let end = b[i..]
            .iter()
            .position(|&c| c == 0)
            .map_or(b.len(), |e| i + e);
        let name = String::from_utf8_lossy(&b[i..end])
            .trim_end_matches(|c: char| c.is_ascii_digit())
            .to_string();
        i = end + 1 + 2;
        out.push((name, lvl, npc));
    }
    out.sort();
    out
}

/// One bot for `secs`: login, attempts as the timers allow, drop, clear the timers (the next login), again.
async fn run_bot(side: Side, plan: Plan, secs: u64) -> Vec<Rec> {
    let sp = &SPECS[plan.spec];
    let end = eq_clock::Instant::now() + Duration::from_secs(secs);
    let mut out = vec![];
    let arena = side.arena.clone();
    let mut fails = 0;
    while eq_clock::Instant::now() < end && fails < 3 {
        let pl = plan.clone();
        let ar = arena.clone();
        let (mut bot, cap) = match enter(&side, plan.idx, sp.class, &move |p, name| {
            seed(&pl, &ar, p, name)
        })
        .await
        {
            Ok(x) => x,
            Err(e) => {
                eprintln!("diff_world skills {} bot {}: {e}", side.name(), plan.idx);
                fails += 1;
                continue;
            }
        };
        let _ = &mut bot;
        let npc = if matches!(sp.kind, Kind::Beg | Kind::Pick) {
            let nm = format!("Wn{}", letters(plan.idx));
            bot.wait_until(|m| m.spawn_by_name(&nm).is_some(), Duration::from_secs(20))
                .await
                .ok();
            bot.with_model(|m| m.spawn_by_name(&nm).map(|s| s.info.id as u16))
        } else {
            None
        };
        eq_bot::time::sleep(Duration::from_secs(1)).await;
        let mut st = State {
            skill: plan.skill,
            sneaking: false,
            flip: false,
        };
        let mut n = 0;
        let had = out.len();
        while n < sp.per_login && eq_clock::Instant::now() < end {
            let rec = attempt(&bot, &cap, &plan, &mut st, npc).await;
            out.push(rec);
            n += 1;
            // three answers in a row missing: the bot's link to the zone is gone (a busy zone, many bots): log in again
            let len = out.len();
            if len >= 3
                && out[len - 3..]
                    .iter()
                    .all(|r| r.ok.is_none() && r.note.starts_with("ops"))
            {
                break;
            }
            if matches!(sp.kind, Kind::Fish)
                && out.last().is_some_and(|r| r.note.contains("pole broke"))
            {
                break;
            }
            if n < sp.per_login {
                eq_bot::time::sleep(Duration::from_secs(if sp.timer > 0 {
                    sp.timer + 2
                } else {
                    1
                }))
                .await;
            }
        }
        drop(bot);
        // linkdead (2 s) and the save of the character
        eq_bot::time::sleep(Duration::from_secs(5)).await;
        if sp.kind == Kind::Alcohol
            && out.len() > had
            && let Some(r) = out.last_mut()
        {
            // SetIntoxication(GetIntoxication() + inc), inc = (270 - tolerance) * 0.111111108 + 10, kept in 0..=200
            let tol = r.tag as f64;
            let inc = (((270.0 - tol) * 0.111_111_108 + 10.0) as i16).max(1);
            let want = i64::from(inc.min(200));
            if let Ok(mut c) = side.db.0.get_conn().await {
                // the save of a camped character can come late on a busy zone: a second look at a zero
                let mut got: Option<i64> = None;
                for _ in 0..3 {
                    got = c
                        .query_first(format!(
                            "SELECT intoxication FROM {}character_data WHERE name = '{}'",
                            side.db.1,
                            bot_names(plan.idx).1
                        ))
                        .await
                        .ok()
                        .flatten();
                    if got != Some(0) {
                        break;
                    }
                    eq_bot::time::sleep(Duration::from_secs(3)).await;
                }
                r.note = format!("intoxication {got:?}, expected {want}");
                // a tic of the zone takes one off every six seconds
                r.tag = got.map_or(99, |g| g - want);
            }
        }
    }
    out
}

pub type Results = BTreeMap<(usize, usize), Vec<Rec>>;

/// All the groups at once.
pub async fn drive(side: Side, plans: Vec<Plan>, secs: u64) -> Results {
    let mut hs = vec![];
    for p in plans {
        let key = (p.spec, p.tier);
        let s = side.clone();
        hs.push((key, tokio::spawn(run_bot(s, p, secs))));
    }
    let mut out = Results::new();
    for (k, h) in hs {
        out.entry(k)
            .or_default()
            .extend(h.await.unwrap_or_default());
    }
    out
}

/// What each class can have of the skill at the level the bots are at.
pub async fn caps(c: &mut mysql_async::Conn) -> BTreeMap<usize, u32> {
    let mut m = BTreeMap::new();
    for (i, sp) in SPECS.iter().enumerate() {
        let cap: Option<u32> = c
            .query_first(format!("SELECT cap FROM skill_caps WHERE class_id = {} AND skill_id = {} AND level = {LEVEL}", sp.class, sp.skill))
            .await
            .unwrap();
        m.insert(i, cap.unwrap_or(0));
    }
    m
}

/// z of `k` successes against the probabilities `ps`.
fn z_of(k: usize, ps: &[f64]) -> f64 {
    let (mu, var): (f64, f64) = (ps.iter().sum(), ps.iter().map(|p| p * (1.0 - p)).sum());
    if var <= 0.0 {
        0.0
    } else {
        (k as f64 - mu) / var.sqrt()
    }
}

/// The table of the run and the rows that differ.
pub fn compare(cpp: &Results, rust: &Results) -> Vec<String> {
    let mut bad = vec![];
    // the OP_SkillUpdate the zone sends for a skill-up (the client makes "You have become better at ..." of it): the
    // same bytes on both stacks
    let tails = |r: &Results| {
        let mut t = std::collections::BTreeSet::new();
        for rec in r.values().flatten().filter(|x| x.up) {
            t.insert(rec.up_tail.clone());
        }
        t
    };
    eprintln!(
        "SKILL OP_SkillUpdate tails: C++ {:?}, Rust {:?}",
        tails(cpp),
        tails(rust)
    );
    if tails(cpp) != tails(rust) {
        bad.push(format!(
            "OP_SkillUpdate bytes after the value differ: C++ {:?}, Rust {:?}",
            tails(cpp),
            tails(rust)
        ));
    }
    // a feign death that failed is heard by everyone within 200 units (message 1456): the bots of the other skills
    // heard some on a stack that sends it to those near
    let heard = |r: &Results| {
        r.iter()
            .filter(|(k, _)| SPECS[k.0].kind != Kind::Fd)
            .flat_map(|(_, v)| v.iter())
            .filter(|r| r.note.contains("1456"))
            .count()
    };
    let fails = |r: &Results| {
        r.iter()
            .filter(|(k, _)| SPECS[k.0].kind == Kind::Fd)
            .flat_map(|(_, v)| v.iter())
            .filter(|r| r.ok == Some(false))
            .count()
    };
    eprintln!(
        "SKILL heard a feign death failure (1456) by bots of other skills: C++ {} (of {} failures), Rust {} (of {})",
        heard(cpp),
        fails(cpp),
        heard(rust),
        fails(rust)
    );
    if heard(cpp) >= 3 && heard(rust) == 0 {
        bad.push(
            "a failed feign death is heard by others within 200 units on C++ and not on Rust"
                .into(),
        );
    }
    eprintln!(
        "SKILL table: group, attempts (refused/silent) C++ | Rust, success C++ | Rust (expected), p between stacks, skill-ups C++ | Rust (expected)"
    );
    for (key, a) in cpp {
        // the second use of Sneak, which stops it, is no attempt
        let real = |v: &Vec<Rec>| {
            v.iter()
                .filter(|r| !r.note.starts_with("stop"))
                .cloned()
                .collect::<Vec<_>>()
        };
        let a = real(a);
        let b = real(&rust.get(key).cloned().unwrap_or_default());
        let sp = &SPECS[key.0];
        let name = format!(
            "{} tier {} (skill {})",
            sp.key,
            key.1,
            a.first().map_or(0, |r| r.skill)
        );
        let stat = |v: &Vec<Rec>| {
            let done: Vec<&Rec> = v.iter().filter(|r| r.ok.is_some()).collect();
            let k = done.iter().filter(|r| r.ok == Some(true)).count();
            let ps: Vec<f64> = done.iter().filter_map(|r| r.p).collect();
            let expect: f64 = ps.iter().sum();
            let z = if ps.len() == done.len() {
                z_of(k, &ps)
            } else {
                0.0
            };
            let counted: Vec<&Rec> = v.iter().filter(|r| r.p_up > 0.0 || r.up).collect();
            let ups = counted.iter().filter(|r| r.up).count();
            let pu: Vec<f64> = counted.iter().map(|r| r.p_up).collect();
            (
                done.len(),
                v.len() - done.len(),
                k,
                expect,
                z,
                ups,
                pu.iter().sum::<f64>(),
                z_of(ups, &pu),
                done.iter().map(|r| r.tag as f64).collect::<Vec<_>>(),
            )
        };
        let (sa, sb) = (stat(&a), stat(&b));
        for (side, v) in [("C++", &a), ("Rust", &b)] {
            let silent: Vec<&str> = v
                .iter()
                .filter(|r| r.ok.is_none())
                .take(2)
                .map(|r| r.note.as_str())
                .collect();
            if !silent.is_empty() {
                eprintln!("SKILL {name}: silent on {side}: {silent:?}");
            }
            if matches!(sp.kind, Kind::Pick | Kind::Beg) {
                let first: Vec<String> = v
                    .iter()
                    .take(3)
                    .map(|r| format!("{:?} {} {}", r.ok, r.tag, r.note))
                    .collect();
                eprintln!("SKILL {name}: first on {side}: {first:?}");
            }
        }
        if matches!(sp.kind, Kind::Track) {
            let (la, lb) = (
                a.first().map(|r| r.note.clone()).unwrap_or_default(),
                b.first().map(|r| r.note.clone()).unwrap_or_default(),
            );
            let mut ta: Vec<&str> = la.split("), (").collect();
            let mut tb: Vec<&str> = lb.split("), (").collect();
            ta.sort();
            tb.sort();
            let only_a: Vec<&&str> = ta.iter().filter(|x| !tb.contains(x)).collect();
            let only_b: Vec<&&str> = tb.iter().filter(|x| !ta.contains(x)).collect();
            eprintln!(
                "SKILL {name}: first list: {} entries on C++, {} on Rust; only C++ {only_a:?}; only Rust {only_b:?}",
                ta.len(),
                tb.len()
            );
        }
        let (zz, p) = two_prop(sa.2 as u64, sa.0 as u64, sb.2 as u64, sb.0 as u64);
        let (_zu, pu) = two_prop(sa.5 as u64, a.len() as u64, sb.5 as u64, b.len() as u64);
        eprintln!(
            "SKILL {name}: n {}({}) | {}({}), ok {} | {} (exp {:.1} z {:.1} | {:.1} z {:.1}), p {:.3}, ups {} | {} (exp {:.1} z {:.1} | {:.1} z {:.1}) p {:.3}",
            sa.0,
            sa.1,
            sb.0,
            sb.1,
            sa.2,
            sb.2,
            sa.3,
            sa.4,
            {
                let _ = zz;
                sb.3
            },
            sb.4,
            p,
            sa.5,
            sb.5,
            sa.6,
            sa.7,
            sb.6,
            sb.7,
            pu
        );
        if p < ALPHA {
            bad.push(format!(
                "{name}: success {}/{} on C++, {}/{} on Rust (p {p:.4})",
                sa.2, sa.0, sb.2, sb.0
            ));
        }
        if pu < ALPHA {
            bad.push(format!(
                "{name}: skill-ups {} on C++, {} on Rust (p {pu:.4})",
                sa.5, sb.5
            ));
        }
        let refused = |v: &Vec<Rec>| {
            let t: Vec<&Rec> = v.iter().filter(|r| r.refused_again.is_some()).collect();
            (
                t.iter().filter(|r| r.refused_again == Some(true)).count() as u64,
                t.len() as u64,
            )
        };
        let ((ra, na), (rb, nb)) = (refused(&a), refused(&b));
        if na > 0 {
            let (_, pr) = two_prop(ra, na, rb, nb);
            eprintln!(
                "SKILL {name}: used again at once and refused {ra}/{na} on C++, {rb}/{nb} on Rust"
            );
            if pr < ALPHA {
                bad.push(format!("{name}: a second use at once is refused {ra}/{na} times on C++, {rb}/{nb} on Rust"));
            }
        }
        // silence on one stack only: a bot whose answers never come (the zone is slow with a few dozen bots, the log shows
        // it for either stack) is no finding, a fifth of the attempts on one stack only is
        let (fa, fb) = (
            sa.1 as f64 / (sa.0 + sa.1).max(1) as f64,
            sb.1 as f64 / (sb.0 + sb.1).max(1) as f64,
        );
        // (and with the numbers to say so: 3 of 14 against 6 of 14 is not a finding, the test is the one of the other lines)
        let (_, p_silent) = two_prop(
            sa.1 as u64,
            (sa.0 + sa.1) as u64,
            sb.1 as u64,
            (sb.0 + sb.1) as u64,
        );
        if ((fa > 0.2 && fb < fa / 2.0) || (fb > 0.2 && fa < fb / 2.0)) && p_silent < ALPHA {
            let note = |v: &Vec<Rec>| {
                v.iter()
                    .find(|r| r.ok.is_none())
                    .map(|r| r.note.clone())
                    .unwrap_or_default()
            };
            bad.push(format!(
                "{name}: {} silent attempts on C++ ({}), {} on Rust ({})",
                sa.1,
                note(&a),
                sb.1,
                note(&b)
            ));
        }
        // what came: the means of the numbers
        let (ma, mb) = (moments(&sa.8), moments(&sb.8));
        if sa.8.len() > 10
            && sb.8.len() > 10
            && matches!(sp.kind, Kind::Bind | Kind::Track | Kind::Alcohol)
        {
            let (_, pw) = welch(ma, mb);
            eprintln!(
                "SKILL {name}: tag mean {:.2} | {:.2} (p {pw:.4})",
                ma.mean, mb.mean
            );
            if pw < ALPHA {
                bad.push(format!(
                    "{name}: what came differs, mean {:.2} vs {:.2}",
                    ma.mean, mb.mean
                ));
            }
        }
        if sp.kind == Kind::Alcohol {
            for (side, v) in [("C++", &a), ("Rust", &b)] {
                let off: Vec<&Rec> = v.iter().filter(|r| r.tag < -2 || r.tag > 1).collect();
                if !off.is_empty() {
                    bad.push(format!("{name}: {} of {} drinks on {side} left another intoxication than the formula says, e.g. {}", off.len(), v.len(), off[0].note));
                }
            }
        }
        // ids and coin (type * 1000 + amount) are no means: a failure is 0, so a mean of them judges the success rate a
        // second time, and worse than two_prop does
        if matches!(sp.kind, Kind::Forage | Kind::Fish | Kind::Beg | Kind::Pick) {
            let hist = |v: &Vec<f64>| {
                let mut m = BTreeMap::<i64, u64>::new();
                for x in v {
                    *m.entry(*x as i64).or_default() += 1;
                }
                m
            };
            eprintln!("SKILL {name}: what came C++ {:?}", hist(&sa.8));
            eprintln!("SKILL {name}: what came Rust {:?}", hist(&sb.8));
            // the same mix: chi-square on the counts per value, successes only
            let (ha, hb) = (hist(&sa.8), hist(&sb.8));
            let keys: Vec<i64> = ha
                .keys()
                .chain(hb.keys())
                .copied()
                .filter(|k| *k != 0)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            let (va, vb): (Vec<u64>, Vec<u64>) = keys
                .iter()
                .map(|k| {
                    (
                        ha.get(k).copied().unwrap_or(0),
                        hb.get(k).copied().unwrap_or(0),
                    )
                })
                .unzip();
            let (_, df, pc) = chi2_hist(&va, &vb);
            eprintln!("SKILL {name}: what came chi-square p {pc:.4} ({df} degrees of freedom)");
            if pc < ALPHA {
                bad.push(format!(
                    "{name}: what came differs between the stacks (chi-square p {pc:.5})"
                ));
            }
        }
    }
    bad
}
