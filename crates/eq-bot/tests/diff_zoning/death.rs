//! Death and the way back (`zdeath` with the hover window, `zdeath0` without): a level 30 character with money is
//! killed by an NPC in the start zone and is sent to its bind point in the second zone.

use std::time::Duration;

use eq_bot::Bot;
use eq_bot::net::Capture;
use eq_rof2::ops;

use super::{Window, here, in_zone, mark, notes, rows, since, zone_ids};

/// The experience of level 30 (`Client::GetEXPForLevel(30)`) and 1.5 million over it.
const EXP: u64 = 24_389_000 + 1_500_000;

pub fn seed_sql(p: &str, name: &str) -> Vec<String> {
    let mut v = vec![
        format!("UPDATE {p}character_data SET level = 30, exp = {EXP} WHERE name = '{name}'"),
        format!(
            "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper) \
             SELECT id, 101, 52, 23, 14 FROM {p}character_data WHERE name = '{name}'"
        ),
    ];
    for skill in (0..=77).filter(|s| !(43..=47).contains(s)) {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {skill}, 200 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    v
}

type Out = Result<Vec<Window>, (Vec<Window>, String)>;

pub async fn step(kind: &str, bot: &mut Bot, cap: &Capture) -> Out {
    let mut w = vec![];
    match run(kind, bot, cap, &mut w).await {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

/// The player's database rows and its corpse (where, how much it carries).
async fn state(name: &str) -> Vec<String> {
    let mut n = notes(name).await;
    for r in rows(
        "SELECT charname, zone_id, ROUND(x), ROUND(y), ROUND(z), is_rezzed, is_buried, is_locked, exp, level, \
         platinum, gold, silver, copper, rezzable FROM {p}character_corpses ORDER BY id",
    )
    .await
    {
        n.push(format!("corpse {r}"));
    }
    n
}

async fn run(kind: &str, bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>) -> Result<(), String> {
    let name = bot.with_model(|m| m.me.name.clone());
    let (home, dest) = zone_ids(bot)?;
    let id = super::super::walk_to_npc(bot, "Zkiller", 2.0).await?;
    let window = bot.op_count(ops::OP_RespawnWindow);
    let to_bind = bot.op_count(ops::OP_ZonePlayerToBind);
    let f = mark(cap);
    bot.target_id(id);
    eq_bot::time::sleep(Duration::from_millis(300)).await;
    bot.auto_attack(true);
    if kind == "zdeath" || kind == "zhover" {
        // the hover window
        if !bot
            .wait_op(ops::OP_RespawnWindow, window, Duration::from_secs(60))
            .await
        {
            return Err("the bot did not die: no respawn window".into());
        }
        bot.auto_attack(false);
        eq_bot::time::sleep(Duration::from_secs(3)).await;
        w.push(Window {
            name: "killed by an NPC: the respawn window".into(),
            notes: state(&name).await,
            bots: vec![since(cap, f)],
        });
        if kind == "zhover" {
            // nobody answers: the hover timer (8 s here) sends the character to its bind point
            let f = mark(cap);
            in_zone(bot, dest, 0, 60).await?;
            let mut n = state(&name).await;
            n.push(here(bot));
            w.push(Window {
                name: "the hover timer runs out".into(),
                notes: n,
                bots: vec![since(cap, f)],
            });
            return Ok(());
        }
        // the second option of the window is the resurrection: none was offered (the zone does nothing, and the hover
        // timer is off from then on)
        let f = mark(cap);
        bot.send_raw(ops::OP_RespawnWindow, 1u32.to_le_bytes().to_vec());
        eq_bot::time::sleep(Duration::from_secs(3)).await;
        let mut n = state(&name).await;
        n.push(here(bot));
        w.push(Window {
            name: "the resurrection chosen when none is offered".into(),
            notes: n,
            bots: vec![since(cap, f)],
        });
        // an option the window does not have: the bind point (a bad answer cannot keep the player dead)
        let f = mark(cap);
        bot.send_raw(ops::OP_RespawnWindow, 7u32.to_le_bytes().to_vec());
        in_zone(bot, dest, 0, 60).await?;
        let mut n = state(&name).await;
        n.push(here(bot));
        w.push(Window {
            name: "an option the window does not have".into(),
            notes: n,
            bots: vec![since(cap, f)],
        });
        // answered with the bind point: the character is sent to the zone it is bound in
        let _ = f;
    } else {
        // no hover window: the zone sends the dead player to its bind point at once
        if !bot
            .wait_op(ops::OP_ZonePlayerToBind, to_bind, Duration::from_secs(60))
            .await
        {
            return Err("the bot did not die: no zone to the bind point".into());
        }
        bot.auto_attack(false);
        in_zone(bot, dest, 0, 60).await?;
        let mut n = state(&name).await;
        n.push(here(bot));
        w.push(Window {
            name: "killed by an NPC and sent to the bind point in another zone".into(),
            notes: n,
            bots: vec![since(cap, f)],
        });
    }
    let _ = home;
    Ok(())
}
