//! NPC AI with a fake RoF2 client in North Qeynos (qeynos2, its real map and navmesh): a KOS NPC
//! aggros a client and paths around an obstacle to reach it, a friend of the same faction
//! assists (another faction does not), a low-HP NPC flees, and a kill changes the faction and
//! /consider reflects it. Scratch tables only (`zz_<pid>_`), loopback only.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use eq_map::{
    Vec3,
    map::{Map, check_los_fn},
    pathfinder::{PATHING_NOT_DISABLED, PATHING_ZONE_LINE, Pathfinder, PathfinderOptions},
};
use eq_rof2::ops;
use mysql_async::prelude::Queryable;
use tokio::net::{TcpListener, UdpSocket};

use crate::db::Db;
use crate::itest::{BOOT_TABLES, FakeWorld, Scratch, db_pool, server, with_scratch_at};
use crate::itest_client::FakeClient;
use crate::pod;
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::{
    PlayerPositionUpdateClient_Struct, PlayerPositionUpdateServer_Struct, ServerConnectInfo,
    ServerZoneIncomingClient_Struct,
};

const ZONE_ID: u32 = 2;
const ZONE_NAME: &str = "qeynos2";

// ---- geometry from the zone's own map and navmesh ----------------------------------------------

fn dist2(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn v(p: [f32; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn arr(p: Vec3) -> [f32; 3] {
    [p.x, p.y, p.z]
}

/// Distance of `p` from the line through `a` and `c` (x/y).
fn off_line(a: [f32; 3], c: [f32; 3], p: [f32; 3]) -> f32 {
    let (dx, dy) = (c[0] - a[0], c[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / len
}

struct Geo {
    map: Map,
    nav: Box<dyn Pathfinder>,
    /// walkable points on the navmesh around the zone's safe point
    points: Vec<[f32; 3]>,
}

impl Geo {
    /// The zone's own map and navmesh, and walkable points around its safe point (read from the
    /// real zone table, read only). None when the database is not configured or the map file is not there.
    async fn load() -> Option<Geo> {
        if !crate::itest::has_map(ZONE_NAME) {
            return None;
        }
        let pool = db_pool().await?;
        let safe: Option<(f32, f32, f32)> = pool
            .get_conn()
            .await
            .unwrap()
            .query_first(format!(
                "SELECT safe_x, safe_y, safe_z FROM zone WHERE zoneidnumber = {ZONE_ID} LIMIT 1"
            ))
            .await
            .unwrap();
        pool.disconnect().await.ok();
        let safe = safe?;
        let dir = std::env::var("EQEMU_SERVER_DIR").unwrap();
        let maps = Path::new(&dir).join("maps");
        let map = Map::load_map_file(&maps, ZONE_NAME).expect("qeynos2 map");
        let mut nav = eq_map::pathfinder::load(Path::new(&dir), ZONE_NAME);
        let mut state = 0x2545_f491u32;
        let mut frand = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1u32 << 24) as f32
        };
        let flags = PATHING_NOT_DISABLED ^ PATHING_ZONE_LINE;
        let mut points = vec![];
        for _ in 0..120 {
            let p = nav.get_random_location(&Vec3::new(safe.0, safe.1, safe.2), flags, &mut frand);
            if p.x != 0.0 || p.y != 0.0 || p.z != 0.0 {
                points.push(arr(p));
            }
        }
        assert!(points.len() > 20, "no navmesh points near the safe point");
        Some(Geo { map, nav, points })
    }

    fn los(&self, a: [f32; 3], b: [f32; 3]) -> bool {
        check_los_fn(&self.map, v(a), 6.0, v(b), 6.0)
    }

    fn route(&mut self, a: [f32; 3], b: [f32; 3]) -> Vec<[f32; 3]> {
        let opts = PathfinderOptions {
            smooth_path: true,
            step_size: 10.0,
            flags: PATHING_NOT_DISABLED ^ PATHING_ZONE_LINE,
            ..PathfinderOptions::default()
        };
        let (mut partial, mut stuck) = (false, false);
        let r = self
            .nav
            .find_path(&v(a), &v(b), &mut partial, &mut stuck, &opts);
        if partial || stuck {
            return vec![];
        }
        r.iter().map(|n| arr(n.pos)).collect()
    }

    /// (npc at `a`, client start `b` in sight of `a`, client destination `c` behind an obstacle):
    /// the route from a to c bends at least 8 units away from the straight line.
    fn detour(&mut self) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let pts = self.points.clone();
        for &a in &pts {
            for &c in &pts {
                let d = dist2(a, c);
                if !(40.0..200.0).contains(&d) || self.los(a, c) || (a[2] - c[2]).abs() > 15.0 {
                    continue;
                }
                let route = self.route(a, c);
                if route.len() < 3 {
                    continue;
                }
                let bend = route.iter().map(|&p| off_line(a, c, p)).fold(0.0, f32::max);
                let length: f32 = route.windows(2).map(|w| dist2(w[0], w[1])).sum();
                if bend < 8.0 || length > d * 3.0 {
                    continue;
                }
                // the client starts on the route within sight of the NPC
                if let Some(&b) = route
                    .iter()
                    .skip(1)
                    .find(|&&p| dist2(a, p) > 12.0 && dist2(a, p) < 60.0 && self.los(a, p))
                {
                    return (a, b, c);
                }
            }
        }
        panic!("no obstacle between two walkable points of qeynos2");
    }

    /// Points in sight of each other: `n` points within `radius` of the first.
    fn cluster(&mut self, n: usize, radius: f32) -> Vec<[f32; 3]> {
        let pts = self.points.clone();
        for &a in &pts {
            let mut out = vec![a];
            for &p in &pts {
                if out.len() < n
                    && dist2(a, p) > 8.0
                    && dist2(a, p) < radius
                    && (a[2] - p[2]).abs() < 4.0
                    && out
                        .iter()
                        .all(|&q| dist2(q, p) > 8.0 && self.los(q, p) && self.los(p, q))
                {
                    out.push(p);
                }
            }
            if out.len() == n {
                return out;
            }
        }
        panic!("no cluster of {n} visible points in qeynos2");
    }
}

// ---- the scenario -----------------------------------------------------------------------------

#[derive(Clone)]
struct NpcSpec {
    id: u32,
    name: &'static str,
    hp: u32,
    npc_faction: i32,
    special: &'static str,
    aggro: u32,
    assist: u32,
    pos: [f32; 3],
}

impl NpcSpec {
    fn new(id: u32, name: &'static str, pos: [f32; 3]) -> NpcSpec {
        NpcSpec {
            id,
            name,
            hp: 5000,
            npc_faction: 0,
            special: "",
            aggro: 1,
            assist: 1,
            pos,
        }
    }
}

#[derive(Default)]
struct Setup {
    npcs: Vec<NpcSpec>,
    /// faction_list: id, name, base
    factions: Vec<(i32, &'static str, i32)>,
    /// npc_faction: id, primaryfaction
    npc_factions: Vec<(i32, i32)>,
    /// npc_faction_entries: npc_faction_id, faction_id, value
    entries: Vec<(i32, i32, i32)>,
    client: [f32; 3],
    /// load the zone map and navmesh (off: no line of sight or pathing, like the combat tests)
    use_map: bool,
}

struct Session {
    db: Db,
    client: FakeClient,
    me: u16,
    char_id: u32,
    ids: HashMap<String, u16>,
    task: tokio::task::JoinHandle<i32>,
    home: [f32; 3],
}

fn client_update(id: u16, p: [f32; 3]) -> Vec<u8> {
    let mut u: PlayerPositionUpdateClient_Struct = pod::zeroed();
    u.spawn_id = id;
    u.x_pos = p[0];
    u.y_pos = p[1];
    u.z_pos = p[2];
    pod::to_vec(&u)
}

/// The spawn id of a RoF2 spawn packet (name, NUL, spawn id).
fn rof2_spawn(b: &[u8]) -> Option<(String, u16)> {
    let n = b.iter().position(|&c| c == 0)?;
    let id = b.get(n + 1..n + 5)?;
    Some((
        String::from_utf8_lossy(&b[..n]).into_owned(),
        u16::from_le_bytes([id[0], id[1]]),
    ))
}

impl Session {
    /// Collect for `ms`, returning the NPC position updates (id, x, y) and every other packet.
    async fn listen(&mut self, ms: u64) -> (Vec<(u16, [f32; 2])>, Vec<(eq_rof2::EmuOp, Vec<u8>)>) {
        self.client.pump(ms).await;
        let mut moves = vec![];
        let mut rest = vec![];
        for (op, b) in std::mem::take(&mut self.client.got) {
            if op == ops::OP_ClientUpdate {
                if let Some(u) = pod::read::<PlayerPositionUpdateServer_Struct>(&b) {
                    moves.push((u.spawn_id, [u.x_pos() as f32 / 8.0, u.y_pos() as f32 / 8.0]));
                }
            } else {
                rest.push((op, b));
            }
        }
        (moves, rest)
    }

    /// Hits an NPC (by name) landed on the client: damage packets from `npc` to the client.
    fn hits_on_client(&self, rest: &[(eq_rof2::EmuOp, Vec<u8>)], npc: u16) -> usize {
        rest.iter()
            .filter(|(op, b)| {
                *op == ops::OP_Damage && {
                    let h = eq_rof2::pod::read::<eq_rof2::structs::rof2::CombatDamage_Struct>(b);
                    h.is_ok_and(|h| h.source == npc && h.target == self.me && h.damage > 0)
                }
            })
            .count()
    }

    async fn shutdown(self) {
        self.task.abort();
        let _ = self.task.await;
    }
}

async fn scenario<F, Fut>(setup: Setup, body: F)
where
    F: FnOnce(Session) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool.get_conn().await.unwrap().query_first(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
    ).await.unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping NPC AI integration");
        return;
    };
    let id_filter = format!("id = {id}");
    let char_filter = format!("char_id = {id}");
    let acct_filter = format!("id = {account}");
    let mut tables = BOOT_TABLES.to_vec();
    tables.extend([
        ("character_data", id_filter.as_str()),
        ("account", acct_filter.as_str()),
        ("guild_members", char_filter.as_str()),
        ("character_bind", id_filter.as_str()),
        ("base_data", "level = 1 AND class = 1"),
        ("npc_faction", ""),
        ("npc_faction_entries", ""),
        ("faction_list", ""),
        ("faction_list_mod", ""),
        ("faction_base_data", ""),
        ("faction_association", ""),
        ("faction_values", ""),
        ("skill_caps", ""),
        ("character_currency", ""),
        ("character_skills", ""),
        ("character_spells", ""),
        ("character_memmed_spells", ""),
        ("character_languages", ""),
        ("character_material", ""),
        ("character_bandolier", ""),
        ("character_potionbelt", ""),
        ("character_leadership_abilities", ""),
        ("zone_flags", ""),
        ("data_buckets", ""),
        ("trader", ""),
        ("spells_new", ""),
        ("inventory", ""),
        ("sharedbank", ""),
        ("items", ""),
        ("character_item_recast", ""),
        ("character_evolving_items", ""),
        ("inventory_snapshots", ""),
    ]);
    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        seed(&db, id, &setup).await;
        let session = start(db, id, name, account, &setup).await;
        body(session).await;
    })
    .await;
}

