//! EQEmu zone game formulas from upstream 1d9cb5c. Vanilla implements Formulas
//! over explicit Mob and Rules snapshots and an injected EqRandom.
//! The C++ oracle records outcomes and RNG draws for the Rust replay.

pub mod combat;
pub mod exp;
pub mod faction;
mod formulas;
pub(crate) mod input;
pub mod mob;
pub mod mods;
pub mod rng;
pub mod rules;
pub mod spells;
pub mod stat_bonuses_lua;
pub mod stats;

pub use formulas::{DynFormulas, Formulas, Vanilla, vanilla_formulas};
pub use input::Field;
pub use mob::{Mob, StatBonuses};
pub use rng::EqRandom;
pub use rules::Rules;
