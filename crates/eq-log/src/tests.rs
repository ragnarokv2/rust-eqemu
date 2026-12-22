//! Expected values come from upstream common/eqemu_logsys.cpp (1d9cb5c): LoadLogSettingsDefaults, GetLogsEnabled,
//! ProcessConsoleMessage, ProcessLogWrite, StartFileLogs, LoadLogDatabaseSettings.

use super::*;
use crate::console::{Painter, format_console};
use mysql_async::prelude::Queryable;
use std::sync::{Arc, Mutex};

fn captured(sys: &LogSys) -> Arc<Mutex<Vec<String>>> {
    let sink = Arc::new(Mutex::new(Vec::new()));
    sys.capture_console(Some(sink.clone()));
    sink
}

fn lines(sink: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    sink.lock().unwrap().clone()
}

fn out(sys: &LogSys, level: Level, c: Category, msg: &str) {
    sys.out(level, c, "src/world/net.cpp", "main", 309, msg);
}

#[test]
fn category_ids_and_names_match_upstream() {
    assert_eq!(MAX_CATEGORY_ID, 104);
    assert_eq!(CATEGORY_NAMES.len(), 104);
    // ids are the enum positions in eqemu_logsys.h; spot checks across the table
    for (c, id, name) in [
        (Category::None, 0, ""),
        (Category::AA, 1, "AA"),
        (Category::Crash, 8, "Crash"),
        (Category::Error, 11, "Error"),
        (Category::MySQLError, 35, "MySQL Error"),
        (Category::MySQLQuery, 36, "MySQL Query"),
        (Category::Info, 53, "Info"),
        (Category::Warning, 54, "Warning"),
        (Category::HotReload, 66, "HotReload"),
        (Category::PacketServerClient, 83, "Packet S->C"),
        (Category::QuestErrors, 87, "QuestErrors"),
        (Category::NpcHandin, 100, "NpcHandin"),
        (Category::NetClient, 102, "Net Server <-> Client"),
        (Category::NetTCP, 103, "Net TCP"),
    ] {
        assert_eq!(c as usize, id, "{name}");
        assert_eq!(CATEGORY_NAMES[id], name);
    }
    assert_eq!(Category::NetTCP as usize + 1, MAX_CATEGORY_ID);
}

#[test]
fn defaults_match_load_log_settings_defaults() {
    let sys = LogSys::new();
    sys.load_defaults(Platform::World);
    let s = |c| sys.settings_of(c);
    assert_eq!(s(Category::Crash).log_to_console, 1);
    assert_eq!(s(Category::Crash).log_to_file, 1);
    assert_eq!(s(Category::Info).log_to_console, 1);
    assert_eq!(s(Category::Info).log_to_file, 0);
    assert_eq!(s(Category::Error).log_to_console, 1);
    assert_eq!(s(Category::Warning).log_to_console, 1);
    assert_eq!(s(Category::QuestErrors).log_to_gmsay, 1);
    assert_eq!(s(Category::QuestErrors).log_to_console, 1);
    assert_eq!(s(Category::Loot).log_to_gmsay, 1);
    assert_eq!(s(Category::Loot).log_to_console, 0);
    assert_eq!(s(Category::Spells), LogSettings::default());
    assert_eq!(s(Category::Info).is_category_enabled, 1);
    assert_eq!(s(Category::Spells).is_category_enabled, 0);
}

#[test]
fn level_filtering() {
    let sys = LogSys::new();
    sys.load_defaults(Platform::Login);
    // defaults: Info goes to the console at level 1 only
    assert!(sys.is_enabled(Level::General, Category::Info));
    assert!(!sys.is_enabled(Level::Detail, Category::Info));
    assert!(!sys.is_enabled(Level::General, Category::Spells));
    // console level 2 takes Detail too; file level 1 does not
    sys.set_settings_of(
        Category::Spells,
        LogSettings {
            log_to_console: 2,
            log_to_file: 1,
            ..Default::default()
        },
    );
    let g = sys.logs_enabled(Level::General, Category::Spells);
    let d = sys.logs_enabled(Level::Detail, Category::Spells);
    assert!(g.console && g.file && g.any);
    assert!(d.console && !d.file && d.any);
    // level 0 = off
    sys.set_settings_of(Category::Spells, LogSettings::default());
    assert!(!sys.is_enabled(Level::General, Category::Spells));
}

