//! Many clients in one zone: what a zone tick, an answer and the outbound traffic cost at each crowd size
//! (crates/eq-bot/COMPARE.md, "A crowd in one zone"). Half of the bots are a raid that melees and nukes four
//! dummies, a quarter walks and chats, a quarter buffs the players around it. All are level 60 human clerics.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use eq_bot::bot::{Bot, CharSpec, Config};
use eq_bot::model::Event;
use eq_bot::procstat::sample;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

use super::{Kind, creds, env_num, free_tcp, pick_spec, pool, scrape_all, seed, start};

/// The North Qeynos safe point.
const HUB: (f32, f32, f32) = (-74.0, 428.0, 3.0);
const DUMMY: u32 = 990_001;
const STRIKE: u32 = 14;
const COURAGE: u32 = 202;
const PROBES: usize = 10;

fn name_of(i: usize) -> String {
    let l = |n: usize| (b'a' + (n % 26) as u8) as char;
    format!("Crow{}{}", l(i / 26), l(i))
}

fn rnd(seed: &mut u64) -> f32 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    (*seed >> 40) as f32 / (1u64 << 24) as f32
}

fn spot(seed: &mut u64, centre: (f32, f32), radius: f32) -> (f32, f32) {
    let (a, r) = (rnd(seed) * std::f32::consts::TAU, radius * rnd(seed).sqrt());
    (centre.0 + r * a.cos(), centre.1 + r * a.sin())
}

fn dummy_at(k: usize) -> (f32, f32) {
    let o = [(40.0, 0.0), (-40.0, 0.0), (0.0, 40.0), (0.0, -40.0)][k % 4];
    (HUB.0 + o.0, HUB.1 + o.1)
}

async fn add_dummies(c: &mut mysql_async::Conn, db: &str) {
    for sql in [
        "CREATE TEMPORARY TABLE @db.t LIKE @db.npc_types".to_string(),
        "INSERT INTO @db.t SELECT * FROM @db.npc_types WHERE id = 77002".into(),
        format!(
            "UPDATE @db.t SET id = {DUMMY}, name = 'crowd_dummy', aggroradius = 0, assistradius = 0, runspeed = 0"
        ),
        "REPLACE INTO @db.npc_types SELECT * FROM @db.t".into(),
        format!("REPLACE INTO @db.spawngroup (id, name) VALUES ({DUMMY}, 'crowd_dummy')"),
        format!(
            "REPLACE INTO @db.spawnentry (spawngroupID, npcID, chance) VALUES ({DUMMY}, {DUMMY}, 100)"
        ),
    ] {
        c.query_drop(sql.replace("@db", db)).await.unwrap();
    }
    for k in 0..4 {
        let (x, y) = dummy_at(k);
        c.query_drop(format!(
            "INSERT INTO {db}.spawn2 (spawngroupID, zone, version, x, y, z, respawntime) \
             VALUES ({DUMMY}, 'qeynos2', 0, {x}, {y}, {}, 10)",
            HUB.2
        ))
        .await
        .unwrap();
    }
}

/// A new character, level 60 at the hub with Strike and Courage memorized; `gm` makes it a GM (bot 0 asks `#perf`).
async fn create(cfg: &Config, spec: &CharSpec, db: &mysql_async::Pool, i: usize, gm: bool) -> Bot {
    let (user, name) = (format!("crowd{i}"), name_of(i));
    let mut bot = Bot::connect(cfg.clone()).await.expect("connect");
    bot.login(&user, "crowdpw").await.expect("login");
    let mut s = spec.clone();
    s.name = name.clone();
    bot.create_character(&s).await.expect("create character");
    let mut c = db.get_conn().await.unwrap();
    let id: u32 = c
        .exec_first("SELECT id FROM character_data WHERE name = ?", (&name,))
        .await
        .unwrap()
        .unwrap();
    let mut seed = i as u64 + 1;
    let (x, y) = spot(&mut seed, (HUB.0, HUB.1), 100.0);
    c.query_drop(format!(
        "UPDATE character_data SET level = 60, cur_hp = 30000, mana = 30000, x = {x}, y = {y}, z = {}, gm = {} WHERE id = {id}",
        HUB.2,
        u8::from(gm)
    ))
    .await
    .unwrap();
    for t in ["character_spells", "character_memmed_spells"] {
        for (slot, spell) in [(0, STRIKE), (1, COURAGE)] {
            c.query_drop(format!(
                "REPLACE INTO {t} (id, slot_id, spell_id) VALUES ({id}, {slot}, {spell})"
            ))
            .await
            .unwrap();
        }
    }
    if gm {
        c.query_drop(format!(
            "UPDATE account SET status = 250 WHERE id = (SELECT account_id FROM character_data WHERE id = {id})"
        ))
        .await
        .unwrap();
        // world reads the status at login
        drop(bot);
        tokio::time::sleep(Duration::from_secs(1)).await;
        bot = Bot::connect(cfg.clone()).await.expect("connect again");
        bot.login(&user, "crowdpw").await.expect("login again");
    }
    bot
}

