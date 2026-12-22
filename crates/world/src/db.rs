//! The Database / WorldDatabase / SharedDatabase calls world makes (common/database.cpp,
//! world/worlddb.cpp, ...). As in the C++, a failed query is logged and treated as no rows.
//!
//! Every table name goes through [`Db::t`], so tests can point a whole flow at `zz_rustworld_*`
//! copies ([`Db::with_scratch_prefix`]); the server never sets a prefix.

use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Pool, Row};

use eq_db_repos::repo::{query_affected, query_insert, query_raw};
use eq_db_repos::tables::account::Account;
use eq_db_repos::{Cells, Entity, Repo, escape, latin1_decode};

use crate::launchers::EqlConfig;
use crate::structs::emu::TimeOfDay_Struct;
use crate::text::lossy;

#[derive(Clone, Debug)]
pub struct ZoneRow {
    pub zoneidnumber: u32,
    pub version: u8,
    pub short_name: Vec<u8>,
    pub long_name: Vec<u8>,
    pub safe_x: f32,
    pub safe_y: f32,
    pub safe_z: f32,
    pub safe_heading: f32,
}

#[derive(Clone)]
pub struct Db {
    /// None: no database (tests of the servertalk side); every query fails at once
    pub pool: Option<Pool>,
    prefix: Option<String>,
    /// `content_db`: the schema of a separate content database on the same server
    content: Option<String>,
}

impl Db {
    pub fn new(pool: Pool) -> Db {
        Db {
            pool: Some(pool),
            prefix: None,
            content: None,
        }
    }

    /// Tests only: no database at all (a failed query, like the C++ with the server down).
    pub fn offline() -> Db {
        Db {
            pool: None,
            prefix: None,
            content: None,
        }
    }

    /// Tests only: every table becomes `<prefix><table>` (prefix must start with `zz_`).
    pub fn with_scratch_prefix(pool: Pool, prefix: &str) -> Db {
        assert!(
            prefix.starts_with("zz_"),
            "scratch tables must start with zz_"
        );
        Db {
            pool: Some(pool),
            prefix: Some(prefix.to_string()),
            content: None,
        }
    }

    /// The real name of a table (the scratch copy in tests), in the content schema for a content
    /// table when one is set.
    pub fn t(&self, table: &str) -> String {
        let name = match &self.prefix {
            Some(p) => format!("{p}{table}"),
            None => table.to_string(),
        };
        eq_db_repos::content_table(self.content.as_deref(), table, name)
    }

    /// WorldBoot::LoadDatabaseConnections (the content database): the content tables are read
    /// from `schema` on the same server. A content database on another host, port or user, or
    /// an unusable name, is refused: content stays in this database, and the reason is returned.
    pub fn with_content(mut self, cfg: &crate::config::Config) -> Result<Db, (Db, String)> {
        let port = |p: u16| if p == 0 { 3306 } else { p };
        // shortcut: a content database on another host, port or user is not opened: the content
        // tables are read from the main database; upgrade: a second pool and the content reads
        // routed to it
        if (
            cfg.content_db_host.as_str(),
            port(cfg.content_db_port),
            cfg.content_db_user.as_str(),
        ) != (
            cfg.db_host.as_str(),
            port(cfg.db_port),
            cfg.db_user.as_str(),
        ) {
            return Err((
                self,
                format!(
                    "content_database [{}] is on another host, port or user than the main database, which this server cannot open: the content tables are read from the main database instead",
                    cfg.content_db_name
                ),
            ));
        }
        if !eq_db_repos::plain_schema_name(&cfg.content_db_name) {
            return Err((
                self,
                format!(
                    "content_database name [{}] is not a plain name",
                    cfg.content_db_name
                ),
            ));
        }
        self.content = Some(cfg.content_db_name.clone());
        Ok(self)
    }

    pub fn repo<T: Entity>(&self) -> Repo<T> {
        Repo::with_table(self.t(T::TABLE))
    }

    pub async fn conn(&self) -> Option<Conn> {
        let pool = self.pool.as_ref()?;
        match pool.get_conn().await {
            Ok(c) => Some(c),
            Err(e) => {
                eq_log::error!("[db] connection failed: {e}");
                None
            }
        }
    }

