//! Quest hand-ins: two real Lua scripts of the PEQ quests (`quests/Baxok_Curhunter.lua`, `quests/Kimble_Nogflop.lua`, with
//! their `lua_modules/items.lua`, copied from projecteqquests 55d85a0) run on NPC rows copied from the PEQ database, and
//! a script of the scenario's own (`quests/Dprobe.lua`) that prints what the quest calls return. The player says hail,
//! hands items and coin in, and what comes back (the packets, the items, the experience, the faction and the money)
//! is compared window by window and in the rows the database ends with.
//!
//! The Perl scripts of the PEQ quests are not run: the Rust zone has no Perl (crates/zone/README.md) and the C++
//! oracle is built without it (diff/build-linux.sh).

use std::path::Path;
use std::time::Duration;

use eq_bot::Bot;
use eq_bot::net::Capture;

use super::{Npc, Window, mark, rows, since};

const SCRIPTS: &[(&str, &str)] = &[
    (
        "Baxok_Curhunter.lua",
        include_str!("quests/Baxok_Curhunter.lua"),
    ),
    (
        "Kimble_Nogflop.lua",
        include_str!("quests/Kimble_Nogflop.lua"),
    ),
    // the same script on a second NPC whose primary faction the player stands low with (the `else` branch)
    (
        "Kimble_Hostile.lua",
        include_str!("quests/Kimble_Nogflop.lua"),
    ),
    ("Dprobe.lua", include_str!("quests/Dprobe.lua")),
];

/// The stock `lua_modules` and `global/script_init.lua` of the PEQ quests (what a real server loads before any quest:
/// `string.findi`, the `Client` / `Mob` / `NPC` extensions and `items.lua` that the scripts call), copied from
/// `quests/` next to this file.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else if e.path().extension().is_some_and(|x| x == "lua") {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

pub fn write_quests(dir: &Path, short: &str) {
    let q = dir.join("quests").join(short);
    std::fs::create_dir_all(&q).unwrap();
    for (name, text) in SCRIPTS {
        std::fs::write(q.join(name), text).unwrap();
    }
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/diff_death/quests");
    copy_dir(&here.join("global"), &dir.join("quests").join("global"));
    copy_dir(&here.join("lua_modules"), &dir.join("lua_modules"));
}

pub fn npcs() -> Vec<Npc> {
    let real = |name: &str,
                faction: u32,
                fac: Option<(u32, Vec<(u32, i32, i32, u8)>)>,
                clone: &'static str| Npc {
        name: name.into(),
        level: 40,
        hp: 1000,
        dmg: 1,
        faction,
        fac,
        clone_of: Some(clone),
        dx: 0.0,
        dy: 0.0,
    };
    vec![
        real("Baxok_Curhunter", 0, None, "Baxok_Curhunter"),
        real("Kimble_Nogflop", 0, None, "Kimble_Nogflop"),
        // Dark Reflection (238): the faction the player is seeded low with
        real(
            "Kimble_Hostile",
            99_990_050,
            Some((238, vec![])),
            "Kimble_Nogflop",
        ),
        Npc {
            name: "Dprobe".into(),
            level: 30,
            hp: 1000,
            dmg: 1,
            faction: 99_990_051,
            fac: Some((262, vec![])),
            clone_of: None,
            dx: 0.0,
            dy: 0.0,
        },
    ]
}

/// What the player carries: the Recruitment Summons (Baxok), two Flasks of Nitrates (Kimble, friendly and not), a
/// stack for the probe; coin; the standing with the factions the scripts read.
pub fn seed_sql(p: &str, name: &str) -> Vec<String> {
    let give = |slot: i32, item: u32, charges: u32| {
        format!(
            "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) \
             SELECT id, {slot}, {item}, {charges} FROM {p}character_data WHERE name = '{name}'"
        )
    };
    let fac = |f: u32, v: i32| {
        format!(
            "REPLACE INTO {p}faction_values (char_id, faction_id, current_value, temp) \
             SELECT id, {f}, {v}, 0 FROM {p}character_data WHERE name = '{name}'"
        )
    };
    vec![
        format!(
            "UPDATE {p}character_data SET level = 30, exp = 25000000, cur_hp = 99999 WHERE name = '{name}'"
        ),
        format!(
            "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper) \
             SELECT id, 20, 7, 3, 9 FROM {p}character_data WHERE name = '{name}'"
        ),
        give(23, 18770, 1),
        give(24, 13945, 1),
        give(25, 13945, 1),
        give(26, 13945, 1),
        // not what Kimble asks for
        give(27, 13520, 1),
        // Gem Choppers (Kimble's primary): ally; Dark Reflection (the hostile Kimble's): scowls
        fac(255, 1100),
        fac(238, -1100),
        fac(262, 300),
    ]
}

