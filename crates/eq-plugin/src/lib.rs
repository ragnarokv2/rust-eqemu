//! The plugin interface of the server (docs/plugins.md).
//!
//! A plugin is a Rust crate linked into the server binary at build time (no dynamic loading). It
//! implements [`Plugin`] and hands over the hook objects it implements; a [`PluginSet`] puts several
//! plugins together (in the order they are added; the rule of each hook is in docs/plugins.md and in the
//! `chain` modules) and builds the `Hooks` of `rust-zone`, `rust-world` or `rust-server`.
//!
//! With no plugin the built hooks are `Hooks::vanilla()`: upstream EQEmu 1d9cb5c. With one plugin its
//! hook objects are used as they are.
//!
//! The raw `Hooks` structs of the crates keep working; this crate only builds them.

mod chain_items;
mod chain_npc;
mod chain_world;
mod chain_zone;

use std::sync::Arc;

pub mod zone {
    //! Hooks of a zone: client packets, character load, experience, loot, AA, trades. Every default
    //! method is the upstream behaviour.
    pub use eq_rof2::EmuOp;
    pub use rust_zone::hooks::{Fut, KillExpMods, Vanilla, ZoneHooks};
    pub use rust_zone::{Server, structs, transfer_check::Transfer};
}
pub mod npc {
    //! Hooks of NPC spawning and loot.
    pub use rust_zone::npc_hooks::{ExtraSpellList, HookFuture, NpcHooks, Vanilla};
}
pub mod world {
    //! Hooks of world: character select and creation, per-IP limits, zone messages.
    pub use rust_world::World;
    pub use rust_world::hooks::{FreshLoginGroup, Fut, Vanilla, WorldHooks};
}
pub mod items {
    //! Hooks of item loading and the equip checks.
    pub use rust_zone::item_data::ItemHooks;
}
pub mod formulas {
    //! The formulas of stats, experience, combat and spells. One plugin at most provides them.
    pub use eq_formulas::{DynFormulas, Formulas, Vanilla, vanilla_formulas};
}
pub mod lua {
    //! Extra Lua for the quest engine (`ZoneHooks::lua_extension`).
    pub use eq_quest_lua::LuaExtension;
}

/// The version of this interface: `major.minor`. A change to a hook trait that breaks a plugin (a method
/// removed, a signature or a vanilla default changed) raises `major`; a new method with a vanilla default
/// raises `minor`. `crates/eq-plugin/api.txt` lists the hooks of this version and a test keeps it in step
/// with the source.
pub const API_VERSION: ApiVersion = ApiVersion {
    major: 1,
    minor: 88,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApiVersion {
    pub major: u32,
    pub minor: u32,
}

impl ApiVersion {
    /// Whether a plugin written against `self` builds against `have`: the same major, and `have` is not older.
    pub const fn works_with(self, have: ApiVersion) -> bool {
        self.major == have.major && self.minor <= have.minor
    }
}

impl std::fmt::Display for ApiVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// The kind of a rule a plugin adds (the zone and world each have a `Kind` of their own).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleKind {
    Int,
    Real,
    Bool,
    Str,
}

/// A rule a plugin adds to the rule tables of zone and world: `"Category:Name"`, its kind and its default
/// as text (as `ruletypes.h` gives it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuleDef {
    pub name: &'static str,
    pub kind: RuleKind,
    pub default: &'static str,
}

/// A plugin. Every accessor has an empty default; a plugin answers the layers it takes part in.
///
/// `REQUIRES` is the interface version the plugin was written against; [`PluginSet::add`] refuses (at
/// compile time) a plugin that needs another major or a newer minor than [`API_VERSION`].
pub trait Plugin: 'static {
    const NAME: &'static str;
    /// The plugin's own version, for the log.
    const VERSION: &'static str;
    const REQUIRES: ApiVersion;

    fn zone(&self) -> Option<Arc<dyn zone::ZoneHooks>> {
        None
    }
    fn npc(&self) -> Option<Arc<dyn npc::NpcHooks>> {
        None
    }
    fn world(&self) -> Option<Arc<dyn world::WorldHooks>> {
        None
    }
    fn items(&self) -> Option<Arc<dyn items::ItemHooks>> {
        None
    }
    /// Replaces the formulas; only one plugin may.
    fn formulas(&self) -> Option<Arc<formulas::DynFormulas>> {
        None
    }
    /// Rules added to the tables of zone and world; a name that is already there is an error.
    fn rules(&self) -> &'static [RuleDef] {
        &[]
    }
}

/// What a plugin registered: its name, version, and the layers it answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginInfo {
    pub name: &'static str,
    pub version: &'static str,
    pub requires: ApiVersion,
    /// of `zone`, `npc`, `world`, `items`, `formulas`, `rules`
    pub layers: Vec<&'static str>,
}

impl std::fmt::Display for PluginInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {} (interface {}): {}",
            self.name,
            self.version,
            self.requires,
            self.layers.join(", ")
        )
    }
}

