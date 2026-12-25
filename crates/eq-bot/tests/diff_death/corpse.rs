//! Corpse drag and consent: a level 30 warrior is killed by an NPC and respawns at its bind point (the corpse stays);
//! a second character, which is no GM and no friend, tries to drag the corpse, the owner gives it consent, it drags
//! the corpse and drops it. What both receive is compared window by window.

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};

use super::{Window, mark, rows, second_character, since};

/// `CorpseDrag_Struct`: the corpse's name, the dragger's name, 24 bytes of nothing.
fn drag_packet(corpse: &str, dragger: &str) -> Vec<u8> {
    let mut b = vec![0u8; 152];
    b[..corpse.len().min(63)].copy_from_slice(&corpse.as_bytes()[..corpse.len().min(63)]);
    b[64..64 + dragger.len().min(63)].copy_from_slice(&dragger.as_bytes()[..dragger.len().min(63)]);
    b
}

async fn notes() -> Vec<String> {
    rows("SELECT charname, ROUND(x), ROUND(y), is_buried, is_locked FROM {p}character_corpses ORDER BY id").await
}

pub async fn step(
    bot: &mut Bot,
    cap: &Capture,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<Vec<Window>, (Vec<Window>, String)> {
    let mut w = vec![];
    let seed = vec![
        "UPDATE {p}character_data SET level = 30, exp = 24389000 WHERE name = '{name}'".to_string(),
    ];
    let (mut b, name_b, cap_b) = match second_character(cfg_b, spec, &seed).await {
        Ok(x) => x,
        Err(e) => return Err((w, e)),
    };
    let r = run(bot, cap, &mut b, &cap_b, &name_b, &mut w).await;
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let _ = b.camp(Duration::from_millis(300)).await;
    match r {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

async fn run(
    bot: &mut Bot,
    cap: &Capture,
    b: &mut Bot,
    cap_b: &Capture,
    name_b: &str,
    w: &mut Vec<Window>,
) -> Result<(), String> {
    // A dies to the NPC and respawns at its bind point
    let id = super::super::walk_to_npc(bot, "Dkiller", 2.0).await?;
    let window = bot.op_count(eq_rof2::ops::OP_RespawnWindow);
    bot.target_id(id);
    eq_bot::time::sleep(Duration::from_millis(300)).await;
    bot.auto_attack(true);
    if !bot
        .wait_op(
            eq_rof2::ops::OP_RespawnWindow,
            window,
            Duration::from_secs(60),
        )
        .await
    {
        return Err("the bot did not die: no respawn window".into());
    }
    bot.auto_attack(false);
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    // the corpse keeps the dead player's entity id and is named "<owner>'s corpse<id>" (Corpse::Corpse)
    let corpse_id = bot
        .with_model(|m| m.dead.keys().next().copied())
        .ok_or("the player saw no death of its own")?;
    bot.send_raw(eq_rof2::ops::OP_RespawnWindow, 0u32.to_le_bytes().to_vec());
    bot.wait_until(
        |m| !m.dead.contains_key(&m.me.id) && m.zoned_in(),
        Duration::from_secs(60),
    )
    .await
    .map_err(|e| format!("still dead after the respawn: {e}"))?;
    eq_bot::time::sleep(Duration::from_secs(4)).await;
    // the client names the corpse the way the server does
    let corpse = (
        corpse_id,
        format!(
            "{}'s corpse{corpse_id}",
            bot.with_model(|m| m.me.name.clone())
        ),
    );
    eprintln!("dcorpse: the second character sees the corpse as {corpse:?}");
    let name_a = bot.with_model(|m| m.me.name.clone());
    let drag = |b: &Bot| b.send_raw(eq_rof2::ops::OP_CorpseDrag, drag_packet(&corpse.1, name_b));
    let both = |fa, fb| vec![since(cap, fa), since(cap_b, fb)];
    // 1. no consent
    let (fa, fb) = (mark(cap), mark(cap_b));
    drag(b);
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    w.push(Window {
        name: "drag without consent".into(),
        notes: notes().await,
        bots: both(fa, fb),
    });
    // 2. the owner consents (OP_Consent: the name)
    let (fa, fb) = (mark(cap), mark(cap_b));
    let mut consent = name_b.as_bytes().to_vec();
    consent.push(0);
    bot.send_raw(eq_rof2::ops::OP_Consent, consent);
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    w.push(Window {
        name: "the owner gives consent".into(),
        notes: notes().await,
        bots: both(fa, fb),
    });
    // 3. drag, again (it is refused when the second character is not allowed to)
    let (fa, fb) = (mark(cap), mark(cap_b));
    drag(b);
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    // the dragger walks off: the corpse follows (positions are not compared, the notes see where it ends)
    let (x, y, z) = b.with_model(|m| (m.me.x, m.me.y, m.me.z));
    let _ = b
        .move_to_and_wait(x + 15.0, y, z, Duration::from_secs(10))
        .await;
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    w.push(Window {
        name: "drag with consent".into(),
        notes: notes().await,
        bots: both(fa, fb),
    });
    // 4. drop it again (the whole body of OP_CorpseDrop is the corpse's name; one byte drops them all)
    let (fa, fb) = (mark(cap), mark(cap_b));
    b.send_raw(eq_rof2::ops::OP_CorpseDrop, vec![0u8]);
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    w.push(Window {
        name: format!("{name_b} drops what it drags ({name_a}'s corpse)"),
        notes: notes().await,
        bots: both(fa, fb),
    });
    Ok(())
}
