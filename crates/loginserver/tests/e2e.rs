//! End to end: run the real binary on spare ports with an unreachable database, then drive it with a
//! fake world over TCP and a fake RoF2/SoD (and Titanium) client over UDP. Never binds 5998/5999/6000.
// a test at the real rate (docs/adr/0005-test-clock.md)
#![allow(clippy::disallowed_methods)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, UdpSocket};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const TCP: u16 = 25998;
const SOD: u16 = 25999;
const TIT: u16 = 25996;
const LAR: u16 = 25997;
const WEB: u16 = 26000;

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn crc(data: &[u8], key: u32) -> u16 {
    let mut h = crc32fast::Hasher::new();
    h.update(&key.to_le_bytes());
    h.update(data);
    h.finalize() as u16
}

fn des(data: &[u8], enc: bool) -> Vec<u8> {
    use des::cipher::generic_array::GenericArray;
    use des::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
    let c = des::Des::new(&GenericArray::from([0u8; 8]));
    let mut buf = data.to_vec();
    buf.resize(data.len().div_ceil(8) * 8, 0);
    let mut prev = [0u8; 8];
    let orig = buf.clone();
    for (i, ch) in buf.chunks_mut(8).enumerate() {
        if enc {
            ch.iter_mut().zip(prev).for_each(|(b, p)| *b ^= p);
            c.encrypt_block(GenericArray::from_mut_slice(ch));
            prev.copy_from_slice(ch);
        } else {
            c.decrypt_block(GenericArray::from_mut_slice(ch));
            ch.iter_mut().zip(prev).for_each(|(b, p)| *b ^= p);
            prev.copy_from_slice(&orig[i * 8..i * 8 + 8]);
        }
    }
    buf
}

/// Bare-bones EQ reliable UDP client.
struct FakeClient {
    sock: UdpSocket,
    key: u32,
    seq_out: u16,
}

impl FakeClient {
    fn connect(port: u16) -> Self {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.connect(("127.0.0.1", port)).unwrap();
        sock.set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        let mut req = vec![0, 1];
        req.extend(3u32.to_be_bytes());
        req.extend(0xCAFEu32.to_be_bytes());
        req.extend(512u32.to_be_bytes());
        sock.send(&req).unwrap();
        let mut b = [0u8; 600];
        let n = sock.recv(&mut b).expect("session response");
        assert_eq!(n, 17, "OP_SessionResponse size");
        assert_eq!(&b[..2], &[0, 2]);
        assert_eq!(u32::from_be_bytes(b[2..6].try_into().unwrap()), 0xCAFE);
        assert_eq!(b[10], 2, "crc bytes");
        FakeClient {
            sock,
            key: u32::from_be_bytes(b[6..10].try_into().unwrap()),
            seq_out: 0,
        }
    }

    fn send_raw(&self, mut p: Vec<u8>) {
        let c = crc(&p, self.key);
        p.extend(c.to_be_bytes());
        self.sock.send(&p).unwrap();
    }

    fn send_app(&mut self, op: u16, payload: &[u8]) {
        let mut p = vec![0, 9];
        p.extend(self.seq_out.to_be_bytes());
        p.extend(op.to_le_bytes());
        p.extend_from_slice(payload);
        self.seq_out += 1;
        self.send_raw(p);
    }

    fn unpack(&self, p: &[u8], out: &mut Vec<Vec<u8>>, frag: &mut Vec<u8>, total: &mut usize) {
        if p.len() < 2 || p[0] != 0 {
            out.push(p.to_vec());
            return;
        }
        match p[1] {
            3 => {
                let mut i = 2;
                while i < p.len() {
                    let n = p[i] as usize;
                    self.unpack(&p[i + 1..i + 1 + n], out, frag, total);
                    i += 1 + n;
                }
            }
            9 => {
                self.send_raw(vec![0, 0x15, p[2], p[3]]);
                out.push(p[4..].to_vec());
            }
            0x0d => {
                self.send_raw(vec![0, 0x15, p[2], p[3]]);
                if *total == 0 {
                    *total = u32::from_be_bytes(p[4..8].try_into().unwrap()) as usize;
                    frag.extend_from_slice(&p[8..]);
                } else {
                    frag.extend_from_slice(&p[4..]);
                    if frag.len() >= *total {
                        out.push(std::mem::take(frag));
                        *total = 0;
                    }
                }
            }
            _ => {}
        }
    }

    /// Wait for an app packet with this opcode; returns its payload.
    fn expect(&self, op: u16, secs: u64) -> Vec<u8> {
        let end = Instant::now() + Duration::from_secs(secs);
        let (mut frag, mut total) = (vec![], 0);
        let mut b = [0u8; 2048];
        while Instant::now() < end {
            let Ok(n) = self.sock.recv(&mut b) else {
                continue;
            };
            let d = &b[..n];
            assert_eq!(
                u16::from_be_bytes([d[n - 2], d[n - 1]]),
                crc(&d[..n - 2], self.key),
                "server crc"
            );
            let mut apps = vec![];
            self.unpack(&d[..n - 2], &mut apps, &mut frag, &mut total);
            if let Some(a) = apps
                .into_iter()
                .find(|a| u16::from_le_bytes([a[0], a[1]]) == op)
            {
                return a[2..].to_vec();
            }
        }
        panic!("no app packet {op:#06x} within {secs}s");
    }
}

fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = (payload.len() as u32).to_le_bytes().to_vec();
    v.push(kind);
    v.extend_from_slice(payload);
    v
}

