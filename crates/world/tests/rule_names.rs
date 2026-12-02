//! Every `rules.i/b/r/s("Category:Name")` in the source names a ruletypes.h rule of that type
//! (an unknown name panics at run time).

use rust_world::rule_defaults::DEFAULTS;
use rust_world::rules::Kind;

#[test]
fn every_rule_used_exists() {
    let dir = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
    let mut checked = 0;
    // every .rs file of src, subdirectories (the fuzz tests) included
    let mut files = vec![];
    let mut todo = vec![dir];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                files.push(p);
            }
        }
    }
    for f in files {
        let text = std::fs::read_to_string(f).unwrap();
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
