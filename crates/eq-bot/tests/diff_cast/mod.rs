//! The spell differential scenarios (kinds `c_*`): a necromancer's nuke and damage over time on an NPC that cannot
//! resist and on one that always does, a short buff left to fade, a long buff carried through a zone line, and a
//! magician's pet that is summoned and sent at an NPC.
//!
//! Both stacks draw from the same seeded generator (`RNG_SEED` in diff_cpp.rs), so the resists, the fizzles and the
//! skill-ups are compared too:
//! - Whether a spell lands is `Mob::ResistSpell` (spells.cpp:5282): the roll (0..200) must beat the resist chance, which
//!   is the target's resist stat plus a level term. An NPC with every resist at -1000 is never resisted, one with 30000
//!   always is (a partial resist of 150 * (chance - roll) / chance is over 100 then), and one at 150 gets a real roll.
//! - The caster has the casting skills at 600, so a fizzle is at its floor of 1 % (the roll is the same on both stacks).
//! - The NPCs neither fight (special ability 39) nor aggro, and are the only spawns of the zone (equal entity ids).
//! - The nuke damage and the damage over time have no dice in them for a character without focus effects or critical
//!   chances; the packets are compared as they are.

use std::sync::Mutex;
use std::time::Duration;

use eq_bot::{Bot, CharSpec};
use mysql_async::prelude::Queryable;

use super::diff_melee::{self, NpcRow};

/// The spells a run picked: nuke, damage over time (c_nuke_dot); the short buff; the long buff; the pet spell.
static IDS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// The items the pet spell asks for: its reagent (used up) and its focus item (kept), found by `prepare`.
static GEAR: Mutex<Vec<i64>> = Mutex::new(Vec::new());

const NECROMANCER: u32 = 11;
const MAGICIAN: u32 = 13;

pub fn is(kind: &str) -> bool {
    kind.starts_with("c_")
}

pub fn class_of(kind: &str) -> u32 {
    if kind == "c_pet" {
        MAGICIAN
    } else {
        NECROMANCER
    }
}

/// The short name of the Rust tables of a run (a table name is 64 characters at most)
pub fn tag(kind: &str) -> String {
    match kind {
        "c_nuke_dot" => "c0",
        "c_buff_fade" => "c1",
        "c_buff_zoning" => "c2",
        _ => "c3",
    }
    .to_string()
}

/// A scenario that ends in a second zone (the destination of the zone line the run inserts)
pub fn zones_twice(kind: &str) -> bool {
    kind == "c_buff_zoning"
}

pub const WATCHED: &[&str] = &[
    "OP_BeginCast",
    "OP_CastSpell",
    "OP_InterruptCast",
    "OP_Action",
    "OP_Buff",
    "OP_BuffCreate",
    "OP_ManaChange",
    "OP_Damage",
    "OP_Animation",
    "OP_ColoredText",
    "OP_FormattedMessage",
    "OP_SimpleMessage",
    "OP_NewSpawn",
    "OP_PetCommandState",
    "OP_PetBuffWindow",
    "OP_ZoneChange",
    "OP_PlayerProfile",
];

/// The NPCs of a scenario: (name, abilities, resists).
fn npcs(kind: &str) -> Vec<NpcRow> {
    let row = |name, abilities, resist| NpcRow {
        name,
        abilities,
        resist,
    };
    match kind {
        // one that every spell lands on, one that resists every spell, one whose resist roll is a real one (a partial
        // resist takes a share of the damage: `Mob::ResistSpell`, seeded on both stacks)
        "c_nuke_dot" => vec![
            row("Dummy0", "39,1", -1000),
            row("Resister", "39,1", 30000),
            row("Partial", "39,1", 150),
        ],
        // the pet's target: it hits back at nobody, and is hit by everything
        "c_pet" => vec![row("Dummy0", "39,1", -1000)],
        _ => vec![row("Dummy0", "39,1", -1000)],
    }
}

