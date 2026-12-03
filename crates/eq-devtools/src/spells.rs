//! `utils/scripts/export_spells.pl` and `import_spells.pl`: the spells table written to a
//! `spells_us.txt` (one spell per line, the columns in table order, `^` between them) and read back.
//!
//! Differences from the Perl: the database comes from `eqemu_config.json` by default (the Perl's default
//! is the `eqemu_config.xml` of old server folders; a file whose text does not start with `{` is still
//! read as that XML), and the port of the JSON config is used (the Perl connects to 3306).

use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Row, Value};
use std::io::Write as _;

/// `server.database` of a config: host, port, username, password, db.
#[derive(Clone, Debug, PartialEq)]
pub struct Database {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub db: String,
}

/// The config as the Perl reads it (`<database>` ... `</database>`, one tag per line, defaults `eq` and
/// `localhost`), or the JSON of a current server folder.
pub fn database(config: &str) -> Result<Database, String> {
    let mut d = Database {
        host: "localhost".into(),
        port: 3306,
        user: "eq".into(),
        pass: "eq".into(),
        db: "eq".into(),
    };
    if config.trim_start().starts_with('{') {
        let j: serde_json::Value = serde_json::from_str(config).map_err(|e| e.to_string())?;
        let s = &j["server"]["database"];
        let get = |k: &str, d: &str| match &s[k] {
            serde_json::Value::String(v) => v.clone(),
            serde_json::Value::Number(v) => v.to_string(),
            _ => d.to_string(),
        };
        d.host = get("host", &d.host);
        d.port = get("port", "3306").trim().parse().unwrap_or(3306);
        d.user = get("username", &d.user);
        d.pass = get("password", &d.pass);
        d.db = get("db", &d.db);
    } else {
        let mut indb = false;
        let lower = |l: &str| l.to_ascii_lowercase();
        for line in config.lines() {
            let line = line.replace('\r', "");
            if lower(&line).contains("<database>") {
                indb = true;
            }
            if !indb {
                continue;
            }
            if lower(&line).contains("</database>") {
                break;
            }
            // /<host>(.*)<\/host>/i: from the first opening tag to the last closing one
            let tag = |name: &str| {
                let l = lower(&line);
                let (open, close) = (format!("<{name}>"), format!("</{name}>"));
                let a = l.find(&open)? + open.len();
                let b = l.rfind(&close)?;
                (b >= a).then(|| line[a..b].to_string())
            };
            if let Some(v) = tag("host") {
                d.host = v;
            } else if let Some(v) = tag("username") {
                d.user = v;
            } else if let Some(v) = tag("password") {
                d.pass = v;
            } else if let Some(v) = tag("db") {
                d.db = v;
            }
        }
    }
    let falsy = |s: &str| s.is_empty() || s == "0";
    if falsy(&d.db) || falsy(&d.user) || falsy(&d.pass) || falsy(&d.host) {
        return Err("Invalid database info, missing one of: host, user, password, database".into());
    }
    Ok(d)
}

pub async fn connect(d: &Database) -> Result<Conn, String> {
    Conn::new(eq_db_repos::conn::opts(
        &d.host, d.port, &d.user, &d.pass, &d.db,
    ))
    .await
    .map_err(|_| "Could not create db handle".to_string())
}

/// A cell as the server sends it in a text result; NULL is the empty string (Perl's `undef` in a join).
fn cell(r: &Row, i: usize) -> Vec<u8> {
    match r.as_ref(i) {
        Some(Value::Bytes(b)) => b.clone(),
        Some(Value::NULL) | None => Vec::new(),
        Some(other) => other.as_sql(true).trim_matches('\'').as_bytes().to_vec(),
    }
}

pub struct Summary {
    /// lines read or written
    pub spells: u64,
    /// lines the database took (import)
    pub loaded: u64,
    /// the first field of the last line
    pub high_id: Vec<u8>,
}

/// export_spells.pl: `SELECT * FROM <table> ORDER BY <id> ASC`, each row a line of `out`.
pub async fn export(
    conn: &mut Conn,
    table: &str,
    id: &str,
    out: &mut impl std::io::Write,
    progress: &mut impl std::io::Write,
) -> Result<Summary, String> {
    let rows: Vec<Row> = conn
        .query(format!("SELECT * FROM {table} ORDER BY {id} ASC"))
        .await
        .map_err(|e| e.to_string())?;
    let mut s = Summary {
        spells: 0,
        loaded: 0,
        high_id: Vec::new(),
    };
    for r in &rows {
        s.spells += 1;
        let cells: Vec<Vec<u8>> = (0..r.len()).map(|i| cell(r, i)).collect();
        let name = cells
            .get(1)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .unwrap_or_default();
        let first = cells.first().cloned().unwrap_or_default();
        let _ = write!(
            progress,
            "Exporting \"{name}\" ({})                            \r",
            perl_int(&first)
        );
        let mut line = cells.join(&b'^');
        line.push(b'\n');
        out.write_all(&line).map_err(|e| e.to_string())?;
        s.high_id = first;
    }
    Ok(s)
}

/// `%d` of a Perl string: its leading integer, 0 without one.
fn perl_int(s: &[u8]) -> i64 {
    let t = String::from_utf8_lossy(s);
    let t = t.trim_start();
    let end = t
        .char_indices()
        .find(|(i, c)| !(c.is_ascii_digit() || (*i == 0 && (*c == '-' || *c == '+'))))
        .map_or(t.len(), |(i, _)| i);
    t[..end].parse().unwrap_or(0)
}

