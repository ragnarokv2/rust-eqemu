//! The hook traits are the plugin interface, so a change to one is a change of `API_VERSION`.
//! This reads the trait sources and keeps `api.txt` (every hook with its signature), the chains
//! (which must forward every hook, or a plugin's override would be dropped) and docs/plugins.md
//! (which must name every hook) in step with them.
//!
//! After a deliberate change: raise `API_VERSION` (minor for a new hook with a vanilla default, major
//! for a removed or changed one), forward the hook in the chain, describe it in docs/plugins.md, and
//! rewrite api.txt with `EQ_PLUGIN_BLESS=1 cargo test -p eq-plugin --test api`.

use std::collections::BTreeSet;
use std::path::PathBuf;

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    let p = crate_dir().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The methods of `pub trait <name>` (`header` is the start of its first line) or of
/// `impl <header> {`: (name, signature without its body), the lines of the block that start with a
/// four space indented `fn`.
fn methods(src: &str, header: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut lines = src.lines();
    lines
        .by_ref()
        .find(|l| l.starts_with(header))
        .unwrap_or_else(|| panic!("no `{header}`"));
    let mut sig: Option<String> = None;
    for l in lines {
        if l == "}" {
            break;
        }
        if sig.is_none() && l.starts_with("    fn ") {
            sig = Some(String::new());
        }
        if let Some(s) = &mut sig {
            s.push_str(l.trim());
            s.push(' ');
            if let Some(end) = s.find(['{', ';']) {
                let full = s[..end].split_whitespace().collect::<Vec<_>>().join(" ");
                let name = full[3..].split(['(', '<']).next().unwrap().to_string();
                out.push((name, full));
                sig = None;
            }
        }
    }
    assert!(!out.is_empty(), "`{header}` has no methods");
    out
}

/// (trait, source of the trait, its header, (chain file, the chain's impl header))
type Hook = (
    &'static str,
    &'static str,
    &'static str,
    (&'static str, &'static str),
);
const HOOKS: &[Hook] = &[
    (
        "ZoneHooks",
        "../zone/src/hooks.rs",
        "pub trait ZoneHooks",
        ("src/chain_zone.rs", "impl ZoneHooks for Chain"),
    ),
    (
        "NpcHooks",
        "../zone/src/npc_hooks.rs",
        "pub trait NpcHooks",
        ("src/chain_npc.rs", "impl NpcHooks for Chain"),
    ),
    (
        "WorldHooks",
        "../world/src/hooks.rs",
        "pub trait WorldHooks",
        ("src/chain_world.rs", "impl WorldHooks for Chain"),
    ),
    (
        "ItemHooks",
        "../zone/src/item_data.rs",
        "pub trait ItemHooks",
        ("src/chain_items.rs", "impl ItemHooks for Chain"),
    ),
];
/// the formulas: one plugin provides them, so nothing forwards them; additions are free, a removed or
/// changed signature is not
const FORMULAS: (&str, &str, &str) = (
    "Formulas",
    "../eq-formulas/src/formulas.rs",
    "pub trait Formulas",
);

fn lines_of(t: &str, src: &str, header: &str) -> Vec<String> {
    methods(&read(src), header)
        .into_iter()
        .map(|(n, s)| format!("{t}\t{n}\t{s}"))
        .collect()
}

#[test]
fn api_txt_is_the_hook_traits() {
    let mut hooks: Vec<String> = vec![];
    for (t, src, header, _) in HOOKS {
        hooks.extend(lines_of(t, src, header));
    }
    let formulas = lines_of(FORMULAS.0, FORMULAS.1, FORMULAS.2);
    let version = eq_plugin::API_VERSION.to_string();

    if std::env::var_os("EQ_PLUGIN_BLESS").is_some() {
        let mut s = format!(
            "# The hooks of eq-plugin API {version}: trait, method, signature. Written by `EQ_PLUGIN_BLESS=1 cargo test -p eq-plugin --test api`; do not edit.\nversion\t{version}\n"
        );
        for l in hooks.iter().chain(&formulas) {
            s.push_str(l);
            s.push('\n');
        }
        std::fs::write(crate_dir().join("api.txt"), s).unwrap();
        return;
    }

    let golden = read("api.txt");
    let want: BTreeSet<&str> = golden.lines().filter(|l| !l.starts_with('#')).collect();
    assert!(
        want.contains(format!("version\t{version}").as_str()),
        "api.txt is for another API_VERSION than {version}: raise it with the change (see the top of this file)"
    );
    let is_formulas = |l: &str| l.starts_with("Formulas\t");
    let have_hooks: BTreeSet<&str> = hooks.iter().map(String::as_str).collect();
    let want_hooks: BTreeSet<&str> = want
        .iter()
        .copied()
        .filter(|l| !is_formulas(l) && !l.starts_with("version\t"))
        .collect();
    assert_eq!(
        have_hooks.difference(&want_hooks).collect::<Vec<_>>(),
        Vec::<&&str>::new(),
        "hooks added or changed without api.txt and API_VERSION (see the top of this file)"
    );
    assert_eq!(
        want_hooks.difference(&have_hooks).collect::<Vec<_>>(),
        Vec::<&&str>::new(),
        "hooks removed or changed without api.txt and API_VERSION (a major change)"
    );
    let have_formulas: BTreeSet<&str> = formulas.iter().map(String::as_str).collect();
    let gone: Vec<_> = want
        .iter()
        .filter(|l| is_formulas(l) && !have_formulas.contains(*l))
        .collect();
    assert!(
        gone.is_empty(),
        "formulas removed or changed (a major change of API_VERSION; then bless api.txt): {gone:#?}"
    );
}

#[test]
fn every_chain_forwards_every_hook() {
    for (t, src, header, chain) in HOOKS {
        let (file, impl_header) = chain;
        let names = |v: Vec<(String, String)>| v.into_iter().map(|m| m.0).collect::<BTreeSet<_>>();
        let want = names(methods(&read(src), header));
        let have = names(methods(&read(file), impl_header));
        assert_eq!(
            want, have,
            "{t}: the chain in {file} must forward exactly the methods of the trait"
        );
    }
}

#[test]
fn the_docs_name_every_hook() {
    let docs = std::fs::read_to_string(crate_dir().join("../../docs/plugins.md"))
        .expect("docs/plugins.md");
    for (t, src, header, _) in HOOKS {
        for (name, _) in methods(&read(src), header) {
            assert!(
                docs.contains(&format!("`{name}`")),
                "docs/plugins.md does not describe {t}::{name}"
            );
        }
    }
}
