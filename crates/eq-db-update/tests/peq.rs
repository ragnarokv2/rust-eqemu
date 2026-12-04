//! The update code against a real database (the PEQ dump of the Acceptance runs). Skips without
//! EQEMU_SERVER_DIR, fails without it when EQEMU_REQUIRE_SERVER is set.
//!
//! Safety: the checks only read. What is written goes to a database of its own, `zz_eqdbupdate<pid>`,
//! dropped at the end.

use std::time::Duration;

use eq_db_update::dump::{Connection, DatabaseDumpService};
use eq_db_update::{
    CURRENT_BINARY_DATABASE_VERSION, DatabaseUpdate, DatabaseVersion, Entry, Fatal, MANIFEST,
};
use mysql_async::prelude::Queryable;
use mysql_async::{OptsBuilder, Pool};

fn server_dir() -> Option<String> {
    match std::env::var("EQEMU_SERVER_DIR") {
        Ok(d) => Some(d),
        Err(_) => {
            assert!(
                std::env::var_os("EQEMU_REQUIRE_SERVER").is_none(),
                "EQEMU_REQUIRE_SERVER is set and EQEMU_SERVER_DIR is not"
            );
            eprintln!("skipped: EQEMU_SERVER_DIR not set");
            None
        }
    }
}

fn opts(dir: &str) -> OptsBuilder {
    eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
        .expect("eqemu_config.json")
}

/// The database of the config is at the binary's version or above: nothing is pending and
/// `CheckDbUpdates` changes nothing. Every one of the 298 checks is SQL the server takes: a check may
/// fail only because a table or column it names is gone (upstream's older checks name tables that later
/// entries dropped or renamed; a check is only run for versions above the database's).
#[tokio::test]
async fn the_peq_database_is_up_to_date_and_takes_every_check() {
    let Some(dir) = server_dir() else { return };
    let pool = Pool::new(opts(&dir));
    let u = DatabaseUpdate::new(pool.clone());
    let v = u.get_database_versions().await;
    assert!(
        v.server_database_version >= CURRENT_BINARY_DATABASE_VERSION,
        "the test database is at {}, below the manifest's {CURRENT_BINARY_DATABASE_VERSION}",
        v.server_database_version
    );
    assert!(!u.has_pending_updates().await);
    assert_eq!(u.check_db_updates().await, Ok(()));
    assert_eq!(u.get_database_versions().await, v);

    let mut c = pool.get_conn().await.unwrap();
    let (mut ok, mut to_run, mut gone, mut refused) = (0, Vec::new(), Vec::new(), Vec::new());
    for e in MANIFEST {
        match c.query::<mysql_async::Row, _>(e.check).await {
            // 1146 no such table, 1054 unknown column, 1049 unknown database (a check of another schema)
            Err(mysql_async::Error::Server(s)) if [1146, 1054, 1049].contains(&s.code) => {
                gone.push(e.version)
            }
            Err(err) => refused.push(format!("{} {}: {err}", e.version, e.description)),
            Ok(_) => {}
        }
        if DatabaseUpdate::should_run_migration(e, &u.get_query_result(e).await) {
            to_run.push(e.version);
        } else {
            ok += 1;
        }
    }
    println!(
        "{} checks: {ok} find their entry applied, {} would run it ({to_run:?}); {} name a table or column that is gone ({gone:?})",
        MANIFEST.len(),
        to_run.len(),
        gone.len()
    );
    assert!(refused.is_empty(), "{}", refused.join("\n"));
    // the newest entry is in a database at its version
    assert!(!to_run.contains(&CURRENT_BINARY_DATABASE_VERSION));
    drop(c);
    pool.disconnect().await.unwrap();
}

