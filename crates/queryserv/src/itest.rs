//! Integration test: a fake world and fake zones talk to `serve` over localhost TCP; every write lands in
//! zz_rustqs_* copies (CREATE TABLE ... LIKE the real ones), dropped afterwards even on failure.
//! Skips (passes with a note) without `EQEMU_SERVER_DIR`; fails when it is set and its database is not reachable.

use super::*;
use mysql_async::prelude::*;
use std::future::Future;
use std::path::Path;
use tokio::io::AsyncWriteExt;

const TABLES: [&str; 15] = [
    "lfguild",
    "player_event_logs",
    "player_event_log_settings",
    "player_event_loot_items",
    "player_event_merchant_sell",
    "player_event_merchant_purchase",
    "player_event_npc_handin",
    "player_event_npc_handin_entries",
    "player_event_trade",
    "player_event_trade_entries",
    "player_event_speech",
    "player_event_killed_npc",
    "player_event_killed_named_npc",
    "player_event_killed_raid_npc",
    "player_event_aa_purchase",
];

async fn with_scratch<F, Fut>(body: F)
where
    F: FnOnce(Config, Db) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
        eprintln!("EQEMU_SERVER_DIR not set, skipping DB test");
        return;
    };
    let Ok(cfg) = config::load(Path::new(&dir)) else {
        eprintln!("no eqemu_config.json, skipping DB test");
        return;
    };
    let db = Db::connect(&cfg.qs_db);
    let Ok(mut c) = db.pool.get_conn().await else {
        panic!(
            "the queryserv database test: EQEMU_SERVER_DIR is set but its database is not reachable; start it (crates/eq-bot/acceptance-db.sh) or unset EQEMU_SERVER_DIR to skip the database tests"
        );
    };
    for t in TABLES {
        let s = Tables::SCRATCH.name(t);
        c.query_drop(format!("DROP TABLE IF EXISTS {s}"))
            .await
            .expect("drop scratch");
        c.query_drop(format!("CREATE TABLE {s} LIKE {t}"))
            .await
            .expect("create scratch");
    }
    let res = tokio::spawn(body(cfg, db.clone())).await;
    for t in TABLES {
        let _ = c
            .query_drop(format!("DROP TABLE IF EXISTS {}", Tables::SCRATCH.name(t)))
            .await;
    }
    drop(c);
    let _ = db.pool.disconnect().await;
    if let Err(e) = res {
        std::panic::resume_unwind(e.into_panic());
    }
}

async fn read_frame(
    s: &mut TcpStream,
    fr: &mut FrameReader,
    pending: &mut Vec<(u8, Vec<u8>)>,
) -> Option<(u8, Vec<u8>)> {
    let mut buf = [0u8; 65536];
    loop {
        if !pending.is_empty() {
            return Some(pending.remove(0));
        }
        let n = eq_clock::real::timeout(Duration::from_secs(5), s.read(&mut buf))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            return None;
        }
        pending.extend(fr.push(&buf[..n]).ok()?);
    }
}

struct Peer {
    s: TcpStream,
    fr: FrameReader,
    pending: Vec<(u8, Vec<u8>)>,
}

impl Peer {
    fn new(s: TcpStream) -> Self {
        Peer {
            s,
            fr: FrameReader::default(),
            pending: vec![],
        }
    }
    async fn frame(&mut self) -> Option<(u8, Vec<u8>)> {
        read_frame(&mut self.s, &mut self.fr, &mut self.pending).await
    }
    async fn msg(&mut self) -> (u16, Vec<u8>) {
        let (kind, p) = self.frame().await.expect("frame");
        assert_eq!(kind, MESSAGE);
        let (op, d) = parse_message(&p).expect("message");
        (op, d.to_vec())
    }
    async fn send(&mut self, b: &[u8]) {
        self.s.write_all(b).await.unwrap();
    }
}

/// Scratch tables are per test process, as `Tables::name` builds them.
fn zz(sql: &str) -> String {
    sql.replace("zz_rustqs_", &format!("zz_rustqs_{}_", std::process::id()))
}

async fn count(db: &Db, sql: &str) -> i64 {
    let mut c = db.pool.get_conn().await.unwrap();
    c.query_first::<i64, _>(sql).await.unwrap().unwrap_or(0)
}

