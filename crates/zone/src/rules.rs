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

#[derive(Clone, Debug)]
pub struct Rules {
    values: HashMap<&'static str, Val>,
    pub active_ruleset: i32,
    pub active_name: String,
}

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
        Rules {
            values: DEFAULTS.iter().map(|&(n, k, d)| (n, parse(k, d))).collect(),
            active_ruleset: 0,
            active_name: String::new(),
        }
    }
}

impl Rules {
    /// SetRule: false for an empty name/value or an unknown rule.
    pub fn set(&mut self, name: &str, value: &str) -> bool {
        if name.is_empty() || value.is_empty() {
            return false;
        }
        let Some(&(n, k, _)) = DEFAULTS.iter().find(|(n, _, _)| *n == name) else {
            return false;
        };
        self.values.insert(n, parse(k, value));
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
        // ruletypes.h: RULE_BOOL(Network, CompressZoneStream, true, ...), RULE_INT(Zone, AutoShutdownDelay, 5000, ...)
        assert!(r.b("Network:CompressZoneStream"));
        assert_eq!(r.i("Zone:AutoShutdownDelay"), 5000);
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