static TEST_ENTRIES: &[Entry] = &[
    // has to run: two statements and the empty one after the last `;`
    Entry {
        version: 3,
        description: "test_adds_a_table_and_a_row",
        check: "SHOW TABLES LIKE 'update_a'",
        condition: "empty",
        matches: "",
        sql: "\nCREATE TABLE `update_a` (`id` int NOT NULL, `name` varchar(16) NULL);\nINSERT INTO `update_a` VALUES (1, 'one'), (2, NULL);\n",
        content_schema_update: false,
        force_interactive: false,
    },
    // already there: the column is in the table
    Entry {
        version: 4,
        description: "test_column_is_there",
        check: "SHOW COLUMNS FROM `db_version` LIKE 'version'",
        condition: "empty",
        matches: "",
        sql: "ALTER TABLE `db_version` ADD COLUMN `never` int",
        content_schema_update: false,
        force_interactive: false,
    },
    // has to run: reads what entry 3 wrote (NULL cells are left out of the check's text)
    Entry {
        version: 5,
        description: "test_widens_a_column",
        check: "SHOW COLUMNS FROM `update_a` LIKE 'name'",
        condition: "missing",
        matches: "varchar(64)",
        sql: "ALTER TABLE `update_a` MODIFY COLUMN `name` varchar(64) NULL;",
        content_schema_update: true,
        force_interactive: false,
    },
    // above the binary's version: not looked at
    Entry {
        version: 7,
        description: "test_above_the_binary",
        check: "SELECT 1",
        condition: "not_empty",
        matches: "",
        sql: "CREATE TABLE `update_never` (`id` int)",
        content_schema_update: false,
        force_interactive: false,
    },
];

static FAILING: &[Entry] = &[Entry {
    version: 7,
    description: "test_fails_in_its_second_statement",
    check: "SHOW TABLES LIKE 'update_b'",
    condition: "empty",
    matches: "",
    sql: "CREATE TABLE `update_b` (`id` int); ALTER TABLE `no_such_table` ADD COLUMN `x` int; CREATE TABLE `update_c` (`id` int);",
    content_schema_update: false,
    force_interactive: false,
}];

static INTERACTIVE: &[Entry] = &[Entry {
    version: 7,
    description: "test_asks_first",
    check: "SHOW TABLES LIKE 'update_d'",
    condition: "empty",
    matches: "",
    sql: "CREATE TABLE `update_d` (`id` int)",
    content_schema_update: false,
    force_interactive: true,
}];

fn no() -> fn(Duration) -> Option<String> {
    |_| Some("n".into())
}

async fn count(c: &mut mysql_async::Conn, sql: &str) -> i64 {
    c.query_first::<i64, _>(sql).await.unwrap().unwrap()
}

