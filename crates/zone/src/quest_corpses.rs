//! What `Lua_Corpse` reads of a corpse and what a script changes on it.

use eq_quest_lua::{CorpseInfo, CorpseOp};

use crate::Server;

impl Server {
    pub(crate) fn quest_corpse_info(&self, id: u32) -> Option<CorpseInfo> {
        let c = self.entity.corpses.get(&u16::try_from(id).ok()?)?;
        let p = c.player.as_ref();
        Some(CorpseInfo {
            char_id: p.map_or(0, |p| p.character_id),
            db_id: p.map_or(0, |p| p.db_id),
            owner: p.map_or_else(
                || String::from_utf8_lossy(&crate::pod::cstr(&c.spawn.spawn.name)).into_owned(),
                |p| String::from_utf8_lossy(&p.owner).into_owned(),
            ),
            decay_ms: c.decay.remaining(),
            decay_total: c.decay.duration(),
            rezzed: p.is_some_and(|p| p.rezzed),
            locked: p.map_or(c.loot.locked, |p| p.locked),
            items: c
                .loot
                .items
                .iter()
                .map(|i| (i.item_id, i.equip_slot, i.lootslot))
                .collect(),
            charges: c.loot.items.iter().map(|i| i.charges).collect(),
            empty: c.loot.is_empty(),
            looters: c
                .loot
                .allowed_looters
                .iter()
                .copied()
                .filter(|&l| l != 0)
                .collect(),
        })
    }