#[test]
fn gmsay_only_for_zone_and_world_and_never_netcode() {
    let mk = |p| {
        let sys = LogSys::new();
        sys.load_defaults(p);
        for c in [Category::Spells, Category::Netcode] {
            sys.set_settings_of(
                c,
                LogSettings {
                    log_to_gmsay: 1,
                    ..Default::default()
                },
            );
        }
        sys
    };
    for (p, want) in [
        (Platform::Zone, true),
        (Platform::World, true),
        (Platform::Login, false),
        (Platform::Ucs, false),
        (Platform::QueryServ, false),
    ] {
        let sys = mk(p);
        assert_eq!(
            sys.logs_enabled(Level::General, Category::Spells).gmsay,
            want,
            "{p:?}"
        );
        assert!(!sys.logs_enabled(Level::General, Category::Netcode).gmsay);
    }
}

#[test]
fn discord_only_for_zone_with_a_valid_webhook() {
    let sys = LogSys::new();
    sys.load_defaults(Platform::Zone);
    let set = |hook| {
        sys.set_settings_of(
            Category::Spells,
            LogSettings {
                log_to_discord: 1,
                discord_webhook_id: hook,
                ..Default::default()
            },
        )
    };
    set(0);
    assert!(!sys.logs_enabled(Level::General, Category::Spells).discord);
    set(5);
    assert!(sys.logs_enabled(Level::General, Category::Spells).discord);
    set(MAX_DISCORD_WEBHOOK_ID);
    assert!(!sys.logs_enabled(Level::General, Category::Spells).discord);
    sys.load_defaults(Platform::World);
    set(5);
    assert!(!sys.logs_enabled(Level::General, Category::Spells).discord);
}

#[test]
fn silence_and_restore_console() {
    let sys = LogSys::new();
    sys.load_defaults(Platform::World);
    sys.silence_console();
    assert_eq!(sys.settings_of(Category::Info).log_to_console, 0);
    // upstream sets these two to the category id (a quirk) and Crash to General
    assert_eq!(
        sys.settings_of(Category::Error).log_to_console,
        Category::Error as u8
    );
    assert_eq!(
        sys.settings_of(Category::MySQLError).log_to_console,
        Category::MySQLError as u8
    );
    assert_eq!(sys.settings_of(Category::Crash).log_to_console, 1);
    sys.enable_console();
    assert_eq!(sys.settings_of(Category::Info).log_to_console, 1);
}

#[test]
fn platform_names_and_file_names() {
    assert_eq!(Platform::World.name(), "World");
    assert_eq!(Platform::QueryServ.name(), "QS");
    assert_eq!(Platform::SharedMemory.name(), "SharedMem");
    assert_eq!(Platform::Launch.name(), "Launch");
    assert_eq!(Platform::None.name(), "");
    assert_eq!(Platform::World.file_name(), "world");
    assert_eq!(Platform::QueryServ.file_name(), "query_server");
    assert_eq!(Platform::Ucs.file_name(), "ucs");
    assert_eq!(Platform::Login.file_name(), "login");
    assert_eq!(Platform::Launch.file_name(), "launcher");
    // shared_memory sets no file name: it never writes a process log
    assert_eq!(Platform::SharedMemory.file_name(), "");
}

#[test]
fn discarding_the_console_keeps_the_capture_sink_and_drops_the_rest() {
    let sys = LogSys::new();
    sys.load_defaults(Platform::World);
    sys.discard_console(true);
    // nothing is printed (the lines would go to the real stdout), and a hook still hears the line
    let heard = Arc::new(Mutex::new(Vec::new()));
    let h = heard.clone();
    sys.set_console_handler(Arc::new(move |_, m: &str| {
        h.lock().unwrap().push(m.to_string())
    }));
    out(&sys, Level::General, Category::Info, "quiet");
    assert_eq!(*heard.lock().unwrap(), ["quiet"]);
    // a capture sink wins over the discard: tests that read the console lines keep working
    let sink = captured(&sys);
    out(&sys, Level::General, Category::Info, "kept");
    assert_eq!(lines(&sink), [" World |    Info    | main kept "]);
}

