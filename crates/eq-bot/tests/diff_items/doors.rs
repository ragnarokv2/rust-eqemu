//! The `doors` scenario: door clicks of every kind. Doors with ids 201 and up are inserted next to the start point
//! (a copy of a stock door of the zone with the columns that matter changed), and the bot clicks them in turn: plain,
//! key locked with the key on the cursor and in the bag, lockpick locked with and without the skill, a guild door,
//! an inverted door, the always-open type, one that closes by itself, one out of reach, one that does not exist, and
//! a teleport door inside the zone. The packets of each click (the `OP_MoveDoor` of the door's id, the messages) are
//! the window.

use super::items::give;
use super::*;

/// The key of the locked doors (an ordinary item), and the lockpick item (`itemtype` 12).
const KEY: u32 = 1068;
const LOCKPICKS: u32 = 13010;

/// (door id, what it is, the columns to set).
const DOORS: &[(u32, &str)] = &[
    (201, "opentype = 5, lockpick = 0, keyitem = 0"),
    (202, "opentype = 5, lockpick = 0, keyitem = 1068"),
    (203, "opentype = 5, lockpick = 50, keyitem = 0"),
    (204, "opentype = 5, lockpick = 255, keyitem = 0"),
    (205, "opentype = 5, lockpick = 10, keyitem = 1068"),
    (206, "opentype = 5, lockpick = 0, keyitem = 0, guild = 999"),
    (
        207,
        "opentype = 5, lockpick = 0, keyitem = 0, invert_state = 1",
    ),
    (208, "opentype = 58, lockpick = 0, keyitem = 0"),
    (
        209,
        "opentype = 5, lockpick = 0, keyitem = 0, close_timer_ms = 1500",
    ),
    (
        210,
        "opentype = 5, lockpick = 0, keyitem = 0, disable_timer = 1",
    ),
    (
        211,
        "opentype = 5, lockpick = 0, keyitem = 1068, nokeyring = 1",
    ),
];

pub async fn prepare(kind: &str, conn: &mut mysql_async::Conn, short: &str, spec: &CharSpec) {
    // `doorsc`: the classic rule, the key must be on the cursor (a key in the bag opens nothing)
    if kind == "doorsc" {
        conn.query_drop(
            "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Doors:RequireKeyOnCursor', 'true')",
        )
        .await
        .unwrap();
    }
    let (x, y, z, h): (f32, f32, f32, f32) = conn
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .unwrap()
        .expect("the start point");
    conn.query_drop(
        "CREATE TEMPORARY TABLE t_door SELECT * FROM doors WHERE opentype = 5 AND lockpick = 0 AND keyitem = 0 \
         AND guild = 0 AND dest_zone = 'NONE' AND doorid < 200 ORDER BY id LIMIT 1",
    )
    .await
    .unwrap();
    let mut n = 0;
    let mut all: Vec<(u32, String, f32)> = DOORS
        .iter()
        .map(|(id, cols)| (*id, cols.to_string(), 4.0 + n_inc(&mut n)))
        .collect();
    // a door out of reach (more than Range:MaxDistanceToClickDoors away); a teleport door inside the zone is a zoning
    // matter (the C++ re-zones the client into the zone it is in) and left to the zoning scenario
    all.push((212, "opentype = 5, lockpick = 0, keyitem = 0".into(), 900.0));
    for (id, cols, off) in all {
        // a door row has a name and a model; the stock door provides them
        conn.query_drop(format!(
            "UPDATE t_door SET id = {}, doorid = {id}, zone = '{short}', version = 0, dest_zone = 'NONE', guild = 0, invert_state = 0, disable_timer = 0, close_timer_ms = 0, \
             nokeyring = 0, opentype = 5, lockpick = 0, keyitem = 0, pos_x = {}, pos_y = {}, pos_z = {z}, \
             heading = {h}, {cols}",
            990000 + id,
            x + off,
            y + 3.0
        ))
        .await
        .unwrap();
        conn.query_drop("INSERT INTO doors SELECT * FROM t_door")
            .await
            .unwrap();
    }
}

fn n_inc(n: &mut u32) -> f32 {
    *n += 1;
    *n as f32 * 1.5
}

pub fn seed(p: &str, name: &str) -> Vec<String> {
    vec![
        format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ),
        give(p, name, 23, KEY, 1),
        give(p, name, 24, LOCKPICKS, 1),
        // Pick Lock (35) trained to the ceiling: a successful pick raises it by a roll otherwise
        format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 35, 250 FROM {p}character_data WHERE name = '{name}'"
        ),
    ]
}

fn click(id: u8, me: u16, item: u32) -> Vec<u8> {
    let mut b = eq_bot::wire::click_door(id, me);
    b[8..12].copy_from_slice(&item.to_le_bytes());
    b
}

pub async fn step(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    rust: bool,
    db: &(mysql_async::Pool, String),
) -> Result<(), String> {
    let me = bot.with_model(|m| m.me.id);
    let c = |label: &str, id: u8, item: u32, wait: u64| Op {
        label: label.into(),
        act: Act::Raw(eq_rof2::ops::OP_ClickDoor, click(id, me, item)),
        wait,
        expect: "",
    };
    let mv = |label: &str, from: u32, to: u32| Op {
        label: label.into(),
        act: Act::Move(from, to, 0),
        wait: 500,
        expect: "",
    };
    let s = vec![
        c("plain door, open", 201, 0, 700).expecting("OP_MoveDoor"),
        c("plain door, click again", 201, 0, 700),
        c(
            "plain door, click again (after the close timer)",
            201,
            0,
            7000,
        ),
        c("a door that does not exist", 250, 0, 700),
        c("key door with nothing", 202, 0, 700),
        mv("key to the cursor", 23, 33),
        c("key door with the key on the cursor", 202, KEY, 700).expecting("OP_MoveDoor"),
        c("key door again (it is open now)", 202, KEY, 700),
        mv("key back", 33, 23),
        c("key door with the key in the bag", 202, 0, 700),
        c("a door that takes a key, no key ring", 211, 0, 700),
        mv("lockpicks to the cursor", 24, 33),
        c("lockpick door, skill enough", 203, LOCKPICKS, 1200).expecting("OP_MoveDoor"),
        c("lockpick door again, inside the timer", 203, LOCKPICKS, 300),
        c("lockpick door, skill not enough", 204, LOCKPICKS, 1200),
        c("key and lockpick door with lockpicks", 205, LOCKPICKS, 1200),
        c(
            "a door that takes a key, with lockpicks",
            202,
            LOCKPICKS,
            1200,
        ),
        c("guild door, not a member", 206, 0, 700),
        mv("lockpicks back", 33, 24),
        c("inverted door", 207, 0, 700).expecting("OP_MoveDoor"),
        c("inverted door again", 207, 0, 700),
        c("the always open type", 208, 0, 700).expecting("OP_MoveDoor"),
        c("the always open type again", 208, 0, 700),
        c("a door with a short close timer", 209, 0, 3500).expecting("OP_MoveDoor"),
        c("a door without a close timer", 210, 0, 700).expecting("OP_MoveDoor"),
        c("the same again", 210, 0, 700),
        c("a door out of reach", 212, 0, 700),
    ];
    run_script(kind, bot, cap, rust, db, s, NoCustom).await
}