fn message(op: u16, data: &[u8]) -> Vec<u8> {
    let mut p = (data.len() as u32).to_le_bytes().to_vec();
    p.extend(op.to_le_bytes());
    p.extend_from_slice(data);
    frame(5, &p)
}

fn start() -> (Server, mpsc::Receiver<String>) {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("e2e_server");
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = serde_json::json!({
        "database": {"host": "127.0.0.1", "port": 1, "db": "peq", "user": "nobody", "password": "x"},
        "account": {"auto_create_accounts": false},
        "worldservers": {"unregistered_allowed": true, "show_player_count": true},
        "web_api": {"enabled": true, "port": WEB},
        "security": {"mode": 14, "allow_token_login": true},
        "general": {"listen_port": TCP, "bind_address": "127.0.0.1"},
        "client_configuration": {"titanium_port": TIT, "sod_port": SOD, "larion_port": LAR, "display_expansions": true, "max_expansions_mask": 524287}
    });
    std::fs::write(dir.join("login.json"), cfg.to_string()).unwrap();
    std::fs::write(dir.join("login_opcodes.conf"), "OP_SessionReady=0x0001\nOP_Login=0x0002\nOP_ServerListRequest=0x0004\nOP_PlayEverquestRequest=0x000d\nOP_PlayEverquestResponse=0x0021\nOP_ChatMessage=0x0016\nOP_LoginAccepted=0x0017\nOP_ServerListResponse=0x0018\n").unwrap();
    let sod = include_str!("sod_opcodes.conf");
    std::fs::write(dir.join("login_opcodes_sod.conf"), sod).unwrap();
    std::fs::write(dir.join("login_opcodes_larion.conf"), sod).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_rust-login"))
        .arg(&dir)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            println!("server: {l}");
            let _ = tx.send(l);
        }
    });
    let s = Server(child);
    wait_for(&rx, "[main] server started", 10);
    (s, rx)
}

fn wait_for(rx: &mpsc::Receiver<String>, needle: &str, secs: u64) {
    let end = Instant::now() + Duration::from_secs(secs);
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        if let Ok(l) = rx.recv_timeout(left)
            && l.contains(needle)
        {
            return;
        }
    }
    panic!("server never logged {needle:?}");
}

#[test]
fn world_registers_and_client_logs_in_far_enough() {
    let (_server, rx) = start();

    // fake world: handshake as ServertalkClient does, then NewLSInfo + LSStatus
    let mut w = TcpStream::connect(("127.0.0.1", TCP)).unwrap();
    w.write_all(&frame(4, b"World\0\0")).unwrap();
    let mut info = vec![0u8; 653];
    info[..10].copy_from_slice(b"Test World");
    info[201..203].copy_from_slice(b"tw");
    info[376..385].copy_from_slice(b"127.0.0.1"); // local address
    w.write_all(&message(0x1008, &info)).unwrap();
    let mut st = 5i32.to_le_bytes().to_vec();
    st.extend(5i32.to_le_bytes());
    st.extend(2i32.to_le_bytes());
    w.write_all(&message(0x1001, &st)).unwrap();
    wait_for(&rx, "world registered", 15);

    // fake RoF2/SoD client: session, SessionReady -> handshake reply
    let mut c = FakeClient::connect(SOD);
    c.send_app(0x0001, &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let hs = c.expect(0x0017, 5);
    assert_eq!(
        hs,
        vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 101, 0, 0, 0, 0, 0]
    );

    // server list shows the world with its local address (client is on the world's IP)
    let mut req = 4u32.to_le_bytes().to_vec();
    req.extend([0; 6]);
    c.send_app(0x0004, &req);
    let list = c.expect(0x0019, 5);
    assert_eq!(&list[..4], &4u32.to_le_bytes());
    assert_eq!(
        u32::from_le_bytes(list[16..20].try_into().unwrap()),
        1,
        "server count"
    );
    let rest = &list[20..];
    assert!(rest.starts_with(b"127.0.0.1\0"));
    assert!(rest.windows(11).any(|x| x == b"Test World\0"));
    assert!(
        rest.ends_with(&[0, 0, 0, 0, 5, 0, 0, 0]),
        "status up, 5 players"
    );

    // login: DES-encrypted credentials; the DB is unreachable and auto create is off -> error 105
    let mut login = vec![3, 0, 0, 0, 0, 2, 0, 0, 0, 0];
    login.extend(des(b"nobody\0secret\0", true));
    c.send_app(0x0002, &login);
    let acc = c.expect(0x0018, 15);
    assert_eq!(acc.len(), 90);
    let reply = des(&acc[10..74], false);
    assert_eq!(reply[0], 0, "not successful");
    assert_eq!(i32::from_le_bytes(reply[1..5].try_into().unwrap()), 105);

    // Titanium port uses its own opcodes
    let mut t = FakeClient::connect(TIT);
    t.send_app(0x0001, &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(t.expect(0x0016, 5).len(), 17);

    // web API healthcheck logs in over UDP as healthcheckuser and reports the error id (105)
    let mut h = TcpStream::connect(("127.0.0.1", WEB)).unwrap();
    h.write_all(b"GET /probes/healthcheck HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut resp = String::new();
    h.read_to_string(&mut resp).unwrap();
    assert!(resp.contains("\"status\": 105"), "{resp}");

    // unknown endpoint gets OP_OutOfSession
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    s.send_to(&[0, 9, 0, 0, 1, 0], ("127.0.0.1", SOD)).unwrap();
    let mut b = [0u8; 16];
    let (n, _) = s.recv_from(&mut b).unwrap();
    assert_eq!(&b[..n], &[0, 0x1d, 0, 0, 0, 0]);
}
