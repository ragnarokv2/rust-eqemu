//! `common/database/database_update.cpp`: world brings the database to the version this build was written
//! for, one manifest entry after the other, and zone refuses to boot while entries are pending.
//!
//! The entries are upstream's (`manifest.rs`, written by `eqdb-gen --update-manifest`). What differs from
//! the C++:
//! - where the C++ calls `std::exit(1)` the functions return [`Fatal`]; the program that called ends.
//! - the binary's bot version is 0 unless `Bots:Enabled` is true ([`DatabaseUpdate::set_bots_enabled`],
//!   `GetBinaryDatabaseVersions`); the bot manifest then runs after the others.
//! - upstream's world also turns `Bots:Enabled` on when it finds a `bot_data` table; this port does not
//!   (see docs/plans/b1-bot-tables.md).

pub mod dump;
pub mod manifest;

use std::io::IsTerminal;
use std::time::Duration;

use mysql_async::prelude::Queryable;
use mysql_async::{Pool, Row, Value};

pub use manifest::{
    CURRENT_BINARY_BOTS_DATABASE_VERSION, CURRENT_BINARY_DATABASE_VERSION,
    CUSTOM_BINARY_DATABASE_VERSION, MANIFEST, MANIFEST_BOTS, MANIFEST_CUSTOM,
};

/// `ManifestEntry`
#[derive(Debug)]
pub struct Entry {
    /// database version of the migration
    pub version: i32,
    pub description: &'static str,
    /// query that checks against the condition
    pub check: &'static str,
    /// `contains`, `match`, `missing`, `empty` or `not_empty`
    pub condition: &'static str,
    /// (`match` in the C++) used with the conditions `missing`, `match` and `contains`
    pub matches: &'static str,
    /// the SQL that runs when the condition is true
    pub sql: &'static str,
    /// the entry runs against the content database
    pub content_schema_update: bool,
    /// the operator is asked before any entry runs
    pub force_interactive: bool,
}

/// `DatabaseVersion`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DatabaseVersion {
    pub server_database_version: i32,
    pub bots_database_version: i32,
    pub custom_database_version: i32,
}

/// The C++ ends the process with exit code 1 here; the text is what it logged last.
#[derive(Debug, PartialEq, Eq)]
pub struct Fatal(pub String);

impl std::fmt::Display for Fatal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

const BREAK_LENGTH: usize = 70;

fn rule() -> String {
    "-".repeat(BREAK_LENGTH)
}

/// One word from the operator within `wait`, or None. (`std::cin >> input` on a thread, 60 s.)
pub type Input = fn(Duration) -> Option<String>;

fn stdin_word(wait: Duration) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_ok() {
            let _ = tx.send(line.split_whitespace().next().unwrap_or("").to_string());
        }
    });
    rx.recv_timeout(wait).ok()
}

/// `DatabaseUpdate`
pub struct DatabaseUpdate {
    database: Pool,
    content_database: Pool,
    skip_backup: bool,
    backup: Option<dump::DatabaseDumpService>,
    /// what the build expects (upstream's constants; a test sets its own)
    pub binary: DatabaseVersion,
    pub entries: &'static [Entry],
    pub entries_custom: &'static [Entry],
    pub entries_bots: &'static [Entry],
    pub input: Input,
    /// `is_atty()`
    pub terminal: bool,
}

impl DatabaseUpdate {
    /// `SetDatabase`; the content database is the same one until `set_content_database`.
    pub fn new(database: Pool) -> DatabaseUpdate {
        DatabaseUpdate {
            content_database: database.clone(),
            database,
            skip_backup: false,
            backup: None,
            binary: DatabaseVersion {
                server_database_version: CURRENT_BINARY_DATABASE_VERSION,
                bots_database_version: 0,
                custom_database_version: CUSTOM_BINARY_DATABASE_VERSION,
            },
            entries: MANIFEST,
            entries_custom: MANIFEST_CUSTOM,
            entries_bots: MANIFEST_BOTS,
            input: stdin_word,
            terminal: std::io::stdin().is_terminal(),
        }
    }

    /// `RuleB(Bots, Enabled)` as `GetBinaryDatabaseVersions` reads it: the binary's bot version is
    /// `CURRENT_BINARY_BOTS_DATABASE_VERSION` when true, else 0.
    pub fn set_bots_enabled(mut self, enabled: bool) -> DatabaseUpdate {
        self.binary.bots_database_version = if enabled {
            CURRENT_BINARY_BOTS_DATABASE_VERSION
        } else {
            0
        };
        self
    }

