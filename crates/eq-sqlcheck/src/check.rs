//! PREPARE of each statement, and what the schema says about its INSERTs.

use std::collections::HashMap;

use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Opts};
use regex::Regex;

use crate::scan::Stmt;

pub struct Problem {
    /// the line of the list file
    pub line: String,
    pub file: String,
    pub at: usize,
    pub why: String,
    pub sql: String,
}

#[derive(Default)]
pub struct Report {
    /// [source, tests]: checked whole, checked in part, not checked, failed
    counts: [[usize; 4]; 2],
    dynamic: usize,
    pub problems: Vec<Problem>,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut out = String::new();
        for (name, [ok, part, not, bad]) in ["source", "tests"].iter().zip(self.counts) {
            out += &format!(
                "{name}: {} statements: {ok} checked, {part} in part, {not} not checked, {bad} failed\n",
                ok + part + not + bad
            );
        }
        out + &format!(
            "calls whose statement is built elsewhere: {}\n",
            self.dynamic
        )
    }
}

fn squash(sql: &str) -> String {
    sql.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn problem(s: &Stmt, kind: &str, why: String) -> Problem {
    let sql = squash(&s.sql);
    let short: String = sql.chars().take(100).collect();
    Problem {
        line: format!("{kind}\t{}\t{why}: {short}", s.file),
        file: s.file.clone(),
        at: s.line,
        why,
        sql,
    }
}

/// For each table: the columns an INSERT must name.
async fn required(conn: &mut Conn) -> Result<HashMap<String, Vec<String>>, String> {
    let rows: Vec<(String, String)> = conn
        .query(
            "SELECT TABLE_NAME, COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() \
             AND IS_NULLABLE = 'NO' AND COLUMN_DEFAULT IS NULL AND EXTRA NOT LIKE '%auto_increment%' \
             AND EXTRA NOT LIKE '%GENERATED%'",
        )
        .await
        .map_err(|e| e.to_string())?;
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for (t, c) in rows {
        out.entry(t.to_lowercase()).or_default().push(c);
    }
    Ok(out)
}

/// The NOT NULL columns without a default that an INSERT or REPLACE leaves out.
fn left_out(sql: &str, required: &HashMap<String, Vec<String>>) -> Vec<String> {
    let re = Regex::new(
        r"(?is)^\s*(?:INSERT|REPLACE)\s+(?:IGNORE\s+)?INTO\s+`?(\w+)`?\s*(?:\(([^)]*)\)|SET\s+(.*))",
    )
    .unwrap();
    let Some(c) = re.captures(sql) else {
        return Vec::new();
    };
    let Some(need) = required.get(&c[1].to_lowercase()) else {
        return Vec::new();
    };
    let named = c.get(2).or(c.get(3)).map_or("", |m| m.as_str());
    need.iter()
        .filter(|col| {
            !named
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|w| w.eq_ignore_ascii_case(col))
        })
        .cloned()
        .collect()
}

/// `zz_copy` for `CREATE TABLE zz_copy LIKE real`: the tests' copies are checked as the table they copy.
fn copies(statements: &[Stmt]) -> HashMap<(String, String), String> {
    let re = Regex::new(r"(?i)^\s*CREATE\s+(?:TEMPORARY\s+)?TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?`?(\w+)`?\s+LIKE\s+`?(\w+)`?")
        .unwrap();
    statements
        .iter()
        .filter_map(|s| {
            let c = re.captures(&s.sql)?;
            (c[1] != c[2]).then(|| ((s.file.clone(), c[1].to_string()), c[2].to_string()))
        })
        .collect()
}

pub async fn check(
    url: &str,
    statements: Vec<Stmt>,
    dynamic: Vec<(String, usize)>,
) -> Result<Report, String> {
    let opts = Opts::from_url(url).map_err(|e| e.to_string())?;
    // the list must not depend on what the scratch schema is called
    let schema = format!("'{}.", opts.db_name().unwrap_or(""));
    let mut conn = Conn::new(opts).await.map_err(|e| e.to_string())?;
    let required = required(&mut conn).await?;
    let copies = copies(&statements);
    let word = Regex::new(r"\w+").unwrap();
    let mut r = Report::default();
    for s in &statements {
        let t = usize::from(s.test);
        if let Some(why) = &s.unread {
            r.counts[t][2] += 1;
            r.problems.push(problem(s, "unread", why.clone()));
            continue;
        }
        let sql = word.replace_all(&s.sql, |c: &regex::Captures| {
            copies
                .get(&(s.file.clone(), c[0].to_string()))
                .cloned()
                .unwrap_or_else(|| c[0].to_string())
        });
        let params = match conn.prep(sql.as_ref()).await {
            Ok(st) => {
                let n = usize::from(st.num_params());
                conn.close(st).await.map_err(|e| e.to_string())?;
                n
            }
            Err(mysql_async::Error::Server(e)) => {
                // 1295: PREPARE does not take this kind of statement
                let guessed = s.guessed || !s.partial.is_empty();
                // a name made of the neutral value, or a test copy of a table under its own name
                let ours = e.code == 1295
                    || (e.code == 1064 && guessed)
                    || (e.code == 1066 && sql.trim_start().starts_with("CREATE"))
                    || (guessed
                        && ["'1'", "'11'", ".11'"]
                            .iter()
                            .any(|n| e.message.contains(n)));
                let kind = if ours { "unread" } else { "error" };
                r.counts[t][if ours { 2 } else { 3 }] += 1;
                let why = if ours {
                    "cannot be prepared as written".to_string()
                } else {
                    let msg = e
                        .message
                        .split(" for the right syntax")
                        .next()
                        .unwrap_or("");
                    format!("{} {}", e.code, msg.replace(&schema, "'"))
                };
                r.problems.push(problem(s, kind, why));
                continue;
            }
            Err(e) => return Err(format!("{}:{}: {e}", s.file, s.line)),
        };
        let mut failed = false;
        if let Some(n) = s.bound
            && n != params
        {
            failed = true;
            let why = format!("{params} parameters, the code binds {n}");
            r.problems.push(problem(s, "params", why));
        }
        let missing = left_out(&sql, &required);
        if !missing.is_empty() {
            failed = true;
            let why = format!("INSERT leaves out {}", missing.join(", "));
            r.problems.push(problem(s, "insert", why));
        }
        if failed {
            r.counts[t][3] += 1;
        } else if s.partial.is_empty() {
            r.counts[t][0] += 1;
        } else {
            r.counts[t][1] += 1;
            let why = format!("names from {} not checked", s.partial.join(" "));
            r.problems.push(problem(s, "part", why));
        }
    }
    let mut lines: HashMap<String, usize> = HashMap::new();
    for (file, at) in dynamic {
        r.dynamic += 1;
        let n = lines.entry(file.clone()).or_insert(0);
        *n += 1;
        r.problems.push(Problem {
            line: format!("dynamic\t{file}\tcall {n}"),
            file,
            at,
            why: "the statement is not written at this call".to_string(),
            sql: String::new(),
        });
    }
    Ok(r)
}
