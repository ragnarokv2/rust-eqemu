//! Stats: characters of a spread of race, class and level, with and without gear, zone in and ask for the stats window
//! (`Mob::SendStatsWindow`: AC, ATK, regeneration, resists, haste, heroic stats, hit points, mana, endurance); the
//! packets of the zone-in (profile, the first HP / mana / endurance reports) and the rows saved at the camp are compared.

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec};
use mysql_async::prelude::Queryable;

use super::create::{Combo, combos, name_of, spec, stats_of};
use super::{Ctx, Obs, all_rows, mark, since};

/// Put the character at the scenario's zone and start point (it was made in its race's start zone).
pub async fn seed_position(ctx: &Ctx, name: &str) -> bool {
    let (x, y, z, h) = ctx.zone.pos;
    ctx.sql(&format!(
        "UPDATE {{p}}character_data SET zone_id = {}, zone_instance = 0, x = {x}, y = {y}, z = {z}, heading = {h} WHERE name = '{name}'",
        ctx.zone.id
    ))
    .await
    .is_ok()
}

/// The stats button: OP_PopupResponse with POPUPID_UPDATE_SHOWSTATSWINDOW, answered by the report as a popup
/// (OP_OnLevelMessage). Returns the report as lines of text (the table cells and the lines of a row side by side).
pub async fn stats_window(bot: &mut Bot) -> Vec<String> {
    eq_bot::time::sleep(Duration::from_millis(500)).await;
    let before = bot.op_count(eq_rof2::ops::OP_OnLevelMessage);
    let mut b = vec![];
    b.extend(0u32.to_le_bytes());
    b.extend(1_000_000u32.to_le_bytes());
    bot.send_raw(eq_rof2::ops::OP_PopupResponse, b);
    let got = bot
        .wait_op(
            eq_rof2::ops::OP_OnLevelMessage,
            before,
            Duration::from_secs(5),
        )
        .await;
    eq_bot::time::sleep(Duration::from_millis(300)).await;
    if !got {
        return vec!["no stats window".into()];
    }
    vec![]
}

/// The report of the stats window as lines, from the popup the bot captured.
pub fn window_lines(entries: &[eq_bot::diff::Entry]) -> Vec<String> {
    let Some(e) = entries.iter().rev().find(|e| e.op == "OP_OnLevelMessage") else {
        return vec!["no stats window".into()];
    };
    // the title, then the text: the longest run of printable bytes is the HTML
    let text = e
        .body
        .split(|&c| c == 0)
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .max_by_key(|s| s.len())
        .unwrap_or_default();
    let mut out = vec![];
    let mut line = String::new();
    let mut tag = String::new();
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                if tag.starts_with("tr") || tag.starts_with("br") || tag.starts_with("/table") {
                    if !line.trim().is_empty() {
                        out.push(line.trim().to_string());
                    }
                    line.clear();
                } else if tag.starts_with("td") {
                    line.push_str(" | ");
                }
            }
            c if in_tag => tag.push(c),
            c => line.push(c),
        }
    }
    if !line.trim().is_empty() {
        out.push(line.trim().to_string());
    }
    // the current hit points, mana and endurance move with the regeneration tick (6 seconds, on the zone's own clock):
    // the maximum is the number that follows from the character
    out.iter_mut().for_each(|l| {
        if ["| Health", "| Mana", "| Endurance"]
            .iter()
            .any(|p| l.starts_with(p))
            && let Some((head, tail)) = l.split_once(" / ")
        {
            let name = head.split('|').nth(1).unwrap_or("").trim();
            *l = format!("| {name} | max {tail}");
        }
    });
    out
}

/// One character of the plan: the combination, its level and the gear it wears (slot, item).
pub struct Plan {
    pub label: String,
    pub combo: Combo,
    pub level: u32,
    pub gear: Vec<(u32, u32)>,
    /// (worn slot, item) of the items a character carries in the general slots 23.. and wears after the zone-in
    pub swap: Vec<(u32, u32)>,
}

const CLASSES: u32 = 16;

/// The first combination of `class` after `skip` of them (so that the races of a class rotate).
pub fn pick(all: &[Combo], class: u32, skip: usize) -> Combo {
    let of: Vec<&Combo> = all.iter().filter(|c| c.class == class).collect();
    // one per race: a race has many deity and zone rows
    let mut races: Vec<&Combo> = vec![];
    for c in of {
        if !races.iter().any(|r| r.race == c.race) {
            races.push(c);
        }
    }
    races[skip % races.len()].clone()
}

