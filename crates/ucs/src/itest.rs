//! End to end: the real `serve` loop on ephemeral localhost ports, fake RoF2 clients speaking the reliable
//! UDP stream, a fake world on TCP, and zz_rustucs_* scratch copies of every table ucs touches
//! (created LIKE the real ones, seeded, and dropped at the end even when the test fails).

use crate::db::Db;
use crate::proto::{Connection, Status};
use crate::rules::Rules;
use crate::servertalk;
use crate::ucs::Ucs;
use crate::{Opcodes, World, load_chat_channels, serve};
use mysql_async::prelude::*;
use mysql_async::{Pool, Row};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

const OPCODES: &str = "OP_MailLogin=0x01\nOP_Mail=0x02\nOP_ChannelMessage=0x03\nOP_ChannelAnnounceJoin=0x04\n\
OP_ChannelAnnounceLeave=0x05\nOP_Buddy=0x06\nOP_MailHeaderCount=0x0d\nOP_MailHeader=0x0e\nOP_MailSendBody=0x0f\n\
OP_MailNew=0x10\nOP_MailDeliveryStatus=0x12\nOP_MailboxChange=0x14\nOP_Ignore=0x15\n";
const LOGIN: u8 = 0x01;
const MAIL: u8 = 0x02;
const CHANMSG: u8 = 0x03;
const BUDDY: u8 = 0x06;
const HDR_COUNT: u8 = 0x0d;
const HDR: u8 = 0x0e;
const BODY: u8 = 0x0f;
const MAIL_NEW: u8 = 0x10;
const DELIVERY: u8 = 0x12;
const IGNORE: u8 = 0x15;
const MAILBOX_CHANGE: u8 = 0x14;

const TABLES: [&str; 7] = [
    "account",
    "character_data",
    "mail",
    "chatchannels",
    "friends",
    "name_filter",
    "chatchannel_reserved_names",
];

fn pool() -> Option<Pool> {
    let dir = std::env::var("EQEMU_SERVER_DIR").ok()?;
    let cfg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/eqemu_config.json")).ok()?)
            .ok()?;
    let d = &cfg["server"]["database"];
    let s = |k: &str| crate::jstr(d, &[k], "");
    let o = mysql_async::OptsBuilder::default()
        .ip_or_hostname(s("host"))
        .tcp_port(s("port").parse().unwrap_or(3306))
        .user(Some(s("username")))
        .pass(Some(s("password")))
        .db_name(Some(s("db")));
    Some(Pool::new(o))
}

/// Scratch tables are per test process (`zz_rustucs_<pid>_*`) so two runs on one database never collide.
fn zz(sql: &str) -> String {
    sql.replace(
        "zz_rustucs_",
        &format!("zz_rustucs_{}_", std::process::id()),
    )
}

async fn q(pool: &Pool, sql: &str) -> Vec<Row> {
    let sql = &zz(sql);
    let mut c = pool.get_conn().await.expect("db");
    c.query(sql).await.unwrap_or_else(|e| panic!("{sql}: {e}"))
}

async fn teardown(pool: &Pool) {
    let Ok(mut c) = pool.get_conn().await else {
        return;
    };
    for t in TABLES {
        let _ = c
            .query_drop(zz(&format!("DROP TABLE IF EXISTS `zz_rustucs_{t}`")))
            .await;
    }
}

