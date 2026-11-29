//! Every generated table against its checked-in C++ base repository
//! (NMS-Release common/repositories/base/base_<table>_repository.h): primary key, Columns(),
//! SelectColumns(), struct types, NewEntity defaults, the row-read rule of every column, the
//! insert value form of every column, and which columns UpdateOne sets.

use eq_db_repos::{Entity, Repo, Ty};
use mysql_async::Value;

/// The C++ tree the server is built from (EQEMU_CPP_DIR); the test skips when it is absent.
fn base() -> String {
    let d = std::env::var("EQEMU_CPP_DIR")
        .unwrap_or_else(|_| r"C:\eqdev\NMS-Release\Release-NMS-Server".into());
    format!("{d}/common/repositories/base")
}

/// Live schema differs from the checked-in header (NMS migrations not regenerated); the Rust
/// follows the live schema.
const DRIFT: &[&str] = &[
    "account",
    "character_data",
    "character_pet_name",
    "player_event_npc_handin_entries",
    "sharedbank",
    "spell_buckets",
];

/// Columns whose live type/default differs from the header (the header predates an NMS/PEQ schema change).
const COLUMN_DRIFT: &[&str] = &[
    "adventure_template.graveyard_radius",
    "character_exp_modifiers.aa_modifier",
    "character_exp_modifiers.exp_modifier",
    "doors.close_timer_ms",
    "items.augdistiller",
    "items.scrollunk1",
    "items.scriptfileid",
    "items.powersourcecapacity",
    "npc_types.d_melee_texture1",
    "npc_types.d_melee_texture2",
    "npc_types.walkspeed",
];

/// Pre-template, hand-written header (plain `int` fields, no generated method bodies).
const LEGACY: &[&str] = &["tool_game_objects"];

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

fn check<T: Entity>(errs: &mut Vec<String>) {
    let t = T::TABLE;
    let Ok(h) = std::fs::read_to_string(format!("{}/base_{t}_repository.h", base())) else {
        errs.push(format!("{t}: no header"));
        return;
    };
    let h = h.replace("\r\n", "\n");
    if DRIFT.contains(&t) || LEGACY.contains(&t) {
        return;
    }
    let mut e = |m: String| errs.push(format!("{t}: {m}"));
    let r = Repo::<T>::new();
    let unq = |c: &str| {
        if EXTRA_QUOTED.contains(&c) {
            c.trim_matches('`').to_string()
        } else {
            c.to_string()
        }
    };

    let pk = between(&h, "PrimaryKey()\n\t{\n\t\treturn std::string(\"", "\"");
    if pk != T::PRIMARY_KEY {
        e(format!("pk {pk} vs {}", T::PRIMARY_KEY));
    }
    let cols: Vec<String> = r.columns().iter().map(|c| unq(c)).collect();
    if quoted(between(&h, "Columns()\n\t{\n\t\treturn {", "};")) != cols {
        e("Columns()".into());
    }
    let sel: Vec<String> = r
        .select_columns()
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
    let dv = T::default().values();

    for (i, c) in T::COLUMNS.iter().enumerate() {
        let n = unq(c.name);
        if COLUMN_DRIFT.contains(&format!("{t}.{n}").as_str()) {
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
            if !rd.contains(&rule) || !rd.contains(&ix) {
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
    let set: Vec<usize> = (0..T::COLUMNS.len())
        .filter(|&i| !T::COLUMNS[i].auto_increment)
        .collect();
    if update != set {
        e(format!("UpdateOne columns {update:?} vs {set:?}"));
    }
}

#[test]
fn every_table_matches_its_cpp_header() {
    if !std::path::Path::new(&base()).exists() {
        eprintln!("no NMS-Release tree, skipping");
        return;
    }
    let mut errs = Vec::new();
    let mut n = 0;
    macro_rules! each {
        ($($t:path),* $(,)?) => { $( n += 1; check::<$t>(&mut errs); )* };
    }
    eq_db_repos::all_tables!(each);
    for e in &errs {
        eprintln!("{e}");
    }
    eprintln!("{n} tables checked, {} drift tables skipped", DRIFT.len());
    assert!(errs.is_empty(), "{} mismatches", errs.len());
}
