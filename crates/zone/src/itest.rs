//! Integration tests: the zone process against a fake world (TCP), and later a fake RoF2 client
//! (UDP). Expected bytes come from the C++ (zone/worldserver.cpp, zone/zone.cpp, common/servertalk.h).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eq_db_repos::tables::zone::Zone as ZoneRow;
use eq_servertalk::{FrameReader, MESSAGE, frame, message, parse_message};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::config::Config;
use crate::db::Db;
use crate::pod;
use crate::servertalk::*;
use crate::structs::emu::*;
use crate::zone_store::ZoneStore;
use crate::{Server, serve};

pub struct FakeWorld {
    pub sock: TcpStream,
    rd: FrameReader,
    queued: Vec<(u8, Vec<u8>)>,
}

impl FakeWorld {
    pub async fn accept(l: &TcpListener) -> FakeWorld {
        let (sock, _) = tokio::time::timeout(Duration::from_secs(10), l.accept())
            .await
            .expect("zone connects to world")
            .unwrap();
        FakeWorld {
            sock,
            rd: FrameReader::default(),
            queued: vec![],
        }
    }

    pub async fn frame(&mut self) -> (u8, Vec<u8>) {
        let mut buf = vec![0u8; 65536];
        loop {
            if !self.queued.is_empty() {
                return self.queued.remove(0);
            }
            let n = tokio::time::timeout(Duration::from_secs(10), self.sock.read(&mut buf))
                .await
                .expect("frame from zone")
                .unwrap();
            assert!(n > 0, "zone closed the world link");
            self.queued.extend(self.rd.push(&buf[..n]).unwrap());
        }
    }

    /// The next message, skipping keepalive-type frames that are not messages.
    pub async fn msg(&mut self) -> (u16, Vec<u8>) {
        loop {
            let (k, p) = self.frame().await;
            if k == MESSAGE {
                let (op, d) = parse_message(&p).expect("well formed message");
                return (op, d.to_vec());
            }
        }
    }

    /// The next message with this opcode (others are returned in order when `strict`).
    pub async fn expect(&mut self, op: u16) -> Vec<u8> {
        let (got, d) = self.msg().await;
        assert_eq!(got, op, "opcode from zone: got {got:#06x}, want {op:#06x}");
        d
    }

    pub async fn send(&mut self, op: u16, d: &[u8]) {
        self.sock.write_all(&message(op, d)).await.unwrap();
    }

    /// The next message with this opcode, skipping the others.
    pub async fn expect_any(&mut self, op: u16) -> Vec<u8> {
        loop {
            let (got, d) = self.msg().await;
            if got == op {
                return d;
            }
        }
    }
}

/// A Db whose every query fails at once: the zone sees empty results, as the C++ does when a
/// query fails.
pub fn dead_db() -> Db {
    Db::none()
}

