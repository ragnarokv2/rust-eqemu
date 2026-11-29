//! rule_sets_repository.h, rule_values_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected, query_insert, query_raw};
use crate::tables::rule_sets::RuleSets;
use crate::tables::rule_values::RuleValues;
use crate::{Repo, escape};

impl Repo<RuleSets> {
    /// GetRuleSetID: -1 when there is no such set.
    pub async fn get_rule_set_id(&self, db: &mut impl Queryable, rule_set_name: &str) -> R<i32> {
        let sql = format!(
            "SELECT ruleset_id FROM {} WHERE `name` = '{}'",
            self.table_name(),
            escape(rule_set_name)
        );
        Ok(query_raw(db, &sql)
            .await?
            .first()
            .map_or(-1, |r| super::to_int(&super::cell(r, 0))))
    }

    /// CreateNewRuleSet: the new id, -1 when nothing was inserted.
    pub async fn create_new_rule_set(
        &self,
        db: &mut impl Queryable,
        rule_set_name: &str,
    ) -> R<i32> {
        let sql = format!(
            "INSERT INTO {} (`name`) VALUES ('{}')",
            self.table_name(),
            escape(rule_set_name)
        );
        let (n, id) = query_insert(db, &sql).await?;
        Ok(if n == 0 { -1 } else { id as i32 })
    }

    /// GetRuleSetName: "" when there is no such set.
    pub async fn get_rule_set_name(&self, db: &mut impl Queryable, rule_set_id: i32) -> R<String> {
        let sql = format!(
            "SELECT `name` FROM {} WHERE ruleset_id = {rule_set_id}",
            self.table_name()
        );
        Ok(query_raw(db, &sql)
            .await?
            .first()
            .map(|r| super::cell(r, 0))
            .unwrap_or_default())
    }
}

/// `ImplodePair(glue, {open, close}, src)`
fn implode_pair(glue: &str, open: char, close: char, src: &[String]) -> String {
    src.iter()
        .map(|s| format!("{open}{s}{close}"))
        .collect::<Vec<_>>()
        .join(glue)
}

impl Repo<RuleValues> {
    async fn names(&self, db: &mut impl Queryable, sql: String) -> R<Vec<String>> {
        Ok(query_raw(db, &sql)
            .await?
            .iter()
            .map(|r| super::cell(r, 0))
            .collect())
    }

    pub async fn get_rule_names(
        &self,
        db: &mut impl Queryable,
        rule_set_id: i32,
    ) -> R<Vec<String>> {
        self.names(
            db,
            format!(
                "SELECT rule_name FROM {} WHERE ruleset_id = {rule_set_id}",
                self.table_name()
            ),
        )
        .await
    }

    pub async fn get_grouped_rules(&self, db: &mut impl Queryable) -> R<Vec<String>> {
        self.names(
            db,
            format!(
                "SELECT rule_name FROM {} GROUP BY rule_name",
                self.table_name()
            ),
        )
        .await
    }

    pub fn delete_orphaned_rules_sql(&self, rule_names: &[String]) -> String {
        let quoted: Vec<String> = rule_names.iter().map(|n| escape(n)).collect();
        format!(
            "DELETE FROM {} WHERE rule_name IN ({})",
            self.table_name(),
            implode_pair(",", '\'', '\'', &quoted)
        )
    }

    /// DeleteOrphanedRules (an empty list is `IN ()`, an SQL error, as in the C++)
    pub async fn delete_orphaned_rules(
        &self,
        db: &mut impl Queryable,
        rule_names: &[String],
    ) -> R<u64> {
        query_affected(db, &self.delete_orphaned_rules_sql(rule_names)).await
    }

    /// (ruleset_id, rule_name, rule_value, notes) as `('1','name','value','notes'),...`
    pub fn inject_rules_sql(&self, rules: &[(i32, String, String, String)]) -> String {
        let tuples: Vec<String> = rules
            .iter()
            .map(|(id, n, v, notes)| {
                let parts = [id.to_string(), escape(n), escape(v), escape(notes)];
                implode_pair(",", '\'', '\'', &parts)
            })
            .collect();
        format!(
            "REPLACE INTO {} (`ruleset_id`, `rule_name`, `rule_value`, `notes`) VALUES {}",
            self.table_name(),
            implode_pair(",", '(', ')', &tuples)
        )
    }

    pub async fn inject_rules(
        &self,
        db: &mut impl Queryable,
        rules: &[(i32, String, String, String)],
    ) -> R<u64> {
        query_affected(db, &self.inject_rules_sql(rules)).await
    }

    pub async fn update_rule_note(
        &self,
        db: &mut impl Queryable,
        rule_set_id: i32,
        rule_name: &str,
        notes: &str,
    ) -> R<u64> {
        let sql = format!(
            "UPDATE {} SET notes = '{}' WHERE ruleset_id = {rule_set_id} AND rule_name = '{}'",
            self.table_name(),
            escape(notes),
            escape(rule_name)
        );
        query_affected(db, &sql).await
    }
}
