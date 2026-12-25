//! `/who` and `/who all` with their filters (`ewho`): the zone asks world, world lists the players that match; two
//! players of different level are in the zone. (Mail and the chat channels go through the UCS server, which neither
//! stack of the harness runs: not played.)

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use eq_rof2::ops;

use super::{Window, mark, second_character, see, since};

/// `Who_All_Struct` of RoF2 (156 bytes): the name, 64 unknown bytes, race, class, level low and high, gm, guild, type.
#[allow(clippy::too_many_arguments)]
fn who(
    whom: &str,
    race: u32,
    class: u32,
    lo: u32,
    hi: u32,
    gm: u32,
    guild: u32,
    ty: u32,
) -> Vec<u8> {
    let mut b = vec![0u8; 156];
    b[..whom.len()].copy_from_slice(whom.as_bytes());
    for (at, v) in [
        (128, race),
        (132, class),
        (136, lo),
        (140, hi),
        (144, gm),
        (148, guild),
        (152, ty),
    ] {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    b
}

pub async fn step(
    bot: &mut Bot,
    cap: &Capture,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<Vec<Window>, (Vec<Window>, String)> {
    let mut w = vec![];
    // the second character is level 5 and a different class
    let seed = vec!["UPDATE {p}character_data SET level = 5 WHERE name = '{name}'".to_string()];
    let (b, name_b, cap_b) = match second_character(cfg_b, spec, &seed).await {
        Ok(x) => x,
        Err(e) => return Err((w, e)),
    };
    let r = run(bot, cap, &b, &cap_b, &name_b, &mut w).await;
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let _ = b.camp(Duration::from_millis(300)).await;
    match r {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

async fn run(
    a: &mut Bot,
    cap: &Capture,
    b: &Bot,
    cap_b: &Capture,
    name_b: &str,
    w: &mut Vec<Window>,
) -> Result<(), String> {
    let name_a = a.with_model(|m| m.me.name.clone());
    let _ = see(a, name_b).await?;
    let _ = see(b, &name_a).await?;
    let any = u32::MAX;
    let lower = name_b.to_lowercase();
    let queries: Vec<(&str, Vec<u8>)> = vec![
        ("/who all", who("", any, any, any, any, any, any, 3)),
        (
            "/who all, one in this zone",
            who("", any, any, any, any, any, any, 0),
        ),
        (
            "/who all by name",
            who(&lower, any, any, any, any, any, any, 3),
        ),
        (
            "/who all by the start of a name",
            who("eqbotd", any, any, any, any, any, any, 3),
        ),
        ("/who all warriors", who("", any, 1, any, any, any, any, 3)),
        ("/who all clerics", who("", any, 2, any, any, any, any, 3)),
        ("/who all humans", who("", 1, any, any, any, any, any, 3)),
        (
            "/who all level 3 to 10",
            who("", any, any, 3, 10, any, any, 3),
        ),
        (
            "/who all level 1 to 1",
            who("", any, any, 1, 1, any, any, 3),
        ),
        (
            "/who all in a guild",
            who("", any, any, any, any, any, 1, 3),
        ),
        ("/who all gm", who("", any, any, any, any, 1, any, 3)),
        (
            "/who all nobody by that name",
            who("zzzzzz", any, any, any, any, any, any, 3),
        ),
    ];
    for (name, q) in queries {
        let (fa, fb) = (mark(cap), mark(cap_b));
        a.send_raw(ops::OP_WhoAllRequest, q);
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        w.push(Window {
            name: name.into(),
            notes: vec![],
            bots: vec![since(cap, fa), since(cap_b, fb)],
        });
    }
    Ok(())
}