pub fn test_zone_row() -> ZoneRow {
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

/// Runs `f` on a thread with a `bytes` stack (the Windows main thread has 1 MB): the guards that
/// keep the fake-client flows from needing more than the stack the binary's callers give them.
pub fn small_stack(bytes: usize, f: fn()) {
    std::thread::Builder::new()
        .name(
            std::thread::current()
                .name()
                .unwrap_or("stack-guard")
                .to_string(),
        )
        .stack_size(bytes)
        .spawn(f)
        .unwrap()
        .join()
        .expect("the flow overflowed or failed on a small stack");
}

/// A server whose world link goes to `world_port`, with `zones` as its zone table.
pub fn server(
    world_port: u16,
    db: Db,
    zones: Vec<ZoneRow>,
) -> (
    Server,
    tokio::sync::mpsc::UnboundedReceiver<(&'static str, LinkEvent)>,
) {
    let cfg = Config {
        quest_watch: false,
        shared_key: "testkey".into(),
        world_ip: "127.0.0.1".into(),
        world_tcp_port: world_port,
        qs_host: "127.0.0.1".into(),
        qs_port: 0,
        bind_address: "127.0.0.1".into(),
        ..Default::default()
    };
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut s = Server::new(cfg, db, tx);
    // saves run inline, so a test reads the rows as soon as a handler returns
    s.writer.set_sync(true);
    s.store = ZoneStore { zones, hooks: None };
    s.launcher_name = "NONE".into();
    s.launched_name = "dynamic_test".into();
    // queryserv is off in these tests (no listener)
    s.rules.set("Logging:PlayerEventsQSProcess", "false");
    // the local server's value (the ruletypes.h default true would end the process)
    s.rules.set("Zone:KillProcessOnDynamicShutdown", "false");
    (s, rx)
}

fn set_zone(zone_id: u32, instance_id: u16, is_static: bool) -> Vec<u8> {
    let mut z: SetZone_Struct = pod::zeroed();
    z.zoneid = zone_id;
    z.instanceid = instance_id;
    z.staticzone = is_static as u8;
    pod::to_vec(&z)
}

/// An idle zone asks world before it shuts down: somebody world sent meanwhile keeps it up, an admission
/// never used does not keep it up for ever, a silent world is not waited for, and a forced shutdown does
/// not wait for anyone.
#[tokio::test]
async fn an_idle_zone_asks_world_before_it_shuts_down() {
    let (mut s, _rx) = server(1, dead_db(), vec![test_zone_row()]);
    s.skip_npc_load = true;
    let (tx, mut out) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    s.world.on_event(&LinkEvent::Connected(tx));
    // the ServerOP_ZoneEnding states sent since the last call
    let mut told = move || {
        let mut v = vec![];
        while let Ok(f) = out.try_recv() {
            let (op, d) = parse_message(&f[5..]).unwrap();
            if op == OP_ZONE_ENDING {
                v.push(d[0]);
            }
        }
        v
    };
    async fn idle(s: &mut Server) -> bool {
        s.zone.as_mut().unwrap().autoshutdown_timer.trigger();
        s.zone_process().await
    }
    async fn from_world(s: &mut Server, op: u16, d: &[u8]) {
        s.world_handle_message(op, d);
        s.run_deferred().await;
    }
    let mut client: ServerZoneIncomingClient_Struct = pod::zeroed();
    client.zoneid = 2;
    client.lsid = 5;

    // a zone that never ran boots for an incoming client, as in C++
    from_world(&mut s, OP_ZONE_INC_CLIENT, pod::bytes(&client)).await;
    assert!(s.zone.is_some());
    s.zone_destroy();
    told();

    // an accepted zone-to-zone request starts the countdown again: nothing is asked
    s.zone_bootup(2, 0, false).await;
    let mut ztz: ZoneToZone_Struct = pod::zeroed();
    ztz.current_zone_id = 3;
    ztz.requested_zone_id = 2;
    s.zone.as_mut().unwrap().autoshutdown_timer.trigger();
    from_world(&mut s, OP_ZONE_TO_ZONE_REQUEST, pod::bytes(&ztz)).await;
    assert!(s.zone_process().await);
    assert!(told().is_empty());

    // one accepted while the zone asks: it says it stays, and the echo does not end it
    assert!(idle(&mut s).await);
    assert_eq!(told(), [1]);
    from_world(&mut s, OP_ZONE_TO_ZONE_REQUEST, pod::bytes(&ztz)).await;
    assert_eq!(told(), [0]);
    from_world(&mut s, OP_ZONE_ENDING, &[1]).await;
    assert!(s.zone.is_some());

    // world sent someone before it heard that the zone is ending: the zone stays
    assert!(idle(&mut s).await);
    assert_eq!(told(), [1]);
    from_world(&mut s, OP_ZONE_INC_CLIENT, pod::bytes(&client)).await;
    from_world(&mut s, OP_ZONE_ENDING, &[1]).await;
    assert!(s.zone.is_some());
    assert_eq!(told(), [0]);

    // the admission is never used: the zone does not ask while it lasts, and sleeps once it expired
    assert!(idle(&mut s).await);
    assert!(told().is_empty());
    for _ in 0..2 {
        let z = s.zone.as_mut().unwrap();
        z.clientauth_timer.trigger();
        z.process_auth();
    }
    assert!(idle(&mut s).await);
    assert_eq!(told(), [1]);
    from_world(&mut s, OP_ZONE_ENDING, &[1]).await;
    assert!(s.zone.is_none());

    // the admission is used and its client gone: the entry is still in the list, and the zone sleeps
    s.zone_bootup(2, 0, false).await;
    from_world(&mut s, OP_ZONE_INC_CLIENT, pod::bytes(&client)).await;
    told();
    assert!(s.zone.as_mut().unwrap().get_auth(b"").is_some());
    // (while another one is still on the way it does not)
    let mut other = client;
    other.lsid = 6;
    from_world(&mut s, OP_ZONE_INC_CLIENT, pod::bytes(&other)).await;
    assert!(idle(&mut s).await);
    assert!(told().is_empty());
    s.zone.as_mut().unwrap().remove_auth_lsid(6);
    assert!(idle(&mut s).await);
    assert_eq!(told(), [1]);
    from_world(&mut s, OP_ZONE_ENDING, &[1]).await;
    assert!(s.zone.is_none());

    // no answer: the zone does not wait for ever
    s.zone_bootup(2, 0, false).await;
    told();
    assert!(idle(&mut s).await);
    let asked = |secs| Instant::now().checked_sub(Duration::from_secs(secs));
    s.zone.as_mut().unwrap().retiring = asked(9);
    assert!(s.zone_process().await);
    s.zone.as_mut().unwrap().retiring = asked(10);
    assert!(!s.zone_process().await);
    s.zone_shutdown(false).await;
    // an echo after that limit does not end the zone booted since
    s.zone_bootup(2, 0, false).await;
    from_world(&mut s, OP_ZONE_ENDING, &[1]).await;
    assert!(s.zone.is_some());
    s.zone_shutdown(false).await;

    // #zoneshutdown and the like end at once, and say so before the zone is gone
    s.zone_bootup(2, 0, false).await;
    from_world(&mut s, OP_ZONE_INC_CLIENT, pod::bytes(&client)).await;
    told();
    s.zone_shutdown(false).await;
    assert!(s.zone.is_none());
    assert_eq!(told(), [1]);

    // world sent this before it heard: the zone it was for is gone, and world may have booted it in
    // another process by now (C++ boots it here again)
    from_world(&mut s, OP_ZONE_INC_CLIENT, pod::bytes(&client)).await;
    assert!(s.zone.is_none());
}

#[tokio::test]
async fn boot_lifecycle_against_a_fake_world() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (mut s, rx) = server(port, dead_db(), vec![test_zone_row()]);
    s.skip_npc_load = true;
    let task = tokio::spawn(serve(s, rx, ".".into(), 0));
    let mut w = FakeWorld::accept(&l).await;

    // ServertalkClient::SendHandshake: downgrade handshake "Zone\0<key>\0"
    assert_eq!(w.frame().await, (4, b"Zone\0testkey\0".to_vec()));
    // WorldServer::OnConnected, asleep: SetLaunchName, SetConnectInfo, SetZone(0), LSZoneBoot
    let ln = w.expect(OP_SET_LAUNCH_NAME).await;
    assert_eq!(ln.len(), 48);
    assert_eq!(&ln[..5], b"NONE\0");
    assert_eq!(&ln[32..45], b"dynamic_test\0");
    let sci = w.expect(OP_SET_CONNECT_INFO).await;
    assert_eq!(sci.len(), 506);
    let sci: ServerConnectInfo = pod::read(&sci).unwrap();
    assert_eq!({ sci.port }, 0);
    assert_eq!({ sci.process_id }, std::process::id());
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(0, 0, false));
    assert_eq!(w.expect(OP_LS_ZONE_BOOT).await.len(), 37);

    // world assigns the port
    let mut a: ServerConnectInfo = pod::zeroed();
    a.port = 7999;
    w.send(OP_SET_CONNECT_INFO, pod::bytes(&a)).await;

    // ServerOP_ZoneBootup (dynamic): SetZone(2), GetWorldTime, UCSServerStatusRequest
    let mut b: ServerZoneStateChange_Struct = pod::zeroed();
    b.zone_server_id = 11;
    b.zone_id = 2;
    w.send(OP_ZONE_BOOTUP, pod::bytes(&b)).await;
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(2, 0, false));
    assert_eq!(w.expect(OP_GET_WORLD_TIME).await, vec![0]);
    // UCSServerStatus_Struct {available 0, port 7999, unused 0}
    assert_eq!(
        w.expect(OP_UCS_SERVER_STATUS_REQUEST).await,
        vec![0, 0x3f, 0x1f, 0, 0]
    );

    // a second bootup for another zone: SetZone again and a "Bootup Failed" emote to the admin
    let mut b2 = b;
    b2.zone_id = 3;
    pod::strn0cpy(&mut b2.admin_name, b"Gm");
    w.send(OP_ZONE_BOOTUP, pod::bytes(&b2)).await;
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(2, 0, false));
    let em = w.expect(OP_EMOTE_MESSAGE).await;
    assert_eq!(&em[..3], b"Gm\0");
    let text = String::from_utf8_lossy(&em[74..]).to_string();
    assert!(text.starts_with("Zone Bootup Failed | PID ("), "{text}");
    assert!(
        text.ends_with(") North Qeynos (2) Already running\0"),
        "{text}"
    );

    // ServerOP_ZoneIncClient for this zone: SetZone, the auth is stored
    let mut inc: ServerZoneIncomingClient_Struct = pod::zeroed();
    inc.zoneid = 2;
    inc.lsid = 5;
    pod::strn0cpy(&mut inc.charname, b"Testchar");
    w.send(OP_ZONE_INC_CLIENT, pod::bytes(&inc)).await;
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(2, 0, false));
    // wrong size is ignored (the C++ logs and breaks)
    w.send(OP_ZONE_INC_CLIENT, &[1, 2, 3]).await;

    // ServerOP_AcceptWorldEntrance: response 1 (not full)
    let mut wtz: WorldToZone_Struct = pod::zeroed();
    wtz.account_id = 9;
    w.send(OP_ACCEPT_WORLD_ENTRANCE, pod::bytes(&wtz)).await;
    assert_eq!(
        w.expect(OP_ACCEPT_WORLD_ENTRANCE).await,
        vec![9, 0, 0, 0, 1]
    );

    // ServerOP_ZoneToZoneRequest for a client coming here: response 1, sent back
    let mut ztz: ZoneToZone_Struct = pod::zeroed();
    ztz.requested_zone_id = 2;
    ztz.current_zone_id = 50;
    w.send(OP_ZONE_TO_ZONE_REQUEST, pod::bytes(&ztz)).await;
    let back: ZoneToZone_Struct = pod::read(&w.expect(OP_ZONE_TO_ZONE_REQUEST).await).unwrap();
    assert_eq!(back.response, 1);

    // ServerOP_ZoneShutdown: emote "Zone Shutdown | ...", then ~Zone sends SetZone(0)
    w.send(OP_ZONE_SHUTDOWN, pod::bytes(&b)).await;
    let em = w.expect(OP_EMOTE_MESSAGE).await;
    assert!(String::from_utf8_lossy(&em[74..]).starts_with("Zone Shutdown | PID ("));
    assert_eq!(w.expect(OP_ZONE_ENDING).await, vec![1]);
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(0, 0, false));

    // asleep: ZoneShutdown just reports SetZone(0)
    w.send(OP_ZONE_SHUTDOWN, pod::bytes(&b)).await;
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(0, 0, false));

    // after a shutdown an incoming client is ignored (C++ boots the zone here), only a
    // ZoneBootup brings it back
    w.send(OP_ZONE_INC_CLIENT, pod::bytes(&inc)).await;
    w.send(OP_ZONE_SHUTDOWN, pod::bytes(&b)).await;
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(0, 0, false));
    w.send(OP_ZONE_BOOTUP, pod::bytes(&b)).await;
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(2, 0, false));
    assert_eq!(w.expect(OP_GET_WORLD_TIME).await, vec![0]);
    w.expect(OP_UCS_SERVER_STATUS_REQUEST).await;

    // garbage and unknown opcodes never stop the zone
    w.send(OP_SYNC_WORLD_TIME, &[1]).await;
    w.send(0x7777, &[0; 3]).await;
    w.sock.write_all(&frame(MESSAGE, &[1, 0])).await.unwrap();

    // world reconnect: a dropped link is redialed and OnConnected runs again (zone loaded now)
    drop(w);
    let mut w = FakeWorld::accept(&l).await;
    assert_eq!(w.frame().await.0, 4);
    w.expect(OP_SET_LAUNCH_NAME).await;
    let sci: ServerConnectInfo = pod::read(&w.expect(OP_SET_CONNECT_INFO).await).unwrap();
    assert_eq!({ sci.port }, 7999);
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(2, 0, false));
    let em = w.expect(OP_EMOTE_MESSAGE).await;
    assert!(String::from_utf8_lossy(&em[74..]).starts_with("Zone Connected | PID ("));
    assert_eq!(w.expect(OP_GET_WORLD_TIME).await, vec![0]);
    w.expect(OP_LS_ZONE_BOOT).await;

    // ServerOP_ShutdownAll ends the process
    w.send(OP_SHUTDOWN_ALL, &[0]).await;
    assert_eq!(w.expect(OP_ZONE_ENDING).await, vec![2]);
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(0, 0, false));
    let code = tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("zone exits")
        .unwrap();
    assert_eq!(code, 0);
}
/// A zone whose assigned port is taken gives it back: it asks world for another port and binds that one
/// (it stayed up without a socket while world sent clients to the dead port).
#[tokio::test]
async fn a_port_that_cannot_be_bound_is_given_back() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (mut s, rx) = server(port, dead_db(), vec![test_zone_row()]);
    s.skip_npc_load = true;
    let task = tokio::spawn(serve(s, rx, ".".into(), 0));
    let mut w = FakeWorld::accept(&l).await;
    w.frame().await;
    w.expect_any(OP_SET_CONNECT_INFO).await;

    // world assigns a port that something else holds
    let taken = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut a: ServerConnectInfo = pod::zeroed();
    a.port = taken.local_addr().unwrap().port();
    w.send(OP_SET_CONNECT_INFO, pod::bytes(&a)).await;
    // the zone asks again, without a port
    let again = w.expect_any(OP_SET_CONNECT_INFO).await;
    let again: ServerConnectInfo = pod::read(&again).unwrap();
    assert_eq!({ again.port }, 0);

    // the next port is free: the zone binds it
    let free = {
        let u = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        u.local_addr().unwrap().port()
    };
    a.port = free;
    w.send(OP_SET_CONNECT_INFO, pod::bytes(&a)).await;
    let mut bound = false;
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if tokio::net::UdpSocket::bind(("127.0.0.1", free))
            .await
            .is_err()
        {
            bound = true;
            break;
        }
    }
    assert!(bound, "the zone did not bind the second port");
    task.abort();
}