/// `CheckDbUpdates` in a database of its own: the version columns are added, the entries between the
/// database's version and the binary's that are missing run in order, the others do not, the version is
/// written, a backup is made first, and a failing entry ends it with the version left as it was.
#[tokio::test]
async fn updates_run_in_a_database_of_their_own() {
    let Some(dir) = server_dir() else { return };
    let name = format!("zz_eqdbupdate{}", std::process::id());
    let admin = Pool::new(opts(&dir));
    let mut a = admin.get_conn().await.expect("database not reachable");
    a.query_drop(format!("DROP DATABASE IF EXISTS `{name}`"))
        .await
        .unwrap();
    a.query_drop(format!("CREATE DATABASE `{name}`"))
        .await
        .unwrap();
    let o = opts(&dir).db_name(Some(name.clone()));
    let pool = Pool::new(o.clone());
    let mut c = pool.get_conn().await.unwrap();
    // db_version as a database from before the bots and custom columns has it
    c.query_drop("CREATE TABLE `db_version` (`version` int(11) unsigned DEFAULT 0)")
        .await
        .unwrap();
    c.query_drop("INSERT INTO `db_version` VALUES (2)")
        .await
        .unwrap();

    let work = std::env::temp_dir().join(&name);
    std::fs::create_dir_all(&work).unwrap();
    let opts = mysql_async::Opts::from(o);
    let service = DatabaseDumpService::new(
        work.clone(),
        Connection {
            host: opts.ip_or_hostname().to_string(),
            port: opts.tcp_port(),
            username: opts.user().unwrap_or_default().to_string(),
            password: opts.pass().unwrap_or_default().to_string(),
            db: name.clone(),
        },
    );
    let can_dump = service.is_mysql_installed();

    let mut u = DatabaseUpdate::new(pool.clone())
        .set_backup(service)
        .set_skip_backup(!can_dump);
    u.binary = DatabaseVersion {
        server_database_version: 6,
        bots_database_version: 0,
        custom_database_version: 0,
    };
    u.entries = TEST_ENTRIES;
    u.entries_custom = &[];
    u.terminal = false;
    u.input = no();

    assert_eq!(
        u.get_database_versions().await,
        DatabaseVersion::default(),
        "no bots or custom column yet"
    );
    // entry 5 counts as missing while entry 3 has not made its table: its check finds nothing
    assert_eq!(u.missing_migrations(TEST_ENTRIES, 2, 6).await, vec![3, 5]);
    assert_eq!(u.check_db_updates().await, Ok(()));
    assert_eq!(
        u.get_database_versions().await,
        DatabaseVersion {
            server_database_version: 6,
            bots_database_version: 0,
            custom_database_version: 0
        }
    );
    assert!(!u.has_pending_updates().await);
    assert_eq!(count(&mut c, "SELECT COUNT(*) FROM `update_a`").await, 2);
    let ty: String = c
        .query_first("SELECT COLUMN_TYPE FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = 'update_a' AND COLUMN_NAME = 'name'")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ty, "varchar(64)");
    let cols: Vec<String> = c
        .query_map("SHOW COLUMNS FROM `db_version`", |r: mysql_async::Row| {
            r.get::<String, _>(0).unwrap()
        })
        .await
        .unwrap();
    assert_eq!(cols, ["version", "bots_version", "custom_version"]);
    assert_eq!(count(&mut c, "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = 'update_never'").await, 0);

    // the backup: one compressed dump, no .sql and no credentials file left behind
    if can_dump {
        let files: Vec<String> = std::fs::read_dir(work.join("backups"))
            .unwrap()
            .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(files[0].starts_with(&format!("{name}-")), "{files:?}");
        assert!(
            files[0].ends_with(".tar.gz") || files[0].ends_with(".zip"),
            "{files:?}"
        );
        assert!(
            std::fs::metadata(work.join("backups").join(&files[0]))
                .unwrap()
                .len()
                > 100
        );
        assert!(!work.join("login.my.cnf").exists());
    } else {
        println!("no mysql client on this machine: the backup step was not checked");
    }

    // a second run finds nothing to do
    assert_eq!(u.check_db_updates().await, Ok(()));

    // an entry that fails: the statements before the failing one ran, the ones after did not, the
    // version stays
    let mut u = u.set_skip_backup(true);
    u.binary.server_database_version = 7;
    u.entries = FAILING;
    assert_eq!(
        u.check_db_updates().await,
        Err(Fatal(
            "Database migration [test_fails_in_its_second_statement] failed to run".into()
        ))
    );
    assert_eq!(u.get_database_versions().await.server_database_version, 6);
    assert_eq!(count(&mut c, "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME IN ('update_b', 'update_c')").await, 1);
    // with a terminal the operator may skip it: the run goes on and the version is written
    u.terminal = true;
    u.input = |_| Some("y".into());
    c.query_drop("DROP TABLE `update_b`").await.unwrap();
    assert_eq!(u.check_db_updates().await, Ok(()));
    assert_eq!(u.get_database_versions().await.server_database_version, 7);

    // an entry that asks first: "n" (or no answer) ends it before anything runs
    c.query_drop("UPDATE `db_version` SET `version` = 6")
        .await
        .unwrap();
    u.entries = INTERACTIVE;
    u.input = no();
    if std::env::var_os("FORCE_INTERACTIVE").is_none() {
        assert_eq!(
            u.check_db_updates().await,
            Err(Fatal("Exiting due to user input".into()))
        );
        assert_eq!(count(&mut c, "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = 'update_d'").await, 0);
        u.input = |_| Some("y".into());
    }
    assert_eq!(u.check_db_updates().await, Ok(()));
    assert_eq!(count(&mut c, "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = 'update_d'").await, 1);
    assert_eq!(u.get_database_versions().await.server_database_version, 7);

    drop(c);
    a.query_drop(format!("DROP DATABASE `{name}`"))
        .await
        .unwrap();
    let _ = std::fs::remove_dir_all(&work);
    drop(a);
    pool.disconnect().await.unwrap();
    admin.disconnect().await.unwrap();
}

