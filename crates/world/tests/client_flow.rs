//! Milestone 2: a fake RoF2 client over localhost UDP, a fake loginserver and a fake zone over
//! localhost TCP: login -> character select -> name approval -> create -> enter world ->
//! zone boot -> ZoneServerInfo. Every write goes to `zz_rustworld_*` copies of the real tables
//! (CREATE TABLE ... LIKE, content rows copied), dropped afterwards even when the test fails.
//! Skips without EQEMU_SERVER_DIR or a reachable database.
// a test at the real rate (docs/adr/0005-test-clock.md)

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use eq_rof2::{EmuOp, ops as op};
use eq_stream::Connection;
use mysql_async::prelude::Queryable;
use rust_world::config::Config;
use rust_world::db::Db;
use rust_world::pod::{set_cstr, to_vec, zeroed};
use rust_world::rules::Rules;
use rust_world::structs::emu::*;
use rust_world::{World, ops, world};
use tokio::net::{TcpListener, UdpSocket};

/// A scratch table-name prefix made unique per test process (`<base><pid>_`), so two agents
/// running the tests against one database never share `zz_*` tables.
#[derive(Clone, Copy)]
struct Scratch(pub &'static str);
impl std::fmt::Display for Scratch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}_", self.0, std::process::id())
    }
}
const PREFIX: Scratch = Scratch("zz_rustworld_");
/// copied with their rows (content the flow reads)
const COPY: &[&str] = &[
    "zone",
    "start_zones",
    "starting_items",
    "char_create_combinations",
    "char_create_point_allocations",
    "skill_caps",
    "content_flags",
    "name_filter",
];
/// empty copies (what the flow writes or looks up)
const EMPTY: &[&str] = &[
    "items",
    "account",
    "character_data",
    "character_bind",
    "character_skills",
    "character_languages",
    "character_material",
    "character_leadership_abilities",
    "inventory",
    "data_buckets",
    "guild_members",
    "guilds",
    "guild_tributes",
    "tribute_levels",
    "npc_types",
    "character_pet_name",
    "account_ip",
    "group_id",
    "group_leaders",
    "instance_list",
    "instance_list_player",
    "character_instance_safereturns",
    "player_event_log_settings",
    "variables",
];

fn pool() -> Option<mysql_async::Pool> {
    let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
        eprintln!("EQEMU_SERVER_DIR not set, skipping the client flow test");
        return None;
    };
    let opts =
        eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json")).ok()?;
    Some(mysql_async::Pool::new(opts))
}

async fn drop_all(c: &mut mysql_async::Conn) {
    for t in COPY.iter().chain(EMPTY) {
        let z = format!("{PREFIX}{t}");
        assert!(z.starts_with("zz_"));
        c.query_drop(format!("DROP TABLE IF EXISTS {z}"))
            .await
            .expect("drop scratch");
    }
}

#[test]
fn login_create_enter_world() {
    rust_world::run_big_stack(async {
        let Some(pool) = pool() else { return };
        let mut c = match pool.get_conn().await {
            Ok(c) => c,
            Err(e) => eq_db_repos::conn::database_unreachable(&format!("the client flow ({e})")),
        };
        drop_all(&mut c).await;
        for t in COPY {
            c.query_drop(format!("CREATE TABLE {PREFIX}{t} LIKE {t}"))
                .await
                .unwrap();
            c.query_drop(format!("INSERT INTO {PREFIX}{t} SELECT * FROM {t}"))
                .await
                .unwrap();
        }
        for t in EMPTY {
            c.query_drop(format!("CREATE TABLE {PREFIX}{t} LIKE {t}"))
                .await
                .unwrap();
        }
        c.query_drop(format!(
            "INSERT INTO {PREFIX}items SELECT * FROM items WHERE id IN (SELECT item_id FROM starting_items)"
        ))
        .await
        .unwrap();
        let res = tokio::spawn(flow(pool.clone())).await;
        drop_all(&mut c).await;
        drop(c);
        pool.disconnect().await.ok();
        if let Err(e) = res {
            std::panic::resume_unwind(e.into_panic());
        }
    });
}

/// A RoF2 client's session (eq-stream as the client side)
struct FakeClient {
    sock: UdpSocket,
    server: SocketAddr,
    conn: Connection,
}

