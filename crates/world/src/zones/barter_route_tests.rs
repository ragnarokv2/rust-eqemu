//! Tests of barter routing between zones.

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::*;
use crate::cle::{Cle, Status};
use crate::config::Config;
use crate::db::Db;
use crate::rules::Rules;
use crate::timer::Timer;
use crate::world::Conn;

pub(crate) type Rx = UnboundedReceiver<Vec<u8>>;

pub(crate) fn world() -> World {
    let cfg = Config::parse(
        r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
            "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
            "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
            "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
    )
    .unwrap();
    let (tx, _rx) = unbounded_channel();
    World::new(cfg, Rules::default(), Db::offline(), tx)
}

pub(crate) fn add_zone(w: &mut World, id: u32, zone: u32, instance: u32) -> Rx {
    let (tx, rx) = unbounded_channel();
    w.conns.insert(
        u64::from(id),
        Conn {
            tx,
            kill: None,
            ident: None,
            peer: "127.0.0.1:1".parse().unwrap(),
        },
    );
    w.zs.push(ZoneServer {
        id,
        uuid: String::new(),
        conn: u64::from(id),
        peer: "127.0.0.1:1".parse().unwrap(),
        client_address: vec![],
        client_local_address: vec![],
        client_port: 0,
        ending: 0,
        is_booting_up: false,
        is_static: false,
        num_players: 0,
        compiled: vec![],
        zone_name: vec![],
        long_name: vec![],
        zone_id: zone,
        prev_zone_id: 0,
        boot_timer: Timer::disabled(1000),
        instance_id: instance,
        os_pid: 0,
        launcher_name: vec![],
        launched_name: vec![],
    });
    rx
}

fn got(rx: &mut Rx) -> usize {
    let mut n = 0;
    while rx.try_recv().is_ok() {
        n += 1;
    }
    n
}

fn msg(action: u32, zone: u32, instance: u32, seller: &str) -> Vec<u8> {
    let mut p = vec![0u8; 248];
    p[0..4].copy_from_slice(&action.to_le_bytes());
    p[4..8].copy_from_slice(&instance.to_le_bytes());
    p[8..12].copy_from_slice(&zone.to_le_bytes());
    p[12..16].copy_from_slice(&7u32.to_le_bytes());
    p[108..108 + seller.len()].copy_from_slice(seller.as_bytes());
    p
}

/// The opcodes a zone was sent
fn ops_sent(rx: &mut Rx) -> Vec<u16> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|f| eq_servertalk::parse_message(&f[5..]).map(|(op, _)| op))
        .collect()
}

/// A zone that is ending takes nobody. Two players wait for it, and when it has let go it is booted
/// once: in another process when this one is exiting, never in two.
#[tokio::test]
async fn an_ending_zone_holds_its_clients_and_boots_once() {
    for state in [1u8, 2] {
        let mut w = world();
        let mut free = add_zone(&mut w, 1, 0, 0);
        let mut ending = add_zone(&mut w, 2, 10, 0);
        w.attach_client_socket(std::sync::Arc::new(
            tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(),
        ));
        w.zone_handle_message(2, ZONE_ENDING, &[state]).await;
        assert_eq!(ops_sent(&mut ending), [ZONE_ENDING], "the echo");
        let ids: Vec<u64> = (1..=2u32)
            .map(|n| {
                let id = w.add_test_client(n as u16, n);
                let c = w.client_mut(id).unwrap();
                (c.zone_id, c.charid) = (10, n);
                id
            })
            .collect();
        for &id in &ids {
            w.client_enter_world(id, true).await;
            assert_eq!(w.client(id).unwrap().zone_waiting_for_bootup, 2);
        }
        assert_eq!(w.zones_trigger_bootup(10, 0), 2, "still the one copy");
        assert!(ops_sent(&mut free).is_empty() && ops_sent(&mut ending).is_empty());
        w.zone_set_zone(2, 0, 0, false);
        w.clients_pending().await;
        let boots = |rx: &mut Rx| {
            ops_sent(rx)
                .iter()
                .filter(|o| **o == ops::ZoneBootup)
                .count()
        };
        assert_eq!((boots(&mut free), boots(&mut ending)), (1, 0), "{state}");
        // an exiting process is never picked again, a sleeping one is
        assert_eq!(
            w.zones_trigger_bootup(20, 0),
            if state == 1 { 2 } else { 0 }
        );
    }
}

