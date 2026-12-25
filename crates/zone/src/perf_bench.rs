//! Timing of the per-tick zone work with 200 mobs and 200 clients in one zone (no database, no sockets).
//! Run: `cargo test --release -p rust-zone --lib -- --ignored --nocapture perf_bench`

use crate::client::{Client, ClientState, ConnState};
use crate::combat::tests::warrior_with;
use crate::combat::{client_mob, npc_mob};
use crate::combat_data::CombatData;
use crate::npc::Npc;
use crate::npc_types::NpcType;
use eq_formulas::mob::HIGHEST_SKILL;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

fn lcg(s: &mut u64) -> f32 {
    *s = s
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    ((*s >> 33) as f32) / (u32::MAX as f32 / 2.0)
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "timing"]
async fn perf_bench_200_mobs_200_clients() {
    bench(200, 200, 600.0, false).await;
}

/// a busy zone: 1000 NPCs and 100 clients over a 3000 x 3000 map
#[tokio::test(flavor = "current_thread")]
#[ignore = "timing"]
async fn perf_bench_1000_mobs_100_clients() {
    bench(100, 1000, 3000.0, false).await;
}

/// the same zone with every NPC scanning for other NPCs to fight (`NPC::DoNpcToNpcAggroScan`)
#[tokio::test(flavor = "current_thread")]
#[ignore = "timing"]
async fn perf_bench_1000_mobs_npc_to_npc_aggro() {
    bench(100, 1000, 3000.0, true).await;
}

/// the combat Mob of an NPC and of a client, and every skill cap once; each line is a timed loop of each
#[test]
#[ignore = "timing"]
fn perf_bench_combat_mob() {
    let mut db = CombatData::default();
    for class in 1u8..=16 {
        for skill in 0..=HIGHEST_SKILL as u8 {
            for level in 1u8..=100 {
                db.caps.insert((class, level, skill), 100);
            }
            db.cap_max_level.insert((class, skill), 75);
        }
    }
    let mut n = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
    (n.level, n.class_) = (60, 1);
    let (c, rules) = warrior_with(10, 10);
    let loops = 200_000;
    let ns_each = |f: &mut dyn FnMut()| {
        let t = Instant::now();
        for _ in 0..loops {
            f();
        }
        t.elapsed().as_secs_f64() * 1e9 / f64::from(loops)
    };
    for _ in 0..3 {
        let npc = ns_each(&mut || {
            black_box(npc_mob(black_box(&n), &db, &rules));
        });
        let client = ns_each(&mut || {
            black_box(client_mob(black_box(&c), &db, &rules));
        });
        let caps = ns_each(&mut || {
            for i in 0..=HIGHEST_SKILL {
                black_box(db.cap(1, black_box(60), i));
            }
        });
        println!("npc_mob {npc:.0} ns, client_mob {client:.0} ns, all caps {caps:.0} ns");
    }
}

async fn bench(clients: usize, mobs: usize, area: f32, npc_aggro: bool) {
    let (mut s, _rx) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    let mut seed = 7u64;
    for i in 0..clients {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1 + (i % 15) as u8;
        c.level = 20;
        c.name = format!("Bench{i}").into_bytes();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [lcg(&mut seed) * area, lcg(&mut seed) * area, 3.0, 0.0];
        c.current_hp = 500;
        s.entity.add_client(c);
    }
    let spawn_started = Instant::now();
    for _ in 0..mobs {
        let mut t = NpcType {
            class_: 1,
            level: 20,
            max_hp: 1000,
            current_hp: 1000,
            aggroradius: 70,
            ..Default::default()
        };
        t.combat.faction = -4;
        let p = [lcg(&mut seed) * area, lcg(&mut seed) * area, 3.0, 0.0];
        let id = s.add_npc(Npc::new(Arc::new(t), 0, p, None));
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.spawned = true;
        n.npc_aggro = npc_aggro;
    }
    println!(
        "spawning {mobs} NPCs: {} ms",
        spawn_started.elapsed().as_millis()
    );
    // every client sends a new position: each update goes to the clients within Range:ClientPositionUpdates
    let ids: Vec<u16> = s.entity.clients.keys().copied().collect();
    println!("clients: {}", s.entity.clients.len());
    let mut updates = 0u128;
    let t = Instant::now();
    for round in 0..5 {
        for &id in &ids {
            let mut p: crate::structs::emu::PlayerPositionUpdateClient_Struct =
                crate::pod::zeroed();
            p.spawn_id = id;
            p.x_pos = 100.0 + round as f32 + (id % 50) as f32;
            p.y_pos = 100.0 + (id % 30) as f32;
            p.delta_x = 1.0;
            s.handle_client_update(id, crate::pod::bytes(&p));
            updates += 1;
        }
        if round == 0 {
            let q: usize = s.entity.clients.values().map(|c| c.outbox.len()).sum();
            println!("packets queued by the first round: {q}");
        }
        for c in s.entity.clients.values_mut() {
            c.outbox.clear();
        }
    }
    println!(
        "handle_client_update with 200 clients in range: {} ns each",
        t.elapsed().as_nanos() / updates
    );
    let ticks = 200;
    let (mut aggro, mut npcs_us, mut clients_us) = (0u128, 0u128, 0u128);
    for k in 0..ticks {
        crate::timer::set_for_test(1000 + k * 32);
        let t = Instant::now();
        s.scan_npc_aggro();
        aggro += t.elapsed().as_micros();
        let t = Instant::now();
        s.npc_process_all().await;
        npcs_us += t.elapsed().as_micros();
        let t = Instant::now();
        s.process_clients().await;
        clients_us += t.elapsed().as_micros();
    }
    let n = ticks as u128;
    println!(
        "{mobs} mobs, {clients} clients, per tick: scan_npc_aggro {} us, npc_process_all {} us (includes the scan), process_clients {} us",
        aggro / n,
        npcs_us / n,
        clients_us / n
    );
}
