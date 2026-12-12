//! Several `NpcHooks` as one (rules as in `chain_zone`).

use std::sync::Arc;

use eq_db_repos::tables::spawn2::Spawn2 as Spawn2Row;
use rust_zone::Server;
use rust_zone::npc_hooks::{ExtraSpellList, HookFuture, NpcHooks, Vanilla};
use rust_zone::npc_types::NpcType;
use rust_zone::random::ZoneRandom;
use rust_zone::rules::Rules;

pub(crate) fn build(mut p: Vec<Arc<dyn NpcHooks>>) -> Arc<dyn NpcHooks> {
    match p.len() {
        0 => Arc::new(Vanilla),
        1 => p.remove(0),
        _ => Arc::new(Chain(p)),
    }
}

struct Chain(Vec<Arc<dyn NpcHooks>>);

impl NpcHooks for Chain {
    /// chain
    fn content_version(&self, rules: &Rules, version: u16) -> u16 {
        self.0
            .iter()
            .fold(version, |v, h| h.content_version(rules, v))
    }

    /// chain
    fn spawn2_row(&self, rules: &Rules, version: u16, row: &mut Spawn2Row, enabled: &mut bool) {
        for h in &self.0 {
            h.spawn2_row(rules, version, row, enabled);
        }
    }

    /// notify
    fn before_populate<'a>(&'a self, s: &'a mut Server) -> HookFuture<'a> {
        Box::pin(async move {
            for h in &self.0 {
                h.before_populate(s).await;
            }
        })
    }

    /// chain: a plugin sees the type the previous one made
    fn npc_type(&self, rules: &Rules, t: &NpcType) -> Option<NpcType> {
        let mut made: Option<NpcType> = None;
        for h in &self.0 {
            if let Some(n) = h.npc_type(rules, made.as_ref().unwrap_or(t)) {
                made = Some(n);
            }
        }
        made
    }

    /// first
    fn loot_item(
        &self,
        rules: &Rules,
        t: &NpcType,
        item_id: u32,
        rng: &mut dyn ZoneRandom,
        exists: &dyn Fn(u32) -> bool,
    ) -> Option<u32> {
        self.0
            .iter()
            .find_map(|h| h.loot_item(rules, t, item_id, rng, exists))
    }

    /// combine: every plugin's ids
    fn loot_item_candidates(&self, rules: &Rules, item_id: u32) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .0
            .iter()
            .flat_map(|h| h.loot_item_candidates(rules, item_id))
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// combine: every plugin's lists, in order
    fn extra_spell_lists(&self, t: &NpcType) -> Vec<ExtraSpellList> {
        self.0.iter().flat_map(|h| h.extra_spell_lists(t)).collect()
    }

    /// notify
    fn after_populate<'a>(&'a self, s: &'a mut Server) -> HookFuture<'a> {
        Box::pin(async move {
            for h in &self.0 {
                h.after_populate(s).await;
            }
        })
    }
}