// ---- database-backed tests: scratch copies of the real tables -------------------------------

/// A scratch table-name prefix made unique per test process (`<base><pid>_`), so two agents
/// running the tests against one database never share `zz_*` tables.
#[derive(Clone, Copy)]
pub struct Scratch(pub &'static str);
impl std::fmt::Display for Scratch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}_", self.0, std::process::id())
    }
}
pub const PREFIX: Scratch = Scratch("zz_rustzone_");
pub(crate) static DB_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// True when EQEMU_SERVER_DIR has the map file of `zone` (`maps/base/<zone>.map`). A test that needs the
/// zone's geometry skips without it, saying why: the database alone is not enough for it.
pub fn has_map(zone: &str) -> bool {
    let found = std::env::var("EQEMU_SERVER_DIR").is_ok_and(|d| {
        std::path::Path::new(&d)
            .join("maps")
            .join("base")
            .join(format!("{zone}.map"))
            .is_file()
    });
    if !found {
        eprintln!("no maps/base/{zone}.map under EQEMU_SERVER_DIR, skipping the test");
    }
    found
}

/// The pool for EQEMU_SERVER_DIR's database, or None (the test then skips, saying why).
pub async fn db_pool() -> Option<mysql_async::Pool> {
    let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
        eprintln!("EQEMU_SERVER_DIR not set, skipping database test");
        return None;
    };
    let cfg = match Config::load(std::path::Path::new(&dir)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}, skipping database test");
            return None;
        }
    };
    let pool = Db::connect(&cfg.db).pool?;
    match pool.get_conn().await {
        Ok(_) => Some(pool),
        // EQEMU_SERVER_DIR names the server: a database that does not answer is a failure, not a skip
        Err(e) => eq_db_repos::conn::database_unreachable(&format!("database test ({e})")),
    }
}

