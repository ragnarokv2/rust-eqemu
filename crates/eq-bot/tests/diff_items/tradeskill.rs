//! The `tskill` scenario (combines in a bag container and in a world container, every refusal the combine has) and
//! the `objs` scenario (click pickups of ground spawns). The statistical part (success and skill-up rates) is in
//! `tsrate.rs`.
//!
//! The recipes are rows of the scenario's own (ids 99990001 and up, made in `prepare`), so both stacks read the same
//! thing and the result does not depend on what the PEQ dump holds: components are stackable items no stock recipe
//! uses (a Shattering Hammer, Nifilik Barbs, Tiny Brass Shuriken ..., a stack of 30 each, one charge split off for each combine), the containers a Fletching Kit (a bag in the
//! inventory, `bagtype` 18) and an object of type 16 next to the start point.

use super::items::{bag, give};
use super::*;

/// The components (stacks of 100 or 50) and what a combine makes.
pub const A: u32 = 1726;
pub const B: u32 = 5598;
pub const C: u32 = 6915;
pub const D: u32 = 8007;
pub const E: u32 = 8013;
const KIT: u32 = 17128;
const MORTAR: u32 = 17139;
const OUT: u32 = 9124;
const LORE: u32 = 1115;
/// The world container's object type.
const FORGE: u32 = 16;

/// One recipe: id, name, skill, skill needed, trivial, nofail, replace_container, must_learn, quest, container
/// (an item id for a bag, an object type for a world container), components, success item and count.
struct Recipe {
    id: u32,
    tradeskill: u32,
    needed: u32,
    trivial: u32,
    nofail: u32,
    replace: u32,
    must_learn: u32,
    quest: u32,
    container: u32,
    comps: &'static [u32],
    success: (u32, u32),
    fail: (u32, u32),
}

