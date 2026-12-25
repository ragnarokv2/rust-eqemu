//! Lost Dungeons of Norrath, played: a group of two asks a recruiter, enters through the portal door with the
//! adventurer's stone, wins (or loses) and spends the points. The templates, doors, the recruiter, the merchant
//! and the dungeon's monsters are PEQ's rows; only where the monsters stand and how many an adventure asks for
//! are the scenario's. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_bot::{Bot, Event};
use eq_rof2::{EmuOp, ops};
use mysql_async::prelude::Queryable;

const STONE: u32 = 41000;
const RECRUITER: u32 = 35064;
/// 415's collect item, 379's boss and 433's captive.
const SLUDGE: u32 = 66106;
const BOSS: u32 = 229315;
const CRAKUSH: u32 = 264183;
/// The adventure merchant Dereu_Ztr`Tn, and two of their wares: 60 points, and 10 (sold back for 7).
const MERCHANT: u32 = 34149;
const CRYSTAL: u32 = 42017;
const IDOL: u32 = 43010;

/// A zone with a portal door, outside the dungeons.
#[derive(Clone, Copy)]
struct Outside {
    zone_id: u32,
    short: &'static str,
    door: u8,
    /// where the group stands (a few steps from the portal)
    at: [f32; 3],
}

const GUKTOP: Outside = Outside {
    zone_id: 65,
    short: "guktop",
    door: 1,
    at: [228.0, 440.0, -10.8],
};
const INNOTHULE: Outside = Outside {
    zone_id: 46,
    short: "innothule",
    door: 5,
    at: [1178.0, 1352.0, -12.0],
};

/// A PEQ adventure template and the dungeon it is played in.
#[derive(Clone, Copy)]
struct Dungeon {
    template: u32,
    outside: Outside,
    zone_id: u32,
    short: &'static str,
    /// the template's dest_x/y/z: where the portal puts a player
    dest: [f32; 3],
    /// a monster of the dungeon's version 1 spawns
    trash: u32,
    count: u32,
    win: u32,
    lose: u32,
}

const KILL: Dungeon = Dungeon {
    template: 397,
    outside: GUKTOP,
    zone_id: 239,
    short: "gukc",
    dest: [-801.0, -385.0, 95.2],
    trash: 239189,
    count: 2,
    win: 22,
    lose: 9,
};

const ASSASSINATE: Dungeon = Dungeon {
    template: 379,
    outside: INNOTHULE,
    zone_id: 229,
    short: "guka",
    dest: [94.0, -832.0, 0.2],
    trash: 229270,
    count: 1,
    win: 25,
    lose: 12,
};

const COLLECT: Dungeon = Dungeon {
    template: 415,
    outside: GUKTOP,
    zone_id: 254,
    short: "gukf",
    dest: [-716.0, 551.0, 31.6],
    trash: 254207,
    count: 3,
    win: 15,
    lose: 2,
};

const RESCUE: Dungeon = Dungeon {
    template: 433,
    outside: GUKTOP,
    zone_id: 264,
    short: "gukh",
    dest: [811.0, -668.0, -93.8],
    trash: 264172,
    count: 1,
    win: 25,
    lose: 12,
};

/// `npc` of PEQ, weak enough for a character without weapon skills, standing at `at` in `zone` version 1 (spawn id `id`).
fn spawn(id: u32, npc: u32, zone: &str, version: u32, at: [f32; 3]) -> Vec<String> {
    let mut v = weak(npc);
    v.extend(placed(id, npc, zone, version, at));
    v
}

fn placed(id: u32, npc: u32, zone: &str, version: u32, at: [f32; 3]) -> Vec<String> {
    let [x, y, z] = at;
    vec![
        format!("INSERT INTO {{p}}spawngroup (id, name) VALUES ({id}, 'ldon{id}')"),
        format!(
            "INSERT INTO {{p}}spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {npc}, 100)"
        ),
        format!(
            "INSERT INTO {{p}}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
             VALUES ({id}, {id}, '{zone}', {version}, {x}, {y}, {z}, 0, 3600, 0)"
        ),
    ]
}

fn weak(npc: u32) -> Vec<String> {
    vec![
        format!("INSERT IGNORE INTO {{p}}npc_types SELECT * FROM npc_types WHERE id = {npc}"),
        format!(
            "UPDATE {{p}}npc_types SET level = 1, maxlevel = 0, hp = 1, mindmg = 1, maxdmg = 1, AC = 0, loottable_id = 0, special_abilities = '', aggroradius = 0, assistradius = 0 \
             WHERE id = {npc}"
        ),
    ]
}

/// The scratch tables of an adventure: the templates of `dungeons` (with their counts lowered), a recruiter
/// beside each portal, the items.
fn tables(dungeons: &[Dungeon]) -> Vec<String> {
    let mut v: Vec<String> = [
        "adventure_template",
        "adventure_template_entry",
        "adventure_stats",
        "adventure_members",
        "adventure_details",
        "keyring",
    ]
    .iter()
    .map(|t| format!("CREATE TABLE IF NOT EXISTS {{p}}{t} LIKE {t}"))
    .collect();
    let mut outside: Vec<Outside> = Vec::new();
    for d in dungeons {
        let (id, count) = (d.template, d.count);
        v.push(format!(
            "INSERT INTO {{p}}adventure_template SELECT * FROM adventure_template WHERE id = {id}"
        ));
        v.push(format!(
            "UPDATE {{p}}adventure_template SET type_count = {count} WHERE id = {id}"
        ));
        v.push(format!(
            "INSERT INTO {{p}}adventure_template_entry SELECT * FROM adventure_template_entry \
             WHERE id = 3 AND template_id = {id}"
        ));
        // an empty dungeon goes down at once, so the next one finds a free zone process
        v.push(format!(
            "UPDATE {{p}}zone SET shutdowndelay = 2000 WHERE zoneidnumber = {}",
            d.zone_id
        ));
        if !outside.iter().any(|o| o.zone_id == d.outside.zone_id) {
            outside.push(d.outside);
        }
    }
    for (i, o) in outside.iter().enumerate() {
        let [x, y, z] = o.at;
        v.extend(spawn(
            1_900_100 + i as u32,
            RECRUITER,
            o.short,
            0,
            [x - 6.0, y + 4.0, z],
        ));
    }
    v.push(format!(
        "INSERT IGNORE INTO {{p}}items SELECT * FROM items WHERE id = {STONE}"
    ));
    v.push("@world_adventures".to_string());
    v
}

/// The stone (and hand to hand and offense to hit with) for a character that asks: `say("stone")`.
fn run_ldon<F, Fut>(tweaks: Vec<String>, f: F)
where
    F: FnOnce(Stack) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let script = format!(
        "function event_say(e)\n  if e.message == \"stone\" then e.self:SummonItem({STONE}); e.self:SetSkill(28, 100); e.self:SetSkill(33, 100); e.self:SetSkill(35, 100) end\n  if e.message == \"pet\" then e.self:SpellFinished(338, e.self) end\n  if e.message == \"charm\" then e.self:SpellFinished(1707, e.self:GetTarget()) end\n  if e.message == \"appraise\" then e.self:SpellFinished(4252, e.self:GetTarget()) end\n  if e.message == \"discombobulate\" then e.self:SpellFinished(4264, e.self:GetTarget()) end\nend\n"
    );
    run_with_quests(tweaks, &[("global/global_player.lua", script)], f)
}

