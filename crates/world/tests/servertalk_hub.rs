//! Milestone 1: world as the servertalk hub (fake zones, launcher, UCS) and as a loginserver
//! client (fake loginserver), all on localhost ephemeral ports. Needs no database (Db::offline:
//! every query fails and is treated as "no rows", as in the C++).
// a test at the real rate (docs/adr/0005-test-clock.md)
#![allow(clippy::disallowed_methods)]

mod common;

use common::*;
use rust_world::config::Config;
use rust_world::db::{Db, ZoneRow};
use rust_world::launchers::EqlConfig;
use rust_world::ops;
use rust_world::pod::{set_cstr, size, to_vec, zeroed};
use rust_world::rules::Rules;
use rust_world::structs::emu::*;
use rust_world::{World, world};
use tokio::net::TcpListener;

fn zone_row(id: u32, name: &str) -> ZoneRow {
    ZoneRow {
        zoneidnumber: id,
        version: 0,
        short_name: name.as_bytes().to_vec(),
        long_name: format!("Long {name}").into_bytes(),
        safe_x: 0.0,
        safe_y: 0.0,
        safe_z: 0.0,
        safe_heading: 0.0,
    }
}

/// A world with no database, listening on an ephemeral servertalk port, linked to `ls_port`.
pub async fn start_world(ls_port: u16) -> (u16, tokio::task::JoinHandle<World>) {
    let cfg = Config::parse(&format!(
        r#"{{"server":{{"world":{{"shortname":"tst","longname":"Test World","key":"{KEY}",
        "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
        "loginserver1":{{"host":"127.0.0.1","port":"{ls_port}","account":"acct","password":"pw"}}}},
        "zones":{{"ports":{{"low":"7000","high":"7002"}}}}}}}}"#
    ))
    .unwrap();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut w = World::new(cfg, Rules::default(), Db::offline(), tx.clone());
    w.zone_rows = vec![zone_row(1, "qeynos"), zone_row(2, "qeynos2")];
    w.launchers.configs.insert(
        "testlauncher".into(),
        EqlConfig {
            dynamics: 2,
            zones: Default::default(),
        },
    );
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(world::servertalk_server(
        l,
        KEY.as_bytes().to_vec(),
        tx.clone(),
    ));
    tokio::spawn(world::ls_client(0, "127.0.0.1".into(), ls_port, tx));
    (port, tokio::spawn(world::run(w, rx)))
}

#[test]
fn hub_and_loginserver_link() {
    rust_world::run_big_stack(hub());
}

