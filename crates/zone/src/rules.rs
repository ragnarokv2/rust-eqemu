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

/// The FxHash mix, eight bytes at a time, for the rule map: its keys are short names the zone reads
/// thousands of times a tick, and hashing the name is most of a rule read.
#[derive(Default)]
struct RuleHash(u64);

impl RuleHash {
    fn mix(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl std::hash::Hasher for RuleHash {
    fn finish(&self) -> u64 {
        // the map picks a bucket from the low bits, which a multiply mixes least
        self.0.rotate_left(26)
    }
    fn write(&mut self, bytes: &[u8]) {
        let (words, tail) = bytes.as_chunks::<8>();
        for w in words {
            self.mix(u64::from_le_bytes(*w));
        }
        self.mix(tail.iter().fold(0, |t, &b| t << 8 | u64::from(b)));
    }
}

#[derive(Clone, Debug)]
pub struct Rules {
    // shared: a clone (the zone clones the rules around every awaited database call) copies a pointer;
    // `set` copies the map first when another clone still holds it
    values: std::sync::Arc<HashMap<&'static str, Val, std::hash::BuildHasherDefault<RuleHash>>>,
    pub(crate) formula: std::sync::Arc<eq_formulas::Rules>,
    /// the formula implementation (`Hooks::formulas`)
    pub formulas: FormulaHandle,
    pub active_ruleset: i32,
    pub active_name: String,
    /// the rule table: ruletypes.h order, name, kind, default text (a fork passes its own, U1)
    defaults: RuleTable,
    /// the `Mod:` rows: the settings of Lua scripts (ADR 0006), kept as text
    mods: std::sync::Arc<std::collections::BTreeMap<String, String>>,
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
            formula: std::sync::Arc::new(formula),
            formulas: FormulaHandle::default(),
            values: std::sync::Arc::new(
                defaults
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
            ),
            active_ruleset: 0,
            // RuleManager's constructor: m_activeName("default")
            active_name: "default".into(),
            defaults,
            mods: Default::default(),
        }
    }

    /// ResetRules: every rule back to its default, the active rule set stays
    pub fn reset(&mut self) {
        let fresh = Rules::with_defaults(self.defaults);
        self.values = fresh.values;
        self.mods = fresh.mods;
        // the Lua mods' bridge is not a rule: it stays
        let mods = std::mem::take(&mut std::sync::Arc::make_mut(&mut self.formula).mods);
        self.formula = fresh.formula;
        std::sync::Arc::make_mut(&mut self.formula).mods = mods;
    }

    /// The rules the formulas read.
    pub fn formula_rules(&self) -> &eq_formulas::Rules {
        &self.formula
    }

    /// The formulas the zone computes stats, experience, combat and spell numbers with.
    pub fn f(&self) -> &eq_formulas::DynFormulas {
        &*self.formulas.0
    }

    /// The `Mod:` values that are set (`rule_values`, `#rules set`).
    pub fn mod_values(&self) -> &std::collections::BTreeMap<String, String> {
        &self.mods
    }

    /// SetRule: false for an empty name/value or an unknown rule. A `Mod:` name is a script's setting:
    /// its value is kept as it is, and read by the type the script declared.
    pub fn set(&mut self, name: &str, value: &str) -> bool {
        if name.is_empty() || value.is_empty() {
            return false;
        }
        if name.starts_with("Mod:") {
            std::sync::Arc::make_mut(&mut self.mods).insert(name.into(), value.into());
            return true;
        }
        let Some(&(n, k, _)) = self.defaults.iter().find(|(n, _, _)| *n == name) else {
            return false;
        };
        std::sync::Arc::make_mut(&mut self.values).insert(n, parse(k, value));
        std::sync::Arc::make_mut(&mut self.formula).set(n, value);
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
            .chain(self.mods.iter().map(|(k, v)| (k.clone(), v.clone())))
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

    /// `cargo test --release -p rust-zone --lib -- --ignored --nocapture rules_clone_cost`
    #[test]
    #[ignore = "timing"]
    fn rules_clone_cost() {
        let r = Rules::default();
        let n = 20_000;
        let t = std::time::Instant::now();
        let mut k = 0;
        for _ in 0..n {
            k += std::hint::black_box(r.clone()).active_ruleset;
        }
        println!(
            "Rules::clone: {:.1} us each ({k})",
            t.elapsed().as_secs_f64() * 1e6 / f64::from(n)
        );
    }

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