/// Characters of level 18 (the templates take 15 to 20) standing at the portal, in the world.
async fn adventurers<const N: usize>(st: &Stack, o: Outside, names: [&str; N]) -> [Bot; N] {
    let mut bots = Vec::new();
    for name in names {
        let mut bot = st.new_character(&name.to_lowercase(), name).await;
        let [x, y, z] = o.at;
        let p = &st.prefix;
        // bound there too: a death comes back to a zone that is up
        st.conn()
            .await
            .query_drop(format!(
                "UPDATE {p}character_bind SET zone_id = {}, instance_id = 0, x = {x}, y = {y}, z = {z} \
                 WHERE id = (SELECT id FROM {p}character_data WHERE name = '{name}')",
                o.zone_id
            ))
            .await
            .expect("bind points");
        st.conn()
            .await
            .query_drop(format!(
                "UPDATE {p}character_data SET level = 18, zone_id = {}, zone_instance = 0, x = {x}, y = {y}, \
                 z = {z} WHERE name = '{name}'",
                o.zone_id
            ))
            .await
            .unwrap();
        st.enter(&mut bot, name).await;
        bots.push(bot);
    }
    match bots.try_into() {
        Ok(b) => b,
        Err(_) => unreachable!(),
    }
}

async fn group(lead: &mut Bot, lead_name: &str, mate: &mut Bot, mate_name: &str) {
    let mut ev_mate = mate.events();
    let mut ev_lead = lead.events();
    lead.group_invite(mate_name);
    ev_mate
        .wait_for(
            |e| matches!(e, Event::GroupInvite { .. }),
            Duration::from_secs(5),
        )
        .await
        .expect("group invite");
    mate.group_accept(lead_name);
    ev_lead
        .wait_for(|e| matches!(e, Event::GroupFollow), Duration::from_secs(5))
        .await
        .expect("group joined");
}

async fn fetch_stone(bot: &Bot) {
    bot.say("stone");
    bot.wait_until(
        |m| m.inv.values().any(|i| *i == STONE),
        Duration::from_secs(5),
    )
    .await
    .expect("the stone");
    // off the cursor: nothing is looted while it holds an item
    let free = bot.with_model(|m| (23..=32i16).find(|s| !m.inv.contains_key(s)));
    bot.move_item((0, 33), (0, free.expect("a free slot")), 0);
}

fn npc(bot: &Bot, name: &str) -> Option<u16> {
    bot.with_model(|m| {
        m.spawns
            .values()
            .find(|s| {
                let alive = s.hp_cur != Some(0) && !m.dead.contains_key(&(s.info.id as u16));
                s.info.is_npc && s.info.name.contains(name) && alive
            })
            .map(|s| s.info.id as u16)
    })
}

async fn seen(bot: &Bot, name: &str) -> u16 {
    bot.wait_until(
        |m| m.spawns.values().any(|s| s.info.name.contains(name)),
        Duration::from_secs(20),
    )
    .await
    .unwrap_or_else(|e| panic!("{name} is not there: {e}"));
    npc(bot, name).unwrap()
}

/// The OP_Adventure* packets of `op` the bot got, each as its u32s.
fn told(bot: &Bot, op: EmuOp) -> Vec<Vec<u32>> {
    bot.with_model(|m| {
        m.adventure
            .iter()
            .filter(|(o, _)| *o == op)
            .map(|(_, d)| {
                d.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&c| u32::from_le_bytes(c))
                    .collect()
            })
            .collect()
    })
}

async fn told_soon(bot: &Bot, op: EmuOp, packet: &[u32]) {
    bot.wait_until(
        |m| {
            m.adventure.iter().any(|(o, d)| {
                *o == op
                    && d.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|&c| u32::from_le_bytes(c))
                        .eq(packet.iter().copied())
            })
        },
        Duration::from_secs(10),
    )
    .await
    .unwrap_or_else(|e| {
        let name = bot.with_model(|m| m.me.name.clone());
        panic!(
            "{name}: no {op:?} {packet:?}: {e} (got {:?})",
            told(bot, op)
        )
    });
}

/// Stand beside the monster `name` and swing until it dies; its spawn id.
async fn kill(bot: &Bot, name: &str) -> u16 {
    let id = seen(bot, name).await;
    let [x, y, z] = bot.with_model(|m| {
        let s = m.spawns.values().find(|s| s.info.id == u32::from(id));
        let i = &s.unwrap().info;
        [i.x, i.y, i.z]
    });
    bot.move_to_and_wait(x - 1.0, y, z, Duration::from_secs(10))
        .await
        .expect("beside it");
    bot.target_id(id);
    bot.wait_until(|m| m.target == Some(id), Duration::from_secs(5))
        .await
        .expect("targeted");
    let mut ev = bot.events();
    bot.face(x, y);
    bot.auto_attack(true);
    ev.wait_for(
        |e| {
            *e == Event::Death {
                spawn_id: id.into(),
            }
        },
        Duration::from_secs(30),
    )
    .await
    .unwrap_or_else(|e| {
        let hits = bot.with_model(|m| m.damage_seen.clone());
        panic!(
            "{name} {id} does not die: {e}; damage {hits:?}; counts {:?}",
            told(bot, ops::OP_AdventureUpdate)
        )
    });
    bot.auto_attack(false);
    id
}

/// Fetch the stone and click the portal.
async fn enter(bot: &Bot, d: Dungeon) {
    fetch_stone(bot).await;
    bot.click_door(d.outside.door);
    arrives(bot, d.zone_id).await;
}

/// The one value the scratch query gives.
async fn value(st: &Stack, sql: &str) -> i64 {
    let sql = sql.replace("{p}", &st.prefix);
    let v: Option<i64> = st.conn().await.query_first(&sql).await.unwrap();
    v.unwrap_or_else(|| panic!("no row: {sql}"))
}

/// Every one of `names` has the win (or loss) of the Deepest Guk theme in adventure_stats.
async fn stats(st: &Stack, names: &[&str], wins: i64, losses: i64) {
    for name in names {
        for (column, want) in [("guk_wins", wins), ("guk_losses", losses)] {
            let got = value(
                st,
                &format!(
                    "SELECT COALESCE(SUM({column}), 0) + 0 FROM {{p}}adventure_stats WHERE player_id = \
                     (SELECT id FROM {{p}}character_data WHERE name = '{name}')"
                ),
            )
            .await;
            assert_eq!(got, want, "{name} {column}");
        }
    }
}

