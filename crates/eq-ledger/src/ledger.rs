//! The ledger itself: for each upstream unit of `docs/ledger/upstream/*.tsv`, what the Rust source
//! has. Every rule that decides a state is in this file, and `how` of each inventory repeats it in
//! words in the generated README.

use crate::repo::{Repo, Src, idents, pattern_numbers, strs};
use crate::rs_lex::{T, Tok, num};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const MISSING: &str = "missing";
pub const PRESENT: &str = "present";
pub const EXCLUDED: &str = "excluded";
pub const UNKNOWN: &str = "unknown";

#[derive(Clone, Debug)]
pub struct Row {
    pub unit: String,
    pub state: &'static str,
    /// Where the Rust source has it, or why the row is excluded.
    pub rust: String,
    /// The eq-bot files that name it (empty when none, "-" when the inventory has no such column).
    pub bot: String,
    pub note: String,
}

pub struct Inventory {
    pub key: &'static str,
    pub title: &'static str,
    /// What a row is and how its state is decided.
    pub how: &'static str,
    /// False when the eq-bot column does not apply.
    pub bot: bool,
    pub rows: Vec<Row>,
}

impl Inventory {
    pub fn count(&self, state: &str) -> usize {
        self.rows.iter().filter(|r| r.state == state).count()
    }
    /// In-scope rows that no eq-bot file names.
    pub fn no_bot(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| r.state != EXCLUDED && r.bot.is_empty())
            .count()
    }
}

/// The phrases of a zone client opcode's note (the README counts rows by them).
pub const NO_ROF2_NUMBER: &str = "no RoF2 number";
pub const ROF2_DECODE: &str = "decoded by the RoF2 patch";
pub const READS_NOTHING: &str = "upstream's handler reads nothing";
pub const SIZE_CHECK: &str = "upstream's handler tests";

/// A file of `docs/ledger/upstream/`: its rows as columns.
fn upstream(root: &Path, name: &str) -> Result<Vec<Vec<String>>, String> {
    let p = root.join(format!("docs/ledger/upstream/{name}.tsv"));
    let s = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(s.lines()
        .skip(2)
        .map(|l| l.split('\t').map(str::to_string).collect())
        .collect())
}

/// The upstream commit the extracts were taken from (their first line names it).
pub fn upstream_commit(root: &Path) -> Result<String, String> {
    let p = root.join("docs/ledger/upstream/rules.tsv");
    let s = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    let first = s.lines().next().unwrap_or("");
    first
        .split("Upstream EQEmu ")
        .nth(1)
        .and_then(|x| x.split('.').next())
        .map(str::to_string)
        .ok_or_else(|| format!("{}: no upstream commit in the first line", p.display()))
}

/// Hand entries of `docs/ledger/evidence.tsv`: (inventory, unit) -> (state, path, text).
type Evidence = BTreeMap<(String, String), (String, String, String)>;

fn evidence(root: &Path) -> Result<Evidence, String> {
    let p = root.join("docs/ledger/evidence.tsv");
    let Ok(s) = std::fs::read_to_string(&p) else {
        return Ok(Evidence::new());
    };
    let mut m = Evidence::new();
    for (n, l) in s.lines().enumerate() {
        if l.starts_with('#') || l.trim().is_empty() || n == 1 && l.starts_with("inventory\t") {
            continue;
        }
        let c: Vec<&str> = l.split('\t').collect();
        if c.len() != 5 {
            return Err(format!(
                "docs/ledger/evidence.tsv line {}: 5 tab-separated columns expected, {} found",
                n + 1,
                c.len()
            ));
        }
        match c[2] {
            "present" => {
                let text = std::fs::read(root.join(c[3])).map_err(|e| {
                    format!("docs/ledger/evidence.tsv line {}: {}: {e}", n + 1, c[3])
                })?;
                if !c[4].is_empty() && !String::from_utf8_lossy(&text).contains(c[4]) {
                    return Err(format!(
                        "docs/ledger/evidence.tsv line {}: {} does not contain \"{}\"",
                        n + 1,
                        c[3],
                        c[4]
                    ));
                }
            }
            "excluded" => {
                if c[4].is_empty() {
                    return Err(format!(
                        "docs/ledger/evidence.tsv line {}: an excluded row needs its reason in the last column",
                        n + 1
                    ));
                }
            }
            o => {
                return Err(format!(
                    "docs/ledger/evidence.tsv line {}: state \"{o}\" (present or excluded expected)",
                    n + 1
                ));
            }
        }
        m.insert(
            (c[0].to_string(), c[1].to_string()),
            (c[2].to_string(), c[3].to_string(), c[4].to_string()),
        );
    }
    Ok(m)
}