    /// `Bots:Enabled` of the `default` ruleset in `rule_values`, which is what the C++ has loaded when it
    /// builds the binary versions (`LoadRules(&database, "default")`). A missing row or table is false.
    pub async fn bots_enabled_in_database(&self) -> bool {
        let r = rows(
            &self.database,
            "SELECT `rule_value` FROM `rule_values` WHERE `rule_name` = 'Bots:Enabled' AND `ruleset_id` = \
             (SELECT `ruleset_id` FROM `rule_sets` WHERE `name` = 'default' LIMIT 1) LIMIT 1",
        )
        .await;
        r.ok()
            .and_then(|r| r.first().and_then(|r| cell(r, 0)))
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1"))
    }

    /// `SetContentDatabase`
    pub fn set_content_database(mut self, db: Pool) -> DatabaseUpdate {
        self.content_database = db;
        self
    }

    /// `SetSkipBackup`
    pub fn set_skip_backup(mut self, skip: bool) -> DatabaseUpdate {
        self.skip_backup = skip;
        self
    }

    /// The dump that runs before entries are applied (the C++ builds a `DatabaseDumpService` from the
    /// global config there). Without one the backup step logs that it cannot run.
    pub fn set_backup(mut self, service: dump::DatabaseDumpService) -> DatabaseUpdate {
        self.backup = Some(service);
        self
    }

    /// `GetDatabaseVersions`
    pub async fn get_database_versions(&self) -> DatabaseVersion {
        let rows = rows(
            &self.database,
            "SELECT `version`, `bots_version`, `custom_version` FROM `db_version` LIMIT 1",
        )
        .await;
        let Some(r) = rows.as_ref().ok().and_then(|r| r.first()) else {
            eq_log::error!("Failed to read from [db_version] table!");
            return DatabaseVersion::default();
        };
        let int = |i: usize| cell(r, i).map_or(0, |s| to_int(&s));
        DatabaseVersion {
            server_database_version: int(0),
            bots_database_version: int(1),
            custom_database_version: int(2),
        }
    }

    /// `GetBinaryDatabaseVersions`
    pub fn get_binary_database_versions(&self) -> DatabaseVersion {
        self.binary
    }

    /// `CheckDbUpdates`: this check takes action.
    pub async fn check_db_updates(&self) -> Result<(), Fatal> {
        self.inject_custom_version_column().await;
        self.inject_bots_version_column().await;
        let v = self.get_database_versions().await;
        let b = self.get_binary_database_versions();
        if Self::check_versions_up_to_date(v, b) {
            return Ok(());
        }
        for (entries, column, low, high) in [
            (
                self.entries,
                "version",
                v.server_database_version,
                b.server_database_version,
            ),
            (
                self.entries_custom,
                "custom_version",
                v.custom_database_version,
                b.custom_database_version,
            ),
            (
                self.entries_bots,
                "bots_version",
                v.bots_database_version,
                b.bots_database_version,
            ),
        ] {
            if self.update_manifest(entries, low, high).await? {
                eq_log::info!(
                    "Updates ran successfully, setting database version to [{high}] from [{low}]"
                );
                let _ = exec(
                    &self.database,
                    &format!("UPDATE `db_version` SET `{column}` = {high}"),
                )
                .await;
            }
        }
        Ok(())
    }

