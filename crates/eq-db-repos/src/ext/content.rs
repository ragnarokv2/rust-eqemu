//! items_repository.h, spells_new_repository.h

use std::collections::HashMap;

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_raw};
use crate::tables::items::Items;
use crate::tables::spells_new::SpellsNew;
use crate::{Cells, Repo, cparse, escape};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BazaarResults {
    pub item_id: u32,
    pub name: String,
    pub stackable: bool,
    pub icon: u32,
    pub stats: u32,
}

impl Repo<Items> {
    /// GetItemIDsBySearchCriteria. `%%` is literal: fmt::format does not treat `%` specially.
    pub fn item_ids_by_search_sql(&self, search: &str, query_limit: i32) -> String {
        let mut q = format!(
            "SELECT `id` FROM {} WHERE LOWER(`name`) LIKE '%%{}%%' ORDER BY id ASC",
            self.table_name(),
            escape(search)
        );
        if query_limit >= 1 {
            q += &format!(" LIMIT {query_limit}");
        }
        q
    }

    pub async fn get_item_ids_by_search_criteria(
        &self,
        db: &mut impl Queryable,
        search: &str,
        query_limit: i32,
    ) -> R<Vec<i32>> {
        let rows = query_raw(db, &self.item_ids_by_search_sql(search, query_limit)).await?;
        Ok(rows
            .iter()
            .map(|r| super::to_int(&super::cell(r, 0)))
            .collect())
    }

    /// GetItemsForBazaarSearch. `field_criteria_items`/`where_criteria_items` are raw SQL, as in the C++.
    pub fn items_for_bazaar_sql(
        &self,
        search_ids: &[String],
        name: &str,
        field_criteria_items: &str,
        where_criteria_items: &str,
        query_limit: u32,
    ) -> String {
        let mut q = format!(
            "SELECT id, name, stackable, icon, {field_criteria_items} FROM {} WHERE `name` LIKE '%%{}%%' AND \
             {where_criteria_items} AND id IN({}) ORDER BY id ASC",
            self.table_name(),
            escape(name),
            search_ids.join(",")
        );
        if query_limit >= 1 {
            q += &format!(" LIMIT {query_limit}");
        }
        q
    }

    pub async fn get_items_for_bazaar_search(
        &self,
        db: &mut impl Queryable,
        search_ids: &[String],
        name: &str,
        field_criteria_items: &str,
        where_criteria_items: &str,
        query_limit: u32,
    ) -> R<HashMap<u32, BazaarResults>> {
        let sql = self.items_for_bazaar_sql(
            search_ids,
            name,
            field_criteria_items,
            where_criteria_items,
            query_limit,
        );
        let mut out = HashMap::new();
        for r in query_raw(db, &sql).await? {
            let c = Cells(&r);
            let br = BazaarResults {
                item_id: c.i32(0, 0) as u32,
                name: c.string(1, ""),
                stackable: c.raw(2).is_some_and(|b| cparse::atoi(b) != 0),
                icon: c.i32(3, 0) as u32,
                stats: c.i32(4, 0) as u32,
            };
            out.entry(br.item_id).or_insert(br); // unordered_map::emplace keeps the first
        }
        Ok(out)
    }
}

/// std::getline on '^': no trailing empty field.
fn split_fields(line: &str) -> Vec<String> {
    let mut v: Vec<String> = line.split('^').map(String::from).collect();
    if line.is_empty() || line.ends_with('^') {
        v.pop();
    }
    v
}

fn set(c: &mut [String], i: usize, v: &str) {
    if let Some(x) = c.get_mut(i) {
        *x = v.to_string();
    }
}

fn get(c: &[String], i: usize) -> &str {
    c.get(i).map_or("", String::as_str)
}

impl Repo<SpellsNew> {
    pub fn spell_file_sql(&self) -> String {
        format!(
            "SELECT CONCAT_WS('^', {}) FROM {} ORDER BY {} ASC",
            self.columns_raw(),
            self.table_name(),
            self.primary_key()
        )
    }

    async fn spell_fields(&self, db: &mut impl Queryable) -> R<Vec<Vec<String>>> {
        let rows = query_raw(db, &self.spell_file_sql()).await?;
        Ok(rows
            .iter()
            .map(|r| split_fields(&super::cell(r, 0)))
            .collect())
    }

    /// GetSpellFileLines: spells_us.txt lines; field 98 values 14 and 38 become 6.
    pub async fn get_spell_file_lines(&self, db: &mut impl Queryable) -> R<Vec<String>> {
        let mut out = Vec::new();
        for mut c in self.spell_fields(db).await? {
            if matches!(get(&c, 98), "14" | "38") {
                set(&mut c, 98, "6");
            }
            out.push(c.join("^"));
        }
        Ok(out)
    }

    /// GetSpellFileLinesMulticlass. Where the C++ std::stoi would throw (non-numeric class
    /// level) this reads 0 via atoi.
    pub async fn get_spell_file_lines_multiclass(&self, db: &mut impl Queryable) -> R<Vec<String>> {
        let n = |c: &[String], i| super::to_int(get(c, i));
        let mut out = Vec::new();
        for mut c in self.spell_fields(db).await? {
            if matches!(get(&c, 98), "14" | "38") {
                set(&mut c, 98, "6");
            }
            set(&mut c, 149, "1");
            if get(&c, 168) == "-1" {
                let valid: Vec<usize> = (104..=119)
                    .filter(|&i| cparse::atoi(get(&c, i).as_bytes()) <= 70)
                    .collect();
                if valid.len() == 1 {
                    let class_id = valid[0] - 104;
                    let v = (n(&c, 167) + 20 * (class_id as i32 + 1)).to_string();
                    set(&mut c, 167, &v);
                }
            } else if n(&c, 20) < 0 && get(&c, 86) == "0" && n(&c, 17) == 0 && n(&c, 13) > 3000 {
                // a nuke with cast time > 3s: the extra cast time moves to recast
                let v = (n(&c, 15) + (n(&c, 13) - 3000)).to_string();
                set(&mut c, 15, &v);
                set(&mut c, 13, "3000");
            }
            out.push(c.join("^"));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn getline_split() {
        assert_eq!(split_fields("a^^b"), ["a", "", "b"]);
        assert_eq!(split_fields("a^"), ["a"]);
        assert!(split_fields("").is_empty());
    }
}
