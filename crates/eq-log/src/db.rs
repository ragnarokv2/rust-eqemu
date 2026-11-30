//! `EQEmuLogSys::LoadLogDatabaseSettings` and `InjectTablesIfNotExist`: read `logsys_categories`, add the categories the
//! table lacks, drop the deprecated ones, refresh renamed ones, load `discord_webhooks`.

use crate::sys::{DiscordWebhook, LogSys, MAX_DISCORD_WEBHOOK_ID};
use crate::{CATEGORY_NAMES, Category, Level, MAX_CATEGORY_ID, Platform};
use eq_db_repos::repo::query_raw;
use eq_db_repos::tables::discord_webhooks::DiscordWebhooksRepository;
use eq_db_repos::tables::logsys_categories::{LogsysCategories, LogsysCategoriesRepository};
use mysql_async::prelude::Queryable;

/// Table names; the defaults are upstream's. Overridden only by tests (scratch copies).
#[derive(Debug, Clone)]
pub struct Tables {
    pub logsys_categories: String,
    pub discord_webhooks: String,
    /// `InjectTablesIfNotExist` creates missing tables under the real names only
    pub inject: bool,
}

impl Default for Tables {
    fn default() -> Self {
        Self {
            logsys_categories: "logsys_categories".into(),
            discord_webhooks: "discord_webhooks".into(),
            inject: true,
        }
    }
}

impl LogSys {
    fn info(&self, msg: &str) {
        self.out(
            Level::General,
            Category::Info,
            file!(),
            module_path!(),
            line!(),
            msg,
        );
    }

    /// `LoadLogDatabaseSettings(silent_load)`
    pub async fn load_database_settings(
        &self,
        db: &mut impl Queryable,
        silent_load: bool,
    ) -> Result<(), mysql_async::Error> {
        self.load_database_settings_from(db, silent_load, &Tables::default())
            .await
    }

    /// `ServerOP_ServerReloadRequest` type `ServerReload::Type::Logs` (`#reload logs`): read the settings again.
    pub async fn reload(&self, db: &mut impl Queryable) -> Result<(), mysql_async::Error> {
        self.load_database_settings(db, false).await
    }

