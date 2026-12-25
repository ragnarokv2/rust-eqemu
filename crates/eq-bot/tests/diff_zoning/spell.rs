//! Teleport spells (`zspell`): Gate, Succor, Evacuate, Translocate and Teleport, cast by a cleric of level 70 whose
//! bind point is in the second zone; and the spell book of the bind scenario (`zbind`).

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, diff};
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

use super::{Window, here, in_zone, mark, notes, since, zone_ids};

/// Gate, Succor: East, Evacuate: North, Translocate: Fay, Teleport: East Commons, Teleport: North Ro.
const SPELLS: [u32; 6] = [36, 607, 602, 1336, 4176, 4177];
const BIND_AFFINITY: u32 = 35;

/// A cleric of level 70 (class 2) with the spells in its book and gems; the casting skills trained.
pub fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    let spells: &[u32] = if kind == "zbind" {
        &[BIND_AFFINITY]
    } else {
        &SPELLS
    };
    let mut v = vec![format!(
        "UPDATE {p}character_data SET level = 70, class = 2, exp = 1030000000, mana = 9999 WHERE name = '{name}'"
    )];
    for skill in [4, 5, 13, 14, 18, 25, 47] {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {skill}, 200 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    for (slot, s) in spells.iter().enumerate() {
        v.push(format!(
            "REPLACE INTO {p}character_spells (id, slot_id, spell_id) SELECT id, {slot}, {s} FROM {p}character_data WHERE name = '{name}'"
        ));
        v.push(format!(
            "REPLACE INTO {p}character_memmed_spells (id, slot_id, spell_id) SELECT id, {slot}, {s} FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    v
}

/// The spell rows both stacks read: a cleric may cast them, they cast in a second and a half, and they lead to the
/// two zones of the scenario (y, x, z and heading are the first four base values).
pub async fn prepare(
    c: &mut mysql_async::Conn,
    kind: &str,
    short: &str,
    dest: &str,
    (x, y, z, h): (f32, f32, f32, f32),
) -> Result<(), String> {
    let ids = SPELLS
        .iter()
        .chain([&BIND_AFFINITY])
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let mut qs = vec![
        format!("UPDATE spells_new SET classes2 = 1, cast_time = 1500, recast_time = 0, recovery_time = 0 WHERE id IN ({ids})"),
        // a succor never fails here (a roll upstream, `Spells:SuccorFailChance`)
        "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Spells:SuccorFailChance', '0')".to_string(),
    ];
    // (spell, zone it leads to, y, x, z, heading)
    let leads = [
        (607, short, y, x, z, h),
        (602, dest, 10.0, 10.0, 3.0, 0.0),
        (1336, short, y, x, z, h),
        (4176, dest, 10.0, 10.0, 3.0, 0.0),
        // a teleport inside the zone the character is in then (the destination after the one before)
        (4177, dest, 60.0, 50.0, 3.0, 128.0),
    ];
    for (id, zone, ty, tx, tz, th) in leads {
        qs.push(format!(
            "UPDATE spells_new SET teleport_zone = '{zone}', effect_base_value1 = {ty}, effect_base_value2 = {tx}, \
             effect_base_value3 = {tz}, effect_base_value4 = {th} WHERE id = {id}"
        ));
    }
    if kind == "zbind" {
        // the second zone may not be bound in, the first one may
        qs.push(format!(
            "UPDATE zone SET canbind = 0 WHERE short_name = '{dest}'"
        ));
        qs.push(format!(
            "UPDATE zone SET canbind = 1 WHERE short_name = '{short}'"
        ));
    }
    for q in qs {
        c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    Ok(())
}

type Out = Result<Vec<Window>, (Vec<Window>, String)>;

pub async fn step(bot: &mut Bot, cap: &Capture) -> Out {
    let mut w = vec![];
    match run(bot, cap, &mut w).await {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

/// Cast the spell in `gem` at the player until it takes effect (a cast can fizzle: a roll, the skills are at the
/// floor of a percent or two), answering a Translocate's question. `done` says the effect arrived. The window is the
/// cast that worked.
async fn cast(
    bot: &Bot,
    cap: &Capture,
    gem: u32,
    spell: u32,
    done: impl Fn(&eq_bot::Model) -> bool,
    secs: u64,
) -> Result<usize, String> {
    for _ in 0..4 {
        let from = mark(cap);
        let me = bot.with_model(|m| m.me.id);
        bot.target_id(me);
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        bot.cast_spell(spell, u32::from(me), gem);
        // a Translocate asks for an answer before the client moves
        if spell == 1336 {
            let asked = async {
                for _ in 0..40 {
                    let t = diff::trace(&cap.lock().unwrap()[from..]);
                    if let Some(e) = t.iter().rev().find(|e| e.op == "OP_Translocate" && !e.sent) {
                        return Some(e.body.clone());
                    }
                    eq_bot::time::sleep(Duration::from_millis(250)).await;
                }
                None
            }
            .await;
            if let Some(mut b) = asked.filter(|b| b.len() == 92) {
                b[88..92].copy_from_slice(&1u32.to_le_bytes());
                bot.send_raw(ops::OP_Translocate, b);
            }
        }
        if bot
            .wait_until(&done, Duration::from_secs(secs))
            .await
            .is_ok()
        {
            return Ok(from);
        }
        // the spell bar frees itself after a fizzle; the mana is plentiful
        eq_bot::time::sleep(Duration::from_secs(3)).await;
    }
    Err(format!(
        "spell {spell} did not take effect; {}; messages {:?}",
        here(bot),
        bot.with_model(|m| m.messages.clone())
    ))
}

async fn run(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>) -> Result<(), String> {
    let name = bot.with_model(|m| m.me.name.clone());
    let (home, dest) = zone_ids(bot)?;
    if bot.with_model(|m| m.spawns.len()) == 0 {
        return Err("no spawns".into());
    }
    // (gem, spell, window, the zone the cast ends in: 0 = this zone, moved a little)
    let plan: [(u32, u32, &str, u16); 6] = [
        (0, 36, "Gate to the bind point (another zone)", dest),
        (1, 607, "Succor to another zone", home),
        (2, 602, "Evacuate to another zone", dest),
        (3, 1336, "Translocate (the question and the answer)", home),
        (4, 4176, "Teleport to another zone", dest),
        (5, 4177, "Teleport inside the zone", 0),
    ];
    for (gem, spell, title, to) in plan {
        let (x0, y0) = bot.with_model(|m| (m.me.x, m.me.y));
        let from = if to == 0 {
            cast(
                bot,
                cap,
                gem,
                spell,
                |m| m.zoned_in() && ((m.me.x - x0).hypot(m.me.y - y0)) > 10.0,
                20,
            )
            .await?
        } else {
            cast(
                bot,
                cap,
                gem,
                spell,
                |m| m.me.zone_id == to && m.zoned_in(),
                40,
            )
            .await?
        };
        if to != 0 {
            in_zone(bot, to, 0, 40).await?;
        } else {
            eq_bot::time::sleep(Duration::from_secs(2)).await;
        }
        let mut n = notes(&name).await;
        n.push(here(bot));
        w.push(Window {
            name: title.into(),
            notes: n,
            bots: vec![since(cap, from)],
        });
    }
    Ok(())
}
