//! RuleManager (common/rulesys.cpp): every rule of ruletypes.h with its default, overridden by the
//! rule_values rows of the "default" set and then of the active set, as LoadRules does.

use std::collections::HashMap;

use crate::rule_defaults::DEFAULTS;
use crate::strings::{to_bool, to_float, to_int};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Int,
    Real,
    Bool,
    Str,
}

#[derive(Clone, Debug, PartialEq)]
enum Val {
    Int(i32),
    Real(f32),
    Bool(bool),
    Str(String),
}

/// The formulas the zone calls (`Hooks::formulas`): upstream's unless a fork supplies its own. It
/// travels with the rules because every place that computes a stat already has them.
#[derive(Clone)]
pub struct FormulaHandle(pub std::sync::Arc<eq_formulas::DynFormulas>);

impl Default for FormulaHandle {
    fn default() -> Self {
        FormulaHandle(eq_formulas::vanilla_formulas())
    }
}

impl std::fmt::Debug for FormulaHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FormulaHandle")
    }
}

#[derive(Clone, Debug)]
pub struct Rules {
    values: HashMap<&'static str, Val>,
    pub(crate) formula: eq_formulas::Rules,
    /// the formula implementation (`Hooks::formulas`)
    pub formulas: FormulaHandle,
    pub active_ruleset: i32,
    pub active_name: String,
    /// the rule table: ruletypes.h order, name, kind, default text (a fork passes its own, U1)
    defaults: RuleTable,
}

/// A rule table: (name, kind, default text)
pub type RuleTable = &'static [(&'static str, Kind, &'static str)];

fn parse(kind: Kind, v: &str) -> Val {
    match kind {
        Kind::Int => Val::Int(to_int(v)),
        Kind::Real => Val::Real(to_float(v)),
        Kind::Bool => Val::Bool(to_bool(v)),
        Kind::Str => Val::Str(v.to_string()),
    }
}

impl Default for Rules {
    /// ResetRules: the ruletypes.h defaults.
    fn default() -> Self {
        Self::with_defaults(DEFAULTS)
    }
}

impl Rules {
    /// ResetRules over a given rule table
    pub fn with_defaults(defaults: RuleTable) -> Self {
        let mut formula = eq_formulas::Rules::default();
        for &(name, _, value) in defaults {
            formula.set(name, value.trim_end_matches('f'));
        }
        Rules {
            formula,
            formulas: FormulaHandle::default(),
            values: defaults
                .iter()
                .map(|&(n, k, d)| {
                    (
                        n,
                        parse(
                            k,
                            if k == Kind::Real {
                                d.trim_end_matches('f')
                            } else {
                                d
                            },
                        ),
                    )
                })
                .collect(),
            active_ruleset: 0,
            active_name: String::new(),
            defaults,
        }
    }

    /// The rules the formulas read.
    pub fn formula_rules(&self) -> &eq_formulas::Rules {
        &self.formula
    }

    /// The formulas the zone computes stats, experience, combat and spell numbers with.
    pub fn f(&self) -> &eq_formulas::DynFormulas {
        &*self.formulas.0
    }

    /// SetRule: false for an empty name/value or an unknown rule.
    pub fn set(&mut self, name: &str, value: &str) -> bool {
        if name.is_empty() || value.is_empty() {
            return false;
        }
        let Some(&(n, k, _)) = self.defaults.iter().find(|(n, _, _)| *n == name) else {
            return false;
        };
        self.values.insert(n, parse(k, value));
        self.formula.set(n, value);
        true
    }

    fn get(&self, name: &str) -> &Val {
        self.values
            .get(name)
            .unwrap_or_else(|| panic!("rule {name} is not in ruletypes.h"))
    }

    /// RuleI. Panics on a name that is not in ruletypes.h: that is a typo in this crate, never input.
    pub fn i(&self, name: &str) -> i32 {
        match self.get(name) {
            Val::Int(v) => *v,
            other => panic!("rule {name} is {other:?}, not an int"),
        }
    }

    /// Every rule as text (`RuleManager::GetRule`), for the quest scripts' `eq.get_rule`.
    pub fn texts(&self) -> HashMap<String, String> {
        self.values
            .iter()
            .map(|(k, v)| {
                let t = match v {
                    Val::Int(i) => i.to_string(),
                    Val::Real(r) => r.to_string(),
                    Val::Bool(b) => if *b { "true" } else { "false" }.to_string(),
                    Val::Str(s) => s.clone(),
                };
                ((*k).to_string(), t)
            })
            .collect()
    }

    /// GetRule: the value as text, None for an unknown rule.
    pub fn text(&self, name: &str) -> Option<String> {
        Some(match self.values.get(name)? {
            Val::Int(i) => i.to_string(),
            Val::Real(r) => r.to_string(),
            Val::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            Val::Str(s) => s.clone(),
        })
    }

    /// The value as `_SaveRule` writes it to rule_values (a real with 13 decimals).
    pub fn saved_text(&self, name: &str) -> Option<String> {
        match self.values.get(name)? {
            Val::Real(r) => Some(format!("{r:.13}")),
            _ => self.text(name),
        }
    }

