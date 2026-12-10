//! The `bot_*` tables under a scratch prefix, for the tests of the bot commands. The PEQ dump has none (the
//! server makes them when it runs the bots update manifest), so a test that needs them makes its own:
//! `bot_scratch.sql` is the manifest's result, with the rows of `bot_command_settings` and
//! `bot_create_combinations`.

const SQL: &str = include_str!("bot_scratch.sql");

/// The statements of `bot_scratch.sql` with `prefix` in front of every table name.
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

    /// Every bot table is created, and the two tables with rows get them.
    #[test]
    fn the_statements_name_the_prefixed_tables() {
        let s = statements("zz_x_");
        assert_eq!(tables().len(), 21);
        assert!(
            s.iter()
                .any(|q| q.starts_with("CREATE TABLE IF NOT EXISTS `zz_x_bot_data`"))
        );
        assert_eq!(
            s.iter()
                .filter(|q| q.starts_with("INSERT IGNORE INTO `zz_x_bot_"))
                .count(),
            2
        );
    }
}
