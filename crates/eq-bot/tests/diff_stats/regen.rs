//! Regeneration and hunger: hit points, mana and endurance per tick standing, sitting, fighting and rested, with regen
//! gear and regen buffs; food and water over time and the effect of eating and drinking. Every character runs its
//! own script at the same time (the ticks are on the zone's own clock, a minute each).

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec};
use mysql_async::prelude::Queryable;

use super::create::Combo;
use super::stats::{Plan, gear, make, pick, seed_position};
use super::{Ctx, Obs, all_rows, mark, since};

/// Rule rows a scenario needs in the scratch database (both stacks read them at boot).
pub fn rules(kind: &str) -> Vec<String> {
    match kind {
        // level 100 is a real level here, not above the cap
        "sstat" => vec![
            "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:MaxLevel', '100')".into(),
            "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:MaxExpLevel', '100')".into(),
        ],
        _ => vec![],
    }
}

/// The dummy a character fights in `regen`: a level 1 NPC with a million hit points that hits for nothing and
/// stays where it stands, in a zone that has no other NPC.
pub async fn dummy(c: &mut mysql_async::Conn, zone: &super::Zone) {
    let (x, y, z, h) = zone.pos;
    for q in [
        "INSERT INTO npc_types (id, name, level, maxlevel, race, class, hp, gender, bodytype, mindmg, maxdmg, aggroradius, assistradius, \
         npc_aggro, npc_faction_id, runspeed, AC, loottable_id, npc_spells_id, special_abilities, MR, CR, DR, FR, PR) \
         VALUES (99990001, 'Rgdummy', 1, 1, 1, 1, 1000000, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, '', 0, 0, 0, 0, 0)".to_string(),
        "INSERT INTO spawngroup (id, name) VALUES (99990001, 'rgdummy')".to_string(),
        "INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES (99990001, 99990001, 100)".to_string(),
        format!(
            "INSERT INTO spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance, pathgrid) \
             VALUES (99990001, 99990001, '{}', 0, {x}, {}, {z}, {h}, 640000, 0, 0)",
            zone.short,
            y + 8.0
        ),
    ] {
        c.query_drop(&q).await.unwrap_or_else(|e| panic!("{q}: {e}"));
    }
}

/// What a character does, in order.
#[derive(Clone, Copy, PartialEq)]
enum Script {
    /// stand, fight, stand rested
    StandFightRest,
    /// sit, stand until rested, sit rested
    SitRest,
    /// stand 3 minutes, eat and drink early on
    Hunger,
    /// the same with a full stomach: eating is refused
    Full,
}

struct Who {
    label: &'static str,
    race: u32,
    class: u32,
    level: u32,
    gear: Option<&'static str>,
    buffs: &'static [u32],
    script: Script,
}

const WHO: &[Who] = &[
    Who {
        label: "human warrior 50",
        race: 1,
        class: 1,
        level: 50,
        gear: None,
        buffs: &[],
        script: Script::StandFightRest,
    },
    Who {
        label: "troll shaman 50",
        race: 9,
        class: 10,
        level: 50,
        gear: None,
        buffs: &[],
        script: Script::SitRest,
    },
    Who {
        label: "high elf cleric 50",
        race: 5,
        class: 2,
        level: 50,
        gear: None,
        buffs: &[],
        script: Script::StandFightRest,
    },
    Who {
        label: "dwarf warrior 65 regen gear",
        race: 8,
        class: 1,
        level: 65,
        gear: Some("regen"),
        buffs: &[],
        script: Script::StandFightRest,
    },
    Who {
        label: "human warrior 50 regen buffs",
        race: 1,
        class: 1,
        level: 50,
        gear: None,
        buffs: &[1350, 815, 6894],
        script: Script::StandFightRest,
    },
    Who {
        label: "iksar monk 30",
        race: 128,
        class: 7,
        level: 30,
        gear: None,
        buffs: &[],
        script: Script::SitRest,
    },
    Who {
        label: "human wizard 20",
        race: 1,
        class: 12,
        level: 20,
        gear: None,
        buffs: &[],
        script: Script::SitRest,
    },
    Who {
        label: "ogre warrior 1",
        race: 10,
        class: 1,
        level: 1,
        gear: None,
        buffs: &[],
        script: Script::StandFightRest,
    },
    Who {
        label: "human warrior 10 hunger",
        race: 1,
        class: 1,
        level: 10,
        gear: None,
        buffs: &[],
        script: Script::Hunger,
    },
    Who {
        label: "human monk 10 hunger",
        race: 1,
        class: 7,
        level: 10,
        gear: None,
        buffs: &[],
        script: Script::Hunger,
    },
    Who {
        label: "human warrior 10 full",
        race: 1,
        class: 1,
        level: 10,
        gear: None,
        buffs: &[],
        script: Script::Full,
    },
];

