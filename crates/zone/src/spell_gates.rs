//! Which spells and disciplines a character may learn or scribe, beyond level and class
//! (`Spells:EnableSpellGlobals`, `Spells:EnableSpellBuckets`): zone/spells.cpp `SpellGlobalCheck` and
//! `SpellBucketCheck`, and `Zone::CompareDataBucket`. Both rules are off by default.

use eq_quest_lua::{BucketScope, DataCall};

use crate::Server;

/// `Zone::CompareDataBucket(comparison_type, bucket, value)`: `bucket` is what the table asks for, `value`
/// what the character's data bucket holds. 0 equal, 1 not equal, 2 >=, 3 <=, 4 >, 5 <, 6 any of `a|b|c`,
/// 7 none of them, 8 between `a|b`, 9 not between.
pub(crate) fn compare_data_bucket(comparison: u8, bucket: &str, value: &str) -> bool {
    let number = |s: &str| s.trim().parse::<i64>().ok();
    match comparison {
        0 => value == bucket,
        1 => value != bucket,
        2..=5 => {
            let (Some(p), Some(b)) = (number(value), number(bucket)) else {
                return false;
            };
            match comparison {
                2 => p >= b,
                3 => p <= b,
                4 => p > b,
                // kept: the C++ answers `!is_greater` for Lesser, so an equal value passes too
                _ => p <= b,
            }
        }
        6 | 7 => {
            let any = bucket.split('|').any(|v| v == value);
            (comparison == 6) == any
        }
        8 | 9 => {
            let Some(p) = number(value) else {
                return false;
            };
            let mut it = bucket.split('|');
            let (Some(lo), Some(hi)) = (it.next().and_then(number), it.next().and_then(number))
            else {
                return false;
            };
            ((lo..=hi).contains(&p)) == (comparison == 8)
        }
        _ => false,
    }
}

impl Server {
    /// `Client::SpellGlobalCheck`: a spell listed in `spell_globals` needs the character's quest global of that
    /// name at the listed value (a number: at least; else equal). A failed query, or a global the character
    /// does not have, says no.
    pub(crate) async fn spell_global_check(&self, spell_id: u16, character_id: u32) -> bool {
        let Some(rows) = self
            .db
            .raw_ok(&format!(
                "SELECT qglobal, value FROM {} WHERE spellid = {spell_id}",
                self.db.t("spell_globals")
            ))
            .await
        else {
            return false;
        };
        let text =
            |v: &Option<Vec<u8>>| String::from_utf8_lossy(v.as_deref().unwrap_or(b"")).to_string();
        let Some(row) = rows.first() else {
            return true;
        };
        let (name, wanted) = (text(&row[0]), text(&row[1]));
        if name.is_empty() {
            return true;
        }
        let Some(rows) = self
            .db
            .raw_ok(&format!(
                "SELECT value FROM {} WHERE charid = {character_id} AND name = '{}'",
                self.db.t("quest_globals"),
                eq_db_repos::escape(&name)
            ))
            .await
        else {
            return false;
        };
        let Some(row) = rows.first() else {
            return false;
        };
        let have = text(&row[0]);
        match (have.trim().parse::<i64>(), wanted.trim().parse::<i64>()) {
            (Ok(h), Ok(w)) => h >= w,
            _ => have == wanted,
        }
    }

    /// `Client::SpellBucketCheck`: a spell listed in `spell_buckets` needs the character's data bucket to
    /// compare as the row says.
    pub(crate) async fn spell_bucket_check(&self, spell_id: u16, character_id: u32) -> bool {
        let rows = self
            .db
            .raw(&format!(
                "SELECT bucket_name, bucket_value, bucket_comparison FROM {} WHERE spell_id = {spell_id}",
                self.db.t("spell_buckets")
            ))
            .await;
        let text =
            |v: &Option<Vec<u8>>| String::from_utf8_lossy(v.as_deref().unwrap_or(b"")).to_string();
        let Some(row) = rows.first() else {
            return true;
        };
        let (name, wanted) = (text(&row[0]), text(&row[1]));
        if name.is_empty() || wanted.is_empty() {
            return true;
        }
        let comparison = text(&row[2]).trim().parse::<u8>().unwrap_or(0);
        let value = crate::data_bucket::run(
            &self.db,
            DataCall::BucketGet {
                scope: BucketScope {
                    character_id,
                    ..Default::default()
                },
                key: name,
            },
        )
        .await
        .unwrap_or_default();
        compare_data_bucket(comparison, &wanted, &value)
    }

    /// The tail of `GetLearnableDisciplines` / `GetScribeableSpells` for one spell: with
    /// `Spells:EnableSpellGlobals` the quest global decides, else with `Spells:EnableSpellBuckets` the data
    /// bucket (a failed globals check does not fall through to the buckets).
    pub(crate) async fn spell_learnable(&self, spell_id: u16, character_id: u32) -> bool {
        if self.rules.b("Spells:EnableSpellGlobals") {
            if !self.spell_global_check(spell_id, character_id).await {
                return false;
            }
        } else if self.rules.b("Spells:EnableSpellBuckets")
            && !self.spell_bucket_check(spell_id, character_id).await
        {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::compare_data_bucket as cmp;

    /// Zone::CompareDataBucket: each comparison type against what the character holds.
    #[test]
    fn data_bucket_comparisons() {
        assert!(cmp(0, "5", "5") && !cmp(0, "5", "6") && cmp(1, "5", "6"));
        assert!(cmp(2, "5", "5") && cmp(2, "5", "9") && !cmp(2, "5", "4"));
        assert!(cmp(3, "5", "5") && cmp(3, "5", "1") && !cmp(3, "5", "6"));
        assert!(cmp(4, "5", "6") && !cmp(4, "5", "5"));
        assert!(cmp(5, "5", "4") && cmp(5, "5", "5") && !cmp(5, "5", "6"));
        assert!(!cmp(2, "x", "5"), "not numbers: no");
        assert!(cmp(6, "a|b|c", "b") && !cmp(6, "a|b|c", "d") && cmp(7, "a|b|c", "d"));
        assert!(cmp(8, "10|20", "15") && cmp(8, "10|20", "20") && !cmp(8, "10|20", "21"));
        assert!(cmp(9, "10|20", "21") && !cmp(9, "10|20", "15"));
        assert!(!cmp(10, "1", "1"), "an invalid comparison is no");
    }

    /// The rules: both off, everything passes; globals on, a failed query denies (as upstream's "do not allow
    /// scribing"); buckets on with no spell_buckets row (nothing listed) passes.
    #[tokio::test]
    async fn the_gate_rules() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        assert!(s.spell_learnable(100, 7).await);
        s.rules.set("Spells:EnableSpellBuckets", "true");
        assert!(s.spell_learnable(100, 7).await, "no row: allowed");
        s.rules.set("Spells:EnableSpellBuckets", "false");
        s.rules.set("Spells:EnableSpellGlobals", "true");
        assert!(!s.spell_learnable(100, 7).await, "a failed query denies");
    }
}
