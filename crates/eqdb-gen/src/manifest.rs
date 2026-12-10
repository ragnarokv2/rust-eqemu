//! `eqdb-gen --update-manifest <EQEmu tree>`: writes `crates/eq-db-update/src/manifest.rs` from
//! `common/database/database_update_manifest.h`, `database_update_manifest_custom.h` and the version
//! numbers of `common/version.h`.

use std::fmt::Write as _;
use std::path::Path;

#[derive(Debug, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Num(String),
    Punct(char),
}

/// C++ tokens of a manifest header: comments dropped, string literals decoded (ordinary with their
/// escapes, raw `R"delim(...)delim"` as written), adjacent literals joined.
fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let b: Vec<char> = src.chars().collect();
    let mut out: Vec<Tok> = Vec::new();
    let mut i = 0;
    let push_str = |out: &mut Vec<Tok>, s: String| match out.last_mut() {
        Some(Tok::Str(prev)) => prev.push_str(&s),
        _ => out.push(Tok::Str(s)),
    };
    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && b.get(i + 1) == Some(&'*') {
            i += 2;
            while i < b.len() && !(b[i] == '*' && b.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
        } else if c == '#' {
            // preprocessor line
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == 'R' && b.get(i + 1) == Some(&'"') {
            let mut j = i + 2;
            let mut delim = String::new();
            while j < b.len() && b[j] != '(' {
                delim.push(b[j]);
                j += 1;
            }
            let close: Vec<char> = format!("){delim}\"").chars().collect();
            let start = j + 1;
            let mut k = start;
            while k + close.len() <= b.len() && b[k..k + close.len()] != close[..] {
                k += 1;
            }
            if k + close.len() > b.len() {
                return Err("a raw string literal does not end".into());
            }
            push_str(&mut out, b[start..k].iter().collect());
            i = k + close.len();
        } else if c == '"' {
            let mut s = String::new();
            i += 1;
            loop {
                match b.get(i) {
                    None => return Err("a string literal does not end".into()),
                    Some('"') => break,
                    Some('\\') => {
                        let e = *b.get(i + 1).ok_or("a string literal does not end")?;
                        s.push(match e {
                            'n' => '\n',
                            't' => '\t',
                            'r' => '\r',
                            '0' => '\0',
                            '\\' | '"' | '\'' => e,
                            other => return Err(format!("escape \\{other} is not handled")),
                        });
                        i += 2;
                    }
                    Some(ch) => {
                        s.push(*ch);
                        i += 1;
                    }
                }
            }
            i += 1;
            push_str(&mut out, s);
        } else if c.is_ascii_digit() {
            let s = i;
            while i < b.len() && b[i].is_ascii_alphanumeric() {
                i += 1;
            }
            out.push(Tok::Num(b[s..i].iter().collect()));
        } else if c.is_alphabetic() || c == '_' {
            let s = i;
            while i < b.len() && (b[i].is_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            out.push(Tok::Ident(b[s..i].iter().collect()));
        } else {
            out.push(Tok::Punct(c));
            i += 1;
        }
    }
    Ok(out)
}

#[derive(Default, Debug)]
pub struct Entry {
    pub version: i32,
    pub description: String,
    pub check: String,
    pub condition: String,
    pub matches: String,
    pub sql: String,
    pub content_schema_update: bool,
    pub force_interactive: bool,
}

/// The `ManifestEntry{ .field = value, ... }` initializers of a manifest header, in file order.
pub fn entries(src: &str) -> Result<Vec<Entry>, String> {
    let t = lex(src)?;
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if !(t[i] == Tok::Ident("ManifestEntry".into()) && t.get(i + 1) == Some(&Tok::Punct('{'))) {
            i += 1;
            continue;
        }
        i += 2;
        let mut e = Entry::default();
        let mut seen: Vec<String> = Vec::new();
        while t.get(i) != Some(&Tok::Punct('}')) {
            let (Some(Tok::Punct('.')), Some(Tok::Ident(field)), Some(Tok::Punct('='))) =
                (t.get(i), t.get(i + 1), t.get(i + 2))
            else {
                return Err(format!(
                    "entry {} ({}): `.field =` expected, found {:?}",
                    out.len(),
                    e.description,
                    t.get(i)
                ));
            };
            let value = t.get(i + 3).ok_or("the file ends inside an entry")?;
            let text = || match value {
                Tok::Str(s) => Ok(s.clone()),
                other => Err(format!(
                    "{field} of entry {}: a string expected, found {other:?}",
                    out.len()
                )),
            };
            let flag = || match value {
                Tok::Ident(s) if s == "true" => Ok(true),
                Tok::Ident(s) if s == "false" => Ok(false),
                other => Err(format!(
                    "{field} of entry {}: true or false expected, found {other:?}",
                    out.len()
                )),
            };
            match field.as_str() {
                "version" => match value {
                    Tok::Num(n) => e.version = n.parse().map_err(|_| format!("version {n}"))?,
                    other => return Err(format!("version of entry {}: {other:?}", out.len())),
                },
                "description" => e.description = text()?,
                "check" => e.check = text()?,
                "condition" => e.condition = text()?,
                "match" => e.matches = text()?,
                "sql" => e.sql = text()?,
                "content_schema_update" => e.content_schema_update = flag()?,
                "force_interactive" => e.force_interactive = flag()?,
                other => return Err(format!("entry {}: field {other} is not known", out.len())),
            }
            if seen.contains(field) {
                return Err(format!("entry {}: {field} is set twice", out.len()));
            }
            seen.push(field.clone());
            i += 4;
            if t.get(i) == Some(&Tok::Punct(',')) {
                i += 1;
            }
        }
        for need in ["version", "description", "check", "condition", "sql"] {
            if !seen.iter().any(|s| s == need) {
                return Err(format!(
                    "entry {} ({}): no {need}",
                    out.len(),
                    e.description
                ));
            }
        }
        out.push(e);
        i += 1;
    }
    Ok(out)
}

