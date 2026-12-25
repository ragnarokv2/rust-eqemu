//! eqlaunch: connects to world over servertalk and starts, stops and restarts
//! zone processes on request. Port of eqlaunch/{eqlaunch,worldserver,zone_launch}.cpp
//! and the Windows half of common/proc_launcher.cpp.
// a transport or an operator's tool: real time (docs/adr/0005-test-clock.md)
#![allow(clippy::disallowed_methods)]
use eqemu_tools::config::Config;
use eqemu_tools::servertalk::{self, Event};
use eqemu_tools::strings::strn0cpy;
use std::collections::BTreeMap;
#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const OP_EMOTE_MESSAGE: u16 = 0x0009;
const OP_KEEP_ALIVE: u16 = 0x0001;
const OP_GROUP_ID_REPLY: u16 = 0x0031;
const OP_LAUNCHER_CONNECT_INFO: u16 = 0x3000;
const OP_LAUNCHER_ZONE_REQUEST: u16 = 0x3001;
const OP_LAUNCHER_ZONE_STATUS: u16 = 0x3002;
const ZONE_REQUEST_SIZE: usize = 36; // sizeof(LauncherZoneRequest): u8, char[33], pad, u16
const ZONE_STATUS_SIZE: usize = 44; // sizeof(LauncherZoneStatus): char[33], pad, u32, u8, pad

/// `Log(Logs::Detail, Logs::Launcher, ..)`: upstream's launcher lines are Detail level, so nothing prints unless the
/// Launcher category is enabled (the launcher never loads logsys_categories upstream either). Failures use `elog!`.
macro_rules! log {
    ($($t:tt)*) => { eq_log::log!(Detail, Launcher, $($t)*) };
}
macro_rules! elog {
    ($($t:tt)*) => { eq_log::error!($($t)*) };
}

/// common/timer.cpp Timer, on the launcher's millisecond clock.
#[derive(Clone, Copy)]
struct Timer {
    start: u32,
    time: u32,
    at_trigger: u32,
    enabled: bool,
}

impl Timer {
    fn new(time: u32, now: u32) -> Timer {
        Timer {
            start: now,
            time,
            at_trigger: time,
            enabled: time != 0,
        }
    }
    fn check(&mut self, now: u32, reset: bool) -> bool {
        if self.enabled && now.wrapping_sub(self.start) > self.time {
            if reset {
                self.start = now;
                self.time = self.at_trigger;
            }
            return true;
        }
        false
    }
    fn start_ms(&mut self, time: u32, now: u32) {
        self.start = now;
        self.enabled = true;
        if time != 0 {
            self.time = time;
            self.at_trigger = time;
        }
    }
    fn trigger(&mut self, now: u32) {
        self.enabled = true;
        self.time = self.at_trigger;
        self.start = now.wrapping_sub(self.time).wrapping_sub(1);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    StartPending,
    Started,
    RestartPending,
    StopPending,
    Stopped,
}

struct Zone {
    state: State,
    name: String,
    port: u16,
    timer: Timer,
    pid: Option<u32>,
    start_count: u32,
    kill_fails: u32,
}

impl Zone {
    fn is_running(&self) -> bool {
        matches!(
            self.state,
            State::Started | State::StopPending | State::RestartPending
        )
    }
}

/// Everything a zone needs besides itself: ProcLauncher, the shared start timer, world link.
struct Ctx {
    cfg: Config,
    launcher_name: String,
    procs: BTreeMap<u32, (Child, String)>,
    s_running: i32,
    s_start_timer: Timer,
    now: u32,
    connected: bool,
    out: Vec<Vec<u8>>,
}

impl Ctx {
    fn send_status(&mut self, z: &Zone) {
        if !self.connected {
            return; // InternalSend drops packets while disconnected
        }
        let mut p = [0u8; ZONE_STATUS_SIZE];
        strn0cpy(&mut p[0..32], z.name.as_bytes());
        p[36..40].copy_from_slice(&z.start_count.to_le_bytes());
        p[40] = u8::from(z.is_running());
        self.out
            .push(servertalk::message(OP_LAUNCHER_ZONE_STATUS, &p));
    }