/// Camp, and see that the points of the theme and the spendable total are saved.
async fn saved_points(st: &Stack, bot: Bot, name: &str, points: i64) {
    bot.camp(Duration::from_millis(500)).await.expect("camp");
    for column in ["ldon_points_guk", "ldon_points_available"] {
        let sql = format!("SELECT {column} FROM {{p}}character_data WHERE name = '{name}'");
        let mut got = value(st, &sql).await;
        for _ in 0..50 {
            if got == points {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            got = value(st, &sql).await;
        }
        assert_eq!(got, points, "{name} {column}");
    }
}

/// AdventureRequest_Struct {risk (1 normal, 2 hard), entity id, type} to the recruiter.
async fn request(bot: &Bot, kind: u32) {
    let recruiter = seen(bot, "Kallei").await;
    let mut req = Vec::new();
    for v in [1u32, u32::from(recruiter), kind] {
        req.extend(v.to_le_bytes());
    }
    bot.send_raw(ops::OP_AdventureRequest, req);
}

/// Ask for any adventure and take what is offered.
async fn accept(lead: &Bot) {
    accept_kind(lead, 0).await;
}

/// The same, asking for one kind of adventure (1 boss, 2 kill, 3 collect, 4 rescue; 0 any).
async fn accept_kind(lead: &Bot, kind: u32) {
    let since = lead.op_count(ops::OP_AdventureDetails);
    request(lead, kind).await;
    assert!(
        lead.wait_op(ops::OP_AdventureDetails, since, Duration::from_secs(10))
            .await,
        "the leader is offered an adventure"
    );
    lead.send_raw(ops::OP_LDoNButton, vec![1]);
}

/// Wait until the bot stands in `zone`.
async fn arrives(bot: &Bot, zone: u32) {
    bot.wait_until(
        |m| u32::from(m.me.zone_id) == zone && m.zoned_in(),
        Duration::from_secs(30),
    )
    .await
    .unwrap_or_else(|e| {
        panic!(
            "not in zone {zone}: {e} (in {})",
            bot.with_model(|m| m.me.zone_id)
        )
    });
}

fn near(bot: &Bot, at: [f32; 3]) {
    let me = bot.with_model(|m| [m.me.x, m.me.y, m.me.z]);
    assert!(
        (0..3).all(|i| (me[i] - at[i]).abs() < 10.0),
        "at {me:?}, not at {at:?}"
    );
}

#[test]
fn ldon_the_portal_takes_the_group_with_the_stone_and_no_one_else() {
    let mut tweaks = tables(&[KILL]);
    tweaks.extend(spawn(
        1_900_200,
        KILL.trash,
        KILL.short,
        1,
        [-790.0, -385.0, 95.2],
    ));
    run_ldon(tweaks, |st| async move {
        let [mut lead, mut mate, stranger] =
            adventurers(&st, GUKTOP, ["Portlead", "Portmate", "Portodd"]).await;
        group(&mut lead, "Portlead", &mut mate, "Portmate").await;
        accept(&lead).await;
        for b in [&lead, &mate] {
            assert!(
                b.wait_op(ops::OP_AdventureData, 0, Duration::from_secs(15))
                    .await,
                "both get the adventure"
            );
        }

        // no stone: refused, still outside
        let mut ev = lead.events();
        lead.click_door(GUKTOP.door);
        ev.wait_for(|e| *e == Event::Message(5141), Duration::from_secs(5))
            .await
            .expect("refused without the stone");
        assert_eq!(lead.with_model(|m| u32::from(m.me.zone_id)), GUKTOP.zone_id);

        // with it: in, and it is on the key ring
        fetch_stone(&lead).await;
        lead.click_door(GUKTOP.door);
        arrives(&lead, KILL.zone_id).await;
        near(&lead, KILL.dest);
        let instance = lead.with_model(|m| m.me.instance);
        assert_ne!(instance, 0, "an instance");
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let row: Option<(u32, u32)> = c
            .query_first(format!(
                "SELECT zone, version FROM {p}instance_list WHERE id = {instance}"
            ))
            .await
            .unwrap();
        assert_eq!(row, Some((KILL.zone_id, 1)), "the dungeon, its version");
        let ring: Vec<u32> = c
            .query(format!(
                "SELECT item_id FROM {p}keyring WHERE char_id = \
                 (SELECT id FROM {p}character_data WHERE name = 'Portlead')"
            ))
            .await
            .unwrap();
        assert_eq!(ring, [STONE], "the stone is on the key ring");

        // the second member follows into the same instance
        fetch_stone(&mate).await;
        mate.click_door(GUKTOP.door);
        arrives(&mate, KILL.zone_id).await;
        near(&mate, KILL.dest);
        assert_eq!(mate.with_model(|m| m.me.instance), instance);

        // a stranger with a stone: the door does nothing, and asking for the instance outright does not either
        fetch_stone(&stranger).await;
        stranger.click_door(GUKTOP.door);
        tokio::time::sleep(Duration::from_secs(2)).await;
        stranger.zone_to(KILL.zone_id as u16, instance);
        tokio::time::sleep(Duration::from_secs(3)).await;
        let (zone, inside) = stranger.with_model(|m| (u32::from(m.me.zone_id), m.me.instance));
        assert!(
            zone != KILL.zone_id && inside != instance,
            "a stranger is in the dungeon: zone {zone} instance {inside}"
        );
    });
}

/// The leader kills, one member waits outside (another zone) and one has camped: all three win.
#[test]
fn ldon_a_kill_adventure_is_won_by_every_member() {
    let mut tweaks = tables(&[KILL]);
    for (i, y) in [-385.0, -370.0].into_iter().enumerate() {
        tweaks.extend(spawn(
            1_900_200 + i as u32,
            KILL.trash,
            KILL.short,
            1,
            [-790.0, y, 95.2],
        ));
    }
    run_ldon(tweaks, |st| async move {
        let [mut lead, mut mate, mut away] =
            adventurers(&st, GUKTOP, ["Winlead", "Winmate", "Winaway"]).await;
        group(&mut lead, "Winlead", &mut mate, "Winmate").await;
        group(&mut lead, "Winlead", &mut away, "Winaway").await;
        accept(&lead).await;
        assert!(
            away.wait_op(ops::OP_AdventureData, 0, Duration::from_secs(15))
                .await,
            "the third member gets the adventure"
        );
        away.camp(Duration::from_millis(500)).await.expect("camp");

        enter(&lead, KILL).await;
        kill(&lead, "Witness").await;
        told_soon(&lead, ops::OP_AdventureUpdate, &[1, 2]).await;
        kill(&lead, "Witness").await;
        told_soon(&lead, ops::OP_AdventureFinish, &[1, KILL.win]).await;
        told_soon(&mate, ops::OP_AdventureFinish, &[1, KILL.win]).await;
        assert_eq!(mate.with_model(|m| u32::from(m.me.zone_id)), GUKTOP.zone_id);
        stats(&st, &["Winlead", "Winmate", "Winaway"], 1, 0).await;

        // the one who was offline gets the result on coming back
        let mut away = Bot::connect(st.config()).await.expect("connect");
        away.login("winaway", "winawaypw").await.expect("login");
        st.enter(&mut away, "Winaway").await;
        told_soon(&away, ops::OP_AdventureFinish, &[1, KILL.win]).await;

        for b in [&lead, &mate, &away] {
            assert_eq!(told(b, ops::OP_AdventureFinish).len(), 1);
        }
        saved_points(&st, lead, "Winlead", KILL.win.into()).await;
        saved_points(&st, mate, "Winmate", KILL.win.into()).await;
        saved_points(&st, away, "Winaway", KILL.win.into()).await;
    });
}

/// What the zone says in the adventure window (OP_AdventureInfo).
async fn hears(bot: &Bot, text: &str) {
    bot.wait_until(
        |m| {
            m.adventure
                .iter()
                .any(|(o, d)| *o == ops::OP_AdventureInfo && d.starts_with(text.as_bytes()))
        },
        Duration::from_secs(30),
    )
    .await
    .unwrap_or_else(|e| {
        panic!(
            "{} is not told {text:?}: {e}",
            bot.with_model(|m| m.me.name.clone())
        )
    });
}

const UNASSIGNED: &str = "You are not currently assigned to an adventure.";

/// A group of two takes `d` (the only template there is) at its portal.
async fn offered(st: &Stack, d: Dungeon, names: [&str; 2]) -> [Bot; 2] {
    let [mut lead, mut mate] = adventurers(st, d.outside, names).await;
    group(&mut lead, names[0], &mut mate, names[1]).await;
    accept(&lead).await;
    assert!(
        mate.wait_op(ops::OP_AdventureData, 0, Duration::from_secs(15))
            .await,
        "the member gets the adventure"
    );
    [lead, mate]
}

/// The same, and the leader goes in.
async fn started(st: &Stack, d: Dungeon, names: [&str; 2]) -> [Bot; 2] {
    let [lead, mate] = offered(st, d, names).await;
    enter(&lead, d).await;
    near(&lead, d.dest);
    [lead, mate]
}

/// Both are told of the win once and have its points and the win in the database.
async fn won(st: &Stack, d: Dungeon, bots: [Bot; 2], names: [&str; 2]) {
    for b in &bots {
        told_soon(b, ops::OP_AdventureFinish, &[1, d.win]).await;
        assert_eq!(told(b, ops::OP_AdventureFinish).len(), 1);
    }
    stats(st, &names, 1, 0).await;
    for (bot, name) in bots.into_iter().zip(names) {
        saved_points(st, bot, name, d.win.into()).await;
    }
}

#[test]
fn ldon_an_assassination_is_won_by_killing_the_boss_that_the_kills_bring() {
    let mut tweaks = tables(&[ASSASSINATE]);
    tweaks.extend(weak(BOSS));
    // PEQ's spot is over a minute's walk from the way in
    let [x, y, z] = ASSASSINATE.dest;
    let boss_at = [x + 11.0, y + 30.0, z];
    tweaks.push(format!(
        "UPDATE {{p}}adventure_template SET assa_x = {}, assa_y = {}, assa_z = {z} WHERE id = {}",
        boss_at[0], boss_at[1], ASSASSINATE.template
    ));
    tweaks.push(
        "UPDATE {p}rule_values SET rule_value = '2' WHERE rule_name = 'Adventure:NumberKillsForBossSpawn'"
            .to_string(),
    );
    for (i, y) in [-832.0, -817.0].into_iter().enumerate() {
        let d = ASSASSINATE;
        let at = [d.dest[0] + 11.0, y, d.dest[2]];
        tweaks.extend(spawn(1_900_200 + i as u32, d.trash, d.short, 1, at));
    }
    run_ldon(tweaks, move |st| async move {
        let names = ["Slaylead", "Slaymate"];
        let [lead, mate] = started(&st, ASSASSINATE, names).await;
        kill(&lead, "Witness").await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(npc(&lead, "Lokta"), None, "no boss after one kill of two");
        kill(&lead, "Witness").await;
        let boss = seen(&lead, "Lokta").await;
        let at = lead.with_model(|m| {
            let s = m.spawns.values().find(|s| s.info.id == u32::from(boss));
            s.map(|s| [s.info.x, s.info.y, s.info.z])
        });
        let at = at.expect("the boss");
        assert!(
            (0..2).all(|i| (at[i] - boss_at[i]).abs() < 5.0),
            "the boss is at {at:?}, not at {boss_at:?}"
        );
        kill(&lead, "Lokta").await;
        won(&st, ASSASSINATE, [lead, mate], names).await;
    });
}

#[test]
fn ldon_a_collect_adventure_is_won_by_looting_the_corpses() {
    let d = COLLECT;
    let mut tweaks = tables(&[d]);
    tweaks.push(format!(
        "INSERT IGNORE INTO {{p}}items SELECT * FROM items WHERE id = {SLUDGE}"
    ));
    for i in 0..3 {
        let at = [d.dest[0] + 11.0, d.dest[1] + 15.0 * i as f32, d.dest[2]];
        tweaks.extend(spawn(1_900_200 + i, d.trash, d.short, 1, at));
    }
    run_ldon(tweaks, |st| async move {
        let names = ["Takelead", "Takemate"];
        let [lead, mate] = started(&st, COLLECT, names).await;
        let bag = lead.with_model(|m| (23..=32i16).rev().find(|s| !m.inv.contains_key(s)));
        let bag = bag.expect("a free slot");
        for n in 1..=COLLECT.count {
            let corpse = u32::from(kill(&lead, "Darta").await);
            let since = lead.op_count(ops::OP_ItemPacket);
            lead.loot_request(corpse);
            assert!(
                lead.wait_op(ops::OP_ItemPacket, since, Duration::from_secs(5))
                    .await,
                "a sample on the corpse"
            );
            lead.loot_item(corpse, 23);
            if n < COLLECT.count {
                told_soon(&lead, ops::OP_AdventureUpdate, &[n, COLLECT.count]).await;
            } else {
                told_soon(&lead, ops::OP_AdventureFinish, &[1, COLLECT.win]).await;
            }
            lead.end_loot(corpse);
            // the sample lands on the cursor: stack it away before the next one
            lead.move_item((0, 33), (0, bag), 1);
        }
        won(&st, COLLECT, [lead, mate], names).await;
    });
}

#[test]
fn ldon_a_rescue_is_won_by_leading_the_captive_to_the_way_in() {
    let d = RESCUE;
    let cell = [d.dest[0] - 150.0, d.dest[1], d.dest[2]];
    let mut tweaks = tables(&[d]);
    tweaks.extend(spawn(1_900_200, CRAKUSH, d.short, 1, cell));
    tweaks.extend(spawn(
        1_900_201,
        d.trash,
        d.short,
        1,
        [cell[0], cell[1] + 40.0, cell[2]],
    ));
    // Cavorting Bones, for the pet the captive takes the place of
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 338".to_string(),
    );
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_types SELECT * FROM npc_types WHERE name = 'skel_pet_1_'"
            .to_string(),
    );
    run_ldon(tweaks, move |st| async move {
        let names = ["Freelead", "Freemate"];
        let [lead, mate] = started(&st, RESCUE, names).await;
        let captive = seen(&lead, "Crakush").await;
        let hail = async || {
            lead.move_to_and_wait(cell[0] + 4.0, cell[1], cell[2], Duration::from_secs(10))
                .await
                .expect("at the cell");
            lead.target_id(captive);
            lead.wait_until(|m| m.target == Some(captive), Duration::from_secs(5))
                .await
                .expect("targeted");
            lead.say("Hail, Crakush");
            tokio::time::sleep(Duration::from_secs(1)).await;
        };
        // with a guard near, the captive stays
        hail().await;
        lead.move_to(RESCUE.dest[0], RESCUE.dest[1], RESCUE.dest[2]);
        tokio::time::sleep(Duration::from_secs(8)).await;
        assert_eq!(
            npc(&lead, "Crakush"),
            Some(captive),
            "the captive stays while a guard is near"
        );
        assert!(told(&lead, ops::OP_AdventureFinish).is_empty());

        kill(&lead, "Witness").await;
        // a summoned pet makes way for the captive
        let npcs = |m: &eq_bot::Model| -> std::collections::BTreeSet<u32> {
            let spawns = m.spawns.values().filter(|s| s.info.is_npc);
            spawns.map(|s| s.info.id).collect()
        };
        let before = lead.with_model(npcs);
        lead.say("pet");
        lead.wait_until(
            |m| npcs(m).difference(&before).count() == 1,
            Duration::from_secs(20),
        )
        .await
        .expect("a pet");
        let pet = lead.with_model(|m| *npcs(m).difference(&before).next().unwrap());
        hail().await;
        lead.wait_until(|m| !npcs(m).contains(&pet), Duration::from_secs(10))
            .await
            .expect("the old pet is gone");
        lead.move_to(RESCUE.dest[0], RESCUE.dest[1], RESCUE.dest[2]);
        lead.wait_until(
            |m| {
                m.adventure
                    .iter()
                    .any(|(o, _)| *o == ops::OP_AdventureFinish)
            },
            Duration::from_secs(45),
        )
        .await
        .unwrap_or_else(|e| {
            let at = lead.with_model(|m| {
                let s = m.spawns.values().find(|s| s.info.id == u32::from(captive));
                s.map(|s| [s.info.x, s.info.y, s.info.z])
            });
            panic!("the captive is not brought out: {e}; it is at {at:?}")
        });
        won(&st, RESCUE, [lead, mate], names).await;
    });
}

