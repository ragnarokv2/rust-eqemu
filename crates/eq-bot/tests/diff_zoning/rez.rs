//! A resurrection from another zone (`zrez`): the character is killed in the start zone and respawns at its bind point in
//! the second zone; a cleric that stayed in the start zone casts Resurrection at the corpse; the offer reaches the
//! character through world, it accepts and is sent to the corpse's zone, where the corpse is raised.

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

use super::{Window, here, in_zone, mark, notes, rows, since};

/// The cleric's rows: level 70, mana, the casting skills and Resurrection (392) in the first gem.
fn cleric_seed() -> Vec<String> {
    let mut v = vec![
        "UPDATE {p}character_data SET level = 70, class = 2, exp = 1030000000, mana = 9999 WHERE name = '{name}'".to_string(),
    ];
    for skill in [4, 5, 13, 14, 18, 25, 47] {
        v.push(format!(
            "REPLACE INTO {{p}}character_skills (id, skill_id, value) SELECT id, {skill}, 200 FROM {{p}}character_data WHERE name = '{{name}}'"
        ));
    }
    v.push("REPLACE INTO {p}character_spells (id, slot_id, spell_id) SELECT id, 0, 392 FROM {p}character_data WHERE name = '{name}'".to_string());
    v.push("REPLACE INTO {p}character_memmed_spells (id, slot_id, spell_id) SELECT id, 0, 392 FROM {p}character_data WHERE name = '{name}'".to_string());
    v
}

/// A second character on its own account, seeded with `sql` (`{p}` is the stack's table prefix, `{name}` its name).
async fn cleric(cfg: Config, spec: &CharSpec) -> Result<(Bot, String, Capture), String> {
    let cap = Capture::default();
    let mut cfg = cfg;
    cfg.capture = Some(cap.clone());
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
    let (pool, p) = super::db();
    let mut c = pool.get_conn().await.map_err(|e| format!("db: {e}"))?;
    for q in cleric_seed() {
        let q = q.replace("{p}", &p).replace("{name}", &spec.name);
        c.query_drop(&q)
            .await
            .map_err(|e| format!("seed {q}: {e}"))?;
    }
    b.enter_world(&spec.name)
        .await
        .map_err(|e| format!("b enter: {e}"))?;
    b.wait_until(
        |m| m.spawns.values().any(|s| s.info.is_npc),
        Duration::from_secs(15),
    )
    .await
    .map_err(|e| format!("b npcs: {e}"))?;
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    Ok((b, spec.name, cap))
}

type Out = Result<Vec<Window>, (Vec<Window>, String)>;

pub async fn step(bot: &mut Bot, cap: &Capture, cfg_b: Config, spec: &CharSpec) -> Out {
    let mut w = vec![];
    let (mut b, _name_b, cap_b) = match cleric(cfg_b, spec).await {
        Ok(x) => x,
        Err(e) => return Err((w, e)),
    };
    let r = run(bot, cap, &mut b, &cap_b, &mut w).await;
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let _ = b.camp(Duration::from_millis(300)).await;
    match r {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

async fn state(name: &str, bot: &Bot) -> Vec<String> {
    let mut n = notes(name).await;
    for r in rows("SELECT charname, zone_id, ROUND(x), ROUND(y), is_rezzed, is_buried, is_locked, exp, level, rezzable FROM {p}character_corpses ORDER BY id").await {
        n.push(format!("corpse {r}"));
    }
    n.push(here(bot));
    n
}

async fn run(
    bot: &mut Bot,
    cap: &Capture,
    b: &mut Bot,
    cap_b: &Capture,
    w: &mut Vec<Window>,
) -> Result<(), String> {
    let name = bot.with_model(|m| m.me.name.clone());
    let (_, dest) = super::zone_ids(bot)?;
    let id = super::super::walk_to_npc(bot, "Zkiller", 2.0).await?;
    let window = bot.op_count(ops::OP_RespawnWindow);
    bot.target_id(id);
    eq_bot::time::sleep(Duration::from_millis(300)).await;
    bot.auto_attack(true);
    if !bot
        .wait_op(ops::OP_RespawnWindow, window, Duration::from_secs(60))
        .await
    {
        return Err("the bot did not die: no respawn window".into());
    }
    bot.auto_attack(false);
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    let corpse = bot
        .with_model(|m| m.dead.keys().next().copied())
        .ok_or("the player saw no death of its own")?;
    // the bind point is in the second zone
    let (fa, fb) = (mark(cap), mark(cap_b));
    bot.send_raw(ops::OP_RespawnWindow, 0u32.to_le_bytes().to_vec());
    in_zone(bot, dest, 0, 60).await?;
    w.push(Window {
        name: "respawn at the bind point in the second zone".into(),
        notes: state(&name, bot).await,
        bots: vec![since(cap, fa), since(cap_b, fb)],
    });
    // the cleric (still in the start zone) targets the corpse and casts Resurrection; a cast can fizzle (a roll)
    b.wait_until(|m| m.spawns.contains_key(&corpse), Duration::from_secs(10))
        .await
        .map_err(|e| format!("the cleric does not see the corpse: {e}"))?;
    let (mut fa, mut fb) = (mark(cap), mark(cap_b));
    let mut offered = false;
    for _ in 0..4 {
        (fa, fb) = (mark(cap), mark(cap_b));
        let offers = bot.op_count(ops::OP_RezzRequest);
        b.target_id(corpse);
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        b.cast_spell(392, u32::from(corpse), 0);
        if bot
            .wait_op(ops::OP_RezzRequest, offers, Duration::from_secs(20))
            .await
        {
            offered = true;
            break;
        }
        eq_bot::time::sleep(Duration::from_secs(3)).await;
    }
    if !offered {
        return Err(format!(
            "no resurrection offer reached the player; the cleric's messages {:?}",
            b.with_model(|m| m.messages.clone())
        ));
    }
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    w.push(Window {
        name: "the cleric's resurrection reaches the player in another zone".into(),
        notes: state(&name, bot).await,
        bots: vec![since(cap, fa), since(cap_b, fb)],
    });
    // accepted: RoF2 Resurrect_Struct, the action at 224
    let (fa, fb) = (mark(cap), mark(cap_b));
    let mut answer = bot.with_model(|m| m.last_rezz_request.clone());
    if answer.len() < 228 {
        return Err(format!("the offer is {} bytes", answer.len()));
    }
    answer[224..228].copy_from_slice(&1u32.to_le_bytes());
    // a resurrected warrior is at low health: the zone being left says it goes berserk (BERSERK_START) on its next
    // tick, so the answer to the zone request waits for that or whether the message is sent is a race
    bot.hold_zone_change(1027);
    bot.send_raw(ops::OP_RezzAnswer, answer);
    let home = b.with_model(|m| m.me.zone_id);
    in_zone(bot, home, 0, 60).await?;
    eq_bot::time::sleep(Duration::from_secs(3)).await;
    w.push(Window {
        name: "the player accepts and is sent to the corpse's zone".into(),
        notes: state(&name, bot).await,
        bots: vec![since(cap, fa), since(cap_b, fb)],
    });
    Ok(())
}
