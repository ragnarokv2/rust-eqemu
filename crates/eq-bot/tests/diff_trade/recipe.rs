//! The recipe window and the world container (`trecipe`): `OP_RecipesSearch`, `OP_RecipesFavorite`, `OP_RecipeDetails`,
//! the forge's click and a combine that succeeds for certain (`nofail`, trivial 0), one that fails and gives back what
//! its recipe says, and a combine in a kit. The recipes are rows of the scenario's own (ids 99991001 and up; the stock
//! ones are deleted so that a search lists only them, whatever order a `GROUP BY` gives).

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec};
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

use super::window;
use crate::diff_economy::{Window, give, mark, nap, rows, since};

const A: u32 = 1726;
const B: u32 = 5598;
const C: u32 = 6915;
const D: u32 = 8007;
const E: u32 = 8013;
const KIT: u32 = 17128;
const OUT: u32 = 9124;
/// The world container's object type and the kit's `bagtype`.
const FORGE: u32 = 16;
const KIT_TYPE: u32 = 18;
const OBJECT: u32 = 991001;
/// Baking.
const SKILL: u32 = 60;

/// id, tradeskill needed, trivial, nofail, must_learn, enabled, container, components (item, count), result, on failure
struct R {
    id: u32,
    trivial: u32,
    nofail: u32,
    must_learn: u32,
    enabled: u32,
    container: u32,
    comps: &'static [(u32, u32)],
    success: (u32, u32),
    fail: (u32, u32),
}

