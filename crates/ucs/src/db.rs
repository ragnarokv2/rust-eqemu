//! UCSDatabase (ucs/database.cpp) plus the rule loading ucs.cpp does at startup.
//! Values are bound as parameters where the C++ formats (sometimes unescaped) text into the SQL;
//! the rows read and written are the same.

use crate::rules::Rules;
use crate::text::*;
use mysql_async::prelude::*;
use mysql_async::{Params, Pool, Row, Value};

#[derive(Clone)]
pub struct Db {
    pool: Option<Pool>,
    /// Table name prefix. Always "" in the binary; tests point it at zz_rustucs_* scratch copies.
    p: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CharEntry {
    pub id: i32,
    pub name: B,
    pub level: i32,
}

pub struct AccountStatus {
    pub status: i32,
    pub hide_me: bool,
    pub karma: u32,
    pub revoked: bool,
}

/// A column as the text the C++ row[] would hold (NULL reads as empty).
fn txt(r: &Row, i: usize) -> B {
    match r.as_ref(i) {
        Some(Value::Bytes(b)) => std::str::from_utf8(b)
            .map(from_latin1)
            .unwrap_or_else(|_| b.clone()),
        Some(Value::Int(v)) => v.to_string().into_bytes(),
        Some(Value::UInt(v)) => v.to_string().into_bytes(),
        Some(Value::Float(v)) => v.to_string().into_bytes(),
        Some(Value::Double(v)) => v.to_string().into_bytes(),
        _ => B::new(),
    }
}

fn int(r: &Row, i: usize) -> i32 {
    to_int(&txt(r, i))
}

fn s(b: &[u8]) -> Value {
    Value::from(latin1(b))
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Db {
    pub fn connect(host: &str, port: u16, user: &str, pass: &str, db: &str) -> Db {
        let o = mysql_async::OptsBuilder::default()
            .ip_or_hostname(host)
            .tcp_port(port)
            .user(Some(user))
            .pass(Some(pass))
            .db_name(Some(db));
        Db {
            pool: Some(Pool::new(o)),
            // test harnesses (eq-bot) point the binary at scratch copies, as with RUST_LOGIN_TABLE_PREFIX
            p: std::env::var("RUST_UCS_TABLE_PREFIX")
                .ok()
                .filter(|p| p.starts_with("zz_"))
                .unwrap_or_default(),
        }
    }

    /// No database: reads find nothing, writes do nothing (unit tests of the channel logic).
    #[cfg(test)]
    pub fn none() -> Db {
        Db {
            pool: None,
            p: String::new(),
        }
    }

    #[cfg(test)]
    pub fn scratch(pool: Pool) -> Db {
        Db {
            pool: Some(pool),
            p: format!("zz_rustucs_{}_", std::process::id()),
        }
    }

    fn t(&self, table: &str) -> String {
        format!("`{}{}`", self.p, table)
    }

    async fn rows(&self, sql: String, params: Params) -> Option<Vec<Row>> {
        let mut c = self
            .pool
            .as_ref()?
            .get_conn()
            .await
            .map_err(|e| eq_log::info!("[db] {e}"))
            .ok()?;
        c.exec(sql.as_str(), params)
            .await
            .map_err(|e| eq_log::error!("[db] query failed [{sql}]: {e}"))
            .ok()
    }

    /// Returns (rows affected, last insert id).
    async fn exec(&self, sql: String, params: Params) -> Option<(u64, u64)> {
        let mut c = self
            .pool
            .as_ref()?
            .get_conn()
            .await
            .map_err(|e| eq_log::info!("[db] {e}"))
            .ok()?;
        c.exec_drop(sql.as_str(), params)
            .await
            .map_err(|e| eq_log::error!("[db] query failed [{sql}]: {e}"))
            .ok()?;
        Some((c.affected_rows(), c.last_insert_id().unwrap_or(0)))
    }

    /// A pooled connection for the log system (settings load and reload).
    pub async fn conn(&self) -> Option<mysql_async::Conn> {
        self.pool.as_ref()?.get_conn().await.ok()
    }

    pub async fn ping(&self) -> bool {
        self.rows("SELECT 1".into(), Params::Empty).await.is_some()
    }

    pub async fn get_variable(&self, name: &str) -> Option<String> {
        let r = self
            .rows(
                "SELECT `value` FROM `variables` WHERE `varname` = ?".into(),
                (name,).into(),
            )
            .await?;
        (r.len() == 1).then(|| latin1(&txt(&r[0], 0)))
    }

    async fn rule_set_id(&self, name: &str) -> Option<i32> {
        let r = self
            .rows(
                "SELECT `ruleset_id` FROM `rule_sets` WHERE `name` = ? LIMIT 1".into(),
                (name,).into(),
            )
            .await?;
        r.first().map(|r| int(r, 0))
    }

    async fn apply_rule_set(&self, rules: &mut Rules, id: i32) -> bool {
        let Some(r) = self
            .rows(
                "SELECT `rule_name`, `rule_value` FROM `rule_values` WHERE ruleset_id = ?".into(),
                (id,).into(),
            )
            .await
        else {
            return false;
        };
        for row in &r {
            rules.set(&latin1(&txt(row, 0)), &latin1(&txt(row, 1)));
        }
        !r.is_empty()
    }

    /// RuleManager::LoadRules: the default set first, then the named one on top.
    pub async fn load_rules(&self, rules: &mut Rules, set: &str) -> bool {
        let Some(id) = self.rule_set_id(set).await else {
            return false;
        };
        if set != "default" {
            let Some(def) = self.rule_set_id("default").await else {
                return false;
            };
            if !self.apply_rule_set(rules, def).await {
                return false;
            }
        }
        let ok = self.apply_rule_set(rules, id).await;
        if ok {
            eq_log::info!("[rules] loaded rule set [{set}] id [{id}]");
        }
        ok
    }

    pub async fn get_account_status(&self, account_id: i32) -> Option<AccountStatus> {
        let sql = format!(
            "SELECT `status`, `hideme`, `karma`, `revoked` FROM {} WHERE `id` = ? LIMIT 1",
            self.t("account")
        );
        let r = self.rows(sql, (account_id,).into()).await?;
        if r.len() != 1 {
            eq_log::error!("[db] Error in GetAccountStatus");
            return None;
        }
        Some(AccountStatus {
            status: int(&r[0], 0),
            hide_me: int(&r[0], 1) != 0,
            karma: int(&r[0], 2) as u32,
            revoked: int(&r[0], 3) == 1,
        })
    }

    /// FindAccount: (account id or -1, the characters it found; the logged-in one first).
    pub async fn find_account(&self, name: &[u8]) -> (i32, Vec<CharEntry>) {
        eq_log::info!("[db] FindAccount for character [{}]", latin1(name));
        let sql = format!(
            "SELECT `id`, `account_id`, `level` FROM {} WHERE `name` = ? LIMIT 1",
            self.t("character_data")
        );
        let Some(r) = self.rows(sql, (s(name),).into()).await else {
            return (-1, vec![]);
        };
        if r.len() != 1 {
            return (-1, vec![]);
        }
        let mut chars = vec![CharEntry {
            id: int(&r[0], 0),
            name: name.to_vec(),
            level: int(&r[0], 2),
        }];
        let account = int(&r[0], 1);
        eq_log::info!("[db] Account ID for [{}] is [{account}]", latin1(name));
        let sql = format!(
            "SELECT `id`, `name`, `level` FROM {} WHERE `account_id` = ? AND `name` != ? AND deleted_at is NULL",
            self.t("character_data")
        );
        if let Some(r) = self.rows(sql, (account, s(name)).into()).await {
            chars.extend(r.iter().map(|r| CharEntry {
                id: int(r, 0),
                name: txt(r, 1),
                level: int(r, 2),
            }));
        }
        (account, chars)
    }

    /// VerifyMailKey. `ip` is the address as the C++ int (inet_addr, network byte order).
    pub async fn verify_mail_key(&self, name: &[u8], ip: u32, key: &[u8], ip_check: bool) -> bool {
        let sql = format!(
            "SELECT `mailkey` FROM {} WHERE `name`=? LIMIT 1",
            self.t("character_data")
        );
        let Some(r) = self.rows(sql, (s(name),).into()).await else {
            return false;
        };
        let Some(row) = r.first() else {
            eq_log::info!("[db] No mailkeys found for [{}].", latin1(name));
            return false;
        };
        let combined = if ip_check {
            cat(&[format!("{ip:08X}").as_bytes(), key])
        } else {
            key.to_vec()
        };
        let db_key = txt(row, 0);
        eq_log::info!(
            "[db] DB key is [[{}]], Client key is [[{}]]",
            latin1(&db_key),
            latin1(&combined)
        );
        db_key == combined
    }

    pub async fn find_character(&self, name: &[u8]) -> i32 {
        let sql = format!(
            "SELECT `id` FROM {} WHERE `name`=? LIMIT 1",
            self.t("character_data")
        );
        let Some(r) = self.rows(sql, (s(&remove_apostrophes(name)),).into()).await else {
            return -1;
        };
        if r.len() != 1 {
            eq_log::error!(
                "[db] Bad result from FindCharacter query for character [{}]",
                latin1(name)
            );
            return -1;
        }
        int(&r[0], 0)
    }

    /// (name, owner, password, minstatus) rows of chatchannels.
    pub async fn chat_channels(&self) -> Option<Vec<(B, B, B, i32)>> {
        let sql = format!(
            "SELECT `name`, `owner`, `password`, `minstatus` FROM {}",
            self.t("chatchannels")
        );
        let r = self.rows(sql, Params::Empty).await?;
        Some(
            r.iter()
                .map(|r| (txt(r, 0), txt(r, 1), txt(r, 2), int(r, 3)))
                .collect(),
        )
    }

    pub async fn names(&self, table: &str) -> Vec<B> {
        let sql = format!("SELECT `name` FROM {} ORDER BY `id`", self.t(table));
        self.rows(sql, Params::Empty)
            .await
            .unwrap_or_default()
            .iter()
            .map(|r| txt(r, 0))
            .collect()
    }

    /// SaveChatChannel minus the block-list check, which the caller does (it needs the in-memory list).
    pub async fn save_chat_channel(
        &self,
        name: &[u8],
        owner: &[u8],
        password: &[u8],
        min_status: u16,
    ) {
        let sql = format!(
            "SELECT `id` FROM {} WHERE `name` = ? LIMIT 1",
            self.t("chatchannels")
        );
        let Some(r) = self.rows(sql, (s(name),).into()).await else {
            return;
        };
        if let Some(row) = r.first() {
            let sql = format!(
                "UPDATE {} SET `name` = ?, `owner` = ?, `password` = ?, `minstatus` = ? WHERE `id` = ?",
                self.t("chatchannels")
            );
            self.exec(
                sql,
                (s(name), s(owner), s(password), min_status, int(row, 0)).into(),
            )
            .await;
        } else {
            let sql = format!(
                "INSERT INTO {} (`name`, `owner`, `password`, `minstatus`) VALUES (?, ?, ?, ?)",
                self.t("chatchannels")
            );
            self.exec(sql, (s(name), s(owner), s(password), min_status).into())
                .await;
        }
    }

    pub async fn delete_chat_channel(&self, name: &[u8]) {
        let sql = format!("DELETE FROM {} WHERE `name` = ?", self.t("chatchannels"));
        self.exec(sql, (s(name),).into()).await;
        eq_log::info!(
            "[db] Deleting channel [{}] from the database.",
            latin1(name)
        );
    }

    pub async fn current_player_channels(&self, owner: &[u8]) -> Vec<B> {
        let sql = format!(
            "SELECT `name` FROM {} WHERE `owner` = ?",
            self.t("chatchannels")
        );
        self.rows(sql, (s(owner),).into())
            .await
            .unwrap_or_default()
            .iter()
            .map(|r| txt(r, 0))
            .collect()
    }

    pub async fn current_player_channel_count(&self, owner: &[u8]) -> i32 {
        let sql = format!(
            "SELECT COUNT(*) FROM {} WHERE `owner` = ?",
            self.t("chatchannels")
        );
        self.rows(sql, (s(owner),).into())
            .await
            .and_then(|r| r.first().map(|r| int(r, 0)))
            .unwrap_or(0)
    }

    pub async fn set_channel_password(&self, name: &[u8], password: &[u8]) {
        let sql = format!(
            "UPDATE {} SET `password` = ? WHERE `name` = ?",
            self.t("chatchannels")
        );
        self.exec(sql, (s(password), s(name)).into()).await;
    }

    pub async fn set_channel_owner(&self, name: &[u8], owner: &[u8]) {
        let sql = format!(
            "UPDATE {} SET `owner` = ? WHERE `name` = ?",
            self.t("chatchannels")
        );
        self.exec(sql, (s(owner), s(name)).into()).await;
    }

    /// (msgid, timestamp, from, subject, status) for SendHeaders; None when the query failed.
    pub async fn mail_headers(&self, char_id: i32) -> Option<Vec<[B; 5]>> {
        let sql = format!(
            "SELECT `msgid`,`timestamp`, `from`, `subject`, `status` FROM {} WHERE `charid`=?",
            self.t("mail")
        );
        let r = self.rows(sql, (char_id,).into()).await?;
        Some(
            r.iter()
                .map(|r| [txt(r, 0), txt(r, 1), txt(r, 2), txt(r, 3), txt(r, 4)])
                .collect(),
        )
    }

    /// (msgid, body, to) for SendBody.
    pub async fn mail_body(&self, char_id: i32, msg_id: i32) -> Option<[B; 3]> {
        let sql = format!(
            "SELECT `msgid`, `body`, `to` FROM {} WHERE `charid`=? AND `msgid`=?",
            self.t("mail")
        );
        let r = self.rows(sql, (char_id, msg_id).into()).await?;
        (r.len() == 1).then(|| [txt(&r[0], 0), txt(&r[0], 1), txt(&r[0], 2)])
    }

    /// The INSERT of SendMail. Returns the new msgid.
    pub async fn insert_mail(
        &self,
        char_id: i32,
        from: &[u8],
        subject: &[u8],
        body: &[u8],
        to: &[u8],
    ) -> Option<u64> {
        let sql = format!(
            "INSERT INTO {} (`charid`, `timestamp`, `from`, `subject`, `body`, `to`, `status`) VALUES (?, ?, ?, ?, ?, ?, 1)",
            self.t("mail")
        );
        let now = unix_now();
        self.exec(
            sql,
            (char_id, now, s(from), s(subject), s(body), s(to)).into(),
        )
        .await
        .map(|r| r.1)
    }

    /// SetMessageStatus for a list of messages. Fixed vs C++ (by msgid alone): only the mail of
    /// `owners`, the characters of the account that asks, is changed.
    pub async fn set_message_status(&self, msg_ids: &[i32], status: i32, owners: &[i32]) {
        if msg_ids.is_empty() || owners.is_empty() {
            return;
        }
        // integers only, so written into the text: a long list would pass the parameter limit
        let list = |v: &[i32]| v.iter().map(i32::to_string).collect::<Vec<_>>().join(",");
        let ids = list(msg_ids);
        eq_log::info!("[db] SetMessageStatus [{ids}] [{status}]");
        let owned = format!(
            "WHERE `msgid` IN ({ids}) AND `charid` IN ({})",
            list(owners)
        );
        if status == 0 {
            let sql = format!("DELETE FROM {} {owned}", self.t("mail"));
            self.exec(sql, Params::Empty).await;
            return;
        }
        let sql = format!("UPDATE {} SET `status` = ? {owned}", self.t("mail"));
        self.exec(sql, (status,).into()).await;
    }

    pub async fn expire_mail(&self, rules: &Rules) {
        eq_log::info!("[db] Expiring mail");
        let Some(r) = self
            .rows(
                format!("SELECT COUNT(*) FROM {}", self.t("mail")),
                Params::Empty,
            )
            .await
        else {
            return;
        };
        eq_log::info!(
            "[db] There are [{}] messages in the database",
            r.first().map(|r| int(r, 0)).unwrap_or(0)
        );
        let now = unix_now();
        for (status, secs, what) in [
            (4, rules.mail_expire_trash, "trash"),
            (3, rules.mail_expire_read, "read"),
            (1, rules.mail_expire_unread, "unread"),
        ] {
            if secs >= 0 {
                let sql = format!(
                    "DELETE FROM {} WHERE `status`=? AND `timestamp` < ?",
                    self.t("mail")
                );
                // C++ formats time(nullptr) - rule with %i
                if let Some((n, _)) = self.exec(sql, (status, now - secs as i64).into()).await {
                    eq_log::info!("[db] Expired [{n}] {what} messages");
                }
            }
        }
    }

    pub async fn add_friend_or_ignore(&self, char_id: i32, kind: i32, name: &[u8]) {
        let sql = format!(
            "INSERT INTO {} (`charid`, `type`, `name`) VALUES(?, ?, ?)",
            self.t("friends")
        );
        if self
            .exec(sql, (char_id, kind, s(&capitalise(name))).into())
            .await
            .is_some()
        {
            eq_log::info!(
                "[db] Wrote Friend/Ignore entry for charid [{char_id}], type [{kind}], name [{}] to database",
                latin1(name)
            );
        }
    }

    pub async fn remove_friend_or_ignore(&self, char_id: i32, kind: i32, name: &[u8]) {
        let sql = format!(
            "DELETE FROM {} WHERE `charid` = ? AND `type` = ? AND `name` = ?",
            self.t("friends")
        );
        if self
            .exec(sql, (char_id, kind, s(&capitalise(name))).into())
            .await
            .is_some()
        {
            eq_log::info!(
                "[db] Removed Friend/Ignore entry for charid [{char_id}], type [{kind}], name [{}] from database",
                latin1(name)
            );
        }
    }

    /// (friends, ignorees)
    pub async fn friends_and_ignore(&self, char_id: i32) -> (Vec<B>, Vec<B>) {
        let sql = format!(
            "select `type`, `name` FROM {} WHERE `charid`=?",
            self.t("friends")
        );
        let (mut f, mut i) = (vec![], vec![]);
        for r in self.rows(sql, (char_id,).into()).await.unwrap_or_default() {
            if int(&r, 0) == 0 {
                i.push(txt(&r, 1))
            } else {
                f.push(txt(&r, 1))
            }
        }
        (f, i)
    }
}
