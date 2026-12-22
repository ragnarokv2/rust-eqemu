//! `eq-devtools <tool> [arguments]`: see `TOOLS`.

use eq_devtools::{
    client_files, combat, content_audit, crashes, floor, oplist, showeq, spells, xmltojson,
};
use std::io::{Read as _, Write as _};

/// (sub command, the upstream file it replaces, what it does)
const TOOLS: &[(&str, &str, &str)] = &[
    (
        "content-audit",
        "no upstream tool",
        "[-c config] [-m maps] [-f text|csv|json] [-s error|warning|none]: broken content of the database and its maps (docs/content-audit.md)",
    ),
    (
        "combat-sim",
        "utils/combat-sim",
        "<offense> <mitigation> [rounds, 10000 without]: how often each roll D1..D20 comes up",
    ),
    (
        "conf-to-oplist",
        "utils/scripts/opcode_scripts/conf_to_oplist.pl",
        "rewrites opcodelist.txt with the names patch_OLD.conf has for its numbers (both in the current folder)",
    ),
    (
        "oplist-to-conf",
        "utils/scripts/opcode_scripts/oplist_to_conf.pl",
        "writes patch_NEW.conf: patch_OLD.conf with the numbers opcodelist.txt has for its names",
    ),
    (
        "struct-fields",
        "utils/scripts/struct_fields.sh",
        "stdin to stdout: a line with a struct member becomes <tab>OUT(member);",
    ),
    (
        "export-client-files",
        "client_files/export (export_client_files)",
        "[spells|skills|basedata|dbstr]: spells_us.txt, SkillCaps.txt, BaseData.txt, dbstr_us.txt to export/ (all without a type), from the eqemu_config.json of the current folder",
    ),
    (
        "import-client-files",
        "client_files/import (import_client_files)",
        "spells_us.txt, SkillCaps.txt, BaseData.txt, dbstr_us.txt of import/ into their tables (each emptied first), with the eqemu_config.json of the current folder",
    ),
    (
        "export-spells",
        "utils/scripts/export_spells.pl",
        "[-c config] [-t table] [-i column] [-s path] [-o]: the spells table to a spells_us.txt",
    ),
    (
        "import-spells",
        "utils/scripts/import_spells.pl",
        "[-c config] [-s path] [-t table] [-d]: a spells_us.txt into the spells table",
    ),
    (
        "import-13th-floor",
        "utils/scripts/import_13th_floor.pl",
        "the items of items.txt (current folder) into items_new, a copy of the items table of eqemu_config.json; writes missing_item_fields.txt",
    ),
    (
        "parse-crashes",
        "utils/scripts/parse_crashes.pl",
        "the crash logs of logs/ (names with crash_zone), one block per different crash with its count",
    ),
    (
        "import-showeq",
        "utils/scripts/import_showeq",
        "<date> <patch file>: the patch file on stdout with the numbers worldopcodes.xml and zoneopcodes.xml (current folder) carry for that date",
    ),
    (
        "xmltojson",
        "utils/xmltojson",
        "writes eqemu_config.json from the eqemu_config.xml of the current folder",
    ),
];

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(1);
}

fn read(path: &str) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|_| die("Failed to open file"))
}

