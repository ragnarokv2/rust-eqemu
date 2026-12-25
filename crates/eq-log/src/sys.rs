//! `EQEmuLogSys`: per-category settings, the console / file / gmsay / discord outputs.

use crate::console::{OriginationInfo, Painter, format_console, is_error_category};
use crate::{CATEGORY_NAMES, Category, MAX_CATEGORY_ID};
use std::fs::{File, OpenOptions};
use std::io::{IsTerminal, Write};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

/// `Logs::DebugLevel`
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Low-level general debugging, useful info on a single line
    General = 1,
    /// Very chatty logging that is not on by default
    Detail = 2,
}

/// `EQEmuExePlatform`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    None,
    Zone,
    World,
    Login,
    QueryServ,
    SocketServer,
    Ucs,
    Launch,
    SharedMemory,
    ClientImport,
    ClientExport,
    Hc,
    Tests,
    ZoneSidecar,
}

impl Platform {
    /// `GetPlatformName()`
    pub fn name(self) -> &'static str {
        match self {
            Platform::World => "World",
            Platform::QueryServ => "QS",
            Platform::Zone => "Zone",
            Platform::Ucs => "UCS",
            Platform::Login => "Login",
            Platform::SharedMemory => "SharedMem",
            Platform::ClientImport => "Import",
            Platform::ClientExport => "Export",
            Platform::Launch => "Launch",
            Platform::Hc => "HC",
            Platform::Tests => "Tests",
            Platform::ZoneSidecar => "ZoneSidecar",
            _ => "",
        }
    }

    /// `m_platform_file_name` set by LoadLogSettingsDefaults (empty: this process writes no log file).
    pub fn file_name(self) -> &'static str {
        match self {
            Platform::World => "world",
            Platform::QueryServ => "query_server",
            Platform::Zone => "zone",
            Platform::Ucs => "ucs",
            Platform::Login => "login",
            Platform::Launch => "launcher",
            Platform::Hc => "hc",
            _ => "",
        }
    }
}

/// `EQEmuLogSys::LogSettings`
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LogSettings {
    pub log_to_file: u8,
    pub log_to_console: u8,
    pub log_to_gmsay: u8,
    pub log_to_discord: u8,
    pub discord_webhook_id: i32,
    /// 1 when any output of the category is on
    pub is_category_enabled: u8,
}

/// `EQEmuLogSys::LogEnabled`
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LogEnabled {
    pub file: bool,
    pub console: bool,
    pub gmsay: bool,
    pub discord: bool,
    pub any: bool,
}

/// `DiscordWebhooks`
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscordWebhook {
    pub id: i32,
    pub webhook_name: String,
    pub webhook_url: String,
}

/// `MAX_DISCORD_WEBHOOK_ID`
pub const MAX_DISCORD_WEBHOOK_ID: i32 = 300;

/// `Chat::` colors used by [`gmsay_color`]
pub mod chat {
    pub const MAGENTA: u16 = 5;
    pub const RED: u16 = 13;
    pub const LIME: u16 = 14;
    pub const YELLOW: u16 = 15;
    pub const GROUP: u16 = 258;
}

/// `GetGMSayColorFromCategory`
pub fn gmsay_color(c: Category) -> u16 {
    match c {
        Category::Crash | Category::Error | Category::MySQLError | Category::QuestErrors => {
            chat::RED
        }
        Category::MySQLQuery | Category::Debug => chat::LIME,
        Category::Quests => chat::GROUP,
        Category::Commands | Category::Mercenaries => chat::MAGENTA,
        _ => chat::YELLOW,
    }
}

/// `SetGMSayHandler`: (category, func, message). The zone registers one that sends the line to GMs in game.
pub type GmsayHook = Arc<dyn Fn(Category, &str, &str) + Send + Sync>;
/// `SetDiscordHandler`: (category, webhook id, message)
pub type DiscordHook = Arc<dyn Fn(Category, i32, &str) + Send + Sync>;
/// `SetConsoleHandler`: (category, message)
pub type ConsoleHook = Arc<dyn Fn(Category, &str) + Send + Sync>;

pub(crate) struct Settings {
    pub cur: [LogSettings; MAX_CATEGORY_ID],
    pub pre_silence: [LogSettings; MAX_CATEGORY_ID],
    pub webhooks: Vec<DiscordWebhook>,
}