/// The properties a set of gear is picked for: the SQL that orders the candidates of a slot.
const SETS: &[(&str, &str)] = &[
    (
        "stats",
        "astr + asta + aagi + adex + aint + awis + acha + hp / 20 + mana / 20 + endur / 20",
    ),
    (
        "heroic",
        "heroic_str + heroic_sta + heroic_agi + heroic_dex + heroic_int + heroic_wis + heroic_cha",
    ),
    (
        "resists",
        "mr + cr + dr + fr + pr + svcorruption + heroic_mr + heroic_cr + heroic_dr + heroic_fr + heroic_pr + heroic_svcorrup",
    ),
    ("combat", "ac * 2 + attack + haste * 3"),
    (
        "regen",
        "regen * 5 + manaregen * 5 + enduranceregen * 5 + spellshield + strikethrough + avoidance + accuracy + shielding + stunresist + dotshielding + healamt + spelldmg",
    ),
    (
        "worn",
        "IF(worneffect BETWEEN 1 AND 40000, 1000, 0) + IF(focuseffect BETWEEN 1 AND 40000, 500, 0) + IF(proceffect BETWEEN 1 AND 40000, 100, 0)",
    ),
    // an item of a level above the character's: it counts for nothing (Client::AddItemBonuses)
    ("overlevel", "ac + astr"),
    // an item for the other classes: it counts for nothing either
    ("wrongclass", "ac + astr"),
];

/// The best item of a set for every worn slot the character may use (usable by every race and class, the required
/// level at most the character's), or for `overlevel` / `wrongclass` the ones it may not. With `Some(worn)`, no lore item
/// that conflicts with one already picked or with `worn` (`Client::CheckLoreConflict`). With `None` the best of every slot
/// as it is, a lore item twice where it is the best of two: both servers delete the copy at zone-in, after the bonuses are
/// calculated, and count it until the next calculation.
pub async fn gear(
    ctx: &Ctx,
    set: &str,
    level: u32,
    class: u32,
    worn: Option<&[u32]>,
) -> Vec<(u32, u32)> {
    let unique = worn.is_some();
    let worn = worn.unwrap_or_default();
    let order = SETS.iter().find(|(n, _)| *n == set).unwrap().1;
    let mut c = ctx.pool.get_conn().await.unwrap();
    let mut v: Vec<(u32, u32)> = vec![];
    let mut groups: Vec<i32> = c
        .query(format!(
            "SELECT loregroup FROM items WHERE id IN (0{})",
            worn.iter().map(|id| format!(", {id}")).collect::<String>()
        ))
        .await
        .unwrap();
    let who = match set {
        "overlevel" => {
            format!("races = 65535 AND classes = 65535 AND reqlevel > {level} AND reqlevel < 255")
        }
        "wrongclass" => format!(
            "races = 65535 AND classes <> 65535 AND classes <> 0 AND (classes & (1 << {})) = 0 AND reqlevel <= {level}",
            class - 1
        ),
        _ => format!("races = 65535 AND classes = 65535 AND reqlevel <= {level}"),
    };
    // one scan of `items` for all the slots: a query for each slot was most of the gear scenario's time
    let ranked: Vec<(u32, i32, i64)> = c
        .query(format!(
            "SELECT id, loregroup, slots FROM items WHERE itemclass = 0 AND {who} AND bagslots = 0 \
             AND augtype = 0 AND stackable = 0 ORDER BY ({order}) DESC, id"
        ))
        .await
        .unwrap();
    // not the charm slot (0): left out since the runs where its item packet differed (fixed, DIFF_STATS.md)
    for slot in 1..=22u32 {
        // the best one that is no lore conflict with what is picked: a group above 0 once, -1 one of each item
        let conflicts = |id: u32, group: i32| {
            group != 0 && (worn.contains(&id) || v.iter().any(|&(_, p)| p == id))
                || group > 0 && groups.contains(&group)
        };
        let best = ranked
            .iter()
            .filter(|&&(_, _, slots)| slots & (1 << slot) != 0)
            .take(60)
            .find(|&&(id, group, _)| !unique || !conflicts(id, group));
        if let Some(&(id, group, _)) = best {
            groups.push(group);
            v.push((slot, id));
        }
    }
    v
}