    pub async fn rows(&self, sql: &str) -> Vec<Row> {
        let Some(mut c) = self.conn().await else {
            return vec![];
        };
        match query_raw(&mut c, sql).await {
            Ok(r) => r,
            Err(e) => {
                eq_log::error!("[db] query failed [{sql}]: {e}");
                vec![]
            }
        }
    }

    /// `rows` for a read whose empty result is acted on (rows are deleted for what it does not
    /// hold): None when the query failed, so the caller can tell that from no rows. Without a database
    /// there is nothing to read, and a table that does not exist holds nothing: both are no rows.
    pub async fn rows_checked(&self, sql: &str) -> Option<Vec<Row>> {
        let Some(pool) = self.pool.as_ref() else {
            return Some(vec![]);
        };
        let r = async {
            let mut c = pool.get_conn().await?;
            query_raw(&mut c, sql).await
        }
        .await;
        match r {
            Ok(r) => Some(r),
            Err(e) => {
                eq_log::error!("[db] query failed [{sql}]: {e}");
                is_missing_table(&e).then(Vec::new)
            }
        }
    }

    /// `get_where` with the same distinction as `rows_checked`.
    pub async fn get_where_checked<T: Entity>(&self, filter: &str) -> Option<Vec<T>> {
        let Some(pool) = self.pool.as_ref() else {
            return Some(vec![]);
        };
        let r = async {
            let mut c = pool.get_conn().await?;
            self.repo::<T>().get_where(&mut c, filter).await
        }
        .await;
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                eq_log::error!("[db] {} GetWhere [{filter}] failed: {e}", T::TABLE);
                is_missing_table(&e).then(Vec::new)
            }
        }
    }

    /// QueryDatabase for a write: rows affected (0 on error)
    pub async fn exec(&self, sql: &str) -> u64 {
        let Some(mut c) = self.conn().await else {
            return 0;
        };
        match query_affected(&mut c, sql).await {
            Ok(n) => n,
            Err(e) => {
                eq_log::error!("[db] query failed [{sql}]: {e}");
                0
            }
        }
    }

    /// The statements in one transaction: false (and nothing changed) when one of them failed. A
    /// table that does not exist holds nothing and fails nothing.
    pub async fn all_or_nothing(&self, sql: &[String]) -> bool {
        let Some(mut c) = self.conn().await else {
            return false;
        };
        let mut tx = match c.start_transaction(Default::default()).await {
            Ok(tx) => tx,
            Err(e) => {
                eq_log::error!("[db] no transaction: {e}");
                return false;
            }
        };
        for s in sql {
            match tx.query_drop(s).await {
                Ok(()) => {}
                // ER_NO_SUCH_TABLE
                Err(mysql_async::Error::Server(e)) if e.code == 1146 => {}
                Err(e) => {
                    // the dropped transaction is rolled back
                    eq_log::error!("[db] query failed [{s}]: {e}");
                    return false;
                }
            }
        }
        match tx.commit().await {
            Ok(()) => true,
            Err(e) => {
                eq_log::error!("[db] commit failed: {e}");
                false
            }
        }
    }

    pub async fn insert(&self, sql: &str) -> (u64, u64) {
        let Some(mut c) = self.conn().await else {
            return (0, 0);
        };
        match query_insert(&mut c, sql).await {
            Ok(n) => n,
            Err(e) => {
                eq_log::error!("[db] query failed [{sql}]: {e}");
                (0, 0)
            }
        }
    }

    pub async fn ping(&self) -> bool {
        match self.conn().await {
            Some(mut c) => c.ping().await.is_ok(),
            None => false,
        }
    }

    /// GetWhere through the generated repository (empty on error)
    pub async fn get_where<T: Entity>(&self, filter: &str) -> Vec<T> {
        let Some(mut c) = self.conn().await else {
            return vec![];
        };
        match self.repo::<T>().get_where(&mut c, filter).await {
            Ok(v) => v,
            Err(e) => {
                eq_log::error!("[db] {} GetWhere [{filter}] failed: {e}", T::TABLE);
                vec![]
            }
        }
    }

    pub async fn delete_where<T: Entity>(&self, filter: &str) -> u64 {
        let Some(mut c) = self.conn().await else {
            return 0;
        };
        self.repo::<T>()
            .delete_where(&mut c, filter)
            .await
            .unwrap_or(0)
    }

    // ---- accounts ----

    /// GetAccountIDFromLSID: (id, name, status). The C++ pastes the loginserver name unescaped.
    /// `Database::GetAccountIDFromLSID`
    pub async fn account_from_lsid(
        &self,
        ls: &[u8],
        ls_account_id: u32,
    ) -> Option<(u32, Vec<u8>, i16)> {
        self.account_from_lsid_checked(ls, ls_account_id)
            .await
            .flatten()
    }

    /// `account_from_lsid`, None when the accounts could not be read (which is not "no account").
    pub async fn account_from_lsid_checked(
        &self,
        ls: &[u8],
        ls_account_id: u32,
    ) -> Option<Option<(u32, Vec<u8>, i16)>> {
        let l: Vec<Account> = self
            .get_where_checked(&format!(
                "`lsaccount_id` = {} AND `ls_id` = '{}'",
                ls_account_id,
                escape(&latin1_decode(ls))
            ))
            .await?;
        Some(
            l.first()
                .map(|e| (e.id as u32, crate::text::bytes(&e.name), e.status as i16)),
        )
    }

    /// Database::CheckLogin for the console: (account id, name, status); id 0 when the name or password is wrong.
    /// The password column holds plain text or its MD5 (kept).
    /// (`Database::GetAccountName` for the console login)
    pub async fn check_login(&self, name: &str, password: &str, ls: &str) -> (u32, String, i16) {
        if name.len() >= 50 || password.len() >= 50 {
            return (0, String::new(), 0);
        }
        let l: Vec<Account> = self
            .get_where(&format!(
                "`name` = '{}' AND `ls_id` = '{}' AND `password` IS NOT NULL AND LENGTH(`password`) > 0 AND (`password` = '{}' OR `password` = MD5('{}'))",
                escape(name),
                escape(ls),
                escape(password),
                escape(password)
            ))
            .await;
        let Some(e) = l.first() else {
            return (0, String::new(), 0);
        };
        let Some(status) = self.account_status(e.id as u32).await else {
            return (0, String::new(), 0);
        };
        (e.id as u32, e.name.clone(), status)
    }

    /// Database::GetAccountIDByName (alphanumeric names only)
    pub async fn account_id_by_name(&self, name: &str, ls: &str) -> u32 {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
            return 0;
        }
        let l: Vec<Account> = self
            .get_where(&format!(
                "`name` = '{}' AND `ls_id` = '{}' LIMIT 1",
                escape(name),
                escape(ls)
            ))
            .await;
        l.first().map_or(0, |e| e.id as u32)
    }

    /// Database::SetAccountStatus
    pub async fn set_account_status(&self, name: &str, status: i32) -> bool {
        let Some(mut c) = self.conn().await else {
            return false;
        };
        let r = self.repo::<Account>();
        let Ok(l) = r
            .get_where(&mut c, &format!("`name` = '{}'", escape(name)))
            .await
        else {
            return false;
        };
        let Some(mut e) = l.into_iter().next() else {
            return false;
        };
        e.status = status;
        r.update_one(&mut c, &e).await.is_ok()
    }

    /// `SELECT MD5(s)` (the console's md5 command hashes in the database; there is no MD5 in the build)
    pub async fn md5(&self, s: &str) -> String {
        let rows = self.rows(&format!("SELECT MD5('{}')", escape(s))).await;
        rows.into_iter()
            .next()
            .and_then(|r| r.get_opt::<String, _>(0).and_then(|v| v.ok()))
            .unwrap_or_default()
    }

    /// Database::GetAccountStatus: an expired suspension is cleared first. None when the account
    /// could not be read: 0 would let a banned or suspended account in.
    pub async fn account_status(&self, account_id: u32) -> Option<i16> {
        // (no database at all, or no `account` table: there is nothing to read)
        if self.pool.is_none() {
            return Some(0);
        }
        let mut c = self.conn().await?;
        let r = self.repo::<Account>();
        let mut e = match r.find_one(&mut c, account_id as i32).await {
            Ok(e) => e,
            Err(e) => {
                eq_log::error!("[db] account [{account_id}] could not be read: {e}");
                return is_missing_table(&e).then_some(0);
            }
        };
        if e.suspendeduntil > 0 && e.suspendeduntil < eq_db_repos::now() {
            e.status = 0;
            e.suspendeduntil = 0;
            e.suspend_reason = String::new();
            let _ = r.update_one(&mut c, &e).await;
        }
        Some(e.status as i16)
    }

    /// Database::CreateAccount (no password): the new id, 0 on failure.
    pub async fn create_account(&self, name: &[u8], status: i16, ls: &[u8], ls_id: u32) -> u32 {
        let Some(mut c) = self.conn().await else {
            return 0;
        };
        let e = Account {
            name: latin1_decode(name),
            status: status as i32,
            ls_id: latin1_decode(ls),
            lsaccount_id: ls_id,
            time_creation: eq_db_repos::now() as u32,
            ..Default::default()
        };
        eq_log::info!(
            "[db] Account attempting to be created loginserver [{}] name [{}] status [{}]",
            lossy(ls),
            lossy(name),
            status
        );
        match self.repo::<Account>().insert_one(&mut c, e).await {
            Ok(e) => e.id as u32,
            Err(e) => {
                eq_log::error!("[db] account insert failed: {e}");
                0
            }
        }
    }

    // ---- boot ----

    /// LoadVariables: varname (lower-cased) -> value
    pub async fn variables(&self) -> Vec<(String, String)> {
        self.rows(&format!(
            "SELECT varname, value FROM {} WHERE UNIX_TIMESTAMP(`ts`) >= 0",
            self.t("variables")
        ))
        .await
        .iter()
        .map(|r| {
            let c = Cells(r);
            (c.string(0, "").to_ascii_lowercase(), c.string(1, ""))
        })
        .collect()
    }

    /// ZoneStore::LoadZones (ZoneRepository::All)
    pub async fn zones(&self) -> Vec<ZoneRow> {
        self.rows(&format!(
            "SELECT zoneidnumber, version, short_name, long_name, safe_x, safe_y, safe_z, safe_heading FROM {}",
            self.t("zone")
        ))
        .await
        .iter()
        .map(|r| {
            let c = Cells(r);
            ZoneRow {
                zoneidnumber: c.i32(0, 0) as u32,
                version: c.u8(1, 0),
                short_name: c.raw(2).unwrap_or_default().to_vec(),
                long_name: c.raw(3).unwrap_or_default().to_vec(),
                safe_x: c.f32(4, 0.0),
                safe_y: c.f32(5, 0.0),
                safe_z: c.f32(6, 0.0),
                safe_heading: c.f32(7, 0.0),
            }
        })
        .collect()
    }

    /// WorldDatabase::GetLauncherList
    pub async fn launcher_names(&self) -> Vec<String> {
        self.rows(&format!("SELECT name FROM {}", self.t("launcher")))
            .await
            .iter()
            .map(|r| Cells(r).string(0, ""))
            .collect()
    }

    /// EQLConfig::LoadSettings. The C++ escapes only `len & 0x3F` chars of the name (kept) and
    /// reads row[0] even when there is no row (UB; here dynamics stays 0).
    pub async fn launcher_config(&self, name: &str) -> EqlConfig {
        let cut: String = name.chars().take(name.len() & 0x3F).collect();
        let n = escape(&cut);
        let mut cfg = EqlConfig::default();
        if let Some(r) = self
            .rows(&format!(
                "SELECT dynamics FROM {} WHERE name = '{n}'",
                self.t("launcher")
            ))
            .await
            .first()
        {
            cfg.dynamics = eq_db_repos::ext::to_int(&Cells(r).string(0, ""));
        }
        for r in self
            .rows(&format!(
                "SELECT zone, port FROM {} WHERE launcher = '{n}'",
                self.t("launcher_zones")
            ))
            .await
        {
            let c = Cells(&r);
            cfg.zones.insert(
                c.string(0, ""),
                eq_db_repos::ext::to_int(&c.string(1, "")) as u16,
            );
        }
        cfg
    }

    /// Database::LoadTime: (time of day, realtime); defaults when the table is empty.
    pub async fn load_time(&self, boot_hour: i32) -> (TimeOfDay_Struct, i64) {
        let rows = self
            .rows(&format!(
                "SELECT `minute`, `hour`, `day`, `month`, `year`, `realtime` FROM `{}` LIMIT 1",
                self.t("eqtime")
            ))
            .await;
        let mut t: TimeOfDay_Struct = crate::pod::zeroed();
        let Some(r) = rows.first() else {
            eq_log::error!("[db] Loading EQ time of day failed. Using defaults");
            t.hour = 9;
            t.day = 1;
            t.month = 1;
            t.year = 3100;
            return (t, eq_db_repos::now());
        };
        let c = Cells(r);
        let u = |i| eq_db_repos::ext::to_uint(&c.string(i, ""));
        let mut hour = u(1) as u8;
        let mut real = eq_db_repos::cparse::strtoll(c.raw(5).unwrap_or_default());
        if boot_hour > 0 && boot_hour <= 24 {
            hour = boot_hour as u8;
            real = eq_db_repos::now();
        }
        t.minute = u(0) as u8;
        t.hour = hour;
        t.day = u(2) as u8;
        t.month = u(3) as u8;
        t.year = u(4);
        (t, real)
    }

    /// Database::SaveTime (int8 minute/hour/day/month, int16 year)
    pub async fn save_time(&self, minute: u8, hour: u8, day: u8, month: u8, year: u16) -> bool {
        let sql = format!(
            "UPDATE `{}` SET `minute` = {}, `hour` = {}, `day` = {}, `month` = {}, `year` = {}, `realtime` = {} LIMIT 1",
            self.t("eqtime"),
            minute as i8,
            hour as i8,
            day as i8,
            month as i8,
            year as i16,
            eq_db_repos::now()
        );
        let Some(mut c) = self.conn().await else {
            return false;
        };
        query_affected(&mut c, &sql).await.is_ok()
    }

    /// The boot-time cleanup (WorldBoot::DatabaseLoadRoutines), in its order.
    pub async fn boot_cleanup(&self, rules: &crate::rules::Rules) {
        let t = |n| self.t(n);
        eq_log::info!("[db] Purging expired data buckets");
        self.purge_deleted_data_buckets().await;
        eq_log::info!("[db] Clearing groups");
        self.exec(&format!("DELETE FROM `{}`", t("group_leaders")))
            .await;
        self.exec(&format!("DELETE FROM `{}`", t("group_id"))).await;
        eq_log::info!("[db] Clearing raids");
        self.exec(&format!("DELETE FROM `{}`", t("raid_members")))
            .await;
        self.exec(&format!("DELETE FROM `{}`", t("raid_details")))
            .await;
        self.exec(&format!("DELETE FROM `{}`", t("raid_leaders")))
            .await;
        eq_log::info!("[db] Clearing guild online status");
        self.exec(&format!(
            "UPDATE {} SET `online` = 0 WHERE `online` = 1;",
            t("guild_members")
        ))
        .await;
        eq_log::info!("[db] Clearing inventory snapshots");
        let del = (eq_db_repos::now() as u32)
            .wrapping_sub((rules.i("Character:InvSnapshotHistoryD") as u32).wrapping_mul(86400));
        self.exec(&format!(
            "DELETE FROM {} WHERE `time_index` <= {}",
            t("inventory_snapshots"),
            del
        ))
        .await;
        eq_log::info!("[db] Clearing trader table details");
        self.exec(&format!("TRUNCATE TABLE {}", t("trader"))).await;
        self.exec(&format!("TRUNCATE TABLE {}", t("buyer"))).await;
        self.exec(&format!("TRUNCATE TABLE {}", t("buyer_buy_lines")))
            .await;
        self.exec(&format!("TRUNCATE TABLE {}", t("buyer_trade_items")))
            .await;
        eq_log::info!("[db] Clearing buyer table details");
        if rules.b("Bots:Enabled") {
            self.exec("DELETE FROM bot_pet_buffs WHERE NOT EXISTS (SELECT * FROM bot_pets WHERE bot_pets.pets_index = bot_pet_buffs.pets_index)").await;
        }
    }

    pub async fn purge_deleted_data_buckets(&self) {
        self.exec(&format!(
            "DELETE FROM {} WHERE (`expires` < {} AND `expires` > 0)",
            self.t("data_buckets"),
            eq_db_repos::now()
        ))
        .await;
    }

    pub async fn clear_merchant_temp(&self) {
        self.exec(&format!("TRUNCATE {}", self.t("merchantlist_temp")))
            .await;
    }

    /// SharedDatabase::DeleteStalePlayerCorpses
    pub async fn delete_stale_player_corpses(&self, rules: &crate::rules::Rules) -> u64 {
        let decay = rules.i("Character:CorpseDecayTime") / 1000;
        let t = self.t("character_corpses");
        if rules.b("Zone:EnableShadowrest") {
            self.exec(&format!(
                "UPDATE `{t}` SET `is_buried` = 1 WHERE `is_buried` = 0 AND (UNIX_TIMESTAMP() - UNIX_TIMESTAMP(time_of_death)) > {decay} AND time_of_death != 0"
            ))
            .await
        } else {
            self.exec(&format!(
                "DELETE FROM {t} WHERE (UNIX_TIMESTAMP() - UNIX_TIMESTAMP(time_of_death)) > {decay} AND time_of_death != 0"
            ))
            .await
        }
    }

    /// ZoneStateSpawnsRepository::PurgeInvalidZoneStates and PurgeOldZoneStates (world boot)
    pub async fn purge_zone_states(&self, days: u32) {
        let Some(mut c) = self.conn().await else {
            return;
        };
        let r = self.repo::<eq_db_repos::tables::zone_state_spawns::ZoneStateSpawns>();
        if let Err(e) = r.purge_invalid_zone_states(&mut c).await {
            eq_log::error!("[db] PurgeInvalidZoneStates failed: {e}");
        }
        if let Err(e) = r.purge_old_zone_states(&mut c, days).await {
            eq_log::error!("[db] PurgeOldZoneStates failed: {e}");
        }
    }

    /// Database::PurgeExpiredInstances (one transaction, like the C++)
    pub async fn purge_expired_instances(&self, rules: &crate::rules::Rules) {
        let ids: Vec<String> = self
            .rows(&format!(
                "SELECT id FROM {} WHERE expire_at <= (UNIX_TIMESTAMP() - {}) and expire_at != 0 AND never_expires = 0",
                self.t("instance_list"),
                rules.i("Instances:ExpireOffsetTimeSeconds")
            ))
            .await
            .iter()
            .map(|r| Cells(r).i32(0, 0).to_string())
            .collect();
        if ids.is_empty() {
            return;
        }
        let ids = ids.join(",");
        let t = |n| self.t(n);
        let mut sql = vec![
            format!("DELETE FROM {} WHERE id IN ({ids})", t("instance_list")),
            format!(
                "DELETE FROM {} WHERE id IN ({ids})",
                t("instance_list_player")
            ),
            format!(
                "DELETE FROM {} WHERE instance_id IN ({ids})",
                t("respawn_times")
            ),
            format!(
                "DELETE FROM {} WHERE instance_id IN ({ids})",
                t("spawn_condition_values")
            ),
            format!(
                "UPDATE `{}` SET is_buried = 1, instance_id = 0 WHERE instance_id IN ({ids})",
                t("character_corpses")
            ),
            format!(
                "DELETE {m} FROM {m} INNER JOIN {z} ON {m}.dynamic_zone_id = {z}.id WHERE {z}.instance_id IN ({ids})",
                m = t("dynamic_zone_members"),
                z = t("dynamic_zones")
            ),
            format!(
                "DELETE FROM {} WHERE instance_id IN ({ids})",
                t("dynamic_zones")
            ),
            format!(
                "DELETE FROM {} WHERE instance_id IN ({ids})",
                t("spawn2_disabled")
            ),
            format!(
                "DELETE FROM {} WHERE instance_id != 0 and instance_id IN ({ids})",
                t("data_buckets")
            ),
        ];
        if rules.b("Zone:StateSavingOnShutdown") {
            sql.push(format!(
                "DELETE FROM {} WHERE `instance_id` IN ({ids})",
                t("zone_state_spawns")
            ));
        }
        // Guard: all or nothing. An instance purged without its corpses moved takes them with it; what
        // is left whole is purged by the next pass
        if self.all_or_nothing(&sql).await {
            eq_log::info!("[db] Purged expired instances");
        }
    }

    /// Database::CleanupInstanceCorpses
    pub async fn cleanup_instance_corpses(&self) {
        let ids: Vec<String> = self
            .rows(&format!(
                "SELECT id FROM {} WHERE never_expires = 0",
                self.t("instance_list")
            ))
            .await
            .iter()
            .map(|r| Cells(r).i32(0, 0).to_string())
            .collect();
        if ids.is_empty() {
            return;
        }
        self.exec(&format!(
            "UPDATE `{}` SET is_buried = 1, instance_id = 0 WHERE instance_id IN ({})",
            self.t("character_corpses"),
            ids.join(",")
        ))
        .await;
    }

    /// The hourly purge (main loop PurgeInstanceTimer, 450 s)
    pub async fn purge_timers(&self) {
        self.exec(&format!(
            "DELETE FROM {} WHERE expire_time <= NOW()",
            self.t("character_expedition_lockouts")
        ))
        .await;
        self.exec(&format!(
            "DELETE FROM {} WHERE expire_time <= NOW()",
            self.t("character_task_timers")
        ))
        .await;
    }

    /// Database::PurgeCharacterParcels (the PARCEL_DELETE player events it queues are not written:
    /// world's PlayerEventLogs is not ported)
    pub async fn purge_character_parcels(&self, rules: &crate::rules::Rules) {
        let n = self
            .exec(&format!(
                "DELETE FROM {} WHERE sent_date < (NOW() - INTERVAL {} DAY)",
                self.t("character_parcels"),
                rules.i("Parcel:ParcelPruneDelay")
            ))
            .await;
        eq_log::info!("[db] Purged [{n}] parcels");
    }

    /// ZoneServer::CheckToClearTraderAndBuyerTables (a Bazaar zone went away)
    pub async fn clear_bazaar_zone(&self, zone_id: u32, instance: u32) {
        self.exec(&format!(
            "DELETE FROM {} WHERE `char_zone_id` = {} AND `char_zone_instance_id` = {}",
            self.t("trader"),
            zone_id,
            instance
        ))
        .await;
        // BuyerRepository::DeleteBuyers
        let buyers: Vec<String> = self
            .rows(&format!(
                "SELECT id FROM {} WHERE `char_zone_id` = {} AND `char_zone_instance_id` = {}",
                self.t("buyer"),
                zone_id,
                instance
            ))
            .await
            .iter()
            .map(|r| Cells(r).u64(0, 0).to_string())
            .collect();
        if buyers.is_empty() {
            return;
        }
        let lines: Vec<String> = self
            .rows(&format!(
                "SELECT id FROM {} WHERE `buyer_id` IN({})",
                self.t("buyer_buy_lines"),
                buyers.join(", ")
            ))
            .await
            .iter()
            .map(|r| Cells(r).u64(0, 0).to_string())
            .collect();
        self.exec(&format!(
            "DELETE FROM {} WHERE `id` IN({});",
            self.t("buyer"),
            buyers.join(", ")
        ))
        .await;
        if lines.is_empty() {
            return;
        }
        self.exec(&format!(
            "DELETE FROM {} WHERE `id` IN({})",
            self.t("buyer_buy_lines"),
            lines.join(", ")
        ))
        .await;
        self.exec(&format!(
            "DELETE FROM {} WHERE `buyer_buy_lines_id` IN({})",
            self.t("buyer_trade_items"),
            lines.join(", ")
        ))
        .await;
    }
}