#[test]
fn console_line_format() {
    let sys = LogSys::new();
    sys.load_defaults(Platform::World);
    let sink = captured(&sys);
    out(
        &sys,
        Level::General,
        Category::Info,
        "Loaded [5] log categories",
    );
    out(&sys, Level::General, Category::Info, "plain text");
    out(
        &sys,
        Level::General,
        Category::Error,
        "bad [thing] happened",
    );
    // `{:>6}` platform, `{:^10}` category, func, message tokens each followed by a space
    assert_eq!(
        lines(&sink),
        [
            " World |    Info    | main Loaded [5] log categories ",
            " World |    Info    | main plain text ",
            " World |   Error    | main bad [thing] happened ",
        ]
    );
}

#[test]
fn console_line_with_file_function_line_and_origination() {
    let sys = LogSys::new();
    sys.load_defaults(Platform::Zone);
    sys.set_print_file_function_and_line(true);
    sys.set_origination_info(OriginationInfo {
        zone_short_name: "qeynos".into(),
        zone_long_name: "South Qeynos".into(),
        instance_id: 0,
    });
    let sink = captured(&sys);
    out(&sys, Level::General, Category::Info, "hello");
    assert_eq!(
        lines(&sink),
        [
            "  Zone |    Info    | main net.cpp:main:309 | hello -- [qeynos] (South Qeynos) inst_id [0]"
        ]
    );
}

#[test]
fn bracket_words_are_split_and_colors_are_tty_only() {
    let o = OriginationInfo::default();
    let render = |color, msg: &str| {
        let mut p = Painter::new(color);
        format_console(
            &mut p,
            "World",
            Category::Info,
            msg,
            "a.cpp",
            "f",
            1,
            false,
            &o,
        );
        p.s
    };
    // uppercase bracket word: printed gray without bold; lowercase: yellow bold; missing/error/ok words: red/green
    let plain = render(false, "[OK] [name] [missing] [<red>x] [book]");
    assert_eq!(
        plain,
        " World |    Info    | f [OK] [name] [missing] [x] [book] \n"
    );
    let c = render(true, "[name]");
    assert!(
        c.starts_with("\x1b[90m\x1b[1m World\x1b[0m\x1b[97m | \x1b[97m\x1b[1m   Info   \x1b[0m"),
        "{c:?}"
    );
    assert!(
        c.contains("\x1b[97m[\x1b[1m\x1b[93mname\x1b[0m\x1b[97m] "),
        "{c:?}"
    );
    // [missing] is red, [book] matches "ok": green
    let c = render(true, "[missing] [book]");
    assert!(
        c.contains("\x1b[97m[\x1b[1m\x1b[91mmissing\x1b[0m"),
        "{c:?}"
    );
    assert!(c.contains("\x1b[97m[\x1b[1m\x1b[92mbook\x1b[0m"), "{c:?}");
    // [<red>x]: the color tag is removed and the word red
    let c = render(true, "[<red>x]");
    assert!(c.contains("[\x1b[1m\x1b[91mx\x1b[0m"), "{c:?}");
}

#[test]
fn mysql_query_prints_query_and_meta_and_drops_a_message_without_dashes() {
    let o = OriginationInfo::default();
    let render = |msg: &str| {
        let mut p = Painter::new(false);
        format_console(
            &mut p,
            "World",
            Category::MySQLQuery,
            msg,
            "a.cpp",
            "f",
            1,
            false,
            &o,
        );
        p.s
    };
    // the category column is cut to 10 chars
    assert_eq!(
        render("SELECT 1 -- (1 row affected) (0.001s)"),
        " World | MySQL Quer | f SELECT 1 -- (1 row affected) (0.001s)
"
    );
    assert_eq!(
        render("no meta"),
        " World | MySQL Quer | f 
"
    );
}

#[test]
fn error_categories_use_stderr_marker() {
    use console::is_error_category as e;
    assert!(
        e(Category::Error)
            && e(Category::Crash)
            && e(Category::MySQLError)
            && e(Category::QuestErrors)
    );
    assert!(!e(Category::Warning) && !e(Category::Info));
}

