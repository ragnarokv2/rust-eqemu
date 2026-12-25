//! Binding (`zbind`): the Bind Affinity spell cast by the player on itself, cast by a binder NPC that a hail
//! makes cast it (the Lua script of the NPC), and cast in a zone that does not allow binding.

use std::path::Path;
use std::time::Duration;

use eq_bot::Bot;
use eq_bot::net::Capture;

use super::{Window, here, in_zone, mark, notes, since, walk_to_line, zone_ids};

pub fn write_quests(dir: &Path, short: &str) {
    let q = dir.join("quests").join(short);
    std::fs::create_dir_all(&q).unwrap();
    // a binder: "bind my soul" makes it cast Bind Affinity (2049, the NPCs' spell) at the player
    std::fs::write(
        q.join("Zbinder.lua"),
        "function event_say(e)\n  if string.lower(e.message):find(\"bind my soul\") then\n    e.self:Say(\"Binding your soul.\")\n    e.self:CastSpell(2049, e.other:GetID())\n  end\nend\n",
    )
    .unwrap();
}

type Out = Result<Vec<Window>, (Vec<Window>, String)>;

pub async fn step(bot: &mut Bot, cap: &Capture) -> Out {
    let mut w = vec![];
    match run(bot, cap, &mut w).await {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

/// The string id of "Your spell fizzles!".
const FIZZLE: u32 = 173;

async fn run(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>) -> Result<(), String> {
    let name = bot.with_model(|m| m.me.name.clone());
    let (_, dest) = zone_ids(bot)?;
    // the player binds itself where it stands (a fizzle is a roll: the cast is tried again)
    let mut from = 0;
    for _ in 0..4 {
        from = mark(cap);
        let fizzles = bot.with_model(|m| m.messages.iter().filter(|&&s| s == FIZZLE).count());
        let me = bot.with_model(|m| m.me.id);
        bot.target_id(me);
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        bot.cast_spell(35, u32::from(me), 0);
        eq_bot::time::sleep(Duration::from_secs(5)).await;
        if bot.with_model(|m| m.messages.iter().filter(|&&s| s == FIZZLE).count()) == fizzles {
            break;
        }
        eq_bot::time::sleep(Duration::from_secs(3)).await;
    }
    let mut n = notes(&name).await;
    n.push(here(bot));
    w.push(Window {
        name: "the player casts Bind Affinity on itself".into(),
        notes: n,
        bots: vec![since(cap, from)],
    });
    // a binder NPC: the hail makes it cast the spell on the player, where the player stands now
    let id = super::super::walk_to_npc(bot, "Zbinder", 4.0).await?;
    bot.target_id(id);
    eq_bot::time::sleep(Duration::from_millis(500)).await;
    let f = mark(cap);
    bot.say("bind my soul");
    eq_bot::time::sleep(Duration::from_secs(5)).await;
    let mut n = notes(&name).await;
    n.push(here(bot));
    w.push(Window {
        name: "a binder NPC binds the player after a hail".into(),
        notes: n,
        bots: vec![since(cap, f)],
    });
    // the second zone may not be bound in
    walk_to_line(bot).await?;
    bot.zone_to(dest, 0);
    in_zone(bot, dest, 0, 60).await?;
    let me = bot.with_model(|m| m.me.id);
    bot.target_id(me);
    eq_bot::time::sleep(Duration::from_millis(500)).await;
    let f = mark(cap);
    bot.cast_spell(35, u32::from(me), 0);
    eq_bot::time::sleep(Duration::from_secs(5)).await;
    let mut n = notes(&name).await;
    n.push(here(bot));
    w.push(Window {
        name: "Bind Affinity in a zone that cannot be bound in".into(),
        notes: n,
        bots: vec![since(cap, f)],
    });
    Ok(())
}