fn plans_of(kind: &str) -> Vec<(String, Combo, u32, Option<&'static str>)> {
    // (label, class, level, gear set), the combination is picked in `play`
    let mut v = vec![];
    if kind == "sstat" {
        for lvl in [1u32, 20, 50, 65, 100] {
            for class in 1..=CLASSES {
                v.push((
                    format!("level {lvl} class {class}"),
                    Combo {
                        race: 0,
                        class,
                        deity: 0,
                        zone: 0,
                        base: [0; 7],
                        points: lvl,
                    },
                    lvl,
                    None,
                ));
            }
        }
    } else {
        for (li, lvl) in [20u32, 65, 100].into_iter().enumerate() {
            for (si, (set, _)) in SETS.iter().enumerate() {
                let class = ((li * SETS.len() + si) as u32 % CLASSES) + 1;
                v.push((
                    format!("level {lvl} class {class} gear {set}"),
                    Combo {
                        race: 0,
                        class,
                        deity: 0,
                        zone: 0,
                        base: [0; 7],
                        points: lvl,
                    },
                    lvl,
                    Some(*set),
                ));
            }
        }
    }
    v
}

pub async fn play(kind: &str, ctx: &Ctx) -> Vec<Obs> {
    let all = combos(ctx).await;
    let mut plans: Vec<Plan> = vec![];
    for (i, (label, c, level, set)) in plans_of(kind).into_iter().take(super::limit()).enumerate() {
        let combo = pick(&all, c.class, i / CLASSES as usize + i);
        let (worn, swap) = match set {
            Some(s) => {
                // the set after it in the list is what the character puts on once it is in the zone
                let at = SETS.iter().position(|(n, _)| *n == s).unwrap();
                let other = SETS[(at + 1) % SETS.len()].0;
                // the first plan keeps its duplicate lore items (`gear`)
                let worn = gear(ctx, s, level, combo.class, (i > 0).then_some(&[][..])).await;
                let ids: Vec<u32> = worn.iter().map(|&(_, id)| id).collect();
                let swap = gear(ctx, other, level, combo.class, Some(&ids)).await;
                (
                    worn,
                    swap.into_iter()
                        .filter(|(slot, _)| *slot != 22)
                        .take(4)
                        .collect(),
                )
            }
            None => (vec![], vec![]),
        };
        plans.push(Plan {
            label: format!("{label} race {}", combo.race),
            combo,
            level,
            gear: worn,
            swap,
        });
    }
    if kind == "sstat" {
        // every race once, at level 50, with the first class that has it
        let mut seen = vec![];
        for c in &all {
            if !seen.contains(&c.race) {
                seen.push(c.race);
                plans.push(Plan {
                    label: format!("level 50 race {} class {}", c.race, c.class),
                    combo: c.clone(),
                    level: 50,
                    gear: vec![],
                    swap: vec![],
                });
            }
        }
    }
    plans.truncate(super::limit());
    eprintln!("diff_stats {kind}: {} characters", plans.len());
    let (made, mut obs) = make(ctx, &plans, 8).await;
    for (acct, label, s) in &made {
        let p = plans.iter().find(|p| &p.label == label).unwrap();
        obs.extend(one(ctx, *acct, p, s).await);
    }
    obs
}

/// The characters of `plans`, eight to an account, made through world: (account number, label, spec) of the ones the
/// world accepted, and an observation for each it refused.
pub async fn make(
    ctx: &Ctx,
    plans: &[Plan],
    per: usize,
) -> (Vec<(usize, String, CharSpec)>, Vec<Obs>) {
    let (mut made, mut obs) = (vec![], vec![]);
    for (acct, chunk) in plans.chunks(per).enumerate() {
        let (cfg, _cap) = ctx.capturing();
        let mut bot = Bot::connect(cfg).await.expect("connect");
        bot.login(&format!("stat{acct:03}"), "botpass")
            .await
            .expect("login");
        for (j, p) in chunk.iter().enumerate() {
            let i = acct * per + j;
            let name = name_of(i);
            let s = spec(&name, &p.combo, i as u32 % 2, stats_of(&p.combo, i));
            match bot.create_character(&s).await {
                Ok(_) => made.push((acct, p.label.clone(), s)),
                Err(e) => obs.push(Obs {
                    label: format!("create {}", p.label),
                    entries: vec![],
                    notes: vec![format!("{e}")],
                }),
            }
        }
    }
    (made, obs)
}

