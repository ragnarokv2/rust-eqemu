//! The four login tables, as the C++ repositories read and write them (common/repositories/*login*).
//! Values are bound as parameters instead of Strings::Escape'd into the SQL; the stored data is the same.

use mysql_async::prelude::*;
use mysql_async::{Pool, Row};

/// Table names. Only tests can point these at scratch copies; the binary always uses the real names.
#[derive(Clone)]
pub struct Tables {
    pub accounts: String,
    pub worlds: String,
    pub admins: String,
    pub tokens: String,
}

impl Tables {
    pub fn real() -> Self {
        Tables {
            accounts: "login_accounts".into(),
            worlds: "login_world_servers".into(),
            admins: "login_server_admins".into(),
            tokens: "login_api_tokens".into(),
        }
    }
    /// The real names, or `<prefix>login_*` copies when RUST_LOGIN_TABLE_PREFIX is set to a `zz_` prefix
    /// (test harnesses that run this binary, like eq-bot's, point it at scratch tables).
    pub fn configured() -> Self {
        match std::env::var("RUST_LOGIN_TABLE_PREFIX") {
            Ok(p) if p.starts_with("zz_") => Tables {
                accounts: format!("{p}login_accounts"),
                worlds: format!("{p}login_world_servers"),
                admins: format!("{p}login_server_admins"),
                tokens: format!("{p}login_api_tokens"),
            },
            _ => Self::real(),
        }
    }
    #[cfg(test)]
    pub fn scratch() -> Self {
        Tables {
            accounts: format!("zz_rustlogin_{}_login_accounts", std::process::id()),
            worlds: format!("zz_rustlogin_{}_login_world_servers", std::process::id()),
            admins: format!("zz_rustlogin_{}_login_server_admins", std::process::id()),
            tokens: format!("zz_rustlogin_{}_login_api_tokens", std::process::id()),
        }
    }
}

#[derive(Clone)]
pub struct Db {
    pub pool: Pool,
    pub t: Tables,
}

pub type R<T> = Result<T, mysql_async::Error>;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// FROM_UNIXTIME(x > 0 ? x : null)
fn ts(x: i64) -> Option<i64> {
    (x > 0).then_some(x)
}

