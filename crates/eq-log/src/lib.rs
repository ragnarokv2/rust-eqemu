//! The EQEmu log system, ported from upstream `common/eqemu_logsys.{h,cpp}` and `eqemu_logsys_log_aliases.h` (1d9cb5c).
//!
//! * [`Category`] / [`CATEGORY_NAMES`]: the upstream category ids and names.
//! * [`LogSys`]: per-category levels for console / file / gmsay / discord, defaults, the `logsys_categories` loader
//!   ([`LogSys::load_database_settings`], also the `#reload logs` path: [`LogSys::reload`]), file logs
//!   (`logs/<process>_<pid>.log`, zones `logs/zone/<name>_<pid>.log`), the console format, and the gmsay / discord /
//!   console hooks a program registers.
//! * Macros: `eq_log::log!(General, Info, "text {x}")` (`Log(Logs::General, Logs::Info, ...)`),
//!   `eq_log::log!(Detail, Spells, ..)`, and the shorthands [`info!`], [`warn!`], [`error!`].
//!
//! A program calls [`init`] with its [`Platform`] first, then [`LogSys::set_log_path`],
//! [`LogSys::load_database_settings`] and [`LogSys::start_file_logs`] once the database is up (see [`start`]).
// a transport or an operator's tool: real time (docs/adr/0005-test-clock.md)

mod category;
mod console;
mod db;
mod sys;

pub use category::{CATEGORY_NAMES, Category, MAX_CATEGORY_ID};
pub use console::OriginationInfo;
pub use db::Tables;
pub use sys::{
    ConsoleHook, DiscordHook, DiscordWebhook, GmsayHook, Level, LogEnabled, LogSettings, LogSys,
    MAX_DISCORD_WEBHOOK_ID, Platform, ThreadScope, chat, crash_log_path, gmsay_color,
    resolve_log_path, time_stamp,
};

use std::sync::OnceLock;

static INSTANCE: OnceLock<LogSys> = OnceLock::new();

/// `EQEmuLogSys::Instance()`
pub fn instance() -> &'static LogSys {
    INSTANCE.get_or_init(LogSys::new)
}

/// `RegisterExecutablePlatform(p)` + `LoadLogSettingsDefaults()`: first call of every program.
pub fn init(platform: Platform) -> &'static LogSys {
    let s = instance();
    s.load_defaults(platform);
    s
}

/// The usual start-up: defaults for `platform`, then the database settings and the file log. A database failure is
/// logged (`MySQL Error`) and the defaults stay.
pub async fn start(
    platform: Platform,
    log_dir: &str,
    db: &mut impl mysql_async::prelude::Queryable,
    silent_load: bool,
) -> &'static LogSys {
    let s = init(platform);
    s.set_log_path(log_dir);
    if let Err(e) = s.load_database_settings(db, silent_load).await {
        s.out(
            Level::General,
            Category::MySQLError,
            file!(),
            module_path!(),
            line!(),
            &format!("Loading log settings failed: {e}"),
        );
    }
    s.start_file_logs("");
    if let Some(notice) = eq_clock::boot_notice() {
        if eq_clock::speed() > 1 {
            crate::error!("{notice}");
        } else {
            crate::warn!("{notice}");
        }
    }
    s
}

/// `Log(Logs::<Level>, Logs::<Category>, fmt, ..)`: `log!(General, Spells, "cast {id}")`.
#[macro_export]
macro_rules! log {
    ($level:ident, $cat:ident, $($a:tt)+) => {{
        let s = $crate::instance();
        if s.is_enabled($crate::Level::$level, $crate::Category::$cat) {
            s.out($crate::Level::$level, $crate::Category::$cat, file!(), module_path!(), line!(), &format!($($a)+));
        }
    }};
}

/// `LogInfo`
#[macro_export]
macro_rules! info {
    ($($a:tt)+) => { $crate::log!(General, Info, $($a)+) };
}

/// `LogWarning`
#[macro_export]
macro_rules! warn {
    ($($a:tt)+) => { $crate::log!(General, Warning, $($a)+) };
}

/// `LogError`
#[macro_export]
macro_rules! error {
    ($($a:tt)+) => { $crate::log!(General, Error, $($a)+) };
}

#[cfg(test)]
mod tests;
