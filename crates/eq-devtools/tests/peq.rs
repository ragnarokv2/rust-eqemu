//! export-spells and import-spells against a real database (the PEQ dump of the Acceptance runs). Skips
//! without EQEMU_SERVER_DIR, fails without it when EQEMU_REQUIRE_SERVER is set.
//!
//! Safety: the database of the config is only read. The import goes to a copy of the spells table in a
//! database of its own, `zz_eqdevtools<pid>`, dropped at the end.

use eq_devtools::spells;
use mysql_async::prelude::Queryable;
use std::process::Command;

fn server_dir() -> Option<String> {
    match std::env::var("EQEMU_SERVER_DIR") {
        Ok(d) => Some(d),
        Err(_) => {
            assert!(
                std::env::var_os("EQEMU_REQUIRE_SERVER").is_none(),
                "EQEMU_REQUIRE_SERVER is set and EQEMU_SERVER_DIR is not"
            );
            eprintln!("skipped: EQEMU_SERVER_DIR not set");
            None
        }
    }
}

#[tokio::test]
async fn the_spells_table_goes_out_and_comes_back_the_same() {
    let Some(dir) = server_dir() else { return };
    let conf = format!("{dir}/eqemu_config.json");
    let d = spells::database(&std::fs::read_to_string(&conf).unwrap()).unwrap();
    let mut conn = spells::connect(&d).await.unwrap();
    let scratch = format!("zz_eqdevtools{}", std::process::id());
    let copy = format!("{scratch}.spells_new");

    let rows: u64 = conn
        .query_first("SELECT COUNT(*) FROM spells_new")
        .await
        .unwrap()
        .unwrap();
    let columns = spells::columns(&mut conn, &d.db, "spells_new")
        .await
        .unwrap();
    assert!(
        rows > 0 && columns.len() > 2,
        "{rows} rows, {} columns",
        columns.len()
    );

    // out: one line per row, in id order, as many fields as the table has columns
    let mut file = Vec::new();
    let out = spells::export(
        &mut conn,
        "spells_new",
        "id",
        &mut file,
        &mut std::io::sink(),
    )
    .await
    .unwrap();
    assert_eq!(out.spells, rows);
    let lines = eq_devtools::oplist::lines(&file);
    assert_eq!(lines.len() as u64, rows);
    let high: Vec<u8> = conn
        .query_first::<u64, _>("SELECT MAX(id) FROM spells_new")
        .await
        .unwrap()
        .unwrap()
        .to_string()
        .into_bytes();
    assert_eq!(out.high_id, high);
    let mut last = -1i64;
    for l in &lines {
        assert_eq!(l.last(), Some(&b'\n'));
        let fields = l.split(|&b| b == b'^').count();
        assert_eq!(fields, columns.len(), "{}", String::from_utf8_lossy(l));
        let id: i64 = String::from_utf8_lossy(l.split(|&b| b == b'^').next().unwrap())
            .parse()
            .unwrap();
        assert!(id > last, "{id} after {last}");
        last = id;
    }

    // the program writes the same file, and does not write over one that is there without -o
    let exe = env!("CARGO_BIN_EXE_eq-devtools");
    let path =
        std::env::temp_dir().join(format!("eq-devtools-{}-spells_us.txt", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let run = |extra: &[&str]| {
        Command::new(exe)
            .args(["export-spells", "-c", &conf, "-s", path.to_str().unwrap()])
            .args(extra)
            .output()
            .unwrap()
    };
    let o = run(&[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        std::fs::read(&path).unwrap() == file,
        "the program's file differs from the library's"
    );
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        text.contains(&format!("Spells Exported: {rows} ")),
        "{}",
        &text[text.len().saturating_sub(200)..]
    );
    assert!(text.ends_with(&format!(
        "Highest ID: {}\n\n",
        String::from_utf8_lossy(&high)
    )));
    let o = run(&[]);
    assert!(!o.status.success());
    assert!(
        String::from_utf8_lossy(&o.stderr)
            .contains("already exists; Use -o if you want to overwrite")
    );
    std::fs::write(&path, b"x").unwrap();
    assert!(run(&["-o"]).status.success());
    assert!(std::fs::read(&path).unwrap() == file);
    std::fs::remove_file(&path).unwrap();

    // back: into an empty copy of the table
    conn.query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
        .await
        .unwrap();
    conn.query_drop(format!("CREATE DATABASE {scratch}"))
        .await
        .unwrap();
    conn.query_drop(format!("CREATE TABLE {copy} LIKE spells_new"))
        .await
        .unwrap();
    let result = async {
        let back = spells::import(&mut conn, &copy, &columns, &file, &mut std::io::sink()).await;
        assert_eq!((back.spells, back.loaded), (rows, rows));
        assert_eq!(back.high_id, high);
        let n: u64 = conn.query_first(format!("SELECT COUNT(*) FROM {copy}")).await.unwrap().unwrap();
        assert_eq!(n, rows);
        // the copy written out again is the same file
        let mut again = Vec::new();
        spells::export(&mut conn, &copy, "id", &mut again, &mut std::io::sink()).await.unwrap();
        assert!(again == file, "the export of the imported table differs");
        // and the server finds no row of one table that is not in the other
        let all = columns.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(",");
        let differing: u64 = conn
            .query_first(format!(
                "SELECT COUNT(*) FROM (SELECT {all} FROM spells_new UNION ALL SELECT {all} FROM {copy}) t \
                 GROUP BY {all} HAVING COUNT(*) <> 2 LIMIT 1"
            ))
            .await
            .unwrap()
            .unwrap_or(0);
        assert_eq!(differing, 0, "a row is in one table only");

        // a second import replaces: the same rows, each line counted as loaded
        let twice = spells::import(&mut conn, &copy, &columns, lines[0], &mut std::io::sink()).await;
        assert_eq!((twice.spells, twice.loaded), (1, 1));
        let n: u64 = conn.query_first(format!("SELECT COUNT(*) FROM {copy}")).await.unwrap().unwrap();
        assert_eq!(n, rows);
        // a line the server refuses (the backslash takes the closing quote) is counted as not loaded
        let bad = spells::import(&mut conn, &copy, &columns, b"5^\\\n", &mut std::io::sink()).await;
        assert_eq!((bad.spells, bad.loaded), (1, 0));
        println!("{rows} spells of {} columns exported, imported and compared", columns.len());
    }
    .await;
    conn.query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
        .await
        .unwrap();
    result
}

fn fixture(name: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/floor")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The columns of `items` the file of the fixture sets, by its own name or by the name the script maps,
/// and the two the script sets by rule.
const FLOOR_COLUMNS: &str = "id, Name, lore, idfile, slots, ac, hp, mana, price, weight, stacksize, classes, races, \
    itemtype, booktype, comment, casttime_, endur, `range`, attuneable, evolvinglevel, herosforgemodel, scrolltype, \
    scriptfileid, powersourcecapacity, augslot1unk2, augslot2unk2, augslot3unk2, augslot4unk2, augslot5unk2, \
    augslot6unk2, recskill, book, procunk1, stackable, bagtype";

/// import-13th-floor against what the Perl did. `tests/data/floor`: a 13th-floor file of 502 items
/// (`items.txt`), the statements that make the `items` table it meets (`floor_setup.sql`: the table of
/// the database of the config, with 410 rows of its own), and from a run of `import_13th_floor.pl`
/// (perl 5.38, DBD::mysql 4.052) in a database set up that way: what it printed, its
/// `missing_item_fields.txt`, and the columns of `items_new` the file sets, for all 512 rows.
///
/// The file has 502 items because that is the one size below 1,003 at which the Perl imports every
/// line; see `src/floor.rs`.
#[tokio::test]
async fn the_13th_floor_import_does_what_the_perl_did() {
    let Some(dir) = server_dir() else { return };
    let conf = format!("{dir}/eqemu_config.json");
    let d = spells::database(&std::fs::read_to_string(&conf).unwrap()).unwrap();
    let mut admin = spells::connect(&d).await.unwrap();
    let scratch = format!("zz_eqdevtools{}f", std::process::id());
    admin
        .query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
        .await
        .unwrap();
    admin
        .query_drop(format!("CREATE DATABASE {scratch}"))
        .await
        .unwrap();
    let work = std::env::temp_dir().join(format!("eq-devtools-{}-floor", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();

    let result = async {
        let mut conn = spells::connect(&spells::Database { db: scratch.clone(), ..d.clone() }).await.unwrap();
        let setup = String::from_utf8(fixture("floor_setup.sql")).unwrap().replace("{src}", &d.db);
        for statement in setup.split(";\n").filter(|s| !s.trim().is_empty()) {
            conn.query_drop(statement).await.unwrap();
        }
        let before: (String, Option<u64>) = conn.query_first("CHECKSUM TABLE items").await.unwrap().unwrap();

        // the program, in a folder with the config and the file
        let config = serde_json::json!({"server": {"database": {
            "host": d.host, "port": d.port.to_string(), "username": d.user, "password": d.pass, "db": scratch
        }}});
        std::fs::write(work.join("eqemu_config.json"), config.to_string()).unwrap();
        std::fs::write(work.join("items.txt"), fixture("items.txt")).unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_eq-devtools"))
            .arg("import-13th-floor")
            .current_dir(&work)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        assert!(o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));

        // what it printed, but for the seconds it took
        let printed = String::from_utf8(o.stdout).unwrap();
        let (head, tail) = printed.split_once("Took ").unwrap();
        let (seconds, tail) = tail.split_once(" second").unwrap();
        assert!(seconds.parse::<u64>().is_ok(), "{seconds}");
        assert_eq!(
            format!("{head}Took N second{tail}"),
            String::from_utf8(fixture("expected_output.txt")).unwrap()
        );

        // missing_item_fields.txt: the statement as the Perl wrote it, then the columns only `items`
        // has (those follow the table of this database) and the fields only the file has
        let report = String::from_utf8(std::fs::read(work.join("missing_item_fields.txt")).unwrap()).unwrap();
        let want = String::from_utf8(fixture("expected_missing_item_fields.txt")).unwrap();
        let cut = "EQEMU items table extra fields:\n";
        let (statement, lists) = report.split_once(cut).unwrap();
        assert_eq!(statement, want.split_once(cut).unwrap().0);
        let (only_items, only_floor) = lists.split_once("\n\n13thFloor items table extra fields:\n").unwrap();
        assert_eq!(only_floor, "booklang\nsomeextra\n");
        let set: Vec<String> = FLOOR_COLUMNS.split(", ").map(|c| c.trim().trim_matches('`').to_lowercase()).collect();
        let all = spells::columns(&mut conn, &scratch, "items").await.unwrap();
        let untouched: Vec<&String> =
            all.iter().filter(|c| !set.contains(&c.to_lowercase()) || *c == "stackable" || *c == "bagtype").collect();
        assert_eq!(
            only_items.lines().collect::<Vec<_>>(),
            untouched.iter().map(|c| c.as_str()).collect::<Vec<_>>()
        );

        // items_new: the columns the file sets, row by row as the Perl left them
        let rows: Vec<String> = conn
            .query(format!("SELECT CONCAT_WS('|', {FLOOR_COLUMNS}) FROM items_new ORDER BY id"))
            .await
            .unwrap();
        let want = String::from_utf8(fixture("expected_rows.txt")).unwrap();
        let want: Vec<&str> = want.lines().collect();
        assert_eq!(rows.len(), 512);
        for (got, want) in rows.iter().zip(&want) {
            assert_eq!(got, want);
        }
        assert_eq!(rows.len(), want.len());
        // every other column of a row `items` has is as it is in `items`
        let rest = untouched
            .iter()
            .filter(|c| **c != "stackable" && **c != "bagtype")
            .map(|c| format!("n.`{c}` <=> i.`{c}`"))
            .collect::<Vec<_>>()
            .join(" AND ");
        let differ: u64 = conn
            .query_first(format!("SELECT COUNT(*) FROM items_new n JOIN items i USING (id) WHERE NOT ({rest})"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(differ, 0);
        // `items` is as it was and the work table is gone
        let after: (String, Option<u64>) = conn.query_first("CHECKSUM TABLE items").await.unwrap().unwrap();
        assert_eq!(after, before);
        let tables: Vec<String> = conn.query("SHOW TABLES").await.unwrap();
        assert_eq!(tables, ["items", "items_new"]);

        // the difference from the Perl: a file below 502 items is imported too (the Perl sends none of
        // its lines: for the first 501 of this file it prints "Added or updated 0E0 entries.")
        let text = fixture("items.txt");
        let lines = eq_devtools::oplist::lines(&text);
        let small: Vec<u8> = lines[..4].concat();
        let mut out = Vec::new();
        eq_devtools::floor::import(&mut conn, "items.txt", &small, &mut out).await;
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("\n3 items imported... Took "), "{out}");
        assert!(out.contains("Updating idfile entries... :: Rows affected(3)\n"), "{out}");
        // 3 rows `items` has, each changed: the server counts 2 for each
        assert!(out.contains("Added or updated 6 entries.\n"), "{out}");
        let n: u64 = conn
            .query_first("SELECT COUNT(*) FROM items_new WHERE comment LIKE 'from the file %'")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(n, 3);
        println!("502 items imported into a copy of the items table ({} columns) and compared", all.len());
    }
    .await;
    admin
        .query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
        .await
        .unwrap();
    let _ = std::fs::remove_dir_all(&work);
    result
}
