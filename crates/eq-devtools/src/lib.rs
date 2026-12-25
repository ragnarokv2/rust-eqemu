//! The developer tools of EQEmu's `utils/` folder, rewritten in Rust (plan section 2, S5). One program,
//! `eq-devtools`, with one sub command per upstream tool; `eq-devtools` without arguments lists them.
// a transport or an operator's tool: real time (docs/adr/0005-test-clock.md)
#![allow(clippy::disallowed_methods)]

pub mod client_files;
pub mod combat;
pub mod content_audit;
pub mod crashes;
pub mod floor;
pub mod oplist;
pub mod showeq;
pub mod spells;
pub mod xmltojson;