fn dummies(b: &Bot) -> Vec<u16> {
    b.with_model(|m| {
        let mut v: Vec<u16> = m
            .spawns
            .values()
            .filter(|s| s.info.name.starts_with("crowd_dummy"))
            .map(|s| s.info.id as u16)
            .collect();
        v.sort_unstable();
        v
    })
}

/// What one bot does until the run ends.
async fn play(
    i: usize,
    bot: Arc<Bot>,
    everyone: Arc<std::sync::Mutex<Vec<u16>>>,
    stop: Arc<AtomicBool>,
) {
    let mut seed = (i as u64 + 1) * 7919;
    let target = dummies(&bot);
    let dummy = target.get(i / 4 % 4.min(target.len().max(1))).copied();
    let centre = dummy_at(i / 4);
    let me = bot.with_model(|m| m.me.id);
    if i % 4 < 2 {
        let (x, y) = spot(
            &mut seed,
            centre,
            if i.is_multiple_of(4) { 8.0 } else { 40.0 },
        );
        let _ = bot
            .move_to_and_wait(x, y, HUB.2, Duration::from_secs(20))
            .await;
        bot.face(centre.0, centre.1);
        if let Some(d) = dummy {
            bot.target_id(d);
            if i.is_multiple_of(4) {
                bot.auto_attack(true);
            }
        }
    }
    let mut n = 0u32;
    while !stop.load(Relaxed) {
        let wait = match i % 4 {
            0 | 1 => {
                if let Some(d) = dummy {
                    bot.cast_spell(STRIKE, d.into(), 0);
                }
                if i.is_multiple_of(4) { 8.0 } else { 4.0 }
            }
            2 => {
                // walks half the time, out to past Range:ClientPositionUpdates (300)
                let (x, y) = spot(&mut seed, (HUB.0, HUB.1), 350.0);
                bot.move_to(x, y, HUB.2);
                tokio::time::sleep(Duration::from_secs_f32(3.0 + rnd(&mut seed))).await;
                bot.stop();
                n += 1;
                if n.is_multiple_of(2) {
                    bot.say("Anyone up for a group at the gates tonight?");
                }
                if n.is_multiple_of(6) {
                    bot.ooc("Selling bone chips and spider silk, send a tell");
                }
                3.0
            }
            _ => {
                let other = {
                    let v = everyone.lock().unwrap();
                    v.get((rnd(&mut seed) * v.len() as f32) as usize).copied()
                };
                let other = other.unwrap_or(me);
                bot.target_id(other);
                bot.cast_spell(COURAGE, other.into(), 1);
                n += 1;
                if n.is_multiple_of(3) {
                    let (x, y) = spot(&mut seed, (HUB.0, HUB.1), 150.0);
                    bot.move_to(x, y, HUB.2);
                }
                5.0
            }
        };
        tokio::time::sleep(Duration::from_secs_f32(wait * (0.8 + 0.4 * rnd(&mut seed)))).await;
    }
}