/// Plugins that cannot be put together.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    DuplicatePlugin(&'static str),
    /// two plugins provide the formulas
    FormulasTwice(&'static str, &'static str),
    /// a rule name that is in the vanilla table or that two plugins add
    RuleTwice(&'static str, &'static str),
    /// an extra skill id that is a stock skill or that two plugins add
    SkillTwice(u8),
    /// the item hooks of the process are already set (the first registration wins)
    ItemHooksTaken,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::DuplicatePlugin(n) => write!(f, "plugin {n} added twice"),
            Error::FormulasTwice(a, b) => {
                write!(f, "plugins {a} and {b} both provide the formulas")
            }
            Error::RuleTwice(r, p) => write!(f, "plugin {p} adds rule {r}, which already exists"),
            Error::SkillTwice(id) => write!(f, "extra skill id {id} is given twice"),
            Error::ItemHooksTaken => write!(f, "the item hooks are already registered"),
        }
    }
}

impl std::error::Error for Error {}

struct Entry {
    info: PluginInfo,
    zone: Option<Arc<dyn zone::ZoneHooks>>,
    npc: Option<Arc<dyn npc::NpcHooks>>,
    world: Option<Arc<dyn world::WorldHooks>>,
    items: Option<Arc<dyn items::ItemHooks>>,
    formulas: Option<Arc<formulas::DynFormulas>>,
    rules: &'static [RuleDef],
}

/// Plugins in the order they were added.
#[derive(Default)]
pub struct PluginSet {
    entries: Vec<Entry>,
    /// the first problem of `add`, reported by the builders
    error: Option<Error>,
}

