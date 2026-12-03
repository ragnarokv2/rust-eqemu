//! The replacement ledger (docs/replacement-plan.md, section 3).
//!
//!   eq-ledger extract <upstream>   read the C++ tree, write docs/ledger/upstream/*.tsv
//!   eq-ledger write                read those files and the Rust source, write docs/ledger/
//!   eq-ledger check                fail when docs/ledger/ is not what `write` would produce, or
//!                                  when a count is worse than docs/ledger/ratchet.tsv allows
//!
//! Run from the repository root (or anywhere inside it).

mod ledger;
mod repo;
mod rs_lex;
mod upstream;

use ledger::{EXCLUDED, Inventory, MISSING, PRESENT, UNKNOWN};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn root() -> Result<PathBuf, String> {
    let mut d = std::env::current_dir().map_err(|e| e.to_string())?;
    loop {
        if d.join("Cargo.lock").exists() && d.join("crates").is_dir() {
            return Ok(d);
        }
        if !d.pop() {
            return Err("run eq-ledger inside the repository".into());
        }
    }
}

pub fn tsv(what: &str, columns: &[&str], rows: &[Vec<String>]) -> String {
    let mut s = format!("# {what}\n{}\n", columns.join("\t"));
    for r in rows {
        s.push_str(&r.join("\t"));
        s.push('\n');
    }
    s
}

fn extract(up: &Path) -> Result<(), String> {
    let root = root()?;
    let out = root.join("docs/ledger/upstream");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let commit = std::fs::read_to_string(up.join(".git/HEAD"))
        .ok()
        .and_then(|h| match h.trim().strip_prefix("ref: ") {
            Some(r) => std::fs::read_to_string(up.join(".git").join(r)).ok(),
            None => Some(h),
        })
        .map(|s| s.trim().to_string())
        .ok_or("the upstream folder has no .git/HEAD")?;
    for f in upstream::extract(up)? {
        let what = format!(
            "{}. Upstream EQEmu {commit}. Written by `eq-ledger extract`; do not edit.",
            f.what
        );
        std::fs::write(
            out.join(format!("{}.tsv", f.name)),
            tsv(&what, f.columns, &f.rows),
        )
        .map_err(|e| e.to_string())?;
        println!("{:>6}  {}", f.rows.len(), f.name);
    }
    Ok(())
}

/// The line of the README after which nothing is compared by `check`.
const UNCHECKED: &str = "## Counts that are not part of the check";

/// (file name under docs/ledger, content)
type Files = Vec<(String, String)>;

/// The generated files and the inventories they were written from.
fn generate(root: &Path) -> Result<(Files, Vec<Inventory>), String> {
    let repo = repo::Repo::load(root)?;
    let inv = ledger::build(root, &repo)?;
    let commit = ledger::upstream_commit(root)?;
    let mut files = Vec::new();
    for i in &inv {
        let rows: Vec<Vec<String>> = i
            .rows
            .iter()
            .map(|r| {
                vec![
                    r.unit.clone(),
                    r.state.to_string(),
                    r.rust.clone(),
                    r.bot.clone(),
                    r.note.clone(),
                ]
            })
            .collect();
        files.push((
            format!("{}.tsv", i.key),
            tsv(
                &format!(
                    "{}. Written by `eq-ledger write`; do not edit. See README.md.",
                    i.title
                ),
                &["unit", "state", "rust", "eq-bot", "note"],
                &rows,
            ),
        ));
    }
    files.push(("README.md".into(), readme(root, &inv, &commit)));
    Ok((files, inv))
}

