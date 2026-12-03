//! `utils/scripts/import_13th_floor.pl`: the items of a 13th-floor `items.txt` (a line of field names,
//! then one item per line, `|` between the fields) into `items_new`, a copy of the `items` table of the
//! database of `eqemu_config.json`. The statement that merges them and the fields only one side has
//! are written to `missing_item_fields.txt`. The `items` table is not changed.
//!
//! One difference from the Perl: it sends the item lines in batches (the first of 502 lines, the next
//! of 501 each) and never sends the lines left after the last full batch, so a file of 501 items
//! imports none and a file of 1,500 loses its last 497. This sends them.

use mysql_async::Conn;
use mysql_async::prelude::Queryable;
use std::io::Write;

/// The 13th-floor fields that go into an `items` column of another name: (items, 13th floor).
const RENAMED: [(&str, &str); 18] = [
    ("casttime_", "foodduration"),
    ("endur", "endurance"),
    ("range", "therange"),
    ("attuneable", "attunable"),
    ("evolvinglevel", "evolvl"),
    ("herosforgemodel", "heroforge1"),
    ("scrolltype", "scrolleffecttype"),
    ("scriptfileid", "rightclickscriptid"),
    ("powersourcecapacity", "powersourcecap"),
    ("augslot1unk2", "augslot1unk"),
    ("augslot2unk2", "augslot2unk"),
    ("augslot3unk2", "augslot3unk"),
    ("augslot4unk2", "augslot4unk"),
    ("augslot5unk2", "augslot5unk"),
    ("augslot6unk2", "augslot6unk"),
    ("recskill", "reqskill"),
    ("book", "booktype"),
    ("procunk1", "prockunk1"),
];

/// `split(/(?<!\\)(?:\\\\)*\|/, $line)`: the fields between the `|` that no single backslash escapes.
/// An even number of backslashes before a `|` goes with the separator. The empty fields at the end
/// are dropped.
pub fn split_fields(line: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < line.len() {
        if line[i] == b'|' {
            let backslashes = line[start..i]
                .iter()
                .rev()
                .take_while(|&&b| b == b'\\')
                .count();
            if backslashes % 2 == 0 {
                out.push(line[start..i - backslashes].to_vec());
                start = i + 1;
            }
        }
        i += 1;
    }
    out.push(line[start..].to_vec());
    while out.last().is_some_and(Vec::is_empty) {
        out.pop();
    }
    out
}

/// `s/^\s+//; s/\s+$//` on bytes.
fn trim(v: &[u8]) -> &[u8] {
    let space = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let a = v.iter().position(|b| !space(b)).unwrap_or(v.len());
    let b = v.iter().rposition(|b| !space(b)).map_or(a, |p| p + 1);
    &v[a..b]
}