impl FakeClient {
    async fn connect(server: SocketAddr) -> FakeClient {
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut c = FakeClient {
            sock,
            server,
            conn: Connection::new_client(0x1234_5678, eq_clock::real::now()),
        };
        c.pump(Duration::from_millis(300)).await;
        assert_eq!(c.conn.status, eq_stream::Status::Connected);
        c
    }

    async fn pump(&mut self, d: Duration) {
        let end = eq_clock::real::now() + d;
        let mut buf = [0u8; 2048];
        loop {
            for p in self.conn.outgoing.drain(..) {
                self.sock.send_to(&p, self.server).await.unwrap();
            }
            let now = eq_clock::real::now();
            if now >= end || !self.conn.incoming.is_empty() {
                return;
            }
            if let Ok(Ok((n, _))) =
                eq_clock::real::timeout(Duration::from_millis(10), self.sock.recv_from(&mut buf))
                    .await
            {
                self.conn.process_packet(&buf[..n], eq_clock::real::now());
            }
            self.conn.tick(eq_clock::real::now());
        }
    }

    async fn send(&mut self, o: EmuOp, data: &[u8]) {
        let mut app = eq_rof2::opcodes().emu_to_eq(o).to_le_bytes().to_vec();
        app.extend_from_slice(data);
        self.conn.queue_packet(&app, eq_clock::real::now());
        self.conn.tick(eq_clock::real::now());
        self.pump(Duration::from_millis(1)).await;
    }

    /// the next application packet as (emu opcode, RoF2 bytes)
    async fn recv(&mut self) -> (EmuOp, Vec<u8>) {
        for _ in 0..300 {
            if let Some(a) = self.conn.incoming.pop_front() {
                let w = u16::from_le_bytes([a[0], a[1]]);
                return (eq_rof2::opcodes().eq_to_emu(w), a[2..].to_vec());
            }
            self.pump(Duration::from_millis(20)).await;
        }
        panic!("no packet from world");
    }

    async fn expect(&mut self, o: EmuOp) -> Vec<u8> {
        loop {
            let (g, d) = self.recv().await;
            if g == o {
                return d;
            }
        }
    }
}

