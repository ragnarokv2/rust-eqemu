//! eqdb-gen: writes eq-db-repos/src/tables with the rules of
//! utils/scripts/generators/repository-generator.pl (types, defaults, primary key, column quoting).
//! The input is either an EQEmu tree's `common/repositories/base/base_*_repository.h` headers
//! (`--from-headers <tree>`; the public tables come from upstream EQEmu this way) or
//! information_schema of a live database (`--config`).
//!
//! usage (from the workspace root):
//!   eqdb-gen --from-headers <EQEmu tree> [--tables crates/eqdb-gen/tables.txt] [--out crates/eq-db-repos/src/tables]
//!   eqdb-gen [--config eqemu_config.json] [--tables ...] [--out ...] [--extern]
//!
//!   eqdb-gen --update-manifest <EQEmu tree> [--out crates/eq-db-update/src/manifest.rs]
//!
//! `--update-manifest` writes the database update entries of `common/database/database_update_manifest.h`
//! `database_update_manifest_custom.h` and `database_update_manifest_bots.h` as Rust (see `manifest.rs`).
//!
//! `--extern` writes modules for another crate: they use `eq_db_repos::` paths, so a crate of
//! extra tables can implement the public `Entity` and use `Repo<T>`.

mod manifest;

use std::collections::BTreeMap;
use std::fmt::Write as _;

use mysql_async::prelude::Queryable;
use mysql_async::{OptsBuilder, Row};

/// get_reserved_cpp_variable_names: the C++ suffixes these with `_` and backticks them in SQL.
const CPP_RESERVED: &[&str] = &["class", "int", "key", "rank", "range", "interval", "group"];
const RUST_KEYWORDS: &[&str] = &[
    "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn", "for",
    "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
    "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
    "async", "await", "dyn", "abstract", "become", "box", "do", "final", "macro", "override",
    "priv", "typeof", "unsized", "virtual", "yield", "try", "gen",
];
/// Names the generated modules import; a table struct may not take one.
const TAKEN: &[&str] = &[
    "Cells", "Col", "Entity", "Value", "Repo", "String", "Vec", "Self", "Default", "Ty",
];
/// MariaDB reserved words that EQEmu headers use as column names. The C++ leaves them unquoted
/// (its SQL for those tables fails); the Rust backticks them. `--config` mode finds them with a
/// `SELECT <col> ... LIMIT 0` probe instead.
const SQL_RESERVED: &[&str] = &["from", "to", "mod"];
/// Header columns that do not compile, with the information_schema type to use instead:
/// `graveyard_radius` is a `std::string` written with `std::to_string` (the column is a float).
const HEADER_FIXES: &[(&str, &str, &str, &str)] = &[(
    "adventure_template",
    "graveyard_radius",
    "float",
    "float unsigned",
)];

struct Column {
    name: String,
    data_type: String,
    column_type: String,
    key: String,
    default: Option<String>,
    extra: String,
    /// The row read, when a header reads the column other than the generator rules do
    /// (`--from-headers` only; those headers were edited by hand).
    read: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ty {
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    F32,
    UF32,
    F64,
    UF64,
    Time,
    Str,
    Blob,
}

impl Ty {
    /// translate_mysql_data_type_to_c, with blobs as bytes and the unsigned float/double read rules
    fn of(c: &Column) -> Ty {
        let d = c.data_type.as_str();
        let has = |s: &str| d.contains(s);
        if c.column_type.contains("unsigned") {
            if has("bigint") {
                Ty::U64
            } else if has("tinyint") {
                Ty::U8
            } else if has("smallint") {
                Ty::U16
            } else if has("int") {
                Ty::U32
            } else if has("float") || has("decimal") {
                Ty::UF32
            } else if has("double") {
                Ty::UF64
            } else {
                Ty::Str
            }
        } else if has("bigint") {
            Ty::I64
        } else if has("tinyint") {
            Ty::I8
        } else if has("smallint") {
            Ty::I16
        } else if has("int") {
            Ty::I32
        } else if has("float") || has("decimal") {
            Ty::F32
        } else if has("double") {
            Ty::F64
        } else if has("datetime") || has("timestamp") {
            Ty::Time
        } else if has("blob") {
            Ty::Blob
        } else {
            Ty::Str
        }
    }

