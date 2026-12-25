//! NPC AI: who aggros (radius, level, faction), who assists, who flees at low health, who goes home (DIFF_SOCIAL.md,
//! area 1). The bot stands still and the NPCs around it are looked at: whether each one hit the bot, and where it
//! stood in the end (rounded to 25 units: the stacks move NPCs on their own clocks).

use super::*;

const HOSTILE: u32 = 99_990_001;
const FRIEND: u32 = 99_990_002;
const OTHER: u32 = 99_990_003;

/// Three factions: a base of -2000 (every player is KOS to it), +2000 (every player is an ally) and a second
/// hostile one (the NPC that must not answer a call for help of the first).
fn factions() -> Vec<String> {
    let mut v = vec![];
    for (id, name, base) in [
        (HOSTILE, "SocialHostile", -2000),
        (FRIEND, "SocialFriend", 2000),
        (OTHER, "SocialOther", -2000),
    ] {
        v.push(format!("DELETE FROM faction_list WHERE id = {id}"));
        v.push(format!(
            "INSERT INTO faction_list (id, name, base) VALUES ({id}, '{name}', {base})"
        ));
        v.push(format!("DELETE FROM npc_faction WHERE id = {id}"));
        v.push(format!(
            "INSERT INTO npc_faction (id, name, primaryfaction, ignore_primary_assist) VALUES ({id}, '{name}', {id}, 0)"
        ));
    }
    v
}

/// What every AI NPC has: it walks (a run speed of 0 roots it for good), hits for 1 or 2, has the hit points of a
/// tank, and its call for help reaches `assist` units.
fn base(level: u32, faction: u32, aggro: u32, assist: u32, extra: &str) -> String {
    format!(
        "level = {level}, maxlevel = {level}, hp = 100000, runspeed = 1.25, walkspeed = 1.25, mindmg = 1, maxdmg = 2, attack_delay = 30, \
         npc_faction_id = {faction}, aggroradius = {aggro}, assistradius = {assist}{extra}"
    )
}

/// Where an NPC stood, to 50 units: the stacks move NPCs on their own clocks.
fn round25(v: f32) -> i32 {
    ((v / 50.0).round() * 50.0) as i32
}

/// The hit points of an NPC with 100000 of them, in steps of 25 %: a hit of 1 or 2 points is 99 %, and whether the bot's
/// one swing landed in the time of the scenario is a roll of each stack, so anything from 90 % up is full.
fn hp_bucket(pct: i32) -> i32 {
    if pct >= 90 { 100 } else { pct / 25 * 25 }
}

/// A note per NPC: did it hit the bot, how far from the bot and from its spawn point did it end (rounded).
fn observe(c: &mut Ctx, npcs: &[(&str, (f32, f32))], start: (f32, f32), prefix: &str) {
    let me = c.id(0);
    let (mx, my) = c.bots[0].with_model(|m| (m.me.x, m.me.y));
    for (n, off) in npcs {
        let Some(id) = c.npc_id(0, n) else {
            c.note(format!("{prefix}{n}"), "not seen");
            continue;
        };
        let hits = c.hits(0, id, me);
        let hp = c.bots[0].with_model(|m| m.spawn_by_name(n).map(|s| s.info.hp_pct));
        let (x, y) = c.npc_at(0, n).unwrap_or((0.0, 0.0));
        let home = (start.0 + off.0, start.1 + off.1);
        c.note(
            format!("{prefix}{n}"),
            format!(
                "hit the bot: {}, hit points {}%, {} from the bot, {} from its spawn point",
                hits > 0,
                hp_bucket(hp.map_or(-1, i32::from)),
                round25((x - mx).hypot(y - my)),
                round25((x - home.0).hypot(y - home.1))
            ),
        );
    }
}

type Def = (&'static str, (f32, f32), u32, u32, u32, &'static str);

fn rows(defs: &[Def], assist: u32, id0: u32) -> Vec<NpcRow> {
    defs.iter()
        .enumerate()
        .map(|(i, (name, off, level, faction, radius, extra))| {
            NpcRow::new(
                id0 + i as u32,
                name,
                *off,
                &base(*level, *faction, *radius, assist, extra),
            )
        })
        .collect()
}

