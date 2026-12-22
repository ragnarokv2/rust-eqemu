//! World and zones in one process, end to end without a database: a real `World` (its event handling,
//! on the test's task) and real zone `Server`s (`rust_zone::serve`, each on a thread the supervisor
//! started), linked in memory. The zones have a dead database and one zone row, as in rust-zone's
//! fake-world tests; what is under test is the host: the threads, the links and the restarts.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use eq_db_repos::tables::zone::Zone as ZoneRow;
use rust_server::{HostConfig, LocalLinks, Supervisor, ZoneInfo, ZoneMain, ZoneStart};
use rust_world::pod::{set_cstr, to_vec, zeroed};
use rust_world::structs::emu::{
    ServerZoneIncomingClient_Struct, ServerZoneStateChange_Struct, WorldToZone_Struct,
};
use rust_world::{Ev, World, ops};
use rust_zone::Server;
use rust_zone::host::State;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

/// A servertalk opcode nothing uses: the test zones panic when world sends it.
const OP_PANIC: u16 = 0x7f01;

struct PanicOnWord;

impl rust_zone::hooks::ZoneHooks for PanicOnWord {
    fn world_message(&self, _z: &mut Server, op: u16, _d: &[u8]) -> bool {
        if op == OP_PANIC {
            panic!("the test asked this zone to panic");
        }
        false
    }
}

fn zone_row() -> ZoneRow {
    ZoneRow {
        id: 1,
        zoneidnumber: 2,
        short_name: "qeynos2".into(),
        long_name: "North Qeynos".into(),
        safe_x: 114.0,
        safe_y: 678.0,
        safe_z: 4.0,
        safe_heading: 128.0,
        shutdowndelay: 3_600_000,
        ..Default::default()
    }
}

/// A zone as `rust_zone::run_hosted` runs it, minus the configuration file and the database.
fn zone_main() -> ZoneMain {
    Arc::new(|start: ZoneStart| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            eq_log::instance().enter_thread_scope(eq_log::Platform::Zone);
            let (zone, instance, launcher, launched, port) = rust_zone::parse_args(&start.args);
            let cfg = rust_zone::config::Config {
                shared_key: "k".into(),
                qs_port: 0,
                bind_address: "127.0.0.1".into(),
                zone_port: port.unwrap_or(0),
                ..Default::default()
            };
            let (tx, rx) = unbounded_channel();
            let mut s = Server::new(cfg, rust_zone::db::Db::none(), tx);
            s.writer.set_sync(true);
            s.store = rust_zone::zone_store::ZoneStore {
                zones: vec![zone_row()],
                hooks: None,
            };
            s.hooks = Arc::new(PanicOnWord);
            s.launcher_name = launcher;
            s.launched_name = launched;
            s.rules.set("Logging:PlayerEventsQSProcess", "false");
            s.skip_npc_load = true;
            s.hosted = Some(start.hosted);
            rust_zone::serve(s, rx, zone, instance).await
        })
    })
}

struct Host {
    world: World,
    events: UnboundedReceiver<Ev>,
    zones: Supervisor,
    /// the ops zones have sent to world
    ops: Vec<u16>,
}

/// `ports`: the zone ports world hands out (UDP on 127.0.0.1; each test has its own range).
fn host(ports: (u16, u16), cfg: HostConfig) -> Host {
    let world_cfg = rust_world::config::Config::parse(&format!(
        r#"{{"server":{{"world":{{"shortname":"tst","longname":"Test","key":"k",
        "address":"127.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1"}},
        "zones":{{"ports":{{"low":"{}","high":"{}"}}}}}}}}"#,
        ports.0, ports.1
    ))
    .unwrap();
    let (tx, events) = unbounded_channel();
    let mut world = World::new(
        world_cfg,
        rust_world::rules::Rules::default(),
        rust_world::db::Db::offline(),
        tx.clone(),
    );
    // world's copy of the zone table (it only believes a zone that reports a zone it knows)
    world.zone_rows = vec![rust_world::db::ZoneRow {
        zoneidnumber: 2,
        version: 0,
        short_name: b"qeynos2".to_vec(),
        long_name: b"North Qeynos".to_vec(),
        safe_x: 114.0,
        safe_y: 678.0,
        safe_z: 4.0,
        safe_heading: 128.0,
    }];
    let links = LocalLinks::new(tx);
    Host {
        world,
        events,
        zones: Supervisor::new(cfg, zone_main(), Some(links.zone_link())),
        ops: vec![],
    }
}

