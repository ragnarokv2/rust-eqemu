//! Faction: ten NPCs of level 30, each with a primary faction and a list of other factions a kill moves, and the
//! character's standing with the primary factions seeded across the whole range of cons. The bot considers each NPC
//! (`OP_Consider`: the faction level and the con message), kills each in turn (the faction messages, and the
//! `faction_values` rows after it), and considers each again.

use std::time::Duration;

use eq_bot::Bot;
use eq_bot::net::Capture;

use super::{Npc, Window, kill, mark, rows, since};

/// (primary faction, the character's seeded standing with it): one per cons band, ally to scowls.
const PRIMARY: [(u32, Option<i32>); 10] = [
    (262, Some(1100)),  // Guards of Qeynos
    (291, Some(800)),   // Merchants of Qeynos
    (217, Some(600)),   // Allize Volew
    (221, Some(200)),   // Bloodsabers
    (223, None),        // Circle of Unseen Hands: no row at all
    (230, Some(-150)),  // Corrupt Qeynos Guards
    (236, Some(-600)),  // Dark Bargainers
    (254, Some(-800)),  // Gate Callers
    (265, Some(-1100)), // Heretics
    (320, Some(1900)),  // Wolves of the North: past the top of the scale
];

/// The ten NPCs the bot kills (`Dfa*`) and ten of the same lists it only considers (`Dfc*`), before and after.
pub fn npcs() -> Vec<Npc> {
    let n = PRIMARY.len();
    (0..2 * n)
        .map(|j| {
            let i = j % n;
            let primary = PRIMARY[i].0;
            // two secondary factions each, one rising, one falling (the third kind temporary)
            let (f1, f2) = (PRIMARY[(i + 1) % n].0, PRIMARY[(i + 3) % n].0);
            let k = (i as i32 + 1) * 3;
            Npc {
                name: format!(
                    "Df{}{}",
                    if j < n { 'a' } else { 'c' },
                    (b'a' + i as u8) as char
                ),
                level: 30,
                hp: 1,
                dmg: 1,
                faction: 99_990_001 + j as u32,
                clone_of: None,
                fac: Some((
                    primary,
                    vec![
                        (f1, k, 0, 0),
                        (f2, -k - 2, 0, u8::from(i % 3 == 2)),
                        // a faction the character has no row for yet
                        (5001, 7, 0, 0),
                    ],
                )),
                dx: 0.0,
                dy: 0.0,
            }
        })
        .collect()
}

pub fn seed_sql(p: &str, name: &str) -> Vec<String> {
    let mut v = vec![format!(
        "UPDATE {p}character_data SET level = 30, exp = 25000000, cur_hp = 99999 WHERE name = '{name}'"
    )];
    for skill in (0..=77).filter(|s| !(43..=47).contains(s)) {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {skill}, 200 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    for (f, val) in PRIMARY {
        if let Some(val) = val {
            v.push(format!(
                "REPLACE INTO {p}faction_values (char_id, faction_id, current_value, temp) \
                 SELECT id, {f}, {val}, 0 FROM {p}character_data WHERE name = '{name}'"
            ));
        }
    }
    v
}

/// OP_Consider: the client's Consider_Struct (player id, target id, then the fields the zone fills).
fn consider(bot: &Bot, id: u16) {
    let me = u32::from(bot.with_model(|m| m.me.id));
    let mut b = vec![];
    b.extend(me.to_le_bytes());
    b.extend(u32::from(id).to_le_bytes());
    b.extend([0u8; 20]);
    bot.send_raw(eq_rof2::ops::OP_Consider, b);
}

async fn faction_rows() -> Vec<String> {
    rows("SELECT faction_id, current_value, temp FROM {p}faction_values ORDER BY faction_id")
        .await
        .into_iter()
        .map(|r| format!("faction_values {r}"))
        .collect()
}

pub async fn step(bot: &mut Bot, cap: &Capture) -> Result<Vec<Window>, (Vec<Window>, String)> {
    let mut w = vec![];
    match run(bot, cap, &mut w).await {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

async fn run(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>) -> Result<(), String> {
    let letters: Vec<char> = (0..PRIMARY.len())
        .map(|i| (b'a' + i as u8) as char)
        .collect();
    let considers = async |bot: &Bot, w: &mut Vec<Window>, when: &str| -> Result<(), String> {
        for l in &letters {
            let n = format!("Dfc{l}");
            let id = bot
                .with_model(|m| m.spawn_by_name(&n).map(|s| s.info.id as u16))
                .ok_or(format!("{n} is not in the zone"))?;
            let from = mark(cap);
            bot.target_id(id);
            eq_bot::time::sleep(Duration::from_millis(300)).await;
            consider(bot, id);
            eq_bot::time::sleep(Duration::from_millis(1200)).await;
            w.push(Window {
                name: format!("consider {n} {when}"),
                notes: vec![],
                bots: vec![since(cap, from)],
            });
        }
        Ok(())
    };
    considers(bot, w, "before the kills").await?;
    for l in &letters {
        let n = format!("Dfa{l}");
        let from = mark(cap);
        kill(bot, &n).await?;
        w.push(Window {
            name: format!("kill {n}"),
            notes: faction_rows().await,
            bots: vec![since(cap, from)],
        });
    }
    considers(bot, w, "after the kills").await
}
