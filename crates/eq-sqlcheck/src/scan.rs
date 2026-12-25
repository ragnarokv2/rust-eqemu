//! Reads the SQL statements out of Rust source. Works on the token tree, so literals inside macros count too.

use std::collections::HashMap;

use std::sync::LazyLock;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use regex::Regex;

/// The calls that send SQL; their first argument is the statement.
const CALLS: &[&str] = &[
    "exec",
    "exec_batch",
    "exec_drop",
    "exec_first",
    "exec_fold",
    "exec_iter",
    "exec_map",
    "prep",
    "query",
    "query_drop",
    "query_first",
    "query_fold",
    "query_iter",
    "query_map",
];

#[derive(Debug, Clone)]
pub struct Stmt {
    pub file: String,
    pub line: usize,
    pub sql: String,
    /// values the code binds, where that can be seen
    pub bound: Option<usize>,
    /// placeholders that stand for names, not values: that part is not checked
    pub partial: Vec<String>,
    /// why the statement cannot be prepared at all
    pub unread: Option<String>,
    /// some placeholder got a neutral value, so a syntax error may be ours
    pub guessed: bool,
    pub test: bool,
}

/// Stands for a part of a `concat!` that is not a literal.
const HOLE: char = '\u{1}';

/// The methods of a generated repository whose text its `impl` blocks build statements from.
const REPO_METHODS: [&str; 7] = [
    "table_name",
    "primary_key",
    "columns_raw",
    "select_columns_raw",
    "base_select",
    "base_insert",
    "base_replace",
];

/// A string as written: a literal, `concat!` or `format!`.
#[derive(Debug, Clone)]
struct Text {
    raw: String,
    format: bool,
    args: Vec<Vec<TokenTree>>,
}

#[derive(Default)]
pub struct File {
    /// `const`, `static` and `let` names bound to one string
    /// each binding with its line: the last one above a statement is the one it means
    names: HashMap<String, Vec<(usize, Option<Text>)>>,
    found: Vec<(Text, usize, Option<usize>, bool)>,
    /// calls whose statement is not written at the call
    pub dynamic: Vec<usize>,
}

/// Names filled by hand, `name<TAB>value` or `path/file.rs:name<TAB>value`, for placeholders the source
/// alone does not explain.
pub type Fragments = HashMap<String, String>;

pub fn scan(src: &str) -> Result<File, String> {
    let ts: TokenStream = src.parse().map_err(|e| format!("{e}"))?;
    let mut f = File::default();
    walk(&mut f, ts, false, None);
    Ok(f)
}

fn lit(t: &TokenTree) -> Option<String> {
    let TokenTree::Literal(l) = t else {
        return None;
    };
    syn::parse_str::<syn::LitStr>(&l.to_string())
        .ok()
        .map(|s| s.value())
}

fn punct(t: Option<&TokenTree>, c: char) -> bool {
    matches!(t, Some(TokenTree::Punct(p)) if p.as_char() == c)
}

fn ident(t: Option<&TokenTree>) -> Option<String> {
    match t {
        Some(TokenTree::Ident(i)) => Some(i.to_string()),
        _ => None,
    }
}

fn split_commas(ts: TokenStream) -> Vec<Vec<TokenTree>> {
    let mut out = vec![Vec::new()];
    let mut angle = 0;
    for t in ts {
        match &t {
            TokenTree::Punct(p) if p.as_char() == ',' && angle == 0 => {
                out.push(Vec::new());
                continue;
            }
            // `::<u32, _>` holds commas that do not separate arguments
            TokenTree::Punct(p) if p.as_char() == '<' && angle > 0 => angle += 1,
            TokenTree::Punct(p) if p.as_char() == '<' => {
                if punct(out.last().and_then(|a| a.last()), ':') {
                    angle = 1;
                }
            }
            TokenTree::Punct(p) if p.as_char() == '>' && angle > 0 => angle -= 1,
            _ => {}
        }
        out.last_mut().unwrap().push(t);
    }
    if out.last().is_some_and(|a| a.is_empty()) {
        out.pop();
    }
    out
}