struct State {
    platform: Platform,
    platform_file_name: String,
    log_path: String,
    file_logs_enabled: bool,
    print_file_func_line: bool,
    origination: OriginationInfo,
    file: Option<File>,
    gmsay: Option<GmsayHook>,
    discord: Option<DiscordHook>,
    console: Option<ConsoleHook>,
    /// Test capture: every console line goes here instead of stdout/stderr.
    capture: Option<Arc<Mutex<Vec<String>>>>,
    /// Test hook: console lines are dropped (see `CONSOLE_WRITE`: libtest does not capture these direct writes).
    discard_console: bool,
}

pub struct LogSys {
    pub(crate) settings: RwLock<Settings>,
    state: Mutex<State>,
}

/// Held around every console write (stdout and stderr alike).
static CONSOLE_WRITE: Mutex<()> = Mutex::new(());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What one thread of a process that hosts several programs (`rust-server`: world and every zone, each on
/// its own thread) logs as: its platform, its zone, its log file and its GM say handler. The category
/// settings and the log path stay those of the process.
struct Scope {
    platform: Platform,
    platform_file_name: String,
    origination: OriginationInfo,
    file: Option<File>,
    gmsay: Option<GmsayHook>,
}

/// A thread's scope, to give to a thread that works for it (`thread_scope`, `join_thread_scope`): both log as the same program.
#[derive(Clone)]
pub struct ThreadScope(Arc<Mutex<Scope>>);

thread_local! {
    static SCOPE: std::cell::RefCell<Option<ThreadScope>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` on this thread's scope; `None` when the thread has none (every program that is its own process).
/// `f` must not log: the scope is locked.
fn scope<R>(f: impl FnOnce(&mut Scope) -> R) -> Option<R> {
    let own = SCOPE.try_with(|s| s.borrow().clone()).ok().flatten()?;
    Some(f(&mut lock(&own.0)))
}

/// `[%m-%d-%Y %H:%M:%S]` in local time (UTC off Windows: no time-zone lookup without a dependency).
pub fn time_stamp() -> String {
    let (y, mo, d, h, mi, s) = local_time();
    format!("[{mo:02}-{d:02}-{y:04} {h:02}:{mi:02}:{s:02}]")
}

#[cfg(windows)]
fn local_time() -> (i64, i64, i64, i64, i64, i64) {
    unsafe extern "system" {
        fn GetLocalTime(t: *mut [u16; 8]);
    }
    let mut t = [0u16; 8];
    // SAFETY: GetLocalTime only writes the 16-byte SYSTEMTIME it is given.
    unsafe { GetLocalTime(&mut t) };
    (
        t[0] as i64,
        t[1] as i64,
        t[3] as i64,
        t[4] as i64,
        t[5] as i64,
        t[6] as i64,
    )
}

#[cfg(not(windows))]
fn local_time() -> (i64, i64, i64, i64, i64, i64) {
    let s = eq_clock::real::system_now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let (days, rem) = (s.div_euclid(86400), s.rem_euclid(86400));
    // civil_from_days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    (y, m, d, rem / 3600, rem / 60 % 60, rem % 60)
}

#[cfg(windows)]
fn enable_vt(handle_id: u32) -> bool {
    use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, SetConsoleMode};
    // SAFETY: plain console API calls on the process's own std handle.
    unsafe {
        let h = GetStdHandle(handle_id);
        let mut mode = 0u32;
        if h.is_null() || GetConsoleMode(h, &mut mode) == 0 {
            return false;
        }
        // ENABLE_VIRTUAL_TERMINAL_PROCESSING
        SetConsoleMode(h, mode | 0x4) != 0
    }
}

/// rang's auto mode: escapes only when the stream is a terminal that understands them.
fn use_color(is_err: bool) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
        let tty = if is_err {
            std::io::stderr().is_terminal()
        } else {
            std::io::stdout().is_terminal()
        };
        tty && enable_vt(if is_err {
            STD_ERROR_HANDLE
        } else {
            STD_OUTPUT_HANDLE
        })
    }
    #[cfg(not(windows))]
    {
        if is_err {
            std::io::stderr().is_terminal()
        } else {
            std::io::stdout().is_terminal()
        }
    }
}

impl Default for LogSys {
    fn default() -> Self {
        Self::new()
    }
}

impl LogSys {
    pub fn new() -> Self {
        let sys = Self {
            settings: RwLock::new(Settings {
                cur: [LogSettings::default(); MAX_CATEGORY_ID],
                pre_silence: [LogSettings::default(); MAX_CATEGORY_ID],
                webhooks: Vec::new(),
            }),
            state: Mutex::new(State {
                platform: Platform::None,
                platform_file_name: String::new(),
                log_path: String::new(),
                file_logs_enabled: false,
                print_file_func_line: false,
                origination: OriginationInfo::default(),
                file: None,
                gmsay: None,
                discord: None,
                console: None,
                capture: None,
                discard_console: false,
            }),
        };
        sys.load_defaults(Platform::None);
        sys
    }

    /// `RegisterExecutablePlatform` + `LoadLogSettingsDefaults`: the built-in settings before the database is read.
    pub fn load_defaults(&self, platform: Platform) {
        use Category as C;
        let mut cur = [LogSettings::default(); MAX_CATEGORY_ID];
        let g = Level::General as u8;
        let console = [
            C::Crash,
            C::MySQLError,
            C::HotReload,
            C::Scheduler,
            C::Cheat,
            C::HTTP,
            C::ChecksumVerification,
            C::Discord,
            C::QuestErrors,
            C::EqTime,
            C::NpcHandin,
            // RFC 5424
            C::Error,
            C::Warning,
            C::Info,
        ];
        for c in console {
            cur[c as usize].log_to_console = g;
        }
        let gmsay = [
            C::NPCScaling,
            C::HotReload,
            C::Loot,
            C::HTTP,
            C::ChecksumVerification,
            C::CombatRecord,
            C::QuestErrors,
            C::EqTime,
            C::NpcHandin,
        ];
        for c in gmsay {
            cur[c as usize].log_to_gmsay = g;
        }
        cur[C::Crash as usize].log_to_file = g;
        for s in cur.iter_mut().skip(C::AA as usize) {
            s.is_category_enabled = (s.log_to_console > 0
                || s.log_to_file > 0
                || s.log_to_gmsay > 0
                || s.log_to_discord > 0) as u8;
        }
        {
            let mut st = lock(&self.state);
            st.platform = platform;
            st.platform_file_name = platform.file_name().to_string();
            st.file_logs_enabled = false;
        }
        self.settings.write().unwrap_or_else(|e| e.into_inner()).cur = cur;
    }

    /// This thread logs as its own program from here on (see `Scope`): `platform` on its lines, its own
    /// origination info, log file and GM say handler. For a process that runs several programs as threads;
    /// a second call starts the thread's scope afresh.
    pub fn enter_thread_scope(&self, platform: Platform) {
        let _ = SCOPE.try_with(|s| {
            *s.borrow_mut() = Some(ThreadScope(Arc::new(Mutex::new(Scope {
                platform,
                platform_file_name: platform.file_name().to_string(),
                origination: OriginationInfo::default(),
                file: None,
                gmsay: None,
            }))))
        });
    }

    /// This thread's scope, `None` when it has none.
    pub fn thread_scope(&self) -> Option<ThreadScope> {
        SCOPE.try_with(|s| s.borrow().clone()).ok().flatten()
    }

    /// Logs from this thread as the thread that `scope` came from does.
    pub fn join_thread_scope(&self, scope: Option<ThreadScope>) {
        let _ = SCOPE.try_with(|s| *s.borrow_mut() = scope);
    }

    /// Ends `enter_thread_scope` (closes the thread's log file): the thread logs as the process again.
    pub fn leave_thread_scope(&self) {
        let _ = SCOPE.try_with(|s| *s.borrow_mut() = None);
    }

    /// Whether this thread has a scope of its own.
    pub fn in_thread_scope(&self) -> bool {
        scope(|_| ()).is_some()
    }

    pub fn platform(&self) -> Platform {
        scope(|s| s.platform).unwrap_or_else(|| lock(&self.state).platform)
    }

    pub fn platform_file_name(&self) -> String {
        scope(|s| s.platform_file_name.clone())
            .unwrap_or_else(|| lock(&self.state).platform_file_name.clone())
    }

    /// `SetLogPath`
    pub fn set_log_path(&self, path: &str) {
        lock(&self.state).log_path = path.to_string();
    }

    pub fn log_path(&self) -> String {
        lock(&self.state).log_path.clone()
    }

    /// `RuleB(Logging, PrintFileFunctionAndLine)`: the world/zone feed the rule here after loading rules.
    pub fn set_print_file_function_and_line(&self, on: bool) {
        lock(&self.state).print_file_func_line = on;
    }

    /// `origination_info`: the zone sets it so console lines say which zone they came from.
    pub fn set_origination_info(&self, info: OriginationInfo) {
        let mut info = Some(info);
        if scope(|s| s.origination = info.take().unwrap_or_default()).is_none()
            && let Some(info) = info
        {
            lock(&self.state).origination = info;
        }
    }

    /// `origination_info.zone_short_name` (this thread's own when it has a scope)
    pub fn origination_zone(&self) -> String {
        scope(|s| s.origination.zone_short_name.clone())
            .unwrap_or_else(|| lock(&self.state).origination.zone_short_name.clone())
    }

    pub fn set_gmsay_handler(&self, f: GmsayHook) {
        let mut f = Some(f);
        if scope(|s| s.gmsay = f.take()).is_none() {
            lock(&self.state).gmsay = f;
        }
    }

    pub fn set_discord_handler(&self, f: DiscordHook) {
        lock(&self.state).discord = Some(f);
    }

    pub fn set_console_handler(&self, f: ConsoleHook) {
        lock(&self.state).console = Some(f);
    }

    /// The console handler set now, so a new one can pass the lines on to it.
    pub fn console_handler(&self) -> Option<ConsoleHook> {
        lock(&self.state).console.clone()
    }

    /// Test hook: collect console lines (uncolored, without the newline) instead of printing them.
    /// Returns the sink that was there.
    pub fn capture_console(
        &self,
        sink: Option<Arc<Mutex<Vec<String>>>>,
    ) -> Option<Arc<Mutex<Vec<String>>>> {
        std::mem::replace(&mut lock(&self.state).capture, sink)
    }

    /// Test hook: drop the console lines (the file, GM and hook outputs go on); a capture sink still gets them.
    pub fn discard_console(&self, on: bool) {
        lock(&self.state).discard_console = on;
    }

    pub fn settings_of(&self, c: Category) -> LogSettings {
        self.settings.read().unwrap_or_else(|e| e.into_inner()).cur[c as usize]
    }

    pub fn set_settings_of(&self, c: Category, s: LogSettings) {
        self.settings.write().unwrap_or_else(|e| e.into_inner()).cur[c as usize] = s;
    }

    pub fn webhooks(&self) -> Vec<DiscordWebhook> {
        self.settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .webhooks
            .clone()
    }

    pub(crate) fn mark_file_logs_enabled(&self) {
        lock(&self.state).file_logs_enabled = true;
    }

    /// `GetLogsEnabled`
    pub fn logs_enabled(&self, level: Level, c: Category) -> LogEnabled {
        let s = self.settings_of(c);
        let platform = self.platform();
        let l = level as u8;
        let console = s.log_to_console > 0 && s.log_to_console >= l;
        let file = s.log_to_file > 0 && s.log_to_file >= l;
        let gmsay = s.log_to_gmsay > 0
            && s.log_to_gmsay >= l
            && c != Category::Netcode
            && (platform == Platform::Zone || platform == Platform::World);
        let discord = platform == Platform::Zone
            && s.log_to_discord > 0
            && s.log_to_discord >= l
            && s.discord_webhook_id > 0
            && s.discord_webhook_id < MAX_DISCORD_WEBHOOK_ID;
        LogEnabled {
            file,
            console,
            gmsay,
            discord,
            any: console || file || gmsay || discord,
        }
    }

    /// `IsLogEnabled`
    pub fn is_enabled(&self, level: Level, c: Category) -> bool {
        self.logs_enabled(level, c).any
    }

    /// `SilenceConsoleLogging`
    pub fn silence_console(&self) {
        let mut s = self.settings.write().unwrap_or_else(|e| e.into_inner());
        s.pre_silence = s.cur;
        for c in s.cur.iter_mut().skip(Category::AA as usize) {
            c.log_to_console = 0;
            c.is_category_enabled = 0;
        }
        s.cur[Category::MySQLError as usize].log_to_console = Category::MySQLError as u8;
        s.cur[Category::Error as usize].log_to_console = Category::Error as u8;
        s.cur[Category::Crash as usize].log_to_console = Level::General as u8;
    }

    /// `EnableConsoleLogging`
    pub fn enable_console(&self) {
        let mut s = self.settings.write().unwrap_or_else(|e| e.into_inner());
        s.cur = s.pre_silence;
    }

    /// `DisableMySQLErrorLogs`
    pub fn disable_mysql_error_logs(&self) {
        let mut s = self.settings.write().unwrap_or_else(|e| e.into_inner());
        let m = &mut s.cur[Category::MySQLError as usize];
        m.log_to_file = 0;
        m.log_to_console = 0;
        m.log_to_gmsay = 0;
    }

    /// `EnableMySQLErrorLogs`
    pub fn enable_mysql_error_logs(&self) {
        let mut s = self.settings.write().unwrap_or_else(|e| e.into_inner());
        let m = &mut s.cur[Category::MySQLError as usize];
        m.log_to_file = 1;
        m.log_to_console = 1;
        m.log_to_gmsay = 1;
    }

    /// `Out`: `message` is already formatted. Does nothing when no output of the category takes `level`.
    pub fn out(&self, level: Level, c: Category, file: &str, func: &str, line: u32, message: &str) {
        let l = self.logs_enabled(level, c);
        if !l.any {
            return;
        }
        let (
            mut platform,
            print_fl,
            mut origination,
            mut gmsay,
            discord,
            console_hook,
            capture,
            discard,
        ) = {
            let st = lock(&self.state);
            (
                st.platform,
                st.print_file_func_line,
                st.origination.clone(),
                st.gmsay.clone(),
                st.discord.clone(),
                st.console.clone(),
                st.capture.clone(),
                st.discard_console,
            )
        };
        // a thread with a scope of its own (a zone or world of `rust-server`) logs as itself
        if let Some(own) = scope(|s| (s.platform, s.origination.clone(), s.gmsay.clone())) {
            (platform, origination, gmsay) = own;
        }
        let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
        let prefix = if print_fl {
            format!("[{base}::{func}:{line}] ")
        } else {
            String::new()
        };

        if l.console {
            let is_err = is_error_category(c);
            if let Some(sink) = capture {
                let mut p = Painter::new(false);
                format_console(
                    &mut p,
                    platform.name(),
                    c,
                    message,
                    file,
                    func,
                    line,
                    print_fl,
                    &origination,
                );
                lock(&sink).push(p.s.trim_end_matches('\n').to_string());
            } else if !discard {
                let mut p = Painter::new(use_color(is_err));
                format_console(
                    &mut p,
                    platform.name(),
                    c,
                    message,
                    file,
                    func,
                    line,
                    print_fl,
                    &origination,
                );
                // One write per line so concurrent threads do not interleave, and one lock for both streams: when
                // stdout and stderr are the same pipe opened for overlapped I/O (a parent that merges them), two threads
                // writing at once make std on Windows abort ("I/O error: operation failed to complete synchronously",
                // 0xc0000409): a pending write waits on the handle, and the other thread's completion wakes it too early.
                let _w = lock(&CONSOLE_WRITE);
                if is_err {
                    let _ = std::io::stderr().lock().write_all(p.s.as_bytes());
                } else {
                    let _ = std::io::stdout().lock().write_all(p.s.as_bytes());
                }
            }
            if let Some(h) = console_hook {
                h(c, message);
            }
        }
        if l.gmsay
            && let Some(h) = gmsay
        {
            h(c, func, message);
        }
        if l.file {
            self.process_log_write(
                c,
                &format!(
                    "[{}] [{}] {}{}",
                    platform.name(),
                    CATEGORY_NAMES[c as usize],
                    prefix,
                    message
                ),
            );
        }
        if l.discord
            && let Some(h) = discord
        {
            h(c, self.settings_of(c).discord_webhook_id, message);
        }
    }

    /// `ProcessLogWrite`: the crash log for `Crash`, then the process log (the thread's own, when it has a scope).
    fn process_log_write(&self, c: Category, message: &str) {
        // a thread with a log file of its own (a zone thread of `rust-server`) writes to it without
        // the process-wide state lock, which the other zone threads would queue on for every line
        if c != Category::Crash {
            let line = format!("{} {message}\n", time_stamp());
            let wrote = scope(|s| {
                if let Some(f) = s.file.as_mut() {
                    let _ = f.write_all(line.as_bytes());
                }
            });
            if wrote.is_some() {
                return;
            }
        }
        let mut st = lock(&self.state);
        let own_name = scope(|s| s.platform_file_name.clone());
        if c == Category::Crash {
            let _ = std::fs::create_dir_all(format!("{}/crashes", log_dir(&st.log_path)));
            let name = own_name.as_deref().unwrap_or(&st.platform_file_name);
            if let Ok(mut f) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(crash_log_path(&st.log_path, name))
            {
                let _ = writeln!(f, "{} {message}", time_stamp());
            }
        }
        let line = format!("{} {message}\n", time_stamp());
        if own_name.is_some() {
            drop(st);
            // one write per line: several threads may append to the same file (zones that sleep share one)
            scope(|s| {
                if let Some(f) = s.file.as_mut() {
                    let _ = f.write_all(line.as_bytes());
                }
            });
        } else if let Some(f) = st.file.as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
    }

    /// `CloseFileLogs`
    pub fn close_file_logs(&self) {
        if scope(|s| s.file = None).is_none() {
            lock(&self.state).file = None;
        }
    }

    /// The path `StartFileLogs` opens, `None` when this process writes no file log.
    pub fn file_log_path(&self, log_name: &str) -> Option<String> {
        let (platform, own_name) = (self.platform(), self.platform_file_name());
        let st = lock(&self.state);
        let name = if platform == Platform::Zone && !log_name.is_empty() {
            log_name
        } else {
            &own_name
        };
        if name.is_empty() {
            return None;
        }
        let pid = std::process::id();
        Some(if platform == Platform::Zone {
            format!("{}/zone/{name}_{pid}.log", st.log_path)
        } else {
            format!("{}/{name}_{pid}.log", st.log_path)
        })
    }

    /// `StartFileLogs`: create the log directory, and when any category logs to a file open
    /// `<log path>/<process>_<pid>.log` (zones: `<log path>/zone/<name>_<pid>.log`) for appending.
    pub fn start_file_logs(&self, log_name: &str) {
        self.close_file_logs();
        let path = self.log_path();
        if !std::path::Path::new(&path).exists() {
            self.out(
                Level::General,
                Category::Info,
                file!(),
                module_path!(),
                line!(),
                &format!("Logs directory not found, creating [{path}]"),
            );
            let _ = std::fs::create_dir_all(&path);
        }
        // we must have been given a reason in category based logging to output to a file in order to open one
        if !lock(&self.state).file_logs_enabled {
            return;
        }
        if self.platform() == Platform::Zone
            && !log_name.is_empty()
            && scope(|s| s.platform_file_name = log_name.to_string()).is_none()
        {
            lock(&self.state).platform_file_name = log_name.to_string();
        }
        let Some(target) = self.file_log_path("") else {
            return;
        };
        self.out(
            Level::General,
            Category::Info,
            file!(),
            module_path!(),
            line!(),
            &format!("Starting File Log [{target}]"),
        );
        if self.platform() == Platform::Zone {
            let _ = std::fs::create_dir(format!("{path}/zone"));
        }
        let f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&target)
            .ok();
        let mut f = Some(f);
        if scope(|s| s.file = f.take().flatten()).is_none() {
            lock(&self.state).file = f.flatten();
        }
    }
}

fn log_dir(log_path: &str) -> &str {
    if log_path.is_empty() {
        "logs"
    } else {
        log_path
    }
}

/// `<log path>/crashes/crash_<process>_<pid>.log` (upstream: `logs/crashes/...` relative to the server folder, which is
/// its log path unless the config moves it).
pub fn crash_log_path(log_path: &str, platform_file_name: &str) -> String {
    format!(
        "{}/crashes/crash_{platform_file_name}_{}.log",
        log_dir(log_path),
        std::process::id()
    )
}

/// `PathManager`'s `m_log_path`: the config's `server.directories.logs` (default `logs/`), relative to the server folder or
/// absolute, else `<server folder>/logs`, else the configured name under the server folder (created at start-up).
pub fn resolve_log_path(server_dir: &std::path::Path, configured: &str) -> String {
    let configured = if configured.is_empty() {
        "logs/"
    } else {
        configured
    };
    let rel = server_dir.join(configured);
    let pick = if rel.exists() {
        rel
    } else if std::path::Path::new(configured).is_absolute()
        && std::path::Path::new(configured).exists()
    {
        std::path::PathBuf::from(configured)
    } else if server_dir.join("logs").exists() {
        server_dir.join("logs")
    } else {
        rel
    };
    pick.to_string_lossy()
        .trim_end_matches(['/', '\\'])
        .to_string()
}