/// The scratch database's rows: the spells this run casts (the first of each kind by id), the NPCs.
pub async fn prepare(c: &mut mysql_async::Conn, kind: &str, short: &str, spec: &CharSpec) {
    let class = class_of(kind);
    let one = |c: String| {
        format!(
            "SELECT id FROM spells_new WHERE classes{class} BETWEEN 1 AND 60 AND {c} AND mana > 0 AND cast_time BETWEEN 1 AND 6000 AND recovery_time <= 3000 ORDER BY id LIMIT 1"
        )
    };
    let queries: Vec<String> = match kind {
        // a nuke (SE_CurrentHP, instant, a resist type of the five) and a damage over time of at most 7 ticks
        "c_nuke_dot" => [
            "targettype = 5 AND goodEffect = 0 AND buffduration = 0 AND effectid1 = 0 AND effect_base_value1 < 0 AND effectid2 = 254 AND resisttype BETWEEN 1 AND 5",
            "targettype = 5 AND goodEffect = 0 AND buffduration BETWEEN 3 AND 7 AND effectid1 = 0 AND effect_base_value1 < 0 AND effectid2 = 254 AND resisttype BETWEEN 1 AND 5",
        ]
        .map(|q| one(q.to_string()))
        .to_vec(),
        // a self buff of two ticks (12 seconds)
        "c_buff_fade" => vec![one(
            "targettype = 6 AND goodEffect = 1 AND buffduration BETWEEN 2 AND 3 AND effectid2 = 254".to_string(),
        )],
        // a self buff that outlasts the scenario
        "c_buff_zoning" => vec![one(
            "targettype = 6 AND goodEffect = 1 AND buffduration >= 100 AND effectid2 = 254".to_string(),
        )],
        // Elementalkin and the like: SE_SummonPet
        "c_pet" => vec![one("effectid1 = 33 AND targettype = 6".to_string())],
        _ => panic!("unknown cast scenario {kind}"),
    };
    let mut ids = vec![];
    for q in queries {
        let id: Option<u32> = c.query_first(&q).await.unwrap();
        ids.push(id.unwrap_or_else(|| panic!("{kind}: no spell for {q}")));
    }
    eprintln!("diff_cpp {kind}: class {class}, spells {ids:?}");
    let mut gear = vec![];
    if kind == "c_pet" {
        let row: (i64, i64) = c
            .query_first(format!(
                "SELECT components1, NoexpendReagent1 FROM spells_new WHERE id = {}",
                ids[0]
            ))
            .await
            .unwrap()
            .unwrap();
        gear = [row.0, row.1].into_iter().filter(|i| *i > 0).collect();
    }
    *GEAR
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = gear;
    *IDS.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = ids;
    diff_melee::npcs(c, short, spec, 60, &npcs(kind)).await;
}

/// The character: level 60, mana, the casting skills, the spells in the book and memorised.
pub fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    let mut v = vec![format!(
        "UPDATE {p}character_data SET level = 60, mana = 9999, endurance = 9999, cur_hp = 99999 WHERE name = '{name}'"
    )];
    // The casting skills (24 is evocation) far above what a level 60 spell asks of them: `Client::CheckFizzle` (spells.cpp:1048)
    // then ends at its floor of 1 %, where Ignite Blood (a level 47 spell) at 200 still fizzled one cast in five. No
    // specialization (it draws a roll of its own).
    for skill in [4, 5, 13, 14, 18, 24, 25] {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {skill}, 600 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    // a pet spell wants its reagent and its focus item in the bags (slots 23 and up)
    if kind == "c_pet" {
        for (i, item) in GEAR
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .enumerate()
        {
            v.push(format!(
                "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) \
                 SELECT id, {}, {item}, 5 FROM {p}character_data WHERE name = '{name}'",
                23 + i
            ));
        }
    }
    for (i, id) in IDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .enumerate()
    {
        for t in ["character_spells", "character_memmed_spells"] {
            v.push(format!(
                "REPLACE INTO {p}{t} (id, slot_id, spell_id) SELECT id, {i}, {id} FROM {p}character_data WHERE name = '{name}'"
            ));
        }
    }
    v
}