/// The string that starts `toks`: `"..."`, `concat!(...)`, `format!(...)`, possibly behind `&`.
fn text_at(toks: &[TokenTree]) -> Option<(Text, usize)> {
    let mut i = 0;
    while punct(toks.get(i), '&') {
        i += 1;
    }
    let first = toks.get(i)?;
    if let Some(raw) = lit(first) {
        let t = Text {
            raw,
            format: false,
            args: Vec::new(),
        };
        return Some((t, first.span().start().line));
    }
    let name = ident(Some(first))?;
    let TokenTree::Group(g) = toks.get(i + 2)? else {
        return None;
    };
    if !punct(toks.get(i + 1), '!') {
        return None;
    }
    let mut args = split_commas(g.stream());
    let line = g.span().start().line;
    match name.as_str() {
        "concat" => {
            let mut raw = String::new();
            for a in &args {
                // `$col`, another macro: the statement is known to have a hole
                match text_at(a) {
                    Some((t, _)) => raw += &t.raw,
                    None => raw.push(HOLE),
                }
            }
            let t = Text {
                raw,
                format: false,
                args: Vec::new(),
            };
            Some((t, line))
        }
        "format" | "format_args" | "write" | "writeln" => {
            if name.starts_with('w') && !args.is_empty() {
                args.remove(0);
            }
            if args.is_empty() {
                return None;
            }
            let (head, line) = text_at(&args.remove(0))?;
            let t = Text {
                raw: head.raw,
                format: true,
                args,
            };
            Some((t, line))
        }
        _ => None,
    }
}

/// How many values the second argument of an `exec_*` call binds.
fn bound_of(arg: Option<&Vec<TokenTree>>) -> Option<usize> {
    let mut a = arg?.as_slice();
    if ident(a.first()).as_deref() == Some("vec") && punct(a.get(1), '!') {
        a = &a[2..];
    }
    match a {
        [TokenTree::Group(g)]
            if matches!(g.delimiter(), Delimiter::Parenthesis | Delimiter::Bracket) =>
        {
            let parts = split_commas(g.stream());
            // `(x)` is not a tuple, and `[x; n]` has an unknown length
            let trailing = g.stream().to_string().trim_end().ends_with(',');
            if g.delimiter() == Delimiter::Parenthesis && parts.len() == 1 && !trailing {
                return None;
            }
            if g.stream().into_iter().any(|t| punct(Some(&t), ';')) {
                return None;
            }
            Some(parts.len())
        }
        _ => None,
    }
}

