//! The scenarios that carry items or songs: clickies (`cclick`), foci (`cfocus`) and bard songs (`cbard`), and the scroll
//! on the cursor of `cmem`.

use eq_bot::Bot;
use eq_bot::net::Capture;
use mysql_async::prelude::Queryable;
use std::collections::BTreeMap;

use super::{Act, Window, pick, win};

/// The focus items looked at: (label, items, what the windows cast with them). Each focus spell is limited to the
/// spells the casts below are (a maximum level, instant or beneficial or detrimental, no combat skill), found by reading
/// the limits of the focus spells; `pick_all` checks that the character may use each. Two items of one focus: which
/// applies.
const FOCI: &[(&str, &[u32], &[&str])] = &[
    ("124 spell damage", &[72842], &["nuke"]),
    ("125 healing", &[75468], &["heal"]),
    (
        "127 spell haste",
        &[68235, 25586],
        &["nuke", "heal", "selfbuff"],
    ),
    ("128 duration", &[1200], &["selfbuff"]),
    ("129 range", &[5975], &["nuke_far"]),
    ("132 mana, detrimental", &[8780], &["nuke"]),
    ("132 mana, beneficial", &[62389], &["heal"]),
];

/// The general slot (23 up) an item of `FOCI` is seeded in.
fn general_slot(entry: usize, n: usize) -> u32 {
    23 + FOCI[..entry].iter().map(|f| f.1.len()).sum::<usize>() as u32 + n as u32
}

/// The clickies: item kinds by what the click does, see `pick`.
const CLICKS: &[&str] = &["click_a", "click_b", "click_c", "click_d"];

/// `slots` of an item is a bit set of the equipment slots: the lowest bit is the slot.
fn worn_slot(mask: u32) -> u32 {
    mask.trailing_zeros()
}

pub fn seed_sql(kind: &str, p: &str, me: &str) -> Vec<String> {
    let picks = super::PICKS.lock().unwrap().clone();
    let put = |slot: u32, item: u32, charges: u32| {
        format!(
            "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) SELECT {me}, {slot}, {item}, {charges}"
        )
    };
    let mut v = vec![];
    match kind {
        // the scroll the scribe windows use is on the cursor
        "cmem" => v.push(put(33, picks["scroll"], 1)),
        "cclick" => {
            for k in CLICKS {
                if let Some(id) = picks.get(k) {
                    let charges = picks.get(&*format!("{k}_charges")).copied().unwrap_or(1);
                    let slot = picks[&*format!("{k}_slot")];
                    v.push(put(slot, *id, charges));
                }
            }
        }
        "cfocus" => {
            for (i, (_, items, _)) in FOCI.iter().enumerate() {
                for (n, item) in items.iter().enumerate() {
                    v.push(put(general_slot(i, n), *item, 1));
                }
            }
        }
        _ => {}
    }
    v
}

/// Look up the spells and items of the scenario: `picks` takes (name, id) pairs.
pub async fn pick_all(
    c: &mut mysql_async::Conn,
    kind: &str,
    class: u32,
    picks: &mut BTreeMap<&'static str, u32>,
) -> Result<(), String> {
    let cls = 1u32 << (class - 1);
    // an item a human of the class can use at the level
    let usable = format!(
        "(i.classes & {cls}) AND (i.races & 1) AND i.reqlevel <= {} AND i.itemclass = 0",
        super::LEVEL
    );
    match kind {
        "cbard" | "cfizzle" | "cskill" => {
            for (k, id) in [
                ("song1", 701u32),
                ("song2", 712),
                ("song3", 738),
                ("song4", 2601),
            ] {
                picks.insert(k, id);
            }
        }
        "cclick" => {
            // (name, the item's click type, further conditions): the click effect is a spell of the right target
            for (i, (k, ty, w)) in [
                ("click_a", 1, "i.maxcharges > 0 AND i.casttime > 0"),
                (
                    "click_b",
                    5,
                    "i.recastdelay > 0 AND i.recasttype > 0 AND i.casttime > 0",
                ),
                ("click_c", 3, "i.stackable = 0 AND i.casttime >= 0"),
                ("click_d", 4, "i.casttime >= 0"),
            ]
            .into_iter()
            .enumerate()
            {
                let q = format!(
                    "SELECT i.id, i.clickeffect, i.maxcharges, i.slots FROM items i JOIN spells_new s ON s.id = i.clickeffect \
                     WHERE {usable} AND i.clicktype = {ty} AND i.clicklevel <= {} AND s.targettype IN (5, 6) AND s.goodEffect = 1 AND {w} \
                     AND i.slots > 0 AND i.stackable = 0 ORDER BY i.id LIMIT 1",
                    super::LEVEL
                );
                let (id, spell, charges, slots): (u32, u32, i32, u32) = c
                    .query_first(&q)
                    .await
                    .map_err(|e| format!("{q}: {e}"))?
                    .ok_or(format!("no item for {q}"))?;
                let k: &'static str = k;
                // an item whose click needs it worn goes to its equipment slot, the others to a general slot
                let slot = if ty == 4 {
                    worn_slot(slots)
                } else {
                    23 + i as u32
                };
                picks.insert(Box::leak(format!("{k}_slot").into_boxed_str()), slot);
                picks.insert(k, id);
                picks.insert(Box::leak(format!("{k}_spell").into_boxed_str()), spell);
                picks.insert(
                    Box::leak(format!("{k}_charges").into_boxed_str()),
                    charges.max(1) as u32,
                );
            }
        }
        "cfocus" => {
            for (label, items, _) in FOCI {
                for item in *items {
                    let q = format!(
                        "SELECT i.slots FROM items i WHERE i.id = {item} AND {usable} AND i.slots > 0 AND i.focuseffect > 0"
                    );
                    let slots: u32 = c
                        .query_first(&q)
                        .await
                        .map_err(|e| format!("{q}: {e}"))?
                        .ok_or(format!(
                            "{label}: item {item} is not a focus a level {} class {class} may wear: {q}",
                            super::LEVEL
                        ))?;
                    let k: &'static str = Box::leak(format!("worn{item}").into_boxed_str());
                    picks.insert(k, worn_slot(slots));
                }
            }
        }
        _ => {}
    }
    Ok(())
}