async fn seed(db: &Db, id: u32, s: &Setup) {
    let mut conn = db.conn().await.unwrap();
    let (character, zone, spawn, group, entry, npc) = (
        db.t("character_data"),
        db.t("zone"),
        db.t("spawn2"),
        db.t("spawngroup"),
        db.t("spawnentry"),
        db.t("npc_types"),
    );
    let (skills, rules) = (db.t("character_skills"), db.t("rule_values"));
    let [x, y, z] = s.client;
    let mut statements = vec![
        format!(
            "UPDATE {zone} SET cancombat = 1, ruleset = 0, zone_exp_multiplier = 1 WHERE zoneidnumber = {ZONE_ID}"
        ),
        format!(
            "UPDATE {character} SET level = 1, class = 1, race = 1, gm = 0, exp = 100, e_percent_to_aa = 0, exp_enabled = 1, cur_hp = 200, zone_id = {ZONE_ID}, x = {x}, y = {y}, z = {z}, heading = 0 WHERE id = {id}"
        ),
        format!(
            "UPDATE {rules} SET rule_value = '100' WHERE rule_name = 'Aggro:ClientAggroCheckIdleInterval'"
        ),
        format!(
            "INSERT INTO {skills} (id, skill_id, value) VALUES ({id}, {}, 100), ({id}, {}, 45)",
            eq_formulas::mob::skill::OFFENSE,
            eq_formulas::mob::skill::HAND_TO_HAND
        ),
    ];
    for (fid, name, base) in &s.factions {
        statements.push(format!(
            "INSERT INTO {} (id, name, base) VALUES ({fid}, '{name}', {base})",
            db.t("faction_list")
        ));
    }
    for (nid, primary) in &s.npc_factions {
        statements.push(format!(
            "INSERT INTO {} (id, name, primaryfaction) VALUES ({nid}, 'zz test', {primary})",
            db.t("npc_faction")
        ));
    }
    for (nid, fid, value) in &s.entries {
        statements.push(format!(
            "INSERT INTO {} (npc_faction_id, faction_id, value, npc_value, temp) VALUES ({nid}, {fid}, {value}, 0, 0)",
            db.t("npc_faction_entries")
        ));
    }
    for n in &s.npcs {
        let [nx, ny, nz] = n.pos;
        statements.push(format!(
            "INSERT INTO {npc} (id, name, level, race, class, hp, mindmg, maxdmg, attack_delay, Accuracy, AGI, npc_faction_id, bodytype, spawn_limit, aggroradius, assistradius, special_abilities, runspeed) VALUES ({}, '{}', 1, 1, 1, {}, 1, 2, 8, 10000, 1, {}, 1, 1, {}, {}, '{}', 1.25)",
            n.id, n.name, n.hp, n.npc_faction, n.aggro, n.assist, n.special
        ));
        statements.push(format!(
            "INSERT INTO {group} (id, name) VALUES ({}, 'ai test {}')",
            n.id, n.id
        ));
        statements.push(format!(
            "INSERT INTO {entry} (spawngroupID, npcID, chance) VALUES ({}, {}, 100)",
            n.id, n.id
        ));
        statements.push(format!(
            "INSERT INTO {spawn} (id, spawngroupID, zone, x, y, z, heading, respawntime, variance) VALUES ({}, {}, '{ZONE_NAME}', {nx}, {ny}, {nz}, 128, 600, 0)",
            n.id, n.id
        ));
    }
    for statement in statements {
        conn.query_drop(statement).await.unwrap();
    }
}