/// `test` marks `#[cfg(test)]` and `#[test]` code; `bound` is what the enclosing call binds.
fn walk(f: &mut File, ts: TokenStream, test: bool, bound: Option<Option<usize>>) {
    let toks: Vec<TokenTree> = ts.into_iter().collect();
    let mut i = 0;
    let mut next_is_test = false;
    // set by the call that was just recognised: its group gets the statement's bound values
    while i < toks.len() {
        // attributes (doc comments are attributes too) hold no statements
        if punct(toks.get(i), '#') {
            let j = i + 1 + usize::from(punct(toks.get(i + 1), '!'));
            if let Some(TokenTree::Group(g)) = toks.get(j)
                && g.delimiter() == Delimiter::Bracket
            {
                let s = g.stream().to_string();
                next_is_test |= s == "test"
                    || s.starts_with("tokio :: test")
                    || (s.starts_with("cfg") && s.contains("test"));
                i = j + 1;
                continue;
            }
        }
        if let Some(kw) = ident(toks.get(i))
            && matches!(kw.as_str(), "const" | "static" | "let")
        {
            bind(f, &toks[i + 1..]);
        }
        // a parameter hides any earlier binding of its name
        if ident(toks.get(i)).as_deref() == Some("fn")
            && let Some(TokenTree::Group(g)) = toks[i + 1..].iter().take(24).find(
                |t| matches!(t, TokenTree::Group(g) if g.delimiter() == Delimiter::Parenthesis),
            )
        {
            for a in split_commas(g.stream()) {
                if punct(a.get(1), ':')
                    && let Some(name) = ident(a.first())
                {
                    let line = g.span().start().line;
                    // `zones: &Repo<Zone>`: `zones.table_name()` is that entity's table
                    if let Some(at) = a
                        .iter()
                        .position(|t| ident(Some(t)).as_deref() == Some("Repo"))
                        && let Some(entity) = ident(a.get(at + 2))
                    {
                        repo_methods(f, &format!("{name}::"), &entity, line);
                    }
                    f.add(name, line, None);
                }
            }
        }
        // `impl Repo<Zone>`: `self.table_name()` below is that entity's table
        if ident(toks.get(i)).as_deref() == Some("impl")
            && ident(toks.get(i + 1)).as_deref() == Some("Repo")
            && punct(toks.get(i + 2), '<')
            && let Some(entity) = ident(toks.get(i + 3))
        {
            repo_methods(f, "", &entity, toks[i + 1].span().start().line);
        }
        // a literal, concat! or format! that is not part of a larger one
        if let Some((text, line)) = text_at(&toks[i..i + (toks.len() - i).min(4)])
            && !punct(toks.get(i), '&')
        {
            f.found
                .push((text, line, bound.flatten(), test || next_is_test));
            if lit(&toks[i]).is_some() {
                i += 1;
            } else {
                i += 3;
            }
            continue;
        }
        if punct(toks.get(i), '.')
            && let Some(
                "starts_with" | "ends_with" | "contains" | "replace" | "replacen" | "strip_prefix"
                | "strip_suffix",
            ) = ident(toks.get(i + 1)).as_deref()
        {
            i += 3;
            continue;
        }
        if punct(toks.get(i), '.')
            && let Some(name) = ident(toks.get(i + 1))
            && CALLS.contains(&name.as_str())
        {
            // skip a turbofish
            let mut j = i + 2;
            while j < toks.len() && !matches!(toks[j], TokenTree::Group(_)) {
                j += 1;
            }
            if let Some(TokenTree::Group(g)) = toks.get(j)
                && g.delimiter() == Delimiter::Parenthesis
            {
                let args = split_commas(g.stream());
                if let Some(first) = args.first() {
                    let written = first.iter().any(|t| lit(t).is_some())
                        || text_at(first).is_some()
                        || first.iter().any(|t| matches!(t, TokenTree::Group(g) if g.stream().to_string().contains('"')));
                    if !written {
                        f.dynamic.push(g.span().start().line);
                    }
                    let n = if name.starts_with("query") {
                        Some(0)
                    } else if name == "exec_batch" || name == "prep" {
                        None
                    } else {
                        bound_of(args.get(1))
                    };
                    walk(f, g.stream(), test || next_is_test, Some(n));
                    i = j + 1;
                    continue;
                }
            }
        }
        match &toks[i] {
            TokenTree::Group(g) => {
                let inner = test || next_is_test;
                walk(f, g.stream(), inner, bound);
                if g.delimiter() == Delimiter::Brace {
                    next_is_test = false;
                }
            }
            TokenTree::Punct(p) if p.as_char() == ';' => next_is_test = false,
            _ => {}
        }
        i += 1;
    }
}

fn repo_methods(f: &mut File, receiver: &str, entity: &str, line: usize) {
    for name in REPO_METHODS {
        let t = Text {
            raw: format!("{{{entity}::{name}}}"),
            format: true,
            args: Vec::new(),
        };
        f.add(format!("{receiver}{name}"), line, Some(t));
    }
}

/// `[mut] NAME [: type] = <string>;`
fn bind(f: &mut File, rest: &[TokenTree]) {
    // `let (a, b) = (x, y);`
    if let [TokenTree::Group(names), eq, TokenTree::Group(values), ..] = rest
        && punct(Some(eq), '=')
        && names.delimiter() == Delimiter::Parenthesis
        && values.delimiter() == Delimiter::Parenthesis
    {
        let line = eq.span().start().line;
        for (n, v) in split_commas(names.stream())
            .iter()
            .zip(split_commas(values.stream()))
        {
            if let Some(name) = ident(n.last())
                && !is_clone_of(&v, &name)
            {
                f.add(name, line, value_of(&v));
            }
        }
        return;
    }
    let skip = usize::from(ident(rest.first()).as_deref() == Some("mut"));
    let Some(name) = ident(rest.get(skip)) else {
        return;
    };
    let Some(eq) = rest
        .iter()
        .take(16)
        .position(|t| punct(Some(t), '=') || punct(Some(t), ';'))
    else {
        return;
    };
    let after: Vec<TokenTree> = rest[eq + 1..]
        .iter()
        .take_while(|t| !punct(Some(t), ';'))
        .cloned()
        .collect();
    let value = value_of(&after).filter(|_| punct(rest.get(eq), '='));
    f.add(name, rest[eq].span().start().line, value);
}

fn value_of(expr: &[TokenTree]) -> Option<Text> {
    text_at(expr).map(|v| v.0).or_else(|| {
        prefixed(expr).map(|raw| Text {
            raw,
            format: false,
            args: Vec::new(),
        })
    })
}

