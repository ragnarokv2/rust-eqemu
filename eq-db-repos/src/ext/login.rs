//! login_accounts_repository.h, login_world_servers_repository.h, login_server_admins_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_raw};
use crate::tables::login_accounts::LoginAccounts;
use crate::tables::login_server_admins::LoginServerAdmins;
use crate::tables::login_world_servers::LoginWorldServers;
use crate::{Repo, escape, now};

/// loginserver/login_types.h LoginAccountContext
#[derive(Debug, Clone)]
pub struct LoginAccountContext {
    pub username: String,
    pub password: String,
    pub email: String,
    pub source_loginserver: String,
    pub login_account_id: u32,
    pub password_is_encrypted: bool,
}

impl Default for LoginAccountContext {
    fn default() -> Self {
        LoginAccountContext {
            username: String::new(),
            password: String::new(),
            email: String::new(),
            source_loginserver: "local".into(),
            login_account_id: 0,
            password_is_encrypted: false,
        }
    }
}

/// loginserver/login_types.h LoginWorldContext (only the fields the repository reads)
#[derive(Debug, Clone, Default)]
pub struct LoginWorldContext {
    pub long_name: String,
    pub short_name: String,
    pub admin_id: i64,
}

impl Repo<LoginAccounts> {
    pub fn get_free_id_sql(&self, loginserver: &str) -> String {
        format!(
            "SELECT IFNULL(MAX(id), 0) + 1 FROM {} WHERE source_loginserver = '{}'",
            self.table_name(),
            escape(loginserver)
        )
    }

    /// GetFreeID: 0 when the query fails or returns no row.
    pub async fn get_free_id(&self, db: &mut impl Queryable, loginserver: &str) -> R<u32> {
        let rows = query_raw(db, &self.get_free_id_sql(loginserver)).await?;
        Ok(if rows.len() == 1 {
            super::to_uint(&super::cell(&rows[0], 0))
        } else {
            0
        })
    }

    pub fn account_from_context_where(c: &LoginAccountContext) -> String {
        let mut w = format!(
            "account_name = '{}' AND source_loginserver = '{}'",
            escape(&c.username),
            escape(&c.source_loginserver)
        );
        if !c.email.is_empty() {
            w += &format!(" AND account_email = '{}'", escape(&c.email));
        }
        if c.login_account_id > 0 {
            w += &format!(" AND id = {}", c.login_account_id);
        }
        w + " LIMIT 1"
    }

    /// GetAccountFromContext: the single match, else NewEntity.
    pub async fn get_account_from_context(
        &self,
        db: &mut impl Queryable,
        c: &LoginAccountContext,
    ) -> R<LoginAccounts> {
        let mut l = self
            .get_where(db, &Self::account_from_context_where(c))
            .await?;
        Ok(if l.len() == 1 {
            l.remove(0)
        } else {
            self.new_entity()
        })
    }

    /// CreateAccountFromContext. `encrypt` stands in for loginserver's EncryptPasswordFromContext.
    /// As in the C++, a context with `password_is_encrypted` stores an empty password.
    pub async fn create_account_from_context(
        &self,
        db: &mut impl Queryable,
        c: &LoginAccountContext,
        encrypt: impl FnOnce(&LoginAccountContext) -> String,
    ) -> R<LoginAccounts> {
        let mut a = self.new_entity();
        if !c.password_is_encrypted {
            a.account_password = encrypt(c);
        }
        a.id = if c.login_account_id > 0 {
            c.login_account_id
        } else {
            self.get_free_id(db, &c.source_loginserver).await?
        };
        a.account_name = c.username.clone();
        a.account_email = if c.email.is_empty() {
            "local_creation".into()
        } else {
            c.email.clone()
        };
        a.source_loginserver = c.source_loginserver.clone();
        a.last_ip_address = "127.0.0.1".into();
        a.last_login_date = now();
        a.created_at = now();
        self.insert_one(db, a.clone()).await?;
        Ok(if self.get_account_from_context(db, c).await?.id > 0 {
            a
        } else {
            self.new_entity()
        })
    }

    /// UpdateAccountPassword: `a` with the new hash, or NewEntity when no row was updated.
    pub async fn update_account_password(
        &self,
        db: &mut impl Queryable,
        mut a: LoginAccounts,
        password: &str,
        encrypt: impl FnOnce(&LoginAccountContext) -> String,
    ) -> R<LoginAccounts> {
        let c = LoginAccountContext {
            username: a.account_name.clone(),
            password: password.into(),
            ..Default::default()
        };
        a.account_password = encrypt(&c);
        Ok(if self.update_one(db, &a).await? > 0 {
            a
        } else {
            self.new_entity()
        })
    }
}

impl Repo<LoginWorldServers> {
    pub fn world_context_where(c: &LoginWorldContext) -> String {
        let mut w = format!(
            "short_name = '{}' AND long_name = '{}'",
            escape(&c.short_name),
            escape(&c.long_name)
        );
        if c.admin_id > 0 {
            w += &format!(" AND login_server_admin_id = {}", c.admin_id);
        }
        w + " LIMIT 1"
    }

    /// GetFromWorldContext
    pub async fn get_from_world_context(
        &self,
        db: &mut impl Queryable,
        c: &LoginWorldContext,
    ) -> R<LoginWorldServers> {
        let mut l = self.get_where(db, &Self::world_context_where(c)).await?;
        Ok(if l.len() == 1 {
            l.remove(0)
        } else {
            self.new_entity()
        })
    }
}

impl Repo<LoginServerAdmins> {
    /// GetByName
    pub async fn get_by_name(
        &self,
        db: &mut impl Queryable,
        account_name: &str,
    ) -> R<LoginServerAdmins> {
        let mut l = self
            .get_where(
                db,
                &format!("account_name = '{}' LIMIT 1", escape(account_name)),
            )
            .await?;
        Ok(if l.len() == 1 {
            l.remove(0)
        } else {
            self.new_entity()
        })
    }
}