fn readme(root: &Path, inv: &[Inventory], commit: &str) -> String {
    let mut s = String::new();
    s.push_str("# Replacement ledger\n\n");
    s.push_str(&format!(
        "Written by `cargo run -p eq-ledger -- write`; do not edit. One row per upstream unit, in one\n\
         file per inventory. Upstream is EQEmu {commit}; its inventories are the files of `upstream/`,\n\
         taken from the C++ tree by `eq-ledger extract`. The plan this belongs to is\n\
         `docs/replacement-plan.md` (section 3).\n\n"
    ));
    s.push_str("| Inventory | File | Upstream units | Excluded | In scope | Present | Missing | Unknown | In scope and not named by eq-bot |\n");
    s.push_str("|---|---|---:|---:|---:|---:|---:|---:|---:|\n");
    for i in inv {
        let ex = i.count(EXCLUDED);
        s.push_str(&format!(
            "| {} | `{}.tsv` | {} | {} | {} | {} | {} | {} | {} |\n",
            i.title,
            i.key,
            i.rows.len(),
            ex,
            i.rows.len() - ex,
            i.count(PRESENT),
            i.count(MISSING),
            i.count(UNKNOWN),
            if i.bot {
                i.no_bot().to_string()
            } else {
                "not counted".into()
            }
        ));
    }
    s.push_str(
        "\n## States\n\n\
         - `present`: the Rust source has the unit by the test written under the inventory below. It is a\n  \
           test of names and numbers. It does not say that the Rust code behaves like the C++. In the\n  \
           function inventory it means only that a Rust file cites the function's name.\n\
         - `missing`: that test found nothing.\n\
         - `unknown`: only in the function inventory: no Rust file cites the function.\n\
         - `excluded`: out by a scope decision of `docs/replacement-plan.md` section 2 (`S1` .. `S6b`), or for\n  \
           the reason written in the row.\n\n\
         The states above `present` in the plan (`tested`, `oracle`, `differential`, `live`) are not assigned\n\
         by this tool yet. The last column of the table is the count for gate G7: rows in scope that no file\n\
         of `crates/eq-bot` names.\n\n\
         ## The check\n\n\
         `cargo run -p eq-ledger -- check` runs in CI. It fails when a file here is not what `write` produces\n\
         from the current source (run `write` and commit the result), and when a count of `missing`,\n\
         `unknown` or \"not named by eq-bot\" is higher than its line in `ratchet.tsv`. `write` lowers the\n\
         numbers of `ratchet.tsv` and never raises them: a count may only get worse by editing that file by\n\
         hand, in the same commit.\n\n\
         `evidence.tsv` is the one file here that is written by hand: `inventory`, `unit`, `present` or\n\
         `excluded`, a path, a text. For `present` the path must exist and contain the text; for `excluded`\n\
         the text is the reason. An entry applies only to a row the scan left `missing` or `unknown`.\n\n\
         ## How each inventory is counted\n",
    );
    for i in inv {
        s.push_str(&format!(
            "\n### {} (`{}.tsv`)\n\n{}\n",
            i.title, i.key, i.how
        ));
        if i.key == "zone-client-opcodes" {
            // what upstream gives for sending the opcodes no eq-bot file names
            let open: Vec<&ledger::Row> = i
                .rows
                .iter()
                .filter(|r| r.state != EXCLUDED && r.bot.is_empty())
                .collect();
            let (cannot, can): (Vec<&ledger::Row>, Vec<&ledger::Row>) = open
                .iter()
                .partition(|r| r.note.contains(ledger::NO_ROF2_NUMBER));
            let with = |phrase: &str| can.iter().filter(|r| r.note.contains(phrase)).count();
            s.push_str(&format!(
                "\nOf the {} rows in scope that no eq-bot file names, {} have a RoF2 number and {} have none. Of the {} with a number: {} are decoded by the RoF2 patch, the upstream handler of {} tests the packet's size and that of {} reads nothing from the packet.\n",
                open.len(),
                can.len(),
                cannot.len(),
                can.len(),
                with(ledger::ROF2_DECODE),
                with(ledger::SIZE_CHECK),
                with(ledger::READS_NOTHING),
            ));
        }
        if i.key == "world-client-opcodes" {
            let open: Vec<&ledger::Row> = i
                .rows
                .iter()
                .filter(|r| r.state != EXCLUDED && r.bot.is_empty())
                .collect();
            let cannot = open
                .iter()
                .filter(|r| r.note.contains(ledger::NO_ROF2_NUMBER))
                .count();
            s.push_str(&format!(
                "\nOf the {} rows in scope that no eq-bot file names, {} have a RoF2 number and {} have none.\n",
                open.len(),
                open.len() - cannot,
                cannot,
            ));
        }
        let mut why: BTreeMap<&str, usize> = BTreeMap::new();
        for r in i.rows.iter().filter(|r| r.state == EXCLUDED) {
            *why.entry(r.rust.as_str()).or_default() += 1;
        }
        if !why.is_empty() {
            let list: Vec<String> = why.iter().map(|(w, n)| format!("{w}: {n}")).collect();
            s.push_str(&format!("\nExcluded: {}.\n", list.join("; ")));
        }
        let missing: Vec<&str> = i
            .rows
            .iter()
            .filter(|r| r.state == MISSING)
            .map(|r| r.unit.as_str())
            .collect();
        if !missing.is_empty() && missing.len() <= 40 {
            s.push_str(&format!(
                "\nMissing ({}): {}.\n",
                missing.len(),
                missing
                    .iter()
                    .map(|m| format!("`{m}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        } else if !missing.is_empty() {
            // by the first word of the unit when the units have one in common (a class, a program, a category)
            let mut by: BTreeMap<String, usize> = BTreeMap::new();
            for m in &missing {
                let k = m.split([':', '.', ' ']).next().unwrap_or("").to_string();
                *by.entry(k).or_default() += 1;
            }
            if by.len() <= 60 && by.len() < missing.len() / 2 {
                let mut v: Vec<(String, usize)> = by.into_iter().collect();
                v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                let list: Vec<String> = v.iter().map(|(k, n)| format!("{k} {n}")).collect();
                s.push_str(&format!(
                    "\nMissing ({}), by the first word of the unit: {}.\n",
                    missing.len(),
                    list.join(", ")
                ));
            } else {
                s.push_str(&format!(
                    "\nMissing: {} rows, listed in the file.\n",
                    missing.len()
                ));
            }
        }
    }
    s.push_str(&format!("\n{UNCHECKED}\n\n"));
    let status = std::fs::read(root.join("PORTING_STATUS.md"))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let count = |needle: &str| status.lines().filter(|l| l.contains(needle)).count();
    s.push_str(&format!(
        "Lines of `PORTING_STATUS.md` that contain \"not ported\": {}; \"not live-tested\": {}. These are\n\
         written here by `write` and are not compared by `check`, so an edit of that file does not make the\n\
         ledger stale.\n",
        count("not ported"),
        count("not live-tested")
    ));
    s
}

type Ratchet = BTreeMap<String, [usize; 3]>;

fn current(inv: &[Inventory]) -> Ratchet {
    inv.iter()
        .map(|i| {
            (
                i.key.to_string(),
                [
                    i.count(MISSING),
                    i.count(UNKNOWN),
                    if i.bot { i.no_bot() } else { 0 },
                ],
            )
        })
        .collect()
}

fn read_ratchet(dir: &Path) -> Result<Option<Ratchet>, String> {
    let Ok(s) = std::fs::read_to_string(dir.join("ratchet.tsv")) else {
        return Ok(None);
    };
    let mut m = Ratchet::new();
    for l in s.lines().skip(2) {
        let c: Vec<&str> = l.split('\t').collect();
        let n = |i: usize| -> Result<usize, String> {
            c.get(i)
                .and_then(|x| x.trim().parse().ok())
                .ok_or_else(|| format!("docs/ledger/ratchet.tsv: bad line \"{l}\""))
        };
        m.insert(c[0].to_string(), [n(1)?, n(2)?, n(3)?]);
    }
    Ok(Some(m))
}

fn ratchet_text(r: &Ratchet, order: &[Inventory]) -> String {
    let rows: Vec<Vec<String>> = order
        .iter()
        .filter_map(|i| {
            r.get(i.key).map(|v| {
                vec![
                    i.key.to_string(),
                    v[0].to_string(),
                    v[1].to_string(),
                    v[2].to_string(),
                ]
            })
        })
        .collect();
    tsv(
        "The highest count `eq-ledger check` accepts for each inventory. `eq-ledger write` lowers a number when the count falls and never raises one; raise one by hand only to accept a count that got worse.",
        &["inventory", "missing", "unknown", "not named by eq-bot"],
        &rows,
    )
}

const COUNTS: [&str; 3] = ["missing", "unknown", "not named by eq-bot"];

/// The counts that are higher than the ratchet allows.
fn worse(cur: &Ratchet, allowed: &Ratchet) -> Vec<String> {
    let mut v = Vec::new();
    for (k, c) in cur {
        let Some(a) = allowed.get(k) else {
            v.push(format!("{k}: no line in ratchet.tsv"));
            continue;
        };
        for i in 0..3 {
            if c[i] > a[i] {
                v.push(format!(
                    "{k}: {} is {}, ratchet.tsv allows {}",
                    COUNTS[i], c[i], a[i]
                ));
            }
        }
    }
    v
}

fn write() -> Result<(), String> {
    let root = root()?;
    let dir = root.join("docs/ledger");
    let (files, inv) = generate(&root)?;
    for (name, text) in &files {
        std::fs::write(dir.join(name), text).map_err(|e| format!("{name}: {e}"))?;
    }
    let cur = current(&inv);
    let old = read_ratchet(&dir)?;
    let mut new = cur.clone();
    if let Some(old) = &old {
        for (k, v) in &mut new {
            if let Some(o) = old.get(k) {
                for i in 0..3 {
                    // a hand-raised number stays until the count falls below it
                    v[i] = if v[i] > o[i] { o[i] } else { v[i] };
                }
            }
        }
    }
    std::fs::write(dir.join("ratchet.tsv"), ratchet_text(&new, &inv)).map_err(|e| e.to_string())?;
    println!(
        "{:<24}{:>8}{:>10}{:>9}{:>9}{:>9}{:>12}",
        "inventory", "units", "excluded", "present", "missing", "unknown", "no eq-bot"
    );
    for i in &inv {
        println!(
            "{:<24}{:>8}{:>10}{:>9}{:>9}{:>9}{:>12}",
            i.key,
            i.rows.len(),
            i.count(EXCLUDED),
            i.count(PRESENT),
            i.count(MISSING),
            i.count(UNKNOWN),
            if i.bot {
                i.no_bot().to_string()
            } else {
                "-".into()
            }
        );
    }
    let w = worse(&cur, &new);
    if !w.is_empty() {
        return Err(format!(
            "the ledger is written, and these counts are worse than docs/ledger/ratchet.tsv allows:\n  {}\nFix the regression, or raise the number in ratchet.tsv by hand to accept it.",
            w.join("\n  ")
        ));
    }
    Ok(())
}

fn check() -> Result<(), String> {
    let root = root()?;
    let dir = root.join("docs/ledger");
    let (files, inv) = generate(&root)?;
    let checked = |s: &str| -> String {
        let s = s.replace("\r\n", "\n");
        match s.find(UNCHECKED) {
            Some(i) => s[..i].to_string(),
            None => s,
        }
    };
    let mut stale = Vec::new();
    for (name, text) in &files {
        let disk = std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        if checked(&disk) != checked(text) {
            // the first rows that differ, to show what changed
            let (a, b) = (checked(&disk), checked(text));
            let old: std::collections::BTreeSet<&str> = a.lines().collect();
            let new: std::collections::BTreeSet<&str> = b.lines().collect();
            let mut lines = vec![format!("docs/ledger/{name}")];
            for l in new.difference(&old).take(5) {
                lines.push(format!("    now:       {l}"));
            }
            for l in old.difference(&new).take(5) {
                lines.push(format!("    committed: {l}"));
            }
            stale.push(lines.join("\n"));
        }
    }
    let mut errors = Vec::new();
    if !stale.is_empty() {
        errors.push(format!(
            "the committed ledger is not what the source gives. Run `cargo run -p eq-ledger -- write` and commit docs/ledger/.\n  {}",
            stale.join("\n  ")
        ));
    }
    match read_ratchet(&dir)? {
        None => errors.push("docs/ledger/ratchet.tsv is missing".into()),
        Some(allowed) => {
            let w = worse(&current(&inv), &allowed);
            if !w.is_empty() {
                errors.push(format!(
                    "a count got worse than docs/ledger/ratchet.tsv allows:\n  {}\nFix the regression, or raise the number in ratchet.tsv by hand to accept it.",
                    w.join("\n  ")
                ));
            }
        }
    }
    if errors.is_empty() {
        println!("the ledger is current and no count is worse than ratchet.tsv");
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("extract") if args.len() == 2 => extract(Path::new(&args[1])),
        Some("write") if args.len() == 1 => write(),
        Some("check") if args.len() == 1 => check(),
        _ => Err("usage: eq-ledger extract <upstream> | write | check".into()),
    };
    if let Err(e) = r {
        eprintln!("eq-ledger: {e}");
        std::process::exit(1);
    }
}
