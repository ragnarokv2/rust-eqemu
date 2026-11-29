//! Every `rules.i/b/r/s("Category:Name")` in the source names a ruletypes.h rule of that type
//! (an unknown name panics at run time).

use rust_world::rule_defaults::DEFAULTS;
use rust_world::rules::Kind;

#[test]
fn every_rule_used_exists() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    let mut checked = 0;
    for f in std::fs::read_dir(dir).unwrap() {
        let text = std::fs::read_to_string(f.unwrap().path()).unwrap();
        for (kind, pat) in [
            (Kind::Int, ".i(\""),
            (Kind::Bool, ".b(\""),
            (Kind::Real, ".r(\""),
            (Kind::Str, ".s(\""),
        ] {
            for part in text.split(pat).skip(1) {
                let name = &part[..part.find('"').unwrap()];
                if !name.contains(':') {
                    continue;
                }
                let d = DEFAULTS.iter().find(|d| d.0 == name);
                assert!(d.is_some(), "unknown rule {name}");
                assert_eq!(d.unwrap().1, kind, "rule {name} has another type");
                checked += 1;
            }
        }
    }
    assert!(checked > 50, "{checked}");
}
