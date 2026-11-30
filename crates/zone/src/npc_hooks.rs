//! Hooks for server forks. The port follows vanilla EQEmu; a fork that spawns NPCs differently
//! (see "Hooks for forks" in PORTING_STATUS.md) replaces these with its own `NpcHooks` through
//! `Server::npc_hooks`. Every default is the vanilla behavior.

use std::future::Future;
use std::pin::Pin;

use eq_db_repos::tables::spawn2::Spawn2 as Spawn2Row;

use crate::Server;
use crate::rules::Rules;

pub type HookFuture<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

pub trait NpcHooks: Send + Sync {
    /// The instance version the zone's spawn data is read with (spawn2, spawn groups, the bulk
    /// npc_types load). Vanilla: the zone's instance version.
    fn content_version(&self, _rules: &Rules, version: u16) -> u16 {
        version
    }

    /// Each spawn2 row PopulateZoneSpawnList loads, before its spawn point is built; `version`
    /// is the zone's instance version, `enabled` the spawn2_disabled result. Vanilla: unchanged.
    fn spawn2_row(&self, _rules: &Rules, _version: u16, _row: &mut Spawn2Row, _enabled: &mut bool) {
    }

    /// After PopulateZoneSpawnList's normal spawn point load. Vanilla: nothing.
    fn after_populate<'a>(&'a self, _s: &'a mut Server) -> HookFuture<'a> {
        Box::pin(async {})
    }
}

/// Upstream EQEmu.
pub struct Vanilla;

impl NpcHooks for Vanilla {}
