//! Every generated table against its C++ base repository (upstream EQEmu 1d9cb5c
//! common/repositories/base/base_<table>_repository.h): primary key, Columns(),
//! SelectColumns(), struct types, NewEntity defaults, the row-read rule of every column, the
//! insert value form of every column, and which columns UpdateOne sets. Also: every header has
//! a generated table.

use eq_db_repos::{Entity, Repo, Ty};
use mysql_async::Value;

/// The upstream EQEmu tree the tables were generated from (EQEMU_CPP_DIR); the test skips
/// without it.
fn base() -> Option<String> {
    let d = std::env::var("EQEMU_CPP_DIR").ok()?;
    Some(format!("{d}/common/repositories/base"))
}

/// Pre-template, hand-written header (plain `int` fields, no generated method bodies).
const LEGACY: &[&str] = &["tool_game_objects"];

/// Columns whose upstream header does not compile, so there is no C++ behaviour to match:
/// `graveyard_radius` is a `std::string` written with `std::to_string`; eqdb-gen makes it the
/// `float unsigned` the column is (HEADER_FIXES).
const UNCOMPILABLE: &[&str] = &["adventure_template.graveyard_radius"];

/// MariaDB reserved words the C++ leaves unquoted (its SQL for these tables fails); Rust backticks them.
const EXTRA_QUOTED: &[&str] = &["`from`", "`to`", "`mod`"];

fn between<'a>(s: &'a str, start: &str, end: &str) -> &'a str {
    let Some(i) = s.find(start).map(|i| i + start.len()) else {
        return "";
    };
    s[i..].find(end).map_or("", |j| &s[i..i + j])
}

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

/// `e.<field> = <expr>;` lines of a block, keyed by field.
fn assigns(block: &str) -> Vec<(String, String)> {
    block
        .lines()
        .filter_map(|l| {
            let l = l.trim().strip_prefix("e.")?;
            let (f, e) = l.split_once('=')?;
            Some((
                f.trim().to_string(),
                e.trim().trim_end_matches(';').to_string(),
            ))
        })
        .collect()
}

/// What `check_table` compares, taken from one entity type (the check itself is not generic, so
/// the 249 tables do not instantiate it 249 times).
struct Table {
    name: &'static str,
    pk: &'static str,
    cols: &'static [eq_db_repos::Col],
    columns: Vec<&'static str>,
    select: Vec<String>,
    defaults: Vec<Value>,
}

fn check<T: Entity>(base: &str, errs: &mut Vec<String>) {
    let r = Repo::<T>::new();
    let t = Table {
        name: T::TABLE,
        pk: T::PRIMARY_KEY,
        cols: T::COLUMNS,
        columns: r.columns(),
        select: r.select_columns(),
        defaults: T::default().values(),
    };
    check_table(base, &t, errs);
}

