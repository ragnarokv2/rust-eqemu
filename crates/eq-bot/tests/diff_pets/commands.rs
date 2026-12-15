//! Every pet command (`Client::Handle_OP_PetCommands`, client_packet.cpp:11163) and its answer.

use eq_bot::Bot;
use eq_bot::net::Capture;

use super::{Ids, pick};
use crate::diff_casting::{Act, Window, win};

pub async fn script(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>, ids: &Ids) {
    let earth = pick("Elemental: Earth");
    // with no pet: nothing answers (the leader and the health report of a pet that does not exist)
    for (name, acts) in [
        (
            "health report without a pet",
            vec![Act::Pet(0, 0), Act::Wait(600)],
        ),
        (
            "attack without a pet",
            vec![Act::Pet(2, ids.dummy), Act::Wait(600)],
        ),
        (
            "leader of an NPC without a pet",
            vec![Act::Pet(1, ids.dummy), Act::Wait(600)],
        ),
        (
            "get lost without a pet",
            vec![Act::Pet(29, 0), Act::Wait(600)],
        ),
    ] {
        win(bot, cap, w, name, "", &acts).await;
    }
    win(
        bot,
        cap,
        w,
        "summon",
        "",
        &[Act::Cast(earth, ids.me, 0), Act::Wait(11_000)],
    )
    .await;
    let (d, f, me) = (ids.dummy, ids.far, ids.me);
    // (window, command, target, wait in ms)
    let list: &[(&str, u32, u32, u64)] = &[
        ("health report", 0, 0, 800),
        ("leader", 1, 0, 800),
        ("leader of the dummy", 1, d, 800),
        ("attack with no target", 2, 0, 800),
        ("attack oneself", 2, me, 800),
        ("attack an NPC too far away", 2, f, 800),
        ("attack the dummy", 2, d, 6000),
        ("health report in a fight", 0, 0, 800),
        ("back off", 28, 0, 1500),
        ("quick attack", 3, d, 4000),
        ("regroup", 31, 0, 1500),
        ("regroup on", 32, 0, 800),
        ("attack out of regroup", 2, d, 3000),
        ("regroup off", 33, 0, 1500),
        ("stop", 9, 0, 800),
        ("stop on", 10, 0, 800),
        ("stop off", 11, 0, 800),
        ("follow", 4, 0, 1000),
        ("guard here", 5, 0, 1000),
        ("follow after a guard", 4, 0, 1000),
        ("guard me", 30, 0, 1000),
        ("sit", 6, 0, 1200),
        ("sit again", 6, 0, 1200),
        ("sit down", 7, 0, 1200),
        ("stand up", 8, 0, 1200),
        ("sit and attack", 6, 0, 1000),
        ("attack a sitting pet", 2, d, 3000),
        ("back off the sitting pet", 28, 0, 1500),
        ("taunt", 12, 0, 800),
        ("taunt again", 12, 0, 800),
        ("taunt on", 13, 0, 800),
        ("taunt off", 14, 0, 800),
        ("hold", 15, 0, 800),
        ("hold on", 16, 0, 800),
        ("hold off", 17, 0, 800),
        ("ghold", 18, 0, 800),
        ("ghold on", 19, 0, 800),
        ("ghold off", 20, 0, 800),
        ("spell hold", 21, 0, 800),
        ("spell hold on", 22, 0, 800),
        ("spell hold off", 23, 0, 800),
        ("focus", 24, 0, 800),
        ("focus on", 25, 0, 800),
        ("focus off", 26, 0, 800),
        ("feign", 27, 0, 1200),
        ("attack out of a feign", 2, d, 3000),
        ("back off", 28, 0, 1500),
        ("a command that does not exist", 99, 0, 800),
    ];
    for (name, cmd, t, ms) in list {
        let mut acts = vec![];
        if *name == "attack a sitting pet" {
            // the pet is told to sit by the entry above
        }
        acts.push(Act::Pet(*cmd, *t));
        acts.push(Act::Wait(*ms));
        win(bot, cap, w, name, "", &acts).await;
    }
    for (name, acts) in [
        ("pet leaves", vec![Act::Pet(29, 0), Act::Wait(3000)]),
        ("leader after it left", vec![Act::Pet(1, 0), Act::Wait(600)]),
    ] {
        win(bot, cap, w, name, "", &acts).await;
    }
}
