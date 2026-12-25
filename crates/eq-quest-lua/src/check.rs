//! Checks a quests folder without a server (`quest-check`): every Lua file parses, the `eq.` names,
//! constants and methods it uses exist in this build's bindings ([`crate::api_list`]), event functions
//! have real names, and each file sits where [`crate::QuestEngine`] looks for it.
//!
//! shortcut: names are read from the tokens, not from a parse tree, so a method is checked against the
//! methods of every class (the receiver's type is not known) and a name a script defines anywhere in
//! the folder is accepted everywhere.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::mods::{CHECKED, HOOKS};
use crate::{Event, LuaExtension, api_list, is_setting_name};

/// What the database says can have a script. Without it any NPC, item and spell file name passes.
#[derive(Default)]
pub struct Names {
    /// `npc_types` id and name
    pub npcs: Vec<(u32, String)>,
    /// `script_<scriptfileid>`, else the charm file, else the item id
    pub item_scripts: HashSet<String>,
    pub spells: HashSet<u32>,
    /// `zone.short_name`
    pub zones: HashSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub file: PathBuf,
    pub line: u32,
    pub error: bool,
    pub message: String,
}

#[derive(Default)]
pub struct Report {
    pub findings: Vec<Finding>,
    pub lua_files: usize,
    pub perl_files: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Name,
    Str,
    Other,
}

struct Tok<'a> {
    kind: Kind,
    text: &'a [u8],
    line: u32,
}

/// The `[==[ ... ]==]` bracket opening at `i`: (its content, the index after it).
fn long_bracket(s: &[u8], i: usize) -> Option<(&[u8], usize)> {
    if s.get(i) != Some(&b'[') {
        return None;
    }
    let level = s[i + 1..].iter().take_while(|c| **c == b'=').count();
    if s.get(i + 1 + level) != Some(&b'[') {
        return None;
    }
    let start = i + level + 2;
    let close: Vec<u8> = [&b"]"[..], &vec![b'='; level], b"]"].concat();
    let len = s[start..]
        .windows(close.len())
        .position(|w| w == close)
        .unwrap_or(s.len() - start);
    Some((
        &s[start..start + len],
        (start + len + close.len()).min(s.len()),
    ))
}

fn lex(s: &[u8]) -> Vec<Tok<'_>> {
    // a byte order mark is not part of the first word (LuaJIT skips it)
    let s = s.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(s);
    let mut out = Vec::new();
    let (mut i, mut line) = (0, 1);
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80;
    while i < s.len() {
        let c = s[i];
        let start = i;
        let mut tok = None;
        if c.is_ascii_whitespace() {
            i += 1;
        } else if s[i..].starts_with(b"--") {
            match long_bracket(s, i + 2) {
                Some((_, end)) => i = end,
                None => {
                    while i < s.len() && s[i] != b'\n' {
                        i += 1;
                    }
                }
            }
        } else if c == b'"' || c == b'\'' {
            i += 1;
            while i < s.len() && s[i] != c && s[i] != b'\n' {
                i += if s[i] == b'\\' { 2 } else { 1 };
            }
            tok = Some((Kind::Str, &s[start + 1..i.min(s.len())]));
            i = (i + 1).min(s.len());
        } else if let Some((body, end)) = long_bracket(s, i) {
            tok = Some((Kind::Str, body));
            i = end;
        } else if word(c) {
            let number = c.is_ascii_digit();
            while i < s.len() && (word(s[i]) || (number && s[i] == b'.')) {
                i += 1;
            }
            let kind = if number { Kind::Other } else { Kind::Name };
            tok = Some((kind, &s[start..i]));
        } else {
            let len = [&b"..."[..], b"..", b"==", b"~=", b"<=", b">=", b"::"]
                .iter()
                .find(|p| s[i..].starts_with(p))
                .map_or(1, |p| p.len());
            i += len;
            tok = Some((Kind::Other, &s[start..i]));
        }
        if let Some((kind, text)) = tok {
            out.push(Tok { kind, text, line });
        }
        line += s[start..i.min(s.len())]
            .iter()
            .filter(|c| **c == b'\n')
            .count() as u32;
    }
    out
}