/// `db`'s scratch tables through a pool of one connection, the smallest the config allows.
pub fn pool_of_one(db: &Db) -> Db {
    let dir = std::env::var("EQEMU_SERVER_DIR").expect("a database test");
    let mut c = Config::load(std::path::Path::new(&dir))
        .expect("eqemu_config.json")
        .db;
    (c.pool_min, c.pool_max) = (1, 1);
    Db::with_prefix(Db::connect(&c).pool.expect("a pool"), &db.bare(""))
        .with_opts(Db::connect_opts(&c))
}

/// What the proxy of [`db_through_proxy`] does to the network.
#[derive(Default)]
pub struct Faults {
    /// the next COMMIT reaches the server, and its connection closes before the reply is passed back
    pub lose_commit_reply: AtomicBool,
    /// as `lose_commit_reply`, for the next packet to the server that holds these bytes
    pub lose_reply_to: std::sync::Mutex<Option<&'static str>>,
    /// the next packet to the server that holds these bytes is not passed on, and its connection closes
    pub cut_before: std::sync::Mutex<Option<&'static str>>,
    /// once a reply was lost or a packet cut, the server is `down`
    pub down_after_loss: AtomicBool,
    /// nothing is passed on any more, and every connection stays open (a host that went silent)
    pub silent: AtomicBool,
    /// the server is down: connections close at their next use, new ones at once
    pub down: AtomicBool,
}

/// A database server that takes no more connections: error `first` (1040: max_connections) to the first
/// `n`, then 1045. No server is needed. Also counts the connections asked for.
pub async fn full_db(first: u16, n: usize) -> (Db, Arc<std::sync::atomic::AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cfg = crate::config::DbCfg {
        host: "127.0.0.1".into(),
        port: listener.local_addr().unwrap().port(),
        ..Default::default()
    };
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let code = if count.fetch_add(1, Ordering::SeqCst) < n {
                first
            } else {
                1045
            };
            // an error packet in place of the greeting, as MariaDB sends 1040
            let mut body = vec![0xFF];
            body.extend_from_slice(&code.to_le_bytes());
            body.extend_from_slice(b"refused");
            let mut packet = vec![body.len() as u8, 0, 0, 0];
            packet.extend(body);
            client.write_all(&packet).await.ok();
        }
    });
    (Db::connect(&cfg), asked)
}

/// `db`'s scratch tables reached through a proxy that can fail as a network does.
pub async fn db_through_proxy(db: &Db) -> (Db, Arc<Faults>) {
    let dir = std::env::var("EQEMU_SERVER_DIR").expect("a database test");
    let mut cfg = Config::load(std::path::Path::new(&dir))
        .expect("eqemu_config.json")
        .db;
    let server = (cfg.host.clone(), cfg.port);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    (cfg.host, cfg.port) = ("127.0.0.1".into(), listener.local_addr().unwrap().port());
    let faults = Arc::new(Faults::default());
    let f = faults.clone();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let (server, f) = (server.clone(), f.clone());
            tokio::spawn(async move {
                let Ok(mut db) = TcpStream::connect((server.0.as_str(), server.1)).await else {
                    return;
                };
                if f.down.load(Ordering::SeqCst) {
                    return;
                }
                let (mut cr, mut cw) = client.split();
                let (mut sr, mut sw) = db.split();
                let (mut up, mut down) = ([0u8; 4096], [0u8; 4096]);
                let mut lose = false;
                loop {
                    let (buf, n, to_server) = tokio::select! {
                        n = cr.read(&mut up) => (&up, n, true),
                        n = sr.read(&mut down) => (&down, n, false),
                    };
                    let Ok(n @ 1..) = n else { return };
                    if f.down.load(Ordering::SeqCst) {
                        return;
                    }
                    if f.silent.load(Ordering::SeqCst) {
                        std::future::pending::<()>().await;
                    }
                    let sent = if to_server {
                        let has =
                            |w: &mut &str| buf[..n].windows(w.len()).any(|b| b == w.as_bytes());
                        if f.cut_before.lock().unwrap().take_if(has).is_some() {
                            if f.down_after_loss.load(Ordering::SeqCst) {
                                f.down.store(true, Ordering::SeqCst);
                            }
                            return;
                        }
                        lose |= buf[..n].windows(6).any(|w| w == b"COMMIT")
                            && f.lose_commit_reply.swap(false, Ordering::SeqCst);
                        lose |= f
                            .lose_reply_to
                            .lock()
                            .unwrap()
                            .take_if(|w| buf[..n].windows(w.len()).any(|b| b == w.as_bytes()))
                            .is_some();
                        sw.write_all(&buf[..n]).await
                    } else if lose {
                        if f.down_after_loss.load(Ordering::SeqCst) {
                            f.down.store(true, Ordering::SeqCst);
                        }
                        return;
                    } else {
                        cw.write_all(&buf[..n]).await
                    };
                    if sent.is_err() {
                        return;
                    }
                }
            });
        }
    });
    // the driver would leave the proxy for the server's unix socket when both are on this machine
    let opts: mysql_async::Opts = mysql_async::OptsBuilder::from_opts(Db::connect_opts(&cfg))
        .prefer_socket(false)
        .into();
    let through =
        Db::with_prefix(mysql_async::Pool::new(opts.clone()), &db.bare("")).with_opts(opts);
    (through, faults)
}

/// Scratch copies `<PREFIX><table>` (CREATE TABLE ... LIKE), each filled from the real table
/// with `INSERT ... SELECT * ... <filter>` (filter "" = empty copy, "*" = every row). The copies
/// are dropped after `body`, even when it panics.
pub async fn with_scratch<F, Fut>(tables: &[(&str, &str)], body: F)
where
    F: FnOnce(Db) -> Fut,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    with_scratch_at(PREFIX, tables, body).await
}