/// The words of a camel case or snake case name: `GetBotByID` -> get, bot, by, id.
fn words(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let cs: Vec<char> = name.chars().collect();
    for (i, &c) in cs.iter().enumerate() {
        if c == '_' || c == ':' {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        let new_word = c.is_uppercase()
            && i > 0
            && (cs[i - 1].is_lowercase()
                || cs[i - 1].is_ascii_digit()
                || (cs[i - 1].is_uppercase() && cs.get(i + 1).is_some_and(|n| n.is_lowercase())));
        if new_word && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        cur.push(c.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// "S1 bots" or "S2 mercenaries" when a word of the name says so.
fn bot_or_merc(name: &str) -> Option<&'static str> {
    let w = words(name);
    if w.iter().any(|x| x == "bot" || x == "bots") {
        Some("S1 bots")
    } else if w
        .iter()
        .any(|x| ["merc", "mercs", "mercenary", "mercenaries"].contains(&x.as_str()))
    {
        Some("S2 mercenaries")
    } else {
        None
    }
}

/// identifier in an arm pattern -> the first file of the crate with such an arm.
fn pattern_idents<'a>(repo: &'a Repo, krate: &'a str) -> BTreeMap<&'a str, &'a str> {
    let mut m = BTreeMap::new();
    for f in repo.code(krate) {
        for a in &f.arms {
            for id in idents(&f.toks, a.pattern.clone()) {
                m.entry(id).or_insert(f.path.as_str());
            }
        }
    }
    m
}

/// string literal in an arm pattern -> the first file of the crate with such an arm.
fn pattern_strs<'a>(repo: &'a Repo, krate: &'a str) -> BTreeMap<&'a str, &'a str> {
    let mut m = BTreeMap::new();
    for f in repo.code(krate) {
        for a in &f.arms {
            for s in strs(&f.toks, a.pattern.clone()) {
                m.entry(s).or_insert(f.path.as_str());
            }
        }
    }
    m
}

/// What the bot crate names: its identifiers and its string literals, per file (tests included).
struct Bot<'a> {
    files: Vec<(&'a str, BTreeSet<&'a str>, Vec<&'a str>)>,
}

impl<'a> Bot<'a> {
    fn new(repo: &'a Repo) -> Bot<'a> {
        let mut files = Vec::new();
        for f in repo.files.iter().filter(|f| f.krate == "eq-bot") {
            let ids = idents(&f.toks, 0..f.toks.len()).collect();
            let ss = strs(&f.toks, 0..f.toks.len()).collect();
            files.push((
                f.path.strip_prefix("crates/eq-bot/").unwrap_or(&f.path),
                ids,
                ss,
            ));
        }
        Bot { files }
    }
    fn ident(&self, id: &str) -> String {
        self.join(|ids, _| ids.contains(id))
    }
    /// A string literal that contains `needle` followed by a character that does not continue a word.
    fn text(&self, needle: &str) -> String {
        self.join(|_, ss| {
            ss.iter().any(|s| {
                s.match_indices(needle).any(|(i, _)| {
                    !s[i + needle.len()..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_alphanumeric() || c == '_')
                })
            })
        })
    }
    fn join(&self, f: impl Fn(&BTreeSet<&str>, &[&str]) -> bool) -> String {
        self.files
            .iter()
            .filter(|(_, ids, ss)| f(ids, ss))
            .map(|(p, _, _)| *p)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn row(unit: impl Into<String>, found: Option<&str>, excluded: Option<&str>) -> Row {
    let (state, rust) = match (excluded, found) {
        (Some(why), _) => (EXCLUDED, why.to_string()),
        (None, Some(p)) => (PRESENT, p.to_string()),
        (None, None) => (MISSING, String::new()),
    };
    Row {
        unit: unit.into(),
        state,
        rust,
        bot: String::new(),
        note: String::new(),
    }
}

pub fn build(root: &Path, repo: &Repo) -> Result<Vec<Inventory>, String> {
    let bot = Bot::new(repo);
    let mut out = vec![
        zone_client_opcodes(root, repo, &bot)?,
        world_client_opcodes(root, repo, &bot)?,
        server_opcodes(root, repo)?,
        gm_commands(root, repo, &bot)?,
        gm_sub_commands(root, repo, &bot)?,
        quest_events(root, repo, &bot)?,
        lua_api(root, &bot)?,
        spell_effects(root, repo)?,
        rules(root, repo)?,
        functions(root, repo)?,
        db_tables(root)?,
        db_updates(root, repo)?,
        dev_tools(root)?,
    ];
    // the hand entries: only for rows the scan left missing or unknown
    let ev = evidence(root)?;
    let mut used = BTreeSet::new();
    for inv in &mut out {
        for r in &mut inv.rows {
            let k = (inv.key.to_string(), r.unit.clone());
            if let Some((state, path, text)) = ev.get(&k) {
                used.insert(k);
                if r.state == MISSING || r.state == UNKNOWN {
                    if state == "present" {
                        r.state = PRESENT;
                        r.rust = path.clone();
                        r.note = "evidence.tsv".into();
                    } else {
                        r.state = EXCLUDED;
                        r.rust = text.clone();
                        r.note = "evidence.tsv".into();
                    }
                } else {
                    r.note = format!("evidence.tsv entry not needed (the scan says {})", r.state);
                }
            }
        }
    }
    if let Some((inv, unit)) = ev.keys().find(|k| !used.contains(*k)) {
        return Err(format!(
            "docs/ledger/evidence.tsv: no ledger row \"{unit}\" in inventory \"{inv}\""
        ));
    }
    Ok(out)
}

fn zone_client_opcodes(root: &Path, repo: &Repo, bot: &Bot) -> Result<Inventory, String> {
    let arms = pattern_idents(repo, "zone");
    // the tables that have the opcode, and what its first row says about sending it
    let mut ops: BTreeMap<String, (Vec<String>, Vec<String>)> = BTreeMap::new();
    for r in upstream(root, "zone_client_opcodes")? {
        let e = ops.entry(r[0].clone()).or_default();
        e.0.push(r[1].clone());
        if e.1.is_empty() {
            let col = |i: usize| r.get(i).map_or("", String::as_str);
            e.1.push(match col(3) {
                "" => NO_ROF2_NUMBER.to_string(),
                n => format!("RoF2 {n}"),
            });
            if col(4) == "yes" {
                e.1.push(ROF2_DECODE.to_string());
            }
            match col(5) {
                "" => {}
                "reads nothing" => e.1.push(READS_NOTHING.to_string()),
                check => e.1.push(format!("{SIZE_CHECK} {check}")),
            }
        }
    }
    let rows = ops
        .into_iter()
        .map(|(op, (tables, sending))| {
            let mut r = row(&op, arms.get(op.as_str()).copied(), bot_or_merc(&op));
            r.bot = bot.ident(&op);
            r.note = format!("{}; {}", tables.join(" "), sending.join("; "));
            r
        })
        .collect();
    Ok(Inventory {
        key: "zone-client-opcodes",
        title: "Zone client opcodes",
        how: "Unit: an opcode of `ConnectedOpcodes` / `ConnectingOpcodes` in `zone/client_packet.cpp`. Present: `OP_x` is in the pattern of a `match` arm in `crates/zone/src`. Bot: an eq-bot file names `OP_x`. The note says which table has the opcode and what upstream gives for sending it: its number in `utils/patches/patch_RoF2.conf` (without one a RoF2 client cannot send it), whether the RoF2 patch decodes it (`common/patches/rof2_ops.h`: the client's layout differs from the server's), and the first test of the packet's size in upstream's handler, or that the handler reads nothing from the packet.",
        bot: true,
        rows,
    })
}

fn world_client_opcodes(root: &Path, repo: &Repo, bot: &Bot) -> Result<Inventory, String> {
    let arms = pattern_idents(repo, "world");
    let rows = upstream(root, "world_client_opcodes")?
        .into_iter()
        .map(|r| {
            let mut x = row(&r[0], arms.get(r[0].as_str()).copied(), bot_or_merc(&r[0]));
            x.bot = bot.ident(&r[0]);
            x.note = match r.get(1).map_or("", String::as_str) {
                "" => NO_ROF2_NUMBER.to_string(),
                n => format!("RoF2 {n}"),
            };
            x
        })
        .collect();
    Ok(Inventory {
        key: "world-client-opcodes",
        title: "World client opcodes",
        how: "Unit: a `case OP_x` label of `world/client.cpp`. Present: `OP_x` is in the pattern of a `match` arm in `crates/world/src`. Bot: an eq-bot file names `OP_x`. The note is the opcode's number in `utils/patches/patch_RoF2.conf`; without one a RoF2 client cannot send it.",
        bot: true,
        rows,
    })
}

/// The C++ program -> the crate that replaces it.
fn crate_of(program: &str) -> &'static str {
    match program {
        "zone" => "zone",
        "world" => "world",
        "loginserver" => "loginserver",
        "ucs" => "ucs",
        "queryserv" => "queryserv",
        "eqlaunch" | "shared_memory" => "tools",
        _ => "",
    }
}

fn server_opcodes(root: &Path, repo: &Repo) -> Result<Inventory, String> {
    // crate -> opcode number -> first file with a `match op` arm for it
    let mut handled: BTreeMap<&str, BTreeMap<i64, &str>> = BTreeMap::new();
    for krate in ["zone", "world", "loginserver", "ucs", "queryserv", "tools"] {
        let consts = repo.consts(krate);
        let m = handled.entry(krate).or_default();
        for f in repo.code(krate) {
            for a in &f.arms {
                let mut scr = idents(&f.toks, a.scrutinee.clone());
                if !scr.any(|i| i == "op" || i == "opcode") {
                    continue;
                }
                for n in pattern_numbers(&f.toks, a.pattern.clone(), &consts) {
                    m.entry(n).or_insert(f.path.as_str());
                }
            }
        }
    }
    let rows = upstream(root, "server_opcodes")?
        .into_iter()
        .map(|r| {
            let n = num(&r[2]);
            let found = n.and_then(|n| handled.get(crate_of(&r[0]))?.get(&n).copied());
            let mut x = row(
                format!("{} {}", r[0], r[1]),
                found,
                bot_or_merc(&r[1].replace("ServerOP_", "")),
            );
            x.bot = "-".into();
            x.note = format!("{} {}", r[2], r[3]);
            x
        })
        .collect();
    Ok(Inventory {
        key: "server-opcodes",
        title: "Server-to-server opcodes a program handles",
        how: "Unit: a program and a `ServerOP_x` it has a `case` label or an `OnMessage` registration for. Present: the crate that replaces the program has a `match` on `op` or `opcode` with an arm whose pattern holds the opcode's number, as a literal, inside a range, or as a constant of that crate with that value. What a program sends is not counted.",
        bot: false,
        rows,
    })
}

fn gm_commands(root: &Path, repo: &Repo, bot: &Bot) -> Result<Inventory, String> {
    let arms = pattern_strs(repo, "zone");
    let rows = upstream(root, "gm_commands")?
        .into_iter()
        .map(|r| {
            let mut x = row(
                format!("#{}", r[0]),
                arms.get(r[2].as_str()).copied(),
                bot_or_merc(&r[0]),
            );
            x.bot = bot.text(&format!("#{}", r[0]));
            x.note = r[2].clone();
            x
        })
        .collect();
    Ok(Inventory {
        key: "gm-commands",
        title: "GM commands",
        how: "Unit: a `command_add` call of `zone/command.cpp`. Present: the name of its C++ function (`\"command_x\"`) is the pattern of a `match` arm in `crates/zone/src`. Bot: a string in an eq-bot file holds `#name`.",
        bot: true,
        rows,
    })
}

fn gm_sub_commands(root: &Path, repo: &Repo, bot: &Bot) -> Result<Inventory, String> {
    let arms = pattern_strs(repo, "zone");
    let rows = upstream(root, "gm_sub_commands")?
        .into_iter()
        .map(|r| {
            let mut x = row(
                format!("#{} {}", r[0], r[1]),
                arms.get(r[2].as_str()).copied(),
                bot_or_merc(&r[2]),
            );
            x.bot = bot.text(&format!("#{} {}", r[0], r[1]));
            x.note = r[2].clone();
            x
        })
        .collect();
    Ok(Inventory {
        key: "gm-sub-commands",
        title: "`#set`, `#show` and `#find` sub commands",
        how: "Unit: a `Cmd{.cmd, .fn}` entry of `zone/gm_commands/set.cpp`, `show.cpp` or `find.cpp`. Present: the name of its C++ function (`\"SetHaste\"`) is the pattern of a `match` arm in `crates/zone/src`. Bot: a string in an eq-bot file holds `#set name`.",
        bot: true,
        rows,
    })
}

fn quest_events(root: &Path, repo: &Repo, bot: &Bot) -> Result<Inventory, String> {
    // `Event::X => "event_x"` in the Lua crate: lua name -> variant
    let mut variant: BTreeMap<&str, &str> = BTreeMap::new();
    let mut known: BTreeMap<&str, &str> = BTreeMap::new();
    for f in repo.code("eq-quest-lua") {
        let t = &f.toks;
        for i in 0..t.len() {
            if let Tok::Str(s) = &t[i].tok
                && s.starts_with("event_")
            {
                known.entry(s).or_insert(&f.path);
                // rustfmt puts a long arm's string into a block: `A | B => { "event_x" }`
                let j = if i >= 1 && t[i - 1].is('{') { i - 1 } else { i };
                if j >= 6
                    && t[j - 1].is('>')
                    && t[j - 2].is('=')
                    && t[j - 4].is(':')
                    && t[j - 5].is(':')
                    && t[j - 6].is_ident("Event")
                    && let Some(v) = t[j - 3].ident()
                {
                    variant.insert(s, v);
                }
            }
        }
    }
    // variant -> the first file of the zone or of the Lua crate that uses `Event::X` as a value: not
    // in the pattern of a match arm and not as an element of an array (the lists of all events)
    let mut fired: BTreeMap<&str, &str> = BTreeMap::new();
    for f in repo.code("zone").chain(repo.code("eq-quest-lua")) {
        let t = &f.toks;
        let mut in_pattern = vec![false; t.len()];
        for a in &f.arms {
            for p in a.pattern.clone() {
                in_pattern[p] = true;
            }
        }
        let mut open: Vec<char> = Vec::new();
        for i in 0..t.len() {
            match t[i].tok {
                Tok::Punct(c @ ('(' | '[' | '{')) => open.push(c),
                Tok::Punct(')' | ']' | '}') => {
                    open.pop();
                }
                _ => {}
            }
            if i >= 3
                && t[i - 1].is(':')
                && t[i - 2].is(':')
                && t[i - 3].is_ident("Event")
                && !in_pattern[i]
                && open.last() != Some(&'[')
                && let Some(v) = t[i].ident()
            {
                fired.entry(v).or_insert(&f.path);
            }
        }
    }
    let rows = upstream(root, "quest_events")?
        .into_iter()
        .map(|r| {
            let lua = r[2].as_str();
            let ex = bot_or_merc(&r[1]);
            let zone = variant.get(lua).and_then(|v| fired.get(v)).copied();
            let mut x = row(&r[1], zone, ex);
            x.bot = bot.text(&format!("function {lua}"));
            x.note = match (ex, known.get(lua), zone) {
                (Some(_), _, _) => lua.to_string(),
                (None, None, _) => format!("{lua}: not a name in crates/eq-quest-lua"),
                (None, Some(_), None) => {
                    format!("{lua}: a name in crates/eq-quest-lua, its Event variant is never passed as a value")
                }
                (None, Some(_), Some(_)) => lua.to_string(),
            };
            x
        })
        .collect();
    Ok(Inventory {
        key: "quest-events",
        title: "Quest events",
        how: "Unit: an event code of `zone/event_codes.h`. Present: `crates/eq-quest-lua` maps a variant of its `Event` enum to the event's Lua function name (`Event::Say => \"event_say\"`), and a file of `crates/zone/src` or `crates/eq-quest-lua/src` uses that variant as a value, that is outside the pattern of a `match` arm and outside an array (which is how an event is fired). Bot: a string in an eq-bot file holds `function event_x`.",
        bot: true,
        rows,
    })
}

fn lua_api(root: &Path, bot: &Bot) -> Result<Inventory, String> {
    let reg: BTreeSet<(String, String)> = eq_quest_lua::api_list::registered()
        .into_iter()
        .map(|r| (r.class, r.name))
        .collect();
    let mut units: BTreeMap<(String, String, String), u32> = BTreeMap::new();
    for r in upstream(root, "lua_api")? {
        *units
            .entry((r[0].clone(), r[1].clone(), r[2].clone()))
            .or_default() += r[3].parse::<u32>().unwrap_or(1);
    }
    let rows = units
        .into_iter()
        .map(|((class, name, kind), regs)| {
            let ex = match class.as_str() {
                "Bot" | "BotList" => Some("S1 bots"),
                "Merc" => Some("S2 mercenaries"),
                // a method of another class with Bot or Merc in its name (`Entity:IsBot`,
                // `Client:GetBotSpawnLimit`) stays in scope: scripts call it with bots off
                _ => None,
            };
            let found = reg
                .contains(&(class.clone(), name.clone()))
                .then_some("crates/eq-quest-lua");
            let (unit, needle) = match kind.as_str() {
                "method" => (format!("{class}:{name}"), format!(":{name}")),
                "property" => (format!("{class}.{name} (property)"), format!(".{name}")),
                _ => (format!("{class}.{name}"), format!("{class}.{name}")),
            };
            let mut x = row(unit, found, ex);
            x.bot = bot.text(&needle);
            x.note = if regs > 1 {
                format!("{kind}, {regs} overloads")
            } else {
                kind
            };
            x
        })
        .collect();
    Ok(Inventory {
        key: "lua-api",
        title: "Lua API",
        how: "Unit: a name a quest script can use, from the luabind registrations of `zone/lua_*.cpp`: a method or property of a class, a function of a namespace (`eq.x`), a constant (`Slot.x`). Overloads of one name are one unit. Present: the Rust bindings register that name: for a method or property, `eq_quest_lua::api_list` lists it for the class (it records what each binding's own registration code adds; `Entity`, `Mob`, `Client`, `NPC` and `Corpse` share one Rust type, so a name registered there counts for all five); for a function or constant, a fresh Lua state has it in the global table of that name. Bot: a string in an eq-bot file holds `:Name`, `.name` or `Table.name`.",
        bot: true,
        rows,
    })
}

/// True when the tokens are an expression that holds a spell effect id.
fn effect_expr(f: &Src, t: &[T]) -> bool {
    const NAMES: &[&str] = &["effect", "effect_id", "effectid", "spa"];
    if t.iter()
        .any(|x| x.ident().is_some_and(|i| NAMES.contains(&i)))
    {
        return true;
    }
    let text: String = t
        .iter()
        .map(|x| match &x.tok {
            Tok::Ident(s) | Tok::Num(s) => s.clone(),
            Tok::Str(_) => "\"\"".into(),
            Tok::Punct(c) => c.to_string(),
        })
        .collect();
    let stem = f.path.rsplit('/').next().unwrap_or("");
    (stem.starts_with("spell") || stem == "aa_bonuses.rs")
        && ["fx.id", "e.id", "e"].contains(&text.as_str())
}

/// The names a variable or parameter that holds a spell effect id has in `crates/zone`.
const EFFECT_NAMES: &[&str] = &["effect", "effect_id", "effectid", "spa"];

/// `t[open]` is an opening bracket: the token ranges between the commas at its depth.
fn comma_split(t: &[T], open: usize) -> Vec<std::ops::Range<usize>> {
    let end = crate::rs_lex::skip_group(t, open) - 1;
    let mut out = Vec::new();
    let mut start = open + 1;
    let mut depth = 0i32;
    for (i, tok) in t.iter().enumerate().take(end).skip(open + 1) {
        match tok.tok {
            Tok::Punct('(') | Tok::Punct('[') | Tok::Punct('{') => depth += 1,
            Tok::Punct(')') | Tok::Punct(']') | Tok::Punct('}') => depth -= 1,
            Tok::Punct(',') if depth == 0 => {
                out.push(start..i);
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < end {
        out.push(start..end);
    }
    out
}

/// The functions of `crates/zone` with a parameter named like an effect id:
/// name -> (index of that parameter without `self`, whether the function takes `self`).
fn effect_params(repo: &Repo) -> BTreeMap<&str, Vec<(usize, bool)>> {
    let mut m: BTreeMap<&str, Vec<(usize, bool)>> = BTreeMap::new();
    for f in repo.code("zone") {
        let t = &f.toks;
        for i in 0..t.len().saturating_sub(2) {
            if !t[i].is_ident("fn") {
                continue;
            }
            let Some(name) = t[i + 1].ident() else {
                continue;
            };
            // generic parameters, then the parameter list
            let mut open = i + 2;
            if t[open].is('<') {
                let mut depth = 0i32;
                while open < t.len() {
                    if t[open].is('<') {
                        depth += 1;
                    } else if t[open].is('>') && !t[open - 1].is('-') {
                        depth -= 1;
                        if depth == 0 {
                            open += 1;
                            break;
                        }
                    }
                    open += 1;
                }
            }
            if open >= t.len() || !t[open].is('(') {
                continue;
            }
            let mut index = 0;
            let mut has_self = false;
            for p in comma_split(t, open) {
                let ids: Vec<&str> = t[p.clone()]
                    .iter()
                    .take_while(|x| !x.is(':'))
                    .filter_map(|x| x.ident())
                    .filter(|x| *x != "mut")
                    .collect();
                if ids.contains(&"self") {
                    has_self = true;
                    continue;
                }
                if ids.first().is_some_and(|n| EFFECT_NAMES.contains(n)) {
                    m.entry(name).or_default().push((index, has_self));
                }
                index += 1;
            }
        }
    }
    m
}

fn spell_effects(root: &Path, repo: &Repo) -> Result<Inventory, String> {
    let consts = repo.consts("zone");
    let params = effect_params(repo);
    let up = upstream(root, "spell_effects")?;
    // the upstream name without case and underscores -> id
    let plain = |n: &str| n.replace('_', "").to_lowercase();
    let by_name: BTreeMap<String, i64> = up
        .iter()
        .map(|r| (plain(&r[1]), r[0].parse().unwrap_or(-1)))
        .collect();
    // id -> (file, form)
    let mut found: BTreeMap<i64, (&str, &str)> = BTreeMap::new();
    for f in repo.code("zone") {
        let t = &f.toks;
        // an argument passed to a parameter that is named like an effect id
        for i in 1..t.len().saturating_sub(1) {
            if let Some(name) = t[i].ident()
                && t[i + 1].is('(')
                && !t[i - 1].is_ident("fn")
                && let Some(ps) = params.get(name)
            {
                let args = comma_split(t, i + 1);
                let method = t[i - 1].is('.');
                for &(index, has_self) in ps {
                    let index = index + usize::from(has_self && !method);
                    if let Some(a) = args.get(index) {
                        for n in pattern_numbers(t, a.clone(), &consts) {
                            found.entry(n).or_insert((&f.path, "argument"));
                        }
                    }
                }
            }
        }
        for a in &f.arms {
            if effect_expr(f, &t[a.scrutinee.clone()]) {
                for n in pattern_numbers(t, a.pattern.clone(), &consts) {
                    found.entry(n).or_insert((&f.path, "match arm"));
                }
            }
        }
        for i in 1..t.len().saturating_sub(2) {
            // `<effect expression> == N` and `!= N`
            let eq = t[i + 1].is('=')
                && (t[i].is('=') || t[i].is('!'))
                && !t[i - 1].is('=')
                && !t[i - 1].is('<')
                && !t[i - 1].is('>')
                && !t[i - 1].is('!');
            if eq {
                // the right side: a number, or a path that ends in a constant
                let mut j = i + 2;
                while j + 2 < t.len()
                    && t[j].ident().is_some()
                    && t[j + 1].is(':')
                    && t[j + 2].is(':')
                {
                    j += 3;
                }
                let right = pattern_numbers(t, j..(j + 1).min(t.len()), &consts);
                if right.is_empty() {
                    continue;
                }
                // the left side: back to the start of the operand
                let mut k = i;
                let mut depth = 0i32;
                while k > 0 {
                    match t[k - 1].tok {
                        Tok::Punct(')') | Tok::Punct(']') => depth += 1,
                        Tok::Punct('(') | Tok::Punct('[') if depth > 0 => depth -= 1,
                        Tok::Punct('(')
                        | Tok::Punct('[')
                        | Tok::Punct('{')
                        | Tok::Punct('}')
                        | Tok::Punct(',')
                        | Tok::Punct(';')
                        | Tok::Punct('|')
                        | Tok::Punct('=')
                        | Tok::Punct('!')
                        | Tok::Punct('<')
                        | Tok::Punct('>')
                            if depth == 0 =>
                        {
                            break;
                        }
                        Tok::Punct('&') if depth == 0 && k >= 2 && t[k - 2].is('&') => break,
                        _ => {}
                    }
                    k -= 1;
                }
                if effect_expr(f, &t[k..i]) {
                    for n in right {
                        found.entry(n).or_insert((&f.path, "comparison"));
                    }
                }
            }
            // `[a, b].contains(&<effect expression>)`
            if t[i].is_ident("contains")
                && t[i - 1].is('.')
                && i >= 2
                && t[i - 2].is(']')
                && t[i + 1].is('(')
            {
                let mut k = i - 2;
                while k > 0 && !t[k].is('[') {
                    k -= 1;
                }
                let end = crate::rs_lex::skip_group(t, i + 1);
                if effect_expr(f, &t[i + 2..end - 1]) {
                    for n in pattern_numbers(t, k + 1..i - 2, &consts) {
                        found.entry(n).or_insert((&f.path, "contains"));
                    }
                }
            }
            // a constant used outside its own definition: one named SE_x, or one that has the
            // upstream name of its value (`DAMAGE_SHIELD` = 59 = `SpellEffect::DamageShield`)
            if let Some(id) = t[i].ident()
                && !t[i - 1].is_ident("const")
                && let Some(vs) = consts.get(id)
            {
                let named = by_name.get(&plain(id.strip_prefix("SE_").unwrap_or(id)));
                for &n in vs {
                    if id.starts_with("SE_") {
                        found.entry(n).or_insert((&f.path, "SE_ constant"));
                    } else if named == Some(&n) {
                        found.entry(n).or_insert((&f.path, "named constant"));
                    }
                }
            }
        }
    }
    let rows = up
        .iter()
        .map(|r| {
            let id: i64 = r[0].parse().unwrap_or(-1);
            let uses: Vec<&str> = r[2].split(' ').filter(|u| !u.is_empty()).collect();
            let file = |u: &str| u.rsplit_once(':').map_or(u, |x| x.0).to_string();
            let is_bot = |u: &&str| {
                let f = file(u);
                let base = f.rsplit('/').next().unwrap_or("").to_string();
                base.starts_with("bot") || base.starts_with("merc")
            };
            let ex = if uses.is_empty() {
                Some("no upstream code names it")
            } else if uses.iter().all(is_bot) {
                Some("S1 bots")
            } else {
                None
            };
            let hit = found.get(&id);
            let mut x = row(format!("{} {}", r[0], r[1]), hit.map(|h| h.0), ex);
            x.bot = "-".into();
            x.note = match (x.state, hit) {
                (PRESENT, Some(h)) => h.1.to_string(),
                (MISSING, _) => uses.iter().map(|u| file(u)).collect::<Vec<_>>().join(" "),
                _ => String::new(),
            };
            x
        })
        .collect();
    Ok(Inventory {
        key: "spell-effects",
        title: "Spell effect ids",
        how: "Unit: an id of `namespace SpellEffect` in `common/spdat.h`. Excluded: no file of `zone/`, `world/` or `common/` names the id (nothing to port), or only bot and mercenary files do. Present: a file of `crates/zone/src` uses the id's number (a literal, or a constant of the crate with that value) in one of these forms: the pattern of a `match` arm or a `matches!`, `== N` / `!= N`, `[..].contains(..)`, each on an expression that names `effect`, `effect_id`, `effectid` or `spa` (or is `fx.id`, `e.id` or `e` in a file whose name starts with `spell`, or in `aa_bonuses.rs`); an argument passed to a function parameter with one of those four names (`buff_effect_sum(id, 59)`); or any use, outside its definition, of a constant named `SE_x` or of a constant that carries the id's upstream name (`DAMAGE_SHIELD` for `DamageShield`, case and underscores ignored). An id handled in a form the scan does not know reads as missing until `evidence.tsv` names the place. The note of a missing row lists the upstream files that name the id.",
        bot: false,
        rows,
    })
}

fn rules(root: &Path, repo: &Repo) -> Result<Inventory, String> {
    let mut read: BTreeMap<&str, &str> = BTreeMap::new();
    for f in repo.all_code() {
        if f.path.ends_with("/rule_defaults.rs") {
            continue;
        }
        for s in strs(&f.toks, 0..f.toks.len()) {
            if s.contains(':') {
                read.entry(s).or_insert(&f.path);
            }
        }
    }
    let rows = upstream(root, "rules")?
        .into_iter()
        .map(|r| {
            let ex = match r[0].split(':').next() {
                Some("Bots") => Some("S1 bots"),
                Some("Mercs") => Some("S2 mercenaries"),
                _ => None,
            };
            let mut x = row(&r[0], read.get(r[0].as_str()).copied(), ex);
            x.bot = "-".into();
            x.note = r[1].clone();
            x
        })
        .collect();
    Ok(Inventory {
        key: "rules",
        title: "Rules",
        how: "Unit: a rule of `common/ruletypes.h`. Present: its name (`\"Category:Name\"`) is a string literal in a Rust file that is not a test and not the generated list `rule_defaults.rs`. A rule that is not present is loaded and can be set, and nothing reads it.",
        bot: false,
        rows,
    })
}

/// Why the functions of an upstream file are not rows to port, if so.
fn file_excluded(f: &str) -> Option<&'static str> {
    let base = f.rsplit('/').next().unwrap_or(f);
    let stem = base.trim_end_matches(".cpp");
    if base.starts_with("bot")
        || f.contains("/bot_commands/")
        || ["lua_bot", "perl_bot"].contains(&stem)
    {
        Some("S1 bots")
    } else if base.starts_with("merc") || ["lua_merc", "perl_merc"].contains(&stem) {
        Some("S2 mercenaries")
    } else if base.starts_with("perl_")
        || base.starts_with("embperl")
        || base.starts_with("embparser")
        || base.starts_with("embxs")
        || stem == "perlpacket"
        || stem == "perl_eqdb"
        || stem == "perl_eqdb_res"
    {
        Some("S3 Perl")
    } else if f.starts_with("common/patches/")
        && !["rof2", "rof2_limits", "patches"].contains(&stem)
    {
        Some("S4 client versions other than RoF2")
    } else if stem.starts_with("console")
        && (f.starts_with("world/") || f.starts_with("common/net/"))
    {
        Some("S6b telnet console")
    } else if f.starts_with("zone/lua_")
        && !["lua_parser", "lua_parser_events", "lua_mod"].contains(&stem)
    {
        Some("counted in lua-api")
    } else if f.starts_with("zone/gm_commands/") {
        Some("counted in gm-commands and gm-sub-commands")
    } else if f.starts_with("common/json/")
        || f.starts_with("common/StackWalker/")
        || f.starts_with("common/termcolor/")
    {
        Some("third-party library")
    } else {
        None
    }
}

fn functions(root: &Path, repo: &Repo) -> Result<Inventory, String> {
    // every `A::B` (and longer) path in the text of the non-test Rust files -> the first file
    let mut cited: BTreeMap<String, &str> = BTreeMap::new();
    let mut words_seen: BTreeMap<&str, &str> = BTreeMap::new();
    let path = regex::Regex::new(r"[A-Za-z_]\w*(?:::~?[A-Za-z_]\w*)+").unwrap();
    let word = regex::Regex::new(r"[A-Za-z_]\w{7,}").unwrap();
    for f in repo.all_code() {
        if f.krate == "eq-ledger" {
            continue;
        }
        for m in path.find_iter(&f.text) {
            let segs: Vec<&str> = m.as_str().split("::").collect();
            for i in 0..segs.len() - 1 {
                cited.entry(segs[i..].join("::")).or_insert(&f.path);
            }
        }
        for m in word.find_iter(&f.text) {
            words_seen.entry(m.as_str()).or_insert(&f.path);
        }
    }
    let rows = upstream(root, "functions")?
        .into_iter()
        .map(|r| {
            let (file, name) = (&r[0], &r[1]);
            let ex = file_excluded(file);
            let found = if name.contains("::") {
                let segs: Vec<&str> = name.split("::").collect();
                // `EQ::ItemInstance::GetItem` is also cited as `ItemInstance::GetItem`
                (0..segs.len() - 1).find_map(|i| cited.get(&segs[i..].join("::")).copied())
            } else {
                words_seen.get(name.as_str()).copied()
            };
            let (state, rust) = match (ex, found) {
                (Some(why), _) => (EXCLUDED, why.to_string()),
                (None, Some(p)) => (PRESENT, p.to_string()),
                (None, None) => (UNKNOWN, String::new()),
            };
            Row {
                unit: format!("{file} {name}"),
                state,
                rust,
                bot: "-".into(),
                note: if r[2] == "1" {
                    String::new()
                } else {
                    format!("{} definitions", r[2])
                },
            }
        })
        .collect();
    Ok(Inventory {
        key: "functions",
        title: "Upstream functions",
        how: "Unit: a function name with a body in a `.cpp` file of `zone/`, `world/`, `loginserver/`, `ucs/`, `queryserv/`, `eqlaunch/`, `shared_memory/`, `client_files/` or `common/` (overloads in one file are one unit). Excluded: the files of a scope decision, the Lua and GM command files that have their own inventory, and third-party code. Present means cited, not ported: the text of a non-test Rust file contains the qualified name (`Mob::CalcMaxHP`), or, for a function without a class, the name as a word of 8 or more characters. Unknown: no Rust file cites it; the function may be ported under another name, folded into another function, or absent. A row leaves `unknown` when a Rust file cites the name or `evidence.tsv` names the Rust code or the reason it is not needed.",
        bot: false,
        rows,
    })
}

fn db_tables(root: &Path) -> Result<Inventory, String> {
    let rows = upstream(root, "db_tables")?
        .into_iter()
        .map(|r| {
            let p = format!("crates/eq-db-repos/src/tables/{}.rs", r[0]);
            let found = root.join(&p).exists().then_some(p.as_str());
            let ex = if r[0].starts_with("bot_") {
                Some("S1 bots")
            } else if r[0].starts_with("merc") && !r[0].starts_with("merchant") {
                Some("S2 mercenaries")
            } else {
                None
            };
            let mut x = row(&r[0], found, ex);
            x.bot = "-".into();
            x
        })
        .collect();
    Ok(Inventory {
        key: "db-tables",
        title: "Database tables",
        how: "Unit: a table with a generated repository in `common/repositories/base/`. Present: `crates/eq-db-repos/src/tables/<table>.rs` exists.",
        bot: false,
        rows,
    })
}

fn db_updates(root: &Path, repo: &Repo) -> Result<Inventory, String> {
    let mut lits: BTreeMap<&str, &str> = BTreeMap::new();
    for f in repo.all_code() {
        if f.krate == "eq-ledger" {
            continue;
        }
        for s in strs(&f.toks, 0..f.toks.len()) {
            lits.entry(s).or_insert(&f.path);
        }
    }
    let rows = upstream(root, "db_updates")?
        .into_iter()
        .map(|r| {
            let mut x = row(
                format!("{} {} {}", r[0], r[1], r[2]),
                lits.get(r[2].as_str()).copied(),
                None,
            );
            x.bot = "-".into();
            x
        })
        .collect();
    Ok(Inventory {
        key: "db-updates",
        title: "Database update entries",
        how: "Unit: a `ManifestEntry` of `common/database/database_update_manifest.h` or `database_update_manifest_custom.h` (the bot manifest is out with S1). Present: the entry's description is a string literal in a non-test Rust file, which is how a Rust copy of the manifest would carry it.",
        bot: false,
        rows,
    })
}

fn dev_tools(root: &Path) -> Result<Inventory, String> {
    const CPP_TREE: &[&str] = &[
        "utils/scripts/build/linux-build.sh",
        "utils/scripts/build/source-db-build.sh",
        "utils/scripts/build/tag-version.pl",
        "utils/scripts/vcxproj_dependencies.py",
        "utils/scripts/opcode_handlers.py",
        // decided 2026-12-03, second list: each reads, rewrites or builds files of the C++ tree
        "utils/raceconstantrename",
        "utils/doc_scripts",
        "utils/scripts/generators/log-alias-generator.pl",
        "utils/scripts/ppreader.pl",
        "utils/scripts/build/windows-build.ps1",
        "utils/scripts/build/should-release/main.go",
    ];
    // decided 2026-12-03, third list: tools that cannot do their work with the reference server
    // (upstream 1d9cb5c and its database), each with what stops it
    const NO_USE: &[(&str, &str)] = &[
        (
            "utils/scripts/factionmod.pl",
            "S5 cannot work with the reference: it reads 55 mod_ columns of faction_list, which has none",
        ),
        (
            "utils/scripts/generate_salvage.py",
            "S5 cannot work with the reference: its first query has an unclosed backtick",
        ),
        (
            "utils/scripts/serialize_items.pl",
            "S5 cannot work with the reference: it needs item_fieldlist.h, which upstream does not have",
        ),
        (
            "utils/scripts/throwpackets.pl",
            "S5 cannot work with the reference: PerlPacket::SetOpcode leaves OP_Unknown, so nothing is sent",
        ),
    ];
    let rows = upstream(root, "dev_tools")?
        .into_iter()
        .map(|r| {
            let ex = CPP_TREE
                .contains(&r[0].as_str())
                .then_some("S5 acts on the C++ source tree")
                .or_else(|| NO_USE.iter().find(|(u, _)| *u == r[0]).map(|(_, why)| *why));
            let mut x = row(&r[0], None, ex);
            x.bot = "-".into();
            x.note = format!("{} lines", r[2]);
            x
        })
        .collect();
    Ok(Inventory {
        key: "dev-tools",
        title: "Developer tools",
        how: "Unit: a program folder of `utils/` or a program file of `utils/scripts`. Present: only by an entry in `evidence.tsv` that names the Rust program; nothing is detected.",
        bot: false,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bot_and_merc_words() {
        assert_eq!(bot_or_merc("GetBotByID"), Some("S1 bots"));
        assert_eq!(bot_or_merc("IsBot"), Some("S1 bots"));
        assert_eq!(bot_or_merc("EVENT_SPELL_EFFECT_BOT"), Some("S1 bots"));
        assert_eq!(
            bot_or_merc("OP_MercenaryDataRequest"),
            Some("S2 mercenaries")
        );
        assert_eq!(bot_or_merc("IsMerc"), Some("S2 mercenaries"));
        assert_eq!(bot_or_merc("MerchantOpenShop"), None);
        assert_eq!(bot_or_merc("GetBottomSlot"), None);
        assert_eq!(bot_or_merc("merchant_set_item"), None);
        assert_eq!(words("GetNPCTypeID"), ["get", "npc", "type", "id"]);
    }

    /// A small source tree and upstream lists: every form the scans know, and what they must not match.
    #[test]
    fn scans_a_source_tree() {
        let dir = std::env::temp_dir().join(format!("eq-ledger-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let put = |path: &str, text: &str| {
            let p = dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        put(
            "crates/zone/src/lib.rs",
            r#"
mod spell_x;
#[cfg(test)]
mod itest_x;
const OP_KEEP_ALIVE: u16 = 0x0001;
const OP_RANGE_END: u16 = 0x4509;
fn world(op: u16, kind: u8) {
    match op {
        0 | OP_KEEP_ALIVE => {}
        0x4500..=OP_RANGE_END => {}
        _ => {}
    }
    // not an opcode match
    match kind { 0x0005 => {} _ => {} }
}
fn fire(e: &Engine) { e.event_npc(Event::Say, 1); let all = [Event::Death]; }
fn cmd(name: &str) { match name { "command_date" => {} "SetHaste" => {} _ => {} } }
fn rule(r: &Rules) -> bool { r.b("Character:UseXPConScaling") }
"#,
        );
        put(
            "crates/zone/src/spell_x.rs",
            r#"
const DAMAGE_SHIELD: i32 = 59;
const SE_CHARM: i32 = 22;
const UNRELATED: i32 = 30;
fn buff_effect_sum(&self, id: u16, effect: i32) -> i64 { 0 }
fn f(effect: i32, sp: &Spell, level: i32) {
    match effect { 0 | 79 => {} 100..=101 => {} _ => {} }
    if sp.effect_id[0] == 11 || matches!(effect, 3) || [85, 86].contains(&effect) {}
    self.buff_effect_sum(id, 147);
    let a = DAMAGE_SHIELD + SE_CHARM + UNRELATED;
    // not effect ids
    match level { 120 => {} _ => {} }
    if level == 121 {}
}
"#,
        );
        put(
            "crates/zone/src/itest_x.rs",
            "fn t(effect: i32) { match effect { 200 => {} _ => {} } }",
        );
        put(
            "crates/eq-quest-lua/src/lib.rs",
            r#"fn name(e: Event) -> &'static str { match e { Event::Say => "event_say", Event::Death => "event_death", Event::Slay => "event_slay" } }"#,
        );
        put(
            "crates/eq-bot/tests/a.rs",
            r##"fn s() { send(ops::OP_Camp); say("#date now"); lua("function event_say(e) e.self:Say('x') end"); }"##,
        );
        let up = |name: &str, rows: &str| {
            put(
                &format!("docs/ledger/upstream/{name}.tsv"),
                &format!("# x. Upstream EQEmu abc. y\ncols\n{rows}"),
            )
        };
        up(
            "server_opcodes",
            "zone\tServerOP_KeepAlive\t0x0001\tf\nzone\tServerOP_A\t0x4503\tf\nzone\tServerOP_B\t0x0005\tf\n",
        );
        up(
            "spell_effects",
            &[
                (0, "CurrentHP"),
                (3, "MovementSpeed"),
                (11, "AttackSpeed"),
                (22, "Charm"),
                (30, "Lull"),
                (59, "DamageShield"),
                (79, "CurrentHPOnce"),
                (85, "WeaponProc"),
                (86, "Reaction"),
                (101, "CompleteHeal"),
                (120, "HealRate"),
                (121, "ReverseDS"),
                (147, "PercentalHeal"),
                (200, "ProcChance"),
            ]
            .iter()
            .map(|(i, n)| format!("{i}\t{n}\tzone/spell_effects.cpp:1\n"))
            .collect::<String>(),
        );
        up(
            "quest_events",
            "0\tEVENT_SAY\tevent_say\n1\tEVENT_DEATH\tevent_death\n2\tEVENT_SLAY\tevent_slay\n3\tEVENT_BOT_X\tevent_bot_x\n",
        );
        up(
            "gm_commands",
            "date\t100\tcommand_date\nzone\t0\tcommand_zone\n",
        );
        up(
            "rules",
            "Character:UseXPConScaling\tbool\nCharacter:Other\tint\nBots:Enabled\tbool\n",
        );
        up(
            "zone_client_opcodes",
            "OP_Camp\tconnected\tHandle_OP_Camp\n",
        );

        let repo = Repo::load(&dir).unwrap();
        let states = |i: &Inventory| -> Vec<String> {
            i.rows
                .iter()
                .map(|r| format!("{}={}", r.unit.split(' ').next_back().unwrap(), r.state))
                .collect()
        };
        assert_eq!(
            states(&server_opcodes(&dir, &repo).unwrap()),
            [
                "ServerOP_KeepAlive=present",
                "ServerOP_A=present",
                "ServerOP_B=missing"
            ]
        );
        assert_eq!(
            states(&spell_effects(&dir, &repo).unwrap()),
            [
                "CurrentHP=present",
                "MovementSpeed=present",
                "AttackSpeed=present",
                "Charm=present",
                "Lull=missing",
                "DamageShield=present",
                "CurrentHPOnce=present",
                "WeaponProc=present",
                "Reaction=present",
                "CompleteHeal=present",
                "HealRate=missing",
                "ReverseDS=missing",
                "PercentalHeal=present",
                "ProcChance=missing"
            ]
        );
        let bot = Bot::new(&repo);
        let ev = quest_events(&dir, &repo, &bot).unwrap();
        assert_eq!(
            states(&ev),
            [
                "EVENT_SAY=present",
                "EVENT_DEATH=missing",
                "EVENT_SLAY=missing",
                "EVENT_BOT_X=excluded"
            ]
        );
        assert_eq!(ev.rows[0].bot, "tests/a.rs");
        let gm = gm_commands(&dir, &repo, &bot).unwrap();
        assert_eq!(states(&gm), ["#date=present", "#zone=missing"]);
        assert_eq!(
            (gm.rows[0].bot.as_str(), gm.rows[1].bot.as_str()),
            ("tests/a.rs", "")
        );
        assert_eq!(
            states(&rules(&dir, &repo).unwrap()),
            [
                "Character:UseXPConScaling=present",
                "Character:Other=missing",
                "Bots:Enabled=excluded"
            ]
        );
        let ops = zone_client_opcodes(&dir, &repo, &bot).unwrap();
        assert_eq!(
            (ops.rows[0].state, ops.rows[0].bot.as_str()),
            (MISSING, "tests/a.rs")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn excluded_files() {
        assert_eq!(file_excluded("zone/bot_command.cpp"), Some("S1 bots"));
        assert_eq!(
            file_excluded("zone/lua_client.cpp"),
            Some("counted in lua-api")
        );
        assert_eq!(file_excluded("zone/lua_parser.cpp"), None);
        assert_eq!(file_excluded("common/patches/rof2.cpp"), None);
        assert_eq!(
            file_excluded("common/patches/titanium.cpp"),
            Some("S4 client versions other than RoF2")
        );
        assert_eq!(file_excluded("zone/attack.cpp"), None);
    }
}
