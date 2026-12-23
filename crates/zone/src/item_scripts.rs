//! Item scripts: `QuestParserCollection::ItemHasQuestSub` / `EventItem` for the zone, and the two
//! users of `EVENT_SCALE_CALC` / `EVENT_ITEM_ENTER_ZONE` / `EVENT_EQUIP_ITEM`:
//! `Client::CalcItemScale` (every 6 s and at zone-in) and `Client::DoItemEnterZone` (zone-in).
//!
//! A scaling item (a charm file id) carries a scale factor, its `exp` (10000 is full stats), that
//! the script sets with `e.self:SetScale(x)`; a changed factor rescales the item (`scale_item`), the
//! client gets the item again and the bonuses are calculated again.
//!
//! The other item events (clicks, augments, destroy, swaps) are raised through `quest_event_item` and the helpers
//! below. Not ported: the item timers (nothing fires them yet).

use eq_quest_lua::Event;

use crate::Server;
use crate::inventory_profile::{InventoryProfile, invbag, invslot};
use crate::item_instance::ItemInstance;

/// ItemPacketCharmUpdate ("noted as incorrect" upstream)
const CHARM_UPDATE: i32 = 0x6E;
/// invslot::slotAmmo
const SLOT_AMMO: i16 = 22;

/// The script an item uses: `script_<ScriptFileID>`, else its charm file, else its id.
pub(crate) fn item_script_name(inst: &ItemInstance) -> String {
    let it = inst.unscaled_item();
    let (script_file, id) = (it.ScriptFileID, it.ID);
    if script_file != 0 {
        return format!("script_{script_file}");
    }
    let charm = crate::pod::cstr(&it.CharmFile);
    if !charm.is_empty() {
        return eq_db_repos::latin1_decode(&charm);
    }
    id.to_string()
}

pub(crate) fn item_info(inst: &ItemInstance) -> eq_quest_lua::ItemInfo {
    let ev = &inst.evolving;
    let bag = inst.item.ItemClass == 1;
    eq_quest_lua::ItemInfo {
        id: inst.id(),
        charges: i32::from(inst.charges),
        name: crate::item_data::ItemDataExt::name(&*inst.item),
        stackable: inst.item.Stackable != 0,
        ext: Some(Box::new(eq_quest_lua::ItemExt {
            instance: eq_quest_lua::WholeItem(Some(std::sync::Arc::new(inst.clone()))),
            color: inst.color,
            attuned: inst.attuned,
            price: inst.price,
            serial_number: inst.serial_number,
            task_delivered_count: inst.task_delivered_count,
            custom_data: inst
                .custom_data
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            evolve_unique_id: ev.id,
            evolve_character_id: ev.character_id,
            evolve_item_id: ev.item_id,
            evolve_activated: ev.activated,
            evolve_equipped: ev.equipped,
            evolve_amount: ev.current_amount,
            evolve_progression: ev.progression.to_bits(),
            evolve_final_item_id: ev.final_item_id,
            // a bag counts itself and what it holds in its slots
            total_item_count: if bag {
                let slots = usize::from(inst.item.BagSlots);
                1 + inst
                    .contents
                    .keys()
                    .filter(|&&k| usize::from(k) < slots)
                    .count() as u8
            } else {
                1
            },
            augment_evolve_ids: if inst.is_class_common() {
                (0..6u8)
                    .map(|n| inst.get(n).map_or(0, |a| a.evolving.id))
                    .collect()
            } else {
                Vec::new()
            },
        })),
    }
}

impl Server {
    /// `parse->ItemHasQuestSub(inst, event)`
    pub(crate) fn quest_item_has_sub(&self, inst: &ItemInstance, event: Event) -> bool {
        self.quests
            .as_ref()
            .is_some_and(|q| q.item_has_sub(inst.id(), &item_script_name(inst), event))
    }

    /// `parse->EventItem(event, client, inst, nullptr, data, extra_data)`: the script's result and
    /// the item's scale factor after it ran.
    pub(crate) fn quest_event_item(
        &mut self,
        client: u16,
        inst: &ItemInstance,
        event: Event,
        data: &str,
        extra_data: u32,
    ) -> (i32, u32) {
        self.quest_event_item_with(client, inst, event, data, extra_data, None)
    }