async fn hub() {
    let ls = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (port, world) = start_world(ls.local_addr().unwrap().port()).await;

    // ---- loginserver link: handshake, NewLSInfo, LSStatus ----
    let (s, _) = ls.accept().await.unwrap();
    let mut lsp = Peer::from(s);
    let (kind, hs) = lsp.frame(3000).await.unwrap();
    assert_eq!((kind, &hs[..]), (4, &b"World\0\0"[..]));
    let info = lsp.expect(ops::NewLSInfo).await;
    assert_eq!(info.len(), size::<LoginserverNewWorldRequest>());
    assert_eq!(cstr(&info[0..201]), b"Test World");
    assert_eq!(cstr(&info[201..251]), b"tst");
    assert_eq!(cstr(&info[251..376]), b"10.0.0.1");
    assert_eq!(cstr(&info[376..501]), b"127.0.0.1");
    assert_eq!(cstr(&info[501..532]), b"acct");
    assert_eq!(cstr(&info[563..588]), b"0.3.10");
    let st = lsp.expect(ops::LSStatus).await;
    // no zones yet: status -2, players 0, zones 0
    assert_eq!(
        st,
        [
            (-2i32).to_le_bytes(),
            0i32.to_le_bytes(),
            0i32.to_le_bytes()
        ]
        .concat()
    );

    // ---- a zone process connects: group ids, then the auto port ----
    let mut za = Peer::connect(port, "Zone", KEY).await;
    let g = za.expect(ops::GroupIDReply).await;
    assert_eq!(g, [1u32.to_le_bytes(), 1000u32.to_le_bytes()].concat());
    let mut sci: ServerConnectInfo = zeroed();
    sci.process_id = 1234;
    za.send(ops::SetConnectInfo, &to_vec(&sci)).await;
    let r = za.expect(ops::SetConnectInfo).await;
    assert_eq!(&r[500..502], &7000u16.to_le_bytes());
    // world time
    za.send(ops::GetWorldTime, &[]).await;
    assert_eq!(za.expect(ops::SyncWorldTime).await.len(), 16);
    // boot it to qeynos
    let sz = SetZone_Struct {
        instanceid: 0,
        zoneid: 1,
        staticzone: 1,
    };
    za.send(ops::SetZone, &to_vec(&sz)).await;

    // a second, free zone process
    let mut zb = Peer::connect(port, "Zone", KEY).await;
    assert_eq!(
        zb.expect(ops::GroupIDReply).await,
        [1001u32.to_le_bytes(), 2000u32.to_le_bytes()].concat()
    );

    // ---- wrong key: dropped ----
    let mut bad = Peer::connect(port, "Zone", "nope").await;
    assert!(bad.closed(2000).await);

    // ---- launcher: zone start requests for its dynamics ----
    let mut la = Peer::connect(port, "Launcher", KEY).await;
    let mut lci: LauncherConnectInfo = zeroed();
    set_cstr(&mut lci.name, b"testlauncher");
    la.send(ops::LauncherConnectInfo, &to_vec(&lci)).await;
    let r1 = la.expect(ops::LauncherZoneRequest).await;
    let r2 = la.expect(ops::LauncherZoneRequest).await;
    assert_eq!(r1.len(), 36);
    assert_eq!((r1[0], cstr(&r1[1..34])), (0, &b"dynamic_01"[..]));
    assert_eq!((r2[0], cstr(&r2[1..34])), (0, &b"dynamic_02"[..]));
    // an unknown launcher is disconnected
    let mut lb = Peer::connect(port, "Launcher", KEY).await;
    set_cstr(&mut lci.name, b"stranger");
    lb.send(ops::LauncherConnectInfo, &to_vec(&lci)).await;
    assert!(lb.closed(2000).await);

    // ---- UCS: zones hear it is available ----
    let _ucs = Peer::connect(port, "UCS", KEY).await;
    let u = za.expect(ops::UCSServerStatusReply).await;
    assert_eq!(u[0], 1);

    // ---- a character in zone A (ServerOP_ClientList), tells from zone B ----
    let mut scl: ServerClientList_Struct = zeroed();
    scl.wid = 999; // unknown: world makes a new entry and tells every zone its wid
    scl.zone = 1;
    scl.charid = 55;
    scl.AccountID = 7;
    scl.LSAccountID = 70;
    scl.level = 10;
    scl.class_ = 1;
    scl.race = 1;
    set_cstr(&mut scl.name, b"Bob");
    set_cstr(&mut scl.AccountName, b"bobacct");
    za.send(ops::ClientList, &to_vec(&scl)).await;
    let wid = zb.expect(ops::ChangeWID).await;
    assert_eq!(u32le(&wid, 0), 55);

    let mut scm: ServerChannelMessage_Struct = zeroed();
    set_cstr(&mut scm.deliverto, b"bob");
    set_cstr(&mut scm.to, b"bob");
    set_cstr(&mut scm.from, b"Alice");
    scm.chan_num = 7;
    let mut tell = to_vec(&scm);
    tell.extend_from_slice(b"hello\0");
    zb.send(ops::ChannelMessage, &tell).await;
    let got = za.expect(ops::ChannelMessage).await;
    assert_eq!(got, tell);

    // a tell to someone offline: echoed back as TellEcho/queued 3 to the sender's zone, but the
    // sender (Alice) is not in the client list, so nothing comes back
    set_cstr(&mut scm.deliverto, b"Nobody");
    let mut t2 = to_vec(&scm);
    t2.extend_from_slice(b"x\0");
    zb.send(ops::ChannelMessage, &t2).await;
    assert!(zb.try_expect(ops::ChannelMessage, 300).await.is_none());

    // ---- zone to zone: A asks for qeynos2, world boots it on B ----
    let mut ztz: ZoneToZone_Struct = zeroed();
    set_cstr(&mut ztz.name, b"Bob");
    ztz.requested_zone_id = 2;
    ztz.current_zone_id = 1;
    za.send(ops::ZoneToZoneRequest, &to_vec(&ztz)).await;
    let boot = zb.expect(ops::ZoneBootup).await;
    assert_eq!(boot.len(), size::<ServerZoneStateChange_Struct>());
    assert_eq!(u32le(&boot, 4), 2);
    let back = za.expect(ops::ZoneToZoneRequest).await;
    assert_eq!(back[84], 1, "response");
    let ingress = zb.expect(ops::ZoneToZoneRequest).await;
    assert_eq!(ingress, back);
    // the loginserver hears the boot and the zone change
    while u32le(&lsp.expect(ops::LSZoneBoot).await, 0) != 2 {}
    let zc = lsp.expect(ops::LSPlayerZoneChange).await;
    assert_eq!((u32le(&zc, 0), u32le(&zc, 4), u32le(&zc, 8)), (70, 1, 2));

    // ---- the loginserver authorises an account and asks if it may enter ----
    let mut ca: ClientAuth = zeroed();
    ca.loginserver_account_id = 42;
    set_cstr(&mut ca.loginserver_name, b"local");
    set_cstr(&mut ca.account_name, b"someone");
    set_cstr(&mut ca.key, b"0123456789");
    lsp.send(ops::LSClientAuth, &to_vec(&ca)).await;
    let mut req: UsertoWorldRequest = zeroed();
    req.lsaccountid = 42;
    req.worldid = 3;
    req.FromID = 9;
    set_cstr(&mut req.login, b"local");
    lsp.send(ops::UsertoWorldReq, &to_vec(&req)).await;
    let resp = lsp.expect(ops::UsertoWorldResp).await;
    assert_eq!(resp.len(), size::<UsertoWorldResponse>());
    assert_eq!(
        (u32le(&resp, 0), u32le(&resp, 4), resp[8] as i8),
        (42, 3, 1)
    );
    assert_eq!(u32le(&resp, 13), 9, "ToID = FromID");
    assert_eq!(cstr(&resp[17..81]), b"local");

    // ---- #lock from a zone: the loginserver gets status -2, the GM a message ----
    let mut lk: ServerLock_Struct = zeroed();
    set_cstr(&mut lk.character_name, b"Bob");
    lk.is_locked = 1;
    za.send(ops::Lock, &to_vec(&lk)).await;
    let st = lsp.expect(ops::LSStatus).await;
    assert_eq!(&st[0..4], &(-2i32).to_le_bytes());
    let em = za.expect(ops::EmoteMessage).await;
    assert_eq!(cstr(&em[74..]), b"World locked.");

    // ---- garbage from a zone never takes world down ----
    for op in [
        ops::ChannelMessage,
        ops::ZoneToZoneRequest,
        ops::Who,
        ops::EmoteMessage,
        ops::LFPUpdate,
        0x7777,
    ] {
        za.send(op, &[1, 2, 3]).await;
    }

    // ---- #worldshutdown: the timer runs out, every zone is told, world stops ----
    // (a zero-length ShutdownAll cannot arrive: servertalk pads empty messages to one byte)
    let sd = WorldShutDown_Struct {
        time: 1,
        interval: 5000,
    };
    za.send(ops::ShutdownAll, &to_vec(&sd)).await;
    zb.expect(ops::ShutdownAll).await;
    let w = tokio::time::timeout(std::time::Duration::from_secs(5), world)
        .await
        .expect("world stops")
        .unwrap();
    assert_eq!(w.numzones, 2);
}
