//! rust-world: drop-in for world.exe. Run from the server folder (or pass it):
//! `rust-world [server folder]`. Reads eqemu_config.json there, listens on the world TCP port
//! (servertalk) and UDP 9000 (clients), and connects to the configured loginservers.

use std::path::PathBuf;

use rust_world::config::Config;
use rust_world::db::Db;
use rust_world::rules::Rules;
use rust_world::{Ev, World, boot, world};

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(1);
}

fn main() {
    rust_world::run_big_stack(world_main());
}

async fn world_main() {
    let dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    if dir.to_string_lossy().starts_with('-') {
        die("usage: rust-world [server folder]");
    }
    println!("[main] Loading server configuration");
    let path = dir.join("eqemu_config.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        die(&format!(
            "Loading server configuration failed ({}): {e}",
            path.display()
        ))
    });
    let cfg = Config::parse(&text)
        .unwrap_or_else(|e| die(&format!("Loading server configuration failed: {e}")));
    println!(
        "[main] Connecting to MySQL [{}]@[{}]:[{}]",
        cfg.db_user, cfg.db_host, cfg.db_port
    );
    let pool = mysql_async::Pool::new(eq_db_repos::conn::opts(
        &cfg.db_host,
        cfg.db_port,
        &cfg.db_user,
        &cfg.db_pass,
        &cfg.db_name,
    ));
    let db = Db::new(pool);
    if !db.ping().await {
        die("Cannot continue without a database connection");
    }
    if !cfg.content_db_host.is_empty() {
        println!("[main] content_database is set: this port reads content from the main database");
    }
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let tcp_port = cfg.world_tcp_port;
    let key = cfg.shared_key.clone();
    let logins: Vec<(String, u16)> = cfg
        .logins
        .iter()
        .map(|l| (l.host.clone(), l.port))
        .collect();
    let mut w = World::new(cfg, Rules::default(), db, tx.clone());
    if let Err(e) = boot(&mut w).await {
        die(&e);
    }
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", tcp_port))
        .await
        .unwrap_or_else(|e| die(&format!("World port [{tcp_port}] already in use ({e})")));
    println!("[main] Server (TCP) listener started on port [{tcp_port}]");
    tokio::spawn(world::servertalk_server(
        listener,
        key.into_bytes(),
        tx.clone(),
    ));
    if w.cfg.telnet_enabled {
        println!("[main] telnet console is enabled in the config but not ported; not listening");
    }
    for (i, (host, port)) in logins.into_iter().enumerate() {
        println!("[main] Added loginserver [{host}]:[{port}]");
        if port == 0 || host.is_empty() {
            println!("[main] Connect info incomplete, cannot connect: [{host}:{port}]");
            continue;
        }
        tokio::spawn(world::ls_client(i, host, port, tx.clone()));
    }
    w.start_client_listener(9000).await;
    let stx = tx.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = stx.send(Ev::Shutdown);
        }
    });
    world::run(w, rx).await;
}
