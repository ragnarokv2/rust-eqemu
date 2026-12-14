//! The scenarios that carry items or songs: clickies (`cclick`), foci (`cfocus`) and bard songs (`cbard`), and the scroll
//! on the cursor of `cmem`.

use eq_bot::Bot;
use eq_bot::net::Capture;
use mysql_async::prelude::Queryable;
use std::collections::BTreeMap;

use super::{Act, Window, pick, win};

/// The focus effects looked at: (the effect id of the focus spell, what the window casts).
const FOCI: &[(u32, &str)] = &[
    (124, "nuke"),     // spell damage
    (125, "heal"),     // healing
    (127, "nuke"),     // cast time (spell haste)
    (128, "selfbuff"), // duration
    (129, "nuke"),     // range
    (132, "nuke"),     // mana cost
];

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
            for (i, (spa, _)) in FOCI.iter().enumerate() {
                if let Some(id) = picks.get(&*format!("focus{spa}")) {
                    v.push(put(23 + i as u32, *id, 1));
                }
            }
            // a second, weaker item of the damage focus: which of two applies
            if let Some(id) = picks.get("focus124b") {
                v.push(put(29, *id, 1));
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
            for (spa, _) in FOCI {
                // the strongest item of the focus whose limits are a maximum spell level the scenario's spells are under
                let q = format!(
                    "SELECT i.id FROM items i JOIN spells_new s ON s.id = i.focuseffect WHERE {usable} \
                     AND s.effectid1 = {spa} AND s.effectid2 = 134 AND s.effect_base_value2 >= {} AND i.slots > 0 \
                     AND i.slots & 1 = 0 ORDER BY ABS(s.effect_base_value1) DESC, i.id LIMIT 2",
                    super::LEVEL
                );
                let ids: Vec<u32> = c.query(&q).await.map_err(|e| format!("{q}: {e}"))?;
                let first = *ids.first().ok_or(format!("no item for {q}"))?;
                let k: &'static str = Box::leak(format!("focus{spa}").into_boxed_str());
                picks.insert(k, first);
                if let (124, Some(second)) = (*spa, ids.get(1)) {
                    picks.insert("focus124b", *second);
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
    d: u32,
    me: u32,
) {
    let inv = "SELECT slot_id, item_id, charges FROM {p}inventory ORDER BY slot_id";
    match kind {
        "cclick" => {
            for (i, k) in CLICKS.iter().enumerate() {
                let slot = pick(&format!("{k}_slot")) as i16;
                let spell = pick(&format!("{k}_spell"));
                let tries = if i == 0 { 5 } else { 3 };
                for n in 1..=tries {
                    let acts = [Act::Click(spell, me, slot), Act::Wait(7500)];
                    win(bot, cap, w, &format!("click {k} (try {n})"), inv, &acts).await;
                }
            }
        }
        "cfocus" => {
            // the spells sit in the gems of the book: 0 nuke, 1 heal, 2 selfbuff
            let gem = |what: &str| match what {
                "nuke" => 0,
                "heal" => 1,
                _ => 2,
            };
            let (nuke, heal, selfbuff) = (pick("nuke"), pick("heal"), pick("selfbuff"));
            for (i, (spa, what)) in FOCI.iter().enumerate() {
                let item = pick(&format!("focus{spa}"));
                let worn = worn_slot(slots_of(item).await);
                let from = 23 + i as u32;
                let (spell, target) = match *what {
                    "nuke" => (nuke, d),
                    "heal" => (heal, me),
                    _ => (selfbuff, me),
                };
                let cast = [Act::Cast(spell, target, gem(what)), Act::Wait(5000)];
                win(
                    bot,
                    cap,
                    w,
                    &format!("{what} before the focus {spa}"),
                    "",
                    &cast,
                )
                .await;
                let equip = [Act::Move(from, worn), Act::Wait(800)];
                win(
                    bot,
                    cap,
                    w,
                    &format!("equip the focus {spa} (item {item})"),
                    "",
                    &equip,
                )
                .await;
                win(
                    bot,
                    cap,
                    w,
                    &format!("{what} with the focus {spa}"),
                    "",
                    &cast,
                )
                .await;
                let off = [Act::Move(worn, from), Act::Wait(800)];
                win(bot, cap, w, &format!("take the focus {spa} off"), "", &off).await;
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

/// `items.slots` of an item, from the scratch database.
async fn slots_of(item: u32) -> u32 {
    super::rows(&format!("SELECT slots FROM items WHERE id = {item}"))
        .await
        .first()
        .and_then(|r| r.parse().ok())
        .unwrap_or(0)
}
