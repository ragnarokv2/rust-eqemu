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

    /// ResetRules: every rule back to its default, the active rule set stays
    pub fn reset(&mut self) {
        let fresh = Rules::with_defaults(self.defaults);
        self.values = fresh.values;
        self.formula = fresh.formula;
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
}
