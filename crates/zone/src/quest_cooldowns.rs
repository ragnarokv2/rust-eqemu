//! The cooldown calls of `Client` for scripts: `GetItemCooldown`, `SetItemCooldown`, `ResetItemCooldown`,
//! `GetDisciplineTimer`, `ResetDisciplineTimer`, `ResetAllDisciplineTimers` and the castbar resets
//! (`ResetCastbarCooldownBySlot`, `ResetAllCastbarCooldowns`, `ResetCastbarCooldownBySpellID`).
//!
//! The timers are the character's persistent timers (`ptimers`); the item recast is also in the
//! `character_item_recast` table, as upstream. `SetItemCooldown` / `ResetItemCooldown` also rewrite the
//! recast stamp of the copies of the item in the inventory and resend them; the castbar resets clear the
//! linked spell reuse timers (`linked_reuse.rs`).

use crate::Server;
use crate::ptimer::item_timer_id;

/// pTimerDisciplineReuseStart / pTimerDisciplineReuseEnd
const DISC_START: u32 = 14;
const DISC_END: u32 = 24;

impl Server {
    /// The loop of `Client::SetItemCooldown` / `ResetItemCooldown`: every inventory item with that id (or,
    /// as the C++ precedence reads, a linked recast type equal to the item's) gets `stamp` as its recast
    /// timestamp and is resent as a charm update.
    pub(crate) fn rewrite_item_recast_stamps(&mut self, id: u16, item_id: u32, stamp: u32) {
        if let Some(d) = self.get_item(item_id) {
            self.rewrite_item_recast_stamps_of(id, item_id, d.RecastType, stamp);
        }
    }

