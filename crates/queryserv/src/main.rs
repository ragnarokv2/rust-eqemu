//! rust-queryserv: a spike port of EQEmu's queryserv.exe.
//! It accepts zone servers (servertalk server, identifier "Zone") and connects to world as "QueryServ",
//! then writes player event logs, LFGuild rows and relayed queries to the QS database.

mod config;
mod db;
mod etl;
mod events;
#[cfg(test)]
mod itest;
mod lfguild;
mod sql;
mod wire;

use config::Config;
use db::Db;
use events::{PlayerEvents, Rules};
use lfguild::LfGuild;
use sql::Tables;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use wire::*;

#[macro_export]
macro_rules! log {
    ($($a:tt)*) => { println!("[QueryServ] {}", format!($($a)*)) };
}

/// ServerReload::Type::Logs
const RELOAD_LOGS: i32 = 13;
const PROCESS_RETENTION_INTERVAL: Duration = Duration::from_secs(3600);

type Tx = UnboundedSender<Vec<u8>>;

enum Ev {
    WorldUp(Tx),
    WorldDown,
    World(u16, Vec<u8>),
    ZoneUp(u64, Tx),
    ZoneDown(u64),
    Zone(u16, Vec<u8>),
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[tokio::main]
async fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| r"C:\eqdev\server".into());
    log!("Starting EQEmu QueryServ (Rust)");
    let cfg = match config::load(std::path::Path::new(&dir)) {
        Ok(c) => c,
        Err(e) => {
            log!("Loading server configuration failed: {e}");
            std::process::exit(1);
        }
    };
    let rules = Db::connect(&cfg.db).rules().await;
    log!("Rules {rules:?}");
    let listener = match TcpListener::bind(("0.0.0.0", cfg.qs_port)).await {
        Ok(l) => l,
        Err(e) => {
            log!("Cannot listen on port {}: {e}", cfg.qs_port);
            std::process::exit(1);
        }
    };
    log!("Server (TCP) listener started on port [{}]", cfg.qs_port);
    tokio::select! {
        r = serve(cfg, Tables::REAL, rules, listener) => if let Err(e) = r { log!("{e}"); std::process::exit(1) },
        _ = tokio::signal::ctrl_c() => log!("Shutting down"),
    }
}