const R: &[Recipe] = &[
    // the same components in the Fletching Kit and in the forge: the container decides
    Recipe {
        id: 99990001,
        tradeskill: 60,
        needed: 0,
        trivial: 120,
        nofail: 1,
        replace: 0,
        must_learn: 0,
        quest: 0,
        container: FORGE,
        comps: &[A, B],
        success: (OUT, 1),
        fail: (0, 0),
    },
    Recipe {
        id: 99990002,
        tradeskill: 60,
        needed: 0,
        trivial: 120,
        nofail: 1,
        replace: 0,
        must_learn: 0,
        quest: 0,
        container: KIT,
        comps: &[A, B],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // replaces the container
    Recipe {
        id: 99990003,
        tradeskill: 60,
        needed: 0,
        trivial: 120,
        nofail: 1,
        replace: 1,
        must_learn: 0,
        quest: 0,
        container: KIT,
        comps: &[A, C],
        success: (OUT, 2),
        fail: (0, 0),
    },
    // must be learnt first (bit 1)
    Recipe {
        id: 99990004,
        tradeskill: 60,
        needed: 0,
        trivial: 120,
        nofail: 1,
        replace: 0,
        must_learn: 1,
        quest: 0,
        container: KIT,
        comps: &[B, C],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // skill 300 needed
    Recipe {
        id: 99990005,
        tradeskill: 60,
        needed: 300,
        trivial: 320,
        nofail: 1,
        replace: 0,
        must_learn: 0,
        quest: 0,
        container: KIT,
        comps: &[A, D],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // alchemy (shamans only), tinkering (gnomes), poison making (rogues)
    Recipe {
        id: 99990009,
        tradeskill: 59,
        needed: 0,
        trivial: 120,
        nofail: 1,
        replace: 0,
        must_learn: 0,
        quest: 0,
        container: KIT,
        comps: &[A, E],
        success: (OUT, 1),
        fail: (0, 0),
    },
    Recipe {
        id: 99990010,
        tradeskill: 57,
        needed: 0,
        trivial: 120,
        nofail: 1,
        replace: 0,
        must_learn: 0,
        quest: 0,
        container: KIT,
        comps: &[B, D],
        success: (OUT, 1),
        fail: (0, 0),
    },
    Recipe {
        id: 99990011,
        tradeskill: 56,
        needed: 0,
        trivial: 120,
        nofail: 1,
        replace: 0,
        must_learn: 0,
        quest: 0,
        container: KIT,
        comps: &[B, E],
        success: (OUT, 1),
        fail: (0, 0),
    },
    // makes a lore item the character already holds
    Recipe {
        id: 99990007,
        tradeskill: 60,
        needed: 0,
        trivial: 120,
        nofail: 1,
        replace: 0,
        must_learn: 0,
        quest: 0,
        container: KIT,
        comps: &[C, D],
        success: (LORE, 1),
        fail: (0, 0),
    },
    // a quest recipe (no success item)
    Recipe {
        id: 99990008,
        tradeskill: 60,
        needed: 0,
        trivial: 120,
        nofail: 1,
        replace: 0,
        must_learn: 0,
        quest: 1,
        container: KIT,
        comps: &[D, E],
        success: (0, 0),
        fail: (0, 0),
    },
    // several items at once, tradeskill 255 (an unknown skill)
    Recipe {
        id: 99990006,
        tradeskill: 60,
        needed: 0,
        trivial: 120,
        nofail: 1,
        replace: 0,
        must_learn: 0,
        quest: 0,
        container: KIT,
        comps: &[C, E],
        success: (OUT, 3),
        fail: (0, 0),
    },
    // the statistical ones (`tsrate`, `tsup`): a roll to win, a failure that returns a claw
    Recipe {
        id: 99990020,
        tradeskill: 60,
        needed: 0,
        trivial: 400,
        nofail: 0,
        replace: 0,
        must_learn: 0,
        quest: 0,
        container: KIT,
        comps: &[A, B],
        success: (OUT, 1),
        fail: (9125, 1),
    },
    Recipe {
        id: 99990022,
        tradeskill: 60,
        needed: 0,
        trivial: 470,
        nofail: 0,
        replace: 0,
        must_learn: 0,
        quest: 0,
        container: KIT,
        comps: &[A, B],
        success: (OUT, 1),
        fail: (9125, 1),
    },
    Recipe {
        id: 99990021,
        tradeskill: 60,
        needed: 0,
        trivial: 140,
        nofail: 0,
        replace: 0,
        must_learn: 0,
        quest: 0,
        container: KIT,
        comps: &[C, D],
        success: (OUT, 1),
        fail: (9125, 1),
    },
];

pub async fn prepare(kind: &str, conn: &mut mysql_async::Conn, _short: &str, spec: &CharSpec) {
    let (x, y, z, h): (f32, f32, f32, f32) = conn
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .unwrap()
        .expect("the start point");
    if matches!(kind, "tskill" | "tsauto" | "tsrate" | "tslow" | "tsup") {
        // the statistical kinds know only their own recipes (the others would match the same components)
        let want = match kind {
            "tsrate" => 99990020,
            "tsup" => 99990021,
            "tslow" => 99990022,
            _ => 0,
        };
        for r in R.iter().filter(|r| {
            if matches!(kind, "tskill" | "tsauto") {
                r.id < 99990020
            } else {
                r.id == want
            }
        }) {
            conn.query_drop(format!(
                "REPLACE INTO tradeskill_recipe (id, name, tradeskill, skillneeded, trivial, nofail, replace_container, notes, must_learn, learned_by_item_id, quest, enabled) \
                 VALUES ({}, 'Diff recipe {}', {}, {}, {}, {}, {}, '', {}, 0, {}, 1)",
                r.id, r.id - 99990000, r.tradeskill, r.needed, r.trivial, r.nofail, r.replace, r.must_learn, r.quest
            ))
            .await
            .unwrap();
            conn.query_drop(format!(
                "DELETE FROM tradeskill_recipe_entries WHERE recipe_id = {}",
                r.id
            ))
            .await
            .unwrap();
            conn.query_drop(format!(
                "INSERT INTO tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, iscontainer, salvagecount) \
                 VALUES ({}, {}, 0, 0, 0, 1, 0)",
                r.id, r.container
            ))
            .await
            .unwrap();
            for c in r.comps {
                conn.query_drop(format!(
                    "INSERT INTO tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, iscontainer, salvagecount) \
                     VALUES ({}, {c}, 0, 0, 1, 0, 0)",
                    r.id
                ))
                .await
                .unwrap();
            }
            if r.success.0 != 0 {
                conn.query_drop(format!(
                    "INSERT INTO tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, iscontainer, salvagecount) \
                     VALUES ({}, {}, {}, 0, 0, 0, 0)",
                    r.id, r.success.0, r.success.1
                ))
                .await
                .unwrap();
            }
            if r.fail.0 != 0 {
                conn.query_drop(format!(
                    "INSERT INTO tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, iscontainer, salvagecount) \
                     VALUES ({}, {}, 0, {}, 0, 0, 0)",
                    r.id, r.fail.0, r.fail.1
                ))
                .await
                .unwrap();
            }
        }
        // the forge: a copy of a stock object of the type, next to the start point
        conn.query_drop(format!(
            "CREATE TEMPORARY TABLE t_obj SELECT * FROM object WHERE type = {FORGE} ORDER BY id LIMIT 1"
        ))
        .await
        .unwrap();
        conn.query_drop(format!(
            "UPDATE t_obj SET id = 990001, zoneid = {}, version = 0, xpos = {}, ypos = {}, zpos = {z}, heading = {h}, itemid = 0, charges = 0",
            spec.start_zone,
            x + 4.0,
            y + 4.0
        ))
        .await
        .unwrap();
        conn.query_drop("INSERT INTO object SELECT * FROM t_obj")
            .await
            .unwrap();
    }
    if kind == "objs" {
        // ground spawns of the scenario only: a cap, a lore item the character does not hold, a lore item it holds
        conn.query_drop(format!(
            "DELETE FROM ground_spawns WHERE zoneid = {}",
            spec.start_zone
        ))
        .await
        .unwrap();
        for (n, (item, name, dx)) in [
            (1001u32, "IT63", 6.0f32),
            (LORE, "IT64", 8.0),
            (1061, "IT65", 10.0),
            (2790, "IT66", 12.0),
        ]
        .into_iter()
        .enumerate()
        {
            conn.query_drop(format!(
                "INSERT INTO ground_spawns (id, zoneid, version, max_x, max_y, max_z, min_x, min_y, heading, name, item, max_allowed, comment, respawn_timer, fix_z, min_expansion, max_expansion) \
                 VALUES ({}, {}, 0, {}, {y}, {z}, {}, {y}, 0, '{name}', {item}, 1, 'diff', 20, 0, -1, -1)",
                990001 + n,
                spec.start_zone,
                x + dx,
                x + dx
            ))
            .await
            .unwrap();
        }
    }
}

pub fn seed(p: &str, name: &str) -> Vec<String> {
    let mut v = vec![
        format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ),
        give(p, name, 23, KIT, 1),
        give(p, name, 24, MORTAR, 1),
        give(p, name, 25, A, 30),
        give(p, name, 26, B, 30),
        give(p, name, 27, C, 30),
        give(p, name, 28, D, 30),
        give(p, name, 29, E, 30),
        give(p, name, 30, LORE, 1),
        give(p, name, 31, KIT, 1),
    ];
    // the trained skills (Baking 60, Alchemy 59, Tinkering 57, Make Poison 56)
    for s in [56, 57, 59, 60] {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {s}, 100 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    v
}

/// `tsauto`: the components in general slots, no E (so a recipe with it is missing a component), the lore item held.
pub fn seed_auto(p: &str, name: &str) -> Vec<String> {
    let mut v = vec![
        format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ),
        give(p, name, 24, A, 30),
        give(p, name, 25, B, 30),
        give(p, name, 26, C, 30),
        give(p, name, 27, D, 30),
        give(p, name, 29, LORE, 1),
    ];
    for s in [56, 57, 59, 60] {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {s}, 100 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    v
}

/// OP_RecipeAutoCombine (RoF2 `RecipeAutoCombine_Struct`, 40 bytes): the container (an object type and an item id) and
/// the recipe.
fn auto_bytes(object_type: u32, some_id: u32, recipe: u32) -> Vec<u8> {
    let mut b = object_type.to_le_bytes().to_vec();
    b.extend(some_id.to_le_bytes());
    b.extend(slot_bytes(-1));
    b.extend(slot_bytes(-1));
    b.extend(recipe.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b
}

/// The auto combine of the recipe window: the components come out of the inventory wherever they are, nothing goes
/// into a container.
pub async fn step_auto(
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    db: &(mysql_async::Pool, String),
) -> Result<(), String> {
    let auto = |label: &str, object_type, some_id, recipe| Op {
        label: label.into(),
        act: Act::Raw(
            eq_rof2::ops::OP_RecipeAutoCombine,
            auto_bytes(object_type, some_id, recipe),
        ),
        wait: 900,
        expect: "OP_RecipeAutoCombine",
    };
    let s = vec![
        auto("recipe made in the kit", 18, KIT, 99990002),
        destroy("the result off the cursor"),
        auto("the same again (learnt now)", 18, KIT, 99990002),
        destroy("the result off the cursor again"),
        auto("the recipe of the forge", FORGE, 0, 99990001),
        destroy("the forge's result off the cursor"),
        auto("a recipe that makes two", 18, KIT, 99990003),
        destroy("the two off the cursor"),
        auto("a recipe that must be learnt", 18, KIT, 99990004),
        auto("a recipe that needs skill 300", 18, KIT, 99990005),
        // (the gate answers with an empty OP_TradeSkillCombine, not an OP_RecipeAutoCombine)
        auto(
            "alchemy, a recipe only a shaman may make",
            18,
            KIT,
            99990009,
        )
        .expecting("OP_TradeSkillCombine"),
        auto(
            "a recipe with a component the character lacks",
            18,
            KIT,
            99990006,
        ),
        auto(
            "a recipe that makes a lore item the character holds",
            18,
            KIT,
            99990007,
        ),
        auto("a recipe that does not exist", 18, KIT, 12345),
        auto(
            "the right recipe, the wrong container",
            12,
            MORTAR,
            99990002,
        ),
    ];
    run_script("tsauto", bot, cap, rust, db, s, NoCustom).await
}

pub fn seed_objects(p: &str, name: &str) -> Vec<String> {
    vec![
        format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ),
        // the character holds the lore item of the third ground spawn
        give(p, name, 23, 1061, 1),
        give(p, name, 24, 1002, 1),
    ]
}

fn mv(label: &str, from: u32, to: u32, count: u32) -> Op {
    Op {
        label: label.into(),
        act: Act::Move(from, to, count),
        wait: 450,
        expect: "",
    }
}

fn combine(label: &str, slot: i16) -> Op {
    Op {
        label: label.into(),
        act: Act::Raw(
            eq_rof2::ops::OP_TradeSkillCombine,
            eq_bot::wire::combine(slot),
        ),
        wait: 900,
        expect: "",
    }
}

fn combine_world(label: &str) -> Op {
    Op {
        label: label.into(),
        act: Act::Raw(
            eq_rof2::ops::OP_TradeSkillCombine,
            eq_bot::wire::combine_slot(1000),
        ),
        wait: 900,
        expect: "",
    }
}

fn destroy(label: &str) -> Op {
    Op {
        label: label.into(),
        act: Act::Destroy(33),
        wait: 400,
        expect: "",
    }
}

/// The ops of one combine in a bag in general slot `container`: one charge of each component to the bag's first slots,
/// the combine, and the clean up of what comes out to the cursor.
fn kit(label: &str, container: u32, comps: [(u32, u32); 2], out: usize) -> Vec<Op> {
    let mut s = vec![];
    for (i, (slot, _)) in comps.iter().enumerate() {
        s.push(mv(
            &format!("{label}: component {i}"),
            *slot,
            bag(container, i as u32),
            1,
        ));
    }
    s.push(combine(&format!("{label}: combine"), container as i16));
    for i in 0..out {
        s.push(destroy(&format!("{label}: the result {i} off the cursor")));
    }
    s
}

pub async fn step(
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    db: &(mysql_async::Pool, String),
) -> Result<(), String> {
    let mut s = vec![];
    s.push(combine("an empty bag", 23));
    s.extend(kit(
        "recipe made for the first time",
        23,
        [(25, A), (26, B)],
        1,
    ));
    s.extend(kit("the same recipe again", 23, [(25, A), (26, B)], 1));
    // no recipe of A and E: the items stay in the bag
    s.push(mv("A into the bag", 25, bag(23, 0), 1));
    s.push(mv("E into the bag", 29, bag(23, 1), 1));
    s.push(combine("a combination no recipe knows", 23));
    s.push(mv("A out again", bag(23, 0), 33, 0));
    s.push(destroy("A off the cursor"));
    s.push(mv("E out again", bag(23, 1), 33, 0));
    s.push(destroy("E off the cursor"));
    // a bag that is not the recipe's container: the mortar
    s.push(mv("A into the mortar", 25, bag(24, 0), 1));
    s.push(mv("B into the mortar", 26, bag(24, 1), 1));
    s.push(combine("the right components in the wrong container", 24));
    s.extend(
        kit("a recipe that must be learnt", 23, [(26, B), (27, C)], 0)
            .into_iter()
            .take(2),
    );
    s.push(combine("a recipe that must be learnt, combine", 23));
    s.push(mv("B out", bag(23, 0), 33, 0));
    s.push(destroy("B off the cursor"));
    s.push(mv("C out", bag(23, 1), 33, 0));
    s.push(destroy("C off the cursor"));
    s.extend(kit(
        "a recipe that needs skill 300",
        23,
        [(25, A), (28, D)],
        1,
    ));
    for (i, (label, comps)) in [
        (
            "alchemy, a recipe only a shaman may make",
            [(25, A), (29, E)],
        ),
        ("tinkering, only a gnome", [(26, B), (28, D)]),
        ("poison making, only a rogue", [(26, B), (29, E)]),
    ]
    .into_iter()
    .enumerate()
    {
        let _ = i;
        s.push(mv(
            &format!("{label}: component 0"),
            comps[0].0,
            bag(23, 0),
            1,
        ));
        s.push(mv(
            &format!("{label}: component 1"),
            comps[1].0,
            bag(23, 1),
            1,
        ));
        s.push(combine(&format!("{label}: combine"), 23));
        s.push(mv(&format!("{label}: out 0"), bag(23, 0), 33, 0));
        s.push(destroy(&format!("{label}: destroy 0")));
        s.push(mv(&format!("{label}: out 1"), bag(23, 1), 33, 0));
        s.push(destroy(&format!("{label}: destroy 1")));
    }
    s.extend(kit(
        "a recipe that makes a lore item the character holds",
        23,
        [(27, C), (28, D)],
        1,
    ));
    s.extend(kit("a quest recipe", 23, [(28, D), (29, E)], 0));
    s.extend(kit("a recipe that makes three", 23, [(27, C), (29, E)], 1));
    // the replacing recipe in the second kit
    s.extend(kit(
        "a recipe that replaces its container",
        31,
        [(25, A), (27, C)],
        2,
    ));
    // the world container
    s.push(Op {
        label: "click the forge".into(),
        act: Act::Custom(0),
        wait: 900,
        expect: "",
    });
    s.push(mv("A into the forge", 25, 4000, 1));
    s.push(mv("B into the forge", 26, 4001, 1));
    s.push(combine_world("combine in the forge"));
    s.push(destroy("the forge result off the cursor"));
    s.push(combine_world("combine in the empty forge"));
    s.push(mv("A into the forge again", 25, 4000, 1));
    s.push(mv("E into the forge", 29, 4001, 1));
    s.push(combine_world("a combination no forge recipe knows"));
    s.push(Op {
        label: "close the forge (what is left comes back)".into(),
        act: Act::Raw(eq_rof2::ops::OP_ClickObjectAction, vec![]),
        wait: 900,
        expect: "",
    });
    run_script("tskill", bot, cap, rust, db, s, Forge).await
}

/// The forge: click the object of the type and report what the zone does.
struct Forge;
impl AsyncCustom for Forge {
    fn call<'a>(
        &'a mut self,
        i: usize,
        bot: &'a mut Bot,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            match i {
                0 => {
                    let obj = bot
                        .with_model(|m| m.objects.values().find(|o| o.kind == FORGE).cloned())
                        .ok_or("no forge seen")?;
                    bot.click_object(obj.drop_id);
                    Ok(())
                }
                _ => Err("no such custom op".into()),
            }
        })
    }
}