    /// ProcLauncher::Launch. CreateProcess resolves a relative program against the
    /// current directory (no PATH search), so do the same.
    fn launch(&mut self, z: &Zone) -> Option<u32> {
        let program = std::env::current_dir()
            .map(|d| d.join(&self.cfg.zone_exe))
            .unwrap_or_else(|_| PathBuf::from(&self.cfg.zone_exe));
        let arg = if z.port != 0 {
            format!("{}:{}", z.name, z.port)
        } else {
            z.name.clone()
        };
        let log_file = format!("{}{}{}", self.cfg.log_prefix, z.name, self.cfg.log_suffix);
        let mut cmd = Command::new(&program);
        cmd.arg(arg).arg(&self.launcher_name);
        if !log_file.is_empty() {
            match std::fs::File::create(&log_file).and_then(|f| Ok((f.try_clone()?, f))) {
                Ok((a, b)) => {
                    cmd.stdin(Stdio::null()).stdout(a).stderr(b);
                }
                Err(e) => elog!("Unable to open zone log {log_file}: {e}"),
            }
        }
        match cmd.spawn() {
            Ok(child) => {
                let pid = child.id();
                self.procs.insert(pid, (child, z.name.clone()));
                Some(pid)
            }
            Err(e) => {
                elog!("CreateProcess failed for {}: {e}", program.display());
                None
            }
        }
    }

    /// ProcLauncher::Terminate (Windows: TerminateProcess(h, 0); elsewhere: kill(pid, SIGTERM)). Always graceful, as
    /// every caller here passes `graceful = true`; `shutdown` kills what is left.
    fn terminate(&mut self, pid: u32) -> bool {
        match self.procs.get(&pid) {
            #[cfg(windows)]
            // SAFETY: the handle belongs to a Child we still own.
            Some((child, _)) => unsafe {
                windows_sys::Win32::System::Threading::TerminateProcess(child.as_raw_handle(), 0)
                    != 0
            },
            #[cfg(unix)]
            // SAFETY: kill(2) with a pid of a child we have not yet reaped (it is removed from `procs` once waited).
            Some((child, _)) => unsafe {
                libc::kill(child.id() as libc::pid_t, libc::SIGTERM) == 0
            },
            None => false,
        }
    }
}

struct Launcher {
    zones: BTreeMap<String, Zone>,
    ctx: Ctx,
}

impl Launcher {
    fn new(cfg: Config, launcher_name: String) -> Launcher {
        Launcher {
            zones: BTreeMap::new(),
            ctx: Ctx {
                cfg,
                launcher_name,
                procs: BTreeMap::new(),
                s_running: 0,
                s_start_timer: Timer::new(1, 0),
                now: 0,
                connected: false,
                out: Vec::new(),
            },
        }
    }

    /// WorldServer::OnConnected, preceded by the client's SendHandshake.
    fn on_connected(&mut self) {
        let c = &mut self.ctx;
        c.out
            .push(servertalk::handshake("Launcher", &c.cfg.shared_key));
        let mut p = [0u8; 64];
        strn0cpy(&mut p, c.launcher_name.as_bytes());
        c.out
            .push(servertalk::message(OP_LAUNCHER_CONNECT_INFO, &p));
        for z in self.zones.values() {
            c.send_status(z);
        }
    }