/// Hailing a captive breaks the charm of the old pet and leaves the NPC where it is.
#[test]
fn ldon_the_captive_breaks_a_charm() {
    let d = RESCUE;
    let cell = [d.dest[0] - 150.0, d.dest[1], d.dest[2]];
    let mut tweaks = tables(&[d]);
    tweaks.extend(spawn(1_900_200, CRAKUSH, d.short, 1, cell));
    // the one to charm: a pet is no guard, so it need not die for the hail
    tweaks.extend(spawn(
        1_900_201,
        d.trash,
        d.short,
        1,
        [cell[0], cell[1] + 40.0, cell[2]],
    ));
    // Dictate
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 1707".to_string(),
    );
    run_ldon(tweaks, move |st| async move {
        let [lead, _mate] = started(&st, RESCUE, ["Charmlead", "Charmmate"]).await;
        let captive = seen(&lead, "Crakush").await;
        let thrall = seen(&lead, "Witness").await;
        lead.move_to_and_wait(cell[0] + 4.0, cell[1], cell[2], Duration::from_secs(10))
            .await
            .expect("at the cell");
        let target = async |id: u16| {
            lead.target_id(id);
            lead.wait_until(|m| m.target == Some(id), Duration::from_secs(5))
                .await
                .expect("targeted");
        };
        // Charm_Struct: owner, pet, 1 = charmed, 0 = broken
        let charm = |command: u32| {
            move |m: &eq_bot::Model| {
                m.adventure.iter().any(|(o, d)| {
                    *o == ops::OP_Charm
                        && d[4..]
                            == [u32::from(thrall).to_le_bytes(), command.to_le_bytes()].concat()
                })
            }
        };
        target(thrall).await;
        lead.say("charm");
        lead.wait_until(charm(1), Duration::from_secs(20))
            .await
            .expect("charmed");
        assert!(!lead.with_model(charm(0)));
        target(captive).await;
        lead.say("Hail, Crakush");
        lead.wait_until(charm(0), Duration::from_secs(10))
            .await
            .expect("the charm is broken");
        assert_eq!(npc(&lead, "Witness"), Some(thrall), "it is not despawned");
    });
}

