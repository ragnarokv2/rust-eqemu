//! A pet through a zone line and the suspended minion (`SE_SuspendPet`): what is saved (`character_pet_info`, the buffs of
//! the pet) and what the second zone makes of it.

use std::time::Duration;

use eq_bot::Bot;
use eq_bot::net::Capture;

use super::{Ids, pet_of, pet_rows, pick};
use crate::diff_casting::{Act, Window, mark, since, win};

pub async fn script(
    bot: &mut Bot,
    cap: &Capture,
    w: &mut Vec<Window>,
    ids: &Ids,
) -> Result<(), String> {
    let earth = pick("Elemental: Earth");
    win(
        bot,
        cap,
        w,
        "summon",
        "",
        &[Act::Cast(earth, ids.me, 0), Act::Wait(11_000)],
    )
    .await;
    for (name, acts) in [
        // the suspend spell (the AA "Suspended Minion"): the pet goes, what it was is kept for the next cast
        (
            "suspend the minion",
            vec![Act::Aa(526, ids.me), Act::Wait(6000)],
        ),
        (
            "a pet command while suspended",
            vec![Act::Pet(0, 0), Act::Wait(800)],
        ),
        (
            "bring the minion back",
            vec![Act::Aa(526, ids.me), Act::Wait(7000)],
        ),
    ] {
        win(bot, cap, w, name, "", &acts).await;
        if let Some(l) = w.last_mut() {
            l.notes = pet_rows().await;
        }
    }
    // A client asks to be saved before it zones (OP_SaveOnZoneReq). The C++ writes the pet's rows only when the old zone
    // destroys its Client (`Save(2)`), which comes after the new zone's `LoadPetInfo` when the bot does not ask: the new zone
    // then reads stale rows and has no pet. (The Rust zone saves before the next one reads, kept as a data-loss guard.)
    // what the pet is called in the first zone, to look for it in the second (`pet_of` below is no use there: it takes any
    // NPC that was not in the zone when the bot arrived)
    let pet_name = pet_of(bot)
        .and_then(|p| bot.with_model(|m| m.spawns.get(&p).map(|s| s.info.name.clone())))
        .unwrap_or_default();
    bot.send_raw(eq_rof2::ops::OP_SaveOnZoneReq, vec![]);
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    let from = mark(cap);
    super::super::zoning_step(bot).await?;
    eq_bot::time::sleep(Duration::from_secs(8)).await;
    // a second zone's own spawns, doors and ground spawns are random (spawn groups): what is compared is what the pet
    // brings, and the zone's log of it in the database
    let mut t = since(cap, from);
    t.retain(|e| {
        matches!(
            e.op.as_str(),
            "OP_PetCommandState" | "OP_PetBuffWindow" | "OP_PetHoTT" | "OP_Charm"
        )
    });
    let notes = pet_rows().await;
    w.push(Window {
        name: "zone with the pet".into(),
        notes,
        bots: vec![t],
    });
    // the pet by its name (the digits at its end are the zone's own): is it in the second zone for the bot, and how many
    // NPCs are
    let stem = |n: &str| n.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
    let (named, npcs, level_of) = bot.with_model(|m| {
        let same: Vec<(u32, u8)> = m
            .spawns
            .values()
            .filter(|s| s.info.is_npc && stem(&s.info.name) == stem(&pet_name))
            .map(|s| (s.info.id, s.info.level))
            .collect();
        (
            same,
            m.spawns.values().filter(|s| s.info.is_npc).count(),
            m.me.level,
        )
    });
    eprintln!(
        "diff_cpp pzone: the pet {pet_name:?} (first zone) in the second zone by its name: {named:?}, {npcs} NPCs, the bot level {level_of}"
    );
    super::entered_second_zone(bot);
    let pet_there = !named.is_empty();
    for (name, acts) in [
        (
            "a pet command in the new zone",
            vec![Act::Pet(0, 0), Act::Wait(1000)],
        ),
        (
            "get lost in the new zone",
            vec![Act::Pet(29, 0), Act::Wait(2500)],
        ),
    ] {
        win(bot, cap, w, name, "", &acts).await;
    }
    eprintln!("diff_cpp pzone: a pet in the second zone: {pet_there}");
    Ok(())
}