    /// `GetQueryResult`: the check's rows, the cells of a row joined with a space (NULL cells left out), the
    /// rows joined with a line break. A check that fails gives the empty string.
    pub async fn get_query_result(&self, e: &Entry) -> String {
        let db = if e.content_schema_update {
            &self.content_database
        } else {
            &self.database
        };
        let Ok(rows) = rows(db, e.check).await else {
            return String::new();
        };
        rows.iter()
            .map(|r| {
                (0..r.len())
                    .filter_map(|i| cell(r, i))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// `ShouldRunMigration`
    pub fn should_run_migration(e: &Entry, query_result: &str) -> bool {
        let r = trim(query_result);
        match e.condition {
            "contains" => r.contains(e.matches),
            "match" => r == e.matches,
            "missing" => !r.contains(e.matches),
            "empty" => r.is_empty(),
            "not_empty" => !r.is_empty(),
            _ => false,
        }
    }

    /// The versions above `version_low` up to `version_high` whose entry's check says it has to run.
    pub async fn missing_migrations(
        &self,
        entries: &[Entry],
        version_low: i32,
        version_high: i32,
    ) -> Vec<i32> {
        let mut missing = Vec::new();
        for version in version_low.saturating_add(1)..=version_high {
            for e in entries.iter().filter(|e| e.version == version) {
                let r = self.get_query_result(e).await;
                let has_migration = !Self::should_run_migration(e, &r);
                if !has_migration {
                    missing.push(e.version);
                }
                let prefix = if has_migration { "[ok]" } else { "[missing]" };
                eq_log::info!("[{}] {:>10} | [{}]", e.version, prefix, e.description);
            }
        }
        missing
    }

    /// `UpdateManifest`: true when the version range was walked (the caller then writes the new version).
    pub async fn update_manifest(
        &self,
        entries: &[Entry],
        version_low: i32,
        version_high: i32,
    ) -> Result<bool, Fatal> {
        // a database ahead of the binary (an older release after a newer one, or a custom version this
        // binary does not carry) is left as it is: the C++ would write the lower version back
        if version_low >= version_high {
            return Ok(false);
        }
        let missing = self
            .missing_migrations(entries, version_low, version_high)
            .await;
        let force_interactive = entries
            .iter()
            .any(|e| e.force_interactive && missing.contains(&e.version));
        eq_log::info!("{}", rule());

        if !missing.is_empty() && self.skip_backup {
            eq_log::info!("Skipping database backup");
        } else if !missing.is_empty() {
            eq_log::info!("Automatically backing up database before applying updates");
            eq_log::info!("{}", rule());
            match &self.backup {
                Some(s) => {
                    let mut s = s.clone();
                    s.dump_all_tables = true;
                    s.dump_with_compression = true;
                    s.database_dump()?;
                }
                None => eq_log::error!(
                    "No database dump is set up for this program; no backup was made"
                ),
            }
            eq_log::info!("{}", rule());
        }

        if !missing.is_empty() {
            eq_log::info!("Running database migrations. Please wait...");
            eq_log::info!("{}", rule());
        }

        if force_interactive && std::env::var_os("FORCE_INTERACTIVE").is_none() {
            eq_log::info!("{}", rule());
            eq_log::info!("Some migrations require user input. Running interactively");
            eq_log::info!("This is usually due to a major change that could cause data loss");
            eq_log::info!(
                "Your server is automatically backed up before these updates are applied"
            );
            eq_log::info!(
                "but you should also make sure you take a backup prior to running this update"
            );
            eq_log::info!("Would you like to run this update? [y/n] (Timeout 60s)");
            eq_log::info!("{}", rule());
            if (self.input)(Duration::from_secs(60)).as_deref().map(trim) != Some("y") {
                eq_log::info!("Exiting due to user input");
                return Err(Fatal("Exiting due to user input".into()));
            }
        }

        for m in &missing {
            for e in entries.iter().filter(|e| e.version == *m) {
                let mut errored_migration = false;
                let db = if e.content_schema_update {
                    &self.content_database
                } else {
                    &self.database
                };
                // 1065: the empty statement after the last `;`
                if let Err((number, message)) = exec(db, e.sql).await
                    && number != 1065
                    && !message.is_empty()
                {
                    eq_log::error!("(#{number}) [{message}]");
                    errored_migration = true;
                    eq_log::info!("Required database update failed. This could be a problem");
                    if self.terminal {
                        eq_log::info!("Would you like to skip this update? [y/n] (Timeout 60s)");
                        if (self.input)(Duration::from_secs(60)).as_deref().map(trim) == Some("y") {
                            errored_migration = false;
                            eq_log::info!("Skipping update [{}] [{}]", e.version, e.description);
                        }
                    } else {
                        eq_log::info!("Skipping update [{}] [{}]", e.version, e.description);
                    }
                }
                eq_log::info!(
                    "[{}] [{}] [{}]",
                    e.version,
                    e.description,
                    if errored_migration { "error" } else { "ok" }
                );
                if errored_migration {
                    eq_log::error!(
                        "Fatal | Database migration [{}] failed to run",
                        e.description
                    );
                    eq_log::error!("Fatal | Shutting down");
                    return Err(Fatal(format!(
                        "Database migration [{}] failed to run",
                        e.description
                    )));
                }
            }
        }

        eq_log::info!("{}", rule());
        Ok(true)
    }

    /// `CheckVersionsUpToDate`
    fn check_versions_up_to_date(v: DatabaseVersion, b: DatabaseVersion) -> bool {
        let state = |same: bool| {
            if same {
                "up to date"
            } else {
                "checking updates"
            }
        };
        eq_log::info!("{}", rule());
        eq_log::info!(
            "{:>8} | database [{}] binary [{}] {}",
            "Server",
            v.server_database_version,
            b.server_database_version,
            state(v.server_database_version == b.server_database_version)
        );
        if b.bots_database_version > 0 {
            eq_log::info!(
                "{:>8} | database [{}] binary [{}] {}",
                "Bots",
                v.bots_database_version,
                b.bots_database_version,
                state(v.bots_database_version == b.bots_database_version)
            );
        }
        if b.custom_database_version > 0 {
            eq_log::info!(
                "{:>8} | database [{}] binary [{}] {}",
                "Custom",
                v.custom_database_version,
                b.custom_database_version,
                state(v.custom_database_version == b.custom_database_version)
            );
        }
        eq_log::info!(
            "{:>8} | [server.auto_database_updates] [<green>true]",
            "Config"
        );
        eq_log::info!("{}", rule());
        // the bot version is optional: a binary version of 0 (Bots:Enabled false) is always up to date
        v.server_database_version >= b.server_database_version
            && v.bots_database_version >= b.bots_database_version
            && v.custom_database_version >= b.custom_database_version
    }

    /// `HasPendingUpdates`: zone does not boot until world has applied the updates.
    pub async fn has_pending_updates(&self) -> bool {
        let v = self.get_database_versions().await;
        !Self::check_versions_up_to_date(v, self.get_binary_database_versions())
    }

    /// `InjectBotsVersionColumn`
    async fn inject_bots_version_column(&self) {
        let r = rows(
            &self.database,
            "show columns from db_version where Field like '%bots_version%'",
        )
        .await;
        if r.map_or(0, |r| r.len()) == 0 {
            let _ = exec(
                &self.database,
                "ALTER TABLE db_version ADD bots_version int(11) DEFAULT '0' AFTER version",
            )
            .await;
        }
    }

    /// `InjectCustomVersionColumn`
    async fn inject_custom_version_column(&self) {
        let r = rows(
            &self.database,
            "SHOW COLUMNS FROM `db_version` LIKE 'custom_version'",
        )
        .await;
        if r.map_or(0, |r| r.len()) == 0 {
            eq_log::info!("Adding custom_version column to db_version table");
            let _ = exec(
                &self.database,
                "ALTER TABLE `db_version` ADD COLUMN `custom_version` INT(11) UNSIGNED NOT NULL DEFAULT 0",
            )
            .await;
        }
    }
}

/// `Strings::Trim`: spaces, tabs, line breaks, form feeds and vertical tabs off both ends.
fn trim(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\n', '\r', '\x0c', '\x0b'])
}

/// `Strings::ToInt`: the leading integer of the text, 0 without one.
fn to_int(s: &str) -> i32 {
    let t = s.trim_start();
    let end = t
        .char_indices()
        .find(|(i, c)| !(c.is_ascii_digit() || (*i == 0 && (*c == '-' || *c == '+'))))
        .map_or(t.len(), |(i, _)| i);
    t[..end].parse().unwrap_or(0)
}

/// A cell as the text protocol gives it; None for NULL.
fn cell(r: &Row, i: usize) -> Option<String> {
    match r.as_ref(i)? {
        Value::NULL => None,
        Value::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
        other => Some(other.as_sql(true).trim_matches('\'').to_string()),
    }
}

type SqlError = (u16, String);

fn sql_error(e: mysql_async::Error) -> SqlError {
    match e {
        mysql_async::Error::Server(s) => (s.code, s.message),
        other => (0, other.to_string()),
    }
}

async fn rows(pool: &Pool, sql: &str) -> Result<Vec<Row>, SqlError> {
    let mut c = pool.get_conn().await.map_err(sql_error)?;
    c.query(sql).await.map_err(sql_error)
}

/// `QueryDatabaseMulti`: every statement of `sql`, the first error ends it.
async fn exec(pool: &Pool, sql: &str) -> Result<(), SqlError> {
    let mut c = pool.get_conn().await.map_err(sql_error)?;
    c.query_drop(sql).await.map_err(sql_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A database ahead of the binary (custom version 25 against a binary without one) is not walked
    /// and so never written back lower; the C++ logged "setting database version to [0] from [25]".
    #[tokio::test]
    async fn a_database_ahead_of_the_binary_is_not_downgraded() {
        let u = DatabaseUpdate::new(mysql_async::Pool::new("mysql://x@127.0.0.1:1/x"));
        assert_eq!(u.update_manifest(&[], 25, 0).await, Ok(false));
        assert_eq!(u.update_manifest(&[], 9328, 9325).await, Ok(false));
    }

    fn entry(condition: &'static str, matches: &'static str) -> Entry {
        Entry {
            version: 1,
            description: "",
            check: "",
            condition,
            matches,
            sql: "",
            content_schema_update: false,
            force_interactive: false,
        }
    }

    #[test]
    fn should_run_migration_follows_the_five_conditions() {
        let run = |c, m, r| DatabaseUpdate::should_run_migration(&entry(c, m), r);
        assert!(run("contains", "int(11)", "id int(11) NO"));
        assert!(!run("contains", "bigint", "id int(11) NO"));
        assert!(run("match", "a b", " a b\n"));
        assert!(!run("match", "a", "a b"));
        assert!(run("missing", "bigint", "id int(11) NO"));
        assert!(!run("missing", "int", "id int(11) NO"));
        assert!(run("empty", "", " \n"));
        assert!(!run("empty", "", "x"));
        assert!(run("not_empty", "", "x"));
        assert!(!run("not_empty", "", ""));
        assert!(!run("other", "", ""));
        // an empty match is in every text
        assert!(run("contains", "", ""));
        assert!(!run("missing", "", "x"));
    }

    /// common/database/database_update.cpp:51-57 (`GetBinaryDatabaseVersions`) and :395-396
    /// (`CheckVersionsUpToDate`): the bot version is 0 unless Bots:Enabled, and then a database below
    /// 9055 is out of date; with the rule off any bot version is up to date.
    #[test]
    fn the_bot_version_follows_the_rule() {
        let pool = || mysql_async::Pool::new("mysql://x@127.0.0.1:1/x");
        let off = DatabaseUpdate::new(pool());
        assert_eq!(off.get_binary_database_versions().bots_database_version, 0);
        let on = DatabaseUpdate::new(pool()).set_bots_enabled(true);
        let b = on.get_binary_database_versions();
        assert_eq!(b.bots_database_version, 9055);
        let v = |bots| DatabaseVersion {
            server_database_version: b.server_database_version,
            bots_database_version: bots,
            custom_database_version: 0,
        };
        assert!(DatabaseUpdate::check_versions_up_to_date(
            v(0),
            off.get_binary_database_versions()
        ));
        assert!(!DatabaseUpdate::check_versions_up_to_date(v(9054), b));
        assert!(DatabaseUpdate::check_versions_up_to_date(v(9055), b));
    }

    /// common/database/database_update_manifest_bots.h and common/version.h:42
    /// (`CURRENT_BINARY_BOTS_DATABASE_VERSION` 9055).
    #[test]
    fn the_bot_manifest_is_upstreams() {
        assert_eq!(CURRENT_BINARY_BOTS_DATABASE_VERSION, 9055);
        assert_eq!(MANIFEST_BOTS.first().map(|e| e.version), Some(9035));
        assert_eq!(
            MANIFEST_BOTS.last().map(|e| e.version),
            Some(CURRENT_BINARY_BOTS_DATABASE_VERSION)
        );
        assert!(
            MANIFEST_BOTS
                .windows(2)
                .all(|w| w[0].version <= w[1].version)
        );
    }

    #[test]
    fn the_manifest_is_upstreams() {
        assert_eq!(MANIFEST.len(), 298);
        assert_eq!(MANIFEST_CUSTOM.len(), 1);
        assert_eq!(CURRENT_BINARY_DATABASE_VERSION, 9328);
        assert_eq!(CUSTOM_BINARY_DATABASE_VERSION, 0);
        assert_eq!(MANIFEST.first().map(|e| e.version), Some(9000));
        assert_eq!(
            MANIFEST.last().map(|e| e.version),
            Some(CURRENT_BINARY_DATABASE_VERSION)
        );
        for e in MANIFEST.iter().chain(MANIFEST_CUSTOM) {
            assert!(
                ["contains", "match", "missing", "empty", "not_empty"].contains(&e.condition),
                "{} has condition {}",
                e.description,
                e.condition
            );
            assert!(
                !e.check.is_empty() && !e.sql.is_empty(),
                "{}",
                e.description
            );
        }
        let count = |c: &str| MANIFEST.iter().filter(|e| e.condition == c).count();
        assert_eq!(
            (
                count("empty"),
                count("contains"),
                count("missing"),
                count("not_empty"),
                count("match")
            ),
            (241, 20, 21, 16, 0)
        );
        assert_eq!(
            MANIFEST.iter().filter(|e| e.content_schema_update).count(),
            31
        );
        assert_eq!(MANIFEST.iter().filter(|e| e.force_interactive).count(), 0);
    }

    #[test]
    fn to_int_and_trim() {
        assert_eq!(to_int("9328"), 9328);
        assert_eq!(to_int(" -4x"), -4);
        assert_eq!(to_int(""), 0);
        assert_eq!(to_int("x1"), 0);
        assert_eq!(trim(" \ta b\r\n"), "a b");
    }
}