/// Nobody goes in while the time to do so runs: the adventure is gone without a result, and the portal is shut.
#[test]
fn ldon_the_time_to_enter_runs_out() {
    let mut tweaks = tables(&[KILL]);
    tweaks.push("UPDATE {p}adventure_template SET zone_in_time = 8".to_string());
    run_ldon(tweaks, |st| async move {
        let names = ["Latelead", "Latemate"];
        let [lead, mate] = offered(&st, KILL, names).await;
        for b in [&lead, &mate] {
            hears(b, UNASSIGNED).await;
            assert!(told(b, ops::OP_AdventureFinish).is_empty());
        }
        stats(&st, &names, 0, 0).await;
        // as upstream, the instance_list row stays; its players go
        let players = format!(
            "SELECT COUNT(*) FROM {{p}}instance_list_player WHERE id IN \
             (SELECT id FROM {{p}}instance_list WHERE zone = {})",
            KILL.zone_id
        );
        assert_eq!(value(&st, &players).await, 0, "the instance has no players");

        fetch_stone(&lead).await;
        let mut ev = lead.events();
        lead.click_door(GUKTOP.door);
        ev.wait_for(|e| *e == Event::Message(5141), Duration::from_secs(5))
            .await
            .expect("the portal is shut");
        assert_eq!(lead.with_model(|m| u32::from(m.me.zone_id)), GUKTOP.zone_id);
    });
}

/// The adventure's time runs out: half an hour more for the lesser reward, which counts as a win.
#[test]
fn ldon_a_late_win_takes_the_second_place_reward() {
    let mut tweaks = tables(&[KILL]);
    tweaks.push("UPDATE {p}adventure_template SET duration = 20".to_string());
    for (i, y) in [-385.0, -370.0].into_iter().enumerate() {
        tweaks.extend(spawn(
            1_900_200 + i as u32,
            KILL.trash,
            KILL.short,
            1,
            [-790.0, y, 95.2],
        ));
    }
    run_ldon(tweaks, |st| async move {
        let names = ["Slowlead", "Slowmate"];
        let [lead, mate] = started(&st, KILL, names).await;
        for b in [&lead, &mate] {
            b.wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("failed to complete your adventure in time"))
                },
                Duration::from_secs(40),
            )
            .await
            .expect("told that the time ran out");
        }
        kill(&lead, "Witness").await;
        kill(&lead, "Witness").await;
        for b in [&lead, &mate] {
            told_soon(b, ops::OP_AdventureFinish, &[1, KILL.lose]).await;
        }
        stats(&st, &names, 1, 0).await;
        for (bot, name) in [lead, mate].into_iter().zip(names) {
            saved_points(&st, bot, name, KILL.lose.into()).await;
        }
    });
}

/// Leaving before anybody went in costs nothing, from inside it is refused, from outside later it is a loss;
/// whoever stays still wins.
#[test]
fn ldon_leaving_an_adventure() {
    let mut tweaks = tables(&[KILL]);
    for (i, y) in [-385.0, -370.0].into_iter().enumerate() {
        tweaks.extend(spawn(
            1_900_200 + i as u32,
            KILL.trash,
            KILL.short,
            1,
            [-790.0, y, 95.2],
        ));
    }
    run_ldon(tweaks, |st| async move {
        let [mut lead, mut mate, mut early] =
            adventurers(&st, GUKTOP, ["Staylead", "Quitlate", "Quitsoon"]).await;
        group(&mut lead, "Staylead", &mut mate, "Quitlate").await;
        group(&mut lead, "Staylead", &mut early, "Quitsoon").await;
        accept(&lead).await;
        for b in [&mate, &early] {
            assert!(
                b.wait_op(ops::OP_AdventureData, 0, Duration::from_secs(15))
                    .await,
                "the members get the adventure"
            );
        }

        early.send_raw(ops::OP_LeaveAdventure, Vec::new());
        hears(&early, UNASSIGNED).await;
        stats(&st, &["Quitsoon"], 0, 0).await;

        enter(&lead, KILL).await;
        lead.send_raw(ops::OP_LeaveAdventure, Vec::new());
        lead.wait_until(
            |m| {
                m.texts
                    .iter()
                    .any(|t| t == "You cannot leave this adventure at this time.")
            },
            Duration::from_secs(10),
        )
        .await
        .expect("refused inside");

        mate.send_raw(ops::OP_LeaveAdventure, Vec::new());
        hears(&mate, UNASSIGNED).await;
        stats(&st, &["Quitlate"], 0, 1).await;

        kill(&lead, "Witness").await;
        kill(&lead, "Witness").await;
        told_soon(&lead, ops::OP_AdventureFinish, &[1, KILL.win]).await;
        for b in [&mate, &early] {
            assert!(
                told(b, ops::OP_AdventureFinish).is_empty(),
                "a result for a leaver"
            );
        }
        stats(&st, &["Staylead"], 1, 0).await;
        saved_points(&st, lead, "Staylead", KILL.win.into()).await;
    });
}