    fn handle(&mut self, ev: Event) {
        let (op, data) = match ev {
            Event::Hello => return self.on_connected(),
            Event::Malformed => {
                return elog!("Error parsing message from server: truncated packet")
            }
            Event::Message(op, data) => (op, data),
        };
        match op {
            0 | OP_EMOTE_MESSAGE | OP_KEEP_ALIVE | OP_GROUP_ID_REPLY => {}
            OP_LAUNCHER_ZONE_REQUEST => {
                if data.len() != ZONE_REQUEST_SIZE {
                    return elog!("Invalid size of LauncherZoneRequest: {}", data.len());
                }
                let raw = &data[1..34];
                let name = String::from_utf8_lossy(
                    &raw[..raw.iter().position(|&b| b == 0).unwrap_or(raw.len())],
                )
                .into_owned();
                let port = u16::from_le_bytes([data[34], data[35]]);
                self.zone_request(data[0], name, port);
            }
            _ => elog!("Unknown opcode 0x{op:x} from World of len {}", data.len()),
        }
    }

    fn zone_request(&mut self, command: u8, name: String, port: u16) {
        let now = self.ctx.now;
        match command {
            0 => {
                if self.zones.contains_key(&name) {
                    log!("World told us to start zone {name}, but it is already running.");
                } else {
                    log!("World told us to start zone {name}.");
                    let mut timer = Timer::new(self.ctx.cfg.restart_wait, now);
                    timer.trigger(now); // boot the first time without waiting
                    let z = Zone {
                        state: State::StartPending,
                        name: name.clone(),
                        port,
                        timer,
                        pid: None,
                        start_count: 0,
                        kill_fails: 0,
                    };
                    self.zones.insert(name, z);
                }
            }
            1 => match self.zones.get_mut(&name) {
                None => log!("World told us to restart zone {name}, but it is not running."),
                Some(z) => {
                    log!("World told us to restart zone {name}.");
                    restart(z, &mut self.ctx);
                }
            },
            2 => match self.zones.get_mut(&name) {
                None => log!("World told us to stop zone {name}, but it is not running."),
                Some(z) => {
                    log!("World told us to stop zone {name}.");
                    stop(z, &mut self.ctx);
                }
            },
            _ => {}
        }
    }

    /// The 32 ms loop body: reap dead children, run every zone, drop stopped ones.
    fn tick(&mut self, now: u32) {
        self.ctx.now = now;
        let dead: Vec<u32> = self
            .ctx
            .procs
            .iter_mut()
            .filter_map(|(&pid, (c, _))| (!matches!(c.try_wait(), Ok(None))).then_some(pid))
            .collect();
        for pid in dead {
            if let Some((_, zone)) = self.ctx.procs.remove(&pid) {
                // The C++ calls a handler that may already be deleted; only notify the zone that owns this pid.
                if let Some(z) = self.zones.get_mut(&zone).filter(|z| z.pid == Some(pid)) {
                    on_terminate(z, &mut self.ctx);
                }
            }
        }
        let names: Vec<String> = self.zones.keys().cloned().collect();
        for n in names {
            let keep = process(self.zones.get_mut(&n).unwrap(), &mut self.ctx);
            if !keep {
                self.zones.remove(&n);
            }
        }
    }