    fn rust(self) -> &'static str {
        match self {
            Ty::I8 => "i8",
            Ty::I16 => "i16",
            Ty::I32 => "i32",
            Ty::I64 | Ty::Time => "i64",
            Ty::U8 => "u8",
            Ty::U16 => "u16",
            Ty::U32 => "u32",
            Ty::U64 => "u64",
            Ty::F32 | Ty::UF32 => "f32",
            Ty::F64 | Ty::UF64 => "f64",
            Ty::Str => "String",
            Ty::Blob => "Vec<u8>",
        }
    }
}

/// The C++ default as the generator computes it, then as a Rust literal of type `ty`.
/// Returns (literal for Default, literal for the row-read fallback).
fn default_literal(table: &str, c: &Column, ty: Ty) -> (String, String) {
    // `$row[6] ? $row[6] : ""` (Perl: undef and "0" are false)
    let cd = c.default.clone().filter(|d| d != "0").unwrap_or_default();
    let cpp: Option<String> = if cd == "current_timestamp()" {
        return ("crate::now()".into(), "0".into());
    } else if cd != "NULL" && !cd.is_empty() {
        Some(cd.clone())
    } else {
        None // 0, or "" for text/varchar/blob
    };
    let cpp = cpp.filter(|v| !v.contains("0000-00-00 00:00:00"));
    let unquote = |v: &str| {
        v.strip_prefix('\'')
            .and_then(|v| v.strip_suffix('\''))
            .map(|v| v.replace("''", "'"))
    };
    let lit = match ty {
        Ty::Str | Ty::Blob => {
            // `e.x = 0` on a std::string (char/enum/date without a default) is UB in the C++; "" here
            let s = cpp.as_deref().and_then(unquote).unwrap_or_default();
            if ty == Ty::Blob {
                return if s.is_empty() {
                    ("Vec::new()".into(), "b\"\"".into())
                } else {
                    (format!("b{s:?}.to_vec()"), format!("b{s:?}"))
                };
            }
            return if s.is_empty() {
                ("String::new()".into(), "\"\"".into())
            } else {
                (format!("{s:?}.into()"), format!("{s:?}"))
            };
        }
        Ty::F32 | Ty::UF32 | Ty::F64 | Ty::UF64 => {
            let v: f64 = cpp
                .as_deref()
                .map_or(Some(0.0), |v| v.parse().ok())
                .unwrap_or_else(|| {
                    eprintln!(
                        "warning: {table}.{}: default {cpp:?} is not a number, using 0",
                        c.name
                    );
                    0.0
                });
            let v = if matches!(ty, Ty::F32 | Ty::UF32) {
                format!("{:?}", v as f32)
            } else {
                format!("{v:?}")
            };
            if v.contains(['.', 'e']) {
                v
            } else {
                format!("{v}.0")
            }
        }
        _ => {
            let v: i128 = cpp
                .as_deref()
                .map_or(Some(0), |v| v.parse().ok())
                .unwrap_or_else(|| {
                    eprintln!(
                        "warning: {table}.{}: default {cpp:?} is not an integer, using 0",
                        c.name
                    );
                    0
                });
            // assigning the literal to the C++ field wraps like `as`
            match ty {
                Ty::I8 => (v as i8).to_string(),
                Ty::I16 => (v as i16).to_string(),
                Ty::I32 => (v as i32).to_string(),
                Ty::U8 => (v as u8).to_string(),
                Ty::U16 => (v as u16).to_string(),
                Ty::U32 => (v as u32).to_string(),
                Ty::U64 => (v as u64).to_string(),
                _ => (v as i64).to_string(),
            }
        }
    };
    (lit.clone(), lit)
}