/// The member who waited outside spends the points of a win at PEQ's adventure merchant: too few are refused, a
/// purchase takes them from the spendable total only, and a sale gives 70% back.
#[test]
fn ldon_the_points_buy_at_the_adventure_merchant_and_a_sale_gives_some_back() {
    let mut tweaks = tables(&[KILL]);
    for (i, y) in [-385.0, -370.0].into_iter().enumerate() {
        let at = [-790.0, y, 95.2];
        tweaks.extend(spawn(1_900_200 + i as u32, KILL.trash, KILL.short, 1, at));
    }
    let [x, y, z] = GUKTOP.at;
    tweaks.push(format!(
        "REPLACE INTO {{p}}npc_types SELECT * FROM npc_types WHERE id = {MERCHANT}"
    ));
    let at = [x + 6.0, y + 4.0, z];
    tweaks.extend(placed(1_900_110, MERCHANT, GUKTOP.short, 0, at));
    for sql in [
        "INSERT INTO {p}merchantlist SELECT * FROM merchantlist WHERE merchantid = 34148",
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN \
         (SELECT item FROM merchantlist WHERE merchantid = 34148)",
    ] {
        tweaks.push(sql.to_string());
    }
    run_ldon(tweaks, |st| async move {
        let [lead, mate] = started(&st, KILL, ["Buylead", "Buymate"]).await;
        kill(&lead, "Witness").await;
        kill(&lead, "Witness").await;
        told_soon(&mate, ops::OP_AdventureFinish, &[1, KILL.win]).await;

        let merchant = u32::from(seen(&mate, "Dereu").await);
        let packet = |v: &[u32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let since = mate.op_count(ops::OP_AdventureMerchantResponse);
        mate.send_raw(ops::OP_AdventureMerchantRequest, packet(&[1, merchant]));
        assert!(
            mate.wait_op(
                ops::OP_AdventureMerchantResponse,
                since,
                Duration::from_secs(10)
            )
            .await,
            "the wares"
        );
        let wares = mate.with_model(|m| {
            let list = m
                .adventure
                .iter()
                .find(|(o, _)| *o == ops::OP_AdventureMerchantResponse);
            String::from_utf8_lossy(&list.unwrap().1[1..]).into_owned()
        });
        for (item, price) in [(CRYSTAL, 60), (IDOL, 10)] {
            let ware = format!("|{item}|{price}|");
            assert!(wares.contains(&ware), "no {ware} in {wares}");
        }

        let mut ev = mate.events();
        mate.send_raw(
            ops::OP_AdventureMerchantPurchase,
            packet(&[1, merchant, CRYSTAL, 0]),
        );
        ev.wait_for(
            |e| matches!(e, Event::Text(_, t) if t == "You cannot afford that item."),
            Duration::from_secs(5),
        )
        .await
        .expect("refused");

        // available is the first of the packet's words, the Deepest Guk theme the fifteenth
        let points = async |available: u32| {
            mate.wait_until(
                |m| {
                    m.adventure.iter().rev().any(|(o, d)| {
                        *o == ops::OP_AdventurePointsUpdate
                            && d[..4] == available.to_le_bytes()
                            && d[56..60] == KILL.win.to_le_bytes()
                    })
                },
                Duration::from_secs(5),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "not {available} to spend: {e} (got {:?})",
                    told(&mate, ops::OP_AdventurePointsUpdate)
                )
            });
        };
        let items = mate.op_count(ops::OP_ItemPacket);
        mate.send_raw(
            ops::OP_AdventureMerchantPurchase,
            packet(&[1, merchant, IDOL, 0]),
        );
        points(KILL.win - 10).await;
        assert!(
            mate.wait_op(ops::OP_ItemPacket, items, Duration::from_secs(5))
                .await,
            "the idol"
        );
        // a range item: the merchant puts it on, and only loose slots can be sold from
        let bag = mate.with_model(|m| (23..=32i16).rev().find(|s| !m.inv.contains_key(s)));
        let bag = bag.expect("a free slot");
        mate.move_item_slot(11, bag as u32, 0);

        // the client's own sell struct: {0, merchant, slot {slot, bag sub, augment, 0}, charges, price}
        let mut sell = packet(&[0, merchant]);
        for v in [bag, -1, -1, 0] {
            sell.extend(v.to_le_bytes());
        }
        sell.extend(packet(&[1, 0]));
        mate.send_raw(ops::OP_AdventureMerchantSell, sell);
        points(KILL.win - 10 + 7).await;

        mate.camp(Duration::from_millis(500)).await.expect("camp");
        for (column, want) in [
            ("ldon_points_guk", KILL.win),
            ("ldon_points_available", KILL.win - 3),
        ] {
            let sql = format!("SELECT {column} FROM {{p}}character_data WHERE name = 'Buymate'");
            assert_eq!(value(&st, &sql).await, i64::from(want), "{column}");
        }
    });
}

/// A second adventure can be asked for as soon as one is won, but not the same dungeon again; the leaderboard
/// world builds from adventure_stats has both winners.
#[test]
fn ldon_a_second_adventure_and_the_leaderboard_after_a_win() {
    let mut tweaks = tables(&[KILL, ASSASSINATE]);
    // the stats of a character who was deleted: ranked nowhere
    tweaks.push("INSERT INTO {p}adventure_stats (player_id, guk_wins) VALUES (4000000, 9)".into());
    for (i, y) in [-385.0, -370.0].into_iter().enumerate() {
        let at = [-790.0, y, 95.2];
        tweaks.extend(spawn(1_900_200 + i as u32, KILL.trash, KILL.short, 1, at));
    }
    run_ldon(tweaks, |st| async move {
        let mut st = st;
        let names = ["Againlead", "Againmate"];
        let [mut lead, mut mate] = adventurers(&st, GUKTOP, names).await;
        group(&mut lead, names[0], &mut mate, names[1]).await;
        // 397, the kill adventure; the leader stays outside to ask again
        accept_kind(&lead, 2).await;
        assert!(
            mate.wait_op(ops::OP_AdventureData, 0, Duration::from_secs(15))
                .await
        );
        enter(&mate, KILL).await;
        kill(&mate, "Witness").await;
        kill(&mate, "Witness").await;
        for b in [&lead, &mate] {
            told_soon(b, ops::OP_AdventureFinish, &[1, KILL.win]).await;
        }

        // as upstream: what world sends about a finished adventure names no player, so the zone drops it
        // and takes whoever has not zoned since for still on it: their next request goes unanswered
        tokio::time::sleep(Duration::from_millis(5500)).await;
        let answers =
            || [ops::OP_AdventureInfo, ops::OP_AdventureDetails].map(|o| lead.op_count(o));
        let said = answers();
        request(&lead, 0).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(answers(), said);

        // the one who walks out asks: the dungeon just won is not offered again
        leave_dungeon(&mate, GUKTOP).await;
        request(&mate, 2).await;
        hears(&mate, "The number of adventures returned was zero.").await;
        // any other kind, at once (one request every 5 seconds): the boss adventure of the other template
        tokio::time::sleep(Duration::from_millis(5500)).await;
        accept(&mate).await;
        for b in [&lead, &mate] {
            told_soon(b, ops::OP_AdventureUpdate, &[0, ASSASSINATE.count]).await;
        }

        // the ranking is read from the database every 3 minutes, and when world starts
        st.restart_world().await;
        back(&st, names).await;
        lead.send_raw(ops::OP_AdventureLeaderboardRequest, vec![0; 12]);
        assert!(
            lead.wait_op(
                ops::OP_AdventureLeaderboardReply,
                0,
                Duration::from_secs(10)
            )
            .await,
            "the leaderboard"
        );
        let b = lead.with_model(|m| {
            let p = m
                .adventure
                .iter()
                .find(|(o, _)| *o == ops::OP_AdventureLeaderboardReply);
            p.map(|(_, d)| d.clone())
        });
        let b = b.expect("the leaderboard");
        let u32_at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        assert_eq!(
            (u32_at(8), u32_at(12)),
            (1, 0),
            "the asker's own wins and losses"
        );
        assert!(u32_at(16) < 2, "ranked among the two: {}", u32_at(16));
        let mut rows: Vec<(String, u32, u32)> = (0..2)
            .map(|i| 20 + 72 * i)
            .map(|at| {
                let name = b[at..at + 64].split(|c| *c == 0).next().unwrap();
                let name = String::from_utf8_lossy(name).into_owned();
                (name, u32_at(at + 64), u32_at(at + 68))
            })
            .collect();
        rows.sort();
        assert_eq!(rows, names.map(|n| (n.to_string(), 1, 0)));
    });
}