    fn shutdown(&mut self) {
        for z in self.zones.values_mut() {
            stop(z, &mut self.ctx);
        }
        for (_, (mut c, _)) in std::mem::take(&mut self.ctx.procs) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn start(z: &mut Zone, c: &mut Ctx) {
    z.pid = c.launch(z);
    if z.pid.is_none() {
        log!(
            "Failure to launch '{} {} {}'. ",
            c.cfg.zone_exe,
            z.name,
            c.launcher_name
        );
        z.timer.start_ms(c.cfg.restart_wait, c.now);
        return;
    }
    z.start_count += 1;
    z.state = State::Started;
    c.s_running += 1;
    z.kill_fails = 0;
    c.send_status(z);
    log!("Zone {} has been started.", z.name);
}

fn restart(z: &mut Zone, c: &mut Ctx) {
    match z.state {
        State::RestartPending => log!(
            "Restart of zone {} requested when a restart is already pending.",
            z.name
        ),
        State::StartPending => log!("Restart of {} before it has started. Ignoring.", z.name),
        State::Started => {
            let Some(pid) = z.pid else { return };
            if !c.terminate(pid) {
                log!(
                    "Failed to terminate zone {}. Giving up and moving to stopped.",
                    z.name
                );
                z.state = State::Stopped;
                return;
            }
            log!("Termination signal sent to zone {}.", z.name);
            z.timer.start_ms(c.cfg.terminate_wait, c.now);
            z.state = State::RestartPending;
        }
        State::StopPending => log!(
            "Restart of zone {} requested when a stop is pending. Ignoring.",
            z.name
        ),
        State::Stopped => log!("Restart requested when zone {} is already stopped.", z.name),
    }
}

fn stop(z: &mut Zone, c: &mut Ctx) {
    match z.state {
        State::StartPending => {
            log!("Stopping zone {} before it has started.", z.name);
            z.state = State::Stopped;
        }
        State::Started | State::RestartPending | State::StopPending => {
            let Some(pid) = z.pid else { return };
            if !c.terminate(pid) {
                log!(
                    "Failed to terminate zone {}. Giving up and moving to stopped.",
                    z.name
                );
                z.state = State::Stopped;
                return;
            }
            log!("Termination signal sent to zone {}.", z.name);
            z.timer.start_ms(c.cfg.terminate_wait, c.now);
            z.state = State::StopPending;
        }
        State::Stopped => log!("Stop requested when zone {} is already stopped.", z.name),
    }
}

/// ZoneLaunch::Process; false = remove this zone.
fn process(z: &mut Zone, c: &mut Ctx) -> bool {
    let now = c.now;
    match z.state {
        State::StartPending => {
            if z.timer.check(now, false) && c.s_start_timer.check(now, false) {
                z.timer.enabled = false;
                log!("Starting zone {}", z.name);
                start(z, c);
                let wait = if c.s_running == 1 {
                    c.cfg.initial_boot_wait
                } else {
                    c.cfg.zone_boot_interval
                };
                log!(
                    "Waiting {wait} milliseconds before booting the {} zone.",
                    if c.s_running == 1 { "second" } else { "next" }
                );
                c.s_start_timer.start_ms(wait, now);
            }
        }
        State::Started => {}
        State::RestartPending => {
            if z.timer.check(now, true) {
                log!("Zone {} refused to die, killing again.", z.name);
                restart(z, c);
            }
        }
        State::StopPending => {
            if z.timer.check(now, true) {
                z.kill_fails += 1;
                if z.kill_fails > 5 {
                    log!(
                        "Zone {} refused to die, giving up and acting like its dead.",
                        z.name
                    );
                    z.state = State::Stopped;
                    c.s_running -= 1;
                    c.send_status(z);
                } else {
                    log!("Zone {} refused to die, killing again.", z.name);
                    stop(z, c);
                }
            }
        }
        State::Stopped => return false,
    }
    true
}

/// ZoneLaunch::OnTerminate: the child process exited.
fn on_terminate(z: &mut Zone, c: &mut Ctx) {
    c.s_running -= 1;
    match z.state {
        State::StartPending | State::Started => {
            log!("Zone {} has gone down. Restart timer started.", z.name);
            z.state = State::StartPending;
            z.timer.start_ms(c.cfg.restart_wait, c.now);
        }
        State::RestartPending => {
            log!(
                "Zone {} has terminated. Transitioning to starting state.",
                z.name
            );
            z.state = State::StartPending;
        }
        State::StopPending => {
            log!(
                "Zone {} has terminated. Transitioning to stopped state.",
                z.name
            );
            z.state = State::Stopped;
        }
        State::Stopped => log!(
            "Notified of zone {} terminating when we thought it was stopped.",
            z.name
        ),
    }
    c.send_status(z);
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    eq_log::init(eq_log::Platform::Launch);
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 2 || args[1].is_empty() {
        log!("You must specfify a launcher name as the first argument to this program.");
        return ExitCode::from(1);
    }
    log!("Loading server configuration..");
    let cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => {
            elog!("Loading server configuration failed. {e}");
            return ExitCode::from(1);
        }
    };
    let addr = (cfg.world_ip.clone(), cfg.world_tcp_port);
    let mut l = Launcher::new(cfg, args[1].clone());

    let clock = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(32));
    let mut reconnect = tokio::time::interval(Duration::from_millis(100));
    let mut conn: Option<TcpStream> = None;
    let mut connecting: Option<tokio::task::JoinHandle<std::io::Result<TcpStream>>> = None;
    let mut rbuf = servertalk::FrameReader::default();
    let mut tmp = [0u8; 8192];
    let ctrl_c = eq_servertalk::shutdown_signal();
    tokio::pin!(ctrl_c);
    log!("Starting main loop...");