    pub(crate) fn quest_corpse_op(&mut self, id: u16, op: CorpseOp) {
        let Some(c) = self.entity.corpses.get_mut(&id) else {
            return;
        };
        match op {
            // the async ones are run by `quest_do` before this
            CorpseOp::Bury | CorpseOp::Summon { .. } => {}
            // Corpse::Lock / UnLock: m_is_locked of any corpse (a player corpse keeps it in its record)
            CorpseOp::Lock(on) => match c.player.as_mut() {
                Some(p) => p.locked = on,
                None => c.loot.locked = on,
            },
            CorpseOp::SetDecayTimer(ms) => c.decay.start(ms),
            // Corpse::ResetDecayTimer: the decay time of the level, the player or empty rule, or the
            // `decaytime` row (not the timer's own length)
            CorpseOp::ResetDecayTimer => {
                let times = crate::corpse::decay_times(&self.vars);
                let ms = c
                    .loot
                    .reset_decay_ms(&self.rules, &times, c.player.is_some());
                c.decay.start(ms);
            }
            CorpseOp::SetCash {
                copper,
                silver,
                gold,
                platinum,
            } => {
                c.loot.coin = crate::loot::Coin {
                    copper,
                    silver,
                    gold,
                    platinum,
                }
            }
            CorpseOp::RemoveCash => c.loot.coin = crate::loot::Coin::default(),
            CorpseOp::AddItem {
                item_id,
                charges,
                slot,
                augs,
            } => {
                // Corpse::AddItem: a known item only; the corpse counts as changed (it is saved)
                if self.get_item(item_id).is_none() {
                    return;
                }
                let Some(c) = self.entity.corpses.get_mut(&id) else {
                    return;
                };
                let mut li = crate::loot::LootItem::new(item_id);
                li.charges = charges;
                li.equip_slot = slot;
                li.augs[..5].copy_from_slice(&augs);
                c.loot.items.push(li);
                if let Some(p) = c.player.as_mut() {
                    p.changed = true;
                }
            }
            CorpseOp::RemoveItemById { item_id, quantity } => {
                // 0: every entry of the item; else that many entries
                let mut left = if quantity == 0 {
                    usize::MAX
                } else {
                    quantity as usize
                };
                c.loot.items.retain(|i| {
                    let hit = i.item_id == item_id && left > 0;
                    if hit {
                        left -= 1;
                    }
                    !hit
                });
            }
            CorpseOp::ResetLooter => c.loot.being_looted_by = None,
            CorpseOp::AddLooter(char_id) => {
                if let Some(s) = c.loot.allowed_looters.iter_mut().find(|l| **l == 0) {
                    *s = char_id;
                }
            }
            CorpseOp::AllowLooter { slot, char_id } => {
                c.loot.allow_player_loot(usize::from(slot), char_id)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use eq_quest_lua::CorpseOp;

    use crate::death::Corpse;
    use crate::loot::LootItem;
    use crate::timer::Timer;

    /// An NPC's corpse answers Mob's and Corpse's identity getters with what the NPC had.
    #[test]
    fn a_corpse_keeps_its_npc_type_level_race_and_class() {
        let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut loot = crate::corpse::CorpseLoot::empty(12, 0);
        loot.npc_type_id = 1234;
        (loot.race, loot.gender) = (5, 1);
        let mut spawn: crate::structs::emu::NewSpawn_Struct = crate::pod::zeroed();
        spawn.spawn.race = 5;
        spawn.spawn.class_ = 3;
        spawn.spawn.gender = 1;
        spawn.spawn.bodytype = 7;
        spawn.spawn.size = 6.5;
        spawn.spawn.deity = 396;
        let c = Corpse {
            position: [0.0; 4],
            spawn,
            decay: Timer::new(60_000),
            loot,
            player: None,
        };
        let i = s.corpse_info(&c);
        assert_eq!((i.npc_type_id, i.level), (1234, 12));
        assert_eq!((i.race, i.class, i.gender, i.bodytype), (5, 3, 1, 1));
        assert_eq!(
            (i.base_race, i.base_gender, i.size, i.deity),
            (5, 1, 6.5, 140)
        );
    }

    /// The corpse getters read the loot, the coin and the decay timer; the ops change them.
    #[test]
    fn a_script_reads_and_changes_a_corpse() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut loot = crate::corpse::CorpseLoot::empty(10, 0);
        for (item_id, equip_slot, lootslot) in [(5, -1, 1), (6, 13, 2), (5, -1, 3)] {
            loot.items.push(LootItem {
                item_id,
                equip_slot,
                lootslot,
                ..Default::default()
            });
        }
        let corpse = Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: Timer::new(60_000),
            loot,
            player: None,
        };
        s.entity.corpses.insert(40, corpse);
        let i = s.quest_corpse_info(40).unwrap();
        assert_eq!(i.items, [(5, -1, 1), (6, 13, 2), (5, -1, 3)]);
        assert_eq!((i.empty, i.char_id, i.decay_total), (false, 0, 60_000));
        s.quest_corpse_op(
            40,
            CorpseOp::RemoveItemById {
                item_id: 5,
                quantity: 1,
            },
        );
        assert_eq!(s.quest_corpse_info(40).unwrap().items.len(), 2);
        s.quest_corpse_op(
            40,
            CorpseOp::RemoveItemById {
                item_id: 5,
                quantity: 0,
            },
        );
        s.quest_corpse_op(
            40,
            CorpseOp::SetCash {
                copper: 3,
                silver: 0,
                gold: 0,
                platinum: 0,
            },
        );
        s.quest_corpse_op(40, CorpseOp::AddLooter(77));
        s.quest_corpse_op(
            40,
            CorpseOp::AllowLooter {
                slot: 5,
                char_id: 78,
            },
        );
        s.quest_corpse_op(40, CorpseOp::SetDecayTimer(1000));
        let i = s.quest_corpse_info(40).unwrap();
        assert_eq!(
            (i.items.len(), i.decay_total, i.looters.clone()),
            (1, 1000, vec![77, 78])
        );
        s.quest_corpse_op(
            40,
            CorpseOp::RemoveItemById {
                item_id: 6,
                quantity: 0,
            },
        );
        assert!(
            !s.quest_corpse_info(40).unwrap().empty,
            "the coin is still there"
        );
        s.quest_corpse_op(40, CorpseOp::RemoveCash);
        assert!(s.quest_corpse_info(40).unwrap().empty);
        assert!(s.quest_corpse_info(41).is_none());
    }

    /// Corpse:Lock / UnLock on an NPC corpse (m_is_locked is a member of any corpse) and Corpse:ResetDecayTimer, which
    /// re-derives the decay time (the minor NPC rule here: a level 10 corpse with loot, no `decaytime` row) instead
    /// of starting the timer again at its own length.
    #[test]
    fn a_script_locks_an_npc_corpse_and_resets_its_decay_time() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut loot = crate::corpse::CorpseLoot::empty(10, 0);
        loot.items.push(LootItem {
            item_id: 5,
            equip_slot: -1,
            lootslot: 1,
            ..Default::default()
        });
        s.entity.corpses.insert(
            40,
            Corpse {
                position: [0.0; 4],
                spawn: crate::pod::zeroed(),
                decay: Timer::new(60_000),
                loot,
                player: None,
            },
        );
        assert!(!s.quest_corpse_info(40).unwrap().locked);
        s.quest_corpse_op(40, CorpseOp::Lock(true));
        assert!(s.quest_corpse_info(40).unwrap().locked);
        s.quest_corpse_op(40, CorpseOp::Lock(false));
        assert!(!s.quest_corpse_info(40).unwrap().locked);
        s.quest_corpse_op(40, CorpseOp::SetDecayTimer(1000));
        assert_eq!(s.quest_corpse_info(40).unwrap().decay_total, 1000);
        s.quest_corpse_op(40, CorpseOp::ResetDecayTimer);
        let minor = s.rules.i("NPC:MinorNPCCorpseDecayTime").max(1) as u32;
        assert_eq!(s.quest_corpse_info(40).unwrap().decay_total, minor);
        // an emptied corpse decays by the empty rule + 1 second
        s.quest_corpse_op(
            40,
            CorpseOp::RemoveItemById {
                item_id: 5,
                quantity: 0,
            },
        );
        s.quest_corpse_op(40, CorpseOp::ResetDecayTimer);
        let empty = s
            .rules
            .i("NPC:EmptyNPCCorpseDecayTime")
            .saturating_add(1000)
            .max(1) as u32;
        assert_eq!(s.quest_corpse_info(40).unwrap().decay_total, empty);
    }

