//! The pet spells of the pet classes (what the pet is, spawns as, and says), a second summon with a pet out, buffs on a pet.

use eq_bot::Bot;
use eq_bot::net::Capture;

use super::{Ids, pick, spells_of};
use crate::diff_casting::{Act, Window, win};

/// How long to wait for a summon: the longest cast time of the class' pet spells, and a little more.
fn wait_of(kind: &str) -> u64 {
    match kind {
        "pnec" => 17_500,
        "penc" => 12_500,
        "pbst" => 13_000,
        _ => 11_000,
    }
}

pub async fn script(kind: &str, bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>, ids: &Ids) {
    let t = wait_of(kind);
    let spells = spells_of(kind);
    for (gem, s) in spells.iter().enumerate() {
        let id = pick(s);
        win(
            bot,
            cap,
            w,
            &format!("summon {s}"),
            "",
            &[Act::Cast(id, ids.me, gem as u32), Act::Wait(t)],
        )
        .await;
        // the pet's health, its leader, then it goes
        win(
            bot,
            cap,
            w,
            &format!("report of {s}"),
            "",
            &[
                Act::Pet(0, 0),
                Act::Wait(600),
                Act::Pet(1, 0),
                Act::Wait(600),
            ],
        )
        .await;
        win(
            bot,
            cap,
            w,
            &format!("get lost, {s}"),
            "",
            &[Act::Pet(29, 0), Act::Wait(2500)],
        )
        .await;
    }
    // a pet is out when the next one is summoned (the old one goes: `Mob::MakePet`'s "already have a pet" check)
    let (a, b) = (pick(spells[0]), pick(spells[1]));
    for (name, acts) in [
        (
            "summon the first",
            vec![Act::Cast(a, ids.me, 0), Act::Wait(t)],
        ),
        (
            "summon another with the first out",
            vec![Act::Cast(b, ids.me, 1), Act::Wait(t)],
        ),
        ("get lost", vec![Act::Pet(29, 0), Act::Wait(2500)]),
    ] {
        win(bot, cap, w, name, "", &acts).await;
    }
}

/// Buffs on a pet and the pet buff window (`OP_PetBuffWindow`).
pub async fn buffs(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>, ids: &Ids) {
    let earth = pick("Animate Dead");
    win(
        bot,
        cap,
        w,
        "summon",
        "",
        &[Act::Cast(earth, ids.me, 0), Act::Wait(11_000)],
    )
    .await;
    let (buff, dot) = (pick("Impart Strength"), pick("Disease Cloud"));
    for (name, acts) in [
        ("target the pet", vec![Act::TargetPet, Act::Wait(1500)]),
        (
            "a buff on the pet",
            vec![Act::CastPet(buff, 1), Act::Wait(6500)],
        ),
        (
            "the buff again (it is on)",
            vec![Act::CastPet(buff, 1), Act::Wait(6500)],
        ),
        // two ticks of 6 seconds, and the one that takes it away
        ("the buff wears off", vec![Act::Wait(16_000)]),
        (
            "a damage over time on the pet",
            vec![Act::CastPet(dot, 2), Act::Wait(4000)],
        ),
        ("the damage over time ticks", vec![Act::Wait(16_000)]),
        (
            "get lost with a buff",
            vec![
                Act::CastPet(buff, 1),
                Act::Wait(6500),
                Act::Pet(29, 0),
                Act::Wait(2500),
            ],
        ),
    ] {
        win(bot, cap, w, name, "", &acts).await;
    }
}
