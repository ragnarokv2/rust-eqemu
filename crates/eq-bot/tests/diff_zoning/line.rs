//! A zone line (`zline`): the bot walks to the line on the start point, asks to zone, is let into Qeynos (a second
//! zone process on both stacks), stands there, walks back through the line Qeynos has on its arrival point, and
//! asks for a zone no line leads to.

use std::time::Duration;

use eq_bot::Bot;
use eq_bot::net::Capture;

use super::{Window, here, in_zone, mark, notes, since, walk_to_line, walk_to_nth_line, zone_ids};

type Out = Result<Vec<Window>, (Vec<Window>, String)>;

pub async fn step(bot: &mut Bot, cap: &Capture) -> Out {
    let mut w = vec![];
    match run(bot, cap, &mut w).await {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

async fn run(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>) -> Result<(), String> {
    let name = bot.with_model(|m| m.me.name.clone());
    let (home, dest) = zone_ids(bot)?;
    walk_to_line(bot).await?;
    // through the line: the zone change, world's answer, the second zone's zone-in
    let f = mark(cap);
    bot.zone_to(dest, 0);
    in_zone(bot, dest, 0, 60).await?;
    let mut n = notes(&name).await;
    n.push(here(bot));
    w.push(Window {
        name: "through the zone line into the second zone".into(),
        notes: n,
        bots: vec![since(cap, f)],
    });
    // standing in the second zone: chat and a target
    let f = mark(cap);
    bot.say("hello again");
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    w.push(Window {
        name: "a line of chat in the second zone".into(),
        notes: vec![],
        bots: vec![since(cap, f)],
    });
    // a zone no line leads to from here: refused (the C++ zone says so, or cancels)
    let f = mark(cap);
    bot.zone_to(home + 1, 0);
    eq_bot::time::sleep(Duration::from_secs(4)).await;
    let mut n = notes(&name).await;
    n.push(here(bot));
    w.push(Window {
        name: "a zone request with no zone line to it".into(),
        notes: n,
        bots: vec![since(cap, f)],
    });
    // and back through the line on the arrival point
    let f = mark(cap);
    bot.zone_to(home, 0);
    in_zone(bot, home, 0, 60).await?;
    let mut n = notes(&name).await;
    n.push(here(bot));
    w.push(Window {
        name: "back through the line into the first zone".into(),
        notes: n,
        bots: vec![since(cap, f)],
    });
    // a second line that keeps the coordinates (target 999999, heading 999: `zone_point->target_x == 999999 ? GetX()`)
    walk_to_nth_line(bot, true).await?;
    let f = mark(cap);
    bot.zone_to(dest, 0);
    in_zone(bot, dest, 0, 60).await?;
    let mut n = notes(&name).await;
    n.push(here(bot));
    w.push(Window {
        name: "through a line that keeps the coordinates".into(),
        notes: n,
        bots: vec![since(cap, f)],
    });
    Ok(())
}

/// `zrestrict`: the second zone asks for level 70: the zone line is refused and the character stays where it is.
pub async fn restricted(bot: &mut Bot, cap: &Capture) -> Out {
    let mut w = vec![];
    let name = bot.with_model(|m| m.me.name.clone());
    let r: Result<(), String> = async {
        let (_, dest) = zone_ids(bot)?;
        walk_to_line(bot).await?;
        let f = mark(cap);
        bot.zone_to(dest, 0);
        eq_bot::time::sleep(Duration::from_secs(5)).await;
        let mut n = notes(&name).await;
        n.push(here(bot));
        w.push(Window {
            name: "a zone line to a zone the character is too low for".into(),
            notes: n,
            bots: vec![since(cap, f)],
        });
        Ok(())
    }
    .await;
    match r {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}
