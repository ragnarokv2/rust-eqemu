//! Death: a level 30 warrior with money, worn and carried items and experience is killed by an NPC (`ddeath`), then
//! answers the hover window with the bind point; or (`drez`) is raised from the corpse by a cleric's resurrection
//! spell and accepts. What the player, and a second character that stands by, receive is compared window by window;
//! so are the rows the zone has written at the end of each window (the experience lost, the corpse and what it holds).

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};

use super::{Npc, Window, mark, rows, second_character, since};

/// The experience of level 30 (`Client::GetEXPForLevel(30)` = 29^3 * 1000) and 1.5 million over it.
const EXP: u64 = 24_389_000 + 1_500_000;

pub fn npcs() -> Vec<Npc> {
    vec![Npc {
        name: "Dkiller".into(),
        level: 40,
        // hit points to spare, damage that kills a level 30 warrior in a swing or two
        hp: 1_000_000,
        dmg: 3000,
        faction: 0,
        fac: None,
        clone_of: None,
        dx: 0.0,
        dy: 0.0,
    }]
}

/// Level 30 with experience, coin, a tradeable and a no-drop item worn and carried.
pub fn seed_sql(_kind: &str, p: &str, name: &str) -> Vec<String> {
    let give = |slot: i32, charges: u32, pick: &str| {
        format!(
            "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) \
             SELECT c.id, {slot}, i.id, {charges} FROM {p}character_data c \
             JOIN (SELECT MIN(id) AS id FROM {p}items WHERE {pick}) i ON i.id IS NOT NULL WHERE c.name = '{name}'"
        )
    };
    let mut v = vec![
        format!("UPDATE {p}character_data SET level = 30, exp = {EXP} WHERE name = '{name}'"),
        format!(
            "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper) \
             SELECT id, 101, 52, 23, 14 FROM {p}character_data WHERE name = '{name}'"
        ),
        // worn: a tradeable primary weapon (slot 13) and a no-drop item in the secondary slot (14)
        give(
            13,
            1,
            "itemclass = 0 AND itemtype = 0 AND nodrop = 1 AND (slots & 8192) <> 0 AND damage > 0 AND delay > 0 AND weight <= 10",
        ),
        give(
            14,
            1,
            "itemclass = 0 AND nodrop = 0 AND (slots & 16384) <> 0 AND weight <= 10",
        ),
        // carried: a tradeable item, a no-drop item, a stack
        give(
            23,
            1,
            "itemclass = 0 AND stackable = 0 AND nodrop = 1 AND price > 0 AND norent = 1 AND weight <= 10",
        ),
        give(
            24,
            1,
            "itemclass = 0 AND stackable = 0 AND nodrop = 0 AND price > 0 AND norent = 1 AND weight <= 10",
        ),
        give(
            25,
            20,
            "stackable = 1 AND stacksize >= 20 AND nodrop = 1 AND itemclass = 0",
        ),
    ];
    for skill in (0..=77).filter(|s| !(43..=47).contains(s)) {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {skill}, 200 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    v
}

type Out = Result<Vec<Window>, (Vec<Window>, String)>;

pub async fn step(kind: &str, bot: &mut Bot, cap: &Capture, cfg_b: Config, spec: &CharSpec) -> Out {
    let mut w = vec![];
    match run(kind, bot, cap, cfg_b, spec, &mut w).await {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

/// The database after a window: the player (experience, level), the corpse and what it holds.
async fn notes(who: &str) -> Vec<String> {
    let mut n = vec![];
    for r in rows(&format!(
        "SELECT name, level, exp, aa_exp FROM {{p}}character_data WHERE name = '{who}'"
    ))
    .await
    {
        n.push(format!("character_data {r}"));
    }
    for r in rows("SELECT slot, zone_id, instance_id FROM {p}character_bind ORDER BY slot").await {
        n.push(format!("character_bind {r}"));
    }
    // the corpse: where, how much it carries and its state (not the ids and times, which differ between runs)
    for r in rows(
        "SELECT charname, zone_id, ROUND(x), ROUND(y), ROUND(z), is_rezzed, is_buried, is_locked, exp, level, \
         platinum, gold, silver, copper, rezzable, gm_exp FROM {p}character_corpses ORDER BY id",
    )
    .await
    {
        n.push(format!("corpse {r}"));
    }
    for r in rows(
        "SELECT equip_slot, item_id, charges FROM {p}character_corpse_items ORDER BY equip_slot, item_id",
    )
    .await
    {
        n.push(format!("corpse item {r}"));
    }
    n
}

async fn run(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    cfg_b: Config,
    spec: &CharSpec,
    w: &mut Vec<Window>,
) -> Result<(), String> {
    let name_a = bot.with_model(|m| m.me.name.clone());
    // the second character: a cleric of level 70 and a GM for the rez (it casts #castspell at the corpse), else a bystander
    let seed = if kind == "drez" {
        // a cleric of level 70 with Resurrection (392) in its book and its first gem
        vec![
            "UPDATE {p}character_data SET level = 70, class = 2, exp = 1030000000, mana = 9999 WHERE name = '{name}'".to_string(),
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 4, 200 FROM {p}character_data WHERE name = '{name}'".to_string(),
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 5, 200 FROM {p}character_data WHERE name = '{name}'".to_string(),
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 13, 200 FROM {p}character_data WHERE name = '{name}'".to_string(),
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 14, 200 FROM {p}character_data WHERE name = '{name}'".to_string(),
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 18, 200 FROM {p}character_data WHERE name = '{name}'".to_string(),
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 25, 200 FROM {p}character_data WHERE name = '{name}'".to_string(),
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 47, 200 FROM {p}character_data WHERE name = '{name}'".to_string(),
            "REPLACE INTO {p}character_spells (id, slot_id, spell_id) SELECT id, 0, 392 FROM {p}character_data WHERE name = '{name}'".to_string(),
            "REPLACE INTO {p}character_memmed_spells (id, slot_id, spell_id) SELECT id, 0, 392 FROM {p}character_data WHERE name = '{name}'".to_string(),
        ]
    } else {
        vec![
            "UPDATE {p}character_data SET level = 30, exp = 24389000 WHERE name = '{name}'"
                .to_string(),
        ]
    };
    let (mut b, _name_b, cap_b) = second_character(cfg_b, spec, &seed).await?;
    let res = scenario(kind, bot, cap, &mut b, &cap_b, &name_a, w).await;
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let _ = b.camp(Duration::from_millis(300)).await;
    res
}

async fn scenario(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    b: &mut Bot,
    cap_b: &Capture,
    name_a: &str,
    w: &mut Vec<Window>,
) -> Result<(), String> {
    // the experience the character starts with (the row of the death and of the resurrection are read against it)
    w.push(Window {
        name: "before the fight".into(),
        notes: notes(name_a).await,
        bots: vec![vec![], vec![]],
    });
    // walk up to the NPC first: the window is the death
    let id = super::super::walk_to_npc(bot, "Dkiller", 2.0).await?;
    let window = bot.op_count(eq_rof2::ops::OP_RespawnWindow);
    let (fa, fb) = (mark(cap), mark(cap_b));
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
    eq_bot::time::sleep(Duration::from_secs(3)).await;
    w.push(Window {
        name: "killed by an NPC".into(),
        notes: notes(name_a).await,
        bots: vec![since(cap, fa), since(cap_b, fb)],
    });
    let corpse = bot
        .with_model(|m| m.dead.keys().next().copied())
        .ok_or("the player saw no death of its own")?;
    // the player answers the hover window with the bind point (a corpse in a hover is still keyed by the id of the
    // client that lies in it, so the cleric's target would be the dead player, upstream's quirk: the rez comes after)
    let (fa, fb) = (mark(cap), mark(cap_b));
    bot.send_raw(eq_rof2::ops::OP_RespawnWindow, 0u32.to_le_bytes().to_vec());
    bot.wait_until(
        |m| !m.dead.contains_key(&m.me.id) && m.zoned_in(),
        Duration::from_secs(60),
    )
    .await
    .map_err(|e| format!("still dead after the respawn: {e}"))?;
    eq_bot::time::sleep(Duration::from_secs(4)).await;
    let (px, py) = bot.with_model(|m| (m.me.x, m.me.y));
    let mut respawn_notes = notes(name_a).await;
    respawn_notes.push(format!("player at {px:.0}, {py:.0}"));
    w.push(Window {
        name: "respawn at the bind point".into(),
        notes: respawn_notes,
        bots: vec![since(cap, fa), since(cap_b, fb)],
    });
    if kind == "ddeath" {
        return Ok(());
    }
    // drez: the cleric targets the corpse (it kept the dead player's entity id) and casts Resurrection (90 %)
    let rez = 392u32;
    b.wait_until(|m| m.spawns.contains_key(&corpse), Duration::from_secs(10))
        .await
        .map_err(|e| format!("the cleric does not see the corpse: {e}"))?;
    // a cast can fizzle (a roll, the skills are trained to the floor of 2 %): the window is the cast that lands
    let (mut fa, mut fb) = (mark(cap), mark(cap_b));
    let mut offered = false;
    for _ in 0..4 {
        (fa, fb) = (mark(cap), mark(cap_b));
        let offers = bot.op_count(eq_rof2::ops::OP_RezzRequest);
        b.target_id(corpse);
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        b.cast_spell(rez, u32::from(corpse), 0);
        if bot
            .wait_op(
                eq_rof2::ops::OP_RezzRequest,
                offers,
                Duration::from_secs(16),
            )
            .await
        {
            offered = true;
            break;
        }
        // the spell bar frees itself after a fizzle; the mana is plentiful
        eq_bot::time::sleep(Duration::from_secs(3)).await;
    }
    if !offered {
        return Err(format!(
            "no resurrection offer; the cleric's target {:?}, texts {:?}, messages {:?}, the corpse {corpse}",
            b.with_model(|m| m.target),
            b.with_model(|m| m.texts.clone()),
            b.with_model(|m| m.messages.clone()),
        ));
    }
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    w.push(Window {
        name: "the spell offers a resurrection".into(),
        notes: notes(name_a).await,
        bots: vec![since(cap, fa), since(cap_b, fb)],
    });
    let (fa, fb) = (mark(cap), mark(cap_b));
    let mut answer = bot.with_model(|m| m.last_rezz_request.clone());
    if answer.len() < 228 {
        return Err(format!("the offer is {} bytes", answer.len()));
    }
    // RoF2 Resurrect_Struct: action at 224
    answer[224..228].copy_from_slice(&1u32.to_le_bytes());
    bot.send_raw(eq_rof2::ops::OP_RezzAnswer, answer);
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    let _ = bot
        .wait_until(|m| m.zoned_in(), Duration::from_secs(30))
        .await;
    eq_bot::time::sleep(Duration::from_secs(4)).await;
    // The experience a resurrection gives back is in the player's memory and on the wire (OP_ExpUpdate, compared above) on both
    // stacks. Rust saves it at once (`add_resurrection_exp`, kept on purpose: a crash would lose it), the C++ never does here
    // (`Client::SetEXP` does not save, only `SetLevel` does, exp.cpp:996), so its row still has the exp of the death.
    let accepted: Vec<String> = notes(name_a)
        .await
        .into_iter()
        .map(|l| match l.strip_prefix("character_data ") {
            Some(r) => {
                let mut f: Vec<&str> = r.split(',').collect();
                if f.len() > 2 {
                    f[2] = "(saved exp not compared)";
                }
                format!("character_data {}", f.join(","))
            }
            None => l,
        })
        .collect();
    w.push(Window {
        name: "the player accepts".into(),
        notes: accepted,
        bots: vec![since(cap, fa), since(cap_b, fb)],
    });
    Ok(())
}