/// `t.clone()`: the same value again, so the earlier binding of `t` stays.
fn is_clone_of(expr: &[TokenTree], name: &str) -> bool {
    matches!(expr, [first, _, method, _] if ident(Some(first)).as_deref() == Some(name)
        && ident(Some(method)).as_deref() == Some("clone"))
}

/// `db.t("items")`: the table's name behind the tests' prefix.
fn prefixed(expr: &[TokenTree]) -> Option<String> {
    let end = expr.len() - usize::from(punct(expr.last(), '?'));
    let [.., TokenTree::Ident(f), TokenTree::Group(g)] = &expr[..end] else {
        return None;
    };
    let args = split_commas(g.stream());
    match args.as_slice() {
        [a] if f == "t" && a.len() == 1 => lit(&a[0]),
        _ => None,
    }
}

impl File {
    fn add(&mut self, name: String, line: usize, value: Option<Text>) {
        self.names.entry(name).or_default().push((line, value));
    }
}

pub struct Names<'a> {
    pub path: &'a str,
    pub file: &'a File,
    pub global: &'a HashMap<String, Option<String>>,
    pub fragments: &'a Fragments,
    /// `Entity::table_name` and `Entity::primary_key` of the generated repositories
    pub entities: &'a HashMap<String, String>,
}

impl File {
    /// The plain string constants of this file, for the other files.
    pub fn exports(&self) -> impl Iterator<Item = (&String, String)> {
        self.names.iter().filter_map(|(n, t)| {
            let t = match t.as_slice() {
                [(_, Some(t))] => t,
                _ => return None,
            };
            (!t.format && n.chars().all(|c| !c.is_lowercase())).then(|| (n, t.raw.clone()))
        })
    }

    pub fn statements(&self, path: &str, test_file: bool, names: &Names) -> Vec<Stmt> {
        let sql = Regex::new(concat!(
            r"(?s)^\s*(?:(?:SELECT|INSERT|UPDATE|DELETE|REPLACE|TRUNCATE|ALTER|CREATE|DROP|SHOW)\b",
            r"|(?i:select\b.*\bfrom\b.*(?:`|=|\?)|insert\s+(?:ignore\s+)?into\s|delete\s+from\s+\S+\s+where\b",
            r"|update\s+\S+\s+set\s+\S+\s*=|replace\s+into\s))"
        ))
        .unwrap();
        let tail = Regex::new(r"^\s*UPDATE\s+`?\w+`?\s*=").unwrap();
        let cut =
            Regex::new(r"(?i)(\b(FROM|INTO|UPDATE|WHERE|VALUES|SET|AND|OR|NOT|JOIN|BY)|[,(=])\s*$")
                .unwrap();
        let locks = Regex::new(r"(?i)\bFOR\s+UPDATE\s*$").unwrap();
        let mut out = Vec::new();
        for (text, line, bound, test) in &self.found {
            let mut r = Rendered::default();
            render(text, *line, names, 0, &mut r);
            // `ON DUPLICATE KEY UPDATE`'s tail, not a statement
            if !sql.is_match(&r.sql)
                || tail.is_match(&r.sql)
                || r.sql.split_whitespace().count() < 2
            {
                continue;
            }
            if r.sql.contains(HOLE) {
                r.sql = r.sql.replace(HOLE, "…");
                r.unread = Some("concat! with a macro part".to_string());
            }
            // `WHERE name = '` is finished by a `push` further down
            let open_quote = r.sql.matches('\'').count() % 2 == 1;
            if (open_quote || cut.is_match(&r.sql) && !locks.is_match(&r.sql)) && r.unread.is_none()
            {
                r.unread = Some("continued by concatenation".to_string());
            }
            out.push(Stmt {
                file: path.to_string(),
                line: *line,
                sql: r.sql,
                bound: *bound,
                partial: r.partial,
                unread: r.unread,
                guessed: r.guessed,
                test: *test || test_file,
            });
        }
        out
    }
}

#[derive(Default)]
struct Rendered {
    sql: String,
    partial: Vec<String>,
    unread: Option<String>,
    guessed: bool,
}