fn name<'a>(t: &[Tok<'a>], i: usize) -> Option<&'a [u8]> {
    t.get(i).filter(|t| t.kind == Kind::Name).map(|t| t.text)
}

fn is(t: &[Tok], i: usize, text: &str) -> bool {
    t.get(i)
        .is_some_and(|t| t.kind != Kind::Str && t.text == text.as_bytes())
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The names scripts make themselves, and the modules they name.
#[derive(Default)]
struct Defined {
    /// `function A.b`, `A.b =`
    members: HashSet<(String, String)>,
    /// every name that can be called as a method: the above and `b = function`
    methods: HashSet<String>,
    /// the arguments of `require` / `dofile` / `loadfile`, as paths without `.lua`
    required: HashSet<String>,
}

impl Defined {
    fn add(&mut self, t: &[Tok]) {
        for i in 0..t.len() {
            // `M["Go"] = ...`
            if is(t, i, "[")
                && is(t, i + 2, "]")
                && is(t, i + 3, "=")
                && let Some(s) = t.get(i + 1).filter(|t| t.kind == Kind::Str)
            {
                self.methods.insert(lossy(s.text));
            }
            let Some(n) = name(t, i) else { continue };
            if matches!(n, b"require" | b"dofile" | b"loadfile") {
                let j = i + 1 + usize::from(is(t, i + 1, "("));
                if let Some(s) = t.get(j).filter(|t| t.kind == Kind::Str) {
                    let mut m = lossy(s.text);
                    m = m.strip_suffix(".lua").unwrap_or(&m).to_string();
                    if n == b"require" {
                        m = m.replace('.', "/");
                    }
                    // an empty name would match every file
                    if !m.is_empty() {
                        self.required.insert(m);
                    }
                }
            }
            if is(t, i + 1, "=") && is(t, i + 2, "function") {
                self.methods.insert(lossy(n));
            }
            if (is(t, i + 1, ".") || is(t, i + 1, ":"))
                && let Some(b) = name(t, i + 2)
                && (is(t, i + 3, "=") || in_function_name(t, i))
            {
                self.members.insert((lossy(n), lossy(b)));
                self.methods.insert(lossy(b));
            }
        }
    }
}

/// Is name `i` part of `function a.b.c`'s name?
fn in_function_name(t: &[Tok], mut i: usize) -> bool {
    while i > 1 && is(t, i - 1, ".") && name(t, i - 2).is_some() {
        i -= 2;
    }
    i > 0 && is(t, i - 1, "function")
}

/// The script makes its own variable of this name, so `name.x` is not the server's table.
fn rebinds(t: &[Tok], n: &[u8]) -> bool {
    (0..t.len()).any(|i| {
        name(t, i) == Some(n)
            && (is(t, i + 1, "=") && !(i > 0 && is(t, i - 1, "."))
                || i > 0 && (is(t, i - 1, "local") || is(t, i - 1, "for"))
                || is_parameter(t, i))
    })
}

/// Is token `i` in the parameter list of a `function`?
fn is_parameter(t: &[Tok], i: usize) -> bool {
    let mut j = i;
    while j > 0 && (name(t, j - 1).is_some() || is(t, j - 1, ",")) {
        j -= 1;
    }
    j > 1 && is(t, j - 1, "(") && (0..j - 1).rev().take(4).any(|k| is(t, k, "function"))
}

struct Bindings {
    /// table -> its keys in a fresh state (`eq`, `Slot`, `string` ...)
    tables: BTreeMap<String, HashSet<String>>,
    methods: HashSet<String>,
    events: HashSet<&'static str>,
}

impl Bindings {
    fn new(ext: Option<LuaExtension>) -> Bindings {
        let mut tables: BTreeMap<String, HashSet<String>> = BTreeMap::new();
        // the methods of a Lua file handle: they are the language's, not a binding
        let mut methods: HashSet<String> = [
            "close", "flush", "lines", "read", "seek", "setvbuf", "write",
        ]
        .map(String::from)
        .into();
        let registered = api_list::registered_with(ext);
        // the classes an object can be of; `eq` and the constant tables are not among them
        let classes: HashSet<String> = registered
            .iter()
            .filter(|r| r.kind != "global")
            .map(|r| r.class.clone())
            .collect();
        for r in registered {
            if r.kind == "global" {
                // `Client:Foo` functions written in Lua, and `("x"):format()`
                if classes.contains(&r.class) || r.class == "string" {
                    methods.insert(r.name.clone());
                }
                tables.entry(r.class).or_default().insert(r.name);
            } else {
                methods.insert(r.name);
            }
        }
        // the whole of the global table and the loader's own state: not fixed sets
        tables.remove("_G");
        tables.remove("package");
        Bindings {
            tables,
            methods,
            events: Event::ALL.iter().map(|e| e.lua_name()).collect(),
        }
    }
}

fn check_names(
    b: &Bindings,
    d: &Defined,
    t: &[Tok],
    events: bool,
    out: &mut impl FnMut(u32, String),
) {
    let mut rebound: HashMap<&[u8], bool> = HashMap::new();
    for i in 0..t.len() {
        let Some(n) = name(t, i) else { continue };
        let line = t[i].line;
        let after_dot = i > 0 && (is(t, i - 1, ".") || is(t, i - 1, ":"));
        let after_function = i > 0 && is(t, i - 1, "function");
        if !after_dot
            && !after_function
            && is(t, i + 1, ".")
            && let Some(key) = name(t, i + 2)
            && !is(t, i + 3, "=")
        {
            let (table, key) = (lossy(n), lossy(key));
            if let Some(keys) = b.tables.get(&table)
                && !keys.contains(&key)
                && !d.members.contains(&(table.clone(), key.clone()))
                && (table == "eq" || !*rebound.entry(n).or_insert_with(|| rebinds(t, n)))
            {
                out(line, format!("{table}.{key} does not exist on this server"));
            }
        }
        // `x:name(...)`, `x:name "..."`, `x:name {...}`
        if i > 0
            && is(t, i - 1, ":")
            && !(i > 2 && is(t, i - 3, "function"))
            && (is(t, i + 1, "(")
                || is(t, i + 1, "{")
                || t.get(i + 1).is_some_and(|t| t.kind == Kind::Str))
        {
            let m = lossy(n);
            if !b.methods.contains(&m) && !d.methods.contains(&m) {
                out(line, format!("no object has a method :{m}()"));
            }
        }
        // `function event_x(` or `event_x = function`, in any capitals: the engine's names are all small
        let defines = after_function && !(i > 1 && is(t, i - 2, "local")) && is(t, i + 1, "(")
            || !after_dot
                && !(i > 0 && is(t, i - 1, "local"))
                && is(t, i + 1, "=")
                && is(t, i + 2, "function");
        if events && defines && n.to_ascii_lowercase().starts_with(b"event_") {
            let f = lossy(n);
            // a function the file also names elsewhere is one it calls or registers itself
            if !b.events.contains(f.as_str())
                && (0..t.len()).filter(|j| name(t, *j) == Some(n)).count() == 1
            {
                out(
                    line,
                    format!("{f} is not an event, so the server never calls it"),
                );
            }
        }
    }
}

/// Character edits (add, drop, change) from `a` to `b`.
fn distance(a: &[u8], b: &[u8]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let change = diagonal + usize::from(x != y);
            diagonal = row[j + 1];
            row[j + 1] = change.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// A function of a mod that looks like a hook's name but is not one, and that the file never calls.
fn check_hook_names(t: &[Tok], out: &mut impl FnMut(u32, String)) {
    let plain = |s: &str| s.replace('_', "").to_ascii_lowercase().into_bytes();
    let hooks: Vec<&str> = HOOKS
        .into_iter()
        .chain(CHECKED.iter().map(|c| c.0))
        .collect();
    for i in 0..t.len() {
        let Some(n) = name(t, i) else { continue };
        let defines = i > 0 && is(t, i - 1, "function") && is(t, i + 1, "(")
            || is(t, i + 1, "=")
                && is(t, i + 2, "function")
                && !(i > 0 && (is(t, i - 1, ".") || is(t, i - 1, ":")));
        let local = i > 0 && is(t, i - 1, "local") || i > 1 && is(t, i - 2, "local");
        let n = lossy(n);
        if !defines
            || local
            || hooks.contains(&n.as_str())
            || (0..t.len())
                .filter(|j| name(t, *j) == Some(n.as_bytes()))
                .count()
                > 1
        {
            continue;
        }
        let near = hooks
            .iter()
            .map(|h| (distance(&plain(&n), &plain(h)), h))
            .min();
        if let Some((d, hook)) = near
            && d <= if hook.len() < 10 { 1 } else { 2 }
        {
            out(t[i].line, format!("{n} is not a mod hook; {hook} is"));
        }
    }
}

/// `eq.register_command` / `eq.register_setting` with a name written out. `taken` holds what the server
/// and the files before this one have.
fn check_registrations(
    t: &[Tok],
    taken: &mut HashMap<(bool, String), String>,
    file: &str,
    out: &mut impl FnMut(u32, String),
) {
    for i in 0..t.len() {
        let command = match name(t, i + 2) {
            Some(b"register_command") => true,
            Some(b"register_setting") => false,
            _ => continue,
        };
        let literal = t.get(i + 4).filter(|t| t.kind == Kind::Str);
        let (Some(literal), true) = (
            literal,
            name(t, i) == Some(b"eq")
                && is(t, i + 1, ".")
                && is(t, i + 3, "(")
                && is(t, i + 5, ","),
        ) else {
            continue;
        };
        let (n, line) = (lossy(literal.text), literal.line);
        if !command && !is_setting_name(&n) {
            out(
                line,
                format!("setting '{n}' must be named Mod:<mod>:<setting>"),
            );
        } else if let Some(by) = taken.get(&(command, n.clone())) {
            let what = if command { "command #" } else { "setting " };
            out(line, format!("{what}{n} is already registered by {by}"));
        } else {
            taken.insert((command, n), file.to_string());
        }
    }
}

fn version(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Global,
    Zone,
    Version,
}

/// `QuestParserCollection`'s candidates: why the file at `parts` (under the quests folder, the last one
/// without `.lua`) can never be loaded, None when it can.
fn unreachable(
    parts: &[&str],
    files: &HashSet<PathBuf>,
    root: &Path,
    names: Option<&Names>,
    npcs: &Npcs,
) -> Option<String> {
    let (stem, dirs) = parts.split_last()?;
    let Some((top, mut rest)) = dirs.split_first() else {
        return Some(
            "is in the top of the quests folder; scripts go in a zone folder or global/".into(),
        );
    };
    let mut level = if *top == "global" {
        Level::Global
    } else {
        Level::Zone
    };
    if level == Level::Zone {
        if names.is_some_and(|n| !n.zones.is_empty() && !n.zones.contains(*top)) {
            return Some(format!(
                "is in folder {top}/, and no zone has that short name"
            ));
        }
        if let Some((v, after)) = rest.split_first()
            && v.strip_prefix('v').is_some_and(version)
        {
            level = Level::Version;
            rest = after;
        }
    }
    let folder: PathBuf = root.join(dirs.iter().collect::<PathBuf>());
    let has = |f: &str| files.contains(&folder.join(format!("{f}.lua")));
    // a version folder has no default item or spell script
    if level == Level::Version && *stem == "default" && matches!(rest, ["items" | "spells"]) {
        return Some(
            "is never loaded: put default.lua in the folder above the version folder".into(),
        );
    }
    match rest {
        [] => {}
        ["items"] => {
            return names
                .filter(|n| *stem != "default" && !n.item_scripts.contains(*stem))
                .map(|_| {
                    "no item looks for this file name (its scriptfileid, charm file or id)".into()
                });
        }
        ["spells"] => {
            return names
                .filter(|n| {
                    *stem != "default" && !stem.parse().is_ok_and(|id| n.spells.contains(&id))
                })
                .map(|_| "no spell has this id".into());
        }
        ["encounters"] => return None,
        _ => return Some("is in a folder the server never looks in".into()),
    }

    // the files with a fixed name, and which levels look for them
    let (base, versioned) = match stem.rsplit_once("_v") {
        Some((base, v)) if version(v) => (base, Some(v)),
        _ => (*stem, None),
    };
    let fixed = match (base, versioned) {
        ("player" | "zone" | "bot" | "merc", None) => Some(true),
        ("player" | "zone" | "bot" | "merc" | "script_init", Some(_)) => Some(level == Level::Zone),
        ("script_init", None) => Some(level != Level::Version),
        ("global_npc" | "global_player" | "global_zone" | "global_bot" | "global_merc", None) => {
            Some(level == Level::Global)
        }
        _ => None,
    };
    match fixed {
        Some(false) => {
            return Some(format!(
                "the server does not load {stem}.lua from this folder"
            ));
        }
        Some(true) => {
            if let Some(v) = versioned
                && base != "script_init"
                && files.contains(&folder.join(format!("v{v}")).join(format!("{base}.lua")))
            {
                return Some(format!("is never loaded: v{v}/{base}.lua comes first"));
            }
            return None;
        }
        None => {}
    }
    if *stem == "default" || *stem == "zone_controller" {
        return None;
    }

    // an NPC: <id>, <name>, <name>_<id>, in that order
    names?;
    if let Ok(id) = stem.parse::<u32>() {
        return (!npcs.by_id.contains_key(&id)).then(|| "no NPC has this id".into());
    }
    if let Some(ids) = npcs.by_name.get(*stem) {
        return ids.iter().all(|id| has(&id.to_string())).then(|| {
            "is never loaded: every NPC of this name has an <id>.lua here, which comes first".into()
        });
    }
    if let Some((name, id)) = stem.rsplit_once('_')
        && let Ok(id) = id.parse::<u32>()
        && npcs.by_id.get(&id).is_some_and(|n| n == name)
    {
        return (has(&id.to_string()) || has(name))
            .then(|| format!("is never loaded: {id}.lua or {name}.lua here comes first"));
    }
    if stem.contains('`') {
        return Some(
            "no NPC has this name: write - in the file name where the NPC name has `".into(),
        );
    }
    Some(match npcs.lower.get(&stem.to_ascii_lowercase()) {
        Some(real) => format!(
            "no NPC has this name; {real} differs only in capital letters (Linux tells them apart)"
        ),
        None => "no NPC has this name or id".into(),
    })
}

/// The NPC names as the engine spells them in a file name.
#[derive(Default)]
struct Npcs {
    by_id: HashMap<u32, String>,
    by_name: HashMap<String, Vec<u32>>,
    lower: HashMap<String, String>,
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>) {
    // a linked folder that points back up would never end
    if !std::fs::canonicalize(dir).is_ok_and(|c| seen.insert(c)) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if p.is_dir() {
            walk(&p, out, seen);
        } else {
            out.push(p);
        }
    }
}

/// Checks the scripts under `quests`, and those of `modules` (`lua_modules`, `mods`: parse and names only).
/// A server with plugins passes its `ZoneHooks::lua_extension()` as `lua_ext`, so their names are known.
pub fn check(
    quests: &Path,
    modules: &[PathBuf],
    names: Option<&Names>,
    lua_ext: Option<LuaExtension>,
) -> Report {
    check_with_commands(quests, modules, names, lua_ext, &HashSet::new())
}

/// [`check`] that also knows the `#` commands a script cannot take.
pub fn check_with_commands(
    quests: &Path,
    modules: &[PathBuf],
    names: Option<&Names>,
    lua_ext: Option<LuaExtension>,
    server_commands: &HashSet<String>,
) -> Report {
    let mut report = Report::default();
    let mut paths = Vec::new();
    let mut seen = HashSet::new();
    for dir in std::iter::once(quests).chain(modules.iter().map(PathBuf::as_path)) {
        walk(dir, &mut paths, &mut seen);
    }
    paths.sort();
    let ext = |p: &Path| p.extension().and_then(|e| e.to_str()).map(str::to_string);
    report.perl_files = paths
        .iter()
        .filter(|p| ext(p).as_deref() == Some("pl"))
        .count();
    let lua_paths: Vec<PathBuf> = paths
        .into_iter()
        .filter(|p| ext(p).is_some_and(|e| e.eq_ignore_ascii_case("lua")))
        .collect();
    let files: HashSet<PathBuf> = lua_paths.iter().cloned().collect();
    report.lua_files = lua_paths.len();

    let mut npcs = Npcs::default();
    for (id, name) in names.iter().flat_map(|n| &n.npcs) {
        let name = name.replace('`', "-");
        npcs.lower.insert(name.to_ascii_lowercase(), name.clone());
        npcs.by_name.entry(name.clone()).or_default().push(*id);
        npcs.by_id.insert(*id, name);
    }

    let bindings = Bindings::new(lua_ext);
    let mut sources = Vec::new();
    for p in lua_paths {
        match std::fs::read(&p) {
            Ok(src) => sources.push((p, src)),
            Err(e) => report.findings.push(Finding {
                file: p,
                line: 1,
                error: true,
                message: format!("cannot be read: {e}"),
            }),
        }
    }
    let mut defined = Defined::default();
    for (_, src) in &sources {
        defined.add(&lex(src));
    }

    let mut taken: HashMap<(bool, String), String> = server_commands
        .iter()
        .map(|c| ((true, c.clone()), "the server".to_string()))
        .collect();
    let lua = mlua::Lua::new();
    for (path, src) in &sources {
        let mut add = |line: u32, error: bool, message: String| {
            report.findings.push(Finding {
                file: path.clone(),
                line,
                error,
                message,
            })
        };
        // the engine's Lua compiles the file without running it
        let chunk = format!("@{}", path.display());
        if let Err(e) = lua.load(&src[..]).set_name(chunk).into_function() {
            let text = e.to_string();
            let text = text.lines().next().unwrap_or("");
            // "syntax error: <chunk, maybe shortened>:<line>: <message>"
            let (line, message) = text
                .match_indices(':')
                .find_map(|(i, _)| {
                    let (n, rest) = text[i + 1..].split_once(':')?;
                    Some((n.parse().ok()?, rest.trim()))
                })
                .unwrap_or((1, text));
            add(line, true, format!("does not parse: {message}"));
            continue;
        }

        let rel = path.strip_prefix(quests).ok();
        let parts: Vec<&str> = rel
            .map(|r| r.iter().filter_map(|c| c.to_str()).collect())
            .unwrap_or_default();
        let stem_path = path.with_extension("");
        let module = rel.is_none()
            || modules.iter().any(|m| path.starts_with(m))
            || matches!(
                parts.first(),
                Some(&("lua_modules" | "plugins" | "utility" | "mods"))
            )
            || defined.required.iter().any(|r| stem_path.ends_with(r));
        let tokens = lex(src);
        check_names(&bindings, &defined, &tokens, !module, &mut |line, m| {
            add(line, true, m)
        });
        let by = rel.unwrap_or(path).display().to_string();
        check_registrations(&tokens, &mut taken, &by, &mut |line, m| add(line, true, m));
        if path.parent().is_some_and(|p| p.ends_with("mods")) {
            check_hook_names(&tokens, &mut |line, m| add(line, true, m));
        }
        if module {
            continue;
        }
        if ext(path).as_deref() != Some("lua") {
            add(
                1,
                false,
                "is never loaded: the ending must be .lua in small letters".into(),
            );
            continue;
        }
        let mut parts = parts;
        if let Some(last) = parts.last_mut() {
            *last = last.strip_suffix(".lua").unwrap_or(last);
        }
        if let Some(why) = unreachable(&parts, &files, quests, names, &npcs) {
            add(1, false, why);
        }
    }
    report.findings.sort();
    report.findings.dedup();
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_mistakes_and_nothing_else() {
        let root = std::env::temp_dir().join(format!("zz_quest_check_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |rel: &str, src: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, src).unwrap();
        };
        write(
            "lua_modules/helpers.lua",
            "function eq.mine() end\nfunction Mob:Dance() end\nfunction a.b:Deep() end\n",
        );
        // nothing wrong here
        write(
            "qeynos/Guard_Bob.lua",
            r#"
-- eq.not_a_thing() in a comment
function event_say(e)
    local s = "eq.nothing" .. [[ e.other:Nothing() ]]
    eq.mine()
    eq.set_timer("a", 1)
    e.other:Dance()
    a.b:Deep()
    M["Go"] = function() end
    M:Go()
    require("")
    e.self:Say(s:upper() .. Slot.Primary .. string.format("%d", math.floor(1)))
    local Class = {}
    return Class.anything
end
function event_custom(e) end
event_custom(nil)
"#,
        );
        write(
            "qeynos/7.lua",
            "\u{feff}function event_sya(e)\n  eq.no_such()\n  e.other:NoSuch()\n  e.self:say('hi')\n  return Slot.Nose\nend\nEVENT_SAY = function(e) end\n",
        );
        write(
            "qeynos/broken.lua",
            "function event_say(e)\n  if then\nend\n",
        );
        write("qeynos/quests/Guard_Bob.lua", "");
        write("qeynos/Guard_Bob_7.lua", "");
        write("qeynos/global_npc.lua", "");
        write("qeynos/player_v1.lua", "");
        write("qeynos/v1/player.lua", "");
        write("qeynos/items/999.lua", "");
        write("qeynos/v1/spells/default.lua", "");
        write("nowhere/player.lua", "");
        write(
            "mods/a.lua",
            r#"function GetRespwanTime(e) end
function get_max_hp(e) end
SetXP = function(e) end
function GetRespawnTime(e) end
function helper(e) end
local function SetExp(e) end
function GetExp(e) end
GetExp(1)
eq.register_command("hello", "", function() end)
eq.register_command("zone", "", function() end)
eq.register_setting("Mod:a:x", "int", 1, "")
eq.register_setting("Mod:x", "int", 1, "")
eq.register_setting("Mod:" .. name, "int", 1, "")
"#,
        );
        write(
            "mods/b.lua",
            "eq.register_command('hello', '', f)\neq.register_setting('Mod:a:x', 'int', 1, '')\n",
        );
        let names = Names {
            npcs: vec![(7, "Guard_Bob".into())],
            zones: ["qeynos".to_string()].into(),
            ..Names::default()
        };
        let server = ["zone".to_string()].into();
        let got: Vec<String> = check_with_commands(&root, &[], Some(&names), None, &server)
            .findings
            .iter()
            .map(|f| {
                let rel = f.file.strip_prefix(&root).unwrap().display().to_string();
                format!("{}:{} {}", rel.replace('\\', "/"), f.line, f.message)
            })
            .collect();
        let want = [
            "mods/a.lua:1 GetRespwanTime is not a mod hook; GetRespawnTime is",
            "mods/a.lua:2 get_max_hp is not a mod hook; GetMaxHP is",
            "mods/a.lua:3 SetXP is not a mod hook; SetEXP is",
            "mods/a.lua:10 command #zone is already registered by the server",
            "mods/a.lua:12 setting 'Mod:x' must be named",
            "mods/b.lua:1 command #hello is already registered by",
            "mods/b.lua:2 setting Mod:a:x is already registered by",
            "nowhere/player.lua:1 is in folder nowhere/",
            "qeynos/7.lua:1 event_sya is not an event",
            "qeynos/7.lua:2 eq.no_such does not exist",
            "qeynos/7.lua:3 no object has a method :NoSuch()",
            "qeynos/7.lua:4 no object has a method :say()",
            "qeynos/7.lua:5 Slot.Nose does not exist",
            "qeynos/7.lua:7 EVENT_SAY is not an event",
            // 7.lua exists, so the name file and the name_id file are both dead
            "qeynos/Guard_Bob.lua:1 is never loaded",
            "qeynos/Guard_Bob_7.lua:1 is never loaded",
            "qeynos/broken.lua:2 does not parse",
            "qeynos/global_npc.lua:1 the server does not load",
            "qeynos/items/999.lua:1 no item looks for",
            "qeynos/player_v1.lua:1 is never loaded",
            "qeynos/quests/Guard_Bob.lua:1 is in a folder",
            "qeynos/v1/spells/default.lua:1 is never loaded",
        ];
        assert_eq!(got.len(), want.len(), "{got:#?}");
        for (g, w) in got.iter().zip(want) {
            assert!(g.starts_with(w), "{g} / {w}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