/// Wait until the zones told the new world who is in them.
async fn back(st: &Stack, names: [&str; 2]) {
    for _ in 0..40 {
        let who = st.world_console("who").await;
        if names.iter().all(|n| who.contains(n)) {
            return;
        }
    }
    panic!("the zones did not come back to world");
}

/// World keeps adventures in memory only, as upstream: after a restart nothing is left of one. The kills
/// count for nobody, the portal is shut, nobody is told and nothing is recorded. The new world has no login
/// keys either (a zone never learns them, upstream's too), so the next zoning drops to the login screen; a
/// fresh login comes back outside the dungeon, and the group may ask again.
#[test]
fn ldon_a_world_restart_loses_the_running_adventure() {
    let mut tweaks = tables(&[KILL]);
    for (i, y) in [-385.0, -370.0].into_iter().enumerate() {
        let at = [-790.0, y, 95.2];
        tweaks.extend(spawn(1_900_200 + i as u32, KILL.trash, KILL.short, 1, at));
    }
    run_ldon(tweaks, |st| async move {
        let mut st = st;
        let names = ["Lostlead", "Lostmate"];
        let [lead, mut mate] = started(&st, KILL, names).await;
        kill(&lead, "Witness").await;
        told_soon(&lead, ops::OP_AdventureUpdate, &[1, KILL.count]).await;

        st.restart_world().await;
        back(&st, names).await;
        let updates = told(&lead, ops::OP_AdventureUpdate).len();
        kill(&lead, "Witness").await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(told(&lead, ops::OP_AdventureUpdate).len(), updates);
        assert!(told(&lead, ops::OP_AdventureFinish).is_empty());
        stats(&st, &names, 0, 0).await;

        // the portal no longer knows the member who had not gone in yet
        fetch_stone(&mate).await;
        let mut ev = mate.events();
        mate.click_door(GUKTOP.door);
        ev.wait_for(|e| *e == Event::Message(5141), Duration::from_secs(5))
            .await
            .expect("the portal is shut");

        // walking out: the new world refuses the old session key
        let mut ev = lead.events();
        lead.move_to_and_wait(-830.0, -397.0, 93.0, Duration::from_secs(20))
            .await
            .expect("at the way out");
        lead.click_door(2);
        ev.wait_for(|e| *e == Event::Disconnected, Duration::from_secs(30))
            .await
            .expect("dropped to the login screen");
        assert!(told(&lead, ops::OP_AdventureFinish).is_empty());

        let mut lead = Bot::connect(st.config()).await.expect("loginserver");
        lead.login("lostlead", "lostleadpw").await.expect("login");
        lead.enter_world(names[0]).await.expect("in the world");
        arrives(&lead, GUKTOP.zone_id).await;
        // a fresh login drops the group (upstream's too); the other member still holds the old
        // one, leaves it, and they group again
        mate.group_disband();
        tokio::time::sleep(Duration::from_secs(2)).await;
        group(&mut lead, names[0], &mut mate, names[1]).await;
        accept(&lead).await;
        assert!(
            lead.wait_op(ops::OP_AdventureData, 0, Duration::from_secs(10))
                .await,
            "a new adventure"
        );
    });
}

/// Gukc's way out, the portal at its entrance.
async fn leave_dungeon(bot: &Bot, to: Outside) {
    bot.move_to_and_wait(-830.0, -397.0, 93.0, Duration::from_secs(20))
        .await
        .expect("at the way out");
    bot.click_door(2);
    arrives(bot, to.zone_id).await;
}

/// Walking out and back in is the same instance with the dead still dead; dying inside leaves the corpse in
/// the instance and the adventure running, and the dead member is rewarded where they woke up.
#[test]
fn ldon_walking_out_and_dying_keep_the_adventure() {
    let mut tweaks = tables(&[KILL]);
    for (i, y) in [-385.0, -370.0].into_iter().enumerate() {
        let at = [-790.0, y, 95.2];
        tweaks.extend(spawn(1_900_200 + i as u32, KILL.trash, KILL.short, 1, at));
    }
    // something that kills with one blow
    let killer = COLLECT.trash;
    tweaks.extend(spawn(
        1_900_210,
        killer,
        KILL.short,
        1,
        [-801.0, -340.0, 95.2],
    ));
    tweaks.push(format!(
        "UPDATE {{p}}npc_types SET level = 60, hp = 100000, mindmg = 30000, maxdmg = 30000 WHERE id = {killer}"
    ));
    run_ldon(tweaks, |st| async move {
        let names = ["Backlead", "Backmate"];
        let [lead, mate] = started(&st, KILL, names).await;
        let instance = lead.with_model(|m| m.me.instance);
        kill(&lead, "Witness").await;
        told_soon(&lead, ops::OP_AdventureUpdate, &[1, KILL.count]).await;

        leave_dungeon(&lead, GUKTOP).await;
        // long enough for the empty instance to shut down
        tokio::time::sleep(Duration::from_secs(5)).await;
        let since = lead.op_count(ops::OP_AdventureData);
        lead.click_door(GUKTOP.door);
        arrives(&lead, KILL.zone_id).await;
        assert_eq!(lead.with_model(|m| m.me.instance), instance);
        assert!(
            lead.wait_op(ops::OP_AdventureData, since, Duration::from_secs(10))
                .await,
            "the adventure's window again"
        );
        told_soon(&lead, ops::OP_AdventureUpdate, &[1, KILL.count]).await;
        seen(&lead, "Witness").await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let witnesses = lead.with_model(|m| {
            let s = m.spawns.values();
            s.filter(|s| s.info.is_npc && s.info.name.contains("Witness"))
                .count()
        });
        assert_eq!(witnesses, 1, "the one killed stays dead");

        let id = seen(&lead, "Darta").await;
        lead.move_to_and_wait(-801.0, -342.0, 95.2, Duration::from_secs(10))
            .await
            .expect("beside it");
        lead.target_id(id);
        lead.face(-801.0, -340.0);
        lead.auto_attack(true);
        lead.wait_until(
            |m| u32::from(m.me.zone_id) != KILL.zone_id && m.zoned_in(),
            Duration::from_secs(40),
        )
        .await
        .unwrap_or_else(|e| {
            let seen = lead.with_model(|m| (m.target, m.damage_seen.clone()));
            panic!("dead, and awake at the bind point: {e}; {seen:?}")
        });
        lead.auto_attack(false);
        let corpses = value(
            &st,
            &format!(
                "SELECT COUNT(*) FROM {{p}}character_corpses WHERE zone_id = {} AND instance_id = {instance}",
                KILL.zone_id
            ),
        )
        .await;
        assert_eq!(corpses, 1, "the corpse stays in the dungeon");

        // the other member finishes it
        enter(&mate, KILL).await;
        assert_eq!(mate.with_model(|m| m.me.instance), instance);
        kill(&mate, "Witness").await;
        won(&st, KILL, [lead, mate], names).await;
    });
}