/// The statement import_spells.pl sends for a line of the spells file: the quotes escaped, the fields
/// between `^` (the empty ones at the end of the line dropped) against as many of the table's columns,
/// from the first.
pub fn replace_statement(table: &str, columns: &[String], line: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let mut escaped = Vec::with_capacity(line.len());
    for &b in line {
        if b == b'\'' {
            escaped.push(b'\\');
        }
        escaped.push(b);
    }
    let mut fields: Vec<Vec<u8>> = escaped.split(|&b| b == b'^').map(<[u8]>::to_vec).collect();
    while fields.last().is_some_and(Vec::is_empty) {
        fields.pop();
    }
    let n = fields.len().min(columns.len());
    let all = fields.clone();
    fields.truncate(n);
    let mut sql = format!(
        "REPLACE INTO {table} (`{}`) VALUES ('",
        columns[..n].join("`,`")
    )
    .into_bytes();
    sql.extend(fields.join(&b"','"[..]));
    sql.extend(b"')");
    (sql, all)
}

/// The table's columns in table order (`information_schema.COLUMNS`).
pub async fn columns(conn: &mut Conn, db: &str, table: &str) -> Result<Vec<String>, String> {
    conn.exec(
        "SELECT COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION ASC",
        (db, table),
    )
    .await
    .map_err(|e| e.to_string())
}

/// import_spells.pl: every line of the spells file as a `REPLACE INTO`.
pub async fn import(
    conn: &mut Conn,
    table: &str,
    columns: &[String],
    spells: &[u8],
    progress: &mut impl std::io::Write,
) -> Summary {
    let mut s = Summary {
        spells: 0,
        loaded: 0,
        high_id: Vec::new(),
    };
    for line in crate::oplist::lines(spells) {
        s.spells += 1;
        let (sql, fields) = replace_statement(table, columns, line);
        let text = |i: usize| {
            fields
                .get(i)
                .map(|f| String::from_utf8_lossy(f).into_owned())
                .unwrap_or_default()
        };
        let id = fields.first().cloned().unwrap_or_default();
        let _ = write!(
            progress,
            "Loading \"{}\" ({})                     \r",
            text(1),
            perl_int(&id)
        );
        let done = match conn.query_iter(sql).await {
            Ok(r) => {
                let n = r.affected_rows();
                drop(r);
                n >= 1
            }
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "{e}");
                false
            }
        };
        if done {
            s.loaded += 1;
        } else {
            let _ = writeln!(
                progress,
                "Error loading \"{}\" ({})                     ",
                text(1),
                text(0)
            );
        }
        s.high_id = id;
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_as_json_and_as_the_old_xml() {
        let j = r#"{"server": {"database": {"host": "h", "port": "3307", "username": "u", "password": "p", "db": "d"}}}"#;
        assert_eq!(
            database(j).unwrap(),
            Database {
                host: "h".into(),
                port: 3307,
                user: "u".into(),
                pass: "p".into(),
                db: "d".into()
            }
        );
        let x = "<server>\n <host>not this one</host>\n <database>\r\n  <HOST>dbhost</HOST>\n  <username>me</username>\n  <password>secret</password>\n  <db>peq</db>\n </database>\n <db>nor this</db>\n</server>\n";
        assert_eq!(
            database(x).unwrap(),
            Database {
                host: "dbhost".into(),
                port: 3306,
                user: "me".into(),
                pass: "secret".into(),
                db: "peq".into()
            }
        );
        // the Perl's defaults, and its refusal of an empty value
        assert_eq!(database("<server></server>").unwrap().db, "eq");
        assert!(database("<database>\n<db></db>\n</database>").is_err());
    }

    #[test]
    fn replace_statement_as_the_perl_builds_it() {
        let cols: Vec<String> = ["id", "name", "a", "b"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let sql = |line: &[u8]| {
            String::from_utf8(replace_statement("spells_new", &cols, line).0).unwrap()
        };
        assert_eq!(
            sql(b"3^Summon Corpse^1^2\n"),
            "REPLACE INTO spells_new (`id`,`name`,`a`,`b`) VALUES ('3','Summon Corpse','1','2')"
        );
        // a quote is escaped; the empty fields at the end of a line give up their columns
        assert_eq!(
            sql(b"4^Ro's Fire^^\n"),
            "REPLACE INTO spells_new (`id`,`name`) VALUES ('4','Ro\\'s Fire')"
        );
        // an empty field in the middle stays; a line with more fields than columns loses the last ones
        assert_eq!(
            sql(b"5^^1^2^9^9"),
            "REPLACE INTO spells_new (`id`,`name`,`a`,`b`) VALUES ('5','','1','2')"
        );
        assert_eq!(sql(b"\n"), "REPLACE INTO spells_new (``) VALUES ('')");
        // a carriage return is not a line break to chomp
        assert_eq!(
            sql(b"6^x\r\n"),
            "REPLACE INTO spells_new (`id`,`name`) VALUES ('6','x\r')"
        );
    }

    #[test]
    fn percent_d() {
        assert_eq!(perl_int(b"12"), 12);
        assert_eq!(perl_int(b" 7x"), 7);
        assert_eq!(perl_int(b"x"), 0);
        assert_eq!(perl_int(b""), 0);
    }
}