pub async fn step_objects(
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    db: &(mysql_async::Pool, String),
) -> Result<(), String> {
    let click = |label: &str, n: usize| Op {
        label: label.into(),
        act: Act::Custom(n),
        wait: 900,
        expect: "",
    };
    let seen: Vec<String> = bot.with_model(|m| {
        m.objects
            .values()
            .map(|o| {
                format!(
                    "{} kind {} drop {} at {:.0},{:.0}",
                    o.name, o.kind, o.drop_id, o.x, o.y
                )
            })
            .collect()
    });
    eprintln!("OBJECTS rust {rust}: {seen:?}");
    let s = vec![
        click("click the cap on the ground", 0).expecting("OP_ClickObject"),
        mv("the cap away to a general slot", 33, 25, 0),
        click("click the lore item", 1).expecting("OP_ClickObject"),
        click("click the stack, the cursor is busy (it is queued)", 3).expecting("OP_ClickObject"),
        mv(
            "the lore item to a slot (the queued stack comes up)",
            33,
            26,
            0,
        ),
        mv("the stack away", 33, 27, 0),
        click("click an object that does not exist", 4),
        // the ground spawns respawn after 20 s
        Op {
            label: "wait for the respawn".into(),
            act: Act::Custom(5),
            wait: 500,
            expect: "OP_GroundSpawn",
        },
        click("click the cap after its respawn", 0).expecting("OP_ClickObject"),
        mv("the cap away again", 33, 29, 0),
        // the C++ lets a click on a ground spawn already picked up give the item again (the entity stays until its
        // timer runs out), so a stale click duplicates the item; the Rust zone refuses (a guard)
        click("a stale click on the cap picked up", 0),
        // upstream puts a lore duplicate on the cursor queue and then deletes a charge of the item in front of it (the
        // player's own item when the cursor is busy, and the duplicate stays); the Rust zone drops the duplicate
        click(
            "click the lore item the character holds, the cursor is busy",
            2,
        ),
    ];
    let mut ids = [0u32; 4];
    for (n, name) in ["IT63", "IT64", "IT65", "IT66"].into_iter().enumerate() {
        ids[n] = bot
            .with_model(|m| {
                m.objects
                    .values()
                    .find(|o| o.name.trim_end_matches("_ACTORDEF") == name)
                    .map(|o| o.drop_id)
            })
            .ok_or(format!("no ground spawn {name} seen"))?;
    }
    run_script("objs", bot, cap, rust, db, s, GroundSpawns { ids }).await
}

