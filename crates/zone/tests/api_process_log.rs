//! `rust-zone` is one zone to a process: the lines its other threads log reach its websocket subscribers. A
//! test binary of its own, because the first zone of a process that listens takes those lines.
// a test at the real rate (docs/adr/0005-test-clock.md)
#![allow(clippy::disallowed_methods)]

use std::time::Duration;

use rust_zone::Server;
use rust_zone::config::{Config, DbCfg};
use rust_zone::db::Db;

#[tokio::test]
async fn a_line_from_another_thread_reaches_the_process_zone() {
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let cfg = Config {
        zone_port: port,
        telnet_ip: "127.0.0.1".into(),
        bind_address: "127.0.0.1".into(),
        ..Default::default()
    };
    let db = Db::connect(&DbCfg {
        host: "127.0.0.1".into(),
        port: 1,
        ..Default::default()
    });
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut s = Server::new(cfg, db, tx);
    // the first pass with a zone port opens the websocket
    s.process().await;
    let mut lines = s.subscribe_log();
    std::thread::spawn(|| eq_log::error!("a line from a thread of its own"))
        .join()
        .unwrap();
    let heard = tokio::time::timeout(Duration::from_secs(5), async {
        while !lines.recv().await.unwrap().1.contains("thread of its own") {}
    })
    .await;
    assert!(heard.is_ok());
}