async fn start(db: Db, id: u32, name: String, account: u32, s: &Setup) -> Session {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    if s.use_map {
        zone.cfg.dir = std::path::PathBuf::from(std::env::var("EQEMU_SERVER_DIR").unwrap());
        zone.cfg.map_dir = "maps".into();
    }
    assert!(zone.startup().await);
    zone.rules.set("Combat:UseRevampHandToHand", "false");
    zone.rules.set("Logging:PlayerEventsQSProcess", "false");
    let task = tokio::spawn(serve(zone, rx, ".".into(), 0));
    let mut world = FakeWorld::accept(&listener).await;
    world.frame().await;
    world.expect_any(OP_LS_ZONE_BOOT).await;
    let port = UdpSocket::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut connect: ServerConnectInfo = pod::zeroed();
    connect.port = port;
    world.send(OP_SET_CONNECT_INFO, pod::bytes(&connect)).await;
    let mut incoming: ServerZoneIncomingClient_Struct = pod::zeroed();
    incoming.zoneid = ZONE_ID;
    incoming.accid = account;
    incoming.charid = id;
    incoming.lsid = 1000;
    incoming.wid = 50;
    pod::strn0cpy(&mut incoming.charname, name.as_bytes());
    pod::strn0cpy(&mut incoming.lskey, b"lskey");
    world.send(OP_ZONE_INC_CLIENT, pod::bytes(&incoming)).await;
    loop {
        let (op, body) = world.msg().await;
        if op == OP_SET_ZONE && body[2] != 0 {
            break;
        }
    }
    // the world connection stays open for the life of the zone task
    Box::leak(Box::new(world));
    let mut client = FakeClient::connect(port).await;
    client.zone_entry(name.as_bytes());
    let (_, self_spawn) = client.wait_for(ops::OP_ZoneEntry).await;
    let me = rof2_spawn(&self_spawn).unwrap().1;
    let mut ids = HashMap::new();
    // the NPCs near the client come with the zone spawns, the rest as new spawns
    let t0 = eq_clock::real::now();
    while ids.len() < s.npcs.len() {
        assert!(
            t0.elapsed() < Duration::from_secs(15),
            "NPC spawns: {ids:?}"
        );
        let (_, sp) = client.wait_for(ops::OP_ZoneEntry).await;
        if let Some((n, i)) = rof2_spawn(&sp) {
            ids.insert(
                n.trim_end_matches(|c: char| c.is_ascii_digit()).to_string(),
                i,
            );
        }
    }
    client.wait_for(ops::OP_NewZone).await;
    client.send(ops::OP_ReqClientSpawn, &[]);
    client.wait_for(ops::OP_WorldObjectsSent).await;
    client.send(ops::OP_WorldObjectsSent, &[]);
    client.wait_for(ops::OP_SpawnAppearance).await;
    client.send(ops::OP_ClientReady, &[]);
    Session {
        db,
        client,
        me,
        char_id: id,
        home: s.client,
        ids,
        task,
    }
}

