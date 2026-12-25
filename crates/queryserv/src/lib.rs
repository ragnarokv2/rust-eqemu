//! rust-queryserv: a port of EQEmu's queryserv.exe. main.rs runs it as the program `rust-queryserv`, and
//! `rust-server` runs it as one of its threads (`run_hosted`).
//! It accepts zone servers (servertalk server, identifier "Zone") and connects to world as "QueryServ",
//! then writes player event logs, LFGuild rows and relayed queries to the QS database.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod config;
pub mod db;
pub mod etl;
pub mod events;
#[cfg(test)]
mod itest;
pub mod lfguild;
pub mod sql;
pub mod wire;

use config::Config;
use db::Db;
use events::{PlayerEvents, Rules};
use lfguild::LfGuild;
use sql::Tables;
use std::collections::HashMap;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use wire::*;

/// LogInfo / LogError through the EQEmu log system (eq-log).
#[macro_export]
macro_rules! log {
    ($($a:tt)*) => { eq_log::info!($($a)*) };
}
#[macro_export]
macro_rules! elog {
    ($($a:tt)*) => { eq_log::error!($($a)*) };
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
    eq_clock::system_now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// QueryServ as a program of its own: `dir` holds eqemu_config.json. Returns the exit code: 0 after a
/// shutdown signal, 1 when it cannot start or stops with an error.
pub async fn run(dir: &str) -> i32 {
    run_with(dir, false).await
}

/// QueryServ as a thread of a process that runs other programs too (`rust-server`): it logs as
/// "QueryServ" on its own thread (the caller runs it on a current-thread runtime), takes the log settings
/// the process already loaded and leaves the signals to the process. Dropping the future (and its
/// runtime) stops it.
pub async fn run_hosted(dir: &str) -> i32 {
    run_with(dir, true).await
}

async fn run_with(dir: &str, hosted: bool) -> i32 {
    if hosted {
        eq_log::instance().enter_thread_scope(eq_log::Platform::QueryServ);
    } else {
        eq_log::init(eq_log::Platform::QueryServ);
    }
    log!("Starting EQEmu QueryServ (Rust)");
    let cfg = match config::load(std::path::Path::new(dir)) {
        Ok(c) => c,
        Err(e) => {
            elog!("Loading server configuration failed: {e}");
            return 1;
        }
    };
    let main_db = Db::connect(&cfg.db);
    // queryserv.cpp: SetLogPath()->LoadLogDatabaseSettings()->StartFileLogs()
    match main_db.pool.get_conn().await {
        // hosted: the process loaded the settings; this thread only opens its own log file
        Ok(_) if hosted => eq_log::instance().start_file_logs(""),
        Ok(mut c) => {
            let logs = eq_log::resolve_log_path(std::path::Path::new(dir), &cfg.logs_dir);
            eq_log::start(eq_log::Platform::QueryServ, &logs, &mut c, false).await;
        }
        Err(e) => elog!("Log settings not loaded, no database connection: {e}"),
    }
    let rules = main_db.rules().await;
    log!("Rules {rules:?}");
    let listener = match TcpListener::bind((cfg.bind_address.as_str(), cfg.qs_port)).await {
        Ok(l) => l,
        Err(e) => {
            elog!("Cannot listen on port {}: {e}", cfg.qs_port);
            return 1;
        }
    };
    log!("Server (TCP) listener started on port [{}]", cfg.qs_port);
    // hosted: the process has the signal handler and stops this thread
    let signal = async {
        if hosted {
            std::future::pending::<i32>().await
        } else {
            eq_servertalk::shutdown_signal().await
        }
    };
    tokio::select! {
        r = serve(cfg, Tables::REAL, rules, listener) => if let Err(e) = r { log!("{e}"); return 1 },
        sig = signal => log!("Shutting down on signal [{sig}]"),
    }
    0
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
        Err(e) => elog!("LFGuild load failed: {e}"),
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

    let mut tick = eq_clock::interval(Duration::from_millis(1000));
    let mut lf_expire = eq_clock::interval(Duration::from_secs(60));
    lf_expire.tick().await;
    let batch_every = Duration::from_secs(rules.batch_interval_secs.max(0) as u64);
    let (mut last_batch, mut last_retention) = (eq_clock::Instant::now(), eq_clock::Instant::now());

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
                        None => elog!("Malformed ServerOP_PlayerEvent ({} bytes) dropped", p.len()),
                    },
                    _ => elog!("Unknown ServerOP Received [{op}]"),
                },
                Some(Ev::World(op, p)) => match op {
                    0 => {}
                    OP_SERVER_RELOAD_REQUEST => {
                        if Reader::new(&p).i32() == Some(RELOAD_LOGS) {
                            // queryserv/worldserver.cpp: LoadLogDatabaseSettings() then PlayerEventLogs::ReloadSettings()
                            match Db::connect(&cfg.db).pool.get_conn().await {
                                Ok(mut c) => {
                                    if let Err(e) = eq_log::instance().reload(&mut c).await {
                                        eq_log::log!(General, MySQLError, "Reloading log settings failed: {e}");
                                    }
                                }
                                Err(e) => elog!("Cannot reload log settings, no database connection: {e}"),
                            }
                            match db.settings(&PlayerEvents::settings_select(t)).await {
                                Ok(rows) => pe.apply(&rows),
                                Err(e) => elog!("Reload settings failed: {e}"),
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
                                None => elog!("Malformed LFGuild packet ({} bytes) dropped", p.len()),
                            },
                            Some(k) => log!("Received unhandled ServerOP_QueryServGeneric {k}"),
                            None => elog!("Malformed ServerOP_QueryServGeneric dropped"),
                        }
                    }
                    // GeneralQueryReceive: uint32 length, then the query text. World is trusted (shared key).
                    OP_QS_SEND_QUERY => match p.get(4..) {
                        Some(rest) => db.exec(&[cstr(rest)]).await,
                        None => elog!("Malformed ServerOP_QSSendQuery dropped"),
                    },
                    _ => log!("Unhandled opcode: {op}"),
                },
            },
            _ = tick.tick() => {
                // PlayerEventLogs::Process
                let fired = last_batch.elapsed() >= batch_every;
                if pe.due(fired, &rules) {
                    if fired { last_batch = eq_clock::Instant::now(); }
                    db.exec(&pe.process_batch(t)).await;
                }
                if last_retention.elapsed() >= PROCESS_RETENTION_INTERVAL {
                    last_retention = eq_clock::Instant::now();
                    db.exec(&pe.retention(t)).await;
                }
            }
            _ = lf_expire.tick() => db.exec(&lf.expire(now())).await,
        }
    }
}