/// The ground spawns: their entity ids as the bot saw them before the first click (a click on one that is gone is
/// still sent: the zone answers it too), and the model's id when it has the object again (after a respawn).
struct GroundSpawns {
    ids: [u32; 4],
}
impl AsyncCustom for GroundSpawns {
    fn call<'a>(
        &'a mut self,
        i: usize,
        bot: &'a mut Bot,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            if i == 4 {
                bot.click_object(60000);
                return Ok(());
            }
            if i == 5 {
                // the cap's respawn timer is 20 s: wait for it to come back (90 s at most), and say how long it took
                let t0 = std::time::Instant::now();
                let back =
                    |m: &eq_bot::Model| m.objects.values().any(|o| o.name.starts_with("IT63"));
                bot.wait_until(back, std::time::Duration::from_secs(90))
                    .await
                    .map_err(|e| format!("the cap did not respawn: {e}"))?;
                eprintln!("RESPAWN: {:.1} s", t0.elapsed().as_secs_f32());
                return Ok(());
            }
            let name = ["IT63", "IT64", "IT65", "IT66"][i];
            let now = bot.with_model(|m| {
                m.objects
                    .values()
                    .find(|o| o.name.trim_end_matches("_ACTORDEF") == name)
                    .map(|o| o.drop_id)
            });
            bot.click_object(now.unwrap_or(self.ids[i]));
            Ok(())
        })
    }
}