async fn setup(pool: &Pool) {
    teardown(pool).await;
    for t in TABLES {
        q(pool, &format!("CREATE TABLE `zz_rustucs_{t}` LIKE `{t}`")).await;
    }
    for sql in [
        "INSERT INTO zz_rustucs_account (id, name, status, hideme, karma, revoked) VALUES \
         (990001, 'zzrucs1', 0, 0, 100, 0), (990002, 'zzrucs2', 0, 0, 100, 0)",
        "INSERT INTO zz_rustucs_character_data (id, account_id, name, level, mailkey, deleted_at) VALUES \
         (990101, 990001, 'Alice', 50, '0100007FAAAA1111', NULL), (990102, 990001, 'Altalice', 10, '', NULL), \
         (990103, 990002, 'Bob', 50, '0100007FBBBB2222', NULL), (990104, 990002, 'Bobgone', 5, '', NOW())",
        "INSERT INTO zz_rustucs_friends (charid, type, name) VALUES (990101, 1, 'Bob'), (990101, 0, 'Spammer')",
        "INSERT INTO zz_rustucs_chatchannels (name, owner, password, minstatus) VALUES ('Lobby', '*System*', '', 0)",
        "INSERT INTO zz_rustucs_chatchannel_reserved_names (name) VALUES ('Gm')",
        "INSERT INTO zz_rustucs_name_filter (name) VALUES ('badword')",
    ] {
        q(pool, sql).await;
    }
}

/// Poll a query until it returns `want` rows (the server applies writes on its own schedule).
async fn rows_eventually(pool: &Pool, sql: &str, want: usize) -> Vec<Row> {
    let end = eq_clock::real::now() + Duration::from_secs(5);
    loop {
        let r = q(pool, sql).await;
        if r.len() == want || eq_clock::real::now() > end {
            assert_eq!(r.len(), want, "{sql}");
            return r;
        }
        eq_clock::real::sleep(Duration::from_millis(20)).await;
    }
}

fn col(r: &Row, i: usize) -> String {
    r.get::<Option<String>, _>(i).flatten().unwrap_or_default()
}

/// A fake EQ client: our own reliable stream in client mode.
struct Fake {
    sock: UdpSocket,
    conn: Connection,
    got: Vec<(u8, Vec<u8>)>,
}

impl Fake {
    async fn connect(server: SocketAddr, code: u32) -> Fake {
        let sock = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        sock.connect(server).await.expect("connect");
        let mut f = Fake {
            sock,
            conn: Connection::new_client(code, eq_clock::real::now()),
            got: vec![],
        };
        let end = eq_clock::real::now() + Duration::from_secs(3);
        while f.conn.status != Status::Connected {
            assert!(eq_clock::real::now() < end, "no session response");
            f.step().await;
        }
        f
    }

    async fn step(&mut self) {
        let mut buf = [0u8; 2048];
        while let Ok(Ok(n)) =
            eq_clock::real::timeout(Duration::from_millis(5), self.sock.recv(&mut buf)).await
        {
            self.conn.process_packet(&buf[..n], eq_clock::real::now());
        }
        self.conn.tick(eq_clock::real::now());
        for d in self.conn.outgoing.drain(..) {
            let _ = self.sock.send(&d).await;
        }
        while let Some(p) = self.conn.incoming.pop_front() {
            if let Some((&op, rest)) = p.split_first() {
                self.got.push((op, rest.to_vec()));
            }
        }
    }

    async fn send(&mut self, op: u8, payload: &[u8]) {
        let mut a = vec![op];
        a.extend_from_slice(payload);
        self.conn.queue_packet(&a, eq_clock::real::now());
        self.step().await;
    }

    /// OP_Mail command text (the C++ skips the first payload byte).
    async fn cmd(&mut self, text: &str) {
        let mut p = vec![0];
        p.extend_from_slice(text.as_bytes());
        p.push(0);
        self.send(MAIL, &p).await;
    }

    async fn login(&mut self, mailbox: &str, key: &str) {
        let p = [
            &[0u8][..],
            mailbox.as_bytes(),
            b"\0G",
            key.as_bytes(),
            b"\0",
        ]
        .concat();
        self.send(LOGIN, &p).await;
    }