/// What an equipment change brought. A new hit point maximum is told at once by the Rust zone and on the next report timer
/// by C++ (DIFF_STATS.md, Open), so of `OP_HPUpdate` the last maximum is compared.
fn changed(bot: &Bot, label: String, mut entries: Vec<eq_bot::diff::Entry>) -> Obs {
    let me = bot.with_model(|m| m.me.id);
    let last = super::regen::series(&entries, "OP_HPUpdate", me)
        .last()
        .map(|x| x.1);
    entries.retain(|e| e.op != "OP_HPUpdate");
    Obs {
        label,
        entries,
        notes: vec![format!("last reported hp maximum: {last:?}")],
    }
}

/// Seed one character (level, gear, the zone), zone in, ask for the stats window, camp; what came and what was saved.
pub async fn one(ctx: &Ctx, acct: usize, p: &Plan, s: &CharSpec) -> Vec<Obs> {
    let name = &s.name;
    assert!(seed_position(ctx, name).await);
    let mut qs = vec![format!(
        "UPDATE {{p}}character_data SET level = {} WHERE name = '{name}'",
        p.level
    )];
    for (slot, item) in &p.gear {
        qs.push(format!(
            "REPLACE INTO {{p}}inventory (character_id, slot_id, item_id, charges) SELECT id, {slot}, {item}, 1 FROM {{p}}character_data WHERE name = '{name}'"
        ));
    }
    // what it puts on once it is in: the general slots from 23
    for (i, (_, item)) in p.swap.iter().enumerate() {
        qs.push(format!(
            "REPLACE INTO {{p}}inventory (character_id, slot_id, item_id, charges) SELECT id, {}, {item}, 1 FROM {{p}}character_data WHERE name = '{name}'",
            23 + i
        ));
    }
    ctx.sqls(&qs).await.expect("seed");
    let (cfg, cap): (_, Capture) = ctx.capturing();
    let mut bot = Bot::connect(cfg).await.expect("connect");
    bot.login(&format!("stat{acct:03}"), "botpass")
        .await
        .expect("login");
    let from = mark(&cap);
    let r = bot.enter_world(name).await;
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let mut out = vec![];
    if let Err(e) = &r {
        out.push(Obs {
            label: format!("zone-in {}", p.label),
            entries: since(&cap, from, "zone"),
            notes: vec![format!("did not enter: {e}")],
        });
        return out;
    }
    let enter = since(&cap, from, "zone");
    let w_from = mark(&cap);
    let _ = stats_window(&mut bot).await;
    let window = since(&cap, w_from, "zone");
    out.push(Obs {
        label: format!("zone-in {}", p.label),
        entries: enter,
        notes: vec![],
    });
    out.push(Obs {
        label: format!("stats window {}", p.label),
        entries: vec![],
        notes: window_lines(&window),
    });
    if !p.swap.is_empty() {
        // wear the carried items (the stats are recalculated at each: CalcBonuses), then take one off again
        let from = mark(&cap);
        for (i, (slot, _)) in p.swap.iter().enumerate() {
            put_on(&bot, 23 + i as u32, *slot).await;
        }
        settle().await;
        out.push(changed(
            &bot,
            format!("equipping {}", p.label),
            since(&cap, from, "zone"),
        ));
        let w_from = mark(&cap);
        let _ = stats_window(&mut bot).await;
        out.push(Obs {
            label: format!("stats window after equipping {}", p.label),
            entries: vec![],
            notes: window_lines(&since(&cap, w_from, "zone")),
        });
        let from = mark(&cap);
        put_on(&bot, p.swap[0].0, 23).await;
        settle().await;
        out.push(changed(
            &bot,
            format!("taking one off {}", p.label),
            since(&cap, from, "zone"),
        ));
        let w_from = mark(&cap);
        let _ = stats_window(&mut bot).await;
        out.push(Obs {
            label: format!("stats window after taking one off {}", p.label),
            entries: vec![],
            notes: window_lines(&since(&cap, w_from, "zone")),
        });
    }
    let _ = bot.camp(Duration::from_millis(300)).await;
    eq_bot::time::sleep(Duration::from_millis(500)).await;
    out.push(Obs {
        label: format!("rows {}", p.label),
        entries: vec![],
        notes: all_rows(ctx, name).await,
    });
    out
}