/// Perl's `getopts`: `flags` take no value, `valued` take the next argument (or the rest of this one).
fn getopts(args: &[String], flags: &str, valued: &str) -> std::collections::HashMap<char, String> {
    let mut out = std::collections::HashMap::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let Some(body) = a.strip_prefix('-').filter(|b| !b.is_empty()) else {
            break;
        };
        for (at, c) in body.char_indices() {
            if valued.contains(c) {
                let rest = &body[at + c.len_utf8()..];
                if rest.is_empty() {
                    i += 1;
                    out.insert(c, args.get(i).cloned().unwrap_or_default());
                } else {
                    out.insert(c, rest.to_string());
                }
                break;
            } else if flags.contains(c) {
                out.insert(c, "1".to_string());
            } else {
                eprintln!("Unknown option: {c}");
            }
        }
        i += 1;
    }
    out
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(tool) = args.first() else {
        println!("usage: eq-devtools <tool> [arguments]\n");
        for (name, upstream, what) in TOOLS {
            println!("  {name}\n      {what}\n      ({upstream})");
        }
        return;
    };
    let rest = &args[1..];
    match tool.as_str() {
        "combat-sim" => {
            let number = |i: usize| -> Option<f64> {
                let n = rest.get(i)?.parse::<f64>().ok()?;
                n.is_finite().then_some(n)
            };
            let (Some(offense), Some(mitigation)) = (number(0), number(1)) else {
                die("usage: eq-devtools combat-sim <offense> <mitigation> [rounds]");
            };
            let rounds = match rest.get(2) {
                None => 10_000,
                Some(n) => n
                    .parse::<u64>()
                    .unwrap_or_else(|_| die("rounds must be a whole number")),
            };
            let (counts, none) = combat::run(offense, mitigation, rounds, rand::random::<f64>);
            print!("{}", combat::report(&counts, none));
        }
        "conf-to-oplist" => {
            let (list, patch) = (read("opcodelist.txt"), read("patch_OLD.conf"));
            std::fs::write("opcodelist.txt", oplist::conf_to_oplist(&list, &patch))
                .unwrap_or_else(|_| die("Failed to open file"));
        }
        "oplist-to-conf" => {
            let (list, patch) = (read("opcodelist.txt"), read("patch_OLD.conf"));
            std::fs::write("patch_NEW.conf", oplist::oplist_to_conf(&list, &patch))
                .unwrap_or_else(|_| die("Failed to open file"));
        }
        "struct-fields" => {
            let mut text = Vec::new();
            std::io::stdin()
                .read_to_end(&mut text)
                .unwrap_or_else(|e| die(&e.to_string()));
            let _ = std::io::stdout().write_all(&oplist::struct_fields(&text));
        }
        "import-13th-floor" => {
            let config = std::fs::read_to_string("eqemu_config.json")
                .unwrap_or_else(|_| die("cannot open file eqemu_config.json"));
            let d = spells::database(&config).unwrap_or_else(|e| die(&e));
            let mut conn = spells::connect(&d)
                .await
                .unwrap_or_else(|_| die("Cannot connect to MySql."));
            let text = std::fs::read("items.txt")
                .unwrap_or_else(|_| die("Unable to open itemfile: items.txt"));
            // the report is on disk before the merge runs in the Perl; here after it, with the same text
            let report = floor::import(&mut conn, "items.txt", &text, &mut std::io::stdout()).await;
            std::fs::write("missing_item_fields.txt", report)
                .unwrap_or_else(|_| die("Unable to open file: missing_item_fields.txt"));
            let _ = conn.disconnect().await;
        }
        "parse-crashes" => {
            let _ = std::io::stdout().write_all(&crashes::report(&crashes::folder(
                std::path::Path::new("logs"),
            )));
        }
        "import-showeq" => {
            let date = rest.first().map(String::as_str).unwrap_or("");
            let patch = rest.get(1).map(String::as_str).unwrap_or("");
            let open =
                |f: &str| std::fs::read(f).unwrap_or_else(|_| die(&format!("Unable to open {f}")));
            let (world, zone, patch) = (
                open("worldopcodes.xml"),
                open("zoneopcodes.xml"),
                open(patch),
            );
            let out = showeq::import(date, &world, &zone, &patch).unwrap_or_else(|e| die(&e));
            let _ = std::io::stdout().write_all(&out);
        }
        "xmltojson" => {
            // the Go prints its messages on stdout
            let fail = |msg: &str| -> ! {
                println!("{msg}");
                std::process::exit(1);
            };
            let xml = std::fs::read("eqemu_config.xml")
                .unwrap_or_else(|e| fail(&format!("Failed to open eqemu_config.xml: {e}")));
            let c = xmltojson::convert(&xml).unwrap_or_else(|e| fail(&e));
            if c.locked {
                println!("Locked!");
            }
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o744);
            o.open("eqemu_config.json")
                .and_then(|mut f| f.write_all(c.json.as_bytes()))
                .unwrap_or_else(|e| fail(&format!("Failed to write eqemu_config.json: {e}")));
        }
        "export-client-files" => {
            let (_, mut conn) = database("eqemu_config.json").await;
            let mut content = content_database("eqemu_config.json").await;
            let kind = rest.first().map_or("", String::as_str);
            for l in
                client_files::export(&mut conn, &mut content, std::path::Path::new("."), kind).await
            {
                println!("{l}");
            }
            let _ = conn.disconnect().await;
        }
        "import-client-files" => {
            let (_, mut conn) = database("eqemu_config.json").await;
            let mut content = content_database("eqemu_config.json").await;
            for l in client_files::import(&mut conn, &mut content, std::path::Path::new(".")).await
            {
                println!("{l}");
            }
            let _ = conn.disconnect().await;
        }
        "export-spells" => export_spells(rest).await,
        "content-audit" => audit_content(rest).await,
        "import-spells" => import_spells(rest).await,
        other => die(&format!("eq-devtools: no tool named {other}")),
    }
}