pub async fn script(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    w: &mut Vec<Window>,
    (d, far, me): (u32, u32, u32),
) {
    let inv = "SELECT slot_id, item_id, charges FROM {p}inventory ORDER BY slot_id";
    match kind {
        "cclick" => {
            for (i, k) in CLICKS.iter().enumerate() {
                let slot = pick(&format!("{k}_slot")) as i16;
                let tries = if i == 0 { 5 } else { 3 };
                for n in 1..=tries {
                    let acts = [Act::Click(me, slot), Act::Wait(7500)];
                    win(bot, cap, w, &format!("click {k} (try {n})"), inv, &acts).await;
                }
            }
        }
        "cfocus" => {
            // the spells sit in the gems of the book: 0 nuke, 1 heal, 2 selfbuff
            let (nuke, heal, selfbuff) = (pick("nuke"), pick("heal"), pick("selfbuff"));
            for (i, (label, items, casts)) in FOCI.iter().enumerate() {
                let cast: Vec<Act> = casts
                    .iter()
                    .flat_map(|what| {
                        let (spell, target, gem) = match *what {
                            "nuke" => (nuke, d, 0),
                            "nuke_far" => (nuke, far, 0),
                            "heal" => (heal, me, 1),
                            _ => (selfbuff, me, 2),
                        };
                        [Act::Cast(spell, target, gem), Act::Wait(4500)]
                    })
                    .collect();
                win(
                    bot,
                    cap,
                    w,
                    &format!("{casts:?} before the focus {label}"),
                    "",
                    &cast,
                )
                .await;
                let mut equip = vec![];
                let mut off = vec![];
                for (n, item) in items.iter().enumerate() {
                    let (worn, from) = (pick(&format!("worn{item}")), general_slot(i, n));
                    equip.extend([
                        Act::Move(from, 33),
                        Act::Wait(300),
                        Act::Move(33, worn),
                        Act::Wait(500),
                    ]);
                    off.extend([
                        Act::Move(worn, 33),
                        Act::Wait(300),
                        Act::Move(33, from),
                        Act::Wait(500),
                    ]);
                }
                win(
                    bot,
                    cap,
                    w,
                    &format!("equip the focus {label} (items {items:?})"),
                    "",
                    &equip,
                )
                .await;
                win(
                    bot,
                    cap,
                    w,
                    &format!("{casts:?} with the focus {label}"),
                    "",
                    &cast,
                )
                .await;
                win(
                    bot,
                    cap,
                    w,
                    &format!("take the focus {label} off"),
                    "",
                    &off,
                )
                .await;
            }
        }
        _ => {
            // bard songs: one song, two pulses, a second song over it, a song while walking
            let (s1, s2, s3) = (pick("song1"), pick("song2"), pick("song3"));
            for (name, acts) in [
                ("sing a song", vec![Act::Cast(s1, me, 0), Act::Wait(14_000)]),
                (
                    "sing a second song over it",
                    vec![Act::Cast(s2, me, 1), Act::Wait(9000)],
                ),
                (
                    "sing a song on the target",
                    vec![
                        Act::Target(d as u16),
                        Act::Wait(300),
                        Act::Cast(s3, d, 2),
                        Act::Wait(9000),
                    ],
                ),
                (
                    "sing while walking",
                    vec![
                        Act::Cast(s1, me, 0),
                        Act::Wait(800),
                        Act::Walk(0.0, -6.0),
                        Act::Wait(8000),
                        Act::Walk(0.0, 6.0),
                    ],
                ),
            ] {
                win(bot, cap, w, name, "", &acts).await;
            }
        }
    }
}