#[tokio::test]
async fn fake_world_and_zone_write_scratch_tables() {
    with_scratch(|mut cfg, db| async move {
        let mut c = db.pool.get_conn().await.unwrap();
        // Trade ETL on, so the trade rows are written too
        c.query_drop(zz("INSERT INTO zz_rustqs_player_event_log_settings (id, event_name, event_enabled, retention_days, discord_webhook_id, etl_enabled) VALUES (27, 'Trade', 1, 90, 0, 1)")).await.unwrap();

        let world_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let qs_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let qs_addr = qs_l.local_addr().unwrap();
        cfg.world_ip = "127.0.0.1".into();
        cfg.world_port = world_l.local_addr().unwrap().port();
        cfg.qs_port = qs_addr.port();
        cfg.bind_address = "127.0.0.1".into();
        cfg.shared_key = "testkey".into();
        let rules = Rules { qs_process: true, batch_interval_secs: 1, chunk_size: 10000 };
        let server = tokio::spawn(serve(cfg, Tables::SCRATCH, rules, qs_l));

        // world: QueryServ connects as a client and sends the plaintext handshake
        let (ws, _) = eq_clock::real::timeout(Duration::from_secs(10), world_l.accept()).await.unwrap().unwrap();
        let mut world = Peer::new(ws);
        assert_eq!(world.frame().await, Some((CLIENT_DOWNGRADE_HANDSHAKE, b"QueryServ\0testkey\0".to_vec())));
        assert_eq!(count(&db, &zz("SELECT COUNT(*) FROM zz_rustqs_player_event_log_settings")).await, 49);

        // ServerOP_QSSendQuery: zone's QueryServ::SendQuery relayed by world
        let q = &zz("INSERT INTO zz_rustqs_lfguild (`type`, `name`, `comment`) VALUES (1, 'ViaQuery', 'x')");
        let mut p = (q.len() as u32).to_le_bytes().to_vec();
        put_cstr(&mut p, q.as_bytes());
        world.send(&message(OP_QS_SEND_QUERY, &p)).await;

        // LFGuild UpdatePlayerInfo -> row + reply to world
        let rest: Vec<u8> = [3u32, 50, 100].iter().flat_map(|x| x.to_le_bytes()).chain(*b"lf guild\0").chain([1u32, 5].iter().flat_map(|x| x.to_le_bytes())).collect();
        world.send(&message(OP_QUERY_SERV_GENERIC, &lfguild::generic(22, 0, b"Bob", 1, &rest))).await;
        let (op, reply) = world.msg().await;
        assert_eq!((op, reply.len()), (OP_QUERY_SERV_GENERIC, 3 + 8 + 30));
        world.send(&message(OP_QUERY_SERV_GENERIC, &[1, 2, 3])).await; // malformed: ignored

        // a zone with the wrong key is dropped
        let mut bad = Peer::new(TcpStream::connect(qs_addr).await.unwrap());
        bad.send(&frame(CLIENT_DOWNGRADE_HANDSHAKE, b"Zone\0nope\0")).await;
        assert_eq!(bad.frame().await, None);

        // a real zone gets the settings on connect
        let mut zone = Peer::new(TcpStream::connect(qs_addr).await.unwrap());
        zone.send(&frame(CLIENT_HELLO, &[])).await;
        assert_eq!(zone.frame().await, Some((SERVER_HELLO, vec![0])));
        zone.send(&frame(CLIENT_DOWNGRADE_HANDSHAKE, b"Zone\0testkey\0")).await;
        let (op, settings) = zone.msg().await;
        assert_eq!(op, OP_SEND_PLAYER_EVENT_SETTINGS);
        assert_eq!(&settings[4..12], &(events::MAX as u64).to_le_bytes());

        // junk first, then two real events
        zone.send(&message(OP_PLAYER_EVENT, &[9, 9, 9])).await;
        zone.send(&frame(77, b"junk")).await;
        let trade = r#"{"character_1_id":6,"character_1_name":"Tester","character_2_id":7,"character_2_name":"Other","character_1_give_money":{"platinum":1,"gold":2,"silver":3,"copper":4},"character_2_give_money":{"platinum":0,"gold":0,"silver":0,"copper":0},"character_1_give_items":[{"slot":3000,"item_id":1001,"item_name":"Sword","charges":1}],"character_2_give_items":[]}"#;
        zone.send(&message(OP_PLAYER_EVENT, &events::encode_player_event(&events::sample_event(etl::TRADE, trade)))).await;
        zone.send(&message(OP_PLAYER_EVENT, &events::encode_player_event(&events::sample_event(1, r##"{"message":"#it's","target":"x"}"##)))).await;

        // the batch writes player_event_logs first and the trade tables after it: wait for the last of them
        let mut n = 0;
        for _ in 0..50 {
            n = count(&db, &zz("SELECT COUNT(*) FROM zz_rustqs_player_event_logs")).await;
            if n >= 2 && count(&db, &zz("SELECT COUNT(*) FROM zz_rustqs_player_event_trade_entries")).await >= 1 {
                break;
            }
            eq_clock::real::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(n, 2);
        let row: (i32, String, f32, i64, i64) = c
            .query_first(zz("SELECT event_type_id, event_type_name, x, etl_table_id, UNIX_TIMESTAMP(created_at) FROM zz_rustqs_player_event_logs WHERE event_type_id = 27"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row, (27, "Trade".into(), 1.25, 1, 1700000000));
        let data: String = c.query_first(zz("SELECT event_data FROM zz_rustqs_player_event_logs WHERE event_type_id = 1")).await.unwrap().unwrap();
        assert_eq!(data, r##"{"message":"#it's","target":"x"}"##);
        let t: (i64, u32, u32, u64, u64) = c.query_first(zz("SELECT id, char1_id, char2_id, char1_copper, char1_platinum FROM zz_rustqs_player_event_trade")).await.unwrap().unwrap();
        assert_eq!(t, (1, 6, 7, 4, 1));
        // the item omits zero augments, so cereal stops after item_id: slot and item_id survive, charges is 0
        let e: (u64, u32, i16, u32, i16) = c.query_first(zz("SELECT player_event_trade_id, char_id, slot, item_id, charges FROM zz_rustqs_player_event_trade_entries")).await.unwrap().unwrap();
        assert_eq!(e, (1, 6, 3000, 1001, 0));

        assert_eq!(count(&db, &zz("SELECT COUNT(*) FROM zz_rustqs_lfguild WHERE name IN ('Bob', 'ViaQuery')")).await, 2);
        let bob: (u32, u32, u32, u32) = c.query_first(zz("SELECT fromlevel, classes, aacount, timezone FROM zz_rustqs_lfguild WHERE name = 'Bob'")).await.unwrap().unwrap();
        assert_eq!(bob, (50, 3, 100, 5));

        // world asks for a log reload: zones get the settings again
        let mut r = RELOAD_LOGS.to_le_bytes().to_vec();
        r.resize(24, 0);
        world.send(&message(OP_SERVER_RELOAD_REQUEST, &r)).await;
        assert_eq!(zone.msg().await.0, OP_SEND_PLAYER_EVENT_SETTINGS);

        server.abort();
    })
    .await;
}