impl Host {
    /// World handles what arrived, the supervisor takes a pass.
    async fn turn(&mut self) {
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_millis(10), self.events.recv()).await
        {
            if let Ev::TcpMsg { op, .. } = &ev {
                self.ops.push(*op);
            }
            self.world.on_event(ev).await;
        }
        self.zones.pass();
    }

    /// Turns until `done` (20 s at most).
    async fn until(&mut self, what: &str, done: impl Fn(&World, &[ZoneInfo]) -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            self.turn().await;
            let zones = self.zones.zones();
            if done(&self.world, &zones) {
                return;
            }
            assert!(
                std::time::Instant::now() < end,
                "timed out waiting for: {what}\nzones: {zones:#?}\nworld knows {} zone servers",
                self.world.zs.len()
            );
        }
    }

    fn state_change(&self, zone_server_id: u32, zone_id: u32) -> Vec<u8> {
        let mut s: ServerZoneStateChange_Struct = zeroed();
        s.zone_server_id = zone_server_id;
        s.zone_id = zone_id;
        set_cstr(&mut s.admin_name, b"test");
        to_vec(&s)
    }
}

fn count(zones: &[ZoneInfo], state: State) -> usize {
    zones.iter().filter(|z| z.state == state).count()
}

/// The whole life of the dynamic zones: spares, a boot world asks for, a zone that panics, a zone
/// world shuts down, the host's shutdown.
#[tokio::test(flavor = "current_thread")]
async fn spares_boot_panic_shutdown() {
    let ports = (41200, 41209);
    let mut h = host(
        ports,
        HostConfig {
            spare_zones: 2,
            max_zones: 10,
            static_zones: vec![],
            ..Default::default()
        },
    );

    // two sleeping zones, each known to world and given one of world's ports over its link
    h.until("two sleeping zones with ports", |w, z| {
        w.zs.len() == 2
            && z.len() == 2
            && z.iter().all(|z| {
                z.state == State::Sleeping && (ports.0..=ports.1).contains(&z.port) && !z.is_static
            })
    })
    .await;
    let zones = h.zones.zones();
    assert_ne!(zones[0].port, zones[1].port);

    // world boots zone 2 in one of them: it loads the zone, and a third thread makes it two spares again
    let booted_zs = h.world.zones_trigger_bootup(2, 0);
    assert_ne!(booted_zs, 0, "world found a sleeping zone");
    h.until("zone 2 booted and the spares back at two", |w, z| {
        w.zs.len() == 3
            && count(z, State::Booted) == 1
            && count(z, State::Sleeping) == 2
            && z.iter().any(|z| z.state == State::Booted && z.zone_id == 2)
            && w.zs
                .iter()
                .any(|zs| zs.id == booted_zs && zs.zone_id == 2 && !zs.is_booting_up)
    })
    .await;
    let booted = h
        .zones
        .zones()
        .into_iter()
        .find(|z| z.state == State::Booted)
        .unwrap();

    // a sleeping zone panics in its loop: world drops its connection, the booted zone keeps running,
    // a replacement starts
    let victim = h.world.zs.iter().find(|zs| zs.zone_id == 0).unwrap().id;
    h.world.zone_send(victim, OP_PANIC, &[]);
    h.until("the panicked zone replaced", |w, z| {
        w.zs.len() == 3
            && w.zs.iter().all(|zs| zs.id != victim)
            && count(z, State::Sleeping) == 2
            && z.iter()
                .any(|z| z.n == booted.n && z.state == State::Booted && z.zone_id == 2)
    })
    .await;
    assert_eq!(h.zones.panics, 1);
    // the freed port went back to world and is handed out again; the booted zone kept its own
    let zones = h.zones.zones();
    assert!(
        zones.iter().all(|z| (ports.0..=ports.1).contains(&z.port))
            && zones
                .iter()
                .any(|z| z.n == booted.n && z.port == booted.port)
    );

    // world shuts the booted zone down: its thread ends (no going back to sleep), two spares remain
    let p = h.state_change(booted_zs, 2);
    h.world.zone_send(booted_zs, ops::ZoneShutdown, &p);
    h.until("the shut down zone's thread gone", |w, z| {
        w.zs.len() == 2
            && z.len() == 2
            && count(z, State::Sleeping) == 2
            && z.iter().all(|z| z.n != booted.n)
    })
    .await;
    assert_eq!(h.zones.panics, 1, "a shutdown is not a panic");

    // the host's shutdown ends every zone thread, and world hears every connection close
    assert!(h.zones.stop_all(Duration::from_secs(20)).await);
    assert!(h.zones.zones().is_empty());
    h.until("world lost every zone", |w, _| w.zs.is_empty())
        .await;
    // nothing starts after the stop
    h.turn().await;
    assert!(h.zones.zones().is_empty());
}