/// queryserv.cpp main() after config: load state, start both links, run the timers and the message loop.
async fn serve(cfg: Config, t: Tables, rules: Rules, listener: TcpListener) -> Result<(), String> {
    let db = Db::connect(&cfg.qs_db);
    db.pool
        .get_conn()
        .await
        .map_err(|e| format!("Cannot continue without a qs database connection: {e}"))?;

    let mut lf = LfGuild::new(t);
    match db.rows(&format!("{}{}", lfguild::SELECT, lf.table)).await {
        Ok(rows) => lf.load(&rows),
        Err(e) => log!("LFGuild load failed: {e}"),
    }

    // PlayerEventLogs::Init
    let mut pe = PlayerEvents::new();
    let rows = db
        .settings(&PlayerEvents::settings_select(t))
        .await
        .unwrap_or_default();
    pe.apply(&rows);
    let ids: Vec<i64> = rows
        .iter()
        .filter(|e| e.id < events::MAX as i64)
        .map(|e| e.id)
        .collect();
    db.exec(&pe.init_sync(&ids, t)).await;
    if rules.qs_process {
        for (e, table) in PlayerEvents::etl_tables(t) {
            pe.etl_next.insert(e, db.next_table_id(&table).await);
        }
        db.exec(&pe.retention(t)).await;
    }

    let (tx, mut rx) = unbounded_channel::<Ev>();
    tokio::spawn(world_client(
        format!("{}:{}", cfg.world_ip, cfg.world_port),
        cfg.shared_key.clone(),
        tx.clone(),
    ));
    tokio::spawn(accept_zones(listener, cfg.shared_key.clone(), tx));

    let mut world: Option<Tx> = None;
    let mut zones: HashMap<u64, Tx> = HashMap::new();
    let send_world = |w: &Option<Tx>, op: u16, data: &[u8]| {
        if let Some(w) = w {
            let _ = w.send(message(op, data));
        }
    };

    let mut tick = tokio::time::interval(Duration::from_millis(1000));
    let mut lf_expire = tokio::time::interval(Duration::from_secs(60));
    lf_expire.tick().await;
    let batch_every = Duration::from_secs(rules.batch_interval_secs.max(0) as u64);
    let (mut last_batch, mut last_retention) = (Instant::now(), Instant::now());

    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                None => return Ok(()),
                Some(Ev::WorldUp(w)) => world = Some(w),
                Some(Ev::WorldDown) => world = None,
                Some(Ev::ZoneUp(id, z)) => {
                    let _ = z.send(message(OP_SEND_PLAYER_EVENT_SETTINGS, &events::settings_packet(&pe.settings)));
                    zones.insert(id, z);
                    log!("New Zone Server connection [{id}] zone_count [{}]", zones.len());
                }
                Some(Ev::ZoneDown(id)) => {
                    zones.remove(&id);
                    log!("Removed Zone Server connection [{id}] total zone_count [{}]", zones.len());
                }
                Some(Ev::Zone(op, p)) => match op {
                    OP_PLAYER_EVENT => match events::decode_player_event(&p) {
                        Some(e) => pe.queue.push(e),
                        None => log!("Malformed ServerOP_PlayerEvent ({} bytes) dropped", p.len()),
                    },
                    _ => log!("Unknown ServerOP Received [{op}]"),
                },
                Some(Ev::World(op, p)) => match op {
                    0 => {}
                    OP_SERVER_RELOAD_REQUEST => {
                        if Reader::new(&p).i32() == Some(RELOAD_LOGS) {
                            match db.settings(&PlayerEvents::settings_select(t)).await {
                                Ok(rows) => pe.apply(&rows),
                                Err(e) => log!("Reload settings failed: {e}"),
                            }
                            let pkt = message(OP_SEND_PLAYER_EVENT_SETTINGS, &events::settings_packet(&pe.settings));
                            for z in zones.values() {
                                let _ = z.send(pkt.clone());
                            }
                        }
                    }
                    OP_QUERY_SERV_GENERIC => {
                        let mut r = Reader::new(&p);
                        let kind = r.take(8).and_then(|_| r.cstr()).and_then(|_| r.u32());
                        match kind {
                            Some(0) => match lf.handle(&p, now() as u32) {
                                Some((sql, reply)) => {
                                    db.exec(&sql).await;
                                    if let Some((op, b)) = reply {
                                        send_world(&world, op, &b);
                                    }
                                }
                                None => log!("Malformed LFGuild packet ({} bytes) dropped", p.len()),
                            },
                            Some(k) => log!("Received unhandled ServerOP_QueryServGeneric {k}"),
                            None => log!("Malformed ServerOP_QueryServGeneric dropped"),
                        }
                    }
                    // GeneralQueryReceive: uint32 length, then the query text. World is trusted (shared key).
                    OP_QS_SEND_QUERY => match p.get(4..) {
                        Some(rest) => db.exec(&[cstr(rest)]).await,
                        None => log!("Malformed ServerOP_QSSendQuery dropped"),
                    },
                    _ => log!("Unhandled opcode: {op}"),
                },
            },
            _ = tick.tick() => {
                // PlayerEventLogs::Process
                let fired = last_batch.elapsed() >= batch_every;
                if pe.due(fired, &rules) {
                    if fired { last_batch = Instant::now(); }
                    db.exec(&pe.process_batch(t)).await;
                }
                if last_retention.elapsed() >= PROCESS_RETENTION_INTERVAL {
                    last_retention = Instant::now();
                    db.exec(&pe.retention(t)).await;
                }
            }
            _ = lf_expire.tick() => db.exec(&lf.expire(now())).await,
        }
    }
}