    /// ListCategories: the categories in ruletypes.h order.
    pub fn categories(&self) -> Vec<&'static str> {
        let mut l: Vec<&'static str> = vec![];
        for &(n, _, _) in self.defaults {
            let c = n.split(':').next().unwrap_or(n);
            if l.last() != Some(&c) && !l.contains(&c) {
                l.push(c);
            }
        }
        l
    }

    /// ListRules: the rules of a category ("" for all) in the order of `s_RuleInfo` (ints, reals,
    /// bools, strings). None when no category's name is part of `category`.
    pub fn list(&self, category: &str) -> Option<Vec<&'static str>> {
        let cat = if category.is_empty() {
            None
        } else {
            Some(
                self.categories()
                    .into_iter()
                    .find(|c| category.contains(c))?,
            )
        };
        let mut l = vec![];
        for kind in [Kind::Int, Kind::Real, Kind::Bool, Kind::Str] {
            for &(n, k, _) in self.defaults {
                if k == kind && cat.is_none_or(|c| n.split(':').next() == Some(c)) {
                    l.push(n);
                }
            }
        }
        Some(l)
    }

    /// SetRule with `reload`: the expansion rules do not change while the server runs.
    pub fn set_running(&mut self, name: &str, value: &str) -> bool {
        if name.eq_ignore_ascii_case("World:UseClientBasedExpansionSettings")
            || name.eq_ignore_ascii_case("World:ExpansionSettings")
        {
            return false;
        }
        self.set(name, value)
    }

    /// ResetRules(reload = true): every rule back to its default but the expansion rules; the active
    /// rule set and the formulas stay.
    pub fn reset_running(&mut self) {
        const KEEP: [&str; 2] = [
            "World:UseClientBasedExpansionSettings",
            "World:ExpansionSettings",
        ];
        for &(n, k, d) in self.defaults {
            if KEEP.contains(&n) {
                continue;
            }
            let d = if k == Kind::Real {
                d.trim_end_matches('f')
            } else {
                d
            };
            self.values.insert(n, parse(k, d));
            self.formula.set(n, d);
        }
    }

    pub fn r(&self, name: &str) -> f32 {
        match self.get(name) {
            Val::Real(v) => *v,
            other => panic!("rule {name} is {other:?}, not a real"),
        }
    }

    pub fn b(&self, name: &str) -> bool {
        match self.get(name) {
            Val::Bool(v) => *v,
            other => panic!("rule {name} is {other:?}, not a bool"),
        }
    }

    pub fn s(&self, name: &str) -> &str {
        match self.get(name) {
            Val::Str(v) => v,
            other => panic!("rule {name} is {other:?}, not a string"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_from_ruletypes_h_and_set_rule() {
        let mut r = Rules::default();
        // ruletypes.h: RULE_BOOL(Network, CompressZoneStream, true, ...), RULE_INT(Zone, AutoShutdownDelay, 60000, ...)
        assert!(r.b("Network:CompressZoneStream"));
        assert_eq!(r.i("Zone:AutoShutdownDelay"), 60000);
        assert_eq!(r.i("Zone:UpdateWhoTimer"), 120);
        assert!(r.set("Zone:AutoShutdownDelay", "42"));
        assert_eq!(r.i("Zone:AutoShutdownDelay"), 42);
        assert!(r.set("Network:CompressZoneStream", "false"));
        assert!(!r.b("Network:CompressZoneStream"));
        assert!(r.set("Network:ResendDelayFactor", "1.5000000000000"));
        assert_eq!(r.r("Network:ResendDelayFactor"), 1.5);
        assert!(!r.set("Nope:Nothing", "1"));
        assert!(!r.set("Zone:AutoShutdownDelay", ""));
    }

    #[test]
    fn the_lists_and_the_reset_of_the_rules_command() {
        let mut r = Rules::default();
        let cats = r.categories();
        assert_eq!(cats.len(), 46);
        assert_eq!(cats[0], "Character");
        // the rules of a category: ints first, then reals, bools and strings
        let l = r.list("Character").unwrap();
        assert_eq!(l[0], "Character:MaxLevel");
        assert!(l.iter().all(|n| n.starts_with("Character:")));
        let first_real = l.iter().position(|n| *n == "Character:DragCorpseDistance");
        let a_bool = l.iter().position(|n| *n == "Character:DeathKeepLevel");
        assert!(first_real < a_bool);
        assert_eq!(r.list("").unwrap().len(), DEFAULTS.len());
        assert!(r.list("NoSuchCategory").is_none());
        // GetRule and the text _SaveRule stores
        assert_eq!(r.text("Character:MaxLevel").as_deref(), Some("65"));
        assert_eq!(r.text("Character:ExpMultiplier").as_deref(), Some("0.5"));
        assert_eq!(
            r.saved_text("Character:ExpMultiplier").as_deref(),
            Some("0.5000000000000")
        );
        assert_eq!(r.text("Character:LeaveCorpses").as_deref(), Some("true"));
        assert_eq!(r.text("Nope:Nothing"), None);
        // a running server keeps its expansion rules
        assert!(!r.set_running("World:ExpansionSettings", "1"));
        assert!(r.set("World:ExpansionSettings", "7"));
        assert!(r.set_running("Character:MaxLevel", "70"));
        r.reset_running();
        assert_eq!(r.i("Character:MaxLevel"), 65);
        assert_eq!(r.i("World:ExpansionSettings"), 7);
    }
}