async fn database(conf: &str) -> (spells::Database, mysql_async::Conn) {
    let text = std::fs::read_to_string(conf)
        .unwrap_or_else(|_| die(&format!("Unable to open config: {conf}")));
    let d = spells::database(&text).unwrap_or_else(|e| die(&e));
    let conn = spells::connect(&d).await.unwrap_or_else(|e| die(&e));
    (d, conn)
}

/// The content database's connection when the config has one (`content_db.Connect`); it must
/// connect, as in the C++.
async fn content_database(conf: &str) -> Option<mysql_async::Conn> {
    let text = std::fs::read_to_string(conf).ok()?;
    let d = client_files::content_database(&text)?;
    Some(
        spells::connect(&d)
            .await
            .unwrap_or_else(|_| die("Unable to connect to the content database")),
    )
}

async fn export_spells(args: &[String]) {
    let o = getopts(args, "oh", "ctis");
    let get = |c: char, d: &str| {
        o.get(&c)
            .filter(|v| !v.is_empty() && *v != "0")
            .cloned()
            .unwrap_or(d.to_string())
    };
    let (conf, table, id, spellf) = (
        get('c', "eqemu_config.json"),
        get('t', "spells_new"),
        get('i', "id"),
        get('s', "spells_us.txt"),
    );
    if o.contains_key(&'h') {
        println!(
            "\nUsage: eq-devtools export-spells [-c path] [-t table] [-i column] [-s path] [-o]"
        );
        println!("  -c path\tpath/to/eqemu_config.json. defaults to eqemu_config.json");
        println!("  -t table\ttable to load the spells from. defaults to spells_new");
        println!(
            "  -i column\tname of the column in the database table to order by. defaults to id"
        );
        println!("  -s path\tpath/to/export/spells_us.txt. defaults to spells_us.txt");
        println!("  -o\t\toverwrite spells_us.txt if it exists\n");
        return;
    }
    // the database first, "before we waste time loading the spells file"
    let (_, mut conn) = database(&conf).await;
    if std::path::Path::new(&spellf).exists() && !o.contains_key(&'o') {
        die(&format!(
            "'{spellf}' already exists; Use -o if you want to overwrite"
        ));
    }
    let file = std::fs::File::create(&spellf)
        .unwrap_or_else(|_| die(&format!("Unable to open spell file for export: {spellf}")));
    let mut out = std::io::BufWriter::new(file);
    let s = spells::export(&mut conn, &table, &id, &mut out, &mut std::io::stdout())
        .await
        .unwrap_or_else(|e| die(&e));
    out.flush().unwrap_or_else(|e| die(&e.to_string()));
    println!("Spells Exported: {}                            ", s.spells);
    println!("Highest ID: {}\n", String::from_utf8_lossy(&s.high_id));
    let _ = conn.disconnect().await;
}