/// Three of upstream's entries, replayed: the tables they touch are copied (structure only) into a
/// database of its own, the columns the entries add are dropped, the version is set to 9324, and
/// `CheckDbUpdates` with the real manifest has to bring every table back to what the PEQ database has.
#[tokio::test]
async fn upstream_entries_rebuild_the_peq_tables() {
    let Some(dir) = server_dir() else { return };
    let name = format!("zz_eqdbupdate{}r", std::process::id());
    let admin = Pool::new(opts(&dir));
    let mut a = admin.get_conn().await.expect("database not reachable");
    let source: String = a.query_first("SELECT DATABASE()").await.unwrap().unwrap();
    let at: i32 = a
        .query_first("SELECT `version` FROM `db_version`")
        .await
        .unwrap()
        .unwrap();
    if at != CURRENT_BINARY_DATABASE_VERSION {
        println!(
            "skipped: the database is at {at}, the manifest ends at {CURRENT_BINARY_DATABASE_VERSION}"
        );
        return;
    }
    a.query_drop(format!("DROP DATABASE IF EXISTS `{name}`"))
        .await
        .unwrap();
    a.query_drop(format!("CREATE DATABASE `{name}`"))
        .await
        .unwrap();
    const TABLES: &[&str] = &[
        "db_version",
        "character_corpses",
        "npc_types",
        "spawnentry",
        "spawn2",
        "lootdrop_entries",
        "loottable_entries",
        "character_stats_record",
        "character_parcels",
        "character_parcels_containers",
    ];
    for t in TABLES {
        a.query_drop(format!("CREATE TABLE `{name}`.`{t}` LIKE `{source}`.`{t}`"))
            .await
            .unwrap();
    }
    let pool = Pool::new(opts(&dir).db_name(Some(name.clone())));
    let mut c = pool.get_conn().await.unwrap();
    c.query_drop("INSERT INTO `db_version` (`version`) VALUES (9324)")
        .await
        .unwrap();
    // undo 9325, 9327 and 9328
    for (t, col) in [
        ("character_corpses", "entity_variables"),
        ("character_stats_record", "heal_amount"),
        ("character_parcels", "evolve_amount"),
        ("character_parcels_containers", "evolve_amount"),
    ] {
        c.query_drop(format!("ALTER TABLE `{t}` DROP COLUMN `{col}`"))
            .await
            .unwrap();
    }

    let u = DatabaseUpdate::new(pool.clone()).set_skip_backup(true);
    assert_eq!(
        u.missing_migrations(MANIFEST, 9324, 9328).await,
        vec![9325, 9327, 9328]
    );
    assert_eq!(u.check_db_updates().await, Ok(()));
    assert_eq!(
        u.get_database_versions().await.server_database_version,
        9328
    );
    // columns (place, type, null, default, extra) and indexes; `CREATE TABLE ... LIKE` copies no foreign
    // key, so the tables are not compared by their CREATE TABLE text
    let mut columns = 0;
    for t in TABLES.iter().filter(|t| **t != "db_version") {
        let mut shape = Vec::new();
        for db in [&source, &name] {
            let cols: Vec<String> = a
                .query(format!(
                    "SELECT CONCAT_WS('|', ORDINAL_POSITION, COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, IFNULL(COLUMN_DEFAULT, '<null>'), EXTRA) \
                     FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = '{db}' AND TABLE_NAME = '{t}' ORDER BY ORDINAL_POSITION"
                ))
                .await
                .unwrap();
            let idx: Vec<String> = a
                .query(format!(
                    "SELECT CONCAT_WS('|', INDEX_NAME, SEQ_IN_INDEX, COLUMN_NAME, NON_UNIQUE) \
                     FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = '{db}' AND TABLE_NAME = '{t}' ORDER BY INDEX_NAME, SEQ_IN_INDEX"
                ))
                .await
                .unwrap();
            columns += cols.len();
            shape.push((cols, idx));
        }
        assert!(!shape[0].0.is_empty(), "{t}");
        assert_eq!(shape[0], shape[1], "{t}");
    }
    println!(
        "{} tables, {} columns: the same in both databases",
        TABLES.len() - 1,
        columns / 2
    );
    drop(c);
    a.query_drop(format!("DROP DATABASE `{name}`"))
        .await
        .unwrap();
    drop(a);
    pool.disconnect().await.unwrap();
    admin.disconnect().await.unwrap();
}