/// Consider a dummy and time the zone's answer, a few times a second.
async fn probe(
    bot: Arc<Bot>,
    on: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    out: Arc<std::sync::Mutex<Vec<u32>>>,
) {
    let mut body = [0u8; 20]; // RoF2 Consider_Struct
    let me = bot.with_model(|m| m.me.id);
    body[..4].copy_from_slice(&u32::from(me).to_le_bytes());
    let Some(d) = dummies(&bot).first().copied() else {
        return;
    };
    body[4..8].copy_from_slice(&u32::from(d).to_le_bytes());
    while !stop.load(Relaxed) {
        tokio::time::sleep(Duration::from_millis(397)).await;
        if !on.load(Relaxed) {
            continue;
        }
        let before = bot.op_count(ops::OP_Consider);
        let t = Instant::now();
        bot.send_raw(ops::OP_Consider, body.to_vec());
        while bot.op_count(ops::OP_Consider) == before && t.elapsed() < Duration::from_secs(2) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        out.lock().unwrap().push(t.elapsed().as_micros() as u32);
    }
}

/// (datagrams, IP bytes) sent from the zone ports, counted by an iptables rule (root; None without).
fn udp_out(ports: &str) -> Option<(u64, u64)> {
    let out = std::process::Command::new("iptables")
        .args(["-L", "OUTPUT", "-v", "-n", "-x"])
        .output()
        .ok()?;
    let out = String::from_utf8_lossy(&out.stdout);
    let l = out.lines().find(|l| l.contains(ports))?;
    let mut f = l.split_whitespace();
    Some((f.next()?.parse().ok()?, f.next()?.parse().ok()?))
}

fn iptables(op: &str, ports: &str) {
    let _ = std::process::Command::new("iptables")
        .args([op, "OUTPUT", "-p", "udp", "--sport", ports])
        .status();
}

/// (sum seconds, count) per series of one histogram of the zone.
fn sums(body: &str, name: &str) -> std::collections::BTreeMap<String, (f64, f64)> {
    let mut out = std::collections::BTreeMap::new();
    for l in body.lines() {
        let Some((series, v)) = l.rsplit_once(' ') else {
            continue;
        };
        for (suffix, sum) in [("_sum{", true), ("_count{", false)] {
            if let Some(label) = series
                .strip_prefix(name)
                .and_then(|r| r.strip_prefix(suffix))
            {
                let e: &mut (f64, f64) = out
                    .entry(label.trim_end_matches('}').to_string())
                    .or_default();
                if sum {
                    e.0 = v.parse().unwrap_or(0.0);
                } else {
                    e.1 = v.parse().unwrap_or(0.0);
                }
            }
        }
    }
    out
}

/// The zone's own words on its last minute of ticks.
async fn perf(gm: &Bot) -> String {
    let mut e = gm.events();
    gm.say("#perf");
    e.wait_for(
        |e| matches!(e, Event::Text(_, t) if t.starts_with("Tick, last minute")),
        Duration::from_secs(10),
    )
    .await
    .map(|e| match e {
        Event::Text(_, t) => t,
        _ => String::new(),
    })
    .unwrap_or_else(|e| format!("no #perf answer: {e}"))
}