/// The name a `format!` argument goes by: its last identifier, or the string it is.
fn arg_name(a: &[TokenTree]) -> (Option<String>, Option<String>) {
    if let Some((t, _)) = text_at(a)
        && !t.format
    {
        return (None, Some(t.raw));
    }
    if let Some(table) = prefixed(a) {
        return (None, Some(table));
    }
    let path: Vec<String> = a
        .iter()
        .take_while(|t| !matches!(t, TokenTree::Group(_)))
        .filter_map(|t| ident(Some(t)))
        .collect();
    let name = match path.as_slice() {
        [receiver, method] if receiver != "self" && REPO_METHODS.contains(&method.as_str()) => {
            Some(format!("{receiver}::{method}"))
        }
        _ => path.last().cloned(),
    };
    (name, None)
}

fn lookup(name: &str, line: usize, names: &Names, depth: u8, r: &mut Rendered) -> Option<String> {
    // a receiver that is not a typed parameter is taken for the repository of this `impl`
    let name = match name.split_once("::") {
        Some((_, method))
            if REPO_METHODS.contains(&method)
                && !names.file.names.contains_key(name)
                && !names.entities.contains_key(name) =>
        {
            method
        }
        _ => name,
    };
    let here = names.fragments.iter().find_map(|(key, v)| {
        let (file, n) = key.split_once(':')?;
        (n == name && names.path.ends_with(file)).then_some(v)
    });
    if let Some(v) = here.or_else(|| names.fragments.get(name)) {
        return Some(v.clone());
    }
    if let Some(v) = names.entities.get(name) {
        return Some(v.clone());
    }
    let Some(all) = names.file.names.get(name) else {
        return names.global.get(name).cloned().flatten();
    };
    let above = all.iter().rev().find(|(l, _)| *l <= line);
    let (at, t) = above.or(all.first())?;
    let t = t.as_ref().filter(|_| depth < 4)?;
    let mut inner = Rendered::default();
    render(t, *at, names, depth + 1, &mut inner);
    if inner.unread.is_some() {
        return None;
    }
    r.partial.append(&mut inner.partial);
    r.guessed |= inner.guessed;
    Some(inner.sql)
}