/// A zone that finds somebody on the way after all stays, and takes them.
#[tokio::test]
async fn a_zone_that_stays_takes_the_clients_it_held() {
    let mut w = world();
    let mut zone = add_zone(&mut w, 1, 10, 0);
    w.attach_client_socket(std::sync::Arc::new(
        tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(),
    ));
    w.zone_handle_message(1, ZONE_ENDING, &[1]).await;
    let id = w.add_test_client(1, 10);
    let c = w.client_mut(id).unwrap();
    (c.zone_id, c.charid) = (10, 100);
    w.client_enter_world(id, true).await;
    ops_sent(&mut zone);
    w.zone_handle_message(1, ZONE_ENDING, &[0]).await;
    w.clients_pending().await;
    assert!(ops_sent(&mut zone).contains(&ops::ZoneIncClient));
}

/// An admission sent before world read `ZONE_ENDING` is never answered: the client is admitted
/// again, to the zone world boots, when the old one has let go.
#[tokio::test]
async fn a_zone_that_ended_gives_back_an_admission_it_never_answered() {
    let mut w = world();
    let mut free = add_zone(&mut w, 1, 0, 0);
    let mut zone = add_zone(&mut w, 2, 10, 0);
    w.attach_client_socket(std::sync::Arc::new(
        tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(),
    ));
    let id = w.add_test_client(1, 10);
    let c = w.client_mut(id).unwrap();
    (c.zone_id, c.charid, c.seen_character_select) = (10, 100, true);
    w.client_enter_world(id, true).await;
    assert!(ops_sent(&mut zone).contains(&ops::AcceptWorldEntrance));
    w.zone_handle_message(2, ZONE_ENDING, &[1]).await;
    w.zone_set_zone(2, 0, 0, false);
    w.clients_pending().await;
    assert!(ops_sent(&mut free).contains(&ops::ZoneBootup));
    assert_eq!(w.client(id).unwrap().zone_waiting_for_bootup, 1);
}

/// A zone that asked and then crashed releases the clients held for it.
#[tokio::test]
async fn a_zone_that_crashes_while_ending_releases_its_clients() {
    let mut w = world();
    let mut free = add_zone(&mut w, 1, 0, 0);
    let _zone = add_zone(&mut w, 2, 10, 0);
    w.attach_client_socket(std::sync::Arc::new(
        tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(),
    ));
    w.zone_handle_message(2, ZONE_ENDING, &[2]).await;
    let id = w.add_test_client(1, 10);
    let c = w.client_mut(id).unwrap();
    (c.zone_id, c.charid) = (10, 100);
    w.client_enter_world(id, true).await;
    w.zones_remove(2).await;
    w.clients_pending().await;
    assert!(ops_sent(&mut free).contains(&ops::ZoneBootup));
    assert_eq!(w.client(id).unwrap().zone_waiting_for_bootup, 1);
}

/// A zone that never lets go does not keep a client waiting for ever.
#[tokio::test]
async fn a_held_client_times_out() {
    let mut w = world();
    let mut free = add_zone(&mut w, 1, 0, 0);
    let _zone = add_zone(&mut w, 2, 10, 0);
    w.attach_client_socket(std::sync::Arc::new(
        tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(),
    ));
    w.zone_handle_message(2, ZONE_ENDING, &[1]).await;
    let id = w.add_test_client(1, 10);
    let c = w.client_mut(id).unwrap();
    (c.zone_id, c.charid) = (10, 100);
    w.client_enter_world(id, true).await;
    assert_eq!(w.client(id).unwrap().zone_waiting_for_bootup, 2);
    w.client_mut(id).unwrap().autobootup_timeout.trigger();
    w.clients_process().await;
    let c = w.client(id).unwrap();
    assert_eq!((c.zone_id, c.zone_waiting_for_bootup), (0, 0));
    w.zone_set_zone(2, 0, 0, false);
    w.clients_pending().await;
    assert!(!ops_sent(&mut free).contains(&ops::ZoneBootup));
}

/// A refused bazaar parcel purchase carries the buyer's coin: while the buyer is between zones it waits,
/// and reaches the zone they arrive in.
#[tokio::test]
async fn a_refusal_for_a_zoning_buyer_is_delivered_on_arrival() {
    let mut w = world();
    let mut old = add_zone(&mut w, 1, 10, 0);
    let mut new = add_zone(&mut w, 2, 20, 0);
    let mut c = Cle::blank(1);
    c.char_id = 9;
    c.online = Status::Zoning;
    w.cles.push(c);
    let mut m = vec![0u8; 320];
    m[272..276].copy_from_slice(&2u32.to_le_bytes());
    m[308..312].copy_from_slice(&9u32.to_le_bytes());
    w.zone_handle_message(1, ops::BazaarPurchase, &m).await;
    assert_eq!((got(&mut old), got(&mut new)), (0, 0));
    let mut scl: ServerClientList_Struct = zeroed();
    scl.wid = 1;
    scl.charid = 9;
    scl.zone = 20;
    w.cl_client_update(2, &scl);
    assert_eq!(got(&mut new), 1);
    // once
    w.cl_client_update(2, &scl);
    assert_eq!(got(&mut new), 0);
}

