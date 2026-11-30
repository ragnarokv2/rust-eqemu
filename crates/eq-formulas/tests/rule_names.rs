use eq_formulas::Rules;
use std::collections::BTreeSet;

const UPSTREAM_RULE_COUNT: usize = 1003;
const RULE_NAMES: &str = include_str!("vectors/rule_defaults.txt");

#[test]
fn rule_names_match_upstream() {
    let names: BTreeSet<_> = RULE_NAMES
        .lines()
        .map(|line| line.split_once('=').unwrap().0.to_owned())
        .collect();
    assert_eq!(RULE_NAMES.lines().count(), UPSTREAM_RULE_COUNT);
    assert_eq!(names.len(), UPSTREAM_RULE_COUNT);
    assert!(Rules::NAMES.iter().all(|name| names.contains(*name)));
    assert_eq!(
        Rules::NAMES.iter().collect::<BTreeSet<_>>().len(),
        Rules::NAMES.len()
    );

    if let Some(tree) = std::env::var_os("EQEMU_CPP_DIR") {
        let file = std::path::Path::new(&tree).join("common/ruletypes.h");
        let bytes = std::fs::read(&file).unwrap_or_else(|err| panic!("{}: {err}", file.display()));
        let header = String::from_utf8_lossy(&bytes);
        let upstream: BTreeSet<_> = header
            .lines()
            .filter_map(|line| {
                let (kind, args) = line.trim_start().split_once('(')?;
                match kind.trim_end() {
                    "RULE_BOOL" | "RULE_INT" | "RULE_REAL" | "RULE_STRING" => {
                        let mut args = args.split(',');
                        Some(format!("{}:{}", args.next()?.trim(), args.next()?.trim()))
                    }
                    _ => None,
                }
            })
            .collect();
        assert_eq!(names, upstream);
    }
}