async fn import_spells(args: &[String]) {
    use mysql_async::prelude::Queryable;
    let o = getopts(args, "dh", "cst");
    let get = |c: char, d: &str| {
        o.get(&c)
            .filter(|v| !v.is_empty() && *v != "0")
            .cloned()
            .unwrap_or(d.to_string())
    };
    let (conf, spellf, table) = (
        get('c', "eqemu_config.json"),
        get('s', "spells_us.txt"),
        get('t', "spells_new"),
    );
    if o.contains_key(&'h') {
        println!("\nUsage: eq-devtools import-spells [-c path] [-s path] [-t table] [-d]");
        println!("  -c path\tpath/to/eqemu_config.json. defaults to eqemu_config.json");
        println!("  -s path\tpath/to/spells_us.txt. defaults to spells_us.txt");
        println!("  -t table\ttable to load the spells into. defaults to spells_new");
        println!("  -d\t\terase all spells from the database first\n");
        return;
    }
    let (d, mut conn) = database(&conf).await;
    let columns = spells::columns(&mut conn, &d.db, &table)
        .await
        .unwrap_or_else(|e| die(&e));
    if o.contains_key(&'d') {
        println!("Are you sure you want to erase all spells from the '{table}' table?");
        print!("y/N ? ");
        let _ = std::io::stdout().flush();
        let mut confirm = String::new();
        let _ = std::io::stdin().read_line(&mut confirm);
        if confirm.starts_with(['y', 'Y']) {
            print!("Deleting spells from the '{table}' table... ");
            if let Err(e) = conn.query_drop(format!("DELETE from {table}")).await {
                eprintln!("{e}");
            }
            println!("Done.\n");
        } else {
            println!("\nSkipping erasing spells from the '{table}' table\n");
        }
    }
    let text =
        std::fs::read(&spellf).unwrap_or_else(|_| die(&format!("Unable to open spells: {spellf}")));
    let s = spells::import(&mut conn, &table, &columns, &text, &mut std::io::stdout()).await;
    println!(
        "Spells Loaded: {} of {}                     ",
        s.loaded, s.spells
    );
    println!("Highest ID: {}\n", String::from_utf8_lossy(&s.high_id));
    let _ = conn.disconnect().await;
}

/// Exit code 0: nothing at or above `-s`; 1: something is; 2: the audit is not complete.
async fn audit_content(args: &[String]) {
    use content_audit::Severity;
    use mysql_async::prelude::Queryable;
    let fail = |msg: &str| -> ! {
        eprintln!("content-audit: {msg}");
        std::process::exit(2);
    };
    let o = getopts(args, "h", "cmfs");
    let get = |c: char, d: &str| o.get(&c).cloned().unwrap_or(d.to_string());
    if o.contains_key(&'h') {
        println!(
            "usage: eq-devtools content-audit [-c eqemu_config.json] [-m maps] [-f text|csv|json] [-s error|warning|none]"
        );
        return;
    }
    let format = get('f', "text");
    if !["text", "csv", "json"].contains(&format.as_str()) {
        fail("-f takes text, csv or json");
    }
    let fail_on = match get('s', "error").as_str() {
        "error" => Some(Severity::Error),
        "warning" => Some(Severity::Warning),
        "none" => None,
        _ => fail("-s takes error, warning or none"),
    };
    let conf = get('c', "eqemu_config.json");
    let text = std::fs::read_to_string(&conf).unwrap_or_else(|e| fail(&format!("{conf}: {e}")));
    // content tables are on the content database when the config has one
    let d = client_files::content_database(&text)
        .map_or_else(|| spells::database(&text), Ok)
        .unwrap_or_else(|e| fail(&e));
    let maps = match o.get(&'m') {
        Some(m) if std::path::Path::new(m).join("base").is_dir() => {
            Some(std::path::PathBuf::from(m))
        }
        Some(m) => fail(&format!("{m} has no base/ folder of .map files")),
        // beside the config, as the server finds them
        None => ["maps", "Maps"]
            .into_iter()
            .map(|n| std::path::Path::new(&conf).with_file_name(n))
            .find(|p| p.join("base").is_dir()),
    };
    let mut conn = spells::connect(&d).await.unwrap_or_else(|e| fail(&e));
    conn.query_drop("SET SESSION TRANSACTION READ ONLY")
        .await
        .unwrap_or_else(|e| fail(&e.to_string()));
    let r = content_audit::audit(&mut conn, maps.as_deref()).await;
    let _ = conn.disconnect().await;

    let (body, summary) = match format.as_str() {
        "csv" => (content_audit::csv(&r), content_audit::summary(&r)),
        "json" => (content_audit::json(&r), content_audit::summary(&r)),
        _ => (
            content_audit::text(&r) + &content_audit::summary(&r),
            String::new(),
        ),
    };
    // a reader that closes the pipe early (head) is not an error
    let _ = std::io::stdout().write_all(body.as_bytes());
    eprint!("{summary}");
    // no maps folder is a choice; any other skip means the audit is not complete
    if r.skipped.iter().any(|s| s != "geometry: no maps folder") {
        std::process::exit(2);
    }
    if fail_on.is_some_and(|min| r.findings.iter().any(|f| f.severity >= min)) {
        std::process::exit(1);
    }
}
