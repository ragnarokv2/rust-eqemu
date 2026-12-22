//! `Group:` / `Raid:` calls of a script that act (`SplitExp`, `SetLeader`, `CastGroupSpell`).

use crate::Server;
use crate::inventory::Save;
use crate::inventory::packet_type;
use crate::inventory_profile::InventoryProfile;
use crate::item_instance::ItemInstance;

impl Server {
    /// `Group::SplitExp(ExpSource::Quest, exp, other)` / `Raid::SplitExp`: `other` is an NPC (the
    /// con level of the split is against it); any other mob does nothing.
    pub(crate) async fn quest_split_exp(&mut self, raid: bool, id: u32, exp: u64, mob: u16) {
        // the split wants the NPC by reference while it borrows the zone: out of the list for the call
        let Some(npc) = self.entity.npcs.remove(&mob) else {
            return;
        };
        if raid {
            self.split_raid_exp(id, &npc, exp, crate::death::EXP_SOURCE_QUEST)
                .await;
        } else {
            Box::pin(self.split_group_exp(id, &npc, exp, crate::death::EXP_SOURCE_QUEST)).await;
        }
        self.entity.npcs.insert(mob, npc);
    }

    /// `Group::SetLeader(mob)`: inline `leader = c` in the C++, the pointer only. shortcut: the zone keeps
    /// the leader by name, so the name changes too (nothing is saved or sent to the clients).
    pub(crate) fn quest_group_set_leader(&mut self, gid: u32, mob: u16) {
        let Some(name) = self
            .entity
            .clients
            .get(&mob)
            .map(|c| String::from_utf8_lossy(&c.name).to_string())
        else {
            return;
        };
        if let Some(g) = self.groups.get_group_mut(gid)
            && g.has_member(&name)
        {
            g.leader_name = name;
        }
    }

    /// `Group::CastGroupSpell(caster, spell)` / `Raid::CastGroupSpell(caster, spell, group)`: the spell lands on
    /// the caster and on every member of the caster's group within the spell's area range (the group's
    /// own range test; `caster_aoe_range` adds the bard song bonus and `GetActSpellRange`).
    /// GROUP_BUFF_PETS is not defined upstream: no pets.
    pub(crate) async fn quest_cast_group_spell(
        &mut self,
        raid: bool,
        id: u32,
        caster: u16,
        spell: u32,
        group: u32,
    ) {
        let Some(entry) = u16::try_from(spell)
            .ok()
            .and_then(|s| self.spells.get(s).cloned())
        else {
            return;
        };
        let Some(cpos) = self.mob_pos(caster) else {
            return;
        };
        let cname = self.name_of(caster);
        let (names, caster_in): (Vec<String>, bool) = if raid {
            self.raids.raids.get(&id).map_or((vec![], false), |r| {
                (
                    r.members
                        .iter()
                        .filter(|m| m.group == group)
                        .map(|m| m.name.clone())
                        .collect(),
                    r.member(&cname).is_some(),
                )
            })
        } else {
            self.groups.get_group(id).map_or((vec![], false), |g| {
                (
                    g.members
                        .iter()
                        .filter(|m| !m.is_merc)
                        .map(|m| m.name.clone())
                        .collect(),
                    g.has_member(&cname),
                )
            })
        };
        if !caster_in {
            return;
        }
        let range = self.caster_aoe_range(caster, &entry);
        let min2 = if raid {
            0.0
        } else {
            entry.min_range * entry.min_range
        };
        let mut targets = vec![];
        targets.push(caster);
        for n in names {
            let Some(t) = self.entity.by_name(n.as_bytes()) else {
                continue;
            };
            if t == caster {
                continue;
            }
            let Some(p) = self.mob_pos(t) else { continue };
            let d2 = (cpos[0] - p[0]).powi(2) + (cpos[1] - p[1]).powi(2) + (cpos[2] - p[2]).powi(2);
            if d2 <= range * range && d2 >= min2 {
                targets.push(t);
            }
        }
        for t in targets {
            self.spell_on_target(caster, t, spell as u16).await;
        }
    }
}