// ---- tests ----------------------------------------------------------------------------------

fn lift(p: [f32; 3]) -> [f32; 3] {
    [p[0], p[1], p[2] + 1.0]
}

/// Start auto-attack on `npc`.
fn attack(s: &mut Session, npc: u16) {
    s.client
        .send(ops::OP_ClientUpdate, &client_update(s.me, s.home));
    s.client
        .send(ops::OP_TargetMouse, &u32::from(npc).to_le_bytes());
    s.client.send(ops::OP_AutoAttack, &[1, 0, 0, 0]);
}

/// A KOS NPC (faction base -1500) sees a client inside its aggro radius and runs at it; when the
/// client steps behind an obstacle it follows the navmesh route around it, not a straight line.
#[tokio::test]
async fn kos_npc_aggros_a_client_and_paths_around_an_obstacle() {
    let Some(mut geo) = Geo::load().await else {
        return;
    };
    let (a, b, c) = geo.detour();
    let mut n = NpcSpec::new(1, "AI_Kos", a);
    n.npc_faction = 99001;
    n.aggro = 120;
    let setup = Setup {
        npcs: vec![n],
        factions: vec![(99001, "ZZ KOS", -1500)],
        npc_factions: vec![(99001, 99001)],
        client: lift(b),
        use_map: true,
        ..Setup::default()
    };
    scenario(setup, move |mut s| async move {
        let npc = s.ids["AI_Kos"];
        // aggro: the NPC leaves its spawn point towards the client
        let t0 = eq_clock::real::now();
        loop {
            assert!(
                t0.elapsed() < Duration::from_secs(90),
                "the KOS NPC never moved (no aggro)"
            );
            let (moves, _) = s.listen(100).await;
            if moves
                .iter()
                .any(|(id, p)| *id == npc && dist2([p[0], p[1], 0.0], [a[0], a[1], 0.0]) > 1.0)
            {
                break;
            }
        }
        // the client steps behind the obstacle and the NPC walks the route
        let mut max_bend = 0.0f32;
        let mut arrived = false;
        let t0 = eq_clock::real::now();
        while t0.elapsed() < Duration::from_secs(45) && !arrived {
            s.client
                .send(ops::OP_ClientUpdate, &client_update(s.me, lift(c)));
            let (moves, _) = s.listen(100).await;
            for (id, p) in moves {
                if id == npc {
                    let here = [p[0], p[1], 0.0];
                    max_bend = max_bend.max(off_line(a, c, here));
                    arrived |= dist2(here, c) < 20.0;
                }
            }
        }
        assert!(arrived, "the NPC did not reach the client at {c:?}");
        assert!(
            max_bend >= 4.0,
            "the NPC went straight through the obstacle (at most {max_bend} off the straight line)"
        );
        s.shutdown().await;
    })
    .await;
}

