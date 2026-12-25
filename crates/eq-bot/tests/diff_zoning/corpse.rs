//! A corpse and the zone (`zcorpse`): a necromancer of level 70 is killed by an NPC, answers the hover window with
//! its bind point in the same zone, walks away from the corpse and casts Summon Corpse on itself, drags the corpse
//! to the zone line and crosses it with the corpse in tow.

use std::time::Duration;

use eq_bot::Bot;
use eq_bot::net::Capture;
use eq_rof2::ops;

use super::{Window, here, in_zone, mark, notes, rows, since, walk_to_line, zone_ids};

/// A necromancer of level 70 with Summon Corpse (spell 3, 700 mana) in its first gem.
pub fn seed_sql(p: &str, name: &str) -> Vec<String> {
    let mut v = vec![format!(
        "UPDATE {p}character_data SET level = 70, class = 11, exp = 1030000000, mana = 9999 WHERE name = '{name}'"
    )];
    for skill in [4, 5, 13, 14, 18, 25, 47] {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {skill}, 200 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    // the reagent of the spell (a Jade Inlaid Coffin) in the first general slot, as many as it asks for
    v.push(format!(
        "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) \
         SELECT c.id, 23, (SELECT components1 FROM spells_new WHERE id = 3), 1 FROM {p}character_data c WHERE c.name = '{name}'"
    ));
    v.push(format!(
        "REPLACE INTO {p}character_spells (id, slot_id, spell_id) SELECT id, 0, 3 FROM {p}character_data WHERE name = '{name}'"
    ));
    v.push(format!(
        "REPLACE INTO {p}character_memmed_spells (id, slot_id, spell_id) SELECT id, 0, 3 FROM {p}character_data WHERE name = '{name}'"
    ));
    v
}

/// `CorpseDrag_Struct`: the corpse's name, the dragger's name, 24 bytes of nothing.
fn drag_packet(corpse: &str, dragger: &str) -> Vec<u8> {
    let mut b = vec![0u8; 152];
    b[..corpse.len().min(63)].copy_from_slice(&corpse.as_bytes()[..corpse.len().min(63)]);
    b[64..64 + dragger.len().min(63)].copy_from_slice(&dragger.as_bytes()[..dragger.len().min(63)]);
    b
}

type Out = Result<Vec<Window>, (Vec<Window>, String)>;

pub async fn step(bot: &mut Bot, cap: &Capture) -> Out {
    let mut w = vec![];
    match run(bot, cap, &mut w).await {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

async fn state(name: &str, bot: &Bot) -> Vec<String> {
    let mut n = notes(name).await;
    // where the corpse lies is part of the window, (not the ids and times)
    for r in rows("SELECT charname, zone_id, ROUND(x), ROUND(y), is_rezzed, is_buried, is_locked, exp, level FROM {p}character_corpses ORDER BY id").await {
        n.push(format!("corpse {r}"));
    }
    for r in rows(
        "SELECT i.equip_slot, i.item_id, i.charges FROM {p}character_corpse_items i ORDER BY i.equip_slot, i.item_id",
    )
    .await
    {
        n.push(format!("corpse item {r}"));
    }
    n.push(here(bot));
    // the corpses the bot sees (a respawn in the same zone shows the zone its own corpse again)
    let mut seen: Vec<String> = bot.with_model(|m| {
        m.spawns
            .values()
            .filter(|s| s.info.name.contains("corpse"))
            .map(|s| {
                s.info
                    .name
                    .trim_end_matches(|c: char| c.is_ascii_digit())
                    .to_string()
            })
            .collect()
    });
    seen.sort();
    n.push(format!("corpses seen {seen:?}"));
    n
}

async fn run(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>) -> Result<(), String> {
    let name = bot.with_model(|m| m.me.name.clone());
    let (_, dest) = zone_ids(bot)?;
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
    let corpse_id = bot
        .with_model(|m| m.dead.keys().next().copied())
        .ok_or("the player saw no death of its own")?;
    let f = mark(cap);
    bot.send_raw(ops::OP_RespawnWindow, 0u32.to_le_bytes().to_vec());
    bot.wait_until(
        |m| !m.dead.contains_key(&m.me.id) && m.zoned_in(),
        Duration::from_secs(60),
    )
    .await
    .map_err(|e| format!("still dead after the respawn: {e}"))?;
    eq_bot::time::sleep(Duration::from_secs(4)).await;
    w.push(Window {
        name: "respawn at the bind point in the same zone".into(),
        notes: state(&name, bot).await,
        bots: vec![since(cap, f)],
    });
    // a death forgets every memorized spell (`Character:UnmemSpellsOnDeath`): memorize Summon Corpse again from the book
    let f = mark(cap);
    let mut memorize = 0u32.to_le_bytes().to_vec();
    memorize.extend(3u32.to_le_bytes());
    memorize.extend(1u32.to_le_bytes());
    memorize.extend(0u32.to_le_bytes());
    bot.send_raw(ops::OP_MemorizeSpell, memorize);
    eq_bot::time::sleep(Duration::from_secs(8)).await;
    w.push(Window {
        name: "memorize the spell again after the death".into(),
        notes: notes(&name).await,
        bots: vec![since(cap, f)],
    });
    // away from the corpse, then Summon Corpse on itself (a fizzle is a roll: tried again)
    let (x, y, z) = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
    bot.move_to_and_wait(x + 45.0, y - 30.0, z, Duration::from_secs(30))
        .await
        .map_err(|e| format!("walk: {e}"))?;
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let mut from = 0;
    for _ in 0..4 {
        from = mark(cap);
        let fizzles = bot.with_model(|m| m.messages.iter().filter(|&&s| s == 173).count());
        let me = bot.with_model(|m| m.me.id);
        bot.target_id(me);
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        bot.cast_spell(3, u32::from(me), 0);
        eq_bot::time::sleep(Duration::from_secs(5)).await;
        if bot.with_model(|m| m.messages.iter().filter(|&&s| s == 173).count()) == fizzles {
            break;
        }
        eq_bot::time::sleep(Duration::from_secs(3)).await;
    }
    w.push(Window {
        name: "Summon Corpse on itself".into(),
        notes: state(&name, bot).await,
        bots: vec![since(cap, from)],
    });
    // the owner drags the corpse (the name the client builds for it is "<owner>'s corpse<id>")
    let f = mark(cap);
    bot.send_raw(
        ops::OP_CorpseDrag,
        drag_packet(&format!("{name}'s corpse{corpse_id}"), &name),
    );
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    w.push(Window {
        name: "the owner drags the corpse".into(),
        notes: state(&name, bot).await,
        bots: vec![since(cap, f)],
    });
    // across the zone line with the corpse in tow: the corpse stays behind
    walk_to_line(bot).await?;
    let f = mark(cap);
    bot.zone_to(dest, 0);
    in_zone(bot, dest, 0, 60).await?;
    w.push(Window {
        name: "through a zone line with a corpse in tow".into(),
        notes: state(&name, bot).await,
        bots: vec![since(cap, f)],
    });
    Ok(())
}