fn check_table(base: &str, tb: &Table, errs: &mut Vec<String>) {
    let t = tb.name;
    let Ok(h) = std::fs::read_to_string(format!("{base}/base_{t}_repository.h")) else {
        errs.push(format!("{t}: no header"));
        return;
    };
    let h = h.replace("\r\n", "\n");
    if LEGACY.contains(&t) {
        return;
    }
    let mut e = |m: String| errs.push(format!("{t}: {m}"));
    let unq = |c: &str| {
        if EXTRA_QUOTED.contains(&c) {
            c.trim_matches('`').to_string()
        } else {
            c.to_string()
        }
    };

    let pk = between(&h, "PrimaryKey()\n\t{\n\t\treturn std::string(\"", "\"");
    if pk != tb.pk {
        e(format!("pk {pk} vs {}", tb.pk));
    }
    let cols: Vec<String> = tb.columns.iter().map(|c| unq(c)).collect();
    if quoted(between(&h, "Columns()\n\t{\n\t\treturn {", "};")) != cols {
        e("Columns()".into());
    }
    let sel: Vec<String> = tb
        .select
        .iter()
        .map(|c| {
            EXTRA_QUOTED
                .iter()
                .fold(c.clone(), |c, q| c.replace(q, q.trim_matches('`')))
        })
        .collect();
    if quoted(between(&h, "SelectColumns()\n\t{\n\t\treturn {", "};")) != sel {
        e("SelectColumns()".into());
    }

    let st = between(&h, "\tstruct ", "\n\t};");
    let types: Vec<&str> = st
        .lines()
        .skip(1)
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    let defaults = assigns(between(&h, "NewEntity()", "return e;"));
    let find = assigns(between(&h, "FindOne(", "return NewEntity();"));
    let insert: Vec<&str> = between(&h, "InsertOne(", "auto results")
        .lines()
        .filter_map(|l| l.trim().strip_prefix("v.push_back("))
        .collect();
    let update: Vec<usize> = between(&h, "UpdateOne(", "auto results")
        .lines()
        .filter_map(|l| {
            l.trim()
                .strip_prefix("v.push_back(columns[")?
                .split(']')
                .next()?
                .parse()
                .ok()
        })
        .collect();
    let dv = &tb.defaults;
    // the generated from_row lines, one per column, for the reads hand-edited headers do
    let src = std::fs::read_to_string(format!("{}/src/tables/{t}.rs", env!("CARGO_MANIFEST_DIR")))
        .unwrap_or_default()
        .replace("\r\n", "\n");
    let rust_reads: Vec<&str> = between(
        &src,
        "fn from_row(r: &Cells) -> Self {\n        Self {\n",
        "        }",
    )
    .lines()
    .collect();

    for (i, c) in tb.cols.iter().enumerate() {
        let n = unq(c.name);
        if UNCOMPILABLE.contains(&format!("{t}.{n}").as_str()) {
            continue;
        }
        let cty = types.get(i).copied().unwrap_or("?");
        let want = match c.ty {
            Ty::I8 => "int8_t",
            Ty::I16 => "int16_t",
            Ty::I32 => "int32_t",
            Ty::I64 => "int64_t",
            Ty::U8 => "uint8_t",
            Ty::U16 => "uint16_t",
            Ty::U32 => "uint32_t",
            Ty::U64 => "uint64_t",
            Ty::F32 | Ty::UF32 => "float",
            Ty::F64 | Ty::UF64 => "double",
            Ty::Time => "time_t",
            Ty::Str | Ty::Blob => "std::string",
        };
        if cty != want {
            e(format!("{n}: type {cty} vs {:?}", c.ty));
        }

        // NewEntity default
        let d = defaults.get(i).map_or("", |d| d.1.as_str());
        let ok = match (&dv[i], c.ty) {
            (Value::NULL, Ty::Time) => d == "0",
            (Value::Int(_), Ty::Time) => d == "std::time(nullptr)",
            (Value::Bytes(b), Ty::Str | Ty::Blob) => d
                .strip_prefix('"')
                .and_then(|d| d.strip_suffix('"'))
                .map(|d| d.as_bytes() == &b[..])
                .unwrap_or(b.is_empty() && d == "0"),
            (Value::Int(v), _) => d.parse::<i128>().is_ok_and(|x| {
                x as i64 == *v
                    || x as i8 as i64 == *v
                    || x as i16 as i64 == *v
                    || x as i32 as i64 == *v
            }),
            (Value::UInt(v), _) => d.parse::<i128>().is_ok_and(|x| {
                x as u64 == *v
                    || x as u8 as u64 == *v
                    || x as u16 as u64 == *v
                    || x as u32 as u64 == *v
            }),
            (Value::Float(v), _) => d.parse::<f32>().is_ok_and(|x| x == *v),
            (Value::Double(v), _) => d.parse::<f64>().is_ok_and(|x| x == *v),
            _ => false,
        };
        if !ok {
            e(format!("{n}: default {d} vs {:?}", dv[i]));
        }

        // read rule (the C++ emits no read line for unsigned double)
        if c.ty != Ty::UF64 {
            let ix = format!("row[{i}]");
            let rd = find
                .iter()
                .find(|f| f.1.contains(&ix))
                .map_or("", |f| f.1.as_str());

            let ix = format!("row[{i}]");
            let rule = match c.ty {
                Ty::U64 => "strtoull(".to_string(),
                Ty::U8 | Ty::U16 | Ty::U32 => format!("static_cast<{want}>(strtoul("),
                Ty::UF32 => format!("(strtof({ix}, nullptr) > 0.0f ?"),
                Ty::I64 => format!("strtoll({ix}, nullptr, 10) :"),
                Ty::Time => format!("strtoll({ix} ? {ix} : \"-1\""),
                Ty::I8 | Ty::I16 | Ty::I32 => format!("static_cast<{want}>(atoi("),
                Ty::F32 => format!("strtof({ix}, nullptr) :"),
                Ty::F64 => format!("strtod({ix}, nullptr) :"),
                Ty::Str | Ty::Blob => format!("{ix} ? {ix} :"),
                Ty::UF64 => unreachable!(),
            };
            let rust = rust_reads.get(i).copied().unwrap_or("");
            // hand-edited headers: a column FindOne does not read stays zero; an unsigned column
            // read with atoi; strtof without the NULL check (the C++ dereferences NULL, the Rust
            // reads 0)
            let unread = rd.is_empty() && !rust.contains("r.");
            let atoi = rd.contains(&format!("(atoi({ix}))")) && rust.contains("cparse::atoi(");
            let no_null_check = c.ty == Ty::F32 && rd == format!("strtof({ix}, nullptr)");
            if !(unread || atoi || no_null_check || rd.contains(&rule) && rd.contains(&ix)) {
                e(format!("{n}: read `{rd}` lacks `{rule}`"));
            }
        }

        // insert value form
        let iv = insert.get(i).copied().unwrap_or("");
        let form = match c.ty {
            Ty::Time => "\"FROM_UNIXTIME(\"",
            Ty::Str => "\"'\" + Strings::Escape(",
            Ty::Blob => "\"'\" + e.",
            _ => "std::to_string(",
        };
        if !iv.starts_with(form) {
            e(format!("{n}: insert `{iv}` is not `{form}`"));
        }
    }
    let set: Vec<usize> = (0..tb.cols.len())
        .filter(|&i| !tb.cols[i].auto_increment)
        .collect();
    if update != set {
        e(format!("UpdateOne columns {update:?} vs {set:?}"));
    }
}

#[test]
fn every_table_matches_its_cpp_header() {
    let Some(base) = base() else {
        eprintln!("EQEMU_CPP_DIR not set (an upstream EQEmu tree), skipping");
        return;
    };
    let mut errs = Vec::new();
    let mut n = 0;
    macro_rules! each {
        ($($t:path),* $(,)?) => { $( n += 1; check::<$t>(&base, &mut errs); )* };
    }
    eq_db_repos::all_tables!(each);
    for e in &errs {
        eprintln!("{e}");
    }
    // launcher has no integer key; the C++ generator skips it too
    let headers = std::fs::read_dir(&base)
        .expect("base dir")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|f| f.starts_with("base_") && f != "base_launcher_repository.h")
        .count();
    eprintln!("{n} tables checked, {headers} headers");
    assert!(errs.is_empty(), "{} mismatches", errs.len());
    assert_eq!(
        n, headers,
        "a header without a generated table, or the reverse"
    );
}
