//! eq-bot-run: run the scenario list against the servers named on the command line and print a JSON
//! report. Exit code 0 when every scenario passed, 1 when one failed, 2 for a usage error.
//!
//!   eq-bot-run --login 127.0.0.1:25999 --world 127.0.0.1:9000 --user NAME --pass PW \
//!              [--character NAME] [--server-id N] [--zone-host IP] [--scenarios a,b,c] [--timeout SECS]
//!   eq-bot-run --world HOST:PORT --ls-id N --key KEY ...      (no loginserver: a key world knows)
//!
//! The bot connects only to the addresses given here (and a zone server on the world's host, or on
//! `--allow-host`). The live server ports are refused unless `--allow-live-ports` is given.

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::time::Duration;

use eq_bot::Config;
use eq_bot::scenario::{self, Auth, Ctx};

const LIVE_PORTS: &[u16] = &[5998, 5999, 6000, 7778, 9000, 9001, 9500, 15900];

fn usage(msg: &str) -> ! {
    eprintln!("eq-bot-run: {msg}");
    eprintln!(
        "usage: eq-bot-run [--login HOST:PORT] --world HOST:PORT (--user U --pass P | --ls-id N --key K)\n\
         \x20      [--character NAME] [--server-id N] [--zone-host IP] [--allow-host IP]...\n\
         \x20      [--scenarios a,b,c] [--timeout SECS] [--allow-live-ports]\n\
         scenarios: {} (GM account also: gm_commands, player account: gm_refused)",
        scenario::ALL.join(",")
    );
    std::process::exit(2);
}

fn addr(s: &str) -> SocketAddr {
    s.to_socket_addrs()
        .ok()
        .and_then(|mut a| a.next())
        .unwrap_or_else(|| usage(&format!("bad address {s:?}")))
}

fn live(a: SocketAddr) -> bool {
    LIVE_PORTS.contains(&a.port()) || (7000..=7100).contains(&a.port())
}

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let (mut login, mut world, mut user, mut pass) = (None, None, None, None);
    let (mut ls_id, mut key, mut character, mut server_id) = (None, None, None, None);
    let (mut zone_host, mut hosts, mut names) = (None, vec![], None::<String>);
    let (mut timeout, mut allow_live) = (10u64, false);
    while let Some(a) = args.next() {
        let mut val = |what: &str| {
            args.next()
                .unwrap_or_else(|| usage(&format!("{what} needs a value")))
        };
        match a.as_str() {
            "--login" => login = Some(addr(&val(&a))),
            "--world" => world = Some(addr(&val(&a))),
            "--user" => user = Some(val(&a)),
            "--pass" => pass = Some(val(&a)),
            "--ls-id" => ls_id = val(&a).parse::<u32>().ok().or_else(|| usage("bad --ls-id")),
            "--key" => key = Some(val(&a)),
            "--character" => character = Some(val(&a)),
            "--server-id" => server_id = val(&a).parse::<u32>().ok(),
            "--zone-host" => {
                zone_host = val(&a)
                    .parse::<IpAddr>()
                    .ok()
                    .or_else(|| usage("bad --zone-host"))
            }
            "--allow-host" => hosts.push(
                val(&a)
                    .parse::<IpAddr>()
                    .unwrap_or_else(|_| usage("bad --allow-host")),
            ),
            "--scenarios" => names = Some(val(&a)),
            "--timeout" => timeout = val(&a).parse().unwrap_or_else(|_| usage("bad --timeout")),
            "--allow-live-ports" => allow_live = true,
            _ => usage(&format!("unknown argument {a:?}")),
        }
    }
    let world = world.unwrap_or_else(|| usage("--world is required"));
    if !allow_live && [Some(world), login].into_iter().flatten().any(live) {
        usage("that is a live server port; pass --allow-live-ports if you mean it");
    }
    let auth = match (user, pass, ls_id, key) {
        (Some(user), Some(pass), None, None) if login.is_some() => Auth::Login { user, pass },
        (None, None, Some(ls_id), Some(key)) => Auth::Key { ls_id, key },
        _ => usage("give --login with --user and --pass, or --ls-id with --key"),
    };
    let mut cfg = Config::new(world);
    cfg.login_addr = login;
    cfg.server_id = server_id;
    cfg.zone_host = zone_host;
    cfg.allowed_hosts = hosts;
    cfg.timeout = Duration::from_secs(timeout);
    let names: Vec<&str> = match &names {
        Some(n) => n.split(',').collect(),
        None => scenario::ALL.to_vec(),
    };
    let mut ctx = Ctx {
        cfg,
        auth,
        character,
        bot: None,
        chosen: String::new(),
    };
    let out = scenario::run(&names, &mut ctx).await;
    let report = scenario::report(&world.to_string(), &out);
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    std::process::exit(if out.iter().all(|o| o.ok) { 0 } else { 1 });
}