    pub async fn load_database_settings_from(
        &self,
        db: &mut impl Queryable,
        silent_load: bool,
        tables: &Tables,
    ) -> Result<(), mysql_async::Error> {
        if tables.inject {
            self.inject_tables_if_not_exist(db).await?;
        }
        let cats_repo = LogsysCategoriesRepository::with_table(tables.logsys_categories.clone());
        #[allow(clippy::never_loop)]
        // upstream recurses here after an auto-add; this port reloads once
        loop {
            let mut categories = cats_repo
                .get_where(db, "TRUE ORDER BY log_category_id")
                .await?;
            let mut db_categories: Vec<i32> = Vec::with_capacity(categories.len());

            for c in &categories {
                if c.log_category_id <= Category::None as i32
                    || c.log_category_id >= MAX_CATEGORY_ID as i32
                {
                    continue;
                }
                let mut set = self.settings.write().unwrap_or_else(|e| e.into_inner());
                let s = &mut set.cur[c.log_category_id as usize];
                s.log_to_console = c.log_to_console as u8;
                s.log_to_file = c.log_to_file as u8;
                s.log_to_gmsay = c.log_to_gmsay as u8;
                s.log_to_discord = c.log_to_discord as u8;
                s.discord_webhook_id = c.discord_webhook_id;
                // any output on: the category counts as enabled (discord needs a webhook)
                let enabled = s.log_to_console > 0
                    || s.log_to_file > 0
                    || s.log_to_gmsay > 0
                    || (s.log_to_discord > 0 && s.discord_webhook_id > 0);
                if enabled {
                    s.is_category_enabled = 1;
                }
                // nothing logs to a file: no point in creating or keeping one open
                let to_file = s.log_to_file > 0;
                drop(set);
                if to_file {
                    self.mark_file_logs_enabled();
                }
                db_categories.push(c.log_category_id);
            }

            // auto inject categories that don't exist in the database
            let mut to_add: Vec<LogsysCategories> = Vec::new();
            for (i, name) in CATEGORY_NAMES
                .iter()
                .copied()
                .enumerate()
                .take(MAX_CATEGORY_ID)
                .skip(Category::AA as usize)
            {
                let missing = !db_categories.contains(&(i as i32));
                let deprecated = name.contains("Deprecated");
                if !missing && deprecated {
                    self.info(&format!(
                        "Logging category [{name}] ({i}) is now deprecated, deleting from database"
                    ));
                    cats_repo.delete_one(db, i as i32).await?;
                }
                if missing && !deprecated {
                    self.info(&format!(
                        "Automatically adding new log category [{name}] ({i})"
                    ));
                    let s = self.settings.read().unwrap_or_else(|e| e.into_inner()).cur[i];
                    to_add.push(LogsysCategories {
                        log_category_id: i as i32,
                        log_category_description: name.to_string(),
                        log_to_console: s.log_to_console as i16,
                        log_to_gmsay: s.log_to_gmsay as i16,
                        log_to_file: s.log_to_file as i16,
                        log_to_discord: s.log_to_discord as i16,
                        discord_webhook_id: 0,
                    });
                }
                // the category name differs in the database
                if let Some(c) = categories
                    .iter_mut()
                    .find(|c| c.log_category_id == i as i32 && c.log_category_description != name)
                {
                    self.info(&format!(
                        "Updating log category [{}] ({i}) to new name [{name}]",
                        c.log_category_description
                    ));
                    c.log_category_description = name.to_string();
                    cats_repo.replace_one(db, c).await?;
                }
            }
            if !to_add.is_empty() {
                cats_repo.replace_many(db, &to_add).await?;
                // C++ calls LoadLogDatabaseSettings() again with the default silent_load = false
                return Box::pin(self.load_database_settings_from(
                    db,
                    false,
                    &Tables {
                        inject: false,
                        ..tables.clone()
                    },
                ))
                .await;
            }

            if silent_load {
                self.silence_console();
            }
            self.info(&format!("Loaded [{}] log categories", categories.len()));

            // a database without the table (zones do not create it) just has no webhooks
            let hooks = DiscordWebhooksRepository::with_table(tables.discord_webhooks.clone())
                .get_where(db, &format!("id < {MAX_DISCORD_WEBHOOK_ID}"))
                .await
                .unwrap_or_default();
            if !hooks.is_empty() {
                let mut set = self.settings.write().unwrap_or_else(|e| e.into_inner());
                for w in &hooks {
                    set.webhooks.retain(|x| x.id != w.id);
                    set.webhooks.push(DiscordWebhook {
                        id: w.id,
                        webhook_name: w.webhook_name.clone(),
                        webhook_url: w.webhook_url.clone(),
                    });
                }
                drop(set);
                self.info(&format!("Loaded [{}] Discord webhooks", hooks.len()));
            }

            // force override these settings
            {
                let mut set = self.settings.write().unwrap_or_else(|e| e.into_inner());
                let g = Level::General as u8;
                let crash = &mut set.cur[Category::Crash as usize];
                crash.log_to_console = g;
                crash.log_to_gmsay = g;
                crash.log_to_file = g;
                let info = &mut set.cur[Category::Info as usize];
                info.log_to_file = g;
                info.log_to_console = g;
            }

            if silent_load {
                self.silence_console();
            }
            return Ok(());
        }
    }

    /// `InjectTablesIfNotExist`: not for zones (it would hit the database on every zone boot).
    async fn inject_tables_if_not_exist(
        &self,
        db: &mut impl Queryable,
    ) -> Result<(), mysql_async::Error> {
        if self.platform() == Platform::Zone {
            return Ok(());
        }
        if !table_exists(db, "discord_webhooks").await? {
            self.info("Creating table [discord_webhooks]");
            db.query_drop(
                "CREATE TABLE discord_webhooks (id INT auto_increment primary key NULL, webhook_name varchar(100) NULL, \
                 webhook_url varchar(255) NULL, created_at DATETIME NULL, deleted_at DATETIME NULL) ENGINE=InnoDB \
                 DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci;",
            )
            .await?;
        }
        if !table_exists(db, "logsys_categories").await? {
            self.info("Creating table [logsys_categories]");
            db.query_drop(
                "CREATE TABLE `logsys_categories` (`log_category_id` int(11) NOT NULL, `log_category_description` \
                 varchar(150) DEFAULT NULL, `log_to_console` smallint(11) DEFAULT 0, `log_to_file` smallint(11) DEFAULT 0, \
                 `log_to_gmsay` smallint(11) DEFAULT 0, `log_to_discord` smallint(11) DEFAULT 0, `discord_webhook_id` \
                 int(11) DEFAULT 0, PRIMARY KEY (`log_category_id`)) ENGINE=InnoDB DEFAULT CHARSET=latin1",
            )
            .await?;
        }
        Ok(())
    }
}

/// `Database::DoesTableExist`
async fn table_exists(db: &mut impl Queryable, name: &str) -> Result<bool, mysql_async::Error> {
    Ok(!query_raw(
        db,
        &format!("SHOW TABLES LIKE '{}'", eq_db_repos::escape(name)),
    )
    .await?
    .is_empty())
}