/// The query failed because its table does not exist (MySQL's ER_NO_SUCH_TABLE).
pub fn is_missing_table(e: &mysql_async::Error) -> bool {
    matches!(e, mysql_async::Error::Server(s) if s.code == 1146)
}

#[cfg(test)]
mod content_tests {
    use super::*;

    /// WorldBoot::LoadDatabaseConnections: a content database on the same server routes the
    /// content tables; on another host it is refused and nothing changes; without one, nothing
    /// changes.
    #[test]
    fn world_content_tables_follow_the_content_database() {
        let parse = |content: &str| {
            crate::config::Config::parse(&format!(
                r#"{{"server": {{"database": {{"host": "db", "username": "eq", "db": "peq"}}, "content_database": {content}}}}}"#
            ))
            .unwrap()
        };
        assert_eq!(Db::offline().t("items"), "items");
        let same = parse(r#"{"host": "db", "username": "eq", "db": "content"}"#);
        let db = Db::offline().with_content(&same).ok().unwrap();
        assert_eq!(db.t("items"), "`content`.`items`");
        assert_eq!(db.t("account"), "account");
        let other = parse(r#"{"host": "far", "username": "eq", "db": "content"}"#);
        let Err((db, _)) = Db::offline().with_content(&other) else {
            panic!("another host is refused")
        };
        assert_eq!(db.t("items"), "items");
    }
}

#[cfg(test)]
mod account_read_tests {
    use mysql_async::prelude::Queryable;

    /// A banned account whose row cannot be read is not reported as status 0.
    #[tokio::test]
    async fn an_account_that_cannot_be_read_has_no_status() {
        let Some(dir) = std::env::var("EQEMU_SERVER_DIR").ok() else {
            return;
        };
        let opts =
            eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json")).unwrap();
        let pool = mysql_async::Pool::new(opts);
        let Ok(mut c) = pool.get_conn().await else {
            eq_db_repos::conn::database_unreachable("the account read test");
        };
        let p = format!("zz_rustworld_acct{}_", std::process::id());
        for q in [
            format!("DROP TABLE IF EXISTS {p}account"),
            format!("CREATE TABLE {p}account LIKE account"),
            format!(
                "INSERT INTO {p}account (id, name, status, ls_id, lsaccount_id) VALUES (7, 'zz', -2, 'eqemu', 70)"
            ),
        ] {
            c.query_drop(q).await.unwrap();
        }
        let db = super::Db::with_scratch_prefix(pool.clone(), &p);
        let before = db.account_status(7).await;
        c.query_drop(format!("ALTER TABLE {p}account DROP COLUMN suspendeduntil"))
            .await
            .unwrap();
        let after = db.account_status(7).await;
        c.query_drop(format!(
            "ALTER TABLE {p}account RENAME COLUMN ls_id TO gone"
        ))
        .await
        .unwrap();
        let by_lsid = db.account_from_lsid_checked(b"eqemu", 70).await;
        c.query_drop(format!("DROP TABLE {p}account"))
            .await
            .unwrap();
        assert_eq!(before, Some(-2));
        assert_eq!(after, None);
        assert!(by_lsid.is_none());
    }
}

#[cfg(test)]
mod purge_tests {
    use mysql_async::prelude::Queryable;

    /// An instance whose corpses cannot be moved out is not purged.
    #[test]
    fn a_purge_that_fails_part_way_purges_nothing() {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            return;
        };
        crate::run_big_stack(async move {
            let opts =
                eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
                    .unwrap();
            let pool = mysql_async::Pool::new(opts);
            let Ok(mut c) = pool.get_conn().await else {
                eq_db_repos::conn::database_unreachable("the instance purge test");
            };
            let p = format!("zz_rustworld_purge{}_", std::process::id());
            for t in ["instance_list", "character_corpses"] {
                c.query_drop(format!("DROP TABLE IF EXISTS {p}{t}"))
                    .await
                    .unwrap();
                c.query_drop(format!("CREATE TABLE {p}{t} LIKE {t}"))
                    .await
                    .unwrap();
            }
            c.query_drop(format!(
                "INSERT INTO {p}instance_list (id, zone, version, start_time, duration, expire_at, never_expires) VALUES (700, 2, 0, 1, 1, 1, 0)"
            ))
            .await
            .unwrap();
            c.query_drop(format!(
                "ALTER TABLE {p}character_corpses RENAME COLUMN is_buried TO gone"
            ))
            .await
            .unwrap();
            let db = super::Db::with_scratch_prefix(pool.clone(), &p);
            db.purge_expired_instances(&crate::rules::Rules::default())
                .await;
            let left: Option<i64> = c
                .query_first(format!("SELECT COUNT(*) FROM {p}instance_list"))
                .await
                .unwrap();
            for t in ["instance_list", "character_corpses"] {
                c.query_drop(format!("DROP TABLE {p}{t}")).await.unwrap();
            }
            assert_eq!(left, Some(1));
        });
    }
}
