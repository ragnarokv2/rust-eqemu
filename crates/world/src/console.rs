//! The world telnet console (common/net/console_server*.cpp): the line protocol and login of one connection as a
//! state machine (`Session`), so it can be tested without a socket; `serve` binds the configured address and
//! feeds each connection's lines to the world loop, whose `console_command` (console_cmds.rs) answers them.
//! Not ported: the `api`, `czcast`, `czmove`, `wwcast`, `wwmove`, `wwmarquee` and `reloadzonequests` commands.

use crate::world::Ev;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::UnboundedSender;

pub const MAX_CONSOLE_LINE_LENGTH: usize = 1024;
/// ConsoleLoginStatus: the least account status that may log in
pub const CONSOLE_LOGIN_STATUS: i16 = 50;
const STATUS_MAX: i16 = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    WaitingForLogin,
    WaitingForPassword,
    LoggedIn,
    Failed,
}

/// What a connection asks of the world loop.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// the user name and password just typed
    Login(String, String),
    /// a logged in user's command line
    Command(String),
}

pub struct Session {
    pub state: State,
    pub user: String,
    pub user_id: u32,
    pub admin: i16,
    pub accept_messages: bool,
    line: Vec<u8>,
    pending_user: String,
    /// bytes to write to the socket
    pub out: Vec<u8>,
    pub disconnect: bool,
}

impl Session {
    /// ConsoleServerConnection::ConsoleServerConnection; localhost is an admin without a login.
    pub fn new(addr: &SocketAddr) -> Session {
        let mut s = Session {
            state: State::WaitingForLogin,
            user: String::new(),
            user_id: 0,
            admin: 0,
            accept_messages: false,
            line: vec![],
            pending_user: String::new(),
            out: vec![],
            disconnect: false,
        };
        s.send_line(&format!(
            "Establishing connection from: {}:{}",
            addr.ip(),
            addr.port()
        ));
        let ip = addr.ip().to_string();
        if ip.contains("127.0.0.1") || ip.contains("::0") {
            s.send_line("Connection established from localhost, assuming admin");
            s.state = State::LoggedIn;
            s.admin = STATUS_MAX;
            s.send_prompt();
        } else {
            s.send("Username: ");
        }
        s
    }

    pub fn send(&mut self, m: &str) {
        self.out.extend_from_slice(m.as_bytes());
    }

    /// SendLine: the text, then "\n\r" (the C++ order)
    pub fn send_line(&mut self, m: &str) {
        self.send(m);
        self.out.extend_from_slice(&[10, 13]);
    }

    pub fn send_prompt(&mut self) {
        let p = format!("{}> ", self.user);
        self.send(&p);
    }

    /// OnRead: telnet option bytes are skipped, backspace edits, a newline ends the line.
    pub fn on_read(&mut self, data: &[u8]) -> Vec<Action> {
        let mut acts = vec![];
        let mut i = 0;
        while i < data.len() {
            let c = data[i];
            match c {
                0 => self.line.clear(),
                10 => {
                    let cmd = String::from_utf8_lossy(&self.line).into_owned();
                    self.line.clear();
                    if let Some(a) = self.process(cmd) {
                        acts.push(a);
                    }
                }
                13 => {}
                8 => {
                    self.line.pop();
                }
                255 => {
                    i += 1;
                    if let Some(&o) = data.get(i) {
                        if o == 255 {
                            // an escaped 255 is not printable: dropped, as in the C++
                        } else if (251..=254).contains(&o) {
                            i += 1;
                        }
                    }
                }
                _ => {
                    if self.line.len() < MAX_CONSOLE_LINE_LENGTH && (0x20..0x7f).contains(&c) {
                        self.line.push(c);
                    }
                }
            }
            i += 1;
        }
        acts
    }

    fn process(&mut self, cmd: String) -> Option<Action> {
        match self.state {
            State::WaitingForLogin => {
                self.pending_user = cmd;
                self.state = State::WaitingForPassword;
                self.send("Password: ");
                None
            }
            State::WaitingForPassword => {
                Some(Action::Login(std::mem::take(&mut self.pending_user), cmd))
            }
            State::LoggedIn => Some(Action::Command(cmd)),
            State::Failed => None,
        }
    }

    /// The world's answer to a login: (account id, name, status); id 0 = bad password.
    pub fn login_result(&mut self, id: u32, name: String, status: i16) {
        if id == 0 || status < CONSOLE_LOGIN_STATUS {
            self.state = State::Failed;
            self.send_line("Access denied");
            self.disconnect = true;
            return;
        }
        self.user = name;
        self.user_id = id;
        self.admin = status;
        self.state = State::LoggedIn;
        self.send_prompt();
    }

