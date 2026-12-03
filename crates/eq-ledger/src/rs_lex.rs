//! A tokenizer for Rust source and the two things the ledger reads from it: match arm patterns and
//! string literals. It is not a parser: it knows comments, strings, chars, lifetimes, numbers and
//! brackets, which is what finding `match x { A | B => ... }` needs.

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    /// The literal as written, without `_` and without a type suffix (`0x4500`, `17`).
    Num(String),
    Str(String),
    Punct(char),
}

#[derive(Clone, Debug)]
pub struct T {
    pub tok: Tok,
}

impl T {
    pub fn ident(&self) -> Option<&str> {
        match &self.tok {
            Tok::Ident(s) => Some(s),
            _ => None,
        }
    }
    pub fn is(&self, c: char) -> bool {
        self.tok == Tok::Punct(c)
    }
    pub fn is_ident(&self, s: &str) -> bool {
        self.ident() == Some(s)
    }
}

pub fn lex(src: &str) -> Vec<T> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let n = b.len();
    let id_start = |c: char| c.is_alphabetic() || c == '_';
    let id_char = |c: char| c.is_alphanumeric() || c == '_';
    while i < n {
        let c = b[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '/' && i + 1 < n && b[i + 1] == '/' {
            while i < n && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && i + 1 < n && b[i + 1] == '*' {
            let mut depth = 1;
            i += 2;
            while i < n && depth > 0 {
                if b[i] == '/' && i + 1 < n && b[i + 1] == '*' {
                    depth += 1;
                    i += 2;
                } else if b[i] == '*' && i + 1 < n && b[i + 1] == '/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else if c == '"' {
            let (s, ni) = string(&b, i + 1);
            out.push(T { tok: Tok::Str(s) });
            i = ni;
        } else if (c == 'r' || c == 'b') && raw_or_byte(&b, i).is_some() {
            let (s, ni) = raw_or_byte(&b, i).unwrap();
            out.push(T { tok: Tok::Str(s) });
            i = ni;
        } else if c == '\'' {
            // a char literal ('a', '\n', '\u{1F}') or a lifetime ('a, 'static)
            if i + 2 < n && b[i + 1] == '\\' {
                let mut j = i + 2;
                while j < n && b[j] != '\'' {
                    j += 1;
                }
                i = j + 1;
            } else if i + 2 < n && b[i + 2] == '\'' {
                i += 3;
            } else {
                i += 1;
                while i < n && id_char(b[i]) {
                    i += 1;
                }
            }
        } else if id_start(c) {
            let s = i;
            while i < n && id_char(b[i]) {
                i += 1;
            }
            out.push(T {
                tok: Tok::Ident(b[s..i].iter().collect()),
            });
        } else if c.is_ascii_digit() {
            let s = i;
            while i < n && (id_char(b[i])) {
                i += 1;
            }
            let raw: String = b[s..i].iter().filter(|c| **c != '_').collect();
            out.push(T {
                tok: Tok::Num(strip_suffix(&raw)),
            });
        } else {
            out.push(T { tok: Tok::Punct(c) });
            i += 1;
        }
    }
    out
}

fn strip_suffix(raw: &str) -> String {
    for suf in [
        "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
    ] {
        if let Some(p) = raw.strip_suffix(suf)
            && !p.is_empty()
        {
            return p.to_string();
        }
    }
    raw.to_string()
}

/// A normal string body starting after the opening quote: (content, index after the closing quote).
fn string(b: &[char], mut i: usize) -> (String, usize) {
    let mut s = String::new();
    while i < b.len() && b[i] != '"' {
        if b[i] == '\\' && i + 1 < b.len() {
            match b[i + 1] {
                'n' => s.push('\n'),
                't' => s.push('\t'),
                '\n' => {
                    // a line continuation: the newline and the indentation after it are dropped
                    i += 2;
                    while i < b.len() && b[i].is_whitespace() {
                        i += 1;
                    }
                    continue;
                }
                o => s.push(o),
            }
            i += 2;
        } else {
            s.push(b[i]);
            i += 1;
        }
    }
    (s, i + 1)
}

/// `r"..."`, `r#"..."#`, `b"..."`, `br#"..."#` at `i`, or None when the `r`/`b` starts an identifier.
fn raw_or_byte(b: &[char], i: usize) -> Option<(String, usize)> {
    let mut j = i;
    if b[j] == 'b' {
        j += 1;
    }
    if j < b.len() && b[j] == '"' && j > i {
        return Some(string(b, j + 1));
    }
    if j < b.len() && b[j] == 'r' {
        j += 1;
        let mut hashes = 0;
        while j < b.len() && b[j] == '#' {
            hashes += 1;
            j += 1;
        }
        if j < b.len() && b[j] == '"' {
            j += 1;
            let mut s = String::new();
            while j < b.len() {
                if b[j] == '"' && (0..hashes).all(|k| b.get(j + 1 + k) == Some(&'#')) {
                    return Some((s, j + 1 + hashes));
                }
                s.push(b[j]);
                j += 1;
            }
            return Some((s, j));
        }
    }
    None
}

/// The tokens without the `#[cfg(test)]` items: a `mod x { ... }` block or any other item that
/// follows the attribute, up to its closing brace or semicolon.
pub fn without_tests(t: Vec<T>) -> Vec<T> {
    let mut out = Vec::with_capacity(t.len());
    let mut i = 0;
    while i < t.len() {
        if is_cfg_test(&t, i) {
            let mut j = i + 7;
            // more attributes
            while j < t.len() && t[j].is('#') {
                j = skip_group(&t, j + 1);
            }
            let mut depth = 0i32;
            while j < t.len() {
                match t[j].tok {
                    Tok::Punct('{') | Tok::Punct('(') | Tok::Punct('[') => depth += 1,
                    Tok::Punct('}') | Tok::Punct(')') | Tok::Punct(']') => {
                        depth -= 1;
                        if depth == 0 && t[j].is('}') {
                            j += 1;
                            break;
                        }
                    }
                    Tok::Punct(';') if depth == 0 => {
                        j += 1;
                        break;
                    }
                    _ => {}
                }
                j += 1;
            }
            i = j;
        } else {
            out.push(t[i].clone());
            i += 1;
        }
    }
    out
}

/// `# [ cfg ( test ) ]` at `i`.
fn is_cfg_test(t: &[T], i: usize) -> bool {
    i + 6 < t.len()
        && t[i].is('#')
        && t[i + 1].is('[')
        && t[i + 2].is_ident("cfg")
        && t[i + 3].is('(')
        && t[i + 4].is_ident("test")
        && t[i + 5].is(')')
        && t[i + 6].is(']')
}

/// The names of the modules a file declares under `#[cfg(test)]` as `mod name;` (their files are tests).
pub fn test_mods(t: &[T]) -> Vec<String> {
    let mut v = Vec::new();
    for i in 0..t.len() {
        if is_cfg_test(t, i) {
            let mut j = i + 7;
            while j < t.len() && t[j].is('#') {
                j = skip_group(t, j + 1);
            }
            if j < t.len() && t[j].is_ident("pub") {
                j += 1;
                if j < t.len() && t[j].is('(') {
                    j = skip_group(t, j);
                }
            }
            if j + 2 < t.len()
                && t[j].is_ident("mod")
                && t[j + 2].is(';')
                && let Some(name) = t[j + 1].ident()
            {
                v.push(name.to_string());
            }
        }
    }
    v
}

/// `i` is at an opening bracket: the index after its closing one.
pub fn skip_group(t: &[T], i: usize) -> usize {
    let mut depth = 0i32;
    let mut j = i;
    while j < t.len() {
        match t[j].tok {
            Tok::Punct('{') | Tok::Punct('(') | Tok::Punct('[') => depth += 1,
            Tok::Punct('}') | Tok::Punct(')') | Tok::Punct(']') => {
                depth -= 1;
                if depth <= 0 {
                    return j + 1;
                }
            }
            _ => {}
        }
        j += 1;
    }
    j
}

/// One arm of a `match` (or the pattern of a `matches!`): token ranges into the file's tokens.
#[derive(Clone, Debug)]
pub struct Arm {
    /// The expression matched on.
    pub scrutinee: std::ops::Range<usize>,
    /// The pattern, without an `if` guard.
    pub pattern: std::ops::Range<usize>,
}

/// Every arm of every `match` block and every `matches!` call in the tokens.
pub fn arms(t: &[T]) -> Vec<Arm> {
    let mut out = Vec::new();
    for i in 0..t.len() {
        if t[i].is_ident("match") && (i == 0 || !t[i - 1].is('.')) {
            // the scrutinee runs to the first `{` outside parentheses and brackets
            let mut j = i + 1;
            let mut depth = 0i32;
            while j < t.len() {
                match t[j].tok {
                    Tok::Punct('(') | Tok::Punct('[') => depth += 1,
                    Tok::Punct(')') | Tok::Punct(']') => depth -= 1,
                    Tok::Punct('{') if depth == 0 => break,
                    Tok::Punct(';') if depth == 0 => break,
                    _ => {}
                }
                j += 1;
            }
            if j >= t.len() || !t[j].is('{') {
                continue;
            }
            let scrutinee = i + 1..j;
            let end = skip_group(t, j) - 1; // the closing brace of the match
            let mut p = j + 1;
            while p < end {
                // pattern: up to `=>` at depth 0
                let start = p;
                let mut depth = 0i32;
                let mut arrow = None;
                while p < end {
                    match t[p].tok {
                        Tok::Punct('(') | Tok::Punct('[') | Tok::Punct('{') => depth += 1,
                        Tok::Punct(')') | Tok::Punct(']') | Tok::Punct('}') => depth -= 1,
                        Tok::Punct('=') if depth == 0 && p + 1 < end && t[p + 1].is('>') => {
                            arrow = Some(p);
                            break;
                        }
                        _ => {}
                    }
                    p += 1;
                }
                let Some(arrow) = arrow else { break };
                out.push(Arm {
                    scrutinee: scrutinee.clone(),
                    pattern: start..guard(t, start, arrow),
                });
                // body: a block, or an expression up to the `,` at depth 0
                p = arrow + 2;
                if p < end && t[p].is('{') {
                    p = skip_group(t, p);
                    if p < end && t[p].is(',') {
                        p += 1;
                    }
                } else {
                    let mut depth = 0i32;
                    while p < end {
                        match t[p].tok {
                            Tok::Punct('(') | Tok::Punct('[') | Tok::Punct('{') => depth += 1,
                            Tok::Punct(')') | Tok::Punct(']') | Tok::Punct('}') => depth -= 1,
                            Tok::Punct(',') if depth == 0 => {
                                p += 1;
                                break;
                            }
                            _ => {}
                        }
                        p += 1;
                    }
                }
            }
        } else if t[i].is_ident("matches")
            && i + 2 < t.len()
            && t[i + 1].is('!')
            && t[i + 2].is('(')
        {
            let end = skip_group(t, i + 2) - 1;
            let mut depth = 0i32;
            let mut comma = None;
            for (p, tok) in t.iter().enumerate().take(end).skip(i + 3) {
                match tok.tok {
                    Tok::Punct('(') | Tok::Punct('[') | Tok::Punct('{') => depth += 1,
                    Tok::Punct(')') | Tok::Punct(']') | Tok::Punct('}') => depth -= 1,
                    Tok::Punct(',') if depth == 0 => {
                        comma = Some(p);
                        break;
                    }
                    _ => {}
                }
            }
            if let Some(c) = comma {
                out.push(Arm {
                    scrutinee: i + 3..c,
                    pattern: c + 1..guard(t, c + 1, end),
                });
            }
        }
    }
    out
}

/// The end of the pattern in `start..end`: the `if` of a guard at depth 0, or `end`.
fn guard(t: &[T], start: usize, end: usize) -> usize {
    let mut depth = 0i32;
    for (p, tok) in t.iter().enumerate().take(end).skip(start) {
        match &tok.tok {
            Tok::Punct('(') | Tok::Punct('[') | Tok::Punct('{') => depth += 1,
            Tok::Punct(')') | Tok::Punct(']') | Tok::Punct('}') => depth -= 1,
            Tok::Ident(s) if s == "if" && depth == 0 => return p,
            _ => {}
        }
    }
    end
}

/// A number token's value (`0x..`, `0b..`, `0o..` or decimal).
pub fn num(s: &str) -> Option<i64> {
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        i64::from_str_radix(h, 16).ok()
    } else if let Some(h) = s.strip_prefix("0b") {
        i64::from_str_radix(h, 2).ok()
    } else if let Some(h) = s.strip_prefix("0o") {
        i64::from_str_radix(h, 8).ok()
    } else {
        s.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pats(src: &str) -> Vec<String> {
        let t = lex(src);
        arms(&t)
            .iter()
            .map(|a| {
                t[a.pattern.clone()]
                    .iter()
                    .map(|x| match &x.tok {
                        Tok::Ident(s) | Tok::Num(s) => s.clone(),
                        Tok::Str(s) => format!("{s:?}"),
                        Tok::Punct(c) => c.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    #[test]
    fn arms_of_a_match() {
        let src = r##"
            // match in a comment { A => 1 }
            fn f(op: u16) -> u32 {
                match op {
                    0 | OP_A => 1,
                    ops::B if x >= 2 => { let s = "} => {"; 2 }
                    0x4500..=0x4509
                    | 0x4750 => g(|a, b| a + b),
                    "command_x" => match y { Inner::Q => 3, _ => 4 },
                    _ => 'x' as u32,
                }
            }
        "##;
        assert_eq!(
            pats(src),
            [
                "0 | OP_A",
                "ops : : B",
                "0x4500 . . = 0x4509 | 0x4750",
                "\"command_x\"",
                "_",
                "Inner : : Q",
                "_"
            ]
        );
    }

    #[test]
    fn matches_macro_and_tests_removed() {
        let src = "fn a() { matches!(effect, 3 | 11 if z) }\n#[cfg(test)]\nmod tests { fn b() { match q { 9 => 1 } } }\nfn c() {}";
        let t = without_tests(lex(src));
        assert_eq!(arms(&t).len(), 1);
        assert_eq!(pats("fn a() { matches!(effect, 3 | 11 if z) }"), ["3 | 11"]);
        assert!(t.iter().any(|x| x.is_ident("c")));
        assert_eq!(
            test_mods(&lex("#[cfg(test)]\nmod itest_aa;\nmod real;")),
            ["itest_aa"]
        );
    }

    #[test]
    fn literals() {
        let t = lex(
            "let a = 0x45_00u16; let s = r#\"a \"q\" b\"#; let l: &'static str = b\"x\"; let c = '\\'';",
        );
        assert!(t.iter().any(|x| x.tok == Tok::Num("0x4500".into())));
        assert!(t.iter().any(|x| x.tok == Tok::Str("a \"q\" b".into())));
        assert!(t.iter().any(|x| x.tok == Tok::Str("x".into())));
        assert_eq!(num("0x4500"), Some(0x4500));
        assert!(t.iter().any(|x| x.is_ident("c")));
    }
}