fn s(r: &Row, i: usize) -> String {
    r.get_opt::<Option<String>, _>(i)
        .and_then(Result::ok)
        .flatten()
        .unwrap_or_default()
}
fn n(r: &Row, i: usize) -> i64 {
    // UNIX_TIMESTAMP() and ints may arrive as ints or decimal text; anything else (NULL) reads as 0
    if let Some(Ok(Some(v))) = r.get_opt::<Option<i64>, _>(i) {
        return v;
    }
    r.get_opt::<Option<String>, _>(i)
        .and_then(Result::ok)
        .flatten()
        .and_then(|t| t.split('.').next().and_then(|x| x.parse().ok()))
        .unwrap_or(0)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Account {
    pub id: u32,
    pub account_name: String,
    pub account_password: String,
    pub account_email: String,
    pub source_loginserver: String,
    pub last_ip_address: String,
    pub last_login_date: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Account {
    /// NewEntity()
    pub fn new_entity() -> Self {
        Account {
            updated_at: now(),
            ..Default::default()
        }
    }
}

const ACCOUNT_COLS: &str = "id, account_name, account_password, account_email, source_loginserver, last_ip_address, \
     UNIX_TIMESTAMP(last_login_date), UNIX_TIMESTAMP(created_at), UNIX_TIMESTAMP(updated_at)";

fn account_row(r: &Row) -> Account {
    Account {
        id: n(r, 0) as u32,
        account_name: s(r, 1),
        account_password: s(r, 2),
        account_email: s(r, 3),
        source_loginserver: s(r, 4),
        last_ip_address: s(r, 5),
        last_login_date: n(r, 6),
        created_at: n(r, 7),
        updated_at: n(r, 8),
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct World {
    pub id: u32,
    pub long_name: String,
    pub short_name: String,
    pub tag_description: String,
    pub login_server_list_type_id: i32,
    pub last_login_date: i64,
    pub last_ip_address: String,
    pub login_server_admin_id: i32,
    pub is_server_trusted: i32,
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Admin {
    pub id: u32,
    pub account_name: String,
    pub account_password: String,
    pub first_name: String,
    pub last_name: String,
    pub email: String,
    pub registration_date: i64,
    pub registration_ip_address: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ApiToken {
    pub token: String,
    pub can_read: bool,
    pub can_write: bool,
}

impl Db {
    pub fn connect(host: &str, port: u16, user: &str, pass: &str, db: &str, t: Tables) -> Db {
        let opts = mysql_async::OptsBuilder::default()
            .ip_or_hostname(host.to_string())
            .tcp_port(port)
            .user(Some(user.to_string()))
            .pass(Some(pass.to_string()))
            .db_name(Some(db.to_string()))
            .wait_timeout(None);
        Db {
            pool: Pool::new(opts),
            t,
        }
    }

    /// LoginAccountsRepository::GetAccountFromContext. Some(account) when exactly one row matched.
    pub async fn account_from_context(
        &self,
        user: &str,
        loginserver: &str,
        email: &str,
        id: u32,
    ) -> R<Option<Account>> {
        let mut q = format!(
            "SELECT {ACCOUNT_COLS} FROM {} WHERE account_name = ? AND source_loginserver = ?",
            self.t.accounts
        );
        let mut params: Vec<mysql_async::Value> = vec![user.into(), loginserver.into()];
        if !email.is_empty() {
            q += " AND account_email = ?";
            params.push(email.into());
        }
        if id > 0 {
            q += " AND id = ?";
            params.push(id.into());
        }
        q += " LIMIT 1";
        let mut c = self.pool.get_conn().await?;
        let row: Option<Row> = c.exec_first(q, params).await?;
        // As every C++ caller: a row with id 0 is no account
        Ok(row.map(|r| account_row(&r)).filter(|a| a.id > 0))
    }

    /// LoginAccountsRepository::GetFreeID
    pub async fn free_account_id(&self, loginserver: &str) -> R<u32> {
        let mut c = self.pool.get_conn().await?;
        let q = format!(
            "SELECT IFNULL(MAX(id), 0) + 1 FROM {} WHERE source_loginserver = ?",
            self.t.accounts
        );
        let row: Option<Row> = c.exec_first(q, (loginserver,)).await?;
        Ok(row.map_or(0, |r| n(&r, 0) as u32))
    }

    /// BaseLoginAccountsRepository::InsertOne
    pub async fn insert_account(&self, a: &Account) -> R<()> {
        let mut c = self.pool.get_conn().await?;
        let q = format!(
            "INSERT INTO {} (id, account_name, account_password, account_email, source_loginserver, last_ip_address, \
             last_login_date, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, FROM_UNIXTIME(?), FROM_UNIXTIME(?), FROM_UNIXTIME(?))",
            self.t.accounts
        );
        let p: Vec<mysql_async::Value> = vec![
            a.id.into(),
            a.account_name.clone().into(),
            a.account_password.clone().into(),
            a.account_email.clone().into(),
            a.source_loginserver.clone().into(),
            a.last_ip_address.clone().into(),
            ts(a.last_login_date).into(),
            ts(a.created_at).into(),
            ts(a.updated_at).into(),
        ];
        c.exec_drop(q, p).await
    }

    /// BaseLoginAccountsRepository::UpdateOne; returns rows affected.
    pub async fn update_account(&self, a: &Account) -> R<u64> {
        let mut c = self.pool.get_conn().await?;
        let q = format!(
            "UPDATE {} SET id = ?, account_name = ?, account_password = ?, account_email = ?, source_loginserver = ?, \
             last_ip_address = ?, last_login_date = FROM_UNIXTIME(?), created_at = FROM_UNIXTIME(?), \
             updated_at = FROM_UNIXTIME(?) WHERE id = ?",
            self.t.accounts
        );
        let p: Vec<mysql_async::Value> = vec![
            a.id.into(),
            a.account_name.clone().into(),
            a.account_password.clone().into(),
            a.account_email.clone().into(),
            a.source_loginserver.clone().into(),
            a.last_ip_address.clone().into(),
            ts(a.last_login_date).into(),
            ts(a.created_at).into(),
            ts(a.updated_at).into(),
            a.id.into(),
        ];
        c.exec_drop(q, p).await?;
        Ok(c.affected_rows())
    }

    /// LoginWorldServersRepository::GetFromWorldContext
    pub async fn world_from_context(
        &self,
        long: &str,
        short: &str,
        admin_id: u32,
    ) -> R<Option<World>> {
        let mut q = format!(
            "SELECT id, long_name, short_name, tag_description, login_server_list_type_id, UNIX_TIMESTAMP(last_login_date), \
             last_ip_address, login_server_admin_id, is_server_trusted, note FROM {} WHERE short_name = ? AND long_name = ?",
            self.t.worlds
        );
        let mut p: Vec<mysql_async::Value> = vec![short.into(), long.into()];
        if admin_id > 0 {
            q += " AND login_server_admin_id = ?";
            p.push(admin_id.into());
        }
        q += " LIMIT 1";
        let mut c = self.pool.get_conn().await?;
        let row: Option<Row> = c.exec_first(q, p).await?;
        Ok(row.map(|r| World {
            id: n(&r, 0) as u32,
            long_name: s(&r, 1),
            short_name: s(&r, 2),
            tag_description: s(&r, 3),
            login_server_list_type_id: n(&r, 4) as i32,
            last_login_date: n(&r, 5),
            last_ip_address: s(&r, 6),
            login_server_admin_id: n(&r, 7) as i32,
            is_server_trusted: n(&r, 8) as i32,
            note: s(&r, 9),
        }))
    }

    fn world_values(w: &World) -> Vec<mysql_async::Value> {
        vec![
            w.long_name.clone().into(),
            w.short_name.clone().into(),
            w.tag_description.clone().into(),
            w.login_server_list_type_id.into(),
            ts(w.last_login_date).into(),
            w.last_ip_address.clone().into(),
            w.login_server_admin_id.into(),
            w.is_server_trusted.into(),
            w.note.clone().into(),
        ]
    }

    /// BaseLoginWorldServersRepository::InsertOne; returns the new id.
    pub async fn insert_world(&self, w: &World) -> R<u64> {
        let mut c = self.pool.get_conn().await?;
        let q = format!(
            "INSERT INTO {} (id, long_name, short_name, tag_description, login_server_list_type_id, last_login_date, \
             last_ip_address, login_server_admin_id, is_server_trusted, note) \
             VALUES (?, ?, ?, ?, ?, FROM_UNIXTIME(?), ?, ?, ?, ?)",
            self.t.worlds
        );
        let mut p: Vec<mysql_async::Value> = vec![w.id.into()];
        p.extend(Self::world_values(w));
        c.exec_drop(q, p).await?;
        Ok(c.last_insert_id().unwrap_or(0))
    }

    /// BaseLoginWorldServersRepository::UpdateOne
    pub async fn update_world(&self, w: &World) -> R<u64> {
        let mut c = self.pool.get_conn().await?;
        let q = format!(
            "UPDATE {} SET long_name = ?, short_name = ?, tag_description = ?, login_server_list_type_id = ?, \
             last_login_date = FROM_UNIXTIME(?), last_ip_address = ?, login_server_admin_id = ?, is_server_trusted = ?, \
             note = ? WHERE id = ?",
            self.t.worlds
        );
        let mut p = Self::world_values(w);
        p.push(w.id.into());
        c.exec_drop(q, p).await?;
        Ok(c.affected_rows())
    }

    /// LoginServerAdminsRepository::GetByName
    pub async fn admin_by_name(&self, name: &str) -> R<Option<Admin>> {
        let mut c = self.pool.get_conn().await?;
        let q = format!(
            "SELECT id, account_name, account_password, first_name, last_name, email, UNIX_TIMESTAMP(registration_date), \
             registration_ip_address FROM {} WHERE account_name = ? LIMIT 1",
            self.t.admins
        );
        let row: Option<Row> = c.exec_first(q, (name,)).await?;
        Ok(row.map(|r| Admin {
            id: n(&r, 0) as u32,
            account_name: s(&r, 1),
            account_password: s(&r, 2),
            first_name: s(&r, 3),
            last_name: s(&r, 4),
            email: s(&r, 5),
            registration_date: n(&r, 6),
            registration_ip_address: s(&r, 7),
        }))
    }

    /// BaseLoginServerAdminsRepository::UpdateOne
    pub async fn update_admin(&self, a: &Admin) -> R<u64> {
        let mut c = self.pool.get_conn().await?;
        let q = format!(
            "UPDATE {} SET account_name = ?, account_password = ?, first_name = ?, last_name = ?, email = ?, \
             registration_date = FROM_UNIXTIME(?), registration_ip_address = ? WHERE id = ?",
            self.t.admins
        );
        let p: Vec<mysql_async::Value> = vec![
            a.account_name.clone().into(),
            a.account_password.clone().into(),
            a.first_name.clone().into(),
            a.last_name.clone().into(),
            a.email.clone().into(),
            ts(a.registration_date).into(),
            a.registration_ip_address.clone().into(),
            a.id.into(),
        ];
        c.exec_drop(q, p).await?;
        Ok(c.affected_rows())
    }

    /// LoginServerAdminsRepository::InsertOne; the new id (0 when the insert failed)
    pub async fn insert_admin(&self, a: &Admin) -> R<u64> {
        let mut c = self.pool.get_conn().await?;
        let q = format!(
            "INSERT INTO {} (account_name, account_password, first_name, last_name, email, registration_date,              registration_ip_address) VALUES (?, ?, ?, ?, ?, FROM_UNIXTIME(?), ?)",
            self.t.admins
        );
        let p: Vec<mysql_async::Value> = vec![
            a.account_name.clone().into(),
            a.account_password.clone().into(),
            a.first_name.clone().into(),
            a.last_name.clone().into(),
            a.email.clone().into(),
            ts(a.registration_date).into(),
            a.registration_ip_address.clone().into(),
        ];
        c.exec_drop(q, p).await?;
        Ok(c.last_insert_id().unwrap_or(0))
    }

    /// LoginApiTokensRepository::InsertOne; the new id
    pub async fn insert_token(&self, token: &str, read: bool, write: bool) -> R<u64> {
        let mut c = self.pool.get_conn().await?;
        let q = format!(
            "INSERT INTO {} (token, can_write, can_read, created_at) VALUES (?, ?, ?, FROM_UNIXTIME(?))",
            self.t.tokens
        );
        c.exec_drop(q, (token, write, read, now())).await?;
        Ok(c.last_insert_id().unwrap_or(0))
    }

    /// The rows `web-api-token:list` prints: id, token, can_write, can_read
    pub async fn api_token_rows(&self) -> R<Vec<(u64, String, bool, bool)>> {
        let mut c = self.pool.get_conn().await?;
        let q = format!(
            "SELECT id, token, can_write, can_read FROM {} ORDER BY id ASC",
            self.t.tokens
        );
        let rows: Vec<Row> = c.query(q).await?;
        Ok(rows
            .iter()
            .map(|r| (n(r, 0) as u64, s(r, 1), n(r, 2) != 0, n(r, 3) != 0))
            .collect())
    }

    /// TokenManager::LoadApiTokens
    pub async fn api_tokens(&self) -> R<Vec<ApiToken>> {
        let mut c = self.pool.get_conn().await?;
        let q = format!(
            "SELECT token, can_read, can_write FROM {} WHERE TRUE ORDER BY id ASC",
            self.t.tokens
        );
        let rows: Vec<Row> = c.query(q).await?;
        Ok(rows
            .iter()
            .map(|r| ApiToken {
                token: s(r, 0),
                can_read: n(r, 1) != 0,
                can_write: n(r, 2) != 0,
            })
            .collect())
    }
}

#[cfg(test)]
pub mod scratch {
    //! Scratch copies of the login tables for tests: CREATE TABLE zz_rustlogin_* LIKE <real>, dropped afterwards.
    //! Tests skip (pass with a note) when the local database is not reachable.
    use super::*;
    use std::future::Future;

    fn db_config() -> Option<(String, u16, String, String, String)> {
        let dir = std::env::var("EQEMU_SERVER_DIR").ok()?;
        let j: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(format!("{dir}/login.json")).ok()?)
                .ok()?;
        let d = &j["database"];
        let g = |k: &str| d[k].as_str().unwrap_or_default().to_string();
        // the port as a number or as text, 3306 without one (as the server reads its login.json)
        let port = d["port"]
            .as_u64()
            .or_else(|| d["port"].as_str().and_then(|p| p.parse().ok()))
            .unwrap_or(3306) as u16;
        Some((g("host"), port, g("user"), g("password"), g("db")))
    }

    /// Run `body` against fresh scratch tables; they are dropped even if `body` panics.
    pub async fn with_scratch<F, Fut>(body: F)
    where
        F: FnOnce(Db) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _guard = LOCK.lock().await;
        let Some((host, port, user, pass, name)) = db_config() else {
            eprintln!("no login.json, skipping DB test");
            return;
        };
        let db = Db::connect(&host, port, &user, &pass, &name, Tables::scratch());
        let Ok(mut c) = db.pool.get_conn().await else {
            eprintln!("database not reachable, skipping DB test");
            return;
        };
        let real = Tables::real();
        let t = Tables::scratch();
        let pairs = [
            (&t.accounts, &real.accounts),
            (&t.worlds, &real.worlds),
            (&t.admins, &real.admins),
            (&t.tokens, &real.tokens),
        ];
        for (s, r) in pairs {
            c.query_drop(format!("DROP TABLE IF EXISTS {s}"))
                .await
                .expect("drop scratch");
            c.query_drop(format!("CREATE TABLE {s} LIKE {r}"))
                .await
                .expect("create scratch");
        }
        let res = tokio::spawn(body(db.clone())).await;
        for (s, _) in pairs {
            let _ = c.query_drop(format!("DROP TABLE IF EXISTS {s}")).await;
        }
        drop(c);
        let _ = db.pool.disconnect().await;
        if let Err(e) = res {
            std::panic::resume_unwind(e.into_panic());
        }
    }
}