impl Server {
    /// `ItemInst:Set*` of an instance that came from `Inventory:GetItem(slot[, bag])`: the change is made in that
    /// slot, the client gets the item again and the slot is saved. (The C++ changes the pointer into the
    /// inventory and sends nothing; the update is the difference.)
    pub(crate) async fn quest_item_set(
        &mut self,
        client: u16,
        slot: i32,
        bag: i32,
        key: &str,
        num: i64,
        text: &str,
    ) {
        let slot = if bag >= 0 {
            InventoryProfile::calc_slot_id2(slot as i16, bag as u8)
        } else {
            slot as i16
        };
        let Some(inst) = self.cl(client).and_then(|c| c.items.inv.get_mut(slot)) else {
            return;
        };
        // ItemInstance::SetTimer / StopTimer / ClearTimers: the client sees nothing of them
        match key {
            "SetTimer" => {
                inst.timers
                    .insert(text.to_string(), crate::timer::Timer::new(num as u32));
                return;
            }
            "StopTimer" => {
                inst.timers.remove(text);
                return;
            }
            "ClearTimers" => {
                inst.timers.clear();
                return;
            }
            // Client::SendItemScale: ScaleItem, the charm update packet, CalcBonuses
            "SendItemScale" => {
                inst.scale_item();
                let inst = inst.clone();
                self.send_item_packet(client, slot, &inst, 0x6E);
                let (data, rules) = (&self.combat_data, &self.rules);
                if let Some(c) = self.entity.clients.get_mut(&client) {
                    c.calc_bonuses(data, rules);
                }
                return;
            }
            _ => {}
        }
        match key {
            "SetCharges" => inst.charges = num as i16,
            "SetColor" => inst.color = num as u32,
            "SetAttuned" => inst.attuned = num != 0,
            "SetPrice" => inst.price = num as u32,
            "SetCustomData" => {
                if let Some((k, v)) = text.split_once('^') {
                    inst.custom_data.insert(k.to_string(), v.to_string());
                }
            }
            "DeleteCustomData" => {
                inst.custom_data.remove(text);
            }
            "SetEvolveAmount" => inst.evolving.current_amount = num as u64,
            "AddEvolveAmount" => {
                inst.evolving.current_amount =
                    inst.evolving.current_amount.wrapping_add(num as u64);
            }
            "SetEvolveProgression" => inst.evolving.progression = f64::from_bits(num as u64),
            // ItemInstance::SetScaling
            "SetScaling" => inst.scaling = num != 0,
            // ItemInstance::RemoveTaskDeliveredItems
            "RemoveTaskDeliveredItems" => {
                if inst.is_stackable() {
                    inst.charges = (i32::from(inst.charges) - inst.task_delivered_count) as i16;
                }
                inst.task_delivered_count = 0;
            }
            _ => return,
        }
        let inst = inst.clone();
        self.send_item_packet(client, slot, &inst, packet_type::TRADE);
        self.inv_save(client, Save::Slot(slot)).await;
    }

    /// Client::ItemTimerCheck / TryItemTimer: every possessions and bag item, and the augments of the
    /// equipment, raise EVENT_TIMER for each of their timers that ran out (the timer starts again).
    pub(crate) fn item_timer_check(&mut self, client: u16) {
        use crate::inventory_profile::{invbag, invslot};
        let slots = (invslot::POSSESSIONS_BEGIN..=invslot::POSSESSIONS_END)
            .chain(invbag::GENERAL_BAGS_BEGIN..=invbag::CURSOR_BAG_END);
        let mut fired: Vec<(ItemInstance, String)> = vec![];
        let Some(c) = self.cl(client) else { return };
        // walking some 2,200 slots for each client each tick was 3% of a crowded zone's CPU
        if !c.items.inv.has_possession_timer() {
            return;
        }
        for slot in slots {
            let Some(inst) = c.items.inv.get_mut(slot) else {
                continue;
            };
            let mut take = |i: &mut ItemInstance| {
                let names: Vec<String> = i
                    .timers
                    .iter_mut()
                    .filter_map(|(n, t)| t.check().then(|| n.clone()))
                    .collect();
                for n in names {
                    fired.push((i.clone(), n));
                }
            };
            take(inst);
            if slot <= invslot::EQUIPMENT_END {
                for a in 0..6u8 {
                    if let Some(aug) = inst.contents.get_mut(&a) {
                        take(aug);
                    }
                }
            }
        }
        for (inst, name) in fired {
            if self.quest_item_has_sub(&inst, crate::quest::Event::Timer) {
                self.quest_event_item_with(
                    client,
                    &inst,
                    crate::quest::Event::Timer,
                    &name,
                    0,
                    None,
                );
            }
        }
    }