pub async fn step(bot: &mut Bot, kind: &str) -> Result<(), String> {
    let ids = IDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let me = u32::from(bot.with_model(|m| m.me.id));
    let secs = |n| eq_bot::time::sleep(Duration::from_secs(n));
    match kind {
        "c_nuke_dot" => {
            for name in ["Dummy0", "Resister", "Partial"] {
                let id = super::walk_to_npc(bot, name, 10.0).await?;
                secs(1).await;
                bot.cast_spell(ids[0], u32::from(id), 0);
                secs(7).await;
                bot.cast_spell(ids[1], u32::from(id), 1);
                // the whole damage over time: up to 7 ticks of 6 seconds, so every tick is in the window
                secs(if name == "Resister" { 10 } else { 50 }).await;
            }
        }
        "c_buff_fade" => {
            secs(1).await;
            bot.cast_spell(ids[0], me, 0);
            // two ticks of 6 seconds, and the one after them that takes the buff away
            secs(30).await;
        }
        "c_buff_zoning" => {
            secs(1).await;
            bot.cast_spell(ids[0], me, 0);
            secs(8).await;
            super::zoning_step(bot).await?;
            secs(8).await;
        }
        "c_pet" => {
            let before: Vec<u16> = bot.with_model(|m| m.spawns.keys().copied().collect());
            let id = super::walk_to_npc(bot, "Dummy0", 10.0).await?;
            secs(1).await;
            bot.cast_spell(ids[0], me, 0);
            bot.wait_until(
                |m| {
                    m.spawns.iter().any(|(k, s)| {
                        !before.contains(k) && s.info.is_npc && s.info.name != "Dummy0"
                    })
                },
                Duration::from_secs(20),
            )
            .await
            .map_err(|e| format!("no pet: {e}; the bot heard {}", diff_melee::heard(bot, 0)))?;
            secs(2).await;
            bot.target_id(id);
            secs(1).await;
            // PET_ATTACK (2), then PET_BACKOFF (28) once it has swung twice
            bot.pet_command(2, u32::from(id));
            let pet: u16 = bot
                .with_model(|m| {
                    m.spawns
                        .iter()
                        .find(|(k, s)| {
                            !before.contains(k) && s.info.is_npc && s.info.name != "Dummy0"
                        })
                        .map(|(k, _)| *k)
                })
                .ok_or("the pet is gone")?;
            let seen = bot
                .wait_until(
                    |m| m.damage_seen.iter().filter(|d| d.1 == pet).count() >= 2,
                    Duration::from_secs(30),
                )
                .await;
            bot.pet_command(28, 0);
            seen.map_err(|e| format!("the pet never swung twice: {e}"))?;
            secs(3).await;
        }
        _ => return Err(format!("unknown cast scenario {kind}")),
    }
    eprintln!(
        "diff_cpp {kind}: the bot heard {}",
        diff_melee::heard(bot, 0)
    );
    Ok(())
}

/// Used by `diff_pets` (the pet scenarios there still mask what the pet's name and special attacks roll).
/// What the pet's chat lines (`GENERIC_STRINGID_SAY` 554 "%1 says '%T2'", `PET_ATTACKING` 5501 "%1 tells you, 'Attacking
/// %2 Master.'") say of its name: a pet's name is a random draw (`pets.petnaming` 3, `NPC::GetRandPetName`), so the
/// first argument becomes "pet" on both stacks before they are compared, when it is one word of letters as such a name is
/// (another speaker of these strings keeps its own).
pub fn normalize(e: &mut eq_bot::diff::Entry) {
    if e.sent || e.op != "OP_FormattedMessage" || e.body.len() < 13 {
        return;
    }
    let id = u32::from_le_bytes([e.body[4], e.body[5], e.body[6], e.body[7]]);
    if ![554, 5501].contains(&id) {
        return;
    }
    let name_end = e.body[12..].iter().position(|b| *b == 0);
    if let Some(nul) =
        name_end.filter(|&n| n > 0 && e.body[12..12 + n].iter().all(u8::is_ascii_alphabetic))
    {
        let mut body = e.body[..12].to_vec();
        body.extend(b"pet");
        body.extend(&e.body[12 + nul..]);
        e.body = body;
    }
}

/// The pet's swings: which special attack it picks (kick, bash...) is a roll, so the skill byte of `OP_Damage` is left out.
pub fn masks() -> Vec<eq_bot::diff::Mask> {
    vec![eq_bot::diff::Mask {
        op: "OP_Damage",
        from: 4,
        len: 1,
        after_name: false,
        custom: None,
        why: "a pet's special attack (kick, bash, slam) is picked by a roll (the NPC class attack code)",
    }]
}
