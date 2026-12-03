//! The Rust source of the workspace as tokens: which files are tests, the match arms of each file,
//! the integer constants of each crate.

use crate::rs_lex::{Arm, T, Tok, arms, lex, num, test_mods, without_tests};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub struct Src {
    /// Path from the repository root, with `/`.
    pub path: String,
    /// The folder name under `crates/`.
    pub krate: String,
    /// A file under `tests/`, `benches/` or `examples/`, or a module declared under `#[cfg(test)]`.
    pub test: bool,
    pub text: String,
    /// The tokens without the `#[cfg(test)]` items.
    pub toks: Vec<T>,
    pub arms: Vec<Arm>,
}

pub struct Repo {
    pub files: Vec<Src>,
}

impl Repo {
    pub fn load(root: &Path) -> Result<Repo, String> {
        let mut paths = Vec::new();
        walk(root, &root.join("crates"), &mut paths);
        paths.sort();
        let mut files = Vec::new();
        let mut test_prefixes: Vec<String> = Vec::new();
        for path in paths {
            let bytes = std::fs::read(root.join(&path)).map_err(|e| format!("{path}: {e}"))?;
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let all = lex(&text);
            // `#[cfg(test)] mod x;` in a/b.rs names a/b/x.rs; in lib.rs, main.rs or mod.rs it names a/x.rs
            let (dir, file) = path.rsplit_once('/').unwrap();
            let stem = file.trim_end_matches(".rs");
            let base = if ["lib", "main", "mod"].contains(&stem) {
                dir.to_string()
            } else {
                format!("{dir}/{stem}")
            };
            for m in test_mods(&all) {
                test_prefixes.push(format!("{base}/{m}.rs"));
                test_prefixes.push(format!("{base}/{m}/"));
            }
            let krate = path.split('/').nth(1).unwrap_or("").to_string();
            let test = path
                .split('/')
                .skip(2)
                .any(|p| ["tests", "benches", "examples", "fuzz"].contains(&p));
            let toks = without_tests(all);
            let arms = arms(&toks);
            files.push(Src {
                path,
                krate,
                test,
                text,
                toks,
                arms,
            });
        }
        for f in &mut files {
            if test_prefixes.iter().any(|p| f.path.starts_with(p.as_str())) {
                f.test = true;
            }
        }
        Ok(Repo { files })
    }

    /// The files of a crate that are not tests.
    pub fn code<'a>(&'a self, krate: &'a str) -> impl Iterator<Item = &'a Src> + 'a {
        self.files
            .iter()
            .filter(move |f| f.krate == krate && !f.test)
    }

    /// Every file of the workspace that is not a test.
    pub fn all_code(&self) -> impl Iterator<Item = &Src> {
        self.files.iter().filter(|f| !f.test)
    }

    /// `const NAME: <type> = <integer>;` of a crate's non-test files: name -> values.
    pub fn consts(&self, krate: &str) -> BTreeMap<String, BTreeSet<i64>> {
        let mut m: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
        for f in self.code(krate) {
            let t = &f.toks;
            for i in 0..t.len() {
                if !t[i].is_ident("const") {
                    continue;
                }
                let Some(name) = t.get(i + 1).and_then(|x| x.ident()) else {
                    continue;
                };
                // up to the `=`, then one number and `;`
                let mut j = i + 2;
                while j < t.len() && !t[j].is('=') && !t[j].is(';') {
                    j += 1;
                }
                if j + 2 < t.len()
                    && t[j].is('=')
                    && t[j + 2].is(';')
                    && let Tok::Num(n) = &t[j + 1].tok
                    && let Some(v) = num(n)
                {
                    m.entry(name.to_string()).or_default().insert(v);
                }
            }
        }
        m
    }
}

fn walk(root: &Path, d: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            // the ledger tool's own source names upstream units in its texts and tests
            if p.file_name()
                .is_some_and(|n| n == "target" || n == "eq-ledger")
            {
                continue;
            }
            walk(root, &p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(
                p.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
}

/// The numbers a pattern names: literals, ranges (`a..=b`, `a..b`) and the constants of `consts`.
pub fn pattern_numbers(
    t: &[T],
    pat: std::ops::Range<usize>,
    consts: &BTreeMap<String, BTreeSet<i64>>,
) -> Vec<i64> {
    let mut out = Vec::new();
    let value = |x: &T| -> Vec<i64> {
        match &x.tok {
            Tok::Num(n) => num(n).into_iter().collect(),
            Tok::Ident(s) => consts
                .get(s)
                .map(|v| v.iter().copied().collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    };
    let mut i = pat.start;
    while i < pat.end {
        let v = value(&t[i]);
        if v.is_empty() {
            i += 1;
            continue;
        }
        // a path `a::B` resolves at its last segment only
        if i + 2 < pat.end && t[i + 1].is(':') && t[i + 2].is(':') {
            i += 1;
            continue;
        }
        if i + 2 < pat.end && t[i + 1].is('.') && t[i + 2].is('.') {
            let inclusive = i + 3 < pat.end && t[i + 3].is('=');
            let mut j = i + 3 + usize::from(inclusive);
            // the upper end may be a path
            while j + 2 < pat.end && t[j + 1].is(':') && t[j + 2].is(':') {
                j += 3;
            }
            if j < pat.end
                && let (Some(&lo), Some(&hi)) = (v.first(), value(&t[j]).first())
                && hi >= lo
                && hi - lo < 100_000
            {
                let hi = if inclusive { hi } else { hi - 1 };
                out.extend(lo..=hi);
                i = j + 1;
                continue;
            }
        }
        out.extend(v);
        i += 1;
    }
    out
}

/// The identifiers of a token range.
pub fn idents(t: &[T], r: std::ops::Range<usize>) -> impl Iterator<Item = &str> {
    t[r].iter().filter_map(|x| x.ident())
}

/// The string literals of a token range.
pub fn strs(t: &[T], r: std::ops::Range<usize>) -> impl Iterator<Item = &str> {
    t[r].iter().filter_map(|x| match &x.tok {
        Tok::Str(s) => Some(s.as_str()),
        _ => None,
    })
}
