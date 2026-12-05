//! `client_files/export` (export_client_files): the client's spells_us.txt, SkillCaps.txt, BaseData.txt and
//! dbstr_us.txt written to `<server folder>/export/` from the database, one row per line, `^` between the
//! columns (`SpellsNewRepository::GetSpellFileLines`, `SkillCapsRepository::GetSkillCapFileLines`,
//! `BaseDataRepository::GetBaseDataFileLines`, `DbStrRepository::GetDBStrFileLines`).
//!
//! shortcut: one database; the C++ reads spells, skill caps and base data from the content database when
//! eqemu_config.json has one. Add it when a split content database is used with this tool.

use eq_db_repos::repo::Entity;
use eq_db_repos::tables::{base_data::BaseData, db_str::DbStr, spells_new::SpellsNew};
use mysql_async::Conn;
use mysql_async::prelude::Queryable;

fn columns<T: Entity>() -> String {
    T::COLUMNS
        .iter()
        .map(|c| c.name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// (export type, file name, the query of its lines, what a line is called in the log, its plural)
pub fn exports() -> [(
    &'static str,
    &'static str,
    String,
    &'static str,
    &'static str,
); 4] {
    [
        (
            "spells",
            "spells_us.txt",
            format!("SELECT CONCAT_WS('^', {}) FROM spells_new ORDER BY id ASC", columns::<SpellsNew>()),
            "Spell",
            "Spells",
        ),
        (
            "skills",
            "SkillCaps.txt",
            "SELECT CONCAT_WS('^', `class_id`, `skill_id`, `level`, `cap`, `class_`) FROM skill_caps ORDER BY `class_id`, `skill_id`, `level` ASC".into(),
            "Skill Cap",
            "Skill Caps",
        ),
        (
            "basedata",
            "BaseData.txt",
            format!("SELECT CONCAT_WS('^', {}) FROM base_data ORDER BY `level`, `class` ASC", columns::<BaseData>()),
            "Base Data Entry",
            "Base Data Entries",
        ),
        (
            "dbstr",
            "dbstr_us.txt",
            format!("SELECT CONCAT(CONCAT_WS('^', {}), '^0') FROM db_str ORDER BY `id`, `type` ASC", columns::<DbStr>()),
            "Database String",
            "Database Strings",
        ),
    ]
}

/// The export types of `kind` ("spells", "skills", "basedata"/"base_data", "dbstr"/"dbstring", any case);
/// all of them for anything else, as the C++ does.
pub fn selected(kind: &str) -> Vec<usize> {
    match kind.to_ascii_lowercase().as_str() {
        "spells" => vec![0],
        "skills" => vec![1],
        "basedata" | "base_data" => vec![2],
        "dbstr" | "dbstring" => vec![3],
        _ => vec![0, 1, 2, 3],
    }
}

/// Writes the chosen files to `<server_dir>/export/`; a file that cannot be opened is skipped with an error
/// line. Returns the log lines.
pub async fn export(conn: &mut Conn, server_dir: &std::path::Path, kind: &str) -> Vec<String> {
    let all = exports();
    let mut log = vec![];
    for i in selected(kind) {
        let (_, file, sql, one, many) = &all[i];
        let path = server_dir.join("export").join(file);
        let Ok(mut f) = std::fs::File::create(&path) else {
            log.push(format!("Unable to open export/{file} to write, skipping."));
            continue;
        };
        let lines: Vec<Option<Vec<u8>>> = match conn.query(sql.as_str()).await {
            Ok(l) => l,
            Err(e) => {
                log.push(format!("Query failed for export/{file}: {e}"));
                continue;
            }
        };
        let body: Vec<Vec<u8>> = lines.into_iter().map(Option::unwrap_or_default).collect();
        if let Err(e) = std::io::Write::write_all(&mut f, &body.join(&b"\n"[..])) {
            log.push(format!("Unable to write export/{file}: {e}"));
            continue;
        }
        log.push(format!(
            "Exported [{}] {}",
            body.len(),
            if body.len() == 1 { one } else { many }
        ));
    }
    log
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queries_and_the_types_follow_the_cpp() {
        let e = exports();
        assert!(
            e[0].2.starts_with("SELECT CONCAT_WS('^', id, name, "),
            "{}",
            e[0].2
        );
        assert!(e[0].2.ends_with("FROM spells_new ORDER BY id ASC"));
        assert!(
            e[3].2
                .ends_with("'^0') FROM db_str ORDER BY `id`, `type` ASC"),
            "{}",
            e[3].2
        );
        assert_eq!(selected("SKILLS"), vec![1]);
        assert_eq!(selected("base_data"), vec![2]);
        assert_eq!(selected("dbstring"), vec![3]);
        assert_eq!(selected(""), vec![0, 1, 2, 3]);
    }
}