impl PluginSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a plugin after the ones already there. A plugin written for another interface version does
    /// not compile:
    ///
    /// ```compile_fail
    /// use eq_plugin::{ApiVersion, Plugin, PluginSet};
    /// struct Old;
    /// impl Plugin for Old {
    ///     const NAME: &'static str = "old";
    ///     const VERSION: &'static str = "0";
    ///     const REQUIRES: ApiVersion = ApiVersion { major: 0, minor: 9 };
    /// }
    /// let _ = PluginSet::new().add(Old);
    /// ```
    ///
    /// The same plugin with `REQUIRES` of the current version builds:
    ///
    /// ```
    /// use eq_plugin::{API_VERSION, Plugin, PluginSet};
    /// struct Now;
    /// impl Plugin for Now {
    ///     const NAME: &'static str = "now";
    ///     const VERSION: &'static str = "0";
    ///     const REQUIRES: eq_plugin::ApiVersion = API_VERSION;
    /// }
    /// let set = PluginSet::new().add(Now);
    /// assert!(set.plugins()[0].layers.is_empty());
    /// ```
    #[allow(clippy::should_implement_trait)]
    pub fn add<P: Plugin>(mut self, p: P) -> Self {
        const {
            assert!(
                P::REQUIRES.works_with(API_VERSION),
                "the plugin needs another eq-plugin API version (see API_VERSION)"
            )
        };
        if self.entries.iter().any(|e| e.info.name == P::NAME) {
            self.error.get_or_insert(Error::DuplicatePlugin(P::NAME));
        }
        let e = Entry {
            zone: p.zone(),
            npc: p.npc(),
            world: p.world(),
            items: p.items(),
            formulas: p.formulas(),
            rules: p.rules(),
            info: PluginInfo {
                name: P::NAME,
                version: P::VERSION,
                requires: P::REQUIRES,
                layers: vec![],
            },
        };
        let mut info = e.info.clone();
        for (on, name) in [
            (e.zone.is_some(), "zone"),
            (e.npc.is_some(), "npc"),
            (e.world.is_some(), "world"),
            (e.items.is_some(), "items"),
            (e.formulas.is_some(), "formulas"),
            (!e.rules.is_empty(), "rules"),
        ] {
            if on {
                info.layers.push(name);
            }
        }
        self.entries.push(Entry { info, ..e });
        self
    }

    /// What was registered, in order.
    pub fn plugins(&self) -> Vec<PluginInfo> {
        self.entries.iter().map(|e| e.info.clone()).collect()
    }

    fn check(&self) -> Result<(), Error> {
        match &self.error {
            Some(Error::DuplicatePlugin(n)) => Err(Error::DuplicatePlugin(n)),
            _ => Ok(()),
        }
    }

    fn formulas(&self) -> Result<Arc<formulas::DynFormulas>, Error> {
        let mut with = self.entries.iter().filter(|e| e.formulas.is_some());
        let first = with.next();
        if let (Some(a), Some(b)) = (first, with.next()) {
            return Err(Error::FormulasTwice(a.info.name, b.info.name));
        }
        Ok(first
            .and_then(|e| e.formulas.clone())
            .unwrap_or_else(formulas::vanilla_formulas))
    }

    /// The rules the plugins add: (name, kind, default), the plugin that adds it. The names are checked against
    /// `vanilla` (the names of the table the plugins extend) and against each other.
    fn extra_rules(
        &self,
        vanilla: impl Fn(&str) -> bool,
    ) -> Result<Vec<(RuleDef, &'static str)>, Error> {
        let mut out: Vec<(RuleDef, &'static str)> = vec![];
        for e in &self.entries {
            for r in e.rules {
                if vanilla(r.name) || out.iter().any(|(o, _)| o.name == r.name) {
                    return Err(Error::RuleTwice(r.name, e.info.name));
                }
                out.push((*r, e.info.name));
            }
        }
        Ok(out)
    }

    /// The hooks of one zone process (`rust_zone::run`).
    pub fn zone_hooks(&self) -> Result<rust_zone::Hooks, Error> {
        self.check()?;
        use rust_zone::rules::Kind;
        let mut h = rust_zone::Hooks::vanilla();
        let extra = self.extra_rules(|n| h.rules.iter().any(|r| r.0 == n))?;
        if !extra.is_empty() {
            let mut t = h.rules.to_vec();
            t.extend(extra.iter().map(|(r, _)| {
                let k = match r.kind {
                    RuleKind::Int => Kind::Int,
                    RuleKind::Real => Kind::Real,
                    RuleKind::Bool => Kind::Bool,
                    RuleKind::Str => Kind::Str,
                };
                (r.name, k, r.default)
            }));
            h.rules = Box::leak(t.into_boxed_slice()); // once, at startup
        }
        h.formulas = self.formulas()?;
        h.zone = chain_zone::build(self.entries.iter().filter_map(|e| e.zone.clone()).collect())?;
        h.npc = chain_npc::build(self.entries.iter().filter_map(|e| e.npc.clone()).collect());
        Ok(h)
    }

    /// The hooks of the world process (`rust_world::run`).
    pub fn world_hooks(&self) -> Result<rust_world::Hooks, Error> {
        self.check()?;
        use rust_world::rules::Kind;
        let mut h = rust_world::Hooks::vanilla();
        let extra = self.extra_rules(|n| h.rules.iter().any(|r| r.0 == n))?;
        if !extra.is_empty() {
            let mut t = h.rules.to_vec();
            t.extend(extra.iter().map(|(r, _)| {
                let k = match r.kind {
                    RuleKind::Int => Kind::Int,
                    RuleKind::Real => Kind::Real,
                    RuleKind::Bool => Kind::Bool,
                    RuleKind::Str => Kind::Str,
                };
                (r.name, k, r.default)
            }));
            h.rules = Box::leak(t.into_boxed_slice());
        }
        h.world = chain_world::build(
            self.entries
                .iter()
                .filter_map(|e| e.world.clone())
                .collect(),
        );
        Ok(h)
    }

    /// The hooks of the single process server (`rust_server::run`).
    pub fn server_hooks(&self) -> Result<rust_server::Hooks, Error> {
        Ok(rust_server::Hooks {
            world: self.world_hooks()?,
            zone: self.zone_hooks()?,
        })
    }

    /// Registers the item hooks of the plugins in the process (they are global: call once, before any
    /// item is loaded; `run_server` does). Nothing happens when no plugin has item hooks.
    pub fn install_items(&self) -> Result<(), Error> {
        self.check()?;
        let all: Vec<_> = self
            .entries
            .iter()
            .filter_map(|e| e.items.clone())
            .collect();
        if all.is_empty() {
            return Ok(());
        }
        let hooks = chain_items::build(all);
        if rust_zone::item_data::register_hooks(Box::new(hooks)) {
            Ok(())
        } else {
            Err(Error::ItemHooksTaken)
        }
    }

    /// `rust-server` with these plugins: installs the item hooks, logs the plugins, runs world and the
    /// zones. `dir` holds eqemu_config.json. Returns the process exit code.
    pub fn run_server(&self, dir: &std::path::Path) -> i32 {
        let built = self.install_items().and_then(|()| self.server_hooks());
        match built {
            Ok(h) => {
                for p in self.plugins() {
                    eq_log::info!("[plugin] {p}");
                }
                rust_server::run(dir, h)
            }
            Err(e) => {
                eq_log::error!("[plugin] {e}");
                1
            }
        }
    }
}

/// The first of `answers` that is not `stock`, or `stock`: how hooks with a vanilla answer compose.
pub(crate) fn first_not<T: PartialEq>(stock: T, answers: impl Iterator<Item = T>) -> T {
    for a in answers {
        if a != stock {
            return a;
        }
    }
    stock
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        let v = |major, minor| ApiVersion { major, minor };
        assert!(v(1, 0).works_with(v(1, 0)));
        assert!(v(1, 0).works_with(v(1, 3)));
        assert!(!v(1, 3).works_with(v(1, 0)));
        assert!(!v(2, 0).works_with(v(1, 0)));
        assert!(!v(1, 0).works_with(v(2, 0)));
    }

    #[test]
    fn first_not_is_first_difference() {
        assert_eq!(first_not(5, [5, 7, 9].into_iter()), 7);
        assert_eq!(first_not(5, [5, 5].into_iter()), 5);
        assert!(!first_not(true, [true, false].into_iter()));
    }
}