fn offsets(defs: &[Def]) -> Vec<(&'static str, (f32, f32))> {
    defs.iter().map(|d| (d.0, d.1)).collect()
}

// ---- aggro ----------------------------------------------------------------------------------------------------

const AGGRO_NPCS: &[Def] = &[
    // name, offset from the bot, level, faction, aggro radius, extra
    ("Hostilein", (30.0, 0.0), 30, HOSTILE, 60, ""),
    ("Hostileout", (0.0, 90.0), 30, HOSTILE, 60, ""),
    ("Hostilegray", (-30.0, 0.0), 8, HOSTILE, 60, ""),
    ("Hostilegreen", (0.0, -30.0), 20, HOSTILE, 60, ""),
    ("Hostilered", (21.0, 21.0), 45, HOSTILE, 60, ""),
    ("Nofaction", (-21.0, 21.0), 30, 0, 60, ""),
    (
        "Alwaysaggro",
        (-21.0, -21.0),
        30,
        0,
        60,
        ", always_aggro = 1",
    ),
    ("Friendly", (21.0, -21.0), 30, FRIEND, 60, ""),
    ("Edgein", (40.0, 25.0), 30, HOSTILE, 50, ""),
    ("Edgeout", (-51.0, 20.0), 30, HOSTILE, 50, ""),
];

fn aggro_script(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        let start = c.bots[0].with_model(|m| (m.me.x, m.me.y));
        // the NPCs scan for somebody to fight on their own timers
        eq_bot::time::sleep(Duration::from_secs(25)).await;
        c.step("stand").await;
        observe(c, &offsets(AGGRO_NPCS), start, "");
        Ok(())
    })
}

#[test]
fn cpp_and_rust_agree_on_who_aggros() {
    let mut sc = Scenario::new("agr", 1, aggro_script);
    sc.setup = factions();
    sc.npcs = rows(AGGRO_NPCS, 1, 99_990_300);
    sc.ignore = AI_IGNORE;
    agree(sc);
}

/// What the combat of the NPCs sends is not compared packet by packet (the damage rolls are random): the notes say who
/// hit whom.
const AI_IGNORE: &[&str] = &[
    "OP_Damage",
    "OP_Animation",
    "OP_FormattedMessage",
    "OP_SimpleMessage",
    "OP_Action",
    "OP_Consider",
    "OP_TargetBuffs",
    "OP_TargetHoTT",
    "OP_MobHealth",
    "OP_XTargetResponse",
    "OP_SpecialMesg",
    "OP_BeginCast",
    "OP_Death",
    "OP_ChannelMessage",
    "OP_DeleteSpawn",
    "OP_MoveDoor",
    // the GM window a target opens (it reads the hit points of that moment)
    "OP_OnLevelMessage",
    // what a fight does to the bot: stuns of an NPC's bash, the aggro meter, the state flags of who fights
    "OP_Stun",
    "OP_AggroMeterTargetInfo",
    "OP_AggroMeterUpdate",
    "OP_PlayerStateAdd",
    "OP_PlayerStateRemove",
];

// ---- assist ---------------------------------------------------------------------------------------------------

const ASSIST_NPCS: &[Def] = &[
    // the NPC the bot hits, 30 units east
    ("Victim", (30.0, 0.0), 30, FRIEND, 1, ", assistradius = 80"),
    (
        "Samefaction",
        (30.0, 40.0),
        30,
        FRIEND,
        1,
        ", assistradius = 80",
    ),
    (
        "Samefarout",
        (30.0, 200.0),
        30,
        FRIEND,
        1,
        ", assistradius = 80",
    ),
    (
        "Otherfaction",
        (30.0, -40.0),
        30,
        OTHER,
        1,
        ", assistradius = 80",
    ),
    ("Nofaction", (80.0, 0.0), 30, 0, 1, ", assistradius = 80"),
    (
        "Samehighlvl",
        (80.0, 40.0),
        60,
        FRIEND,
        1,
        ", assistradius = 80",
    ),
    (
        "Samegray",
        (80.0, -40.0),
        5,
        FRIEND,
        1,
        ", assistradius = 80",
    ),
    (
        "Samenoassist",
        (-30.0, 0.0),
        30,
        FRIEND,
        1,
        ", assistradius = 80, special_abilities = '35,1'",
    ),
];

