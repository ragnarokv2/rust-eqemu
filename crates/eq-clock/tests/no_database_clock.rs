//! SQL reads the game date from `eq_clock::sql_now` / `sql_unix_time`: the database's own clock does
//! not run fast. (Rust's clock calls are refused by clippy.toml.)

use std::path::Path;

fn check(dir: &Path, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            // tables: generated repositories, which only convert columns; eq-clock: the helpers
            if !["tables", "tests", "eq-clock", "eqdb-gen", "eq-db-update"].contains(&name.as_str())
            {
                check(&path, found);
            }
        } else if name.ends_with(".rs") && !name.starts_with("itest") && !name.ends_with("tests.rs")
        {
            let text = std::fs::read_to_string(&path).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            for (n, line) in lines.iter().enumerate() {
                // unit tests at the end of a file may use the database's clock
                if *line == "#[cfg(test)]"
                    && lines
                        .get(n + 1)
                        .is_some_and(|next| next.ends_with("mod tests {"))
                {
                    break;
                }
                if !line.trim_start().starts_with("//")
                    && (line.contains("NOW()") || line.contains("UNIX_TIMESTAMP()"))
                {
                    found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
                }
            }
        }
    }
}

#[test]
fn sql_does_not_read_the_database_clock() {
    let mut found = vec![];
    check(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join(".."),
        &mut found,
    );
    assert!(found.is_empty(), "{}", found.join("\n"));
}
