//! eqlaunch against a fake world on a random localhost port. The "zone.exe" it
//! launches is this test binary itself: the launcher passes `<zone>:<port> <launcher>`,
//! libtest reads those as name filters, and `dummyzone_child` (matching the launcher
//! name) records its arguments and sleeps until it is terminated.
// a transport or an operator's tool: real time (docs/adr/0005-test-clock.md)
#![allow(clippy::disallowed_methods)]
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

const LAUNCHER: &str = "dummyzone";

#[test]
fn dummyzone_child() {
    let Ok(out) = std::env::var("EQLAUNCH_DUMMY_OUT") else {
        return;
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::fs::write(Path::new(&out).join("args.txt"), args.join(" ")).unwrap();
    std::thread::sleep(Duration::from_secs(30)); // killed long before this
}

struct Killer(Child);
impl Drop for Killer {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn read_frame(s: &mut TcpStream) -> (u8, Vec<u8>) {
    let mut h = [0u8; 5];
    s.read_exact(&mut h).expect("frame header");
    let mut p = vec![0u8; u32::from_le_bytes(h[..4].try_into().unwrap()) as usize];
    s.read_exact(&mut p).expect("frame body");
    (h[4], p)
}

fn read_message(s: &mut TcpStream) -> (u16, Vec<u8>) {
    let (kind, p) = read_frame(s);
    assert_eq!(kind, 5, "expected a servertalk message");
    let len = u32::from_le_bytes(p[..4].try_into().unwrap()) as usize;
    (u16::from_le_bytes([p[4], p[5]]), p[6..6 + len].to_vec())
}

fn send(s: &mut TcpStream, kind: u8, payload: &[u8]) {
    let mut f = (payload.len() as u32).to_le_bytes().to_vec();
    f.push(kind);
    f.extend_from_slice(payload);
    s.write_all(&f).unwrap();
}

fn send_message(s: &mut TcpStream, op: u16, data: &[u8]) {
    let mut p = (data.len() as u32).to_le_bytes().to_vec();
    p.extend_from_slice(&op.to_le_bytes());
    p.extend_from_slice(data);
    send(s, 5, &p);
}

fn zone_request(s: &mut TcpStream, command: u8, zone: &str, port: u16) {
    let mut p = [0u8; 36];
    p[0] = command;
    p[1..1 + zone.len()].copy_from_slice(zone.as_bytes());
    p[34..36].copy_from_slice(&port.to_le_bytes());
    send_message(s, 0x3001, &p);
}

/// Next LauncherZoneStatus: (short_name, start_count, running).
fn next_status(s: &mut TcpStream) -> (String, u32, u8) {
    loop {
        let (op, d) = read_message(s);
        if op == 0x3002 {
            assert_eq!(d.len(), 44);
            let name =
                String::from_utf8_lossy(&d[..d.iter().position(|&b| b == 0).unwrap()]).into_owned();
            return (
                name,
                u32::from_le_bytes(d[36..40].try_into().unwrap()),
                d[40],
            );
        }
    }
}

fn expect_connect(s: &mut TcpStream) {
    assert_eq!(read_frame(s), (4, b"Launcher\0testkey\0".to_vec()));
    let (op, d) = read_message(s);
    assert_eq!(op, 0x3000);
    assert_eq!(d.len(), 64);
    assert_eq!(&d[..LAUNCHER.len() + 1], b"dummyzone\0");
}

fn wait_for(path: &Path) -> String {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(10) {
        if let Ok(s) = std::fs::read_to_string(path) {
            if !s.is_empty() {
                return s;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("dummy zone never wrote {}", path.display());
}

#[test]
fn launcher_against_fake_world() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(![9000, 5998, 5999, 6000, 7778].contains(&port));

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("eqlaunch-it");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    let dummy = std::env::current_exe().unwrap();
    let cfg = serde_json::json!({"server": {
        "world": {"key": "testkey", "tcp": {"ip": "127.0.0.1", "port": port}},
        "launcher": {"exe": dummy.to_str().unwrap(), "timers": {"restart": "300", "reterminate": "300", "initial": "100", "interval": "100"}}
    }});
    std::fs::write(dir.join("eqemu_config.json"), cfg.to_string()).unwrap();

    let _launcher = Killer(
        Command::new(env!("CARGO_BIN_EXE_eqlaunch"))
            .arg(LAUNCHER)
            .current_dir(&dir)
            .env("EQLAUNCH_DUMMY_OUT", &dir)
            .spawn()
            .unwrap(),
    );

    let (mut s, _) = listener.accept().unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    expect_connect(&mut s);

    // A server hello makes the client handshake again; junk must be survived.
    send(&mut s, 2, &[]);
    expect_connect(&mut s);
    send(&mut s, 5, &[1]);
    send(&mut s, 5, &[0xff, 0xff, 0xff, 0xff, 0x01, 0x30, 7]);
    send_message(&mut s, 0x1234, &[1, 2, 3]);
    send_message(&mut s, 0x3001, &[0; 10]);
    send(&mut s, 77, &[9, 9]);

    zone_request(&mut s, 0, "testzone", 7000);
    assert_eq!(next_status(&mut s), ("testzone".into(), 1, 1));
    assert_eq!(wait_for(&dir.join("args.txt")), "testzone:7000 dummyzone");
    assert!(dir.join("logs").join("zone-testzone.log").is_file());
    zone_request(&mut s, 0, "testzone", 7000); // already running: no new process

    std::fs::remove_file(dir.join("args.txt")).unwrap();
    zone_request(&mut s, 1, "testzone", 0);
    assert_eq!(next_status(&mut s), ("testzone".into(), 1, 0)); // killed
    assert_eq!(next_status(&mut s), ("testzone".into(), 2, 1)); // started again
    wait_for(&dir.join("args.txt"));

    zone_request(&mut s, 2, "testzone", 0);
    assert_eq!(next_status(&mut s), ("testzone".into(), 2, 0));

    // World drops us: the launcher reconnects and identifies itself again.
    drop(s);
    let (mut s, _) = listener.accept().unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    expect_connect(&mut s);
    // The stopped zone was removed, so a stop is answered with silence and a start boots it fresh.
    zone_request(&mut s, 2, "testzone", 0);
    zone_request(&mut s, 0, "testzone", 0);
    assert_eq!(next_status(&mut s), ("testzone".into(), 1, 1));
    zone_request(&mut s, 2, "testzone", 0);
    assert_eq!(next_status(&mut s), ("testzone".into(), 1, 0));
}
