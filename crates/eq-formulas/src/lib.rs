//! EQEmu zone game formulas, ported from the C++ (NMS tree, `Release-NMS-Server` origin/main) as pure
//! functions over explicit inputs: a [`Mob`] snapshot of the getters the C++ calls, a [`Rules`] table
//! and an injected [`EqRandom`]. Results match the C++ exactly: `tests/oracle.rs` replays vectors that
//! `oracle/` produces by running the C++ functions themselves (see PORTING_STATUS.md).

pub mod combat;
pub mod exp;
pub mod faction;
pub(crate) mod input;
pub mod mob;
pub mod rng;
pub mod rules;
pub mod spells;
pub mod stats;

pub use input::Field;
pub use mob::{Mob, StatBonuses};
pub use rng::EqRandom;
pub use rules::Rules;