    /// [`quest_event_item`](Self::quest_event_item) with the mob the event is about (the corpse
    /// of `EVENT_LOOT`).
    pub(crate) fn quest_event_item_with(
        &mut self,
        client: u16,
        inst: &ItemInstance,
        event: Event,
        data: &str,
        extra_data: u32,
        mob: Option<eq_quest_lua::EntRef>,
    ) -> (i32, u32) {
        self.quest_event_item_full(client, inst, event, data, extra_data, mob, vec![])
    }

    /// [`quest_event_item_with`](Self::quest_event_item_with) with the other item of an augment event
    /// (the augment of `EVENT_AUGMENT_ITEM`, the item of `EVENT_AUGMENT_INSERT`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn quest_event_item_full(
        &mut self,
        client: u16,
        inst: &ItemInstance,
        event: Event,
        data: &str,
        extra_data: u32,
        mob: Option<eq_quest_lua::EntRef>,
        extra_items: Vec<eq_quest_lua::ItemInfo>,
    ) -> (i32, u32) {
        let Some(q) = self.quests.take() else {
            return (0, inst.exp);
        };
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, u32::from(client));
        if let Some(m) = mob {
            self.snap_add(&mut snap, m.id);
        }
        let (r, exp) = q.event_item(
            Some(&mut *self),
            snap,
            eq_quest_lua::EntRef::client(u32::from(client)),
            item_info(inst),
            item_script_name(inst),
            event,
            data.to_string(),
            extra_data,
            inst.exp,
            mob,
            extra_items,
        );
        if self.quests.is_none() {
            self.quests = Some(q);
        }
        self.quest_apply(r.actions);
        (r.ret, exp)
    }

    /// `EVENT_ITEM_CLICK` / `EVENT_ITEM_CLICK_CAST` of a right click on the item in `slot`: true
    /// when the script returned non-zero (a click cast stops).
    pub(crate) fn quest_item_click(
        &mut self,
        id: u16,
        inst: &ItemInstance,
        event: Event,
        slot: i16,
    ) -> bool {
        let mut r = if self.quest_item_has_sub(inst, event) {
            self.quest_event_item(id, inst, event, "", slot as u32).0
        } else {
            0
        };
        // EVENT_ITEM_CLICK_CLIENT / EVENT_ITEM_CLICK_CAST_CLIENT: the player script's answer replaces the item's
        let client_event = if event == Event::ItemClickCast {
            Event::ItemClickCastClient
        } else {
            Event::ItemClickClient
        };
        if self.quest_player_has_sub(client_event) {
            r = self.quest_event_player_with(
                client_event,
                id,
                &slot.to_string(),
                Some(item_info(inst)),
                None,
            );
        }
        r != 0
    }

    /// `parse->PlayerHasQuestSub(event)`
    pub(crate) fn quest_player_has_sub(&self, event: Event) -> bool {
        self.quests
            .as_ref()
            .is_some_and(|q| q.player_has_sub(event))
    }

    /// `EVENT_DESTROY_ITEM` (the item's script) and `EVENT_DESTROY_ITEM_CLIENT` of an item the server destroys
    /// for the client (a lore duplicate on the cursor, the cursor item the client destroyed).
    pub(crate) fn quest_destroy_item(&mut self, id: u16, inst: &ItemInstance) {
        if self.quest_item_has_sub(inst, Event::DestroyItem) {
            self.quest_event_item(id, inst, Event::DestroyItem, "", 0);
        }
        if self.quest_player_has_sub(Event::DestroyItemClient) {
            self.quest_event_player_with(
                Event::DestroyItemClient,
                id,
                "",
                Some(item_info(inst)),
                None,
            );
        }
    }

    /// The events of an augment put into `item` (`aug` is the socketed copy): `EVENT_AUGMENT_ITEM` on the
    /// item, `EVENT_AUGMENT_INSERT` on the augment and `EVENT_AUGMENT_INSERT_CLIENT` for the player.
    /// `item_slot` is the item's slot (-1 from the sealer).
    pub(crate) fn quest_augment_insert(
        &mut self,
        id: u16,
        item: &ItemInstance,
        aug: &ItemInstance,
        aug_slot: u32,
        item_slot: i32,
    ) {
        let (ii, ai) = (item_info(item), item_info(aug));
        if self.quest_item_has_sub(item, Event::AugmentItem) {
            self.quest_event_item_full(
                id,
                item,
                Event::AugmentItem,
                "",
                aug_slot,
                None,
                vec![ai.clone()],
            );
        }
        if self.quest_item_has_sub(aug, Event::AugmentInsert) {
            self.quest_event_item_full(
                id,
                aug,
                Event::AugmentInsert,
                "",
                aug_slot,
                None,
                vec![ii.clone()],
            );
        }
        if self.quest_player_has_sub(Event::AugmentInsertClient) {
            let data = format!("{} {item_slot} {} {aug_slot}", item.id(), aug.id());
            self.quest_event_player_items(
                Event::AugmentInsertClient,
                id,
                &data,
                0,
                None,
                None,
                vec![ii, ai],
            );
        }
    }

    /// The events of an augment taken out of `item` (`destroyed`: a solvent or a destroy): `EVENT_UNAUGMENT_ITEM`
    /// on the item, `EVENT_AUGMENT_REMOVE` on the augment and `EVENT_AUGMENT_REMOVE_CLIENT` for the player.
    /// `client_event` is false for the sealer (tradeskills.cpp raises no player event there).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn quest_augment_remove(
        &mut self,
        id: u16,
        item: &ItemInstance,
        aug: &ItemInstance,
        aug_slot: u32,
        item_slot: i32,
        destroyed: bool,
        client_event: bool,
    ) {
        let (ii, ai) = (item_info(item), item_info(aug));
        if self.quest_item_has_sub(item, Event::UnaugmentItem) {
            self.quest_event_item_full(
                id,
                item,
                Event::UnaugmentItem,
                "",
                aug_slot,
                None,
                vec![ai.clone()],
            );
        }
        if self.quest_item_has_sub(aug, Event::AugmentRemove) {
            self.quest_event_item_full(
                id,
                aug,
                Event::AugmentRemove,
                if destroyed { "1" } else { "0" },
                aug_slot,
                None,
                vec![ii.clone()],
            );
        }
        if client_event && self.quest_player_has_sub(Event::AugmentRemoveClient) {
            let data = format!(
                "{} {item_slot} {} {aug_slot} {}",
                item.id(),
                aug.id(),
                u8::from(destroyed)
            );
            self.quest_event_player_items(
                Event::AugmentRemoveClient,
                id,
                &data,
                0,
                None,
                None,
                vec![ii, ai],
            );
        }
    }

    /// The equip and unequip events of `Client::SwapItem` for an item moved from `src` to `dst`
    /// (`dst_inst` is what stood in `dst`): the item scripts' `EVENT_EQUIP_ITEM` /
    /// `EVENT_UNEQUIP_ITEM` and the player script's `*_CLIENT` forms (quantity and slot, the item
    /// id as extra data).
    pub(crate) fn quest_swap_events(
        &mut self,
        id: u16,
        src: i16,
        dst: i16,
        src_inst: &ItemInstance,
        dst_inst: Option<&ItemInstance>,
    ) {
        let end = invslot::EQUIPMENT_END;
        let fire = |s: &mut Self, inst: &ItemInstance, on: bool, slot: i16| {
            let (item_event, client_event) = if on {
                (Event::EquipItem, Event::EquipItemClient)
            } else {
                (Event::UnequipItem, Event::UnequipItemClient)
            };
            if s.quest_item_has_sub(inst, item_event) {
                s.quest_event_item(id, inst, item_event, "", slot as u32);
            }
            let qty = if inst.is_stackable() {
                i32::from(inst.charges)
            } else {
                1
            };
            s.quest_event_player_ex(
                client_event,
                id,
                &format!("{qty} {slot}"),
                inst.id(),
                Some(item_info(inst)),
                None,
            );
        };
        if src <= end {
            fire(self, src_inst, false, src);
            if let Some(d) = dst_inst {
                fire(self, d, true, src);
            }
        }
        if dst <= end {
            if let Some(d) = dst_inst {
                fire(self, d, false, dst);
            }
            fire(self, src_inst, true, dst);
        }
    }

    /// `Client::CalcItemScale()`: every scaling item (and augment) gets `EVENT_SCALE_CALC`.
    pub(crate) fn calc_item_scale(&mut self, id: u16) {
        if self.item_scale_pass(id, false) {
            self.client_calc_bonuses(id);
        }
    }

    /// `Client::DoItemEnterZone()`.
    pub(crate) fn do_item_enter_zone(&mut self, id: u16) {
        if self.item_scale_pass(id, true) {
            self.client_calc_bonuses(id);
        }
    }

    fn client_calc_bonuses(&mut self, id: u16) {
        let (data, rules) = (&self.combat_data, &self.rules);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.calc_bonuses(data, rules);
        }
    }

    /// The two C++ walks over the equipment, general, general bag and tribute slots (the ammo slot
    /// is skipped): true when an item was rescaled.
    fn item_scale_pass(&mut self, id: u16, enter_zone: bool) -> bool {
        if self.quests.is_none() {
            return false;
        }
        let mut changed = false;
        for (a, b) in [
            (invslot::EQUIPMENT_BEGIN, invslot::EQUIPMENT_END),
            (invslot::GENERAL_BEGIN, invslot::GENERAL_END),
            (invbag::GENERAL_BAGS_BEGIN, invbag::GENERAL_BAGS_END),
            (invslot::TRIBUTE_BEGIN, invslot::TRIBUTE_END),
        ] {
            for slot in a..=b {
                if slot == SLOT_AMMO {
                    continue;
                }
                changed |= self.item_scale_slot(id, slot, enter_zone);
            }
        }
        changed
    }

    fn item_scale_slot(&mut self, id: u16, slot: i16, enter_zone: bool) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let Some(inst) = c.items.inv.get(slot) else {
            return false;
        };
        // a trader's satchel is left alone (a bazaar crash with charm items upstream)
        if c.bazaar.trader
            && (invbag::GENERAL_BAGS_BEGIN..=invbag::GENERAL_BAGS_END).contains(&slot)
            && c.items
                .inv
                .get(InventoryProfile::calc_slot_id(slot))
                .is_some_and(|p| p.item.BagType == crate::item_data::item::BAG_TYPE_TRADERS_SATCHEL)
        {
            return false;
        }
        // cheap exit for the 6 s pass: nothing here scales
        if !enter_zone && !inst.scaling && !inst.contents.values().any(|a| a.scaling) {
            return false;
        }
        let main_event = if enter_zone {
            Event::ItemEnterZone
        } else {
            Event::ScaleCalc
        };
        let inst = inst.clone();
        let mut update_slot = false;
        let mut changed = false;
        // the item itself, then each augment (only a common item's contents are augments)
        let mut targets: Vec<(Option<u8>, ItemInstance)> = vec![(None, inst.clone())];
        if inst.is_class_common() {
            targets.extend(inst.contents.iter().map(|(&i, a)| (Some(i), a.clone())));
        }
        for (aug, t) in targets {
            let equipped_item = aug.is_none() && slot <= invslot::EQUIPMENT_END;
            if t.scaling {
                let mut new_exp = t.exp;
                if self.quest_item_has_sub(&t, main_event) {
                    new_exp = self.quest_event_item(id, &t, main_event, "", 0).1;
                }
                if enter_zone && equipped_item && self.quest_item_has_sub(&t, Event::EquipItem) {
                    self.quest_event_item(id, &t, Event::EquipItem, "", slot as u32);
                }
                if new_exp != t.exp
                    && let Some(m) = self
                        .entity
                        .clients
                        .get_mut(&id)
                        .and_then(|c| c.items.inv.get_mut(slot))
                {
                    let m = match aug {
                        Some(i) => m.get_mut(i),
                        None => Some(m),
                    };
                    if let Some(m) = m {
                        m.exp = new_exp;
                        m.scale_item();
                        changed = true;
                        update_slot = true;
                    }
                }
            } else if enter_zone {
                if equipped_item && self.quest_item_has_sub(&t, Event::EquipItem) {
                    self.quest_event_item(id, &t, Event::EquipItem, "", slot as u32);
                }
                if self.quest_item_has_sub(&t, main_event) {
                    self.quest_event_item(id, &t, main_event, "", 0);
                }
            }
        }
        if update_slot {
            let inst = self
                .entity
                .clients
                .get(&id)
                .and_then(|c| c.items.inv.get(slot).cloned());
            if let Some(inst) = inst {
                self.send_item_packet(id, slot, &inst, CHARM_UPDATE);
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_instance::{ItemInstance, test_item};
    use eq_rof2::ops::OP_ItemPacket;

    /// ItemInst:SetTimer: the item's EVENT_TIMER names the timer each time it runs out (checked every
    /// 500 ms, Client::ItemTimerCheck); StopTimer ends it. Before, the methods were missing.
    #[tokio::test]
    async fn an_item_timer_raises_the_item_event() {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        let dir = std::env::temp_dir().join(format!("zz_item_timer_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global/items")).unwrap();
        std::fs::write(
            dir.join("global/items/9101.lua"),
            "function event_timer(e) e.owner:Message(15, 'tick ' .. e.timer) end",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let inst = ItemInstance::create_base(
            test_item(9101, |_| {}),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .put_item(23, inst);
        s.quest_item_set(id, 23, -1, "SetTimer", 1000, "glow").await;
        let ticks = |s: &mut crate::Server| {
            let c = s.entity.clients.get_mut(&id).unwrap();
            let n = c
                .outbox
                .iter()
                .filter(|(_, d)| d.windows(9).any(|w| w == b"tick glow"))
                .count();
            c.outbox.clear();
            n
        };
        s.item_timer_check(id);
        assert_eq!(ticks(&mut s), 0, "not yet");
        crate::timer::set_for_test(1500);
        s.item_timer_check(id);
        assert_eq!(ticks(&mut s), 1);
        s.quest_item_set(id, 23, -1, "StopTimer", 0, "glow").await;
        crate::timer::set_for_test(5000);
        s.item_timer_check(id);
        assert_eq!(ticks(&mut s), 0, "stopped");
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A charm item scales with the factor its script sets (`CHRMTest.lua`, global/items): the stats
    /// of the copy are the database ones times the factor, the unscaled item is kept, the client
    /// gets the item again, the bonuses follow, and a second pass with the same factor changes
    /// nothing. An item with no script keeps the 0 factor it starts with (every stat 0).
    #[tokio::test]
    async fn a_scaling_item_takes_the_factor_of_its_script() {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.pp.race = 1;
        c.class_ = 1;
        c.level = 10;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        let dir = std::env::temp_dir().join(format!("zz_item_scripts_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global/items")).unwrap();
        std::fs::write(
            dir.join("global/items/CHRMTest.lua"),
            "function event_scale_calc(e) e.self:SetScale(e.owner:GetLevel() / 20) end",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let charm = |id: u32, file: &str| {
            test_item(id, |d| {
                d.HP = 1000;
                d.AC = 40;
                (d.Races, d.Classes, d.Slots) = (u32::MAX, u32::MAX, u32::MAX);
                d.CharmFileID = 7;
                d.CharmFile[..file.len()]
                    .copy_from_slice(&file.as_bytes().iter().map(|&b| b as i8).collect::<Vec<_>>());
            })
        };
        let (a, b) = {
            let mut ser = crate::item_instance::Serials::default();
            (
                ItemInstance::create_base(charm(9001, "CHRMTest"), 1, &mut ser),
                ItemInstance::create_base(charm(9002, "NoScript"), 1, &mut ser),
            )
        };
        assert!(
            a.scaling && (a.item.HP, a.item.CharmFileID) == (0, 0),
            "starts at factor 0"
        );
        assert_eq!({ a.unscaled_item().HP }, 1000);
        let cl = s.entity.clients.get_mut(&id).unwrap();
        cl.items.inv.put_item(3, a);
        cl.items.inv.put_item(4, b);
        cl.outbox.clear();
        s.calc_item_scale(id);
        let cl = &s.entity.clients[&id];
        let a = cl.items.inv.get(3).unwrap();
        assert_eq!(a.exp, 5000, "SetScale(0.5)");
        assert_eq!((a.item.HP, a.item.AC), (500, 20));
        assert_eq!({ a.unscaled_item().HP }, 1000);
        assert_eq!(
            { cl.items.inv.get(4).unwrap().item.HP },
            0,
            "no script: factor 0"
        );
        assert_eq!(
            cl.outbox
                .iter()
                .filter(|(op, _)| *op == OP_ItemPacket)
                .count(),
            1,
            "only the rescaled item is sent"
        );
        assert_eq!(cl.vitals.item.hp, 500, "the bonuses were calculated again");
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.calc_item_scale(id);
        assert!(
            s.entity.clients[&id]
                .outbox
                .iter()
                .all(|(op, _)| *op != OP_ItemPacket)
        );
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }
}