/// (cur, max) of every packet `op` in `entries` (hit points, mana and endurance reports start with the two numbers).
pub fn series(entries: &[eq_bot::diff::Entry], op: &str, me: u16) -> Vec<(i64, i64)> {
    let i = |b: &[u8], at: usize| {
        b.get(at..at + 4)
            .map_or(0, |x| i32::from_le_bytes(x.try_into().unwrap()) as i64)
    };
    let id = |b: &[u8], at: usize| {
        b.get(at..at + 2)
            .map_or(0, |x| u16::from_le_bytes(x.try_into().unwrap()))
    };
    entries
        .iter()
        .filter(|e| e.op == op && !e.sent)
        // RoF2: the hit points report starts with the spawn id; the mana and endurance reports end with it
        .filter(|e| {
            if op == "OP_HPUpdate" {
                id(&e.body, 0) == me
            } else {
                id(&e.body, 8) == me
            }
        })
        .map(|e| {
            if op == "OP_HPUpdate" {
                (i(&e.body, 2), i(&e.body, 6))
            } else {
                (i(&e.body, 0), i(&e.body, 4))
            }
        })
        .collect()
}

/// What a window of regeneration said: the increments of every report (the phase of the 6 second tick differs, how
/// many ticks fit does not matter), and whether there were enough of them.
fn regen_notes(stage: &str, entries: &[eq_bot::diff::Entry], me: u16) -> Vec<String> {
    let mut v = vec![];
    for (name, op) in [
        ("hp", "OP_HPUpdate"),
        ("mana", "OP_ManaUpdate"),
        ("endurance", "OP_EnduranceUpdate"),
    ] {
        let s = series(entries, op, me);
        let mut inc: Vec<i64> = s
            .windows(2)
            .filter(|w| w[0].1 == w[1].1)
            .map(|w| w[1].0 - w[0].0)
            .collect();
        inc.sort_unstable();
        inc.dedup();
        let max: Vec<i64> = s
            .iter()
            .map(|x| x.1)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        v.push(format!(
            "{stage}: {name} reports >= 3: {}, increments {inc:?}, maximum {max:?}",
            s.len() >= 3
        ));
    }
    v
}

/// The food and water the stamina reports of a window carried, the first three.
fn stamina_notes(stage: &str, entries: &[eq_bot::diff::Entry]) -> Vec<String> {
    let s: Vec<String> = entries
        .iter()
        .filter(|e| e.op == "OP_Stamina" && !e.sent)
        .take(3)
        .map(|e| {
            let u = |at: usize| {
                e.body
                    .get(at..at + 4)
                    .map_or(0, |x| u32::from_le_bytes(x.try_into().unwrap()))
            };
            format!("food {} water {}", u(0), u(4))
        })
        .collect();
    vec![format!("{stage}: stamina {s:?}")]
}

async fn sit(bot: &Bot, on: bool) {
    // OP_SpawnAppearance: spawn id, AT_Anim (14), the animation (110 sitting, 100 standing)
    let id = bot.with_model(|m| m.me.id);
    let mut b = vec![];
    b.extend(id.to_le_bytes());
    b.extend(14u16.to_le_bytes());
    b.extend((if on { 110u32 } else { 100u32 }).to_le_bytes());
    bot.send_raw(eq_rof2::ops::OP_SpawnAppearance, b);
    eq_bot::time::sleep(Duration::from_millis(300)).await;
}