/// A static zone boots by itself, is not counted as a spare, and comes back after a shutdown.
#[tokio::test(flavor = "current_thread")]
async fn a_static_zone_is_always_up() {
    let ports = (41220, 41229);
    let mut h = host(
        ports,
        HostConfig {
            spare_zones: 1,
            max_zones: 10,
            static_zones: vec!["qeynos2".into()],
            ..Default::default()
        },
    );
    h.until("the static zone up next to one spare", |w, z| {
        w.zs.len() == 2
            && z.len() == 2
            && z.iter()
                .any(|z| z.is_static && z.state == State::Booted && z.zone_id == 2)
            && z.iter().any(|z| !z.is_static && z.state == State::Sleeping)
            && w.zs.iter().any(|zs| zs.zone_id == 2 && zs.is_static)
    })
    .await;
    let first = h.zones.zones().into_iter().find(|z| z.is_static).unwrap();

    let zs = h.world.zs.iter().find(|zs| zs.zone_id == 2).unwrap().id;
    let p = h.state_change(zs, 2);
    h.world.zone_send(zs, ops::ZoneShutdown, &p);
    h.until("the static zone started again on a new thread", |_, z| {
        z.len() == 2
            && z.iter().any(|z| {
                z.is_static && z.n != first.n && z.state == State::Booted && z.zone_id == 2
            })
    })
    .await;
    assert!(h.zones.stop_all(Duration::from_secs(20)).await);
}

/// World sends a client before it has heard that the zone is down: the zone, which would end its
/// thread, boots again for that client, and then answers world's question for one coming from
/// character select (AcceptWorldEntrance).
#[tokio::test(flavor = "current_thread")]
async fn a_client_sent_during_a_shutdown_boots_the_zone_again() {
    let mut h = host(
        (41260, 41269),
        HostConfig {
            spare_zones: 1,
            max_zones: 4,
            static_zones: vec![],
            ..Default::default()
        },
    );
    h.until("a sleeping zone", |w, z| {
        w.zs.len() == 1 && count(z, State::Sleeping) == 1
    })
    .await;
    let zs = h.world.zones_trigger_bootup(2, 0);
    let is_up = |z: &[ZoneInfo]| z.iter().any(|z| z.state == State::Booted && z.zone_id == 2);
    h.until("zone 2 booted", |_, z| is_up(z)).await;
    let booted = h
        .zones
        .zones()
        .into_iter()
        .find(|z| z.zone_id == 2)
        .unwrap();

    let p = h.state_change(zs, 2);
    h.world.zone_send(zs, ops::ZoneShutdown, &p);
    let mut client: ServerZoneIncomingClient_Struct = zeroed();
    client.zoneid = 2;
    h.world.zone_send(zs, ops::ZoneIncClient, &to_vec(&client));
    let entrance: WorldToZone_Struct = zeroed();
    h.world
        .zone_send(zs, ops::AcceptWorldEntrance, &to_vec(&entrance));
    h.ops.clear();
    // longer than a zone that shut down still serves before it ends
    let end = std::time::Instant::now() + Duration::from_secs(7);
    while std::time::Instant::now() < end {
        h.turn().await;
    }
    let zones = h.zones.zones();
    assert!(
        is_up(&zones) && zones.iter().any(|z| z.n == booted.n),
        "{zones:#?}"
    );
    assert!(h.ops.contains(&ops::AcceptWorldEntrance), "{:?}", h.ops);
    assert!(h.zones.stop_all(Duration::from_secs(20)).await);
}

/// `max_zones` is a ceiling for spares too, and a zone that cannot start is not started in a spin.
#[tokio::test(flavor = "current_thread")]
async fn the_ceiling_and_the_holdoff() {
    // two threads at most, three spares wanted
    let mut h = host(
        (41240, 41249),
        HostConfig {
            spare_zones: 3,
            max_zones: 2,
            static_zones: vec![],
            ..Default::default()
        },
    );
    h.until("two sleeping zones", |w, z| {
        w.zs.len() == 2 && count(z, State::Sleeping) == 2
    })
    .await;
    for _ in 0..5 {
        h.turn().await;
    }
    assert_eq!(h.zones.zones().len(), 2);
    assert!(h.zones.stop_all(Duration::from_secs(20)).await);

    // a zone main that fails at once: a few starts in two seconds, not hundreds
    let starts = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let failed = Arc::new(AtomicBool::new(false));
    let (n, f) = (starts.clone(), failed.clone());
    let main: ZoneMain = Arc::new(move |_| {
        n.fetch_add(1, Ordering::Relaxed);
        f.store(true, Ordering::Relaxed);
        1
    });
    let mut zones = Supervisor::new(
        HostConfig {
            spare_zones: 2,
            max_zones: 10,
            static_zones: vec![],
            ..Default::default()
        },
        main,
        None,
    );
    let end = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < end {
        zones.pass();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let n = starts.load(Ordering::Relaxed);
    assert!(failed.load(Ordering::Relaxed));
    // waits of 250, 500 and 1000 ms: the first pass starts two, then one batch per wait
    assert!((2..=8).contains(&n), "{n} starts in two seconds");
}