/// Walk up to the NPC and hand in the items of these slots and the coin ((coin type 0 copper .. 3 platinum, amount)).
async fn hand_in(
    bot: &mut Bot,
    npc: &str,
    slots: &[u32],
    coin: &[(i32, i32)],
) -> Result<(), String> {
    let id = super::super::walk_to_npc(bot, npc, 5.0).await?;
    let acks = bot.op_count(eq_rof2::ops::OP_TradeRequestAck);
    bot.trade_request(u32::from(id));
    if !bot
        .wait_op(
            eq_rof2::ops::OP_TradeRequestAck,
            acks,
            Duration::from_secs(5),
        )
        .await
    {
        return Err(format!("{npc} did not ack the trade"));
    }
    for (i, slot) in slots.iter().enumerate() {
        bot.move_item_slot(*slot, 33, 0);
        super::super::nap().await;
        bot.move_item_slot(33, 3000 + i as u32, 0);
        super::super::nap().await;
    }
    for (kind, amount) in coin {
        bot.move_coin(1, 3, *kind, *amount);
        super::super::nap().await;
    }
    let done = bot.op_count(eq_rof2::ops::OP_FinishTrade);
    bot.trade_accept(u32::from(id));
    if !bot
        .wait_op(eq_rof2::ops::OP_FinishTrade, done, Duration::from_secs(5))
        .await
    {
        return Err(format!("the trade with {npc} did not finish"));
    }
    tokio::time::sleep(Duration::from_millis(2500)).await;
    Ok(())
}

pub async fn step(bot: &mut Bot, cap: &Capture) -> Result<Vec<Window>, (Vec<Window>, String)> {
    let mut w = vec![];
    match run(bot, cap, &mut w).await {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

async fn notes() -> Vec<String> {
    let mut n = vec![];
    for q in [
        "SELECT name, exp, level FROM {p}character_data",
        "SELECT platinum, gold, silver, copper FROM {p}character_currency",
        "SELECT faction_id, current_value, temp FROM {p}faction_values ORDER BY faction_id",
        "SELECT slot_id, item_id, charges FROM {p}inventory WHERE slot_id BETWEEN 22 AND 33 ORDER BY slot_id",
    ] {
        n.extend(rows(q).await);
    }
    n
}

async fn run(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>) -> Result<(), String> {
    // (window, npc, say, items, coin)
    type Step<'a> = (&'a str, &'a str, Option<&'a str>, Vec<u32>, Vec<(i32, i32)>);
    let script: Vec<Step> = vec![
        (
            "hail Baxok",
            "Baxok_Curhunter",
            Some("Hail, Baxok Curhunter"),
            vec![],
            vec![],
        ),
        (
            "the Recruitment Summons to Baxok",
            "Baxok_Curhunter",
            None,
            vec![23],
            vec![],
        ),
        (
            "a Flask of Nitrates to Kimble (friendly)",
            "Kimble_Nogflop",
            None,
            vec![24],
            vec![],
        ),
        (
            "a Flask of Nitrates to Kimble (scowling)",
            "Kimble_Hostile",
            None,
            vec![25],
            vec![],
        ),
        (
            "a wrong item to Kimble",
            "Kimble_Nogflop",
            None,
            vec![27],
            vec![],
        ),
        (
            "the probe says hail",
            "Dprobe",
            Some("Hail, Dprobe"),
            vec![],
            vec![],
        ),
        (
            "the probe is asked to probe",
            "Dprobe",
            Some("probe"),
            vec![],
            vec![],
        ),
        (
            "a flask and 5 platinum to the probe",
            "Dprobe",
            None,
            vec![26],
            vec![(3, 5)],
        ),
    ];
    for (name, npc, say, items, coin) in script {
        let from = mark(cap);
        match say {
            Some(text) => {
                let id = super::super::walk_to_npc(bot, npc, 5.0).await?;
                bot.target_id(id);
                tokio::time::sleep(Duration::from_millis(300)).await;
                bot.say(text);
                tokio::time::sleep(Duration::from_millis(2500)).await;
            }
            None => hand_in(bot, npc, &items, &coin).await?,
        }
        w.push(Window {
            name: name.into(),
            notes: notes().await,
            bots: vec![since(cap, from)],
        });
    }
    Ok(())
}