/// with_scratch with another `zz_rust*_` prefix.
pub async fn with_scratch_at<F, Fut>(prefix: Scratch, tables: &[(&str, &str)], body: F)
where
    F: FnOnce(Db) -> Fut,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    use mysql_async::prelude::Queryable;
    let prefix = prefix.to_string();
    let prefix = prefix.as_str();
    let _g = DB_LOCK.lock().await;
    let Some(pool) = db_pool().await else { return };
    let mut c = pool.get_conn().await.unwrap();
    for (t, filter) in tables {
        let z = format!("{prefix}{t}");
        c.query_drop(format!("DROP TABLE IF EXISTS {z}"))
            .await
            .unwrap();
        c.query_drop(format!("CREATE TABLE {z} LIKE {t}"))
            .await
            .unwrap();
        match *filter {
            "" => {}
            "*" => c
                .query_drop(format!("INSERT INTO {z} SELECT * FROM {t}"))
                .await
                .unwrap(),
            f => c
                .query_drop(format!("INSERT INTO {z} SELECT * FROM {t} WHERE {f}"))
                .await
                .unwrap(),
        }
    }
    // the copy of a real account may be a GM account that cannot be hurt, flies or hides (the tests
    // fight, die and walk on the ground)
    if tables.iter().any(|(t, _)| *t == "account") {
        c.query_drop(format!(
            "UPDATE {prefix}account SET invulnerable = 0, gmspeed = 0, flymode = 0, hideme = 0, revoked = 0"
        ))
        .await
        .unwrap();
    }
    // with the options too: the quest thread's data calls open a pool of their own (a connection
    // made on one runtime hangs when another one drives it)
    let mut db = Db::with_prefix(pool.clone(), prefix);
    if let Ok(dir) = std::env::var("EQEMU_SERVER_DIR")
        && let Ok(cfg) = Config::load(std::path::Path::new(&dir))
    {
        db = db.with_opts(Db::connect_opts(&cfg.db));
    }
    let res = tokio::spawn(body(db)).await;
    for (t, _) in tables {
        let z = format!("{prefix}{t}");
        assert!(z.starts_with(prefix));
        c.query_drop(format!("DROP TABLE IF EXISTS {z}"))
            .await
            .expect("drop scratch table");
    }
    drop(c);
    pool.disconnect().await.ok();
    if let Err(e) = res {
        std::panic::resume_unwind(e.into_panic());
    }
}

/// The characters (and their accounts) the integration tests run with, made in the scratch tables by
/// [`seed_test_characters`] instead of copied from the first rows of the real ones: a test does not depend on what
/// the database holds (a GM account, a character that is somewhere else, none at all).
const TEST_CHARACTERS: [(u32, &str, u32); 3] = [
    (9_100_001, "Zztestalpha", 9_100_001),
    (9_100_002, "Zztestbeta", 9_100_002),
    (9_100_003, "Zztestgamma", 9_100_003),
];

/// Test character `n` (0 ..= 2): (character id, name, account id).
pub fn test_character(n: usize) -> (u32, String, u32) {
    let (id, name, account) = TEST_CHARACTERS[n];
    (id, name.to_string(), account)
}

/// The `character_data` and `account` rows of the first `n` test characters, in the scratch copies of those tables (the
/// test lists them as empty copies: `("character_data", "")`, `("account", "")`); every other column has its default.
pub async fn seed_test_characters(db: &Db, n: usize) {
    use mysql_async::prelude::Queryable;
    let mut conn = db.conn().await.unwrap();
    let account = db.t("account");
    let character = db.t("character_data");
    for (id, name, acct) in TEST_CHARACTERS.iter().take(n) {
        conn.query_drop(format!(
            "INSERT INTO {account} (id, name, status, time_creation) VALUES ({acct}, 'zzacct{acct}', 0, 1000)"
        ))
        .await
        .unwrap();
        conn.query_drop(format!(
            "INSERT INTO {character} (id, account_id, name, level, class, race) VALUES ({id}, {acct}, '{name}', 1, 1, 1)"
        ))
        .await
        .unwrap();
    }
}

/// The tables startup and Zone::Init read, copied whole (rules, variables, zones, content flags).
pub const BOOT_TABLES: &[(&str, &str)] = &[
    ("rule_sets", "*"),
    ("rule_values", "*"),
    ("variables", "*"),
    ("zone", "*"),
    ("zone_points", "*"),
    ("content_flags", "*"),
    ("instance_list", "never_expires = 1 AND is_global = 1"),
    // the spawn tables Zone::Init reads (empty: no NPCs)
    ("spawn2", ""),
    ("spawngroup", ""),
    ("spawnentry", ""),
    ("npc_types", ""),
    ("npc_types_tint", ""),
    ("spawn2_disabled", ""),
    ("spawn_conditions", ""),
    ("spawn_condition_values", ""),
    ("spawn_events", ""),
    ("respawn_times", ""),
    ("grid", ""),
    ("grid_entries", ""),
    // read by startup, which fails without it (empty: no spells)
    ("spells_new", ""),
];

#[tokio::test]
async fn zone_data_from_the_database() {
    with_scratch(BOOT_TABLES, |db| async move {
        use eq_db_repos::tables::zone_points::ZonePoints as Zp;
        use mysql_async::prelude::Queryable;
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        assert!(s.startup().await);
        // the local server's rules come from the copy, not the ruletypes.h defaults
        let mut c = db.conn().await.unwrap();
        let v: Option<String> = c
            .query_first(format!(
                "SELECT rule_value FROM {PREFIX}rule_values WHERE ruleset_id = 1 AND rule_name = 'Zone:AutoShutdownDelay'"
            ))
            .await
            .unwrap();
        if let Some(v) = v {
            assert_eq!(s.rules.i("Zone:AutoShutdownDelay"), crate::strings::to_int(&v));
        }
        // boot North Qeynos (a stock PEQ zone with zone points)
        let zid = ("qeynos2".to_string(), s.store.zone_id("qeynos2"));
        assert_ne!(zid.1, 0, "qeynos2 is in the zone table");
        assert!(s.zone_bootup(zid.1, 0, false).await);
        let z = s.zone.as_ref().unwrap();
        let row = s.store.zone_with_fallback(&s.rules, zid.1, 0).unwrap().clone();
        assert_eq!(z.short_name, zid.0);
        assert_eq!(z.safe_points, [row.safe_x, row.safe_y, row.safe_z, row.safe_heading]);
        let n = z.new_zone_packet(b"Tester");
        assert_eq!(n.len(), 740);
        let nz: NewZone_Struct = pod::read(&n).unwrap();
        assert_eq!(({ nz.safe_x }, { nz.safe_y }, { nz.safe_z }), (row.safe_x, row.safe_y, row.safe_z));
        assert_eq!({ nz.zone_id } as i32, row.zoneidnumber);
        assert_eq!({ nz.gravity }, row.gravity);
        assert_eq!(nz.ztype, row.ztype);
        assert_eq!(pod::cstr(&nz.zone_long_name), eq_db_repos::latin1_encode(&row.long_name));
        // the zone points the C++ query returns (non virtual), in `number` order
        let crit = s.content.filter_criteria();
        let rows: Vec<Zp> = db
            .repo::<Zp>()
            .get_where(&mut c, &format!("zone = '{}' AND (version = 0 OR version = -1) {crit} ORDER BY number", zid.0))
            .await
            .unwrap();
        let real: Vec<_> = rows.iter().filter(|r| r.is_virtual == 0).collect();
        assert_eq!(z.zone_point_list.len(), real.len());
        assert!(!real.is_empty());
        let zp = z.zone_points_packet(0x40);
        let n_rof2 = real.iter().filter(|r| r.client_version_mask & 0x40 != 0).count();
        assert_eq!(zp.len(), 4 + (n_rof2 + 1) * 24);
        assert_eq!(&zp[..4], &(n_rof2 as u32).to_le_bytes());
        s.zone_shutdown(true).await;
        assert!(s.zone.is_none());
    })
    .await;
}

