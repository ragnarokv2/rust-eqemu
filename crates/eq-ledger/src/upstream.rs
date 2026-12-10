//! `eq-ledger extract <upstream>`: the inventories of the C++ tree, written as tab-separated files to
//! `docs/ledger/upstream/`. They are committed, so the ledger is rebuilt without the C++ tree.

use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub type Rows = Vec<Vec<String>>;

fn read(p: &Path) -> Result<String, String> {
    std::fs::read(p)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(|e| format!("{}: {e}", p.display()))
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect(s)
}

/// Every file under `dir` (recursive) with one of the extensions, as paths relative to `root`, sorted.
fn files(root: &Path, dir: &str, exts: &[&str]) -> Vec<String> {
    fn walk(root: &Path, d: &Path, exts: &[&str], out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, exts, out);
            } else if exts.is_empty()
                || p.extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| exts.contains(&x))
            {
                out.push(
                    p.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &root.join(dir), exts, &mut out);
    out.sort();
    out
}

pub struct File {
    pub name: &'static str,
    pub what: &'static str,
    pub columns: &'static [&'static str],
    pub rows: Rows,
}

pub fn extract(up: &Path) -> Result<Vec<File>, String> {
    Ok(vec![
        File {
            name: "zone_client_opcodes",
            what: "ConnectedOpcodes / ConnectingOpcodes entries of zone/client_packet.cpp; rof2_number = the opcode's number in utils/patches/patch_RoF2.conf (empty: none or 0); rof2_decode = a D() line of common/patches/rof2_ops.h; size_check = the first test of the packet's size in the handler, or 'reads nothing' when the handler never names the packet",
            columns: &[
                "opcode",
                "table",
                "handler",
                "rof2_number",
                "rof2_decode",
                "size_check",
            ],
            rows: zone_client_opcodes(up)?,
        },
        File {
            name: "world_client_opcodes",
            what: "case OP_x labels of world/client.cpp; rof2_number = the opcode's number in utils/patches/patch_RoF2.conf (empty: none or 0)",
            columns: &["opcode", "rof2_number"],
            rows: world_client_opcodes(up)?,
        },
        File {
            name: "server_opcodes",
            what: "ServerOP_x a program handles: case labels and OnMessage registrations, with the number of common/servertalk.h and common/shared_tasks.h",
            columns: &["program", "opcode", "number", "files"],
            rows: server_opcodes(up)?,
        },
        File {
            name: "gm_commands",
            what: "command_add calls of zone/command.cpp",
            columns: &["command", "status", "function"],
            rows: gm_commands(up)?,
        },
        File {
            name: "gm_sub_commands",
            what: "Cmd{.cmd, .fn} entries of zone/gm_commands/{set,show,find}.cpp",
            columns: &["command", "sub", "function"],
            rows: gm_sub_commands(up)?,
        },
        File {
            name: "quest_events",
            what: "zone/event_codes.h with the Lua function name of LuaEvents (zone/lua_parser.cpp)",
            columns: &["id", "code", "lua"],
            rows: quest_events(up)?,
        },
        File {
            name: "lua_api",
            what: "luabind registrations of zone/lua_*.cpp: .def (method), luabind::def (function), luabind::value (constant), .property/.def_readwrite (property); registrations = overloads",
            columns: &["class", "name", "kind", "registrations", "file"],
            rows: lua_api(up)?,
        },
        File {
            name: "spell_effects",
            what: "namespace SpellEffect of common/spdat.h; uses = files of zone/, world/ and common/ that name the id, with the number of times",
            columns: &["id", "name", "uses"],
            rows: spell_effects(up)?,
        },
        File {
            name: "rules",
            what: "RULE_INT / RULE_REAL / RULE_BOOL / RULE_STRING of common/ruletypes.h",
            columns: &["rule", "type"],
            rows: rules(up)?,
        },
        File {
            name: "functions",
            what: "function definitions (a body at namespace level) in the .cpp files of the server programs; definitions = bodies with that name in the file",
            columns: &["file", "name", "definitions"],
            rows: functions(up)?,
        },
        File {
            name: "db_tables",
            what: "common/repositories/base/base_<table>_repository.h",
            columns: &["table"],
            rows: db_tables(up)?,
        },
        File {
            name: "db_updates",
            what: "ManifestEntry of common/database/database_update_manifest.h, database_update_manifest_custom.h and database_update_manifest_bots.h",
            columns: &["manifest", "version", "description"],
            rows: db_updates(up)?,
        },
        File {
            name: "dev_tools",
            what: "program files under utils/ (not deprecated, not the data folders), with their line count",
            columns: &["program", "file", "lines"],
            rows: dev_tools(up)?,
        },
    ])
}