    /// Corpse:AddItem puts a known item in the loot (an unknown item id is refused) and the corpse
    /// counts it. Before, the corpse calls reached the Client methods and failed.
    #[test]
    fn a_script_adds_an_item_to_a_corpse() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut src = crate::item_data::DbItems::default();
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 77001;
        src.insert(d);
        s.items.source = Box::new(src);
        let corpse = Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: Timer::new(60_000),
            loot: crate::corpse::CorpseLoot::empty(10, 0),
            player: None,
        };
        s.entity.corpses.insert(40, corpse);
        let add = |item_id| CorpseOp::AddItem {
            item_id,
            charges: 3,
            slot: 22,
            augs: [0; 5],
        };
        s.quest_corpse_op(40, add(77001));
        s.quest_corpse_op(40, add(99_999_999));
        let i = s.quest_corpse_info(40).unwrap();
        assert_eq!(i.items, [(77001, 22, 0xFFFF)]);
        assert_eq!(i.charges, [3]);
    }

    /// Corpse:GetCopper / GetSilver / GetGold / GetPlatinum read the coin the corpse holds (a script
    /// that splits the coin and then calls RemoveCash needs the amounts).
    /// Before, a corpse snapshot carried no coin, so the four getters answered 0 for every corpse.
    #[test]
    fn a_corpse_snapshot_carries_its_coin() {
        let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut loot = crate::corpse::CorpseLoot::empty(10, 0);
        loot.coin = crate::loot::Coin {
            copper: 1,
            silver: 2,
            gold: 3,
            platinum: 4,
        };
        let corpse = Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: Timer::new(60_000),
            loot,
            player: None,
        };
        assert_eq!(s.corpse_info(&corpse).coin, [1, 2, 3, 4]);
    }
}
