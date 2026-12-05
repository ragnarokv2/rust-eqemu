//! `client_files/export` (export_client_files): the client's spells_us.txt, SkillCaps.txt, BaseData.txt and
//! dbstr_us.txt written to `<server folder>/export/` from the database, one row per line, `^` between the
//! columns (`SpellsNewRepository::GetSpellFileLines`, `SkillCapsRepository::GetSkillCapFileLines`,
//! `BaseDataRepository::GetBaseDataFileLines`, `DbStrRepository::GetDBStrFileLines`).
//!
//! `client_files/import` (import_client_files) reads the same four files back from `<server folder>/import/`,
//! each table emptied first.
//!
//! Spells, skill caps and base data go through the content database when eqemu_config.json has one
//! (`content_db.Connect`, else `content_db.SetMySQL(database)`), the strings through the main database.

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

/// Which exports (and imports) use the content database: spells, skill caps, base data (not db_str).
pub const FROM_CONTENT: [bool; 4] = [true, true, true, false];

/// `content_db`: the content connection when there is one, else the main one.
fn pick<'a>(main: &'a mut Conn, content: &'a mut Option<Conn>, is_content: bool) -> &'a mut Conn {
    match content {
        Some(c) if is_content => c,
        _ => main,
    }
}

/// `server.content_database` of eqemu_config.json, when its host is set (`ContentDbHost`).
pub fn content_database(config: &str) -> Option<crate::spells::Database> {
    let j: serde_json::Value = serde_json::from_str(config).ok()?;
    let c = &j["server"]["content_database"];
    let get = |k: &str| match &c[k] {
        serde_json::Value::String(v) => v.clone(),
        serde_json::Value::Number(v) => v.to_string(),
        _ => String::new(),
    };
    let host = get("host");
    (!host.is_empty()).then(|| crate::spells::Database {
        host,
        port: get("port")
            .trim()
            .parse()
            .ok()
            .filter(|p| *p != 0)
            .unwrap_or(3306),
        user: get("username"),
        pass: get("password"),
        db: get("db"),
    })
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
pub async fn export(
    conn: &mut Conn,
    content: &mut Option<Conn>,
    server_dir: &std::path::Path,
    kind: &str,
) -> Vec<String> {
    let all = exports();
    let mut log = vec![];
    for i in selected(kind) {
        let (_, file, sql, one, many) = &all[i];
        let path = server_dir.join("export").join(file);
        let Ok(mut f) = std::fs::File::create(&path) else {
            log.push(format!("Unable to open export/{file} to write, skipping."));
            continue;
        };
        let lines: Vec<Option<Vec<u8>>> = match pick(conn, content, FROM_CONTENT[i])
            .query(sql.as_str())
            .await
        {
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

/// `Strings::Escape` on bytes (the files are latin1).
fn esc(b: &[u8]) -> Vec<u8> {
    let mut r = Vec::with_capacity(b.len());
    for &c in b {
        match c {
            0 => r.extend(b"\\x00"),
            b'\n' => r.extend(b"\\n"),
            b'\r' => r.extend(b"\\r"),
            b'\\' => r.extend(b"\\\\"),
            b'\'' => r.extend(b"\\'"),
            b'"' => r.extend(b"\\\""),
            0x1a => r.extend(b"\\x1a"),
            c => r.push(c),
        }
    }
    r
}

/// `Strings::ToInt` / `ToFloat`: the leading number of a field, 0 without one.
fn num<T: std::str::FromStr + Default>(f: &[u8]) -> T {
    let t = String::from_utf8_lossy(f);
    let t = t.trim();
    let end = t
        .char_indices()
        .take_while(|&(i, c)| c.is_ascii_digit() || c == '.' || (i == 0 && (c == '-' || c == '+')))
        .count();
    t[..end].parse().unwrap_or_default()
}

/// `IsStringField`: columns 1 to 8 of spells_new (name and the messages) keep an empty value
fn is_string_field(i: usize) -> bool {
    (1..=8).contains(&i)
}

/// ImportSpells: one line, escaped, split at `^`: `INSERT INTO spells_new VALUES('..', ..)` with `columns`
/// values; an empty numeric field is 0 and the columns the line lacks are '0'.
pub fn spell_insert(line: &[u8], columns: usize) -> Vec<u8> {
    let escaped = esc(line);
    let split: Vec<&[u8]> = escaped.split(|&b| b == b'^').collect();
    let mut sql = b"INSERT INTO spells_new VALUES(".to_vec();
    for i in 0..columns {
        sql.extend(if i == 0 { &b"'"[..] } else { b", '" });
        match split.get(i) {
            Some(f) if f.is_empty() && !is_string_field(i) => sql.push(b'0'),
            Some(f) => sql.extend(*f),
            None => sql.push(b'0'),
        }
        sql.push(b'\'');
    }
    sql.extend(b");");
    sql
}

/// ImportSkillCaps: `class^skill^level^cap...`, 4 fields at least. Fixed vs C++: the current column names
/// (`class_id`, `skill_id`; the C++ still writes `class`, `skillID`, which the table no longer has).
pub fn skill_cap_insert(line: &[u8]) -> Option<String> {
    let f: Vec<&[u8]> = line.split(|&b| b == b'^').collect();
    if f.len() < 4 {
        return None;
    }
    let n = |i: usize| num::<i32>(f[i]);
    Some(format!(
        "INSERT INTO skill_caps(class_id, skill_id, level, cap) VALUES({}, {}, {}, {})",
        n(0),
        n(1),
        n(2),
        n(3)
    ))
}

/// ImportBaseData: level, class and the eight floats of a line with 10 fields at least.
pub fn base_data_row(line: &[u8]) -> Option<BaseData> {
    let f: Vec<&[u8]> = line.split(|&b| b == b'^').collect();
    if f.len() < 10 {
        return None;
    }
    let r = |i: usize| num::<f64>(f[i]);
    Some(BaseData {
        level: num::<u32>(f[0]) as u8,
        class_: num::<u32>(f[1]) as u8,
        hp: r(2),
        mana: r(3),
        end: r(4),
        hp_regen: r(5),
        end_regen: r(6),
        hp_fac: r(7),
        mana_fac: r(8),
        end_fac: r(9),
    })
}

/// ImportDBStrings: `id^type^value...`; the first line of the file is skipped by the caller.
pub fn db_str_insert(line: &[u8]) -> Option<Vec<u8>> {
    let f: Vec<&[u8]> = line.split(|&b| b == b'^').collect();
    if f.len() < 2 {
        return None;
    }
    let mut sql = format!(
        "INSERT INTO db_str(id, type, value) VALUES({}, {}, '",
        num::<i32>(f[0]) as u32,
        num::<i32>(f[1]) as u32
    )
    .into_bytes();
    if let Some(v) = f.get(2) {
        sql.extend(esc(v));
    }
    sql.extend(b"')");
    Some(sql)
}

/// The lines of a file without their `\n` (and a `\r` before it).
fn file_lines(b: &[u8]) -> impl Iterator<Item = &[u8]> {
    b.split(|&c| c == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .filter(|l| !l.is_empty())
}

/// Imports the four files of `<server_dir>/import/` (the C++ always does all of them). Returns the log lines.
pub async fn import(
    main: &mut Conn,
    content: &mut Option<Conn>,
    server_dir: &std::path::Path,
) -> Vec<String> {
    let mut log = vec![];
    let dir = server_dir.join("import");
    let read = |f: &str, log: &mut Vec<String>| {
        let p = dir.join(f);
        std::fs::read(&p)
            .map_err(|_| log.push(format!("Unable to open {} to read, skipping.", p.display())))
            .ok()
    };
    log.push("Importing Spells".into());
    let conn = pick(main, content, true);
    if let Some(b) = read("spells_us.txt", &mut log) {
        let _ = conn.query_drop("DELETE FROM spells_new").await;
        let columns = conn
            .query::<mysql_async::Row, _>("DESCRIBE spells_new")
            .await
            .map_or(0, |r| r.len());
        let mut n = 0;
        for l in file_lines(&b) {
            let _ = conn.query_drop(spell_insert(l, columns)).await;
            n += 1;
        }
        log.push(format!("[{n}] spells imported"));
    }
    log.push("Importing Skill Caps".into());
    if let Some(b) = read("SkillCaps.txt", &mut log) {
        let _ = conn.query_drop("DELETE FROM skill_caps").await;
        for sql in file_lines(&b).filter_map(skill_cap_insert) {
            let _ = conn.query_drop(sql).await;
        }
    }
    log.push("Importing Base Data".into());
    if let Some(b) = read("BaseData.txt", &mut log) {
        let _ = conn.query_drop("DELETE FROM base_data").await;
        let rows: Vec<BaseData> = file_lines(&b).filter_map(base_data_row).collect();
        let repo = eq_db_repos::Repo::<BaseData>::new();
        if let Err(e) = repo.insert_many(conn, &rows).await {
            log.push(format!("Base data not imported: {e}"));
        }
    }
    log.push("Importing DB Strings".into());
    let conn = main;
    if let Some(b) = read("dbstr_us.txt", &mut log) {
        let _ = conn.query_drop("DELETE FROM db_str").await;
        for sql in file_lines(&b).skip(1).filter_map(db_str_insert) {
            let _ = conn.query_drop(sql).await;
        }
    }
    log
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spells_skills_and_base_data_come_from_the_content_database() {
        // export_client_files / import_client_files: content_db for these three, database for db_str
        let kinds: Vec<&str> = exports().iter().map(|e| e.0).collect();
        assert_eq!(kinds, ["spells", "skills", "basedata", "dbstr"]);
        assert_eq!(FROM_CONTENT, [true, true, true, false]);
        let cfg = r#"{"server": {"database": {"host": "db"}, "content_database": {"host": "c", "port": "0", "username": "u", "password": "p", "db": "content"}}}"#;
        let c = content_database(cfg).unwrap();
        assert_eq!(
            (c.host.as_str(), c.port, c.db.as_str()),
            ("c", 3306, "content")
        );
        assert!(content_database(r#"{"server": {"database": {"host": "db"}}}"#).is_none());
    }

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

    #[test]
    fn import_statements_follow_the_cpp() {
        assert_eq!(
            spell_insert(b"5^It's^^^^^^^^^", 12),
            b"INSERT INTO spells_new VALUES('5', 'It\\'s', '', '', '', '', '', '', '', '0', '0', '0');".to_vec()
        );
        assert_eq!(skill_cap_insert(b"1^2^3"), None);
        assert_eq!(
            skill_cap_insert(b"1^2^3^4^1").unwrap(),
            "INSERT INTO skill_caps(class_id, skill_id, level, cap) VALUES(1, 2, 3, 4)"
        );
        let b = base_data_row(b"10^3^100.5^50^60^1^2^3^4^5").unwrap();
        assert_eq!((b.level, b.class_, b.hp, b.end_fac), (10, 3, 100.5, 5.0));
        assert!(base_data_row(b"1^2^3").is_none());
        assert_eq!(
            db_str_insert(b"7^1^Say \"hi\"^0").unwrap(),
            b"INSERT INTO db_str(id, type, value) VALUES(7, 1, 'Say \\\"hi\\\"')".to_vec()
        );
    }
}
