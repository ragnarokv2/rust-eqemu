//! `eq-sqlcheck --db mysql://user:pass@host:port/schema --list FILE [--fragments FILE] [--write|--accept] DIR...`
//!
//! Every SQL statement written in the Rust source under `DIR` is sent to the database with PREPARE, which
//! parses it and resolves its tables and columns without running it. What fails, and what cannot be read,
//! must stand in the list file, which may only shrink. Use a scratch database: nothing here writes, but the
//! account needs no more than that schema.
//!
//! The schema the list was made against, and the commands of CI, are the step "SQL statements against the schema"
//! of `.github/workflows/acceptance.yml`: the PEQ dump, `database:updates`, then `bot_scratch.sql` and
//! `merc_scratch.sql` of `crates/eq-db-repos`. Columns read into a Rust type that cannot hold them are not checked.

mod check;
mod scan;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if dir.is_file() {
        out.push(dir.to_path_buf());
        return Ok(());
    }
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() && name != "target" && !name.starts_with('.') {
            rust_files(&p, out)?;
        } else if name.ends_with(".rs") {
            out.push(p);
        }
    }
    Ok(())
}

fn read_pairs(path: &str) -> Result<scan::Fragments, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(text
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect())
}

/// The statements, and the file and line of each call that takes one built elsewhere.
type Read = (Vec<scan::Stmt>, Vec<(String, usize)>);

pub fn statements(dirs: &[String], fragments: &scan::Fragments) -> Result<Read, String> {
    let mut paths = Vec::new();
    for d in dirs {
        rust_files(Path::new(d), &mut paths).map_err(|e| format!("{d}: {e}"))?;
    }
    paths.sort();
    let mut files = Vec::new();
    let mut global: HashMap<String, Option<String>> = HashMap::new();
    for p in paths {
        let path = p.to_string_lossy().replace('\\', "/");
        // the checker's own tests hold the mistakes it is proven on
        if path.contains("eq-sqlcheck/") {
            continue;
        }
        let src = std::fs::read_to_string(&p).map_err(|e| format!("{path}: {e}"))?;
        let file = scan::scan(&src).map_err(|e| format!("{path}: {e}"))?;
        for (name, value) in file.exports() {
            global
                .entry(name.clone())
                .and_modify(|v| {
                    if v.as_ref() != Some(&value) {
                        *v = None;
                    }
                })
                .or_insert(Some(value));
        }
        files.push((path, src, file));
    }
    let mut entities = HashMap::new();
    for (_, src, _) in &files {
        entities.extend(scan::entity(src));
    }
    let mut out = Vec::new();
    let mut dynamic = Vec::new();
    for (path, src, file) in &files {
        let test_file = path.contains("/tests/")
            || path.ends_with("tests.rs")
            || path.contains("/itest")
            || path.contains("/eq-bot/");
        let names = scan::Names {
            path,
            file,
            global: &global,
            fragments,
            entities: &entities,
        };
        let mut found = file.statements(path, test_file, &names);
        // they run once, against the schema of their time; `database:updates` executes the new ones
        if path.ends_with("eq-db-update/src/manifest.rs") {
            for s in &mut found {
                s.unread = Some("database update script".to_string());
            }
        }
        out.extend(found);
        if let Some(sql) = scan::repository(src) {
            out.push(scan::Stmt {
                file: path.clone(),
                line: 1,
                sql,
                bound: Some(0),
                partial: Vec::new(),
                unread: None,
                guessed: false,
                test: false,
            });
        }
        dynamic.extend(file.dynamic.iter().map(|&l| (path.clone(), l)));
    }
    Ok((out, dynamic))
}

/// `kind<TAB>file<TAB>what` lines, counted.
fn counted<'a>(lines: impl Iterator<Item = &'a str>) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for l in lines.filter(|l| !l.starts_with('#') && !l.is_empty()) {
        *out.entry(l.to_string()).or_insert(0) += 1;
    }
    out
}

/// How many of each `kind<TAB>file` the lines hold.
fn per_file(lines: &BTreeMap<String, usize>) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for (l, n) in lines {
        let key: Vec<&str> = l.splitn(3, '\t').take(2).collect();
        *out.entry(key.join("\t")).or_insert(0) += n;
    }
    out
}

const HEADER: &str = "# What eq-sqlcheck could not check, or found and was accepted. This list may only shrink: fix the statement, or
# add the line with --accept and say why in the commit. Rewrite after a fix with --write.
";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("eq-sqlcheck: {e}");
            ExitCode::from(2)
        }
    }
}

async fn run() -> Result<bool, String> {
    let (mut db, mut list, mut fragments) = (None, None, None);
    let (mut write, mut accept, mut dirs) = (false, false, Vec::new());
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--db" => db = args.next(),
            "--list" => list = args.next(),
            "--fragments" => fragments = args.next(),
            "--write" => write = true,
            "--accept" => accept = true,
            _ if a.starts_with('-') => return Err(format!("unknown option {a}")),
            _ => dirs.push(a),
        }
    }
    let (Some(db), Some(list)) = (db, list) else {
        return Err("needs --db URL, --list FILE and at least one directory".into());
    };
    if dirs.is_empty() {
        return Err("no directory given".into());
    }
    let fragments = match fragments {
        Some(f) => read_pairs(&f)?,
        None => scan::Fragments::new(),
    };
    let (statements, dynamic) = statements(&dirs, &fragments)?;
    let report = check::check(&db, statements, dynamic).await?;
    print!("{}", report.summary());

    let now = counted(report.problems.iter().map(|p| p.line.as_str()));
    let old_text = match std::fs::read_to_string(&list) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && accept => String::new(),
        Err(e) => return Err(format!("{list}: {e}")),
    };
    let old = counted(old_text.lines());
    let new: Vec<&check::Problem> = report
        .problems
        .iter()
        .filter(|p| now[&p.line] > old.get(&p.line).copied().unwrap_or(0))
        .collect();
    // a statement that was only edited keeps its file's count
    let (now_files, old_files) = (per_file(&now), per_file(&old));
    let worse = now_files
        .iter()
        .any(|(k, n)| *n > old_files.get(k).copied().unwrap_or(0));
    if accept || (write && !worse) {
        let mut text = HEADER.to_string();
        for (line, n) in &now {
            for _ in 0..*n {
                text += line;
                text += "\n";
            }
        }
        std::fs::write(&list, text).map_err(|e| format!("{list}: {e}"))?;
        println!("wrote {list}");
        return Ok(true);
    }
    for p in &new {
        println!("{}:{}: {}\n    {}", p.file, p.at, p.why, p.sql);
    }
    let gone: usize = old
        .iter()
        .map(|(l, n)| n.saturating_sub(now.get(l).copied().unwrap_or(0)))
        .sum();
    if gone > 0 && new.is_empty() {
        println!("{gone} lines of {list} no longer apply: rewrite it with --write");
    }
    if !new.is_empty() {
        println!("{} not in {list}", new.len());
    }
    Ok(new.is_empty())
}