/// Whether a placeholder after `before` can only be a value.
fn value_position(before: &str) -> bool {
    let b = before.trim_end();
    if before.matches('\'').count() % 2 == 1 {
        return true;
    }
    static LIST: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(VALUES|IN)\s*\(|\bLIMIT\b|\b[A-Z_]+\($").unwrap());
    let up = b.to_ascii_uppercase();
    if [
        "=",
        "<",
        ">",
        "+",
        "-",
        "/",
        "%",
        " LIKE",
        " LIMIT",
        " OFFSET",
        " INTERVAL",
        " BETWEEN",
    ]
    .iter()
    .any(|e| up.ends_with(e))
    {
        return true;
    }
    (b.ends_with('(') || b.ends_with(',')) && LIST.is_match(b)
        || up.ends_with(" AND") && up.contains(" BETWEEN ")
}

fn render(text: &Text, line: usize, names: &Names, depth: u8, r: &mut Rendered) {
    // a literal with `{p}` in it is filled in with `str::replace`
    static BRACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{[a-z_]\w*\}").unwrap());
    let replaced = !text.format && BRACE.is_match(&text.raw);
    if !text.format && !replaced {
        r.sql += &text.raw;
        return;
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut chars = text.raw.chars().peekable();
    let mut positional = 0;
    while let Some(c) = chars.next() {
        if !replaced && (c == '{' || c == '}') && chars.peek() == Some(&c) {
            chars.next();
            r.sql.push(c);
            continue;
        }
        if c != '{' || (replaced && !chars.peek().is_some_and(|c| c.is_alphabetic())) {
            r.sql.push(c);
            continue;
        }
        let spec: String = chars.by_ref().take_while(|&c| c != '}').collect();
        let key = if spec.contains("::") {
            spec.as_str()
        } else {
            spec.split(':').next().unwrap_or("")
        };
        let index = if key.is_empty() {
            positional += 1;
            Some(positional - 1)
        } else {
            key.parse().ok()
        };
        let arg = match index {
            Some(i) => text.args.get(i),
            None => text
                .args
                .iter()
                .find(|a| ident(a.first()).as_deref() == Some(key) && punct(a.get(1), '=')),
        };
        let (name, string) = match arg {
            Some(a) if index.is_none() => arg_name(&a[2..]),
            Some(a) => arg_name(a),
            None => (Some(key.to_string()), None),
        };
        let name = name.unwrap_or_default();
        let next = chars.peek().copied().unwrap_or(' ');
        // `{p}items`: a table prefix, empty outside the tests that copy tables
        // but `marked_{n}_id` is a numbered column
        if (next.is_alphabetic() || next == '_') && !r.sql.ends_with('_') {
            continue;
        }
        if let Some(v) = string.or_else(|| lookup(&name, line, names, depth, r)) {
            r.sql += &v;
            continue;
        }
        let shown = if name.is_empty() {
            "{}".to_string()
        } else {
            format!("{{{name}}}")
        };
        let before = r.sql.trim_end_matches('`');
        let last = before
            .split_whitespace()
            .last()
            .unwrap_or("")
            .to_ascii_uppercase();
        r.guessed = true;
        if before.ends_with(word) {
            // `zz_copy_{pid}`
            r.sql.push('1');
        } else if before.ends_with(char::is_whitespace)
            && matches!(last.as_str(), "FROM" | "INTO" | "UPDATE" | "JOIN" | "TABLE")
        {
            r.unread = Some(format!("table name {shown} is built at run time"));
            r.sql += &shown;
        } else {
            if !value_position(&r.sql) {
                r.partial.push(shown);
            }
            r.sql.push('1');
        }
    }
}

/// The table and column list of a generated repository (`crates/eq-db-repos/src/tables`).
fn columns(src: &str) -> Option<(String, String)> {
    static TABLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"const TABLE: &'static str = "([^"]+)""#).unwrap());
    static COL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"Col \{\s*name: "([^"]+)""#).unwrap());
    let t = TABLE.captures(src)?[1].to_string();
    let cols: Vec<&str> = COL
        .captures_iter(src)
        .map(|c| c.get(1).unwrap().as_str())
        .collect();
    (!cols.is_empty()).then(|| (t, cols.join(", ")))
}

/// The statement every generated repository builds from its columns.
pub fn repository(src: &str) -> Option<String> {
    let (t, cols) = columns(src)?;
    Some(format!("SELECT {cols} FROM {t}"))
}

/// What [`REPO_METHODS`] give for one generated table, keyed `Entity::method`.
pub fn entity(src: &str) -> Vec<(String, String)> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"impl Entity for (\w+)").unwrap());
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"const PRIMARY_KEY: &'static str = "([^"]+)""#).unwrap());
    let (Some(name), Some(key), Some((t, c))) =
        (NAME.captures(src), KEY.captures(src), columns(src))
    else {
        return Vec::new();
    };
    let values = [
        t.clone(),
        key[1].to_string(),
        c.clone(),
        c.clone(),
        format!("SELECT {c} FROM {t}"),
        format!("INSERT INTO {t} ({c}) "),
        format!("REPLACE INTO {t} ({c}) "),
    ];
    REPO_METHODS
        .iter()
        .zip(values)
        .map(|(m, v)| (format!("{}::{m}", &name[1]), v))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_are_read_as_written() {
        let src = r#"
            fn f(c: &mut Conn, id: u32) {
                c.exec_drop("SELECT a FROM t WHERE id = ?", (id,));
                c.query_drop(format!("SELECT b FROM t WHERE id = {id}"));
                c.query_drop("UPDATE t \
                              SET c = 1");
                c.exec_drop("DELETE FROM t WHERE id = ? AND d = ?", (id,));
                c.query_drop(elsewhere);
            }
        "#;
        let file = scan(src).unwrap();
        let (global, fragments, entities) = Default::default();
        let names = Names {
            path: "x.rs",
            file: &file,
            global: &global,
            fragments: &fragments,
            entities: &entities,
        };
        let got: Vec<(String, Option<usize>)> = file
            .statements("x.rs", false, &names)
            .into_iter()
            .map(|s| (s.sql, s.bound))
            .collect();
        let want = [
            ("SELECT a FROM t WHERE id = ?", Some(1)),
            ("SELECT b FROM t WHERE id = 1", None),
            ("UPDATE t SET c = 1", None),
            ("DELETE FROM t WHERE id = ? AND d = ?", Some(1)),
        ];
        for (sql, bound) in want {
            assert!(
                got.iter()
                    .any(|g| g.0 == sql && (bound.is_none() || g.1 == bound)),
                "{sql} {bound:?} not in {got:?}"
            );
        }
        assert_eq!(file.dynamic.len(), 1);
    }
}