/// Write queued frames to the socket until the channel closes or the peer goes away.
fn spawn_writer(mut w: tokio::net::tcp::OwnedWriteHalf) -> (Tx, tokio::task::JoinHandle<()>) {
    let (tx, mut rx) = unbounded_channel::<Vec<u8>>();
    let h = tokio::spawn(async move {
        while let Some(b) = rx.recv().await {
            if w.write_all(&b).await.is_err() {
                break;
            }
        }
    });
    (tx, h)
}

/// WorldServer::Connect: ServertalkClient to world, reconnecting every 100 ms like the C++ timer.
async fn world_client(addr: String, key: String, tx: UnboundedSender<Ev>) {
    let mut was_down_logged = false;
    loop {
        if let Ok(s) = TcpStream::connect(&addr).await {
            log!("Connected to world at {addr}");
            was_down_logged = false;
            let (mut rd, w) = s.into_split();
            let (out, writer) = spawn_writer(w);
            let _ = out.send(client_handshake("QueryServ", &key));
            let _ = tx.send(Ev::WorldUp(out.clone()));
            let mut fr = FrameReader::default();
            let mut buf = vec![0u8; 65536];
            'conn: loop {
                let n = match rd.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let Ok(frames) = fr.push(&buf[..n]) else {
                    break;
                };
                for (kind, p) in frames {
                    match kind {
                        SERVER_HELLO => {
                            let _ = out.send(client_handshake("QueryServ", &key));
                        }
                        MESSAGE => {
                            if let Some((op, d)) = parse_message(&p)
                                && tx.send(Ev::World(op, d.to_vec())).is_err()
                            {
                                break 'conn;
                            }
                        }
                        _ => {}
                    }
                }
            }
            writer.abort();
            let _ = tx.send(Ev::WorldDown);
            log!("Connection lost to world at {addr}, attempting to reconnect...");
        } else if !was_down_logged {
            log!("Error connecting to world at {addr}, attempting to reconnect...");
            was_down_logged = true;
        }
        if tx.is_closed() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// ServertalkServer: accept connections; only identified "Zone" connections are routed.
async fn accept_zones(listener: TcpListener, key: String, tx: UnboundedSender<Ev>) {
    let mut next_id = 0u64;
    loop {
        let Ok((s, peer)) = listener.accept().await else {
            continue;
        };
        next_id += 1;
        tokio::spawn(zone_conn(next_id, s, peer, key.clone(), tx.clone()));
    }
}

async fn zone_conn(
    id: u64,
    s: TcpStream,
    peer: std::net::SocketAddr,
    key: String,
    tx: UnboundedSender<Ev>,
) {
    let (mut rd, w) = s.into_split();
    let (out, writer) = spawn_writer(w);
    let (mut identified, mut zone) = (false, false);
    let mut fr = FrameReader::default();
    let mut buf = vec![0u8; 65536];
    'conn: loop {
        let n = match rd.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let Ok(frames) = fr.push(&buf[..n]) else {
            break;
        };
        for (kind, p) in frames {
            match kind {
                CLIENT_HELLO => {
                    let _ = out.send(server_hello());
                }
                CLIENT_HANDSHAKE | CLIENT_DOWNGRADE_HANDSHAKE if !identified => {
                    let Some((ident, creds)) = parse_handshake(&p) else {
                        log!("Error parsing handshake from {peer}, dropping connection");
                        break 'conn;
                    };
                    if creds != key.as_bytes() {
                        log!(
                            "Got incoming connection with invalid credentials during handshake, dropping connection."
                        );
                        break 'conn;
                    }
                    identified = true;
                    if ident == b"Zone" {
                        zone = true;
                        let _ = tx.send(Ev::ZoneUp(id, out.clone()));
                    }
                }
                MESSAGE if zone => {
                    if let Some((op, d)) = parse_message(&p) {
                        let _ = tx.send(Ev::Zone(op, d.to_vec()));
                    }
                }
                _ => {}
            }
        }
    }
    if zone {
        let _ = tx.send(Ev::ZoneDown(id));
    }
    // let queued frames drain before closing
    drop(out);
    let _ = tokio::time::timeout(Duration::from_secs(1), writer).await;
}
