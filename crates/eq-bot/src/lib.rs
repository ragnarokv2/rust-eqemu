//! eq-bot: a headless RoF2 client for testing EQEmu servers (the Rust ports here, and the C++
//! servers for differential tests). See README.md.
//!
//! - [`net`]: the client side of the EQ stream (eq-stream's `Connection` plus a socket task)
//! - [`login`]: loginserver login, server list, play request
//! - [`wire`]: readers for the RoF2 packets servers send
//! - [`model`]: the client-side world model and the events it produces
//! - [`bot`]: `Bot`, the async API
//! - [`scenario`]: the scenario list `eq-bot-run` runs

pub mod bot;
pub mod diff;
pub mod login;
pub mod model;
pub mod net;
pub mod scenario;
pub mod soak;
pub mod wire;

pub use bot::{Bot, BotError, CharSpec, Config, Events};
pub use model::{Event, Model};
pub use soak::{
    AfterCreate, MemSample, MultiBotRunner, ServerLogCollector, SoakConfig, SoakReport, StepKind,
    StepLatency, TimingRow, ZoneTiming,
};