/// The zone version hook (Z6) that `run` attaches to the zone table is still there after `startup` read
/// the table: a fork's static instance versions are remapped on every lookup (and the hook can note them).
#[tokio::test]
async fn startup_keeps_the_zone_version_hook() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI32, Ordering};
    struct Seen(Arc<AtomicI32>);
    impl crate::hooks::ZoneHooks for Seen {
        fn zone_version(&self, _: &crate::rules::Rules, _: u32, version: i32) -> i32 {
            self.0.store(version, Ordering::Relaxed);
            version
        }
    }
    with_scratch(BOOT_TABLES, |db| async move {
        let seen = Arc::new(AtomicI32::new(-1));
        let (mut s, _rx) = server(0, db, vec![]);
        s.store.hooks = Some(Arc::new(Seen(seen.clone())));
        assert!(s.startup().await);
        let zid = s.store.zone_id("qeynos2");
        s.store.zone_with_fallback(&s.rules, zid, 77);
        assert_eq!(seen.load(Ordering::Relaxed), 77, "the hook saw the lookup");
    })
    .await;
}

/// zone/main.cpp:362: a zone whose spells cannot be read does not start; with some missing it would drop players' buffs.
#[tokio::test]
async fn a_zone_does_not_start_without_its_spells() {
    with_scratch(BOOT_TABLES, |db| async move {
        use mysql_async::prelude::Queryable;
        let t = db.t("spells_new");
        assert!(t.contains("zz_rust"), "{t}");
        let mut c = db.conn().await.unwrap();
        c.query_drop(format!("DROP TABLE IF EXISTS {t}"))
            .await
            .unwrap();
        c.query_drop(format!("CREATE TABLE {t} (id INT PRIMARY KEY)"))
            .await
            .unwrap();
        c.query_drop(format!("INSERT INTO {t} VALUES (3000)"))
            .await
            .unwrap();
        let (mut s, _rx) = server(0, db, vec![]);
        let started = s.startup().await;
        c.query_drop(format!("DROP TABLE {t}")).await.unwrap();
        assert!(!started);
    })
    .await;
}

/// An instance's content is read with the version `NpcHooks::content_version` gives, as the zone points and the
/// spawn data are: a fork's static instance (version 255) has the doors, ground spawns, objects, traps and merchant
/// lists of its template version.
#[tokio::test]
async fn zone_content_is_read_with_the_content_version() {
    struct Template;
    impl crate::npc_hooks::NpcHooks for Template {
        fn content_version(&self, _: &crate::rules::Rules, version: u16) -> u16 {
            if version == 255 { 0 } else { version }
        }
    }
    /// Refuses row 2 and keeps the instance id it is asked for.
    struct Refuse(std::sync::Mutex<Vec<(u32, u32)>>);
    impl crate::hooks::ZoneHooks for Refuse {
        fn load_ground_spawn(&self, instance_id: u32, row_id: u32) -> bool {
            self.0.lock().unwrap().push((instance_id, row_id));
            row_id != 2
        }
    }
    let mut tables = BOOT_TABLES.to_vec();
    tables.extend([
        ("doors", "zone = 'qeynos2' AND version = 0"),
        ("items", "id = 1001"),
        ("ground_spawns", ""),
        ("object", ""),
        ("object_contents", ""),
        ("traps", ""),
        ("merchantlist", ""),
    ]);
    with_scratch(&tables, |db| async move {
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        assert!(s.startup().await);
        let zid = s.store.zone_id("qeynos2");
        for (table, cols, values) in [
            (
                "ground_spawns",
                "id, zoneid, item",
                format!("1, {zid}, 1001"),
            ),
            ("object", "id, zoneid, type", format!("1, {zid}, 1")),
            ("traps", "id, zone", "1, 'qeynos2'".into()),
            (
                "npc_types",
                "id, name, merchant_id",
                "7, 'Seller', 7".into(),
            ),
            ("spawnentry", "spawngroupID, npcID", "7, 7".into()),
            ("spawn2", "id, spawngroupID, zone", "7, 7, 'qeynos2'".into()),
            (
                "merchantlist",
                "merchantid, slot, item",
                "7, 1, 1001".into(),
            ),
        ] {
            db.raw(&format!(
                "INSERT INTO {} ({cols}) VALUES ({values})",
                db.t(table)
            ))
            .await;
        }
        assert!(s.zone_bootup(zid, 0, false).await);
        let loaded = |s: &Server| {
            (
                s.entity.doors.len(),
                s.entity.objects.values().filter(|o| o.ground_spawn).count(),
                s.entity
                    .objects
                    .values()
                    .filter(|o| !o.ground_spawn)
                    .count(),
                s.traps.traps.len(),
                s.merchants.permanent.len(),
            )
        };
        let stock = loaded(&s);
        assert!(stock.0 > 0, "qeynos2 has doors");
        assert_eq!((stock.1, stock.2, stock.3, stock.4), (1, 1, 1, 1));
        for (hooked, want) in [(false, (0, 0, 0, 0, 0)), (true, stock)] {
            s.entity.doors.clear();
            s.entity.objects.clear();
            s.traps.traps.clear();
            s.merchants.permanent.clear();
            s.zone.as_mut().unwrap().instance_version = 255;
            if hooked {
                s.npc_hooks = std::sync::Arc::new(Template);
            }
            s.load_zone_doors().await;
            s.load_ground_spawns().await;
            s.load_zone_objects().await;
            s.load_traps().await;
            s.load_merchants().await;
            assert_eq!(loaded(&s), want, "hooked {hooked}");
        }
        // a script's door there takes a door id past the template's
        let mine = s.create_door("ZZDOOR", [0.0; 4], 0, 100, None).await;
        let door_id = s.entity.doors[&mine].row.doorid;
        let doors = s.entity.doors.iter();
        assert!(
            doors
                .filter(|(e, _)| **e != mine)
                .all(|(_, d)| d.row.doorid < door_id)
        );

        db.raw(&format!(
            "INSERT INTO {} (id, zoneid, item) VALUES (2, {zid}, 1001)",
            db.t("ground_spawns")
        ))
        .await;
        let refuse = std::sync::Arc::new(Refuse(Default::default()));
        s.hooks = refuse.clone();
        s.entity.objects.clear();
        s.load_ground_spawns().await;
        assert_eq!(loaded(&s).1, 1, "row 2 is refused");
        assert_eq!(*refuse.0.lock().unwrap(), [(0, 1), (0, 2)]);
    })
    .await;
}