    /// `Inventory:DeleteItem(slot[, quantity])`: `DeleteItemInInventory` with the client told and the row saved
    pub(crate) async fn quest_inv_delete(&mut self, client: u16, slot: i32, quantity: i32) {
        self.delete_item_in_inventory(client, slot as i16, quantity as i16, true, true)
            .await;
    }
}

impl Server {
    /// `HostAction::ClientOp`
    pub(crate) async fn quest_client_op(&mut self, id: u16, op: eq_quest_lua::ClientOp) {
        use eq_quest_lua::ClientOp;
        match op {
            ClientOp::GotoPlayer {
                name,
                char_id,
                scope,
            } => {
                let name = if char_id != 0 {
                    self.char_name_by_id(char_id).await
                } else {
                    name
                };
                // Client::GotoPlayerGroup / GotoPlayerRaid: every member in this zone goes; the first one that
                // cannot stops the rest (no group or raid: the client alone)
                let mut who = vec![id];
                let members = match scope {
                    1 => self
                        .group_id_of_client(id)
                        .map(|g| self.group_zone_clients(g)),
                    2 => self.raid_of_client(id).map(|r| self.raid_zone_clients(r)),
                    _ => None,
                };
                if let Some(m) = members {
                    who = m
                        .into_iter()
                        .filter(|c| self.entity.clients.contains_key(c))
                        .collect();
                }
                for c in who {
                    if !self.client_goto_player(c, &name).await {
                        break;
                    }
                }
            }
            ClientOp::Title { text, suffix } => self.set_title(id, &text, suffix),
            ClientOp::LastName { text } => {
                if self.entity.clients.contains_key(&id) {
                    self.change_last_name(id, &text);
                } else if let Some(n) = self.entity.npcs.get(&id) {
                    // NPC::ChangeLastName: only OP_GMLastName, the NPC keeps its type's last name
                    let name = n.mob.name.clone();
                    let mut p = vec![0u8; 200];
                    let k = name.len().min(63);
                    p[0..k].copy_from_slice(&name[..k]);
                    p[64..64 + k].copy_from_slice(&name[..k]);
                    let b = text.as_bytes();
                    let k = b.len().min(63);
                    p[128..128 + k].copy_from_slice(&b[..k]);
                    for i in 0..4 {
                        p[192 + i * 2] = 1;
                    }
                    self.entity
                        .queue_clients(Some(id), false, eq_rof2::ops::OP_GMLastName, &p);
                }
            }
            ClientOp::ItemSay {
                item_name,
                language,
                text,
            } => {
                // Lua_ItemInst::ItemSay: ChannelMessageSend(item name, 0, say, language, Language::MaxValue)
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.channel_message_send(
                        Some(item_name.as_bytes()),
                        None,
                        crate::chat::CHAN_SAY,
                        language,
                        100,
                        &text,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn item_set_writes_the_slot_and_delete_removes_it() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.name = b"Aaa".to_vec();
        let id = s.entity.add_client(c);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 7001;
        let inst = crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(d),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        s.cl(id).unwrap().items.inv.put_item(23, inst);
        s.quest_item_set(id, 23, -1, "SetCharges", 7, "").await;
        s.quest_item_set(id, 23, -1, "SetColor", 0x112233, "").await;
        s.quest_item_set(id, 23, -1, "SetAttuned", 1, "").await;
        s.quest_item_set(id, 23, -1, "SetCustomData", 0, "k^v")
            .await;
        s.quest_item_set(id, 23, -1, "SetCustomData", 0, "gone^1")
            .await;
        s.quest_item_set(id, 23, -1, "DeleteCustomData", 0, "gone")
            .await;
        let i = s.cl(id).unwrap().items.inv.get(23).unwrap().clone();
        assert_eq!((i.charges, i.color, i.attuned), (7, 0x112233, true));
        assert_eq!(i.custom_data.get("k").map(String::as_str), Some("v"));
        assert!(!i.custom_data.contains_key("gone"));
        // an empty slot changes nothing
        s.quest_item_set(id, 24, -1, "SetCharges", 3, "").await;
        s.quest_inv_delete(id, 23, 0).await;
        assert!(s.cl(id).unwrap().items.inv.get(23).is_none());
    }

    /// ItemInst:RemoveTaskDeliveredItems takes the delivered count off a stack. Before, the method was missing.
    #[tokio::test]
    async fn item_remove_task_delivered_items() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let id = s.entity.add_client(c);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.Stackable = 1;
        d.StackSize = 20;
        let mut inst = crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(d),
            10,
            &mut crate::item_instance::Serials::default(),
        );
        inst.task_delivered_count = 4;
        s.cl(id).unwrap().items.inv.put_item(23, inst);
        s.quest_item_set(id, 23, -1, "RemoveTaskDeliveredItems", 0, "")
            .await;
        let i = s.cl(id).unwrap().items.inv.get(23).unwrap();
        assert_eq!((i.charges, i.task_delivered_count), (6, 0));
    }

    /// Client:SendItemScale scales the item in the slot again and sends it as a charm update.
    /// Before, the method was missing.
    #[tokio::test]
    async fn send_item_scale_resends_the_item() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let id = s.entity.add_client(c);
        let d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        let inst = crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(d),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        s.cl(id).unwrap().items.inv.put_item(23, inst);
        s.quest_item_set(id, 23, -1, "SendItemScale", 0, "").await;
        assert!(
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_ItemPacket)
        );
    }

    /// ItemInst:SetScaling sets the flag of the item in the slot. Before, the method was missing.
    #[tokio::test]
    async fn item_set_scaling() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let id = s.entity.add_client(c);
        let d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        let inst = crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(d),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        s.cl(id).unwrap().items.inv.put_item(23, inst);
        s.quest_item_set(id, 23, -1, "SetScaling", 1, "").await;
        assert!(s.cl(id).unwrap().items.inv.get(23).unwrap().scaling);
    }

    /// ItemInst:ItemSay: the client sees /say from the item's name. Before, the method was missing.
    #[tokio::test]
    async fn item_say_comes_from_the_item() {
        use eq_quest_lua::ClientOp;
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let id = s.entity.add_client(c);
        s.quest_client_op(
            id,
            ClientOp::ItemSay {
                item_name: "Shiny Ring".into(),
                language: 0,
                text: b"hello".to_vec(),
            },
        )
        .await;
        let c = s.cl(id).unwrap();
        let (_, b) = c
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_ChannelMessage)
            .unwrap();
        // clean_mob_name keeps letters only
        assert!(b.windows(9).any(|w| w == b"ShinyRing"));
        assert!(b.ends_with(b"hello\0"));
    }

    #[tokio::test]
    async fn client_op_title_sets_the_suffix() {
        use eq_quest_lua::ClientOp;
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut ids = vec![];
        for n in [&b"Aaa"[..], b"Bbb", b"Ccc"] {
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.name = n.to_vec();
            ids.push(s.entity.add_client(c));
        }
        s.quest_client_op(
            ids[0],
            ClientOp::Title {
                text: "Hero".into(),
                suffix: true,
            },
        )
        .await;
        assert_eq!(
            s.cl(ids[0]).unwrap().pp.suffix[..4]
                .iter()
                .map(|&b| b as u8)
                .collect::<Vec<_>>(),
            b"Hero"
        );
    }

    #[test]
    fn set_leader_changes_the_leader_to_a_member_only() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut ids = vec![];
        for n in [&b"Aaa"[..], b"Bbb", b"Ccc"] {
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.name = n.to_vec();
            ids.push(s.entity.add_client(c));
        }
        let mut g = crate::groups::Group::new(9, "Aaa".into());
        g.add_member("Aaa".into(), 1, false);
        g.add_member("Bbb".into(), 2, false);
        s.groups.groups.insert(9, g);
        s.quest_group_set_leader(9, ids[2]);
        assert_eq!(s.groups.get_group(9).unwrap().leader_name, "Aaa");
        s.quest_group_set_leader(9, ids[1]);
        assert_eq!(s.groups.get_group(9).unwrap().leader_name, "Bbb");
    }
}
