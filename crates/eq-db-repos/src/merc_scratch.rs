//! The `merc_*` tables under a scratch prefix, for the tests of the mercenaries. The PEQ dump has none (the
//! server makes them when it runs the update manifest), so a test that needs them makes its own:
//! `merc_scratch.sql` is the manifest's result, with the rows of one template.

const SQL: &str = include_str!("merc_scratch.sql");

/// The statements of `merc_scratch.sql` with `prefix` in front of every table name.
pub fn statements(prefix: &str) -> Vec<String> {
    SQL.split(";\n")
        .map(|s| {
            s.lines()
                .filter(|l| !l.starts_with("--"))
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.replacen(
                "CREATE TABLE IF NOT EXISTS `",
                &format!("CREATE TABLE IF NOT EXISTS `{prefix}"),
                1,
            )
            .replacen(
                "INSERT IGNORE INTO `",
                &format!("INSERT IGNORE INTO `{prefix}"),
                1,
            )
        })
        .collect()
}

/// The names of the tables `statements` creates, without the prefix.
pub fn tables() -> Vec<String> {
    SQL.lines()
        .filter_map(|l| l.strip_prefix("CREATE TABLE IF NOT EXISTS `"))
        .filter_map(|l| l.split('`').next())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 17 merc tables are created, and the template's rows are inserted.
    #[test]
    fn the_statements_name_the_prefixed_tables() {
        assert_eq!(tables().len(), 17);
        let s = statements("zz_x_");
        assert!(
            s.iter()
                .any(|q| q.starts_with("CREATE TABLE IF NOT EXISTS `zz_x_merc_stats`"))
        );
        assert_eq!(
            s.iter()
                .filter(|q| q.starts_with("INSERT IGNORE INTO `zz_x_merc_"))
                .count(),
            8
        );
    }
}