/// The client hits an NPC; a friend of the same faction within its assist radius joins in, an NPC
/// of another faction does not.
#[tokio::test]
async fn same_faction_friend_assists_and_a_stranger_does_not() {
    let Some(mut geo) = Geo::load().await else {
        return;
    };
    let p = geo.cluster(3, 40.0);
    let mut victim = NpcSpec::new(1, "AI_Victim", p[0]);
    victim.npc_faction = 99002;
    let mut friend = NpcSpec::new(2, "AI_Friend", p[1]);
    friend.npc_faction = 99002;
    friend.assist = 100;
    let mut stranger = NpcSpec::new(3, "AI_Stranger", p[2]);
    stranger.npc_faction = 99003;
    stranger.assist = 100;
    let setup = Setup {
        npcs: vec![victim, friend, stranger],
        factions: vec![(99002, "ZZ Allies", 0), (99003, "ZZ Others", 0)],
        npc_factions: vec![(99002, 99002), (99003, 99003)],
        client: lift([p[0][0], p[0][1] - 3.0, p[0][2]]),
        ..Setup::default()
    };
    scenario(setup, move |mut s| async move {
        let (victim, friend, stranger) =
            (s.ids["AI_Victim"], s.ids["AI_Friend"], s.ids["AI_Stranger"]);
        attack(&mut s, victim);
        let (mut friend_hits, mut stranger_hits) = (0, 0);
        let mut first = None;
        let t0 = eq_clock::real::now();
        while t0.elapsed() < Duration::from_secs(40)
            && first.is_none_or(|t: Instant| t.elapsed() < Duration::from_secs(8))
        {
            let (_, rest) = s.listen(100).await;
            friend_hits += s.hits_on_client(&rest, friend);
            stranger_hits += s.hits_on_client(&rest, stranger);
            if friend_hits > 0 && first.is_none() {
                first = Some(eq_clock::real::now());
            }
        }
        assert!(friend_hits > 0, "the friend never assisted");
        assert_eq!(stranger_hits, 0, "an NPC of another faction assisted");
        s.shutdown().await;
    })
    .await;
}