    /// QueueMessage: a chat line shown above the prompt (and the half typed command redrawn).
    pub fn queue_message(&mut self, msg: &str) {
        if !self.accept_messages {
            return;
        }
        if self.line.is_empty() {
            let n = self.user.len() + 2;
            self.send(&"\x08".repeat(n));
            self.send_line(msg);
            self.send_prompt();
        } else {
            let cmd = String::from_utf8_lossy(&self.line).into_owned();
            let n = self.user.len() + 2 + cmd.len();
            self.send(&"\x08".repeat(n));
            if msg.len() < cmd.len() {
                self.send(msg);
                self.send(&" ".repeat(2 + cmd.len() - msg.len()));
                self.out.extend_from_slice(&[10, 13]);
            } else {
                self.send_line(msg);
            }
            self.send_prompt();
            self.send(&cmd);
        }
    }
}

/// ConsoleServer::ProcessCommand's split: the command lowercased, the rest as arguments.
pub fn split_command(cmd: &str) -> Option<(String, Vec<String>)> {
    let mut it = cmd.split(' ');
    let c = it.next()?.to_lowercase();
    Some((c, it.map(str::to_string).collect()))
}

/// Events from the sockets to the world loop.
pub enum ConsoleEv {
    Open(u64, SocketAddr, UnboundedSender<Vec<u8>>),
    Lines(u64, Vec<u8>),
    Closed(u64),
}

/// Listen on `addr`; every connection reports to `ev`.
pub async fn serve(listener: TcpListener, ev: UnboundedSender<Ev>) {
    let mut next = 1u64;
    loop {
        let Ok((sock, peer)) = listener.accept().await else {
            // an error that stays (no file descriptor left) is not tried again without a pause
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            continue;
        };
        let id = next;
        next += 1;
        tokio::spawn(connection(id, sock, peer, ev.clone()));
    }
}

async fn connection(id: u64, sock: TcpStream, peer: SocketAddr, ev: UnboundedSender<Ev>) {
    let (mut rd, mut wr) = sock.into_split();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    if ev.send(Ev::Console(ConsoleEv::Open(id, peer, tx))).is_err() {
        return;
    }
    let writer = tokio::spawn(async move {
        // an empty write is the world's "disconnect" mark
        while let Some(b) = rx.recv().await {
            if b.is_empty() {
                break;
            }
            if wr.write_all(&b).await.is_err() {
                break;
            }
        }
    });
    let mut buf = [0u8; 1024];
    loop {
        match rd.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if ev
                    .send(Ev::Console(ConsoleEv::Lines(id, buf[..n].to_vec())))
                    .is_err()
                {
                    break;
                }
            }
        }
        if writer.is_finished() {
            break;
        }
    }
    let _ = ev.send(Ev::Console(ConsoleEv::Closed(id)));
    writer.abort();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn localhost_is_admin_without_a_login() {
        let mut s = Session::new(&addr("127.0.0.1:5000"));
        assert_eq!(s.state, State::LoggedIn);
        assert_eq!(s.admin, 255);
        assert!(String::from_utf8_lossy(&s.out).contains("assuming admin"));
        s.out.clear();
        let a = s.on_read(b"who am\x08i\r\n");
        assert_eq!(a, vec![Action::Command("who ai".into())]);
    }

    #[test]
    fn a_remote_login_asks_for_user_then_password_and_checks_the_status() {
        let mut s = Session::new(&addr("10.0.0.5:5000"));
        assert!(String::from_utf8_lossy(&s.out).ends_with("Username: "));
        assert!(s.on_read(b"bob\r\n").is_empty());
        let a = s.on_read(b"pw\r\n");
        assert_eq!(a, vec![Action::Login("bob".into(), "pw".into())]);
        s.out.clear();
        s.login_result(3, "bob".into(), 40);
        assert!(s.disconnect && String::from_utf8_lossy(&s.out).starts_with("Access denied"));
        let mut s = Session::new(&addr("10.0.0.5:5000"));
        s.on_read(b"bob\npw\n");
        s.out.clear();
        s.login_result(3, "bob".into(), 100);
        assert_eq!(
            (s.state, s.admin, s.out.as_slice()),
            (State::LoggedIn, 100, &b"bob> "[..])
        );
    }

    #[test]
    fn telnet_options_and_control_bytes_are_skipped() {
        let mut s = Session::new(&addr("127.0.0.1:1"));
        let a = s.on_read(&[255, 251, 1, b'h', 255, 255, b'i', 10]);
        assert_eq!(a, vec![Action::Command("hi".into())]);
    }

    #[test]
    fn split_lowercases_the_command_only() {
        assert_eq!(
            split_command("TELL Bob Hi"),
            Some(("tell".into(), vec!["Bob".into(), "Hi".into()]))
        );
    }

    #[test]
    fn queued_messages_need_accept_messages_and_redraw_the_prompt() {
        let mut s = Session::new(&addr("127.0.0.1:1"));
        s.user = "ab".into();
        s.out.clear();
        s.queue_message("x");
        assert!(s.out.is_empty());
        s.accept_messages = true;
        s.queue_message("hello");
        assert_eq!(s.out, b"\x08\x08\x08\x08hello\n\rab> ".to_vec());
    }
}
