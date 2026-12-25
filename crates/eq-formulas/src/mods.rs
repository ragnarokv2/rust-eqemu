//! The Lua mod hooks the formulas consult (`LuaParser::CheckHitChance`, `MeleeMitigation`, `GetEXPForLevel`, ...;
//! zone/lua_mod.cpp). The zone puts its bridge to the scripts in [`crate::Rules::mods`]; the default
//! methods of [`crate::Formulas`] ask it first and skip their own code when a mod says `IgnoreDefault`.

use std::sync::Arc;

use crate::Mob;
use crate::combat::DamageHitInfo;

/// What the mods made of one hook call.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModCall {
    pub ignore_default: bool,
    /// a number return value
    pub ret: Option<f64>,
    /// a boolean return value
    pub flag: Option<bool>,
}

/// The scripts' side: runs `hook` with the event table of `mobs` (`self`, `other`), `nums`, `flags` and the hit (the
/// `hit` table, read back into `hit`). None when no mod defines the hook.
pub trait ModHooks: Send + Sync {
    fn call(
        &self,
        hook: &'static str,
        mobs: &[(&'static str, &Mob)],
        nums: &[(&'static str, f64)],
        flags: &[(&'static str, bool)],
        hit: Option<&mut DamageHitInfo>,
    ) -> Option<ModCall>;

    /// Whether a mod defines `hook`: for a caller that would have to build the hook's mob first.
    fn has(&self, _hook: &'static str) -> bool {
        true
    }
}

/// The hooks of [`crate::Rules`] (none by default).
#[derive(Clone, Default)]
pub struct Mods(pub Option<Arc<dyn ModHooks>>);

impl std::fmt::Debug for Mods {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "Mods(on)"
        } else {
            "Mods(off)"
        })
    }
}

impl PartialEq for Mods {
    /// The rule values compare equal whatever bridge they carry.
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Mods {
    /// The hook's answer when a mod defines it and asks to skip the default code.
    pub fn ignore(
        &self,
        hook: &'static str,
        mobs: &[(&'static str, &Mob)],
        nums: &[(&'static str, f64)],
        hit: Option<&mut DamageHitInfo>,
    ) -> Option<ModCall> {
        self.ignore_with(hook, mobs, nums, &[], hit)
    }

    /// [`ModHooks::has`]; false without scripts.
    pub fn has(&self, hook: &'static str) -> bool {
        self.0.as_ref().is_some_and(|m| m.has(hook))
    }

    /// A hook of one mob and one number (ADR 0006): the mod's value in place of `stock`, or `stock`.
    pub fn number(&self, hook: &'static str, mob: &Mob, field: &'static str, stock: i64) -> i64 {
        self.ignore(hook, &[("self", mob)], &[(field, stock as f64)], None)
            .and_then(|c| c.ret)
            .map_or(stock, |v| v as i64)
    }

    /// [`Mods::ignore`] with boolean fields too.
    pub fn ignore_with(
        &self,
        hook: &'static str,
        mobs: &[(&'static str, &Mob)],
        nums: &[(&'static str, f64)],
        flags: &[(&'static str, bool)],
        hit: Option<&mut DamageHitInfo>,
    ) -> Option<ModCall> {
        self.0
            .as_ref()?
            .call(hook, mobs, nums, flags, hit)
            .filter(|c| c.ignore_default)
    }
}