fn assist_script(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        let start = c.bots[0].with_model(|m| (m.me.x, m.me.y));
        eq_bot::time::sleep(Duration::from_secs(8)).await;
        c.step("quiet").await;
        observe(c, &offsets(ASSIST_NPCS), start, "before ");
        let id = c.npc_id(0, "Victim").ok_or("no victim")?;
        // melee range: the bot walks up to the victim (30 units east of where it stood)
        let z = c.bots[0].with_model(|m| m.me.z);
        c.bots[0]
            .move_to_and_wait(start.0 + 26.0, start.1, z, Duration::from_secs(20))
            .await
            .map_err(|e| format!("walk to the victim: {e}"))?;
        c.bots[0].target_id(id);
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        c.bots[0].auto_attack(true);
        eq_bot::time::sleep(Duration::from_secs(3)).await;
        c.bots[0].auto_attack(false);
        eq_bot::time::sleep(Duration::from_secs(15)).await;
        c.step("pulled").await;
        observe(c, &offsets(ASSIST_NPCS), start, "after ");
        Ok(())
    })
}

#[test]
fn cpp_and_rust_agree_on_social_aggro() {
    let mut sc = Scenario::new("ast", 1, assist_script);
    sc.setup = factions();
    sc.npcs = rows(ASSIST_NPCS, 1, 99_990_400);
    sc.ignore = AI_IGNORE;
    agree(sc);
}

// ---- flee ------------------------------------------------------------------------------------------------------

// a fleeing NPC must be alone (`Combat:FleeIfNotAlone`, `EntityList::FleeAllyCount` counts NPCs of its faction or
// race near it): each of these has a race of its own and no faction
const FLEE_NPCS: &[Def] = &[
    (
        "Fleedefault",
        (30.0, 0.0),
        30,
        0,
        1,
        ", hp = 1000, race = 2",
    ),
    (
        "Fleepercent",
        (-30.0, 0.0),
        30,
        0,
        1,
        ", hp = 1000, race = 3, special_abilities = '37,1,50'",
    ),
    (
        "Alwaysflee",
        (0.0, 30.0),
        30,
        0,
        1,
        ", hp = 1000, race = 4, special_abilities = '36,1'",
    ),
    (
        "Noflee",
        (0.0, -30.0),
        30,
        0,
        1,
        ", hp = 1000, race = 5, special_abilities = '21,1'",
    ),
];

fn flee_script(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        let start = c.bots[0].with_model(|m| (m.me.x, m.me.y));
        let z = c.bots[0].with_model(|m| m.me.z);
        for (name, off, ..) in FLEE_NPCS {
            let id = c.npc_id(0, name).ok_or("an NPC did not spawn")?;
            c.bots[0]
                .move_to_and_wait(
                    start.0 + off.0 + 3.0,
                    start.1 + off.1,
                    z,
                    Duration::from_secs(20),
                )
                .await
                .map_err(|e| format!("walk to {name}: {e}"))?;
            c.bots[0].target_id(id);
            eq_bot::time::sleep(Duration::from_millis(500)).await;
            // hate first (#damage adds none the NPC would answer), then the hit points down by the GM command
            c.bots[0].auto_attack(true);
            eq_bot::time::sleep(Duration::from_millis(1500)).await;
            c.bots[0].auto_attack(false);
            c.bots[0].say("#damage 600");
            eq_bot::time::sleep(Duration::from_secs(8)).await;
            observe(c, &[(name, *off)], start, "at 40% ");
            // Not to 250 of 1000: that is the edge of a 25 % step of `hp_bucket`, so whether the bot's one swing had
            // landed (it only faces Fleepercent) decided the note, on either stack. Below `Combat:FleeHPRatio` (25)
            // only the two that do not flee there: Fleepercent (its ratio is the ability's level, 1 %,
            // fearpath.cpp:29) and Noflee. The others would, and the C++ zone crashes then without a map of the zone
            // (`Mob::CalculateNewFearpoint` calls `zonemap->FindCeiling`, fearpath.cpp:370)
            let (damage, label) = match *name {
                "Fleepercent" | "Noflee" => ("#damage 200", "at 20% "),
                _ => ("#damage 100", "at 30% "),
            };
            c.bots[0].say(damage);
            eq_bot::time::sleep(Duration::from_secs(8)).await;
            observe(c, &[(name, *off)], start, label);
            c.step(&format!("fought {name}")).await;
        }
        Ok(())
    })
}

