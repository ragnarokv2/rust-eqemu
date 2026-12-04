//! RuleManager (common/rulesys.cpp): ruletypes.h defaults, then `rule_values` of the default ruleset,
//! then of the active ruleset, each parsed with the C++ Strings:: conversions.

use std::collections::HashMap;

use eq_db_repos::ext::to_int;
use eq_db_repos::tables::rule_sets::RuleSets;
use eq_db_repos::tables::rule_values::RuleValues;
use eq_db_repos::{Repo, cparse};
use mysql_async::prelude::Queryable;

use crate::rule_defaults::DEFAULTS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Int,
    Real,
    Bool,
    Str,
}

#[derive(Clone, Debug, PartialEq)]
enum Val {
    I(i32),
    R(f32),
    B(bool),
    S(String),
}

#[derive(Clone, Debug)]
pub struct Rules {
    vals: HashMap<&'static str, Val>,
    pub active_ruleset: i32,
    pub active_name: String,
    /// the rule table: ruletypes.h order, name, kind, default (a fork passes its own)
    defaults: &'static [(&'static str, Kind, &'static str)],
}

/// A rule table: (name, kind, default text)
pub type RuleTable = &'static [(&'static str, Kind, &'static str)];

/// Strings::ToBool
pub fn to_bool(s: &str) -> bool {
    ["true", "y", "yes", "on", "enable", "enabled"]
        .iter()
        .any(|w| s.contains(w))
        || to_int(s) != 0
}