/// Handle_Connect_OP_ZoneEntry calls each LoadCharacter* on its own: a failed potion belt (or any
/// other) query does not stop the currency reaching the profile. And Save never writes a table
/// whose load failed (fixed vs C++: the C++ would save zeros over it).
#[tokio::test]
async fn failed_character_loads_are_independent_and_never_saved() {
    // only character_currency exists: every other zz_rustzone_ character table query fails
    with_scratch(&[("character_currency", "")], |db| async move {
        use mysql_async::prelude::Queryable;
        const CID: u32 = 1_999_999;
        let mut c = db.conn().await.unwrap();
        c.query_drop(format!(
            "INSERT INTO {PREFIX}character_currency (id, platinum) VALUES ({CID}, 123)"
        ))
        .await
        .unwrap();
        let mut pp: Box<PlayerProfile_Struct> = Box::new(pod::zeroed());
        let loaded = db
            .load_character_tables(CID, &Default::default(), &mut pp)
            .await;
        assert_eq!({ pp.platinum }, 123);
        assert_eq!(loaded, (true, false));

        // a client whose currency load failed: autosave/camp must not zero the row
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        let mut cl = crate::client::Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        (cl.character_id, cl.account_id, cl.client_data_loaded) = (CID, 1, true);
        let id = s.entity.add_client(cl);
        assert!(!s.client_save(id, 0).await);
        let plat: Option<u32> = c
            .query_first(format!(
                "SELECT platinum FROM {PREFIX}character_currency WHERE id = {CID}"
            ))
            .await
            .unwrap();
        assert_eq!(plat, Some(123));
    })
    .await;
}

/// Handle_Connect_OP_ZoneEntry: `UnmemSpell(z, false)` for each gem whose spell did not load. A saved gem row with a spell the data
/// does not have is deleted; a valid one stays; a row past the gems is not looked at; with no spell data, or with a block of it
/// missing (`failed_reads`), nothing is deleted.
#[tokio::test]
async fn zone_in_deletes_the_gem_rows_of_unknown_spells() {
    with_scratch(&[("character_memmed_spells", "")], |db| async move {
        use mysql_async::prelude::Queryable;
        const CID: u32 = 1_999_998;
        let mut c = db.conn().await.unwrap();
        c.query_drop(format!(
            "INSERT INTO {PREFIX}character_memmed_spells (id, slot_id, spell_id) VALUES ({CID}, 0, 200), ({CID}, 1, 9999), ({CID}, 12, 9999)"
        ))
        .await
        .unwrap();
        let q = format!(
            "SELECT slot_id, spell_id FROM {PREFIX}character_memmed_spells WHERE id = {CID} ORDER BY slot_id"
        );
        let mut pp: Box<PlayerProfile_Struct> = Box::new(pod::zeroed());
        // no spell data: nothing is known to be invalid
        db.load_character_tables(CID, &Default::default(), &mut pp)
            .await;
        assert_eq!(c.query::<(u16, u16), _>(q.clone()).await.unwrap(), [(0, 200), (1, 9999), (12, 9999)]);
        let mut spells = crate::spell_data::Spells::default();
        spells.insert_for_test(crate::spell_data::SpellData::from_row(
            eq_db_repos::tables::spells_new::SpellsNew::default(),
            200,
        ));
        // partial spell data (a block that failed to load): the valid spells of the missing block would lose their gems
        spells.failed_reads = 1;
        db.load_character_tables(CID, &spells, &mut pp).await;
        assert_eq!(
            c.query::<(u16, u16), _>(q.clone()).await.unwrap(),
            [(0, 200), (1, 9999), (12, 9999)]
        );
        spells.failed_reads = 0;
        db.load_character_tables(CID, &spells, &mut pp).await;
        assert_eq!({ pp.mem_spells }[..2], [200, u32::MAX]);
        assert_eq!(c.query::<(u16, u16), _>(q.clone()).await.unwrap(), [(0, 200), (12, 9999)]);
    })
    .await;
}

/// Zone::Init applies the zone's timezone before LoadSpawnConditions: an event with no next time
/// gets "now + period" in zone time (here 10 EQ hours ahead) and that is what is saved.
#[tokio::test]
async fn spawn_events_use_the_zone_timezone() {
    with_scratch(BOOT_TABLES, |db| async move {
        use mysql_async::prelude::Queryable;
        let mut c = db.conn().await.unwrap();
        c.query_drop(format!(
            "UPDATE {PREFIX}zone SET timezone = 600 WHERE short_name = 'qeynos2'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "INSERT INTO {PREFIX}spawn_events (id, zone, cond_id, name, period, next_minute, next_hour, next_day, next_month, next_year, enabled, action, argument, strict) VALUES (1, 'qeynos2', 1, 'test', 60, 0, 0, 0, 0, 0, 1, 0, 0, 0)"
        ))
        .await
        .unwrap();
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        assert!(s.startup().await);
        let zid = s.store.zone_id("qeynos2");
        let t0 = crate::unix_now();
        assert!(s.zone_bootup(zid, 0, false).await);
        let t1 = crate::unix_now();
        let z = s.zone.as_ref().unwrap();
        assert_eq!(z.zone_time.timezone, 600);
        // now + 60 EQ minutes, in zone time, at either end of the boot
        let want: Vec<u8> = [t0, t1]
            .iter()
            .map(|&t| {
                let mut tod = z.zone_time.get_current_eq_time_of_day(t).unwrap();
                crate::eqtime::add_minutes(60, &mut tod);
                tod.hour
            })
            .collect();
        let got: Option<u8> = c
            .query_first(format!("SELECT next_hour FROM {PREFIX}spawn_events WHERE id = 1"))
            .await
            .unwrap();
        assert!(want.contains(&got.unwrap()), "next_hour {got:?}, want one of {want:?}");
        s.zone_shutdown(true).await;
    })
    .await;
}