/// A bit more than the zone's 6 second tick: the C++ recalculates the attack rating, the maximums and the regeneration
/// on that tick (`Client::Process`), so a window asked for sooner shows a state that depends on where the tick fell.
async fn settle() {
    eq_bot::time::sleep(Duration::from_millis(6600)).await;
}

/// What a client does to move an item: up to the cursor (slot 33), then down to where it goes.
async fn put_on(bot: &Bot, from: u32, to: u32) {
    bot.move_item_slot(from, 33, 0);
    eq_bot::time::sleep(Duration::from_millis(300)).await;
    bot.move_item_slot(33, to, 0);
    eq_bot::time::sleep(Duration::from_millis(500)).await;
}

/// What `sitem` tries one at a time: a column of `items` and the item that has the most of it among those every race
/// and class may wear (so that a difference of the stats window names the property that carries it).
const PROPERTIES: &[&str] = &[
    "astr",
    "asta",
    "aagi",
    "adex",
    "aint",
    "awis",
    "acha",
    "hp",
    "mana",
    "endur",
    "ac",
    "attack",
    "haste",
    "regen",
    "manaregen",
    "enduranceregen",
    "mr",
    "cr",
    "dr",
    "fr",
    "pr",
    "svcorruption",
    "heroic_str",
    "heroic_sta",
    "heroic_agi",
    "heroic_dex",
    "heroic_int",
    "heroic_wis",
    "heroic_cha",
    "heroic_mr",
    "heroic_cr",
    "heroic_dr",
    "heroic_fr",
    "heroic_pr",
    "heroic_svcorrup",
    "accuracy",
    "avoidance",
    "shielding",
    "spellshield",
    "strikethrough",
    "stunresist",
    "dotshielding",
    "damageshield",
    "dsmitigation",
    "healamt",
    "spelldmg",
    "combateffects",
    "clairvoyance",
    "backstabdmg",
    "extradmgamt",
    "worneffect",
    "focuseffect",
    "proceffect",
];

/// The item of `property` (the highest value) that fits `slot`-less: any worn slot but the ammo and the power source.
async fn item_of(ctx: &Ctx, property: &str, level: u32) -> Option<(u32, u32, i64)> {
    let mut c = ctx.pool.get_conn().await.unwrap();
    // the effect columns are spell ids: the lowest valid id is as good as any, a stat the highest value
    let order = if matches!(property, "worneffect" | "focuseffect" | "proceffect") {
        "id"
    } else {
        property
    };
    let q = format!(
        "SELECT id, slots, {property} FROM items WHERE itemclass = 0 AND races = 65535 AND classes = 65535 AND reqlevel <= {level} \
         AND bagslots = 0 AND augtype = 0 AND stackable = 0 AND (slots & 0x1FFFFF) <> 0 AND {property} > 0 AND {property} < 30000 \
         ORDER BY {order} DESC, id LIMIT 1"
    );
    let r: Option<(u32, u32, i64)> = c.query_first(q).await.unwrap();
    r.map(|(id, slots, v)| (id, (slots & 0x1FFFFF).trailing_zeros(), v))
}

/// The level of the characters of `sitem` (65), `EQBOT_STATS_ITEM_LEVEL` for another: the items are the best of their property that
/// the level may wear, and an item above its recommended level counts for less.
fn item_level() -> u32 {
    std::env::var("EQBOT_STATS_ITEM_LEVEL")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(65)
}