/// Strings::ToFloat: strtof must consume the whole string (IsFloat), else 0.
pub fn to_float(s: &str) -> f32 {
    let b = s.as_bytes();
    let ws = b.iter().take_while(|c| c.is_ascii_whitespace()).count();
    let t = &b[ws..];
    let digits = |i: usize| t[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut i = usize::from(matches!(t.first(), Some(b'+' | b'-')));
    let int = digits(i);
    i += int;
    let mut frac = 0;
    if t.get(i) == Some(&b'.') {
        frac = digits(i + 1);
        i += 1 + frac;
    }
    if int + frac == 0 {
        return 0.0;
    }
    if matches!(t.get(i), Some(b'e' | b'E')) {
        let j = i + 1 + usize::from(matches!(t.get(i + 1), Some(b'+' | b'-')));
        if digits(j) > 0 {
            i = j + digits(j);
        }
    }
    if i != t.len() {
        return 0.0;
    }
    cparse::strtof(b)
}

fn parse(kind: Kind, v: &str) -> Val {
    match kind {
        Kind::Int => Val::I(to_int(v)),
        Kind::Real => Val::R(to_float(v)),
        Kind::Bool => Val::B(to_bool(v)),
        Kind::Str => Val::S(v.to_string()),
    }
}

impl Default for Rules {
    /// ResetRules: the compiled-in defaults (C++ literals, not Strings:: parsing).
    fn default() -> Self {
        Self::with_defaults(DEFAULTS)
    }
}

impl Rules {
    /// ResetRules over a given rule table
    pub fn with_defaults(defaults: RuleTable) -> Self {
        let vals = defaults
            .iter()
            .map(|&(n, k, d)| {
                let v = match k {
                    Kind::Int => Val::I(d.parse().unwrap_or(0)),
                    Kind::Real => Val::R(d.trim_end_matches('f').parse().unwrap_or(0.0)),
                    Kind::Bool => Val::B(d == "true"),
                    Kind::Str => Val::S(d.to_string()),
                };
                (n, v)
            })
            .collect();
        Rules {
            vals,
            active_ruleset: 0,
            active_name: "default".into(),
            defaults,
        }
    }

    pub fn i(&self, name: &str) -> i32 {
        match self.vals.get(name) {
            Some(Val::I(v)) => *v,
            _ => panic!("unknown int rule {name}"),
        }
    }
    pub fn b(&self, name: &str) -> bool {
        match self.vals.get(name) {
            Some(Val::B(v)) => *v,
            _ => panic!("unknown bool rule {name}"),
        }
    }
    pub fn r(&self, name: &str) -> f32 {
        match self.vals.get(name) {
            Some(Val::R(v)) => *v,
            _ => panic!("unknown real rule {name}"),
        }
    }
    pub fn s(&self, name: &str) -> &str {
        match self.vals.get(name) {
            Some(Val::S(v)) => v,
            _ => panic!("unknown string rule {name}"),
        }
    }

    /// SetRule without saving: false for an empty name/value or a rule that does not exist.
    pub fn set(&mut self, name: &str, value: &str, reload: bool) -> bool {
        if name.is_empty() || value.is_empty() {
            return false;
        }
        let Some(&(n, k, _)) = self.defaults.iter().find(|(n, _, _)| *n == name) else {
            return false;
        };
        if reload
            && (name.eq_ignore_ascii_case("World:UseClientBasedExpansionSettings")
                || name.eq_ignore_ascii_case("World:ExpansionSettings"))
        {
            return false;
        }
        self.vals.insert(n, parse(k, value));
        true
    }

    /// LoadRules(db, name, reload): false when the ruleset (or its rows) is missing.
    pub async fn load(&mut self, db: &mut impl Queryable, set: &str, reload: bool) -> bool {
        let sets = Repo::<RuleSets>::new();
        let values = Repo::<RuleValues>::new();
        let Ok(id) = sets.get_rule_set_id(db, set).await else {
            return false;
        };
        if id < 0 {
            return false;
        }
        self.active_ruleset = id;
        self.active_name = set.to_string();
        if reload {
            // ResetRules(reload) keeps the two expansion rules
            let keep: Vec<_> = [
                "World:UseClientBasedExpansionSettings",
                "World:ExpansionSettings",
            ]
            .iter()
            .filter_map(|n| self.vals.get_key_value(n).map(|(k, v)| (*k, v.clone())))
            .collect();
            *self = Rules {
                active_ruleset: id,
                active_name: set.to_string(),
                ..Rules::with_defaults(self.defaults)
            };
            self.vals.extend(keep);
        }
        let mut ids = vec![];
        if set != "default" {
            match sets.get_rule_set_id(db, "default").await {
                Ok(d) if d >= 0 => ids.push(d),
                _ => return false,
            }
        }
        ids.push(id);
        for rid in ids {
            let Ok(rows) = values.get_where(db, &format!("ruleset_id = {rid}")).await else {
                return false;
            };
            if rows.is_empty() {
                return false;
            }
            for e in rows {
                self.set(&e.rule_name, &e.rule_value, reload);
            }
        }
        eq_log::info!(
            "[rules] Loaded rule_set [{}] id [{}]",
            self.active_name,
            self.active_ruleset
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule reads of this crate's sources: (file, accessor, rule name).
    fn rule_reads(dir: &std::path::Path, out: &mut Vec<(String, char, String)>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            if path.is_dir() {
                rule_reads(&path, out);
                continue;
            }
            let bytes = std::fs::read(&path).unwrap_or_default();
            let text = String::from_utf8_lossy(&bytes);
            for (at, _) in text.match_indices('"') {
                let rest = &text[at + 1..];
                let Some(name) = rest.find('"').map(|end| &rest[..end]) else {
                    continue;
                };
                let is_name = name.contains(':')
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':');
                let Some(call) = text[..at].trim_end().strip_suffix('(') else {
                    continue;
                };
                let call = call.trim_end();
                for k in ['i', 'r', 'b', 's'] {
                    if is_name && call.ends_with(&format!(".{k}")) {
                        out.push((path.display().to_string(), k, name.to_string()));
                    }
                }
            }
        }
    }

    /// A read of a rule that is not in the table, or with the accessor of another kind, is a panic at
    /// the moment that line runs: every read in the sources names a rule of its kind.
    #[test]
    fn every_rule_read_names_a_rule_of_its_kind() {
        let mut reads = Vec::new();
        let src = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        rule_reads(std::path::Path::new(src), &mut reads);
        assert!(reads.len() >= 50, "{} rule reads found", reads.len());
        let bad: Vec<_> = reads
            .iter()
            .filter(|(_, k, name)| {
                let want = match k {
                    'i' => Kind::Int,
                    'r' => Kind::Real,
                    'b' => Kind::Bool,
                    _ => Kind::Str,
                };
                !crate::rule_defaults::DEFAULTS
                    .iter()
                    .any(|(n, kind, _)| n == name && *kind == want)
            })
            .collect();
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn defaults_and_set() {
        let mut r = Rules::default();
        assert_eq!(r.i("World:ZoneAutobootTimeoutMS"), 60000);
        assert_eq!(r.s("World:MOTD"), "");
        assert_eq!(r.r("Network:ClientDataRate"), 0.0);
        assert!(r.set("World:MaxClientsPerIP", "5", false));
        assert_eq!(r.i("World:MaxClientsPerIP"), 5);
        assert!(r.set("World:EnableTutorialButton", "yes", false));
        assert!(r.b("World:EnableTutorialButton"));
        assert!(r.set("Network:ResendDelayFactor", "1.5", false));
        assert_eq!(r.r("Network:ResendDelayFactor"), 1.5);
        assert!(r.set("Network:ResendDelayFactor", "1.5x", false));
        assert_eq!(r.r("Network:ResendDelayFactor"), 0.0);
        // ServerOP_Motd's SetRule("MOTD", ...) is not a rule name: nothing changes
        assert!(!r.set("MOTD", "hi", false));
        assert!(!r.set("World:ExpansionSettings", "1", true));
        assert!(!r.set("World:MaxClientsPerIP", "", false));
    }
}