/// A value as DBD::mysql puts it in the place of a `?`: quoted, with the escapes of
/// `mysql_real_escape_string`.
fn quote(v: &[u8], out: &mut Vec<u8>) {
    out.push(b'\'');
    for &b in v {
        match b {
            0 => out.extend_from_slice(b"\\0"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            0x1a => out.extend_from_slice(b"\\Z"),
            b'\\' | b'\'' | b'"' => {
                out.push(b'\\');
                out.push(b);
            }
            _ => out.push(b),
        }
    }
    out.push(b'\'');
}

/// A statement; an error goes to stderr, as DBI prints it, and the run goes on.
async fn run(conn: &mut Conn, sql: impl AsRef<[u8]>) -> Option<u64> {
    match conn.query_iter(sql.as_ref()).await {
        Ok(r) => {
            let n = r.affected_rows();
            drop(r);
            Some(n)
        }
        Err(e) => {
            eprintln!("{e}");
            None
        }
    }
}

/// The number DBI gives for a statement: `0E0` for none, nothing after an error.
fn rows(n: Option<u64>) -> String {
    match n {
        Some(0) => "0E0".into(),
        Some(n) => n.to_string(),
        None => String::new(),
    }
}

async fn columns(conn: &mut Conn, table: &str) -> Vec<String> {
    let r: Result<Vec<mysql_async::Row>, _> =
        conn.query(format!("SHOW COLUMNS FROM `{table}`")).await;
    match r {
        Ok(rows) => rows.iter().filter_map(|r| r.get::<String, _>(0)).collect(),
        Err(e) => {
            eprintln!("{e}");
            Vec::new()
        }
    }
}

/// `read_items_file_from_13th_floor_text`: the file into the table `items_floor`.
pub async fn read_items_file(conn: &mut Conn, file_name: &str, text: &[u8], out: &mut impl Write) {
    let lines = crate::oplist::lines(text);
    let header = lines.first().copied().unwrap_or(b"");
    let fields: Vec<String> = split_fields(header.strip_suffix(b"\n").unwrap_or(header))
        .iter()
        .map(|f| String::from_utf8_lossy(f).into_owned())
        .collect();
    let has: Result<Option<mysql_async::Row>, _> =
        conn.query_first("SHOW TABLES LIKE 'items_floor'").await;
    if !matches!(has, Ok(Some(_))) {
        run(
            conn,
            format!(
                "CREATE TABLE `items_floor` (`{}` VARCHAR(64) NOT NULL DEFAULT '', UNIQUE INDEX `ID` (`id`)) COLLATE='latin1_swedish_ci' ENGINE=MyISAM",
                fields.join("` VARCHAR(64) NOT NULL DEFAULT '', `")
            ),
        )
        .await;
        run(
            conn,
            "ALTER TABLE `items_floor` MODIFY `id` INT(11) NOT NULL AUTO_INCREMENT PRIMARY KEY",
        )
        .await;
        let _ = writeln!(out, "Database items_floor created");
    }
    let insert = format!("REPLACE INTO `items_floor` ({}) VALUES ", fields.join(","));
    // `scalar(grep $_, @lines) - 1`: a line counts unless it is "0" without a line break
    let in_file = lines.iter().filter(|l| **l != b"0").count() as i64 - 1;
    let start = std::time::Instant::now();
    let (mut batch, mut in_batch, mut total, mut print_cycle) = (Vec::new(), 0, 0u64, 0);
    let progress = |out: &mut dyn Write, total: u64| {
        let _ = write!(
            out,
            "Processing ({file_name}) :: (Items: {total}/{in_file})                 \r"
        );
    };
    for line in lines.iter().skip(1) {
        if !batch.is_empty() {
            batch.extend_from_slice(b", ");
        }
        batch.extend_from_slice(b" (");
        for (i, f) in split_fields(line).iter().enumerate() {
            if i > 0 {
                batch.extend_from_slice(b", ");
            }
            quote(trim(f), &mut batch);
        }
        batch.push(b')');
        if in_batch > 500 {
            let mut sql = insert.clone().into_bytes();
            sql.push(b' ');
            sql.append(&mut batch);
            run(conn, sql).await;
            in_batch = 0;
        }
        if print_cycle > 25 {
            progress(out, total);
            print_cycle = 0;
        }
        total += 1;
        in_batch += 1;
        print_cycle += 1;
    }
    // the lines after the last full batch: the Perl leaves them out
    if !batch.is_empty() {
        let mut sql = insert.into_bytes();
        sql.push(b' ');
        sql.append(&mut batch);
        run(conn, sql).await;
    }
    progress(out, total);
    let _ = writeln!(
        out,
        "\n{total} items imported... Took {} second(s)... ",
        start.elapsed().as_secs()
    );

    let _ = write!(out, "Flipping slots 21 and 22...");
    let n = run(
        conn,
        "
                UPDATE `items_floor`
                SET `slots` = (`slots` ^ 6291456)
                WHERE (`slots` & 6291456)
                IN (2097152, 4194304)",
    )
    .await;
    let _ = writeln!(out, " :: Rows affected ({})", rows(n));
    let _ = write!(out, "Updating idfile entries...");
    let n = run(
        conn,
        "
                UPDATE `items_floor`
                SET `idfile` = CONCAT('IT', `idfile`)",
    )
    .await;
    let _ = writeln!(out, " :: Rows affected({})", rows(n));
}

/// The statement that merges `items_floor` into `items_new`, and the columns only `items` has and
/// only the 13th-floor file has.
pub fn merge_statement(items: &[String], floor: &[String]) -> (String, Vec<String>, Vec<String>) {
    let has = |list: &[String], name: &str| list.iter().any(|c| c.eq_ignore_ascii_case(name));
    let matching: Vec<String> = items
        .iter()
        .filter(|c| has(floor, c))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let mut only_items: Vec<String> = items.iter().filter(|c| !has(floor, c)).cloned().collect();
    let mut only_floor: Vec<String> = floor.iter().filter(|c| !has(items, c)).cloned().collect();

    let list =
        |f: &dyn Fn(&String) -> String| matching.iter().map(f).collect::<Vec<_>>().join(", ");
    let mut item_fields = list(&|m| format!("`{m}`"));
    // "our booktype is mixed with theirs"
    let mut floor_fields = list(&|m| format!("fi.`{m}`")).replace("booktype", "booklang");
    let mut update = list(&|m| format!("`{m}` = fi.`{m}`"))
        .replace("`booktype` = fi.`booktype`", "`booktype` = fi.`booklang`");
    for (ours, theirs) in RENAMED {
        item_fields.push_str(&format!(", `{ours}`"));
        update.push_str(&format!(", `{ours}` = fi.`{theirs}`"));
        only_items.retain(|c| c != ours);
    }
    for (_, theirs) in RENAMED {
        floor_fields.push_str(&format!(", fi.`{theirs}`"));
        only_floor.retain(|c| c != theirs);
    }
    let query = format!(
        "
                INSERT INTO items_new ({item_fields})
                SELECT {floor_fields}
                FROM items_floor fi
                ON DUPLICATE KEY UPDATE {update}"
    );
    (query, only_items, only_floor)
}

/// `update_items_table`: `items_new` made from `items` and `items_floor`. Returns the text of
/// `missing_item_fields.txt`.
pub async fn update_items_table(conn: &mut Conn, out: &mut impl Write) -> Vec<u8> {
    let _ = writeln!(out, "Setting up new items table...");
    run(conn, "DROP TABLE IF EXISTS items_new").await;
    run(conn, "CREATE TABLE items_new LIKE items").await;
    run(conn, "INSERT INTO items_new SELECT * FROM items").await;
    let _ = writeln!(out, "Updating new items table...");
    let _ = writeln!(out, "Comparing table structure...");
    let items = columns(conn, "items_new").await;
    let floor = columns(conn, "items_floor").await;
    let (query, only_items, only_floor) = merge_statement(&items, &floor);
    let _ = writeln!(out, "Matching fields...");
    let _ = writeln!(out, "Writing query and discrepencies to file...");
    let mut file = format!("{query} \n\nEQEMU items table extra fields:\n");
    for c in &only_items {
        file.push_str(&format!("{c}\n"));
    }
    file.push_str("\n\n13thFloor items table extra fields:\n");
    for c in &only_floor {
        file.push_str(&format!("{c}\n"));
    }
    let n = run(conn, &query).await;
    let _ = writeln!(out, "Added or updated {} entries.", rows(n));
    let _ = writeln!(out, "Updating stackable field...");
    run(
        conn,
        "UPDATE items_new i SET i.stackable = 1 WHERE i.stacksize > 1",
    )
    .await;
    let _ = writeln!(out, "Updating legacy research tomes...");
    for (bagtype, ids) in [
        (24, "17655, 17903"),
        (25, "17502, 17653"),
        (26, "17501, 17654"),
        (27, "17500, 17652"),
    ] {
        run(
            conn,
            format!("UPDATE items_new i SET i.bagtype = {bagtype} WHERE i.id IN ({ids})"),
        )
        .await;
    }
    let _ = writeln!(out, "Cleaning up temp items table...");
    run(conn, "DROP TABLE items_floor").await;
    file.into_bytes()
}

/// The whole script on a connection. Returns the text of `missing_item_fields.txt`.
pub async fn import(
    conn: &mut Conn,
    file_name: &str,
    text: &[u8],
    out: &mut impl Write,
) -> Vec<u8> {
    // "Disable strict mode for this session. Caps values based on field type."
    run(conn, "SET SESSION sql_mode = 'NO_ENGINE_SUBSTITUTION'").await;
    read_items_file(conn, file_name, text, out).await;
    let report = update_items_table(conn, out).await;
    let _ = write!(
        out,
        "\n\nImport complete! Review items_new table before replacing into items table.\n\n"
    );
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_of_a_line() {
        let f = |s: &str| -> Vec<String> {
            split_fields(s.as_bytes())
                .iter()
                .map(|f| String::from_utf8_lossy(f).into_owned())
                .collect()
        };
        assert_eq!(f("a|b||c"), ["a", "b", "", "c"]);
        // an escaped | stays in its field, with its backslash
        assert_eq!(f(r"a\|b|c"), [r"a\|b", "c"]);
        // two backslashes escape nothing and go with the separator; three leave one that escapes
        assert_eq!(f(r"a\\|b"), ["a", "b"]);
        assert_eq!(f(r"a\\\|b"), [r"a\\\|b"]);
        assert_eq!(f("|a||"), ["", "a"]);
        assert_eq!(f("a|b|\n"), ["a", "b", "\n"]);
        assert_eq!(String::from_utf8_lossy(trim(b" \t x y\r\n")), "x y");
        assert_eq!(trim(b" \n"), b"");
        let mut q = Vec::new();
        quote(b"it's \"a\\b\"\n", &mut q);
        assert_eq!(String::from_utf8(q).unwrap(), r#"'it\'s \"a\\b\"\n'"#);
    }

    #[test]
    fn the_merge_statement() {
        let s = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let (q, only_items, only_floor) = merge_statement(
            &s(&["id", "Name", "booktype", "book", "casttime_", "aagi"]),
            &s(&[
                "id",
                "name",
                "booktype",
                "booklang",
                "foodduration",
                "extra",
            ]),
        );
        assert!(q.starts_with("\n                INSERT INTO items_new (`id`, `name`, `booktype`, `casttime_`, `endur`,"));
        assert!(q.contains(
            "SELECT fi.`id`, fi.`name`, fi.`booklang`, fi.`foodduration`, fi.`endurance`,"
        ));
        assert!(q.contains("fi.`reqskill`, fi.`booktype`, fi.`prockunk1`\n"));
        assert!(q.contains("UPDATE `id` = fi.`id`, `name` = fi.`name`, `booktype` = fi.`booklang`, `casttime_` = fi.`foodduration`,"));
        assert!(q.ends_with("`book` = fi.`booktype`, `procunk1` = fi.`prockunk1`"));
        assert_eq!(only_items, ["aagi"]);
        assert_eq!(only_floor, ["booklang", "extra"]);
        assert_eq!(
            (rows(Some(0)), rows(Some(7)), rows(None)),
            ("0E0".into(), "7".into(), String::new())
        );
    }
}