#[test]
fn cpp_and_rust_agree_on_fleeing() {
    let mut sc = Scenario::new("fle", 1, flee_script);
    sc.status = 250;
    sc.setup = factions();
    sc.npcs = rows(FLEE_NPCS, 1, 99_990_500);
    sc.ignore = AI_IGNORE;
    agree(sc);
}

// ---- leash and tether ------------------------------------------------------------------------------------------

const LEASH_NPCS: &[Def] = &[
    ("Leashplain", (0.0, 30.0), 30, HOSTILE, 60, ""),
    (
        "Leashed",
        (0.0, -30.0),
        30,
        HOSTILE,
        60,
        ", special_abilities = '32,1,100'",
    ),
    (
        "Tethered",
        (-30.0, 0.0),
        30,
        HOSTILE,
        60,
        ", special_abilities = '33,1,100'",
    ),
];

fn tethered_spawn(start: (f32, f32)) -> (f32, f32) {
    let (_, off, ..) = LEASH_NPCS[2];
    (start.0 + off.0, start.1 + off.1)
}

/// The tethered NPC never comes to rest: it runs after the bot and is put back past 100 units, over and over, and
/// its client sees it wherever the last update caught it. It is looked at when the GM move has just brought it home.
async fn tethered_home(c: &Ctx, start: (f32, f32)) {
    let (hx, hy) = tethered_spawn(start);
    let _ = c.bots[0]
        .wait_until(
            |m| {
                m.spawn_by_name(LEASH_NPCS[2].0)
                    .is_some_and(|s| (s.info.x - hx).hypot(s.info.y - hy) < 5.0)
            },
            Duration::from_secs(20),
        )
        .await;
}

fn leash_script(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        let start = c.bots[0].with_model(|m| (m.me.x, m.me.y));
        let z = c.bots[0].with_model(|m| m.me.z);
        // they aggro the bot where it stands; then it walks away, far past the leash
        eq_bot::time::sleep(Duration::from_secs(12)).await;
        c.step("pulled").await;
        for step in 1..=6 {
            c.bots[0]
                .move_to_and_wait(
                    start.0 + 60.0 * step as f32,
                    start.1,
                    z,
                    Duration::from_secs(20),
                )
                .await
                .map_err(|e| format!("walk away: {e}"))?;
        }
        eq_bot::time::sleep(Duration::from_secs(25)).await;
        c.step("far away").await;
        tethered_home(c, start).await;
        observe(c, &offsets(LEASH_NPCS), start, "far ");
        // and it stands there long enough for the leashed ones to be home again
        eq_bot::time::sleep(Duration::from_secs(25)).await;
        c.step("later").await;
        tethered_home(c, start).await;
        observe(c, &offsets(LEASH_NPCS), start, "later ");
        // and it keeps running out: the client sees it away from home again
        let (hx, hy) = tethered_spawn(start);
        let out = c.bots[0]
            .wait_until(
                |m| {
                    m.spawn_by_name(LEASH_NPCS[2].0)
                        .is_some_and(|s| (s.info.x - hx).hypot(s.info.y - hy) > 10.0)
                },
                Duration::from_secs(30),
            )
            .await;
        c.note("Tethered runs out again", out.is_ok().to_string());
        Ok(())
    })
}

#[test]
fn cpp_and_rust_agree_on_leash_and_tether() {
    let mut sc = Scenario::new("lsh", 1, leash_script);
    sc.setup = factions();
    sc.npcs = rows(LEASH_NPCS, 1, 99_990_600);
    sc.ignore = AI_IGNORE;
    agree(sc);
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_scratch_of_the_npc_is_full_health_and_a_real_loss_is_not() {
        assert_eq!(super::hp_bucket(100), 100);
        assert_eq!(super::hp_bucket(99), 100);
        assert_eq!(super::hp_bucket(90), 100);
        assert_eq!(super::hp_bucket(80), 75);
        assert_eq!(super::hp_bucket(0), 0);
        assert_eq!(super::hp_bucket(-1), 0);
    }
}