async fn flow(pool: mysql_async::Pool) {
    let ls = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ls_port = ls.local_addr().unwrap().port();
    let cfg = Config::parse(&format!(
        r#"{{"server":{{"world":{{"shortname":"tst","longname":"Test World","key":"{KEY}",
        "address":"127.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
        "loginserver1":{{"host":"127.0.0.1","port":"{ls_port}","account":"a","password":"p"}}}},
        "ucs":{{"host":"127.0.0.1","port":"7778"}},
        "zones":{{"ports":{{"low":"7000","high":"7002"}}}}}}}}"#
    ))
    .unwrap();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let db = Db::with_scratch_prefix(pool.clone(), &PREFIX.to_string());
    let mut w = World::new(cfg, Rules::default(), db, tx.clone());
    w.rules.set("World:ZoneAutobootTimeoutMS", "3000", false);
    w.zone_rows = w.db.zones().await;
    assert!(!w.zone_rows.is_empty(), "zone table copied");
    w.load_char_create().await;
    assert!(
        !w.char_create.combos.is_empty(),
        "char_create_combinations copied"
    );
    w.guilds_load().await;
    w.shared_tasks_load().await;
    let combo = w.char_create.combos[0];
    let alloc = *w
        .char_create
        .allocations
        .iter()
        .find(|a| a.Index == combo.AllocationIndex)
        .expect("allocation for the first combo");
    let udp = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let udp_addr = udp.local_addr().unwrap();
    w.attach_client_socket(udp);
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(world::servertalk_server(
        l,
        KEY.as_bytes().to_vec(),
        tx.clone(),
    ));
    tokio::spawn(world::ls_client(0, "127.0.0.1".into(), ls_port, tx.clone()));
    let world = tokio::spawn(world::run(w, rx));

    // a free zone process
    let mut zone = Peer::connect(port, "Zone", KEY).await;
    zone.expect(ops::GroupIDReply).await;
    zone.send(ops::SetConnectInfo, &to_vec(&zeroed::<ServerConnectInfo>()))
        .await;
    zone.expect(ops::SetConnectInfo).await;

    // the loginserver authorises ls account 4242 with key TESTKEY123 (local network)
    let (s, _) = ls.accept().await.unwrap();
    let mut lsp = Peer::from(s);
    lsp.expect(ops::NewLSInfo).await;
    let mut ca: ClientAuth = zeroed();
    ca.loginserver_account_id = 4242;
    set_cstr(&mut ca.loginserver_name, b"local");
    set_cstr(&mut ca.account_name, b"rwtester");
    set_cstr(&mut ca.key, b"TESTKEY123");
    ca.is_client_from_local_network = 1;
    lsp.send(ops::LSClientAuth, &to_vec(&ca)).await;
    eq_clock::real::sleep(Duration::from_millis(200)).await;

    // ---- the client logs in ----
    let mut cl = FakeClient::connect(udp_addr).await;
    let mut li = vec![0u8; 464];
    li[..15].copy_from_slice(b"4242\0TESTKEY123");
    cl.send(op::OP_SendLoginInfo, &li).await;
    // the C++ send order at login
    let order = [
        op::OP_GuildsList,
        op::OP_LogServer,
        op::OP_ApproveWorld,
        op::OP_EnterWorld,
        op::OP_PostEnterWorld,
        op::OP_ExpansionInfo,
        op::OP_SendMaxCharacters,
        op::OP_SendMembership,
        op::OP_SendMembershipDetails,
        op::OP_SendCharInfo,
    ];
    let mut got = vec![];
    let mut charinfo = vec![];
    while got.len() < order.len() {
        let (o, d) = cl.recv().await;
        got.push(o);
        if o == op::OP_SendCharInfo {
            charinfo = d;
        }
    }
    assert_eq!(got, order);
    assert_eq!(&charinfo[..4], &0u32.to_le_bytes(), "no characters yet");
    // the account was created on first login
    let mut c = pool.get_conn().await.unwrap();
    let acct: Option<(u32, String)> = c
        .query_first(format!(
            "SELECT id, name FROM {PREFIX}account WHERE lsaccount_id = 4242"
        ))
        .await
        .unwrap();
    let (acct_id, acct_name) = acct.expect("account row");
    assert_eq!(acct_name, "rwtester");

    // ---- name approval, then create ----
    let name = "Rustworldtst";
    let mut na: NameApproval_Struct = zeroed();
    set_cstr(&mut na.name, name.as_bytes());
    na.race_id = combo.Race;
    na.class_id = combo.Class;
    cl.send(op::OP_ApproveName, &to_vec(&na)).await;
    assert_eq!(cl.expect(op::OP_ApproveName).await, vec![1]);
    let mut cc: eq_rof2::structs::rof2::CharCreate_Struct = eq_rof2::pod::zeroed();
    cc.race = combo.Race;
    cc.class_ = combo.Class;
    cc.deity = combo.Deity;
    cc.start_zone = combo.Zone;
    let b = alloc.BaseStats; // STR DEX AGI STA INT WIS CHA
    (cc.STR, cc.DEX, cc.AGI, cc.STA, cc.INT, cc.WIS, cc.CHA) =
        (b[0], b[1], b[2], b[3], b[4], b[5], b[6]);
    cl.send(op::OP_CharacterCreate, eq_rof2::pod::bytes(&cc))
        .await;
    let info = cl.expect(op::OP_SendCharInfo).await;
    assert_eq!(&info[..4], &1u32.to_le_bytes(), "one character");
    assert!(
        info.windows(name.len() + 1)
            .any(|x| x == [name.as_bytes(), b"\0"].concat())
    );

    // the approved name is used once: a second create without a new approval is refused, and the
    // character just made is left alone (it was replaced by a new level 1 character)
    cl.send(op::OP_CharacterCreate, eq_rof2::pod::bytes(&cc))
        .await;
    assert_eq!(cl.expect(op::OP_ApproveName).await, vec![0]);

    // ---- the rows character creation wrote ----
    let row: (u32, u32, u32, u32, u32, u32) = c
        .query_first(format!(
            "SELECT id, account_id, race, class, level, zone_id FROM {PREFIX}character_data WHERE name = '{name}'"
        ))
        .await
        .unwrap()
        .expect("character_data row");
    let (char_id, acct_of_char, race, class, level, zone_id) = row;
    assert_eq!((acct_of_char, race, level), (acct_id, combo.Race, 1));
    // upstream: the class is stored as chosen
    assert_eq!(class, { combo.Class });
    let n = |t: &str| format!("SELECT COUNT(*) FROM {PREFIX}{t} WHERE id = {char_id}");
    let binds: u32 = c.query_first(n("character_bind")).await.unwrap().unwrap();
    let skills: u32 = c.query_first(n("character_skills")).await.unwrap().unwrap();
    let langs: u32 = c
        .query_first(n("character_languages"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((binds, skills, langs), (5, 100, 28));
    let common: u32 = c
        .query_first(format!(
            "SELECT value FROM {PREFIX}character_languages WHERE id = {char_id} AND lang_id = 0"
        ))
        .await
        .unwrap()
        .unwrap();
    assert!(common > 0, "every player race speaks some Common");

    // ---- enter world: world boots the start zone on the free zone process ----
    // a new name is approved, and then a character enters the world instead of creating it
    let mut unused = na;
    set_cstr(&mut unused.name, b"Rustworldtwo");
    cl.send(op::OP_ApproveName, &to_vec(&unused)).await;
    assert_eq!(cl.expect(op::OP_ApproveName).await, vec![1]);
    let mut ew: EnterWorld_Struct = zeroed();
    set_cstr(&mut ew.name, name.as_bytes());
    cl.send(op::OP_EnterWorld, &to_vec(&ew)).await;
    cl.expect(op::OP_MOTD).await;
    let boot = zone.expect(ops::ZoneBootup).await;
    assert_eq!(u32le(&boot, 4), zone_id);
    let sz = SetZone_Struct {
        instanceid: 0,
        zoneid: zone_id,
        staticzone: 0,
    };
    zone.send(ops::SetZone, &to_vec(&sz)).await;
    let inc = zone.expect(ops::ZoneIncClient).await;
    assert_eq!(u32le(&inc, 0), zone_id);
    assert_eq!(cstr(&inc[29..93]), name.as_bytes());
    let wtz = zone.expect(ops::AcceptWorldEntrance).await;
    assert_eq!(u32le(&wtz, 0), acct_id);
    let ok = WorldToZone_Struct {
        account_id: acct_id,
        response: 1,
    };
    zone.send(ops::AcceptWorldEntrance, &to_vec(&ok)).await;
    let zsi = cl.expect(op::OP_ZoneServerInfo).await;
    assert_eq!(cstr(&zsi[..128]), b"127.0.0.1");
    assert_eq!(&zsi[128..130], &7000u16.to_le_bytes());

    // the name of the character that entered is no approved new name: a create is refused
    c.query_drop(format!(
        "UPDATE {PREFIX}character_data SET level = 30 WHERE id = {char_id}"
    ))
    .await
    .unwrap();
    cl.send(op::OP_CharacterCreate, eq_rof2::pod::bytes(&cc))
        .await;
    assert_eq!(cl.expect(op::OP_ApproveName).await, vec![0]);
    let level: Option<u32> = c
        .query_first(format!(
            "SELECT level FROM {PREFIX}character_data WHERE id = {char_id}"
        ))
        .await
        .unwrap();
    assert_eq!(level, Some(30), "the character is left alone");

    // a soft deleted character (Character:SoftDeletes) is not played by the name the delete gave it
    let gone = format!("{name}-deleted-1");
    c.query_drop(format!(
        "UPDATE {PREFIX}character_data SET name = '{gone}', deleted_at = NOW() WHERE id = {char_id}"
    ))
    .await
    .unwrap();
    let mut ew: EnterWorld_Struct = zeroed();
    set_cstr(&mut ew.name, gone.as_bytes());
    cl.send(op::OP_EnterWorld, &to_vec(&ew)).await;
    cl.pump(Duration::from_millis(1000)).await;
    assert!(
        cl.conn.status != eq_stream::Status::Connected,
        "refused as an unknown character is"
    );
    // restored in the database, it is played again
    c.query_drop(format!(
        "UPDATE {PREFIX}character_data SET name = '{name}', deleted_at = NULL WHERE id = {char_id}"
    ))
    .await
    .unwrap();
    let mut cl = FakeClient::connect(udp_addr).await;
    cl.send(op::OP_SendLoginInfo, &li).await;
    cl.expect(op::OP_SendCharInfo).await;
    set_cstr(&mut ew.name, name.as_bytes());
    cl.send(op::OP_EnterWorld, &to_vec(&ew)).await;
    cl.expect(op::OP_MOTD).await;
    // the zone never answers AcceptWorldEntrance (it went to sleep): the client is not left waiting
    zone.expect(ops::AcceptWorldEntrance).await;
    cl.expect(op::OP_ZoneUnavail).await;

    world.abort();
}