/// WorldServer::Connect: ServertalkClient to world, reconnecting after 100 ms like the C++ timer, then
/// after longer waits while the link keeps failing (`eq_servertalk::Backoff`).
async fn world_client(addr: String, key: String, tx: UnboundedSender<Ev>) {
    let mut was_down_logged = false;
    let mut backoff = eq_servertalk::Backoff::new();
    loop {
        let mut up = None;
        if let Ok(s) = TcpStream::connect(&addr).await {
            let connected_at = eq_clock::real::now();
            log!("Connected to world at {addr}");
            was_down_logged = false;
            let (mut rd, w) = s.into_split();
            let (out, writer) = spawn_writer(w);
            let _ = out.send(handshake("QueryServ", &key));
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
                            let _ = out.send(handshake("QueryServ", &key));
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
            up = Some(connected_at.elapsed());
            let _ = tx.send(Ev::WorldDown);
            log!("Connection lost to world at {addr}, attempting to reconnect...");
        } else if !was_down_logged {
            log!("Error connecting to world at {addr}, attempting to reconnect...");
            was_down_logged = true;
        }
        if tx.is_closed() {
            return;
        }
        eq_clock::real::sleep(backoff.next(up)).await;
    }
}

/// ServertalkServer: accept connections; only identified "Zone" connections are routed.
async fn accept_zones(listener: TcpListener, key: String, tx: UnboundedSender<Ev>) {
    let mut next_id = 0u64;
    loop {
        let Ok((s, peer)) = listener.accept().await else {
            // an error that stays (no file descriptor left) is not tried again without a pause
            eq_clock::real::sleep(std::time::Duration::from_millis(100)).await;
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
                    match check_handshake(&p, key.as_bytes()) {
                        Handshake::Malformed => {
                            log!("Error parsing handshake from {peer}, dropping connection");
                            break 'conn;
                        }
                        Handshake::BadCredentials => {
                            log!(
                                "Got incoming connection with invalid credentials during handshake, dropping connection."
                            );
                            break 'conn;
                        }
                        Handshake::Accepted(ident) => {
                            identified = true;
                            if ident == b"Zone" {
                                zone = true;
                                let _ = tx.send(Ev::ZoneUp(id, out.clone()));
                            }
                        }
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
    let _ = eq_clock::real::timeout(Duration::from_secs(1), writer).await;
}