    loop {
        let mut drop_conn = false;
        tokio::select! {
            sig = &mut ctrl_c => { log!("Caught signal [{sig}]"); break; }
            _ = tick.tick() => l.tick(clock.elapsed().as_millis() as u32),
            _ = reconnect.tick(), if conn.is_none() && connecting.is_none() && addr.1 != 0 => {
                let a = addr.clone();
                connecting = Some(tokio::spawn(async move { TcpStream::connect(a).await }));
            }
            r = async { connecting.as_mut().unwrap().await }, if connecting.is_some() => {
                connecting = None;
                match r {
                    Ok(Ok(s)) => {
                        log!("Connected to {}:{}", addr.0, addr.1);
                        let _ = s.set_nodelay(true);
                        conn = Some(s);
                        rbuf = servertalk::FrameReader::default();
                        l.ctx.connected = true;
                        l.on_connected();
                    }
                    _ => elog!("Error connecting to {}:{}, attempting to reconnect...", addr.0, addr.1),
                }
            }
            r = async { conn.as_mut().unwrap().read(&mut tmp).await }, if conn.is_some() => match r {
                Ok(n) if n > 0 => {
                    match servertalk::events(&mut rbuf, &tmp[..n]) {
                        Ok(events) => events.into_iter().for_each(|e| l.handle(e)),
                        Err(len) => { log!("Frame of {len} bytes from world, dropping connection"); drop_conn = true; }
                    }
                }
                _ => drop_conn = true,
            },
        }
        if let (Some(s), false) = (conn.as_mut(), drop_conn) {
            for f in l.ctx.out.drain(..) {
                if s.write_all(&f).await.is_err() {
                    drop_conn = true;
                    break;
                }
            }
        }
        l.ctx.out.clear();
        if drop_conn {
            log!(
                "Connection lost to {}:{}, attempting to reconnect...",
                addr.0,
                addr.1
            );
            conn = None;
            l.ctx.connected = false;
        }
    }
    l.shutdown();
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_matches_cpp() {
        let mut t = Timer::new(100, 1000);
        assert!(!t.check(1100, true));
        assert!(t.check(1101, true));
        assert!(!t.check(1150, true));
        t.trigger(5);
        assert!(t.check(5, false));
        t.enabled = false;
        assert!(!t.check(1_000_000, false));
        let mut s = Timer::new(1, 0);
        assert!(s.check(2, false) && s.check(2, false)); // Check(false) does not reset
    }

    #[test]
    fn zone_request_parsing_ignores_bad_sizes() {
        let cfg = Config::parse("{}").unwrap();
        let mut l = Launcher::new(cfg, "x".into());
        l.handle(Event::Message(OP_LAUNCHER_ZONE_REQUEST, vec![0; 35]));
        assert!(l.zones.is_empty());
        let mut p = vec![0u8; 36];
        p[1..34].fill(b'a'); // no terminator inside short_name
        l.handle(Event::Message(OP_LAUNCHER_ZONE_REQUEST, p));
        assert_eq!(l.zones.keys().next().map(|k| k.len()), Some(33));
        l.handle(Event::Message(OP_LAUNCHER_ZONE_REQUEST, {
            let mut p = vec![9u8; 36];
            p[1] = 0;
            p
        }));
        assert_eq!(l.zones.len(), 1); // unknown command 9 is ignored
    }
}
