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
    // nothing found is a broken scan or a wrong directory, and would pass every list
    if out.is_empty() {
        return Err(format!("no statement found under {}", dirs.join(" ")));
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

/// What a line says apart from its file. The number of a `dynamic` call is only its place in that file.
fn without_file(line: &str) -> String {
    let mut f = line.splitn(3, '\t');
    match (f.next(), f.nth(1)) {
        (Some("dynamic"), _) => "dynamic".to_string(),
        (kind, what) => format!("{kind:?}\t{what:?}"),
    }
}

/// `old` with each line that left one file and turned up in another (a move or a split) under its new name.
fn follow_moves(
    mut old: BTreeMap<String, usize>,
    now: &BTreeMap<String, usize>,
) -> BTreeMap<String, usize> {
    let mut left: HashMap<String, Vec<String>> = HashMap::new();
    for (l, n) in &old {
        for _ in now.get(l).copied().unwrap_or(0)..*n {
            left.entry(without_file(l)).or_default().push(l.clone());
        }
    }
    for (l, n) in now {
        for _ in old.get(l).copied().unwrap_or(0)..*n {
            let Some(from) = left.get_mut(&without_file(l)).and_then(Vec::pop) else {
                break;
            };
            if let Some(c) = old.get_mut(&from) {
                *c -= 1;
            }
            *old.entry(l.clone()).or_insert(0) += 1;
        }
    }
    old
}

/// How many lines of the list nothing gives any more.
fn gone(old: &BTreeMap<String, usize>, now: &BTreeMap<String, usize>) -> usize {
    old.iter()
        .map(|(l, n)| n.saturating_sub(now.get(l).copied().unwrap_or(0)))
        .sum()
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
    let old = follow_moves(counted(old_text.lines()), &now);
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
    let gone = gone(&old, &now);
    if gone > 0 {
        println!("{gone} lines of {list} no longer apply: rewrite it with --write");
    }
    if !new.is_empty() {
        println!("{} not in {list}", new.len());
        println!(
            "fix the statement, or run again with --accept and give the reason in the commit. \
             The database to check against: the step \"SQL statements against the schema\" of .github/workflows/acceptance.yml"
        );
    }
    // 1054: unknown column; 1146: unknown table
    if new
        .iter()
        .any(|p| p.why.starts_with("1054 ") || p.why.starts_with("1146 "))
    {
        println!(
            "an unknown column or table can also come from the database: the PEQ dump is new every week, so this can fail without a commit"
        );
    }
    Ok(new.is_empty() && gone == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scan_that_finds_nothing_fails() {
        let dir = std::env::temp_dir().join(format!("eq-sqlcheck-none-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.rs"), "fn a() {}").unwrap();
        let found = statements(
            &[dir.to_string_lossy().into_owned()],
            &scan::Fragments::new(),
        );
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(found.is_err());
    }

    #[test]
    fn a_fixed_line_is_gone_and_a_moved_one_is_not() {
        let old = counted(["error\ta.rs\tx", "dynamic\ta.rs\tcall 2"].into_iter());
        let moved = counted(["error\tb.rs\tx", "dynamic\tb.rs\tcall 1"].into_iter());
        assert_eq!(follow_moves(old.clone(), &moved), {
            let mut m = moved.clone();
            m.insert("error\ta.rs\tx".into(), 0);
            m.insert("dynamic\ta.rs\tcall 2".into(), 0);
            m
        });
        assert_eq!(gone(&follow_moves(old.clone(), &moved), &moved), 0);
        let fixed = counted(["dynamic\ta.rs\tcall 2"].into_iter());
        assert_eq!(gone(&follow_moves(old, &fixed), &fixed), 1);
    }
}
