//! Hooks for server forks. The port follows vanilla EQEmu; a fork that spawns NPCs differently
//! (see "Hooks for forks" in PORTING_STATUS.md) replaces these with its own `NpcHooks` through
//! `Server::npc_hooks`. Every default is the vanilla behavior.

use std::future::Future;
use std::pin::Pin;

use eq_db_repos::tables::spawn2::Spawn2 as Spawn2Row;

use crate::Server;
use crate::npc_types::NpcType;
use crate::random::ZoneRandom;
use crate::rules::Rules;

pub type HookFuture<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// More spells for an NPC (`NpcHooks::extra_spell_lists`): the entries of an `npc_spells` list, for the
/// NPC's level, are added to its own spell list (a spell it has already is skipped).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtraSpellList {
    pub list_id: u32,
    /// `Some((spell type mask, priority))`: only the entry of that type with the highest minimum level
    /// the NPC's level allows is added, with that priority; `None`: every entry for its level
    pub best_of_type: Option<(u32, i16)>,
}

pub trait NpcHooks: Send + Sync {
    /// The instance version the zone's content is read with: spawn data (spawn2, spawn groups, the bulk
    /// npc_types load), zone points, doors, ground spawns, zone objects, traps, merchant lists and NPC
    /// scaling. The `zone` row goes by `ZoneHooks::zone_version`; what belongs to the instance itself
    /// (saved state, tasks, quest script folders, GM edit commands) keeps the zone's instance version.
    /// Vanilla: the zone's instance version.
    fn content_version(&self, _rules: &Rules, version: u16) -> u16 {
        version
    }

    /// Each spawn2 row PopulateZoneSpawnList loads, before its spawn point is built; `version`
    /// is the zone's instance version, `enabled` the spawn2_disabled result. Vanilla: unchanged.
    fn spawn2_row(&self, _rules: &Rules, _version: u16, _row: &mut Spawn2Row, _enabled: &mut bool) {
    }

    /// Before any NPC spawns: at boot before the quest scripts load (a script may spawn as it loads), and at a
    /// repop before PopulateZoneSpawnList (the place for a fork to read what it needs from the database once
    /// per zone). Vanilla: nothing.
    fn before_populate<'a>(&'a self, _s: &'a mut Server) -> HookFuture<'a> {
        Box::pin(async {})
    }

    /// A spawn2 NPC is about to be created from `t`: `Some(type)` makes this one NPC from that type
    /// instead (a stat change for this spawn only; the cached type stays). Sync, no database.
    /// Vanilla: `None`.
    fn npc_type(&self, _rules: &Rules, _t: &NpcType) -> Option<NpcType> {
        None
    }

    /// An item an NPC is about to carry as a drop (AddLootDrop): `Some(id)` makes it that item instead,
    /// when that item exists (`exists` tells). `rng` is the zone's generator. Sync, no database.
    /// Vanilla: `None`.
    fn loot_item(
        &self,
        _rules: &Rules,
        _t: &NpcType,
        _item_id: u32,
        _rng: &mut dyn ZoneRandom,
        _exists: &dyn Fn(u32) -> bool,
    ) -> Option<u32> {
        None
    }

    /// The item ids `loot_item` may answer for `item_id`: they are loaded before the loot is rolled.
    /// Vanilla: none.
    fn loot_item_candidates(&self, _rules: &Rules, _item_id: u32) -> Vec<u32> {
        vec![]
    }

    /// Spell lists added to an NPC's own (see [`ExtraSpellList`]). Vanilla: none.
    fn extra_spell_lists(&self, _t: &NpcType) -> Vec<ExtraSpellList> {
        vec![]
    }

    /// After PopulateZoneSpawnList's normal spawn point load. Vanilla: nothing.
    fn after_populate<'a>(&'a self, _s: &'a mut Server) -> HookFuture<'a> {
        Box::pin(async {})
    }
}

/// Upstream EQEmu.
pub struct Vanilla;

impl NpcHooks for Vanilla {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vanilla_changes_nothing() {
        let t = NpcType::from_row(&Default::default(), false);
        let rules = crate::rules::Rules::default();
        assert!(Vanilla.npc_type(&rules, &t).is_none());
        assert!(Vanilla.extra_spell_lists(&t).is_empty());
    }
}