/// An NPC with the flee ability (always, below 100%) runs from the client after the first hit.
#[tokio::test]
async fn damaged_npc_flees_from_its_attacker() {
    let Some(mut geo) = Geo::load().await else {
        return;
    };
    let p = geo.cluster(1, 40.0);
    let mut n = NpcSpec::new(1, "AI_Coward", p[0]);
    // AlwaysFlee, FleePercent 100: flees as soon as it is hurt
    n.special = "36,1^37,100";
    let client = lift([p[0][0], p[0][1] - 3.0, p[0][2]]);
    let setup = Setup {
        npcs: vec![n],
        client,
        ..Setup::default()
    };
    scenario(setup, move |mut s| async move {
        let npc = s.ids["AI_Coward"];
        attack(&mut s, npc);
        let mut farthest = 0.0f32;
        let t0 = eq_clock::real::now();
        while t0.elapsed() < Duration::from_secs(30) && farthest < 30.0 {
            let (moves, _) = s.listen(100).await;
            for (id, pos) in moves {
                if id == npc {
                    farthest =
                        farthest.max(dist2([pos[0], pos[1], 0.0], [client[0], client[1], 0.0]));
                }
            }
        }
        assert!(
            farthest >= 30.0,
            "the NPC stayed within {farthest} of the client"
        );
        s.shutdown().await;
    })
    .await;
}

/// The leash ability: dragged more than 40 units from its spawn point the NPC is put back there.
#[tokio::test]
async fn leashed_npc_snaps_back_to_its_spawn_point() {
    let Some(mut geo) = Geo::load().await else {
        return;
    };
    let p = geo.cluster(2, 40.0);
    // a destination well beyond the leash range, still on the navmesh
    let far = *geo
        .points
        .iter()
        .find(|&&q| dist2(p[0], q) > 90.0 && (q[2] - p[0][2]).abs() < 15.0)
        .expect("a far point");
    let mut n = NpcSpec::new(1, "AI_Leashed", p[0]);
    n.npc_faction = 99001;
    n.aggro = 60;
    n.special = "32,1,40";
    let setup = Setup {
        npcs: vec![n],
        factions: vec![(99001, "ZZ KOS", -1500)],
        npc_factions: vec![(99001, 99001)],
        client: lift(p[1]),
        ..Setup::default()
    };
    let spawn = p[0];
    scenario(setup, move |mut s| async move {
        let npc = s.ids["AI_Leashed"];
        let t0 = eq_clock::real::now();
        let mut left = false;
        let mut maxd = 0.0f32;
        let mut cur = s.home;
        loop {
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "the NPC was never leashed (left={left} maxd={maxd})"
            );
            if t0.elapsed() >= Duration::from_secs(3) {
                // walk away from the spawn point at a believable pace
                let (dx, dy) = (far[0] - cur[0], far[1] - cur[1]);
                let len = (dx * dx + dy * dy).sqrt().max(1.0);
                let step = 3.0f32.min(len);
                cur = [cur[0] + dx / len * step, cur[1] + dy / len * step, cur[2]];
            }
            let at = cur;
            s.client
                .send(ops::OP_ClientUpdate, &client_update(s.me, at));
            let (moves, _) = s.listen(100).await;
            for (id, pos) in moves {
                if id != npc {
                    continue;
                }
                let d = dist2([pos[0], pos[1], 0.0], [spawn[0], spawn[1], 0.0]);
                left |= d > 25.0;
                maxd = maxd.max(d);
                if left && d < 3.0 {
                    s.shutdown().await;
                    return;
                }
            }
        }
    })
    .await;
}

