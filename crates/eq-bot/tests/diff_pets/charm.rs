//! A charmed NPC (`SE_Charm`: it becomes a pet, breaks with the spell, hates its charmer after), a familiar and a mount.

use eq_bot::Bot;
use eq_bot::net::Capture;

use super::{Ids, pick};
use crate::diff_casting::{Act, Window, win};

pub async fn script(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>, ids: &Ids) {
    let charm = pick("Charm");
    let target = bot
        .with_model(|m| {
            m.spawn_by_name("Pcharmed")
                .map(|s| u32::from(s.info.id as u16))
        })
        .unwrap_or(0);
    for (name, acts) in [
        (
            "charm the NPC",
            vec![
                Act::Target(target as u16),
                Act::Wait(300),
                Act::Cast(charm, target, 0),
                Act::Wait(5000),
            ],
        ),
        (
            "the charmed NPC reports",
            vec![
                Act::Pet(0, 0),
                Act::Wait(800),
                Act::Pet(1, 0),
                Act::Wait(800),
            ],
        ),
        (
            "tell it to attack the dummy",
            vec![Act::Pet(2, ids.dummy), Act::Wait(5000)],
        ),
        ("back off", vec![Act::Pet(28, 0), Act::Wait(1500)]),
        // two ticks of 6 seconds, and the one that breaks it, in one window: which tick of the NPC's 6 second timer it falls in
        // is the phase of the timer
        (
            "follow, sit, and the charm wears off",
            vec![
                Act::Pet(4, 0),
                Act::Wait(1000),
                Act::Pet(6, 0),
                Act::Wait(1000),
                Act::Wait(24_000),
            ],
        ),
        (
            "a command after the charm broke",
            vec![Act::Pet(0, 0), Act::Wait(800)],
        ),
        (
            "charm it again",
            vec![
                Act::Target(target as u16),
                Act::Wait(300),
                Act::Cast(charm, target, 0),
                Act::Wait(5000),
            ],
        ),
        ("get lost", vec![Act::Pet(29, 0), Act::Wait(3000)]),
    ] {
        win(bot, cap, w, name, "", &acts).await;
    }
}

pub async fn familiar(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>, ids: &Ids) {
    for (name, acts) in [
        // the wizard's AA: Improved Familiar
        (
            "summon a familiar",
            vec![Act::Aa(155, ids.me), Act::Wait(14_000)],
        ),
        (
            "a pet command to the familiar",
            vec![
                Act::Pet(0, 0),
                Act::Wait(800),
                Act::Pet(2, ids.dummy),
                Act::Wait(1500),
                Act::Pet(4, 0),
                Act::Wait(800),
            ],
        ),
        (
            "send the familiar away",
            vec![Act::Pet(29, 0), Act::Wait(3000)],
        ),
        // the bridle in general slot 27 casts Summon Horse
        (
            "summon the mount",
            vec![Act::Click(ids.me, 27), Act::Wait(6000)],
        ),
        (
            "a pet command to the mount",
            vec![
                Act::Pet(0, 0),
                Act::Wait(800),
                Act::Pet(2, ids.dummy),
                Act::Wait(1500),
            ],
        ),
        (
            "send the mount away",
            vec![Act::Pet(29, 0), Act::Wait(3000)],
        ),
    ] {
        win(bot, cap, w, name, "", &acts).await;
    }
}