    /// `rewrite_item_recast_stamps` for an item whose recast type is known.
    pub(crate) fn rewrite_item_recast_stamps_of(
        &mut self,
        id: u16,
        item_id: u32,
        recast_type: i32,
        stamp: u32,
    ) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let mut hit = vec![];
        for slot in Self::inventory_slots() {
            if let Some(i) = c.items.inv.get_mut(slot)
                && (i.id() == item_id
                    || (i.item.RecastType != -1 && i.item.RecastType == recast_type))
            {
                i.recast_timestamp = stamp;
                hit.push((slot, i.clone()));
            }
        }
        for (slot, inst) in hit {
            self.send_item_packet(id, slot, &inst, 0x6E);
        }
    }
    /// `QuestHost::mob_get` keys `GetItemCooldown` (args: item id) and `GetDisciplineTimer` (timer id): seconds left
    /// (`Client::GetDisciplineTimer`)
    pub(crate) fn quest_cooldown_get(&self, id: u16, key: &str, args: [f64; 2]) -> Option<f64> {
        let c = self.entity.clients.get(&id)?;
        let now = crate::unix_now() as u32;
        let left = |ty: u32| match c.ptimers.remaining(ty, now) {
            u32::MAX => 0.0,
            n => f64::from(n),
        };
        Some(match key {
            "GetItemCooldown" => {
                let item = args[0] as i64 as u32;
                self.get_item(item)
                    .map_or(0.0, |d| left(item_timer_id(d.RecastType, item)))
            }
            // an id past the discipline timers reads another timer, as `pTimerDisciplineReuseStart + id` does
            _ => left(DISC_START.wrapping_add(args[0] as i64 as u32)),
        })
    }

    /// `MobOp::Set` keys of the cooldown calls (`a[0]`: item id, timer id, slot or spell id; `a[1]`: seconds)
    pub(crate) async fn quest_cooldown_set(&mut self, id: u16, key: &str, a: [f64; 4]) {
        let now = crate::unix_now() as u32;
        let arg = a[0] as i64;
        match key {
            "SetItemCooldown" | "ResetItemCooldown" => {
                let item = arg as u32;
                let Some(d) = self.get_item(item) else {
                    return;
                };
                let unlinked = d.RecastType == -1;
                let ty = item_timer_id(d.RecastType, item);
                let row = if unlinked { item } else { d.RecastType as u32 };
                let Some(c) = self.entity.clients.get_mut(&id) else {
                    return;
                };
                let cid = c.character_id;
                let table = self.db.t("character_item_recast");
                // Client::DeleteItemRecastTimer: the item timer and its character_item_recast row go
                if key == "ResetItemCooldown" {
                    c.ptimers.clear(ty);
                    let sql = format!(
                        // ZoneDatabase::DeleteItemRecast
                        "DELETE FROM `{table}` WHERE `id` = {cid} AND `recast_type` = {row}"
                    );
                    self.queue_sql(cid, sql).await;
                    self.rewrite_item_recast_stamps(id, item, 0);
                    return;
                }
                // Client::SetItemCooldown(item, use_saved_timer, in_seconds): the seconds are the third argument (a second
                // argument above 1 is the older (item, seconds) form), else the item's own recast delay
                let secs = match (a[2] as i64, a[1] as i64) {
                    (s, _) if s > 0 => s as u32,
                    (_, s) if s > 1 => s as u32,
                    _ => d.RecastDelay,
                };
                c.ptimers.clear(ty);
                c.ptimers.start(ty, secs, now);
                let sql = format!(
                    "REPLACE INTO `{table}` (`id`, `recast_type`, `timestamp`) VALUES ({cid}, {row}, {})",
                    now.wrapping_add(secs)
                );
                self.queue_sql(cid, sql).await;
                self.send_item_recast_timer(id, d.RecastType, item, secs, true);
                self.rewrite_item_recast_stamps(id, item, now.wrapping_add(secs));
            }
            // Client::ResetDisciplineTimer
            "ResetDisciplineTimer" => {
                let t = arg as u32;
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.ptimers.clear(DISC_START.wrapping_add(t));
                }
                self.send_discipline_timer(id, t, 0);
            }
            // Client::ResetAllDisciplineTimers
            "ResetAllDisciplineTimers" => {
                for ty in DISC_START..=DISC_END {
                    if let Some(c) = self.entity.clients.get_mut(&id) {
                        c.ptimers.clear(ty);
                    }
                    self.send_discipline_timer(id, ty - DISC_START, 0);
                }
            }
            // Client::ResetCastbarCooldownBySlot / Client::ResetAllCastbarCooldowns / Client::ResetCastbarCooldownBySpellID
            // slot < 0: every gem; a slot past the last gem: nothing
            "ResetCastbarCooldownBySlot"
            | "ResetAllCastbarCooldowns"
            | "ResetCastbarCooldownBySpellID" => {
                let Some(mem) = self.entity.clients.get(&id).map(|c| c.pp.mem_spells) else {
                    return;
                };
                let gems: Vec<usize> = (0..mem.len())
                    .filter(|&i| match key {
                        "ResetAllCastbarCooldowns" => true,
                        "ResetCastbarCooldownBySlot" => arg < 0 || arg as usize == i,
                        _ => u64::from(mem[i]) == arg as u64,
                    })
                    // IsValidSpell
                    .filter(|&i| mem[i] != 0 && mem[i] < 65536)
                    .collect();
                let gems = if key == "ResetCastbarCooldownBySpellID" {
                    gems.into_iter().take(1).collect()
                } else {
                    gems
                };
                for i in gems {
                    let spell = mem[i];
                    if let Some(c) = self.entity.clients.get_mut(&id) {
                        let mut refresh = c.pp.spellSlotRefresh;
                        refresh[i] = 1;
                        c.pp.spellSlotRefresh = refresh;
                        c.clear_spell_recast(spell as u16);
                    }
                    self.clear_linked_spell_reuse(id, spell as u16, true);
                    self.send_spell_bar_enable(id, spell as i32);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::item_data::{Fut, ItemData, ItemSource};

    struct One(Arc<ItemData>);
    impl ItemSource for One {
        fn get_item(&self, id: u32) -> Option<Arc<ItemData>> {
            (id == self.0.ID).then(|| self.0.clone())
        }
        fn load<'a>(
            &'a mut self,
            _: &'a crate::db::Db,
            _: &'a crate::rules::Rules,
            _: Vec<u32>,
        ) -> Fut<'a> {
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn item_discipline_and_castbar_cooldowns() {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = 77;
        d.RecastType = 5;
        s.items.source = Box::new(One(Arc::new(d)));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.pp.mem_spells = [u32::MAX; 12];
        c.pp.mem_spells[3] = 200;
        let id = s.entity.add_client(c);
        // a copy of the item in the inventory: its recast stamp follows the cooldown
        let item = s.get_item(77).unwrap();
        let inst = crate::item_instance::ItemInstance::new(
            item,
            0,
            &mut crate::item_instance::Serials::default(),
        );
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .put_item(23, inst);
        let stamp = |s: &Server| {
            s.entity.clients[&id]
                .items
                .inv
                .get(23)
                .unwrap()
                .recast_timestamp
        };
        let get = |s: &Server, k: &str, a: f64| s.quest_cooldown_get(id, k, [a, 0.0]);
        assert_eq!(get(&s, "GetItemCooldown", 77.0), Some(0.0));
        s.quest_cooldown_set(id, "SetItemCooldown", [77.0, 90.0, 0.0, 0.0])
            .await;
        let left = get(&s, "GetItemCooldown", 77.0).unwrap();
        assert!((89.0..=90.0).contains(&left), "{left}");
        assert!(
            stamp(&s) > crate::unix_now() as u32 + 85,
            "the stamp is rewritten"
        );
        assert!(
            s.entity
                .clients
                .get_mut(&id)
                .unwrap()
                .outbox
                .iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_ItemRecastDelay),
            "the client is told"
        );
        s.quest_cooldown_set(id, "ResetItemCooldown", [77.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!(get(&s, "GetItemCooldown", 77.0), Some(0.0));
        assert_eq!(stamp(&s), 0);
        // an unknown item does nothing
        s.quest_cooldown_set(id, "SetItemCooldown", [78.0, 90.0, 0.0, 0.0])
            .await;
        assert_eq!(get(&s, "GetItemCooldown", 78.0), Some(0.0));
        // discipline timer 2
        let now = crate::unix_now() as u32;
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .ptimers
            .start(DISC_START + 2, 60, now);
        assert!(get(&s, "GetDisciplineTimer", 2.0).unwrap() > 50.0);
        s.quest_cooldown_set(id, "ResetDisciplineTimer", [2.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!(get(&s, "GetDisciplineTimer", 2.0), Some(0.0));
        // castbar: the memorized gem is refreshed, the empty ones are left
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .casting
            .start_recast(200, 60_000);
        s.quest_cooldown_set(id, "ResetAllCastbarCooldowns", [0.0; 4])
            .await;
        let c = &s.entity.clients[&id];
        assert_eq!({ c.pp.spellSlotRefresh }[3], 1);
        assert_eq!({ c.pp.spellSlotRefresh }[4], 0);
    }
}