/// `sitem`: one character per class in `CLASSES_OF_SITEM`, naked, zones in and wears the items of `PROPERTIES` one after
/// the other (eight to a session, carried in the general slots 23..30), asking for the stats window with each on and
/// with none on.
pub async fn items(ctx: &Ctx) -> Vec<Obs> {
    let all = combos(ctx).await;
    let mut found = vec![];
    for p in PROPERTIES {
        if let Some((id, slot, v)) = item_of(ctx, p, item_level()).await {
            found.push((*p, id, slot, v));
        }
    }
    eprintln!("diff_stats sitem: {} items {:?}", found.len(), found);
    let mut plans = vec![];
    for class in [1u32, 12] {
        for (n, chunk) in found.chunks(8).enumerate() {
            plans.push((
                Plan {
                    label: format!("class {class} items {n}"),
                    combo: pick(&all, class, 0),
                    level: item_level(),
                    gear: vec![],
                    swap: chunk.iter().map(|(_, id, slot, _)| (*slot, *id)).collect(),
                },
                chunk.to_vec(),
            ));
        }
    }
    plans.truncate(super::limit());
    let ps: Vec<Plan> = plans
        .iter()
        .map(|(p, _)| Plan {
            label: p.label.clone(),
            combo: p.combo.clone(),
            level: p.level,
            gear: vec![],
            swap: p.swap.clone(),
        })
        .collect();
    let (made, mut obs) = make(ctx, &ps, 8).await;
    for (acct, label, s) in &made {
        let (p, chunk) = plans.iter().find(|(p, _)| &p.label == label).unwrap();
        let name = &s.name;
        assert!(seed_position(ctx, name).await);
        let mut qs = vec![format!(
            "UPDATE {{p}}character_data SET level = {} WHERE name = '{name}'",
            p.level
        )];
        for (i, (_, item)) in p.swap.iter().enumerate() {
            qs.push(format!(
                "REPLACE INTO {{p}}inventory (character_id, slot_id, item_id, charges) SELECT id, {}, {item}, 1 FROM {{p}}character_data WHERE name = '{name}'",
                23 + i
            ));
        }
        ctx.sqls(&qs).await.expect("seed");
        let (cfg, cap): (_, Capture) = ctx.capturing();
        let mut bot = Bot::connect(cfg).await.expect("connect");
        bot.login(&format!("stat{acct:03}"), "botpass")
            .await
            .expect("login");
        if let Err(e) = bot.enter_world(name).await {
            obs.push(Obs {
                label: format!("zone-in {label}"),
                entries: vec![],
                notes: vec![format!("did not enter: {e}")],
            });
            continue;
        }
        eq_bot::time::sleep(Duration::from_secs(1)).await;
        eprintln!(
            "diff_stats sitem: {label}: the bot's inventory {:?}",
            bot.with_model(|m| m.inv.clone())
        );
        let from = mark(&cap);
        let _ = stats_window(&mut bot).await;
        obs.push(Obs {
            label: format!("naked {label}"),
            entries: vec![],
            notes: window_lines(&since(&cap, from, "zone")),
        });
        for (i, (prop, id, slot, _)) in chunk.iter().enumerate() {
            let from = mark(&cap);
            put_on(&bot, 23 + i as u32, *slot).await;
            settle().await;
            let _ = stats_window(&mut bot).await;
            let seen = since(&cap, from, "zone");
            // what the zone said of the maximums (the current values move with the regeneration tick)
            let me = bot.with_model(|m| m.me.id);
            let mut notes = window_lines(&seen);
            for (name, op) in [
                ("hp", "OP_HPUpdate"),
                ("mana", "OP_ManaUpdate"),
                ("endurance", "OP_EnduranceUpdate"),
            ] {
                // the last report: a client is told of a change at once (Rust) or on the next report timer (C++), so the
                // reports in between are not the same
                let last = super::regen::series(&seen, op, me).last().map(|x| x.1);
                notes.push(format!("last reported {name} maximum: {last:?}"));
            }
            obs.push(Obs {
                label: format!("wearing {prop} {id} in {slot}, {label}"),
                entries: seen
                    .iter()
                    .filter(|e| {
                        matches!(
                            e.op.as_str(),
                            "OP_SpecialMesg" | "OP_FormattedMessage" | "OP_Buff" | "OP_BuffCreate"
                        )
                    })
                    .cloned()
                    .collect(),
                notes,
            });
            put_on(&bot, *slot, 23 + i as u32).await;
        }
        let from = mark(&cap);
        let _ = stats_window(&mut bot).await;
        obs.push(Obs {
            label: format!("naked again {label}"),
            entries: vec![],
            notes: window_lines(&since(&cap, from, "zone")),
        });
        let _ = bot.camp(Duration::from_millis(300)).await;
        eq_bot::time::sleep(Duration::from_millis(500)).await;
    }
    obs
}