#[test]
fn file_log_line_and_hooks() {
    let dir = std::env::temp_dir().join(format!("eqlog_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let sys = LogSys::new();
    sys.load_defaults(Platform::World);
    sys.set_log_path(dir.to_str().unwrap());
    // a category set to log to a file is the reason to open one
    sys.set_settings_of(
        Category::Spells,
        LogSettings {
            log_to_file: 1,
            log_to_gmsay: 1,
            ..Default::default()
        },
    );
    sys.mark_file_logs_enabled();
    sys.start_file_logs("");
    let path = dir.join(format!("world_{}.log", std::process::id()));
    assert!(path.exists(), "{path:?}");

    let got = Arc::new(Mutex::new(Vec::<(u16, String, String)>::new()));
    let g2 = got.clone();
    sys.set_gmsay_handler(Arc::new(move |c, func, msg| {
        g2.lock()
            .unwrap()
            .push((gmsay_color(c), func.to_string(), msg.to_string()));
    }));
    sys.out(
        Level::General,
        Category::Spells,
        "src/zone/spells.cpp",
        "CastSpell",
        10,
        "casting 5",
    );
    sys.set_print_file_function_and_line(true);
    sys.out(
        Level::General,
        Category::Spells,
        "src/zone/spells.cpp",
        "CastSpell",
        10,
        "casting 6",
    );
    sys.close_file_logs();

    let text = std::fs::read_to_string(&path).unwrap();
    let ls: Vec<&str> = text.lines().collect();
    // "Starting File Log" is logged first (Info goes to the console only: not in the file); then our two lines:
    // `[MM-DD-YYYY HH:MM:SS] [Platform] [Category] message`
    assert_eq!(ls.len(), 2, "{text}");
    for (l, want) in ls.iter().zip([
        "[World] [Spells] casting 5",
        "[World] [Spells] [spells.cpp::CastSpell:10] casting 6",
    ]) {
        let b = l.as_bytes();
        assert_eq!(l.len(), 22 + want.len(), "{l}");
        assert!(
            b[0] == b'['
                && b[3] == b'-'
                && b[6] == b'-'
                && b[11] == b' '
                && b[14] == b':'
                && b[17] == b':'
                && b[20] == b']'
                && b[21] == b' '
        );
        assert!(l[1..3].parse::<u32>().is_ok());
        assert!(l.ends_with(want), "{l}");
    }
    let g = got.lock().unwrap();
    assert_eq!(
        g[0],
        (
            chat::YELLOW,
            "CastSpell".to_string(),
            "casting 5".to_string()
        )
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn file_log_names() {
    let pid = std::process::id();
    let name = |p: Platform, zone: &str| {
        let sys = LogSys::new();
        sys.load_defaults(p);
        sys.set_log_path("logs");
        sys.file_log_path(zone)
    };
    assert_eq!(
        name(Platform::World, "").unwrap(),
        format!("logs/world_{pid}.log")
    );
    assert_eq!(
        name(Platform::QueryServ, "").unwrap(),
        format!("logs/query_server_{pid}.log")
    );
    assert_eq!(
        name(Platform::Launch, "").unwrap(),
        format!("logs/launcher_{pid}.log")
    );
    assert_eq!(
        name(Platform::Login, "").unwrap(),
        format!("logs/login_{pid}.log")
    );
    assert_eq!(
        name(Platform::Ucs, "").unwrap(),
        format!("logs/ucs_{pid}.log")
    );
    assert_eq!(
        name(Platform::Zone, "").unwrap(),
        format!("logs/zone/zone_{pid}.log")
    );
    assert_eq!(
        name(Platform::Zone, "qeynos").unwrap(),
        format!("logs/zone/qeynos_{pid}.log")
    );
    // a zone's name argument does not rename other processes
    assert_eq!(
        name(Platform::World, "qeynos").unwrap(),
        format!("logs/world_{pid}.log")
    );
    assert_eq!(name(Platform::SharedMemory, ""), None);
    assert_eq!(
        crash_log_path("logs", "zone"),
        format!("logs/crashes/crash_zone_{pid}.log")
    );
    assert_eq!(
        crash_log_path("", "zone"),
        format!("logs/crashes/crash_zone_{pid}.log")
    );
}

#[test]
fn gmsay_colors_match_upstream() {
    assert_eq!(gmsay_color(Category::Error), chat::RED);
    assert_eq!(gmsay_color(Category::QuestErrors), chat::RED);
    assert_eq!(gmsay_color(Category::MySQLQuery), chat::LIME);
    assert_eq!(gmsay_color(Category::Quests), chat::GROUP);
    assert_eq!(gmsay_color(Category::Commands), chat::MAGENTA);
    assert_eq!(gmsay_color(Category::Spells), chat::YELLOW);
    assert_eq!(
        (
            chat::MAGENTA,
            chat::RED,
            chat::LIME,
            chat::YELLOW,
            chat::GROUP
        ),
        (5, 13, 14, 15, 258)
    );
}

#[test]
fn macros_filter_before_formatting() {
    // the global instance: Info is on at General, Spells off
    let s = init(Platform::Tests);
    let sink = captured(s);
    let mut evaluated = 0;
    log!(General, Spells, "x {}", {
        evaluated += 1;
        evaluated
    });
    assert_eq!(
        evaluated, 0,
        "arguments of a disabled log are not evaluated"
    );
    info!("hi {}", 1);
    error!("bad");
    warn!("careful");
    let l = lines(&sink);
    assert_eq!(l.len(), 3, "{l:?}");
    assert!(l[0].ends_with("hi 1 ") && l[0].contains("Info"), "{l:?}");
    assert!(l[0].starts_with(" Tests |"), "{l:?}");
    s.capture_console(None);
}

// ---------------------------------------------------------------- database

fn config() -> String {
    format!(
        "{}/eqemu_config.json",
        std::env::var("EQEMU_SERVER_DIR").unwrap_or_else(|_| "<EQEMU_SERVER_DIR unset>".into())
    )
}

/// Loads categories from a `zz_<pid>_` copy of logsys_categories (real tables are only read to copy their layout).
#[tokio::test]
async fn database_load_inject_rename_and_deprecated() {
    let Ok(opts) = eq_db_repos::conn::opts_from_eqemu_config(&config()) else {
        eprintln!("no {}, skipping db test", config());
        return;
    };
    let pool = mysql_async::Pool::new(opts);
    let Ok(mut c) = pool.get_conn().await else {
        eq_db_repos::conn::database_unreachable("the eq-log database test");
    };
    let pre = format!("zz_{}_eqlog_", std::process::id());
    let (cats, hooks) = (
        format!("{pre}logsys_categories"),
        format!("{pre}discord_webhooks"),
    );
    let _ = c.query_drop(format!("DROP TABLE IF EXISTS {cats}")).await;
    let _ = c.query_drop(format!("DROP TABLE IF EXISTS {hooks}")).await;
    // vanilla layout, made from the entity's columns: the real table may be at another schema version
    let made = async {
        c.query_drop(format!(
            "CREATE TABLE {cats} (log_category_id int NOT NULL, log_category_description varchar(150) DEFAULT NULL, \
             log_to_console smallint DEFAULT 0, log_to_file smallint DEFAULT 0, log_to_gmsay smallint DEFAULT 0, \
             log_to_discord smallint DEFAULT 0, discord_webhook_id int DEFAULT 0, PRIMARY KEY (log_category_id))"
        ))
        .await?;
        c.query_drop(format!(
            "CREATE TABLE {hooks} (id int auto_increment primary key, webhook_name varchar(100) NULL, \
             webhook_url varchar(255) NULL, created_at DATETIME NULL, deleted_at DATETIME NULL)"
        ))
        .await
    }
    .await;
    if let Err(e) = made {
        let _ = c.query_drop(format!("DROP TABLE IF EXISTS {cats}")).await;
        let _ = c.query_drop(format!("DROP TABLE IF EXISTS {hooks}")).await;
        eprintln!("cannot create scratch tables ({e}), skipping db test");
        return;
    }
    let result = db_checks(&mut c, &cats, &hooks).await;
    let _ = c.query_drop(format!("DROP TABLE IF EXISTS {cats}")).await;
    let _ = c.query_drop(format!("DROP TABLE IF EXISTS {hooks}")).await;
    result.unwrap();
}

async fn db_checks(
    c: &mut mysql_async::Conn,
    cats: &str,
    hooks: &str,
) -> Result<(), mysql_async::Error> {
    // seeded: Spells to console level 2 + file, a stale name for AA, a deprecated row (DeprecatedCS = 5), an id past
    // the end, and Info logging to file
    c.query_drop(format!(
        "INSERT INTO {cats} VALUES (1,'old name',0,0,0,0,0),(5,'Deprecated',0,0,0,0,0),(24,'Spells',2,1,0,0,0),\
         (53,'Info',1,0,0,0,0),(500,'future',1,1,1,1,1)"
    ))
    .await?;
    c.query_drop(format!("INSERT INTO {hooks} (id, webhook_name, webhook_url) VALUES (7,'main','https://example.invalid/h')"))
        .await?;

    let sys = LogSys::new();
    sys.load_defaults(Platform::World);
    let sink = captured(&sys);
    let t = Tables {
        logsys_categories: cats.into(),
        discord_webhooks: hooks.into(),
        inject: false,
    };
    sys.load_database_settings_from(c, false, &t).await?;

    let s = sys.settings_of(Category::Spells);
    assert_eq!(
        (s.log_to_console, s.log_to_file, s.is_category_enabled),
        (2, 1, 1)
    );
    assert!(sys.is_enabled(Level::Detail, Category::Spells));
    // Info is forced to console and file
    let i = sys.settings_of(Category::Info);
    assert_eq!((i.log_to_console, i.log_to_file), (1, 1));
    // Crash forced on everywhere
    let k = sys.settings_of(Category::Crash);
    assert_eq!((k.log_to_console, k.log_to_gmsay, k.log_to_file), (1, 1, 1));
    // the id past the end is skipped
    // missing categories are added with the built-in defaults, renamed ones updated, deprecated ones deleted
    let rows: Vec<(i32, String, i16)> = c
        .query(format!("SELECT log_category_id, log_category_description, log_to_console FROM {cats} ORDER BY 1"))
        .await?;
    let ids: Vec<i32> = rows.iter().map(|r| r.0).collect();
    assert!(!ids.contains(&5), "deprecated row deleted");
    assert!(ids.contains(&500), "rows past the end stay");
    let deprecated = CATEGORY_NAMES
        .iter()
        .filter(|n| n.contains("Deprecated"))
        .count();
    assert_eq!(
        ids.len(),
        MAX_CATEGORY_ID - 1 - deprecated + 1,
        "all current categories present + the future one"
    );
    assert_eq!(rows[0], (1, "AA".to_string(), 0), "renamed");
    let err = rows.iter().find(|r| r.0 == Category::Error as i32).unwrap();
    assert_eq!(
        (err.1.as_str(), err.2),
        ("Error", 1),
        "added with the default console level"
    );
    assert_eq!(
        sys.webhooks(),
        vec![DiscordWebhook {
            id: 7,
            webhook_name: "main".into(),
            webhook_url: "https://example.invalid/h".into()
        }]
    );
    let l = lines(&sink);
    assert!(
        l.iter()
            .any(|x| x.contains("Automatically adding new log category [Error] (11) ")),
        "{l:?}"
    );
    assert!(
        l.iter()
            .any(|x| x.contains("Logging category [Deprecated] (5) is now deprecated")),
        "{l:?}"
    );
    assert!(
        l.iter()
            .any(|x| x.contains("Updating log category [old name] (1) to new name [AA]")),
        "{l:?}"
    );
    assert!(
        l.iter()
            .any(|x| x.contains("Loaded [") && x.contains("log categories")),
        "{l:?}"
    );

    // reload picks up a change made in the table
    c.query_drop(format!(
        "UPDATE {cats} SET log_to_console = 0, log_to_file = 0 WHERE log_category_id = 24"
    ))
    .await?;
    sys.load_database_settings_from(c, false, &t).await?;
    assert!(!sys.is_enabled(Level::General, Category::Spells));
    Ok(())
}

#[tokio::test]
async fn reload_with_unreachable_table_is_an_error() {
    let Ok(opts) = eq_db_repos::conn::opts_from_eqemu_config(&config()) else {
        return;
    };
    let pool = mysql_async::Pool::new(opts);
    let Ok(mut c) = pool.get_conn().await else {
        return;
    };
    let sys = LogSys::new();
    sys.load_defaults(Platform::World);
    let t = Tables {
        logsys_categories: format!("zz_{}_eqlog_missing", std::process::id()),
        inject: false,
        ..Tables::default()
    };
    assert!(
        sys.load_database_settings_from(&mut c, false, &t)
            .await
            .is_err()
    );
    // the defaults stay
    assert!(sys.is_enabled(Level::General, Category::Info));
}

#[test]
fn log_path_resolution_like_path_manager() {
    let base = std::env::temp_dir().join(format!("eqlog_paths_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("mylogs")).unwrap();
    let norm = |s: String| s.replace('\\', "/");
    // configured dir exists under the server folder
    assert_eq!(
        norm(resolve_log_path(&base, "mylogs/")),
        norm(base.join("mylogs").to_string_lossy().to_string())
    );
    // nothing exists: the configured name under the server folder (StartFileLogs creates it)
    assert_eq!(
        norm(resolve_log_path(&base, "logs/")),
        norm(base.join("logs").to_string_lossy().to_string())
    );
    // configured dir missing but <server>/logs exists: the fallback
    std::fs::create_dir_all(base.join("logs")).unwrap();
    assert_eq!(
        norm(resolve_log_path(&base, "gone")),
        norm(base.join("logs").to_string_lossy().to_string())
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// Not in the C++ (one program per process there): in a process that runs several programs as threads,
/// each thread with a scope logs as its own program, with its own zone on the console line, its own log
/// file and its own GM say handler; a thread without one logs as the process.
#[test]
fn a_thread_scope_logs_as_its_own_program() {
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("eqlog_scope_test_{pid}"));
    let _ = std::fs::remove_dir_all(&dir);
    let sys = Arc::new(LogSys::new());
    sys.load_defaults(Platform::World);
    sys.set_log_path(dir.to_str().unwrap());
    sys.set_settings_of(
        Category::Spells,
        LogSettings {
            log_to_console: 1,
            log_to_file: 1,
            log_to_gmsay: 1,
            ..Default::default()
        },
    );
    sys.mark_file_logs_enabled();
    sys.start_file_logs("");
    let sink = captured(&sys);
    let process_gmsay = Arc::new(Mutex::new(Vec::<String>::new()));
    let g = process_gmsay.clone();
    sys.set_gmsay_handler(Arc::new(move |_, _, m| {
        g.lock().unwrap().push(m.to_string())
    }));
    assert!(!sys.in_thread_scope());

    let zone = |name: &'static str| {
        let sys = sys.clone();
        std::thread::spawn(move || {
            sys.enter_thread_scope(Platform::Zone);
            assert!(sys.in_thread_scope());
            assert_eq!(
                (sys.platform(), sys.platform_file_name()),
                (Platform::Zone, "zone".to_string())
            );
            sys.set_origination_info(OriginationInfo {
                zone_short_name: name.into(),
                zone_long_name: name.into(),
                instance_id: 0,
            });
            let heard = Arc::new(Mutex::new(Vec::<String>::new()));
            let h = heard.clone();
            sys.set_gmsay_handler(Arc::new(move |_, _, m| {
                h.lock().unwrap().push(m.to_string())
            }));
            sys.start_file_logs(&format!("{name}_version_0_inst_id_0_port_7000"));
            out(
                &sys,
                Level::General,
                Category::Spells,
                &format!("cast in {name}"),
            );
            // a thread that works for this one (the zone's quests) logs as it: same handler, same file
            let own = sys.thread_scope();
            let helper = sys.clone();
            std::thread::spawn(move || {
                helper.join_thread_scope(own);
                out(
                    &helper,
                    Level::General,
                    Category::Spells,
                    &format!("script in {name}"),
                );
            })
            .join()
            .unwrap();
            let heard = heard.lock().unwrap().clone();
            // leaving the scope closes the thread's file and gives the thread the process's identity back
            sys.leave_thread_scope();
            assert_eq!(sys.platform(), Platform::World);
            heard
        })
    };
    let (a, b) = (zone("qeynos2"), zone("freportw"));
    let (heard_a, heard_b) = (a.join().unwrap(), b.join().unwrap());
    out(&sys, Level::General, Category::Spells, "cast in world");
    sys.close_file_logs();

    // each zone's handler heard its own line only; the process's heard world's
    assert_eq!(heard_a, ["cast in qeynos2", "script in qeynos2"]);
    assert_eq!(heard_b, ["cast in freportw", "script in freportw"]);
    assert_eq!(*process_gmsay.lock().unwrap(), ["cast in world"]);

    // one file per program, each with its own lines and its own platform name
    let read = |p: std::path::PathBuf| {
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p:?}: {e}"))
    };
    let world = read(dir.join(format!("world_{pid}.log")));
    let qeynos = read(dir.join(format!(
        "zone/qeynos2_version_0_inst_id_0_port_7000_{pid}.log"
    )));
    let freeport = read(dir.join(format!(
        "zone/freportw_version_0_inst_id_0_port_7000_{pid}.log"
    )));
    assert!(
        world.trim_end().ends_with("[World] [Spells] cast in world") && world.lines().count() == 1,
        "{world}"
    );
    assert!(
        qeynos
            .trim_end()
            .ends_with("[Zone] [Spells] script in qeynos2")
            && qeynos.contains("[Zone] [Spells] cast in qeynos2\n")
            && qeynos.lines().count() == 2,
        "{qeynos}"
    );
    assert!(
        freeport
            .trim_end()
            .ends_with("[Zone] [Spells] script in freportw")
            && freeport.contains("[Zone] [Spells] cast in freportw\n")
            && freeport.lines().count() == 2,
        "{freeport}"
    );

    // the console lines carry the thread's platform and zone
    let console = lines(&sink);
    let line = |needle: &str| {
        console
            .iter()
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("{needle} in {console:#?}"))
            .clone()
    };
    assert!(
        line("cast in qeynos2").trim_start().starts_with("Zone")
            && line("cast in qeynos2").contains("qeynos2")
    );
    assert!(line("cast in freportw").trim_start().starts_with("Zone"));
    assert!(line("cast in world").trim_start().starts_with("World"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the one log system of a process costs the zone threads that share it: each thread of a `rust-server`
/// logs through a scope of its own (own file) to the same `LogSys`. Time per line with 1 thread against 16.
/// `cargo test -p eq-log --release -- --ignored --nocapture log_lines_of_scoped_threads`
#[test]
#[ignore = "manual benchmark"]
fn log_lines_of_scoped_threads() {
    let dir = std::env::temp_dir().join(format!("eqlog_bench_{}", std::process::id()));
    let sys = Arc::new(LogSys::new());
    sys.load_defaults(Platform::Zone);
    sys.set_log_path(dir.to_str().unwrap());
    sys.set_settings_of(
        Category::Spells,
        LogSettings {
            log_to_file: 1,
            ..Default::default()
        },
    );
    sys.mark_file_logs_enabled();
    const LINES: usize = 20_000;
    let run = |threads: usize| {
        let t0 = std::time::Instant::now();
        let hs: Vec<_> = (0..threads)
            .map(|i| {
                let sys = sys.clone();
                std::thread::spawn(move || {
                    sys.enter_thread_scope(Platform::Zone);
                    sys.start_file_logs(&format!("bench{threads}_{i}"));
                    for n in 0..LINES {
                        sys.out(
                            Level::General,
                            Category::Spells,
                            "src/zone/spells.cpp",
                            "CastSpell",
                            10,
                            &format!("casting {n}"),
                        );
                    }
                    sys.leave_thread_scope();
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        t0.elapsed().as_secs_f64() * 1e6 / LINES as f64
    };
    let (one, many) = (run(1), run(4));
    eprintln!(
        "per line, 1 thread: {one:.2} us; 4 threads at once: {many:.2} us (each thread's own line)"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
