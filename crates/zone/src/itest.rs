//! Integration tests: the zone process against a fake world (TCP), and later a fake RoF2 client
//! (UDP). Expected bytes come from the C++ (zone/worldserver.cpp, zone/zone.cpp, common/servertalk.h).

use std::time::Duration;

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
        shared_key: "testkey".into(),
        world_ip: "127.0.0.1".into(),
        world_tcp_port: world_port,
        qs_host: "127.0.0.1".into(),
        qs_port: 0,
        ..Default::default()
    };
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut s = Server::new(cfg, db, tx);
    s.store = ZoneStore { zones };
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

#[tokio::test]
async fn boot_lifecycle_against_a_fake_world() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (s, rx) = server(port, dead_db(), vec![test_zone_row()]);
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
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(0, 0, false));

    // asleep: ZoneShutdown just reports SetZone(0)
    w.send(OP_ZONE_SHUTDOWN, pod::bytes(&b)).await;
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(0, 0, false));

    // an incoming client boots the zone (dynamic), and the auth is added
    w.send(OP_ZONE_INC_CLIENT, pod::bytes(&inc)).await;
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
    assert_eq!(w.expect(OP_SET_ZONE).await, set_zone(0, 0, false));
    let code = tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("zone exits")
        .unwrap();
    assert_eq!(code, 0);
}