/// The buyer is listed in a zone that no zone server serves (it just went away): the coin waits.
#[tokio::test]
async fn a_refusal_for_a_zone_that_is_gone_is_held() {
    let sink = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let before = eq_log::instance().capture_console(Some(sink.clone()));
    let mut w = world();
    let mut new = add_zone(&mut w, 2, 20, 0);
    let mut c = Cle::blank(1);
    c.char_id = 9;
    c.zone = 30;
    c.online = Status::InZone;
    w.cles.push(c);
    let mut m = vec![0u8; 320];
    m[272..276].copy_from_slice(&2u32.to_le_bytes());
    m[308..312].copy_from_slice(&9u32.to_le_bytes());
    m[268..272].copy_from_slice(&125u32.to_le_bytes());
    w.zone_handle_message(1, ops::BazaarPurchase, &m).await;
    eq_log::instance().capture_console(before);
    let lines = sink.lock().unwrap().clone();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("held for character [9") && l.contains("[125] copper")),
        "{lines:?}"
    );
    let mut scl: ServerClientList_Struct = zeroed();
    scl.wid = 1;
    scl.charid = 9;
    scl.zone = 20;
    w.cl_client_update(2, &scl);
    assert_eq!(got(&mut new), 1);
}

/// ZoneServer::HandleMessage's tell to a console user (`*name`): shown on a console that accepts messages,
/// with the tell sent back to the sender's zone (deliverto = sender, noreply); otherwise the sender is told
/// "<to> is not online at this time." Before, the sender got nothing either way.
#[tokio::test]
async fn a_tell_to_a_console_user_echoes_or_says_offline() {
    let mut w = world();
    let mut zone = add_zone(&mut w, 1, 10, 0);
    let mut c = Cle::blank(1);
    c.name = b"Sender".to_vec();
    c.zone = 10;
    c.server = Some(1);
    c.online = Status::InZone;
    w.cles.push(c);
    let tell = |noreply: u8| {
        let mut scm: ServerChannelMessage_Struct = zeroed();
        scm.from[..6].copy_from_slice(&[83, 101, 110, 100, 101, 114].map(|b: u8| b as _));
        scm.to[..4].copy_from_slice(&[42, 79, 112, 115].map(|b: u8| b as _));
        scm.deliverto[..4].copy_from_slice(&[42, 79, 112, 115].map(|b: u8| b as _));
        scm.chan_num = CHAN_TELL;
        scm.noreply = noreply;
        let mut b = to_vec(&scm);
        b.extend_from_slice(b"hello\0");
        b
    };
    let said = |rx: &mut Rx| -> Vec<(u16, Vec<u8>)> {
        let mut v = vec![];
        while let Ok(f) = rx.try_recv() {
            if let Some((op, d)) = eq_servertalk::parse_message(&f[5..]) {
                v.push((op, d.to_vec()));
            }
        }
        v
    };
    // nobody named Ops: offline, even with noreply
    w.zone_handle_message(1, ops::ChannelMessage, &tell(1))
        .await;
    let got = said(&mut zone);
    assert!(
        got.iter().any(|(op, d)| *op == ops::EmoteMessage
            && String::from_utf8_lossy(d).contains("*Ops is not online at this time.")),
        "{got:?}"
    );
    // a console user that accepts messages: shown there, the tell goes back to the sender
    let (tx, mut con) = unbounded_channel();
    let mut session = crate::console::Session::new(&"127.0.0.1:1".parse().unwrap());
    session.user = "Ops".into();
    session.accept_messages = true;
    w.console
        .insert(5, crate::console_cmds::ConsoleConn { session, tx });
    w.zone_handle_message(1, ops::ChannelMessage, &tell(0))
        .await;
    let mut shown = String::new();
    while let Ok(b) = con.try_recv() {
        shown += &String::from_utf8_lossy(&b);
    }
    assert!(shown.contains("[Sender] tells *Ops, 'hello'"), "{shown}");
    let back = said(&mut zone);
    let echo = back
        .iter()
        .find(|(op, _)| *op == ops::ChannelMessage)
        .expect("the tell back to the sender");
    let e: ServerChannelMessage_Struct = read(&echo.1).unwrap();
    assert_eq!((cstr(&e.deliverto), e.noreply), (b"Sender".to_vec(), 1));
    // one that refuses messages: offline, unless noreply
    w.console.get_mut(&5).unwrap().session.accept_messages = false;
    w.zone_handle_message(1, ops::ChannelMessage, &tell(1))
        .await;
    assert!(said(&mut zone).is_empty());
    w.zone_handle_message(1, ops::ChannelMessage, &tell(0))
        .await;
    assert!(
        said(&mut zone)
            .iter()
            .any(|(op, _)| *op == ops::EmoteMessage)
    );
}

