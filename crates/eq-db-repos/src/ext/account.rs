//! account_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected, query_raw};
use crate::tables::account::Account;
use crate::{Cells, Repo, escape};

impl Repo<Account> {
    pub fn account_status_sql(&self, account_id: u32) -> String {
        format!(
            "SELECT `status`, TIMESTAMPDIFF(SECOND, {sql_now}, `suspendeduntil`) FROM `{}` WHERE `{}` = {}",
            self.table_name(),
            self.primary_key(),
            account_id,
            sql_now = eq_clock::sql_now()
        )
    }

    /// GetAccountStatus: the status, -1 while suspended, 0 when there is no such account.
    pub async fn get_account_status(&self, db: &mut impl Queryable, account_id: u32) -> R<i16> {
        let rows = query_raw(db, &self.account_status_sql(account_id)).await?;
        let Some(r) = rows.first() else { return Ok(0) };
        let status = super::to_int(&super::cell(r, 0)) as i16;
        let date_diff = Cells(r)
            .raw(1)
            .map_or(0, |_| super::to_int(&super::cell(r, 1)));
        Ok(if date_diff > 0 { -1 } else { status })
    }

    /// UpdatePassword (the C++ does not escape the password; this does)
    pub async fn update_password(
        &self,
        db: &mut impl Queryable,
        account_id: u32,
        password: &str,
    ) -> R<u64> {
        let sql = format!(
            "UPDATE `{}` SET `password` = MD5('{}') WHERE `{}` = {}",
            self.table_name(),
            escape(password),
            self.primary_key(),
            account_id
        );
        query_affected(db, &sql).await
    }

    pub async fn get_auto_login_character_name_by_account_id(
        &self,
        db: &mut impl Queryable,
        account_id: u32,
    ) -> R<String> {
        Ok(self
            .find_one(db, account_id as i32)
            .await?
            .auto_login_charname)
    }

    pub async fn set_auto_login_character_name_by_account_id(
        &self,
        db: &mut impl Queryable,
        account_id: u32,
        character_name: &str,
    ) -> R<bool> {
        let mut e = self.find_one(db, account_id as i32).await?;
        if e.id == 0 {
            return Ok(false);
        }
        e.auto_login_charname = character_name.into();
        Ok(self.update_one(db, &e).await? > 0)
    }
}