fn camel(t: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for ch in t.chars() {
        if ch == '_' {
            up = true;
        } else if up {
            out.extend(ch.to_uppercase());
            up = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn field_name(col: &str) -> String {
    let f = if CPP_RESERVED.contains(&col) {
        format!("{col}_")
    } else {
        col.to_string()
    };
    if RUST_KEYWORDS.contains(&f.as_str()) {
        format!("r#{f}")
    } else {
        f
    }
}

fn s(r: &Row, i: usize) -> String {
    r.get::<Option<String>, _>(i).flatten().unwrap_or_default()
}

fn config_opts(path: &str) -> OptsBuilder {
    let j: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}")),
    )
    .expect("config json");
    let d = &j["server"]["database"];
    let g = |k: &str| d[k].as_str().unwrap_or_default().to_string();
    let port = d["port"]
        .as_u64()
        .or_else(|| d["port"].as_str().and_then(|p| p.parse().ok()))
        .unwrap_or(3306);
    OptsBuilder::default()
        .ip_or_hostname(g("host"))
        .tcp_port(port as u16)
        .user(Some(g("username")))
        .pass(Some(g("password")))
        .db_name(Some(g("db")))
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> &'a str {
    let Some(i) = s.find(start).map(|i| i + start.len()) else {
        return "";
    };
    s[i..].find(end).map_or("", |j| &s[i..i + j])
}

/// The quoted strings of a `return { "a", "b", };` block.
fn quoted(block: &str) -> Vec<String> {
    block
        .lines()
        .filter_map(|l| {
            l.trim()
                .strip_prefix('"')
                .and_then(|l| l.strip_suffix("\","))
                .map(String::from)
        })
        .collect()
}

/// A base repository header's columns, described as information_schema would describe them, so
/// the information_schema rules below produce the code: the type from the C++ type and its
/// row-read and insert forms, the default from NewEntity, the key from PrimaryKey(),
/// auto_increment = left out of UpdateOne. Also each SQL name, from Columns().
/// `Err` when the header cannot be read.
fn header_columns(tree: &str, table: &str) -> Result<(Vec<Column>, Vec<String>), String> {
    let path = format!("{tree}/common/repositories/base/base_{table}_repository.h");
    let h = std::fs::read_to_string(&path)
        .map_err(|e| format!("{path}: {e}"))?
        .replace("\r\n", "\n");
    let pk = between(&h, "PrimaryKey()\n\t{\n\t\treturn std::string(\"", "\"");
    let names = quoted(between(&h, "Columns()\n\t{\n\t\treturn {", "};"));
    let types: Vec<&str> = between(&h, "\tstruct ", "\n\t};")
        .lines()
        .skip(1)
        .take_while(|l| !l.trim().is_empty()) // a cereal serialize() may follow
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    // `e.<field> = <expr>;` (the legacy hand-written header writes `entry.`)
    let assigns = |block: &str| -> Vec<String> {
        block
            .lines()
            .filter_map(|l| {
                let l = l.trim();
                let l = l.strip_prefix("e.").or_else(|| l.strip_prefix("entry."))?;
                Some(
                    l.split_once('=')?
                        .1
                        .trim()
                        .trim_end_matches(';')
                        .to_string(),
                )
            })
            .collect()
    };
    let defaults = assigns(between(&h, "NewEntity()", "return e"));
    let reads = assigns(between(&h, "FindOne(", "return NewEntity();"));
    let inserts: Vec<&str> = between(&h, "InsertOne(", "auto results")
        .lines()
        .filter_map(|l| l.split_once("push_back(").map(|x| x.1))
        .collect();
    let updated: Vec<usize> = between(&h, "UpdateOne(", "auto results")
        .lines()
        .filter_map(|l| {
            l.split_once("push_back(columns[")?
                .1
                .split(']')
                .next()?
                .parse()
                .ok()
        })
        .collect();
    assert!(
        names.len() == types.len() && names.len() == defaults.len(),
        "{path}: {} columns, {} fields, {} defaults",
        names.len(),
        types.len(),
        defaults.len()
    );

    if names
        .iter()
        .zip(&types)
        .any(|(n, t)| n.trim_matches('`') == pk && *t == "std::string")
    {
        return Ok((Vec::new(), Vec::new())); // no integer key: skipped as in the C++
    }
    let mut cols = Vec::new();
    for (i, (sql, cty)) in names.iter().zip(&types).enumerate() {
        let name = sql.trim_matches('`').to_string();
        let ix = format!("row[{i}]");
        let read = reads
            .iter()
            .find(|r| r.contains(&ix))
            .map_or("", String::as_str);
        let insert = inserts.get(i).copied().unwrap_or("");
        let (data_type, unsigned) = match *cty {
            "int8_t" => ("tinyint", false),
            "int16_t" => ("smallint", false),
            "int32_t" | "int" => ("int", false),
            "int64_t" => ("bigint", false),
            "uint8_t" => ("tinyint", true),
            "uint16_t" => ("smallint", true),
            "uint32_t" => ("int", true),
            "uint64_t" => ("bigint", true),
            // an unsigned float reads `strtof(..) > 0.0f ? ..`; an unsigned double has no read line
            "float" => ("float", read.contains("> 0.0f")),
            "double" => ("double", read.is_empty()),
            "time_t" => ("datetime", false),
            "std::string" if insert.starts_with("\"'\" + e.") => ("blob", false),
            "std::string" => ("text", false),
            t => panic!("{path}: {name}: C++ type {t}"),
        };
        // a header that does not read the column (FindOne leaves the `e{}` zero), or reads an
        // unsigned column with atoi
        let rust = match *cty {
            "uint8_t" => "u8",
            "uint16_t" => "u16",
            "uint32_t" => "u32",
            "uint64_t" => "u64",
            _ => "",
        };
        let read_as = if read.is_empty() && *cty != "double" {
            Some(match (*cty, data_type) {
                ("std::string", "blob") => "Vec::new()".to_string(),
                ("std::string", _) => "String::new()".to_string(),
                ("float", _) => "0.0".to_string(),
                _ => "0".to_string(),
            })
        } else if !rust.is_empty() && read.contains("(atoi(") {
            let fallback = read.rsplit_once(" : ").map_or("0", |x| x.1);
            Some(format!(
                "r.raw({i}).map_or({fallback}, |b| crate::cparse::atoi(b) as {rust})"
            ))
        } else {
            None
        };
        // back to the information_schema default the C++ generator started from
        let d = defaults[i].as_str();
        let default = if d == "std::time(nullptr)" {
            "current_timestamp()".to_string()
        } else if let Some(s) = d.strip_prefix('"').and_then(|d| d.strip_suffix('"')) {
            assert!(!s.contains('\\'), "{path}: {name}: escaped default {d}");
            format!("'{}'", s.replace('\'', "''"))
        } else {
            d.to_string()
        };
        let fix = HEADER_FIXES.iter().find(|f| f.0 == table && f.1 == name);
        let (data_type, column_type, read_as) = match fix {
            Some(f) => (f.2.to_string(), f.3.to_string(), None),
            None if unsigned => (
                data_type.to_string(),
                format!("{data_type} unsigned"),
                read_as,
            ),
            None => (data_type.to_string(), data_type.to_string(), read_as),
        };
        cols.push(Column {
            data_type,
            column_type,
            key: if name == pk {
                "PRI".into()
            } else {
                String::new()
            },
            default: Some(default),
            extra: if updated.contains(&i) {
                String::new()
            } else {
                "auto_increment".into()
            },
            name,
            read: read_as,
        });
    }
    let sql_names = names
        .iter()
        .map(|n| {
            if SQL_RESERVED.contains(&n.as_str()) {
                format!("`{n}`")
            } else {
                n.clone()
            }
        })
        .collect();
    Ok((cols, sql_names))
}

/// information_schema of the configured database, by table.
async fn schema(db: &mut mysql_async::Conn) -> BTreeMap<String, Vec<Column>> {
    let rows: Vec<Row> = db
        .query(
            "SELECT COLUMN_NAME, TABLE_NAME, DATA_TYPE, COLUMN_TYPE, COLUMN_KEY, COLUMN_DEFAULT, EXTRA \
             FROM INFORMATION_SCHEMA.COLUMNS WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME, ORDINAL_POSITION",
        )
        .await
        .expect("information_schema");
    let mut schema: BTreeMap<String, Vec<Column>> = BTreeMap::new();
    for r in &rows {
        schema.entry(s(r, 1)).or_default().push(Column {
            name: s(r, 0),
            data_type: s(r, 2),
            column_type: s(r, 3),
            key: s(r, 4),
            default: r.get::<Option<String>, _>(5).flatten(),
            extra: s(r, 6),
            read: None,
        });
    }
    schema
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |k: &str, d: &str| {
        args.iter()
            .position(|a| a == k)
            .and_then(|i| args.get(i + 1))
            .map_or(d.to_string(), Clone::clone)
    };
    let config = arg(
        "--config",
        &format!(
            "{}/eqemu_config.json",
            std::env::var("EQEMU_SERVER_DIR").unwrap_or_else(|_| "<EQEMU_SERVER_DIR unset>".into())
        ),
    );
    let update_manifest = arg("--update-manifest", "");
    if !update_manifest.is_empty() {
        let out = arg("--out", "crates/eq-db-update/src/manifest.rs");
        match manifest::generate(std::path::Path::new(&update_manifest)) {
            Ok(text) => std::fs::write(&out, text).unwrap_or_else(|e| panic!("{out}: {e}")),
            Err(e) => {
                eprintln!("eqdb-gen: {e}");
                std::process::exit(1);
            }
        }
        println!("wrote {out}");
        return;
    }
    let tables_file = arg("--tables", "crates/eqdb-gen/tables.txt");
    let out = arg("--out", "crates/eq-db-repos/src/tables");
    let headers = arg("--from-headers", "");
    let ext = args.iter().any(|a| a == "--extern");

    let wanted =
        std::fs::read_to_string(&tables_file).unwrap_or_else(|e| panic!("{tables_file}: {e}"));
    let mut live = None;
    if headers.is_empty() {
        let pool = mysql_async::Pool::new(config_opts(&config));
        let mut db = pool.get_conn().await.expect("connect");
        let schema = schema(&mut db).await;
        live = Some((pool, db, schema));
    }

    let mut done = Vec::new();
    for table in wanted.split_whitespace() {
        let (cols, sql_names) = if let Some((_, db, schema)) = &mut live {
            let Some(cols) = schema.remove(table) else {
                println!("skip {table}: not in the database");
                continue;
            };
            let mut sql_names = Vec::new();
            for c in &cols {
                // the C++ backticks only its own reserved list; a column name that is a MariaDB
                // reserved word (mail.from, mail.to) would break its SQL, so those are backticked too
                let quote = CPP_RESERVED.contains(&c.name.as_str())
                    || db
                        .query_drop(format!("SELECT {} FROM {table} LIMIT 0", c.name))
                        .await
                        .is_err();
                sql_names.push(if quote {
                    format!("`{}`", c.name)
                } else {
                    c.name.clone()
                });
            }
            (cols, sql_names)
        } else {
            match header_columns(&headers, table) {
                Ok(c) => c,
                // an older tree has no launcher header (a newer one keys it by name, which the integer key
                // test below skips; world reads the table itself, crates/world/src/db.rs)
                Err(_) if table == "launcher" => {
                    println!("skip {table}: no base_{table}_repository.h");
                    continue;
                }
                Err(e) => panic!("{table}: {e}"),
            }
        };
        // first `PRI` int column (the `ordinal_position == 0` arm can never match: positions start at 1)
        let Some(pk) = cols
            .iter()
            .find(|c| c.key == "PRI" && c.data_type.contains("int"))
        else {
            println!("skip {table}: no integer primary key (the C++ generator skips it too)");
            continue;
        };
        let camel_name = camel(table);
        assert!(
            !TAKEN.contains(&camel_name.as_str()),
            "{table}: struct name {camel_name} collides"
        );
        let source = if headers.is_empty() {
            "information_schema".to_string()
        } else {
            format!("base_{table}_repository.h")
        };
        let code = module(table, &camel_name, &cols, pk, &sql_names, &source, ext);
        std::fs::write(format!("{out}/{table}.rs"), code).expect("write module");
        done.push((table.to_string(), camel_name));
    }

    let mut m = String::from("//! Generated by eqdb-gen. Do not edit.\n\n");
    for (t, _) in &done {
        writeln!(m, "pub mod {t};").unwrap();
    }
    m.push_str("\n/// Calls `$cb!` with the path of every generated entity type.\n#[macro_export]\nmacro_rules! all_tables {\n    ($cb:ident) => {\n        $cb!(\n");
    for (t, c) in &done {
        writeln!(m, "            $crate::tables::{t}::{c},").unwrap();
    }
    m.push_str("        );\n    };\n}\n");
    std::fs::write(format!("{out}/mod.rs"), m).expect("write mod.rs");
    println!("generated {} tables into {out}", done.len());
    if let Some((pool, db, _)) = live {
        drop(db);
        pool.disconnect().await.ok();
    }
}

fn module(
    table: &str,
    name: &str,
    cols: &[Column],
    pk: &Column,
    sql_names: &[String],
    source: &str,
    ext: bool,
) -> String {
    let tys: Vec<Ty> = cols.iter().map(Ty::of).collect();
    let fields: Vec<String> = cols.iter().map(|c| field_name(&c.name)).collect();
    let defaults: Vec<(String, String)> = cols
        .iter()
        .zip(&tys)
        .map(|(c, t)| default_literal(table, c, *t))
        .collect();
    let pk_i = cols.iter().position(|c| std::ptr::eq(c, pk)).unwrap();
    let pk_ty = tys[pk_i].rust();

    let mut o = String::new();
    writeln!(
        o,
        "//! `{table}`: generated by eqdb-gen from {source}. Do not edit."
    )
    .unwrap();
    o.push_str("#![allow(non_snake_case, unused_imports)]\n\nuse crate::repo::{text, time, Cells, Col, Entity, Ty};\nuse mysql_async::Value;\n\n");
    writeln!(
        o,
        "#[derive(Debug, Clone, PartialEq)]\npub struct {name} {{"
    )
    .unwrap();
    for (f, t) in fields.iter().zip(&tys) {
        writeln!(o, "    pub {f}: {},", t.rust()).unwrap();
    }
    o.push_str("}\n\n");

    writeln!(
        o,
        "/// NewEntity()\nimpl Default for {name} {{\n    fn default() -> Self {{\n        Self {{"
    )
    .unwrap();
    for (f, d) in fields.iter().zip(&defaults) {
        writeln!(o, "            {f}: {},", d.0).unwrap();
    }
    o.push_str("        }\n    }\n}\n\n");

    writeln!(o, "impl Entity for {name} {{").unwrap();
    writeln!(o, "    const TABLE: &'static str = {table:?};").unwrap();
    // PrimaryKey() is the bare column name
    writeln!(o, "    const PRIMARY_KEY: &'static str = {:?};", pk.name).unwrap();
    o.push_str("    const COLUMNS: &'static [Col] = &[\n");
    for ((n, t), c) in sql_names.iter().zip(&tys).zip(cols) {
        writeln!(
            o,
            "        Col {{ name: {n:?}, ty: Ty::{t:?}, auto_increment: {} }},",
            c.extra.contains("auto_increment")
        )
        .unwrap();
    }
    o.push_str("    ];\n");
    writeln!(o, "    type Key = {pk_ty};\n").unwrap();

    o.push_str("    fn from_row(r: &Cells) -> Self {\n        Self {\n");
    for (i, ((f, t), d)) in fields.iter().zip(&tys).zip(&defaults).enumerate() {
        let d = &d.1;
        let read = match t {
            _ if cols[i].read.is_some() => cols[i].read.clone().unwrap_or_default(),
            Ty::Time => format!("r.time({i})"),
            Ty::UF64 => "0.0".to_string(),
            Ty::Str => format!("r.string({i}, {d})"),
            Ty::Blob => format!("r.blob({i}, {d})"),
            _ => format!("r.{}({i}, {d})", format!("{t:?}").to_lowercase()),
        };
        writeln!(o, "            {f}: {read},").unwrap();
    }
    o.push_str("        }\n    }\n\n");

    o.push_str("    fn values(&self) -> Vec<Value> {\n        vec![\n");
    for (f, t) in fields.iter().zip(&tys) {
        let v = match t {
            Ty::Time => format!("time(self.{f})"),
            Ty::Str => format!("text(&self.{f})"),
            Ty::Blob => format!("Value::Bytes(self.{f}.clone())"),
            _ => format!("self.{f}.into()"),
        };
        writeln!(o, "            {v},").unwrap();
    }
    o.push_str("        ]\n    }\n\n");

    let pkf = &fields[pk_i];
    writeln!(
        o,
        "    fn key(&self) -> {pk_ty} {{\n        self.{pkf}\n    }}\n"
    )
    .unwrap();
    let cast = if pk_ty == "u32" {
        "id as u32".to_string()
    } else {
        format!("id as u32 as {pk_ty}")
    };
    writeln!(
        o,
        "    fn set_key(&mut self, id: u64) {{\n        self.{pkf} = {cast};\n    }}\n}}\n"
    )
    .unwrap();
    writeln!(o, "pub type {name}Repository = crate::Repo<{name}>;").unwrap();
    if ext {
        o = o.replace("crate::", "eq_db_repos::");
    }
    o
}