const RECIPES: &[R] = &[
    // 1: certain success in the forge
    R {
        id: 99991001,
        trivial: 0,
        nofail: 1,
        must_learn: 0,
        enabled: 1,
        container: FORGE,
        comps: &[(A, 1), (B, 1)],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // 2: all but certain to fail (skill 0 against trivial 500: a 5 % chance), gives D back
    R {
        id: 99991002,
        trivial: 500,
        nofail: 0,
        must_learn: 0,
        enabled: 1,
        container: FORGE,
        comps: &[(D, 1), (E, 1)],
        success: (OUT, 1),
        fail: (C, 2),
    },
    // 3: must be learned (low bits 1), not learned
    R {
        id: 99991003,
        trivial: 0,
        nofail: 1,
        must_learn: 1,
        enabled: 1,
        container: FORGE,
        comps: &[(C, 1), (D, 1)],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // 4: disabled
    R {
        id: 99991004,
        trivial: 0,
        nofail: 1,
        must_learn: 0,
        enabled: 0,
        container: FORGE,
        comps: &[(D, 1), (E, 1)],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // 5: unlisted (must_learn bit 0x20)
    R {
        id: 99991005,
        trivial: 0,
        nofail: 1,
        must_learn: 0x20,
        enabled: 1,
        container: FORGE,
        comps: &[(A, 1), (E, 1)],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // 6: trivial 200, more than 50 above the skill: hidden until made once
    R {
        id: 99991006,
        trivial: 200,
        nofail: 1,
        must_learn: 0,
        enabled: 1,
        container: FORGE,
        comps: &[(A, 1), (C, 1)],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // 7: the same, made once (the seed gives it a `char_recipe_list` row with a count)
    R {
        id: 99991007,
        trivial: 210,
        nofail: 1,
        must_learn: 0,
        enabled: 1,
        container: FORGE,
        comps: &[(A, 1), (D, 1)],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // 8: a recipe of the kit
    R {
        id: 99991008,
        trivial: 0,
        nofail: 1,
        must_learn: 0,
        enabled: 1,
        container: KIT,
        comps: &[(A, 1), (C, 1)],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // 9: eleven kinds of component: the details window answers nothing
    R {
        id: 99991009,
        trivial: 20,
        nofail: 1,
        must_learn: 0,
        enabled: 1,
        container: FORGE,
        comps: &[
            (1001, 1),
            (1002, 1),
            (1003, 1),
            (1004, 1),
            (1005, 1),
            (1006, 1),
            (A, 1),
            (B, 1),
            (C, 1),
            (D, 1),
            (E, 1),
        ],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // 10: one component twice
    R {
        id: 99991010,
        trivial: 30,
        nofail: 1,
        must_learn: 0,
        enabled: 1,
        container: FORGE,
        comps: &[(A, 3)],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // 11: must_learn 2: a combine allows it unlearned, the search hides it
    R {
        id: 99991011,
        trivial: 40,
        nofail: 1,
        must_learn: 2,
        enabled: 1,
        container: FORGE,
        comps: &[(B, 1), (E, 1)],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // 12: must be learned, and learned (the seed gives it a row with a count of 0)
    R {
        id: 99991012,
        trivial: 50,
        nofail: 1,
        must_learn: 1,
        enabled: 1,
        container: FORGE,
        comps: &[(C, 1), (E, 1)],
        success: (OUT, 1),
        fail: (0, 0),
    },
];

pub async fn prepare(c: &mut mysql_async::Conn, spec: &CharSpec) -> Result<(), String> {
    let (x, y, z, h): (f32, f32, f32, f32) = c
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("the start point")?;
    let mut qs = vec![
        "DELETE FROM tradeskill_recipe".to_string(),
        "DELETE FROM tradeskill_recipe_entries".to_string(),
    ];
    for r in RECIPES {
        qs.push(format!(
            "INSERT INTO tradeskill_recipe (id, name, tradeskill, skillneeded, trivial, nofail, replace_container, notes, must_learn, learned_by_item_id, quest, enabled) \
             VALUES ({0}, 'Trade recipe {1}', {SKILL}, 0, {2}, {3}, 0, '', {4}, 0, 0, {5})",
            r.id,
            r.id - 99991000,
            r.trivial,
            r.nofail,
            r.must_learn,
            r.enabled
        ));
        let e = |item: u32, s: u32, f: u32, comp: u32, cont: u32| {
            format!(
                "INSERT INTO tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, iscontainer, salvagecount) \
                 VALUES ({}, {item}, {s}, {f}, {comp}, {cont}, 0)",
                r.id
            )
        };
        qs.push(e(r.container, 0, 0, 0, 1));
        for (item, n) in r.comps {
            qs.push(e(*item, 0, 0, *n, 0));
        }
        qs.push(e(r.success.0, r.success.1, 0, 0, 0));
        if r.fail.0 != 0 {
            qs.push(e(r.fail.0, 0, r.fail.1, 0, 0));
        }
    }
    // the forge: a copy of a stock object of the type, next to the start point
    qs.push(format!(
        "CREATE TEMPORARY TABLE t_obj SELECT * FROM object WHERE type = {FORGE} ORDER BY id LIMIT 1"
    ));
    qs.push(format!(
        "UPDATE t_obj SET id = {OBJECT}, zoneid = {}, version = 0, xpos = {}, ypos = {}, zpos = {z}, heading = {h}, itemid = 0, charges = 0",
        spec.start_zone,
        x + 4.0,
        y + 4.0
    ));
    qs.push("INSERT INTO object SELECT * FROM t_obj".to_string());
    for q in qs {
        c.query_drop(&q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    Ok(())
}

pub fn seed_sql(p: &str, name: &str) -> Vec<String> {
    let mut v = vec![
        format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ),
        give_item(p, name, 23, KIT, 1),
        give_item(p, name, 24, 17310, 1),
        give_item(p, name, 25, A, 1),
        give_item(p, name, 26, 57262, 1),
        give_item(p, name, 27, C, 1),
    ];
    // satchel 1: A B for the certain success, D E three times for the combines that fail; satchel 2: C D, B E, C E
    for (bag_slot, items) in [
        (24, [A, B, D, E, D, E, D, E]),
        (26, [C, D, B, E, C, E, 0, 0]),
    ] {
        for (i, item) in items.into_iter().enumerate().filter(|(_, it)| *it != 0) {
            v.push(give_item(p, name, bag(bag_slot, i as u32) as i32, item, 1));
        }
    }
    for (recipe, made) in [(99991007, 3), (99991012, 0)] {
        v.push(format!(
            "REPLACE INTO {p}char_recipe_list (char_id, recipe_id, madecount) SELECT id, {recipe}, {made} FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    v
}

fn give_item(p: &str, name: &str, slot: i32, item: u32, charges: u32) -> String {
    give(p, name, slot, charges, &format!("id = {item}"))
}

/// The general slot's bag slot `i` (the server's numbering: a bag has 200 slots).
fn bag(general: u32, i: u32) -> u32 {
    4010 + (general - 23) * 200 + i
}

fn pad(s: &str, n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    v[..s.len()].copy_from_slice(s.as_bytes());
    v
}

/// `RecipesSearch_Struct` of RoF2 (80 bytes).
fn search(object_type: u32, some_id: u32, lo: u32, hi: u32, query: &str) -> Vec<u8> {
    let mut b = vec![];
    for v in [object_type, some_id, lo, hi] {
        b.extend(v.to_le_bytes());
    }
    b.extend(pad(query, 56));
    b.extend([0u8; 8]);
    b
}

/// `TradeskillFavorites_Struct` of RoF2 (2008 bytes): the container and 500 recipe ids.
fn favorites(object_type: u32, some_id: u32, ids: &[u32]) -> Vec<u8> {
    let mut b = vec![];
    for v in [object_type, some_id] {
        b.extend(v.to_le_bytes());
    }
    let mut list = vec![0u32; 500];
    list[..ids.len()].copy_from_slice(ids);
    for v in list {
        b.extend(v.to_le_bytes());
    }
    b
}

fn destroy_cursor() -> Vec<u8> {
    let mut b = crate::diff_items::slot_bytes(33);
    b.extend(crate::diff_items::slot_bytes(-1));
    b.extend(0u32.to_le_bytes());
    b
}

/// The charges of the failure item the character holds anywhere (what a failed combine of recipe 2 gave back).
async fn returned() -> Vec<String> {
    rows("SELECT SUM(charges) FROM {p}inventory WHERE item_id = 6915").await
}

/// What the character holds and has learned, as the database says.
async fn notes() -> Vec<String> {
    let mut v = rows(
        "SELECT i.slot_id, i.item_id, i.charges FROM {p}inventory i \
         JOIN {p}character_data c ON c.id = i.character_id ORDER BY i.slot_id",
    )
    .await;
    v.extend(rows("SELECT recipe_id, madecount FROM {p}char_recipe_list ORDER BY recipe_id").await);
    v
}

pub async fn step(bot: &mut Bot, cap: &Capture) -> Result<Vec<Window>, (Vec<Window>, String)> {
    let mut w = vec![];
    match run(bot, cap, &mut w).await {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

/// The string id (336 failed, 339 succeeded, 334 no such combine) of the last tradeskill line in these packets.
fn outcome(t: &[eq_bot::diff::Entry]) -> Option<u32> {
    let mut found = None;
    for e in t
        .iter()
        .filter(|e| matches!(e.op.as_str(), "OP_FormattedMessage" | "OP_SimpleMessage"))
    {
        for at in [0usize, 4] {
            if let Some(b) = e.body.get(at..at + 4) {
                let id = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                if [334, 336, 339].contains(&id) {
                    found = Some(id);
                }
            }
        }
    }
    found
}

async fn run(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>) -> Result<(), String> {
    nap().await;
    let n = notes().await;
    window!(w, "search the forge: every recipe", [cap], n.clone(), {
        bot.send_raw(ops::OP_RecipesSearch, search(FORGE, 0, 0, 1000, ""));
    });
    window!(w, "search by name", [cap], n.clone(), {
        bot.send_raw(
            ops::OP_RecipesSearch,
            search(FORGE, 0, 0, 1000, "recipe (1|2|3)$"),
        );
    });
    window!(w, "search by trivial 25 to 300", [cap], n.clone(), {
        bot.send_raw(ops::OP_RecipesSearch, search(FORGE, 0, 25, 300, ""));
    });
    window!(w, "search a container nobody uses", [cap], n.clone(), {
        bot.send_raw(ops::OP_RecipesSearch, search(17, 0, 0, 1000, ""));
    });
    window!(
        w,
        "search the kit by its type and item",
        [cap],
        n.clone(),
        {
            bot.send_raw(ops::OP_RecipesSearch, search(KIT_TYPE, KIT, 0, 1000, ""));
        }
    );
    window!(
        w,
        "search with a regular expression that is wrong",
        [cap],
        n.clone(),
        {
            bot.send_raw(ops::OP_RecipesSearch, search(FORGE, 0, 0, 1000, "(recipe"));
        }
    );
    window!(w, "search a name nobody has", [cap], n.clone(), {
        bot.send_raw(ops::OP_RecipesSearch, search(FORGE, 0, 0, 1000, "zzzz"));
    });
    window!(w, "favorites", [cap], n.clone(), {
        bot.send_raw(
            ops::OP_RecipesFavorite,
            favorites(
                FORGE,
                0,
                &[
                    99991001, 99991003, 99991004, 99991005, 99991006, 99991007, 99991011, 99991012,
                    99991008, 77,
                ],
            ),
        );
    });
    window!(w, "favorites with nothing in the list", [cap], n.clone(), {
        bot.send_raw(ops::OP_RecipesFavorite, favorites(FORGE, 0, &[]));
    });
    for (name, id) in [
        ("details of a recipe of two components", 99991001u32),
        ("details of a component taken three times", 99991010),
        ("details of a recipe with eleven components", 99991009),
        ("details of a recipe that is switched off", 99991004),
        ("details of a recipe nobody made", 77),
    ] {
        window!(w, name, [cap], n.clone(), {
            bot.send_raw(ops::OP_RecipeDetails, id.to_le_bytes().to_vec());
        });
    }
    // the forge (a move into a world container takes the whole stack: the components are single items in two satchels)
    window!(w, "click the forge", [cap], n.clone(), {
        let obj = bot
            .with_model(|m| m.objects.values().find(|o| o.kind == FORGE).cloned())
            .ok_or("no forge seen")?;
        bot.click_object(obj.drop_id);
    });
    window!(w, "a certain success in the forge", [cap], notes().await, {
        put(bot, bag(24, 0), bag(24, 1)).await;
        bot.combine_world();
    });
    window!(w, "the result off the cursor", [cap], notes().await, {
        bot.send_raw(ops::OP_MoveItem, destroy_cursor());
    });
    // a recipe that is learned but never made is still hidden when it is far above the skill, one that was made is not
    window!(
        w,
        "search the forge again, after the first combine",
        [cap],
        n.clone(),
        {
            bot.send_raw(ops::OP_RecipesSearch, search(FORGE, 0, 0, 1000, ""));
        }
    );
    // a recipe whose low bits say it must be learned, not learned: refused, what is in the forge stays
    window!(
        w,
        "a recipe that must be learned, not learned",
        [cap],
        notes().await,
        {
            put(bot, bag(26, 0), bag(26, 1)).await;
            bot.combine_world();
        }
    );
    window!(
        w,
        "close the forge (what is left comes back)",
        [cap],
        notes().await,
        {
            bot.send_raw(ops::OP_ClickObjectAction, vec![]);
        }
    );
    window!(
        w,
        "the returned items off the cursor, again",
        [cap],
        vec![],
        {
            bot.send_raw(ops::OP_MoveItem, destroy_cursor());
            nap().await;
            bot.send_raw(ops::OP_MoveItem, destroy_cursor());
        }
    );
    // must_learn 2 combines unlearned; a learned recipe makes no learn message
    window!(w, "click the forge again", [cap], vec![], {
        let obj = bot
            .with_model(|m| m.objects.values().find(|o| o.kind == FORGE).cloned())
            .ok_or("no forge seen")?;
        bot.click_object(obj.drop_id);
    });
    window!(
        w,
        "a recipe with must_learn 2, not learned",
        [cap],
        notes().await,
        {
            put(bot, bag(26, 2), bag(26, 3)).await;
            bot.combine_world();
        }
    );
    window!(w, "its result off the cursor", [cap], vec![], {
        bot.send_raw(ops::OP_MoveItem, destroy_cursor());
    });
    window!(w, "a recipe that is learned", [cap], notes().await, {
        put(bot, bag(26, 4), bag(26, 5)).await;
        bot.combine_world();
    });
    window!(w, "its result off the cursor, too", [cap], vec![], {
        bot.send_raw(ops::OP_MoveItem, destroy_cursor());
    });
    window!(w, "close the forge for good", [cap], vec![], {
        bot.send_raw(ops::OP_ClickObjectAction, vec![]);
    });
    // the kit
    window!(w, "a combine in the kit", [cap], vec![], {
        bot.move_item_slot(25, bag(23, 0), 1);
        nap().await;
        bot.move_item_slot(27, bag(23, 1), 1);
        nap().await;
        bot.combine(23);
    });
    window!(
        w,
        "the kit's result off the cursor",
        [cap],
        notes().await,
        {
            bot.send_raw(ops::OP_MoveItem, destroy_cursor());
        }
    );
    // a recipe that fails (all but certain: the first failure is the window), last: a roll that went the other way
    // on one stack leaves other rows behind, so only what the failure gave back is looked at
    window!(w, "click the forge a third time", [cap], vec![], {
        let obj = bot
            .with_model(|m| m.objects.values().find(|o| o.kind == FORGE).cloned())
            .ok_or("no forge seen")?;
        bot.click_object(obj.drop_id);
    });
    // a recipe that fails (all but certain: the first failure is the window): what the recipe gives back comes
    for (tries, at) in [2u32, 4, 6].into_iter().enumerate() {
        let from = mark(cap);
        put(bot, bag(24, at), bag(24, at + 1)).await;
        bot.combine_world();
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        let t = since(cap, from);
        let failed = outcome(&t) == Some(336);
        if failed || tries == 2 {
            w.push(Window {
                name: "a combine that fails gives back what the recipe says".into(),
                // a success of the 5 % has no such rows: the window then differs on a stack that failed
                notes: if failed { returned().await } else { vec![] },
                bots: vec![t],
            });
            break;
        }
        bot.send_raw(ops::OP_MoveItem, destroy_cursor());
        nap().await;
    }
    // what the failed combine gave back, off the cursor
    window!(w, "the returned items off the cursor", [cap], vec![], {
        bot.send_raw(ops::OP_MoveItem, destroy_cursor());
        nap().await;
        bot.send_raw(ops::OP_MoveItem, destroy_cursor());
    });
    window!(w, "close the forge at the end", [cap], vec![], {
        bot.send_raw(ops::OP_ClickObjectAction, vec![]);
    });
    Ok(())
}

/// Two components into the forge's first two slots.
async fn put(bot: &Bot, a: u32, b: u32) {
    bot.move_item_slot(a, 4000, 1);
    nap().await;
    bot.move_item_slot(b, 4001, 1);
    nap().await;
}