/// A zone that asks for a port a second time (it could not bind the first) gets the next free port,
/// and the first goes to the end of the free ports.
#[tokio::test]
async fn a_zone_that_asks_again_gets_the_next_port() {
    let mut w = world();
    let mut rx = add_zone(&mut w, 1, 0, 0);
    let ask = to_vec(&zeroed::<ServerConnectInfo>());
    w.zone_handle_message(1, ops::SetConnectInfo, &ask).await;
    assert_eq!(w.zs[0].client_port, 7000);
    w.zone_handle_message(1, ops::SetConnectInfo, &ask).await;
    assert_eq!(w.zs[0].client_port, 7001);
    assert_eq!(w.ports_free, [7002, 7000]);
    assert_eq!(got(&mut rx), 2);
}

/// A player who drops on the way into a zone and logs in again at once: the entry left behind
/// still has the character's name, and it must not take the tells for the new one.
#[tokio::test]
async fn entering_the_world_takes_over_the_entry_the_character_left_behind() {
    let mut w = world();
    let _zone = add_zone(&mut w, 1, 10, 0);
    w.attach_client_socket(std::sync::Arc::new(
        tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap(),
    ));
    let mut old = Cle::blank(1);
    (old.account_id, old.char_id, old.online) = (10, 100, Status::Zoning);
    old.name = b"Alice".to_vec();
    old.tell_queue = vec![b"a queued tell".to_vec()];
    w.cles.push(old);
    // somebody else on the way into a zone, and the same character's entry in a zone, are left alone
    for (n, account, char_id, online) in
        [(50, 20, 200, Status::Zoning), (51, 10, 100, Status::InZone)]
    {
        let mut c = Cle::blank(n);
        (c.account_id, c.char_id, c.online) = (account, char_id, online);
        c.name = b"Other".to_vec();
        c.tell_queue = vec![b"kept".to_vec()];
        w.cles.push(c);
    }
    let id = w.add_test_client(1, 10);
    let c = w.client_mut(id).unwrap();
    (c.zone_id, c.charid, c.char_name) = (10, 100, b"Alice".to_vec());
    let cle = c.cle.unwrap();
    w.client_enter_world(id, false).await;
    assert_eq!(w.find_character(b"Alice"), Some(cle));
    assert_eq!(w.cle(cle).unwrap().tell_queue, [b"a queued tell".to_vec()]);
    for (n, online) in [(50, Status::Zoning), (51, Status::InZone)] {
        let c = w.cle(n).unwrap();
        assert_eq!((c.online, c.tell_queue.len()), (online, 1), "{n}");
    }
}

/// The answer of a barter sale goes to the zone and instance that asked, not to wherever the seller has
/// moved since; with no zone named it falls back to the seller's name.
#[tokio::test]
async fn a_barter_answer_goes_back_to_the_zone_that_asked() {
    let mut w = world();
    let mut origin = add_zone(&mut w, 1, 10, 0);
    let mut other = add_zone(&mut w, 2, 20, 0);
    let mut inst = add_zone(&mut w, 3, 30, 77);
    // the seller is now in zone 20
    let mut c = Cle::blank(1);
    c.name = b"Seller".to_vec();
    c.zone = 20;
    c.online = Status::InZone;
    w.cles.push(c);
    for action in [BARTER_COMPLETE, BARTER_FAILED] {
        w.zone_handle_message(9, ops::BuyerMessaging, &msg(action, 10, 0, "Seller"))
            .await;
        assert_eq!(got(&mut origin), 1, "the zone that asked");
        assert_eq!(got(&mut other), 0);
    }
    // an instance
    w.zone_handle_message(
        9,
        ops::BuyerMessaging,
        &msg(BARTER_COMPLETE, 30, 77, "Seller"),
    )
    .await;
    assert_eq!(got(&mut inst), 1);
    assert_eq!(got(&mut origin), 0);
    // no zone named: by the seller's name
    w.zone_handle_message(9, ops::BuyerMessaging, &msg(BARTER_FAILED, 0, 0, "Seller"))
        .await;
    assert_eq!(got(&mut other), 1);
    // a zone that is not running: by name too
    w.zone_handle_message(9, ops::BuyerMessaging, &msg(BARTER_FAILED, 99, 0, "Seller"))
        .await;
    assert_eq!(got(&mut other), 1);
    // the question goes to the buyer by name
    let mut q = msg(BARTER_QUERY, 10, 0, "Seller");
    q[20..25].copy_from_slice(b"Buyer");
    let mut b = Cle::blank(2);
    b.name = b"Buyer".to_vec();
    b.zone = 20;
    b.online = Status::InZone;
    w.cles.push(b);
    w.zone_handle_message(9, ops::BuyerMessaging, &q).await;
    assert_eq!(got(&mut other), 1);
}
