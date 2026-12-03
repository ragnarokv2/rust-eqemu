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