    /// Wait for and remove the first packet with this opcode whose payload passes `pred`.
    async fn expect(&mut self, op: u8, pred: impl Fn(&[u8]) -> bool) -> Vec<u8> {
        let end = eq_clock::real::now() + Duration::from_secs(3);
        loop {
            if let Some(i) = self.got.iter().position(|(o, p)| *o == op && pred(p)) {
                return self.got.remove(i).1;
            }
            if eq_clock::real::now() > end {
                let seen: Vec<_> = self
                    .got
                    .iter()
                    .map(|(o, p)| (*o, String::from_utf8_lossy(p).into_owned()))
                    .collect();
                panic!("no packet {op:#x} matching; got {seen:?}");
            }
            self.step().await;
        }
    }

    async fn expect_text(&mut self, text: &str) {
        let want = [&[0u8, 0][..], text.as_bytes(), &[0]].concat();
        self.expect(CHANMSG, |p| p == want.as_slice()).await;
    }

    async fn expect_closed(&mut self) {
        let end = eq_clock::real::now() + Duration::from_secs(3);
        while self.conn.status == Status::Connected {
            assert!(
                eq_clock::real::now() < end,
                "server did not close the session"
            );
            self.step().await;
        }
    }
}

async fn expect_handshake(l: &TcpListener) -> TcpStream {
    let (mut s, _) = eq_clock::real::timeout(Duration::from_secs(3), l.accept())
        .await
        .expect("ucs never connected")
        .expect("accept");
    let want = servertalk::handshake("UCS", "testkey");
    let mut got = vec![0u8; want.len()];
    eq_clock::real::timeout(Duration::from_secs(3), s.read_exact(&mut got))
        .await
        .expect("handshake timeout")
        .expect("read");
    assert_eq!(got, want);
    s
}

fn z(parts: &[&str]) -> Vec<u8> {
    parts
        .iter()
        .flat_map(|p| [p.as_bytes(), b"\0"].concat())
        .collect()
}