fn zone_client_opcodes(up: &Path) -> Result<Rows, String> {
    let src = read(&up.join("zone/client_packet.cpp"))?;
    let r = re(r"(Connected|Connecting)Opcodes\[(OP_\w+)\]\s*=\s*&Client::(\w+)");
    let number = rof2_numbers(up)?;
    let decodes: BTreeSet<String> = re(r"(?m)^\s*D\((OP_\w+)\)")
        .captures_iter(&strip(&read(&up.join("common/patches/rof2_ops.h"))?))
        .map(|c| c[1].to_string())
        .collect();
    let checks = size_checks(&src);
    let mut rows: Rows = r
        .captures_iter(&src)
        .map(|c| {
            vec![
                c[2].to_string(),
                c[1].to_lowercase(),
                c[3].to_string(),
                match number.get(&c[2]) {
                    Some(n) if *n != 0 => format!("0x{n:04x}"),
                    _ => String::new(),
                },
                if decodes.contains(&c[2]) { "yes" } else { "" }.to_string(),
                checks.get(&c[3]).cloned().unwrap_or_default(),
            ]
        })
        .collect();
    rows.sort();
    rows.dedup();
    Ok(rows)
}

/// For each `void Client::Handle_x(const EQApplicationPacket *app)` of zone/client_packet.cpp: the first
/// test of the packet's size in its body (`app->size != sizeof(X)` or `VERIFY_PACKET_LENGTH(.., X)`, as
/// written, spaces removed), or "reads nothing" when the body never names `app`. No entry for a handler
/// that reads the packet without such a test.
fn size_checks(src: &str) -> BTreeMap<String, String> {
    let text = strip(src);
    let b = text.as_bytes();
    let head =
        re(r"void\s+Client::(Handle_\w+)\s*\(\s*const\s+EQApplicationPacket\s*\*\s*app\s*\)\s*\{");
    let check = re(
        r"app->size\s*(?:!=|<=|>=|==|<|>)\s*(?:sizeof\s*\(\s*\w+\s*\)|\d+)|VERIFY_PACKET_LENGTH\s*\([^)]*\)",
    );
    let names = re(r"\bapp\b");
    let mut out = BTreeMap::new();
    for c in head.captures_iter(&text) {
        let start = c.get(0).map_or(0, |m| m.end());
        let (mut depth, mut end) = (1, start);
        while end < b.len() && depth > 0 {
            match b[end] {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            end += 1;
        }
        let body = &text[start..end];
        let found = match check.find(body) {
            Some(m) => m.as_str().split_whitespace().collect::<String>(),
            None if !names.is_match(body) => "reads nothing".to_string(),
            None => continue,
        };
        out.insert(c[1].to_string(), found);
    }
    out
}

fn world_client_opcodes(up: &Path) -> Result<Rows, String> {
    let src = strip(&read(&up.join("world/client.cpp"))?);
    let r = re(r"\bcase\s+(OP_\w+)\s*:");
    let set: BTreeSet<String> = r.captures_iter(&src).map(|c| c[1].to_string()).collect();
    let number = rof2_numbers(up)?;
    Ok(set
        .into_iter()
        .map(|o| {
            let n = match number.get(&o) {
                Some(n) if *n != 0 => format!("0x{n:04x}"),
                _ => String::new(),
            };
            vec![o, n]
        })
        .collect())
}

/// `OP_x=0x....` lines of utils/patches/patch_RoF2.conf (a commented-out line is not one).
fn rof2_numbers(up: &Path) -> Result<BTreeMap<String, u32>, String> {
    Ok(re(r"(?m)^\s*(OP_\w+)\s*=\s*0x([0-9A-Fa-f]+)")
        .captures_iter(&read(&up.join("utils/patches/patch_RoF2.conf"))?)
        .filter_map(|c| Some((c[1].to_string(), u32::from_str_radix(&c[2], 16).ok()?)))
        .collect())
}

pub const PROGRAMS: &[&str] = &[
    "zone",
    "world",
    "loginserver",
    "ucs",
    "queryserv",
    "eqlaunch",
    "shared_memory",
    "client_files",
];

fn server_opcodes(up: &Path) -> Result<Rows, String> {
    let def = re(r"(?m)^#define\s+(ServerOP_\w+)\s+(0x[0-9A-Fa-f]+|\d+)");
    let mut number = BTreeMap::new();
    for h in ["common/servertalk.h", "common/shared_tasks.h"] {
        for c in def.captures_iter(&read(&up.join(h))?) {
            let n = crate::rs_lex::num(&c[2]).unwrap_or(-1);
            number.insert(c[1].to_string(), n);
        }
    }
    let case = re(r"\bcase\s+(ServerOP_\w+)\s*:|OnMessage\(\s*(ServerOP_\w+)\s*,");
    let mut by: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for prog in PROGRAMS {
        for f in files(up, prog, &["cpp"]) {
            let src = strip(&read(&up.join(&f))?);
            for c in case.captures_iter(&src) {
                let op = c.get(1).or(c.get(2)).unwrap().as_str().to_string();
                by.entry((prog.to_string(), op))
                    .or_default()
                    .insert(f.clone());
            }
        }
    }
    Ok(by
        .into_iter()
        .map(|((prog, op), fs)| {
            let n = number
                .get(&op)
                .map_or("?".to_string(), |n| format!("0x{n:04x}"));
            vec![prog, op, n, fs.into_iter().collect::<Vec<_>>().join(" ")]
        })
        .collect())
}

fn gm_commands(up: &Path) -> Result<Rows, String> {
    let src = strip_comments(&read(&up.join("zone/command.cpp"))?);
    let r =
        re(r#"command_add\(\s*"(\w+)"\s*,\s*"(?:[^"\\]|\\.)*"\s*,\s*([\w:]+)\s*,\s*(\w+)\s*\)"#);
    let mut rows: Rows = r
        .captures_iter(&src)
        .map(|c| vec![c[1].to_string(), c[2].to_string(), c[3].to_string()])
        .collect();
    rows.sort();
    Ok(rows)
}

fn gm_sub_commands(up: &Path) -> Result<Rows, String> {
    let r = re(r#"Cmd\{\s*\.cmd\s*=\s*"(\w+)"[^}]*?\.fn\s*=\s*(\w+)"#);
    let mut rows = Rows::new();
    for cmd in ["set", "show", "find"] {
        let src = strip_comments(&read(&up.join(format!("zone/gm_commands/{cmd}.cpp")))?);
        for c in r.captures_iter(&src) {
            rows.push(vec![cmd.to_string(), c[1].to_string(), c[2].to_string()]);
        }
    }
    rows.sort();
    Ok(rows)
}

fn quest_events(up: &Path) -> Result<Rows, String> {
    let codes_src = strip(&read(&up.join("zone/event_codes.h"))?);
    let codes: Vec<String> = re(r"(?m)^\s*(EVENT_\w+)\s*(?:=\s*\d+\s*)?,")
        .captures_iter(&codes_src)
        .map(|c| c[1].to_string())
        .collect();
    let lua_src = strip_comments(&read(&up.join("zone/lua_parser.cpp"))?);
    let start = lua_src
        .find("LuaEvents[")
        .ok_or("LuaEvents not found in zone/lua_parser.cpp")?;
    let end = start + lua_src[start..].find("};").ok_or("LuaEvents has no end")?;
    let names: Vec<String> = re(r#""(event_\w+)""#)
        .captures_iter(&lua_src[start..end])
        .map(|c| c[1].to_string())
        .collect();
    // the codes after the last name (two bot events at 1d9cb5c) have no Lua function
    if names.len() > codes.len() {
        return Err(format!(
            "event_codes.h has {} codes, LuaEvents {} names",
            codes.len(),
            names.len()
        ));
    }
    Ok(codes
        .into_iter()
        .enumerate()
        .map(|(i, c)| vec![i.to_string(), c, names.get(i).cloned().unwrap_or_default()])
        .collect())
}

fn lua_api(up: &Path) -> Result<Rows, String> {
    let r = re(
        r#"luabind::(?:class_<[^>]*>|namespace_)\(\s*"(\w+)"\s*\)|\.def\(\s*"(\w+)"|luabind::def\(\s*"(\w+)"|luabind::value\(\s*"(\w+)"|\.(?:property|def_readwrite|def_readonly)\(\s*"(\w+)""#,
    );
    let mut count: BTreeMap<(String, String, &str, String), u32> = BTreeMap::new();
    for f in files(up, "zone", &["cpp"]) {
        let base = f.rsplit('/').next().unwrap();
        if !base.starts_with("lua_") || f.matches('/').count() != 1 {
            continue;
        }
        let src = strip_comments(&read(&up.join(&f))?);
        let mut scope = String::new();
        for c in r.captures_iter(&src) {
            if let Some(m) = c.get(1) {
                scope = m.as_str().to_string();
                continue;
            }
            let (name, kind) = if let Some(m) = c.get(2) {
                (m, "method")
            } else if let Some(m) = c.get(3) {
                (m, "function")
            } else if let Some(m) = c.get(4) {
                (m, "constant")
            } else {
                (c.get(5).unwrap(), "property")
            };
            *count
                .entry((scope.clone(), name.as_str().to_string(), kind, f.clone()))
                .or_default() += 1;
        }
    }
    Ok(count
        .into_iter()
        .map(|((class, name, kind, f), n)| vec![class, name, kind.to_string(), n.to_string(), f])
        .collect())
}

fn spell_effects(up: &Path) -> Result<Rows, String> {
    let h = read(&up.join("common/spdat.h"))?;
    let start = h
        .find("namespace SpellEffect {")
        .ok_or("namespace SpellEffect not found in common/spdat.h")?;
    let end = start
        + h[start..]
            .find("\n}")
            .ok_or("namespace SpellEffect has no end")?;
    let ids: Vec<(u32, String)> = re(r"(?m)^\s*constexpr\s+int\s+(\w+)\s*=\s*(\d+)\s*;")
        .captures_iter(&h[start..end])
        .map(|c| (c[2].parse().unwrap(), c[1].to_string()))
        .collect();
    let name = re(r"\bSpellEffect::(\w+)");
    let mut uses: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    for dir in ["zone", "world", "common"] {
        for f in files(up, dir, &["cpp", "h"]) {
            let src = strip_comments(&read(&up.join(&f))?);
            for c in name.captures_iter(&src) {
                *uses
                    .entry(c[1].to_string())
                    .or_default()
                    .entry(f.clone())
                    .or_default() += 1;
            }
        }
    }
    Ok(ids
        .into_iter()
        .map(|(id, n)| {
            let u = uses.get(&n).map_or(String::new(), |m| {
                m.iter()
                    .map(|(f, c)| format!("{f}:{c}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            vec![id.to_string(), n, u]
        })
        .collect())
}

fn rules(up: &Path) -> Result<Rows, String> {
    let src = strip_comments(&read(&up.join("common/ruletypes.h"))?);
    Ok(
        re(r"(?m)^\s*RULE_(INT|REAL|BOOL|STRING)\s*\(\s*(\w+)\s*,\s*(\w+)\s*,")
            .captures_iter(&src)
            .map(|c| vec![format!("{}:{}", &c[2], &c[3]), c[1].to_lowercase()])
            .collect(),
    )
}

fn db_tables(up: &Path) -> Result<Rows, String> {
    let r = re(r"^common/repositories/base/base_(\w+)_repository\.h$");
    Ok(files(up, "common/repositories/base", &["h"])
        .iter()
        .filter_map(|f| r.captures(f).map(|c| vec![c[1].to_string()]))
        .collect())
}

fn db_updates(up: &Path) -> Result<Rows, String> {
    let r = re(r#"\.version\s*=\s*(\d+)\s*,\s*\.description\s*=\s*"((?:[^"\\]|\\.)*)""#);
    let mut rows = Rows::new();
    for (label, f) in [
        ("main", "common/database/database_update_manifest.h"),
        (
            "custom",
            "common/database/database_update_manifest_custom.h",
        ),
        ("bots", "common/database/database_update_manifest_bots.h"),
    ] {
        // the manifests end with commented-out example entries
        let src = strip_comments(&read(&up.join(f))?);
        for c in r.captures_iter(&src) {
            rows.push(vec![label.to_string(), c[1].to_string(), c[2].to_string()]);
        }
    }
    Ok(rows)
}

/// The program folders of `utils/` and the single-file programs of `utils/scripts`.
fn dev_tools(up: &Path) -> Result<Rows, String> {
    const CODE: &[&str] = &["cs", "cpp", "h", "go", "js", "pl", "py", "sh", "ps1"];
    let mut rows = Rows::new();
    for prog in [
        "EQExtractor2",
        "TaskMaster",
        "doc_scripts",
        "raceconstantrename",
        "combat-sim",
        "xmltojson",
    ] {
        let dir = format!("utils/{prog}");
        let mut lines = 0;
        let mut n = 0;
        for f in files(up, &dir, CODE) {
            lines += read(&up.join(&f))?.lines().count();
            n += 1;
        }
        rows.push(vec![dir, format!("{n} files"), lines.to_string()]);
    }
    for f in files(up, "utils/scripts", &[]) {
        let p = PathBuf::from(&f);
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
        let base = p.file_name().unwrap().to_string_lossy().to_string();
        if CODE.contains(&ext) || base == "import_showeq" {
            let lines = read(&up.join(&f))?.lines().count();
            rows.push(vec![f.clone(), base, lines.to_string()]);
        }
    }
    Ok(rows)
}

fn functions(up: &Path) -> Result<Rows, String> {
    let mut rows = Rows::new();
    for dir in PROGRAMS.iter().copied().chain(["common"]) {
        for f in files(up, dir, &["cpp"]) {
            let src = read(&up.join(&f))?;
            let mut count: BTreeMap<String, u32> = BTreeMap::new();
            for name in cpp_functions(&src) {
                *count.entry(name).or_default() += 1;
            }
            for (name, n) in count {
                rows.push(vec![f.clone(), name, n.to_string()]);
            }
        }
    }
    Ok(rows)
}

/// The source with comments replaced by spaces (newlines kept); string literals stay.
pub fn strip_comments(src: &str) -> String {
    strip_impl(src, false)
}

/// The source with comments, string literals and char literals replaced by spaces (newlines kept).
pub fn strip(src: &str) -> String {
    strip_impl(src, true)
}

fn strip_impl(src: &str, strings: bool) -> String {
    let b: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    let n = b.len();
    let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
    while i < n {
        let c = b[i];
        if c == '/' && i + 1 < n && b[i + 1] == '/' {
            while i < n && b[i] != '\n' {
                out.push(' ');
                i += 1;
            }
        } else if c == '/' && i + 1 < n && b[i + 1] == '*' {
            out.push_str("  ");
            i += 2;
            while i < n && !(b[i] == '*' && i + 1 < n && b[i + 1] == '/') {
                out.push(blank(b[i]));
                i += 1;
            }
            if i < n {
                out.push_str("  ");
                i += 2;
            }
        } else if c == '"' || (c == '\'' && !(i > 0 && b[i - 1].is_ascii_alphanumeric())) {
            // a string or char literal (a quote after a digit is a C++14 digit separator)
            let q = c;
            out.push(if strings { ' ' } else { c });
            i += 1;
            while i < n && b[i] != q && b[i] != '\n' {
                if b[i] == '\\' && i + 1 < n {
                    out.push(if strings { ' ' } else { b[i] });
                    i += 1;
                }
                out.push(if strings { blank(b[i]) } else { b[i] });
                i += 1;
            }
            if i < n && b[i] == q {
                out.push(if strings { ' ' } else { q });
                i += 1;
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// The names of the functions a C++ source file defines: a header followed by `{` where every open
/// brace is a namespace or `extern "C"` block. Member functions written inside a class body are not
/// found (the .cpp files of the tree define them outside).
pub fn cpp_functions(src: &str) -> Vec<String> {
    let s = strip(src);
    // preprocessor lines (with their continuations) are blanked
    let mut text = String::with_capacity(s.len());
    let mut cont = false;
    for line in s.split('\n') {
        if cont || line.trim_start().starts_with('#') {
            cont = line.trim_end().ends_with('\\');
            text.push_str(&" ".repeat(line.len()));
        } else {
            text.push_str(line);
        }
        text.push('\n');
    }
    let b = text.as_bytes();
    let cand = re(
        r"((?:[A-Za-z_]\w*\s*::\s*)*~?[A-Za-z_]\w*|(?:[A-Za-z_]\w*\s*::\s*)*operator\s*(?:\(\s*\)|[^\s(]+))\s*\(",
    );
    let mut out = Vec::new();
    // true = a namespace brace, false = any other brace
    let mut stack: Vec<bool> = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'{' => {
                let top = stack.iter().all(|x| *x);
                let mut ns = false;
                if top {
                    let header = &text[start..i];
                    let h = header.trim();
                    if h.starts_with("namespace") || h.starts_with("extern") && !h.contains('(') {
                        ns = true;
                    } else if let Some(name) = function_name(header, &cand) {
                        out.push(name);
                    }
                }
                stack.push(ns);
                start = i + 1;
            }
            b'}' => {
                stack.pop();
                start = i + 1;
            }
            b';' if stack.iter().all(|x| *x) => start = i + 1,
            _ => {}
        }
        i += 1;
    }
    out
}

fn function_name(header: &str, cand: &Regex) -> Option<String> {
    const KEYWORDS: &[&str] = &[
        "if",
        "while",
        "for",
        "switch",
        "return",
        "sizeof",
        "decltype",
        "alignas",
        "noexcept",
        "throw",
        "catch",
        "static_assert",
        "defined",
        "__attribute__",
        "__declspec",
        "alignof",
        "typeid",
        "new",
        "delete",
    ];
    let h = header;
    let first = h
        .trim_start()
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()?;
    if ["class", "struct", "enum", "union", "typedef", "using"].contains(&first) {
        return None;
    }
    for m in cand.captures_iter(h) {
        let whole = m.get(0).unwrap();
        let name: String = m[1].chars().filter(|c| !c.is_whitespace()).collect();
        let before = &h[..whole.start()];
        // not inside template arguments or parentheses, and no initializer before it
        let angle = before.matches('<').count() as i32 - before.matches('>').count() as i32
            + before.matches("->").count() as i32;
        let paren = before.matches('(').count() as i32 - before.matches(')').count() as i32;
        if angle != 0 || paren != 0 {
            continue;
        }
        if before.contains('=') && !before.contains("operator") {
            return None;
        }
        let last = name.rsplit("::").next().unwrap_or(&name);
        if KEYWORDS.contains(&last) {
            continue;
        }
        // after the parameter list: nothing, qualifiers, a trailing return type or an initializer list
        let open = whole.end() - 1;
        let mut depth = 0i32;
        let mut close = None;
        for (k, c) in h[open..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(open + k);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close?;
        let mut rest = h[close + 1..].trim();
        loop {
            let before = rest;
            for q in [
                "const", "noexcept", "override", "final", "volatile", "&&", "&",
            ] {
                if let Some(r) = rest.strip_prefix(q) {
                    rest = r.trim_start();
                }
            }
            if rest == before {
                break;
            }
        }
        if !(rest.is_empty() || rest.starts_with(':') || rest.starts_with("->")) {
            continue;
        }
        if name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            return None;
        }
        return Some(name);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_function_definitions() {
        let src = r#"
#include "x.h"
#define M(a) \
    a {
namespace EQ {
// void Commented::Out() {
static const char *names[] = { "a", "b" };
std::vector<std::string> Client::Names(int a, const char *b = "}{") const
{
    if (a) { return {}; }
    auto f = [&](int x) { return x; };
    return {};
}
Mob::Mob(int a) : Entity(a), hp(0) {
}
Mob::~Mob() {}
}
void command_test(Client *c, const Seperator *sep) { }
void declared_only(int a);
bool operator<(const A &a, const A &b) { return a.x < b.x; }
std::function<void(int)> Zone::Hook() { return nullptr; }
struct Local { int f() { return 1; } };
template <typename T> T Clamp(T v, T lo) { return v < lo ? lo : v; }
int ZoneDatabase::Count() noexcept { return 0; }
"#;
        assert_eq!(
            cpp_functions(src),
            [
                "Client::Names",
                "Mob::Mob",
                "Mob::~Mob",
                "command_test",
                "operator<",
                "Zone::Hook",
                "Clamp",
                "ZoneDatabase::Count"
            ]
        );
    }
}
