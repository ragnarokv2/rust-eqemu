//! Scenarios for the zone client opcodes and `eq.*` functions that no other scenario names. One test binary
//! of its own; each module says what it checks. Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
mod common;
#[path = "ops_eq/lua_bots_off.rs"]
mod lua_bots_off;
#[path = "ops_eq/zone_opcodes.rs"]
mod zone_opcodes;