async fn body(pool: Pool) {
    setup(&pool).await;
    let sock = UdpSocket::bind("127.0.0.1:0").await.expect("udp");
    let server = sock.local_addr().expect("addr");
    let world_l = TcpListener::bind("127.0.0.1:0").await.expect("tcp");
    let world_port = world_l.local_addr().expect("addr").port();
    let rules = Rules {
        max_permanent_player_channels: 1,
        ..Rules::default()
    };
    let mut u = Ucs::new(rules, Db::scratch(pool.clone()), b"devsrv");
    assert!(load_chat_channels(&mut u).await);
    assert_eq!(u.blocked, [b"Gm".to_vec()]);
    tokio::spawn(serve(
        sock,
        u,
        Opcodes::parse(OPCODES),
        World {
            host: "127.0.0.1".into(),
            port: world_port,
            key: "testkey".into(),
        },
    ));
    let mut world = expect_handshake(&world_l).await;

    // login: friends and ignores (combined connection), then the mailbox list (deleted alts left out)
    let mut alice = Fake::connect(server, 11).await;
    alice.login("SOE.EQ.devsrv.Alice", "AAAA1111").await;
    alice.expect(BUDDY, |p| p == b"\x01Bob\0").await;
    alice
        .expect(IGNORE, |p| p == b"\0SOE.EQ.devsrv.Spammer\0")
        .await;
    let mb = alice.expect(LOGIN, |_| true).await;
    assert_eq!(
        mb,
        [
            &[1u8, 2, 0, 0, 0, 0, 0, 0, 0][..],
            b"SOE.EQ.devsrv.Alice,SOE.EQ.devsrv.Altalice\0\0"
        ]
        .concat()
    );
    let mut bob = Fake::connect(server, 12).await;
    bob.login("SOE.EQ.devsrv.Bob", "BBBB2222").await;
    bob.expect(LOGIN, |p| {
        p == [&[1u8, 1, 0, 0, 0, 0, 0, 0, 0][..], b"SOE.EQ.devsrv.Bob\0\0"].concat()
    })
    .await;

    // bad key: the server drops the session
    let mut mallory = Fake::connect(server, 13).await;
    mallory.login("SOE.EQ.devsrv.Bob", "BADBAD00").await;
    mallory.expect_closed().await;

    // a login on the same session starts at the first mailbox again, not at the number selected before
    alice.cmd("selectmailbox 1").await;
    alice.expect(MAILBOX_CHANGE, |p| p == b"1\0").await;
    alice.login("SOE.EQ.devsrv.Alice", "AAAA1111").await;
    alice.expect(LOGIN, |_| true).await;
    alice.cmd("getheaders").await;
    alice
        .expect(HDR_COUNT, |p| p == z(&["0", "25015275", "1", "0"]))
        .await;

    // channels: the DB channel Lobby is joinable, a reserved name is not, and chat reaches members
    alice.cmd("join lobby, fun").await;
    alice.expect(MAIL, |p| p == b"Lobby,Fun\0").await;
    alice.expect_text("Channels: 1=Lobby(1),2=Fun(1)").await;
    bob.cmd("join FUN").await;
    bob.expect_text("Channels: 1=Fun(2)").await;
    alice.cmd("join gm").await;
    alice.expect_text("Failed to create new channel with provided name. Possible blocked or reserved channel name.").await;
    alice.cmd("#fun hello bob").await;
    bob.expect(CHANMSG, |p| p == b"Fun\0devsrv.Alice\0hello bob\0SPAM:0:\0")
        .await;

    // mail: send, notify, headers, body, status changes
    bob.cmd(r#"mailto "SOE.EQ.devsrv.Alice" "Hi there" body text here"#)
        .await;
    bob.expect(DELIVERY, |p| p == b"1\0\0test\x001\0").await;
    let n = alice.expect(MAIL_NEW, |_| true).await;
    let parts: Vec<&[u8]> = n.split(|&c| c == 0).collect();
    assert_eq!(
        (parts[0], parts[3], parts[4], parts[5]),
        (
            &b"0"[..],
            &b"1"[..],
            &b"SOE.EQ.devsrv.Bob"[..],
            &b"Hi there"[..]
        )
    );
    let id = String::from_utf8_lossy(parts[1]).into_owned();
    let r = rows_eventually(
        &pool,
        "SELECT charid, `from`, subject, body, `to`, status FROM zz_rustucs_mail",
        1,
    )
    .await;
    assert_eq!(
        (0..6).map(|i| col(&r[0], i)).collect::<Vec<_>>(),
        [
            "990101",
            "Bob",
            "Hi there",
            "body text here",
            "SOE.EQ.devsrv.Alice",
            "1"
        ]
    );
    bob.cmd(r#"mailto "SOE.EQ.devsrv.Nosuchguy" subj b"#).await;
    bob.expect(DELIVERY, |p| {
        p == b"1\0\x20Nosuchguy\0subj\x000\0\x37\x32\0"
    })
    .await;
    alice.cmd("getheaders").await;
    alice
        .expect(HDR_COUNT, |p| p == z(&["0", "25015275", "1", "1"]))
        .await;
    let h = alice.expect(HDR, |_| true).await;
    let hp: Vec<&[u8]> = h.split(|&c| c == 0).collect();
    assert_eq!(
        (hp[3], hp[5], hp[6], hp[7]),
        (
            id.as_bytes(),
            &b"1"[..],
            &b"SOE.EQ.devsrv.Bob"[..],
            &b"Hi there"[..]
        )
    );
    alice.cmd(&format!("getbody {id}")).await;
    alice
        .expect(BODY, |p| {
            p == [
                &z(&["0", &id, "body text here", "1"])[..],
                b"\0\x0aTO:SOE.EQ.devsrv.Alice\x0a",
            ]
            .concat()
        })
        .await;
    // only the mail of the account's own characters changes: Altalice's does, Bob's does not
    q(
        &pool,
        "INSERT INTO zz_rustucs_mail (msgid, charid, `timestamp`, `from`, subject, body, `to`, status) VALUES \
         (900001, 990102, 0, 'x', 's', 'b', '', 1), (900002, 990103, 0, 'x', 's', 'b', '', 1)",
    )
    .await;
    alice
        .cmd(&format!("setmessagestatus R 900002 {id} 900001"))
        .await;
    rows_eventually(&pool, "SELECT 1 FROM zz_rustucs_mail WHERE status = 3", 2).await;
    rows_eventually(
        &pool,
        "SELECT 1 FROM zz_rustucs_mail WHERE msgid = 900002 AND status = 1",
        1,
    )
    .await;
    alice
        .cmd(&format!("setmessagestatus D 900002 {id} 900001"))
        .await;
    rows_eventually(&pool, "SELECT 1 FROM zz_rustucs_mail", 1).await;
    rows_eventually(
        &pool,
        "SELECT 1 FROM zz_rustucs_mail WHERE msgid = 900002",
        1,
    )
    .await;
    q(&pool, "DELETE FROM zz_rustucs_mail").await;

    // one message per character, however many ways the line spells the name
    bob.cmd(r#"mailto "SOE.EQ.devsrv.Alice, alice, ALICE, Alice , -Alice, x.alice, Bob" subj b"#)
        .await;
    bob.expect(DELIVERY, |p| p == b"1\0\0test\x001\0").await;
    let r = q(&pool, "SELECT charid FROM zz_rustucs_mail ORDER BY charid").await;
    assert_eq!(
        r.iter().map(|r| col(r, 0)).collect::<Vec<_>>(),
        ["990101", "990103"]
    );
    q(&pool, "DELETE FROM zz_rustucs_mail").await;

    // world: mail from a quest, chat by channel number, and a directed (permanent) join + leave
    let mut wm = vec![0u8; 256];
    wm[..9].copy_from_slice(b"GM System");
    wm[64..67].copy_from_slice(b"bob");
    wm[128..138].copy_from_slice(b"World mail");
    wm.extend_from_slice(b"From world\0");
    world
        .write_all(&servertalk::message(servertalk::OP_UCS_MAIL_MESSAGE, &wm))
        .await
        .expect("world write");
    bob.expect(MAIL_NEW, |p| {
        p.ends_with(b"\0SOE.EQ.devsrv.GM System\0World mail\0")
    })
    .await;
    let r = rows_eventually(
        &pool,
        "SELECT `from`, subject, body, `to` FROM zz_rustucs_mail WHERE charid = 990103",
        1,
    )
    .await;
    assert_eq!(
        (0..4).map(|i| col(&r[0], i)).collect::<Vec<_>>(),
        ["GM System", "World mail", "From world", ""]
    );
    // another account's mail: Alice cannot mark or delete Bob's message by its id
    let theirs = col(
        &q(
            &pool,
            "SELECT msgid FROM zz_rustucs_mail WHERE charid = 990103",
        )
        .await[0],
        0,
    );
    alice.cmd(&format!("setmessagestatus R {theirs}")).await;
    alice.cmd(&format!("setmessagestatus D {theirs}")).await;
    alice.cmd("uptime").await; // answered once the two before it are done
    alice
        .expect(CHANMSG, |p| p.starts_with(b"\0\0UCS has been up for"))
        .await;
    rows_eventually(
        &pool,
        "SELECT 1 FROM zz_rustucs_mail WHERE charid = 990103 AND status = 1",
        1,
    )
    .await;
    world
        .write_all(&servertalk::message(
            servertalk::OP_UCS_MESSAGE,
            b"Alice\0;2 via world\0",
        ))
        .await
        .expect("world write");
    bob.expect(CHANMSG, |p| p == b"Fun\0devsrv.Alice\0via world\0SPAM:0:\0")
        .await;
    world
        .write_all(&servertalk::message(
            servertalk::OP_UCS_MESSAGE,
            b"Alice\0[join worldchan\0",
        ))
        .await
        .expect("world write");
    alice.expect(MAIL, |p| p == b"Lobby,Fun,Worldchan\0").await;
    rows_eventually(
        &pool,
        "SELECT 1 FROM zz_rustucs_chatchannels WHERE name = 'Worldchan' AND owner = 'Alice'",
        1,
    )
    .await;
    alice.cmd("leave worldchan").await; // contains "leave", so command directed: the owner leaving deletes it
    alice.expect(MAIL, |p| p == b"Lobby,Fun\0").await;
    rows_eventually(
        &pool,
        "SELECT 1 FROM zz_rustucs_chatchannels WHERE name = 'Worldchan'",
        0,
    )
    .await;

    // a password on a temporary channel is still saved by SaveChatChannel (as in the C++)
    alice.cmd("password secret fun").await;
    alice.expect_text("Password change on channel fun").await;
    rows_eventually(
        &pool,
        "SELECT 1 FROM zz_rustucs_chatchannels WHERE name = 'Fun' AND password = 'secret'",
        1,
    )
    .await;

    // buddy / ignore lists
    alice.cmd("buddy carl").await;
    alice.expect(BUDDY, |p| p == b"\x01carl\0").await;
    rows_eventually(
        &pool,
        "SELECT 1 FROM zz_rustucs_friends WHERE charid = 990101 AND type = 1 AND name = 'Carl'",
        1,
    )
    .await;
    alice.cmd("ignoreplayer -SOE.EQ.devsrv.Spammer").await;
    alice
        .expect(IGNORE, |p| p == b"\x01SOE.EQ.devsrv.Spammer\0")
        .await;
    rows_eventually(&pool, "SELECT 1 FROM zz_rustucs_friends WHERE type = 0", 0).await;

    // garbage datagrams from a stranger and inside a session do not hurt the server
    let junk = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
    for d in [&[][..], &[0], &[0, 9, 0], &[0xff; 600], &[0, 3, 200, 1]] {
        let _ = junk.send_to(d, server).await;
    }
    let mut j = Fake::connect(server, 15).await;
    j.send(LOGIN, &[]).await; // a malformed login is a bad key: dropped, as in the C++
    j.expect_closed().await;
    alice.send(MAIL, &[]).await;
    alice.send(0x77, b"\xff\xfe").await;
    alice.cmd("uptime").await;
    alice
        .expect(CHANMSG, |p| p.starts_with(b"\0\0UCS has been up for"))
        .await;

    // world link drops: ucs reconnects and handshakes again
    drop(world);
    let mut world = expect_handshake(&world_l).await;
    world
        .write_all(&servertalk::message(servertalk::OP_KEEPALIVE, &[]))
        .await
        .expect("world write");

    // a second login for Bob replaces the first connection (CheckForStaleConnections)
    let mut bob2 = Fake::connect(server, 14).await;
    bob2.login("SOE.EQ.devsrv.Bob", "BBBB2222").await;
    bob2.expect(LOGIN, |_| true).await;
    bob.expect_closed().await;
    // and Bob's old session left Fun, so Alice is alone there again
    alice.cmd("list fun").await;
    alice.expect_text("Channel Fun(1) members:").await;
    alice.expect_text("Alice").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn end_to_end_against_scratch_tables() {
    let Some(pool) = pool() else {
        eprintln!("EQEMU_SERVER_DIR not set or no eqemu_config.json there, skipping DB test");
        return;
    };
    if pool.get_conn().await.is_err() {
        panic!(
            "the ucs database test: EQEMU_SERVER_DIR is set but its database is not reachable; start it (crates/eq-bot/acceptance-db.sh) or unset EQEMU_SERVER_DIR to skip the database tests"
        );
    }
    let result = tokio::spawn(body(pool.clone())).await;
    teardown(&pool).await;
    let left = q(&pool, "SHOW TABLES LIKE 'zz_rustucs_%'").await;
    assert!(left.is_empty(), "scratch tables left behind");
    if let Err(e) = result {
        std::panic::resume_unwind(e.into_panic());
    }
}