/// `EQBOT_CROWD_STEPS` (25,50,100,200) clients, each step `EQBOT_CROWD_SECS` (60) s of measurement in one stack.
/// `EQBOT_COMPARE_SERVER_CPUS` pins the servers; run this process on the other CPUs.
#[test]
#[ignore = "manual: many clients in one zone against release programs (crates/eq-bot/COMPARE.md)"]
fn crowd_in_one_zone() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(16 << 20)
        .build()
        .unwrap();
    rt.block_on(async {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            eq_bot::skip("EQEMU_SERVER_DIR not set");
            return;
        };
        // asked for by name only: `compare_cpp -- --ignored` runs every ignored test beside each other
        let Ok(bin) = std::env::var("EQBOT_RUST_BIN").map(PathBuf::from) else {
            eq_bot::skip("EQBOT_RUST_BIN (a folder of release programs) not set");
            return;
        };
        let steps: Vec<usize> = std::env::var("EQBOT_CROWD_STEPS")
            .unwrap_or_else(|_| "25,50,100,200".into())
            .split(',')
            .map(|s| s.trim().parse().unwrap())
            .collect();
        let secs = env_num("EQBOT_CROWD_SECS", 60);
        let c = creds(&dir);
        let admin = pool(&c, &c.db);
        let mut conn = admin.get_conn().await.unwrap();
        let spec = pick_spec(&mut conn, 2).await;
        let scratch = format!("test_eqbot_cmp_{}_crowd", std::process::id());
        seed(&admin, &c.db, &scratch, spec.class).await;
        add_dummies(&mut conn, &scratch).await;
        let tmp = std::env::temp_dir().join(format!("eqbot-crowd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let metrics_port = free_tcp().min(60000);
        let stack = start(Kind::Rust, &bin, &tmp, &c, &scratch, 1, None, None, Some(metrics_port)).await;
        let zone = stack.procs.iter().find(|p| p.0 == "zone1").unwrap().1.0.id();
        let conf: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(tmp.join("eqemu_config.json")).unwrap()).unwrap();
        let ports = &conf["server"]["zones"]["ports"];
        let ports = format!("{}:{}", ports["low"].as_str().unwrap(), ports["high"].as_str().unwrap());
        iptables("-I", &ports);
        eprintln!("crowd: stack ready, zone pid {zone}, logs in {}", tmp.display());

        let mut cfg = Config::new(std::net::SocketAddr::from(([127, 0, 0, 1], stack.world_udp)));
        cfg.login_addr = Some(std::net::SocketAddr::from(([127, 0, 0, 1], stack.login_udp)));
        cfg.timeout = Duration::from_secs(60);
        let db = pool(&c, &scratch);
        let (on, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let everyone = Arc::new(std::sync::Mutex::new(Vec::new()));
        let answers = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut bots: Vec<Arc<Bot>> = Vec::new();
        let mut tasks = Vec::new();
        for &n in &steps {
            let first = bots.len();
            // one at a time: the loginserver's auto-create numbers accounts MAX + 1, and two at once collide
            let mut made = Vec::new();
            for i in first..n {
                made.push((i, create(&cfg, &spec, &db, i, i == 0).await));
            }
            let mut made = made.into_iter().peekable();
            while made.peek().is_some() {
                let joined: Vec<_> = made
                    .by_ref()
                    .take(8)
                    .map(|(i, mut bot)| {
                        tokio::spawn(async move {
                            bot.enter_world(&name_of(i)).await.expect("enter world");
                            bot.wait_until(|m| m.zoned_in(), Duration::from_secs(60))
                                .await
                                .expect("zone-in");
                            bot
                        })
                    })
                    .collect();
                for j in joined {
                    let bot = j.await.expect("join the zone");
                    everyone.lock().unwrap().push(bot.with_model(|m| m.me.id));
                    bots.push(Arc::new(bot));
                }
            }
            // raids of up to 72 of the fighting half, led by their first member
            let fighters: Vec<usize> = (0..n).filter(|i| i % 4 < 2).collect();
            for (k, &i) in fighters.iter().enumerate() {
                if i >= first && k % 72 != 0 {
                    let lead = fighters[k - k % 72];
                    bots[lead].raid_invite(&name_of(i));
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    bots[i].raid_accept(&name_of(lead));
                    tokio::time::sleep(Duration::from_millis(80)).await;
                }
            }
            for (i, bot) in bots.iter().enumerate().skip(first) {
                tasks.push(tokio::spawn(play(i, bot.clone(), everyone.clone(), stop.clone())));
                if i % 4 == 2 && i / 4 < PROBES {
                    tasks.push(tokio::spawn(probe(bot.clone(), on.clone(), stop.clone(), answers.clone())));
                }
            }
            tokio::time::sleep(Duration::from_secs(20)).await;

            let body = |p: u16| scrape_all(p, 10).into_iter().next().map(|x| x.1).unwrap_or_default();
            let (b0, z0, me0, net0) = (body(metrics_port), sample(zone), sample(std::process::id()), udp_out(&ports));
            let packets0: u64 = bots.iter().map(|b| b.packets_seen()).sum();
            answers.lock().unwrap().clear();
            on.store(true, Relaxed);
            let t = Instant::now();
            eprintln!("crowd: measuring {n}");
            tokio::time::sleep(Duration::from_secs(secs)).await;
            on.store(false, Relaxed);
            let dt = t.elapsed().as_secs_f64();
            let (b1, z1, me1, net1) = (body(metrics_port), sample(zone), sample(std::process::id()), udp_out(&ports));
            let packets1: u64 = bots.iter().map(|b| b.packets_seen()).sum();
            let ticks = perf(&bots[0]).await;
            let mut a = answers.lock().unwrap().clone();
            a.sort_unstable();
            let at = |p: f64| a.get(((a.len() as f64 * p) as usize).min(a.len().saturating_sub(1))).map_or(0.0, |v| f64::from(*v) / 1000.0);
            let cpu = |a: Option<eq_bot::procstat::Sample>, b: Option<eq_bot::procstat::Sample>| {
                (b.map_or(0.0, |s| s.cpu_secs) - a.map_or(0.0, |s| s.cpu_secs)) / dt * 100.0
            };
            let net = net0.zip(net1).map_or("n/a".to_string(), |(a, b)| {
                format!("{:.0} datagrams/s, {:.2} MB/s", (b.0 - a.0) as f64 / dt, (b.1 - a.1) as f64 / dt / 1e6)
            });
            println!(
                "== {n} clients, {dt:.0} s\n{ticks}\nanswer (consider) p50 {:.1} ms, p99 {:.1} ms, worst {:.1} ms ({} probes)\n\
                 zone out {net}; bots got {:.0} app packets/s\nCPU zone {:.1}%, bots {:.1}% (of one core); zone RSS {:.0} MB",
                at(0.5),
                at(0.99),
                at(1.0),
                a.len(),
                (packets1 - packets0) as f64 / dt,
                cpu(z0, z1),
                cpu(me0, me1),
                z1.map_or(0.0, |s| s.rss_mb),
            );
            for name in ["zone_tick_seconds", "zone_phase_seconds", "zone_opcode_seconds"] {
                let (s0, s1) = (sums(&b0, name), sums(&b1, name));
                let mut v: Vec<(String, f64, f64)> = s1
                    .iter()
                    .map(|(k, a)| {
                        let b = s0.get(k).copied().unwrap_or_default();
                        (k.clone(), (a.0 - b.0) * 1000.0, a.1 - b.1)
                    })
                    .collect();
                v.sort_by(|a, b| b.1.total_cmp(&a.1));
                let top: Vec<String> = v.iter().take(5).map(|(k, ms, n)| format!("{k} {ms:.0} ms/{n:.0}")).collect();
                println!("{name}: {}", top.join(", "));
            }
            let count = |body: &str| -> std::collections::BTreeMap<String, f64> {
                body.lines()
                    .filter_map(|l| l.strip_prefix("zone_opcodes_out_total{")?.rsplit_once(' '))
                    .map(|(k, v)| (k.trim_end_matches('}').to_string(), v.parse().unwrap_or(0.0)))
                    .collect()
            };
            let c0 = count(&b0);
            let mut v: Vec<(String, f64)> = count(&b1)
                .into_iter()
                .map(|(k, a)| {
                    let d = a - c0.get(&k).copied().unwrap_or(0.0);
                    (k, d / dt)
                })
                .collect();
            v.sort_by(|a, b| b.1.total_cmp(&a.1));
            let top: Vec<String> = v.iter().take(8).map(|(k, n)| format!("{k} {n:.0}/s")).collect();
            println!("zone queued: {}", top.join(", "));
        }
        stop.store(true, Relaxed);
        for t in tasks {
            t.abort();
        }
        drop(bots);
        iptables("-D", &ports);
        drop(stack.procs);
        db.disconnect().await.ok();
        let _ = conn.query_drop(format!("DROP DATABASE IF EXISTS {scratch}")).await;
        drop(conn);
        admin.disconnect().await.ok();
    });
}
