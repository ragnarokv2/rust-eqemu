//! MySQL access: run the SQL text the other modules build, plus the few reads QueryServ does.

use crate::config::DbCfg;
use crate::events::{Rules, Setting};
use crate::sql::{Stmt, esc};
use mysql_async::prelude::*;
use mysql_async::{Pool, Row, Value};

pub type R<T> = Result<T, mysql_async::Error>;

#[derive(Clone)]
pub struct Db {
    pub pool: Pool,
}

fn cell(v: Value) -> Option<Vec<u8>> {
    match v {
        Value::NULL => None,
        Value::Bytes(b) => Some(b),
        other => Some(other.as_sql(true).into_bytes()),
    }
}

fn num<T: std::str::FromStr + Default>(c: &Option<Vec<u8>>) -> T {
    c.as_deref()
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or_default()
}

impl Db {
    pub fn connect(c: &DbCfg) -> Db {
        let opts = mysql_async::OptsBuilder::default()
            .ip_or_hostname(c.host.clone())
            .tcp_port(c.port)
            .user(Some(c.user.clone()))
            .pass(Some(c.pass.clone()))
            .db_name(Some(c.name.clone()))
            .wait_timeout(None);
        Db {
            pool: Pool::new(opts),
        }
    }

    /// Run each statement; a failure is logged and the rest still run (QueryDatabase never throws).
    pub async fn exec(&self, stmts: &[Stmt]) {
        if stmts.is_empty() {
            return;
        }
        let mut conn = match self.pool.get_conn().await {
            Ok(c) => c,
            Err(e) => {
                return crate::log!(
                    "MySQL connection failed, dropped {} statement(s): {e}",
                    stmts.len()
                );
            }
        };
        for s in stmts {
            if let Err(e) = conn.query_drop(s.as_slice()).await {
                let head: String = String::from_utf8_lossy(s).chars().take(300).collect();
                crate::log!("Query failed: {e} [{head}]");
            }
        }
    }

    /// Text-protocol rows as raw bytes (like MYSQL_ROW).
    pub async fn rows(&self, sql: &str) -> R<Vec<Vec<Option<Vec<u8>>>>> {
        let rows: Vec<Row> = self.pool.get_conn().await?.query(sql).await?;
        Ok(rows
            .into_iter()
            .map(|r| r.unwrap().into_iter().map(cell).collect())
            .collect())
    }

    /// PlayerEventLogSettingsRepository::All
    pub async fn settings(&self, sql: &str) -> R<Vec<Setting>> {
        Ok(self
            .rows(sql)
            .await?
            .into_iter()
            .map(|r| Setting {
                id: num(&r[0]),
                event_name: r[1].clone().unwrap_or_default(),
                event_enabled: num::<i32>(&r[2]) as i8,
                retention_days: num(&r[3]),
                discord_webhook_id: num(&r[4]),
                etl_enabled: num::<u32>(&r[5]) as u8,
            })
            .collect())
    }

    /// Database::GetNextTableId: Auto_increment from SHOW TABLE STATUS, 1 when absent.
    pub async fn next_table_id(&self, table: &str) -> i64 {
        let rows: R<Vec<Row>> = async {
            self.pool
                .get_conn()
                .await?
                .query(format!("SHOW TABLE STATUS LIKE '{table}'"))
                .await
        }
        .await;
        for r in rows.unwrap_or_default() {
            let Some(i) = r
                .columns_ref()
                .iter()
                .position(|c| c.name_str().eq_ignore_ascii_case("auto_increment"))
            else {
                continue;
            };
            let v = r.unwrap().into_iter().nth(i).and_then(cell);
            return v
                .map(|b| num::<u64>(&Some(b)))
                .filter(|&x| x > 0)
                .unwrap_or(1) as i64;
        }
        1
    }

    /// RuleManager::LoadRules for the three Logging rules: the default rule set, then the one named in
    /// variables.RuleSet on top. Defaults from ruletypes.h when absent.
    pub async fn rules(&self) -> Rules {
        let mut r = Rules::default();
        let named = self
            .rows("SELECT value FROM variables WHERE varname = 'RuleSet'")
            .await
            .ok()
            .and_then(|v| v.into_iter().next())
            .and_then(|row| row.into_iter().next().flatten());
        let mut sets = vec![b"default".to_vec()];
        if let Some(n) = named.filter(|n| n != b"default") {
            sets.push(n);
        }
        for set in sets {
            let sql = format!(
                "SELECT rule_name, rule_value FROM rule_values WHERE ruleset_id = (SELECT ruleset_id FROM rule_sets WHERE `name` = '{}')",
                String::from_utf8_lossy(&esc(&set))
            );
            for row in self.rows(&sql).await.unwrap_or_default() {
                let name =
                    String::from_utf8_lossy(row[0].as_deref().unwrap_or_default()).to_string();
                let value =
                    String::from_utf8_lossy(row[1].as_deref().unwrap_or_default()).to_string();
                match name.to_ascii_lowercase().as_str() {
                    "logging:playereventsqsprocess" => r.qs_process = to_bool(&value),
                    "logging:batchplayereventprocessintervalseconds" => {
                        r.batch_interval_secs = value.trim().parse().unwrap_or(0)
                    }
                    "logging:batchplayereventprocesschunksize" => {
                        r.chunk_size = value.trim().parse().unwrap_or(0)
                    }
                    _ => {}
                }
            }
        }
        r
    }
}

/// Strings::ToBool (substring matches, as in C++)
fn to_bool(s: &str) -> bool {
    ["true", "y", "yes", "on", "enable"]
        .iter()
        .any(|k| s.contains(k))
        || s.parse::<i64>().is_ok_and(|x| x != 0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn bools() {
        assert!(super::to_bool("true") && super::to_bool("1") && super::to_bool("yes"));
        assert!(!super::to_bool("false") && !super::to_bool("0") && !super::to_bool(""));
    }
}