/// Killing an NPC of a faction costs the killer faction (message and `faction_values` row), and
/// /consider on another NPC of that faction answers with the new standing.
#[tokio::test]
async fn kill_changes_faction_and_consider_reflects_it() {
    let Some(mut geo) = Geo::load().await else {
        return;
    };
    let p = geo.cluster(1, 40.0);
    let far = *geo
        .points
        .iter()
        .find(|&&q| dist2(p[0], q) > 60.0)
        .expect("a far point");
    let mut victim = NpcSpec::new(1, "AI_Hated", p[0]);
    victim.hp = 1;
    victim.npc_faction = 99004;
    let mut bystander = NpcSpec::new(2, "AI_Bystander", far);
    bystander.npc_faction = 99004;
    let setup = Setup {
        npcs: vec![victim, bystander],
        factions: vec![(99004, "ZZ Faction", 0)],
        npc_factions: vec![(99004, 99004)],
        // killing a member costs 1000
        entries: vec![(99004, 99004, -1000)],
        client: lift([p[0][0], p[0][1] - 3.0, p[0][2]]),
        ..Setup::default()
    };
    scenario(setup, move |mut s| async move {
        let (victim, bystander) = (s.ids["AI_Hated"], s.ids["AI_Bystander"]);
        let consider = |s: &mut Session, target: u16| {
            let mut b = vec![0u8; 20];
            b[..4].copy_from_slice(&u32::from(s.me).to_le_bytes());
            b[4..8].copy_from_slice(&u32::from(target).to_le_bytes());
            s.client.send(ops::OP_Consider, &b);
        };
        // before: indifferent (5), a white con (10) for a level 1 NPC and a level 1 client
        consider(&mut s, bystander);
        let (_, reply) = s.client.wait_for(ops::OP_Consider).await;
        let faction = |b: &[u8]| u32::from_le_bytes(b[8..12].try_into().unwrap());
        let level = |b: &[u8]| u32::from_le_bytes(b[12..16].try_into().unwrap());
        assert_eq!((faction(&reply), level(&reply)), (5, 10));
        // kill the member
        attack(&mut s, victim);
        let mut worse = false;
        let mut dead = false;
        let t0 = eq_clock::real::now();
        while t0.elapsed() < Duration::from_secs(90) && !(worse && dead) {
            let (_, rest) = s.listen(100).await;
            for (op, b) in rest {
                if op == ops::OP_Death {
                    dead = true;
                }
                // "Your faction standing with ZZ Faction has been adjusted by -1000." (live text) or
                // FACTION_WORSE (470) with the faction name
                let text = String::from_utf8_lossy(&b);
                if (op == ops::OP_SpecialMesg && text.contains("standing with ZZ Faction"))
                    || (op == ops::OP_FormattedMessage
                        && u32::from_le_bytes(b[4..8].try_into().unwrap()) == 470
                        && text.contains("ZZ Faction"))
                {
                    worse = true;
                }
            }
        }
        assert!(dead, "the NPC did not die");
        assert!(worse, "no faction message");
        let mut c = s.db.conn().await.unwrap();
        let saved: Option<i32> = c
            .query_first(format!(
                "SELECT current_value FROM {} WHERE char_id = {} AND faction_id = 99004",
                s.db.t("faction_values"),
                s.char_id
            ))
            .await
            .unwrap();
        assert_eq!(saved, Some(-1000));
        // after: the bystander now scowls (-1000 is below the threateningly minimum); the client
        // is told "apprehensively" (6) for a scowling faction
        consider(&mut s, bystander);
        let (_, reply) = s.client.wait_for(ops::OP_Consider).await;
        assert_eq!(faction(&reply), 6);
        s.shutdown().await;
    })
    .await;
}