/// The content filter SQL against a scratch spawn2: with CurrentExpansion -1 (all) a row with
/// min_expansion 3 loads, and for 0..=5 it loads iff min <= current <= max (-1 = no limit), content flags included.
#[tokio::test]
async fn content_filter_sql_by_expansion() {
    with_scratch(&[("spawn2", "")], |db| async move {
        use mysql_async::prelude::Queryable;
        let mut c = db.conn().await.unwrap();
        // (id, min, max, content_flags, content_flags_disabled)
        let rows = [
            (1, -1, -1, "", ""),
            (2, 3, -1, "", ""),
            (3, 0, 2, "", ""),
            (4, 3, 4, "", ""),
            (5, -1, -1, "on", ""),
            (6, -1, -1, "off", ""),
            (7, -1, -1, "", "off"),
            (8, -1, -1, "", "on"),
        ];
        for (id, min, max, f, fd) in rows {
            let (f, fd) = (if f.is_empty() { "NULL".into() } else { format!("'{f}'") }, if fd.is_empty() { "NULL".into() } else { format!("'{fd}'") });
            c.query_drop(format!(
                "INSERT INTO {PREFIX}spawn2 (id, zone, version, min_expansion, max_expansion, content_flags, content_flags_disabled) VALUES ({id}, 'zz', 0, {min}, {max}, {f}, {fd})"
            ))
            .await
            .unwrap();
        }
        let mut w = crate::content::WorldContent {
            content_flags: vec![
            eq_db_repos::tables::content_flags::ContentFlags { flag_name: "on".into(), enabled: 1, ..Default::default() },
            eq_db_repos::tables::content_flags::ContentFlags { flag_name: "off".into(), enabled: 0, ..Default::default() },
            ],
            ..Default::default()
        };
        for exp in [-1, 0, 1, 2, 3, 4, 5] {
            w.current_expansion = exp;
            let got: Vec<u32> = c
                .query(format!("SELECT id FROM {PREFIX}spawn2 WHERE TRUE {} ORDER BY id", w.filter_criteria()))
                .await
                .unwrap();
            let want: Vec<u32> = rows
                .iter()
                .filter(|(_, min, max, f, fd)| {
                    // -1 (all) is 99 in the SQL, so a row with a max_expansion is hidden then
                    // (the C++ DoesPassContentFiltering lets it through: an upstream inconsistency kept)
                    let e = if exp == -1 { 99 } else { exp };
                    (*min <= e || *min == -1)
                        && (*max >= e || *max == -1)
                        && (f.is_empty() || *f == "on")
                        && (fd.is_empty() || *fd == "off")
                })
                .map(|r| r.0)
                .collect();
            assert_eq!(got, want, "expansion {exp}");
            // the row with min_expansion 3 and no max
            assert_eq!(got.contains(&2), exp == -1 || exp >= 3, "expansion {exp}");
        }
        w.current_expansion = -1;
        let all: Vec<u32> = c
            .query(format!("SELECT id FROM {PREFIX}spawn2 WHERE TRUE {} ORDER BY id", w.filter_criteria()))
            .await
            .unwrap();
        assert_eq!(all, vec![1, 2, 5, 7]);
    })
    .await;
}

/// The zones of `rust-server` take what one of them read at start from `ContentCache`: the evolving item
/// rows each zone thread keeps for itself are part of it.
#[tokio::test]
async fn a_zone_that_takes_the_shared_content_gets_the_evolving_items() {
    let mut tables: Vec<(&str, &str)> = BOOT_TABLES.to_vec();
    tables.extend(
        crate::combat_data::CombatData::TABLES
            .into_iter()
            .chain([
                "spells_new",
                "damageshieldtypes",
                "items_evolving_details",
                "guilds",
                "guild_ranks",
                "guild_permissions",
                "guild_members",
                "guild_tributes",
            ])
            .filter(|t| !BOOT_TABLES.iter().any(|(b, _)| b == t))
            .map(|t| (t, "")),
    );
    with_scratch_at(Scratch("zz_rustzone_evo_"), &tables, |db| async move {
        use mysql_async::prelude::Queryable;
        let table = db.t("items_evolving_details");
        let mut c = db.conn().await.unwrap();
        c.query_drop(format!(
            "INSERT INTO {table} (item_evo_id, item_evolve_level, item_id, type, sub_type, required_amount) \
             VALUES (9100, 1, 9100001, 1, '1', 1000)"
        ))
        .await
        .unwrap();
        let cache = crate::host::ContentCache::with_recheck(std::time::Duration::from_secs(3600));
        let hosted = |cache: std::sync::Arc<crate::host::ContentCache>| crate::host::Hosted {
            shutdown: tokio::sync::watch::channel(false).1,
            world_link: None,
            status: crate::host::Status::new(|| {}),
            content: Some(cache),
            saves: None,
            handoffs: None,
        };
        let (mut first, _rx) = server(0, db.clone(), vec![]);
        first.hosted = Some(hosted(cache.clone()));
        assert!(first.startup().await);
        assert_eq!(crate::evolving_items::required_amount(9_100_001), 1000);
        // gone from the table: within the cache's recheck time (an hour here) the next zone still takes what
        // was read
        c.query_drop(format!("DELETE FROM {table}")).await.unwrap();
        let prefix = db.t("");
        let second = hosted(cache);
        let zone = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    assert_eq!(crate::evolving_items::required_amount(9_100_001), 0);
                    // a pool of this runtime's own, as every zone thread has
                    let pool = db_pool().await.unwrap();
                    let (mut s, _rx) = server(0, Db::with_prefix(pool, &prefix), vec![]);
                    s.hosted = Some(second);
                    assert!(s.startup().await);
                    assert_eq!(crate::evolving_items::required_amount(9_100_001), 1000);
                });
        });
        tokio::task::spawn_blocking(move || zone.join())
            .await
            .unwrap()
            .unwrap();
    })
    .await;
}

/// A door an init script makes (`eq.create_door` reads the table's doors itself) is there after the boot, and the
/// table's doors, objects and ground spawns are there once.
#[tokio::test]
async fn a_door_made_in_script_init_leaves_one_of_each_door_and_object() {
    let mut tables = BOOT_TABLES.to_vec();
    tables.extend([
        ("doors", "zone = 'qeynos2' AND version = 0"),
        ("items", "id = 1001"),
        ("ground_spawns", "zoneid = 2"),
        ("object", "zoneid = 2"),
        ("object_contents", "zoneid = 2"),
    ]);
    with_scratch(&tables, |db| async move {
        let dir = crate::quest_events_raised::write_files(&[(
            "quests/qeynos2/script_init.lua",
            "eq.create_door('ZZDOOR', 0, 0, 0, 0) eq.create_ground_object(1001, 0, 0, 0, 0)",
        )]);
        let mut stock = (0, 0);
        for scripted in [false, true] {
            let (mut s, _rx) = server(0, db.clone(), vec![]);
            if scripted {
                s.cfg.dir = dir.clone();
                s.cfg.quest_dir = "quests".into();
            }
            assert!(s.startup().await);
            assert!(s.zone_bootup(s.store.zone_id("qeynos2"), 0, false).await);
            let (doors, objects) = (s.entity.doors.len(), s.entity.objects.len());
            if scripted {
                assert_eq!((doors, objects), (stock.0 + 1, stock.1 + 1));
                let mine = s.entity.doors.values().filter(|d| d.row.name == "ZZDOOR");
                assert_eq!(mine.count(), 1);
                // a read of the table that failed or fell short is made good by the next, with no door twice
                let lost = s.entity.doors.iter().find(|(_, d)| d.row.name != "ZZDOOR");
                let lost = *lost.expect("a door of the table").0;
                s.entity.doors.remove(&lost);
                s.load_zone_doors().await;
                assert_eq!(s.entity.doors.len(), doors);
            } else {
                assert!(doors > 0 && objects > 0, "qeynos2 has doors and objects");
                stock = (doors, objects);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    })
    .await;
}