async fn consume(bot: &Bot, slot: u32, kind: u8) {
    let mut b = vec![];
    b.extend(slot.to_le_bytes());
    b.extend(0xffff_ffffu32.to_le_bytes());
    b.extend([0u8; 4]);
    b.push(kind);
    b.extend([0u8; 3]);
    bot.send_raw(eq_rof2::ops::OP_Consume, b);
    eq_bot::time::sleep(Duration::from_millis(500)).await;
}

/// One character's script: the windows it watched.
async fn run_script(
    ctx: Ctx,
    mut bot: Bot,
    cap: Capture,
    who: &'static Who,
    s: CharSpec,
) -> Vec<Obs> {
    let mut out = vec![];
    let label = |w: &str| format!("{} {w}", who.label);
    if let Err(e) = bot.enter_world(&s.name).await {
        out.push(Obs {
            label: label("zone-in"),
            entries: vec![],
            notes: vec![format!("did not enter: {e}")],
        });
        return out;
    }
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let me = bot.with_model(|m| m.me.id);
    let window = |from: usize| since(&cap, from, "zone");
    let stage = |name: &str, from: usize, out: &mut Vec<Obs>, food: bool| {
        let e = window(from);
        let notes = if food {
            stamina_notes(name, &e)
        } else {
            regen_notes(name, &e, me)
        };
        out.push(Obs {
            label: label(name),
            entries: vec![],
            notes,
        });
    };
    match who.script {
        Script::StandFightRest => {
            let from = mark(&cap);
            eq_bot::time::sleep(Duration::from_secs(23)).await;
            stage("standing", from, &mut out, false);
            // the dummy is a few units away: target it and swing
            let from = mark(&cap);
            if bot.target_name("Rgdummy") {
                bot.auto_attack(true);
            }
            eq_bot::time::sleep(Duration::from_secs(23)).await;
            bot.auto_attack(false);
            stage("fighting", from, &mut out, false);
            // out of combat for the rest timer (30 s), then a window
            eq_bot::time::sleep(Duration::from_secs(34)).await;
            let from = mark(&cap);
            eq_bot::time::sleep(Duration::from_secs(23)).await;
            stage("standing rested", from, &mut out, false);
        }
        Script::SitRest => {
            sit(&bot, true).await;
            let from = mark(&cap);
            eq_bot::time::sleep(Duration::from_secs(23)).await;
            stage("sitting", from, &mut out, false);
            sit(&bot, false).await;
            eq_bot::time::sleep(Duration::from_secs(12)).await;
            sit(&bot, true).await;
            let from = mark(&cap);
            eq_bot::time::sleep(Duration::from_secs(23)).await;
            stage("sitting rested", from, &mut out, false);
        }
        Script::Hunger | Script::Full => {
            let from = mark(&cap);
            // 23, 24 and 25 are the first general slots: a ration and a flask
            consume(&bot, 23, 1).await;
            consume(&bot, 24, 2).await;
            eq_bot::time::sleep(Duration::from_secs(
                if bot.with_model(|m| m.me.class) == 7 {
                    200
                } else {
                    130
                },
            ))
            .await;
            stage("eating and ticking", from, &mut out, true);
        }
    }
    let _ = bot.camp(Duration::from_millis(300)).await;
    eq_bot::time::sleep(Duration::from_millis(500)).await;
    out.push(Obs {
        label: label("rows"),
        entries: vec![],
        // a sitting caster's Meditate can go up by a skill-up roll (random on both stacks): the value is not compared
        notes: all_rows(&ctx, &s.name)
            .await
            .into_iter()
            .map(
                |l| match l.strip_prefix("character_skills: skill_id='31' value=") {
                    Some(_) => "character_skills: skill_id='31' (a skill-up roll)".to_string(),
                    None => blank_vitals(l),
                },
            )
            .collect(),
    });
    out
}

/// The hit points, mana and endurance saved with the character are what the regen tics so far made them (three more
/// or less with the moment of the camp save): the vitals are compared by the observations of the scenario, not here.
fn blank_vitals(mut l: String) -> String {
    if !l.starts_with("character_data: ") {
        return l;
    }
    for key in ["cur_hp", "mana", "endurance"] {
        let at = format!(" {key}='");
        if let Some(i) = l.find(&at) {
            let from = i + at.len();
            if let Some(n) = l[from..].find('\'') {
                l.replace_range(from..from + n, "*");
            }
        }
    }
    l
}

