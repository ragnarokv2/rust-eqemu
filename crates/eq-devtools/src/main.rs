//! `eq-devtools <tool> [arguments]`: see `TOOLS`.

use eq_devtools::{oplist, spells};
use std::io::{Read as _, Write as _};

/// (sub command, the upstream file it replaces, what it does)
const TOOLS: &[(&str, &str, &str)] = &[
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
        "export-spells",
        "utils/scripts/export_spells.pl",
        "[-c config] [-t table] [-i column] [-s path] [-o]: the spells table to a spells_us.txt",
    ),
    (
        "import-spells",
        "utils/scripts/import_spells.pl",
        "[-c config] [-s path] [-t table] [-d]: a spells_us.txt into the spells table",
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
        "export-spells" => export_spells(rest).await,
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