/// `#define NAME <integer>` of version.h.
fn define(src: &str, name: &str) -> Result<i32, String> {
    src.lines()
        .find_map(|l| {
            let mut w = l.split_whitespace();
            (w.next() == Some("#define") && w.next() == Some(name))
                .then(|| w.next().and_then(|n| n.parse().ok()))
                .flatten()
        })
        .ok_or(format!("version.h: no #define {name}"))
}

/// A Rust string literal: an ordinary one when the text has neither `"`, `\` nor a line break, else a raw
/// one with as many `#` as it needs.
fn lit(s: &str) -> String {
    if !s.contains(['"', '\\', '\n', '\r']) {
        return format!("\"{s}\"");
    }
    let mut hashes = 1;
    while s.contains(&format!("\"{}", "#".repeat(hashes))) {
        hashes += 1;
    }
    let h = "#".repeat(hashes);
    format!("r{h}\"{s}\"{h}")
}

pub fn generate(tree: &Path) -> Result<String, String> {
    let read = |rel: &str| {
        std::fs::read_to_string(tree.join(rel))
            .map_err(|e| format!("{}: {e}", tree.join(rel).display()))
    };
    let version = read("common/version.h")?;
    let main = entries(&read("common/database/database_update_manifest.h")?)?;
    let custom = entries(&read("common/database/database_update_manifest_custom.h")?)?;
    let bots = entries(&read("common/database/database_update_manifest_bots.h")?)?;
    let mut o = String::new();
    o.push_str(
        "//! Written by `eqdb-gen --update-manifest <EQEmu tree>` from upstream's\n\
         //! `common/database/database_update_manifest.h`, `database_update_manifest_custom.h`,\n\
         //! `database_update_manifest_bots.h` and `common/version.h`. Do not edit: run the generator again.\n\n\
         use crate::Entry;\n\n",
    );
    for name in [
        "CURRENT_BINARY_DATABASE_VERSION",
        "CUSTOM_BINARY_DATABASE_VERSION",
        "CURRENT_BINARY_BOTS_DATABASE_VERSION",
    ] {
        writeln!(o, "pub const {name}: i32 = {};", define(&version, name)?).unwrap();
    }
    for (name, list) in [
        ("MANIFEST", &main),
        ("MANIFEST_CUSTOM", &custom),
        ("MANIFEST_BOTS", &bots),
    ] {
        writeln!(o, "\npub static {name}: &[Entry] = &[").unwrap();
        for e in list {
            writeln!(o, "    Entry {{").unwrap();
            writeln!(o, "        version: {},", e.version).unwrap();
            writeln!(o, "        description: {},", lit(&e.description)).unwrap();
            writeln!(o, "        check: {},", lit(&e.check)).unwrap();
            writeln!(o, "        condition: {},", lit(&e.condition)).unwrap();
            writeln!(o, "        matches: {},", lit(&e.matches)).unwrap();
            writeln!(o, "        sql: {},", lit(&e.sql)).unwrap();
            writeln!(
                o,
                "        content_schema_update: {},",
                e.content_schema_update
            )
            .unwrap();
            writeln!(o, "        force_interactive: {},", e.force_interactive).unwrap();
            writeln!(o, "    }},").unwrap();
        }
        writeln!(o, "];").unwrap();
    }
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_of_a_header() {
        let src = r##"
#include "x.h"
std::vector<ManifestEntry> manifest_entries = {
	ManifestEntry{
		.version = 9000,
		.description = "a.sql",
		.check = "SHOW TABLES LIKE 'x'", // a comment with "quotes"
		.condition = "empty",
		.match = "",
		.sql = R"(
CREATE TABLE `x` (`id` int); -- not // a C++ comment
)"
	},
	ManifestEntry{
		.version = 9001,
		.description = "b" "c",
		.check = "SELECT \"q\"",
		.condition = "missing",
		.match = "m",
		.sql = R"sql(a)"b)sql",
		.content_schema_update = true,
		.force_interactive = true,
	},
//	ManifestEntry{
//		.version = 9002,
//	}
};
"##;
        let e = entries(src).unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!((e[0].version, e[0].description.as_str()), (9000, "a.sql"));
        assert_eq!(
            e[0].sql,
            "\nCREATE TABLE `x` (`id` int); -- not // a C++ comment\n"
        );
        assert!(!e[0].content_schema_update && !e[0].force_interactive);
        assert_eq!(e[1].description, "bc");
        assert_eq!(e[1].check, "SELECT \"q\"");
        assert_eq!(e[1].sql, "a)\"b");
        assert!(e[1].content_schema_update && e[1].force_interactive);
    }

    #[test]
    fn literals() {
        assert_eq!(lit("a b"), "\"a b\"");
        assert_eq!(lit("a\"b"), "r#\"a\"b\"#");
        assert_eq!(lit("a\"#b\nc"), "r##\"a\"#b\nc\"##");
    }
}