/// The traps, locks and loot are PEQ's (gukc's barrels and chests, trap template 43, loottable 90198); only the
/// trap's blow is made survivable (and the two chest spells unresistable), and every class may learn to pick locks,
/// as a rogue does.
/// RoF2 has no packet that senses or disarms a chest (upstream's patch file maps neither), so those two are the
/// appraisal and discombobulation spells; picking and opening are the client's packets.
#[test]
fn ldon_a_treasure_chest_is_sensed_disarmed_picked_opened_and_looted() {
    let d = KILL;
    let mut tweaks = tables(&[d]);
    let [x, y, z] = d.dest;
    for (id, npc, at) in [
        (1_900_200, 239_195, [x + 11.0, y, z]),
        (1_900_201, 239_205, [x, y + 20.0, z]),
    ] {
        tweaks.push(format!(
            "INSERT IGNORE INTO {{p}}npc_types SELECT * FROM npc_types WHERE id = {npc}"
        ));
        tweaks.extend(placed(id, npc, d.short, 1, at));
    }
    let drops = "SELECT lootdrop_id FROM loottable_entries WHERE loottable_id = 90198";
    for (table, of) in [
        ("loottable", "id = 90198".to_string()),
        ("loottable_entries", "loottable_id = 90198".to_string()),
        ("lootdrop", format!("id IN ({drops})")),
        ("lootdrop_entries", format!("lootdrop_id IN ({drops})")),
        (
            "items",
            format!("id IN (SELECT item_id FROM lootdrop_entries WHERE lootdrop_id IN ({drops}))"),
        ),
        ("spells_new", "id IN (4252, 4264, 4450)".to_string()),
        ("ldon_trap_templates", "id = 43".to_string()),
    ] {
        tweaks.push(format!(
            "INSERT IGNORE INTO {{p}}{table} SELECT * FROM {table} WHERE {of}"
        ));
    }
    tweaks.extend(
        [
            "UPDATE {p}spells_new SET effect_base_value1 = -20 WHERE id = 4450",
            "UPDATE {p}spells_new SET resisttype = 0 WHERE id IN (4252, 4264)",
            "DELETE FROM {p}ldon_trap_entries WHERE id = 8",
            "INSERT INTO {p}ldon_trap_entries (id, trap_id) VALUES (8, 43)",
            "UPDATE {p}rule_values SET rule_value = '0' WHERE rule_name = 'Adventure:LDoNBaseTrapDifficulty'",
            "DELETE FROM {p}skill_caps WHERE skill_id = 35 AND class_id <> 9",
            "INSERT INTO {p}skill_caps (skill_id, class_id, level, cap, class_) SELECT s.skill_id, c.class_id, \
             s.level, s.cap, s.class_ FROM skill_caps s JOIN (SELECT DISTINCT class_id FROM skill_caps WHERE \
             class_id <> 9) c WHERE s.class_id = 9 AND s.skill_id = 35",
        ]
        .map(String::from),
    );
    run_ldon(tweaks, |st| async move {
        let names = ["Picklead", "Pickmate"];
        let [lead, _mate] = started(&st, KILL, names).await;
        // "<string id> <chest>" lines the zone sent
        async fn told_of(bot: &Bot, string_id: u32, chest: &str) {
            bot.wait_until(
                |m| {
                    m.formatted
                        .iter()
                        .any(|(id, args)| *id == string_id && args.iter().any(|a| a == chest))
                },
                Duration::from_secs(5),
            )
            .await
            .unwrap_or_else(|e| {
                let got = bot.with_model(|m| m.formatted.clone());
                panic!("no {string_id} of {chest}: {e} (got {got:?})")
            });
        }
        async fn at_chest(bot: &Bot, name: &str, at: [f32; 3]) -> u16 {
            let id = seen(bot, name).await;
            bot.move_to_and_wait(at[0] - 2.0, at[1], at[2], Duration::from_secs(10))
                .await
                .expect("beside it");
            bot.target_id(id);
            bot.wait_until(|m| m.target == Some(id), Duration::from_secs(5))
                .await
                .expect("targeted");
            id
        }
        async fn opens(bot: &Bot, chest: u16) {
            let mut ev = bot.events();
            bot.send_raw(ops::OP_LDoNOpen, Vec::new());
            ev.wait_for(
                |e| {
                    *e == Event::Death {
                        spawn_id: chest.into(),
                    }
                },
                Duration::from_secs(5),
            )
            .await
            .expect("the chest opens");
        }
        let [x, y, z] = KILL.dest;

        let barrel = "a rotting barrel";
        let chest = at_chest(&lead, "rotting_barrel", [x + 11.0, y, z]).await;
        lead.say("appraise");
        told_of(&lead, 7557, barrel).await;
        lead.say("discombobulate");
        told_of(&lead, 7553, barrel).await;
        lead.send_raw(ops::OP_LDoNPickLock, Vec::new());
        told_of(&lead, 7560, barrel).await;
        let exp = lead.op_count(ops::OP_ExpUpdate);
        let since = lead.op_count(ops::OP_ItemPacket);
        opens(&lead, chest).await;
        assert!(
            lead.wait_op(ops::OP_ExpUpdate, exp, Duration::from_secs(5))
                .await,
            "a chest that was trapped pays experience"
        );
        assert!(
            lead.with_model(|m| m.damage_seen.iter().all(|d| d.2 != 4450)),
            "a disarmed trap does not fire"
        );
        lead.loot_request(chest.into());
        assert!(
            lead.wait_op(ops::OP_ItemPacket, since, Duration::from_secs(5))
                .await,
            "loot in the barrel"
        );
        lead.loot_item(chest.into(), 23);
        lead.wait_until(
            |m| m.inv.values().any(|i| (41_001..41_200).contains(i)),
            Duration::from_secs(5),
        )
        .await
        .expect("an item of the Deepest Guk chests");
        lead.end_loot(chest.into());

        let moldy = "a moldy chest";
        let chest = at_chest(&lead, "moldy_chest", [x, y + 20.0, z]).await;
        lead.send_raw(ops::OP_LDoNOpen, Vec::new());
        // the trap fires, and the lock still holds
        lead.wait_until(|m| m.messages.contains(&7556), Duration::from_secs(5))
            .await
            .expect("the trap goes off");
        told_of(&lead, 7562, moldy).await;
        lead.wait_until(
            |m| m.damage_seen.iter().any(|d| d.2 == 4450),
            Duration::from_secs(5),
        )
        .await
        .expect("the trap's blow");
        lead.say("appraise");
        told_of(&lead, 7558, moldy).await;
        lead.send_raw(ops::OP_LDoNPickLock, Vec::new());
        told_of(&lead, 7560, moldy).await;
        opens(&lead, chest).await;
    });
}