pub async fn play(ctx: &Ctx) -> Vec<Obs> {
    let all = super::create::combos(ctx).await;
    let mut plans: Vec<Plan> = vec![];
    for w in WHO {
        let combo: Combo = all
            .iter()
            .find(|c| c.race == w.race && c.class == w.class)
            .cloned()
            .unwrap_or_else(|| pick(&all, w.class, 0));
        let gear = match w.gear {
            // lore items twice where the query picks them (`gear`)
            Some(g) => gear(ctx, g, w.level, combo.class, None).await,
            None => vec![],
        };
        plans.push(Plan {
            label: w.label.to_string(),
            combo,
            level: w.level,
            gear,
            swap: vec![],
        });
    }
    let (made, mut obs) = make(ctx, &plans, 1).await;
    let mut tasks = vec![];
    for (acct, label, s) in made {
        let who: &'static Who = WHO.iter().find(|w| w.label == label).unwrap();
        let p = plans.iter().find(|p| p.label == label).unwrap();
        let name = s.name.clone();
        assert!(seed_position(ctx, &name).await);
        let mut qs = vec![format!(
            "UPDATE {{p}}character_data SET level = {}, cur_hp = 5, mana = 5, endurance = 5, hunger_level = {}, thirst_level = {} WHERE name = '{name}'",
            p.level,
            match who.script {
                Script::Hunger => 3000,
                Script::Full => 6500,
                _ => 6000,
            },
            match who.script {
                Script::Hunger => 3000,
                Script::Full => 6500,
                _ => 6000,
            },
        )];
        for (slot, item) in &p.gear {
            qs.push(format!(
                "REPLACE INTO {{p}}inventory (character_id, slot_id, item_id, charges) SELECT id, {slot}, {item}, 1 FROM {{p}}character_data WHERE name = '{name}'"
            ));
        }
        if matches!(who.script, Script::Hunger | Script::Full) {
            for (slot, item) in [(23, 13005), (24, 13006)] {
                qs.push(format!(
                    "REPLACE INTO {{p}}inventory (character_id, slot_id, item_id, charges) SELECT id, {slot}, {item}, 1 FROM {{p}}character_data WHERE name = '{name}'"
                ));
            }
        }
        for (i, b) in who.buffs.iter().enumerate() {
            qs.push(format!(
                "REPLACE INTO {{p}}character_buffs (character_id, slot_id, spell_id, caster_level, caster_name, ticsremaining, counters, numhits, melee_rune, magic_rune, persistent, dot_rune, caston_x, caston_y, caston_z, ExtraDIChance, instrument_mod) \
                 SELECT id, {i}, {b}, 60, name, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 10 FROM {{p}}character_data WHERE name = '{name}'"
            ));
        }
        ctx.sqls(&qs).await.expect("seed");
        // the logins one after the other (the loginserver tells world of each key as it is given; eleven at once
        // let a client reach world before the key did), the zone-ins together
        let (cfg, cap): (_, Capture) = ctx.capturing();
        let mut bot = Bot::connect(cfg).await.expect("connect");
        bot.login(&format!("stat{acct:03}"), "botpass")
            .await
            .expect("login");
        tasks.push(tokio::spawn(run_script(ctx.clone(), bot, cap, who, s)));
    }
    for t in tasks {
        obs.extend(t.await.expect("a regen script"));
    }
    obs
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_saved_vitals_of_a_character_row_are_blanked() {
        let row = "character_data: name='A' cur_hp='68' mana='0' endurance='152' intoxication='0'"
            .to_string();
        assert_eq!(
            super::blank_vitals(row),
            "character_data: name='A' cur_hp='*' mana='*' endurance='*' intoxication='0'"
        );
        let other = "character_skills: skill_id='1' value='5'".to_string();
        assert_eq!(super::blank_vitals(other.clone()), other);
    }
}
