//! Disarm (`client_packet.cpp` Handle_OP_Disarm, `NPC::Disarm`, `Client::Disarm`).
//!
//! A player with the disarm skill tries it on the NPC they target (at most 400 away, not feigned, shared timer
//! `pTimerCombatAbility2` of 8 s): success or failure the NPC hates them (their level, a third of it when the NPC
//! already did); the chance is half the skill plus 10, times the level ratio (integer division), at most 30
//! percent, rolled out of 1000. A disarmed NPC drops its primary weapon (its secondary when it has none): a
//! weapon that is not magic and not no-drop becomes a ground object that decays in five minutes and leaves its
//! loot list, the NPC wears nothing in that hand (`OP_WearChange` to everybody), a humanoid says "Ahh! My
//! weapon!", the player is told and may gain skill.
//!
//! Not ported: disarming another player (`Client::Disarm`: `IsAttackAllowed` is false between players here, so the
//! packet is answered "You can't use disarm on that."), `BreakInvis`, the unequip's `CalcBonuses` of an NPC.

use eq_rof2::structs::emu::WearChange_Struct;

use crate::Server;
use crate::combat::dist_squared;
use crate::doors::Object;

const SKILL_DISARM: usize = 16;
const CHAT_RED: u32 = 13;
const CHAT_SKILLS: u32 = 270;
const DISARM_NO_TARGET: u32 = 4583;
const DISARM_SUCCESS: u32 = 12890;
const DISARM_FAILED: u32 = 12891;
/// EQ::invslot::slotPrimary / slotSecondary and the weapon texture slots
const SLOT_PRIMARY: usize = 13;
const SLOT_SECONDARY: usize = 14;
const TEXTURE_WEAPON_PRIMARY: u8 = 7;
const TEXTURE_WEAPON_SECONDARY: u8 = 8;
/// a dropped weapon decays in five minutes
const DROP_DECAY_MS: u32 = 300_000;
/// BodyType::Humanoid, BodyType::Summoned
const BODY_HUMANOID: u8 = 1;
const BODY_SUMMONED: u8 = 24;

impl Server {
    /// `Handle_OP_Disarm`: Disarm_Struct {source, target, skill, unknown} (u32 each).
    pub(crate) fn handle_disarm(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            return;
        }
        let word = |i: usize| u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
        let (source, target, skill) = (word(0), word(1), word(2));
        // `if (!HasSkill(SkillDisarm)) return;`: no skill, no disarm (and no hate, no timer)
        if !self.has_skill(id, SKILL_DISARM) {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        // `if (dead || bZoning) return;`
        if c.combat.dead || c.zoning {
            return;
        }
        if c.combat.ability2.active() {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
            return;
        }
        c.combat.ability2.start(8000);
        self.client_break_invis(id);
        // the source must be the sender, the target must be the sender's target and a living mob
        if source != u32::from(id) {
            // a source that is a mob but not the sender
            if u16::try_from(source).is_ok_and(|s| self.entity.mob_ref(s).is_some()) {
                let name = self.name_of(id);
                self.pe_possible_hack(
                    id,
                    &format!("Player {name} ({id}) sent OP_Disarm with source ID of: {source}"),
                );
            }
            return;
        }
        let Ok(target) = u16::try_from(target) else {
            return;
        };
        let is_npc = self.entity.npcs.contains_key(&target);
        let is_client = self.entity.clients.contains_key(&target);
        if !is_npc && !is_client {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if c.combat.target != Some(target) {
            return;
        }
        let (Some(a), Some(b)) = (self.combat_body(id), self.combat_body(target)) else {
            return;
        };
        if dist_squared(a, b) > 400.0 * 400.0 {
            return;
        }
        // a feigned player cannot disarm and cannot be disarmed
        if c.combat.feigned || self.is_feigned(target) {
            return;
        }
        let own_skill = c.skill_value(SKILL_DISARM, &self.rules);
        let p_level = i32::from(c.level.max(1));
        if skill != own_skill || !self.attack_allowed(id, target) {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(CHAT_SKILLS, DISARM_NO_TARGET);
            }
            return;
        }
        // success or failure, the NPC is angry
        let t_level = self
            .entity
            .npcs
            .get(&target)
            .map_or(1, |n| i32::from(n.level.max(1)));
        if let Some(n) = self.entity.npcs.get_mut(&target) {
            let hate = if n.combat.hate.contains(id) {
                i64::from(p_level / 3)
            } else {
                i64::from(p_level)
            };
            let rampage = n.rampage_ability();
            n.combat.add_hate(id, hate, 0, rampage);
            n.combat.target = n.combat.hate.target();
        }
        let mut chance = (own_skill / 2 + 10) as i32;
        // the level ratio is an integer division in the C++
        chance = (chance as f32 * (p_level / t_level) as f32) as i32;
        let chance = chance.min(300);
        self.npc_disarm(target, id, chance);
    }

    /// `NPC::Disarm(client, chance)`.
    fn npc_disarm(&mut self, nid: u16, client: u16, chance: i32) {
        let Some(n) = self.entity.npcs.get(&nid) else {
            return;
        };
        let slot = if n.equipment[SLOT_PRIMARY].is_some() {
            SLOT_PRIMARY
        } else if n.equipment[SLOT_SECONDARY].is_some() {
            SLOT_SECONDARY
        } else {
            self.disarm_message(client, DISARM_FAILED, &[]);
            return;
        };
        let roll = self
            .zone
            .as_mut()
            .map_or(1001, |z| z.spawns.random.int(0, 1000));
        if roll > chance {
            self.disarm_message(client, DISARM_FAILED, &[]);
            if chance != 1000 {
                self.check_increase_skill(client, SKILL_DISARM, None, 2);
            }
            return;
        }
        let Some(n) = self.entity.npcs.get_mut(&nid) else {
            return;
        };
        let weapon = n.equipment[slot].take();
        let (at, humanoid, spawn) = (
            n.position,
            matches!(n.bodytype, BODY_HUMANOID | BODY_SUMMONED),
            n.id,
        );
        let mut dropped = None;
        if let Some(w) = &weapon
            && w.Magic == 0
            && w.NoDrop != 0
        {
            // charges from its loot entry, then it leaves the loot list
            let charges = n
                .loot_items
                .iter()
                .position(|l| l.item_id == w.ID)
                .map(|i| i32::from(n.loot_items.remove(i).charges))
                .unwrap_or(-1);
            dropped = Some((w.clone(), charges));
        }
        if let Some((item, charges)) = dropped {
            let inst = crate::item_instance::ItemInstance::create_base(
                item,
                charges as i16,
                &mut self.items.serials,
            );
            let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id as u16);
            let o = Object::for_item(
                inst,
                [at[0], at[1], at[2], 0.0],
                DROP_DECAY_MS,
                u32::from(zone_id),
            );
            self.add_object(o, true);
        }
        // the hand shows nothing now
        let wear = WearChange_Struct {
            spawn_id: spawn,
            wear_slot_id: if slot == SLOT_PRIMARY {
                TEXTURE_WEAPON_PRIMARY
            } else {
                TEXTURE_WEAPON_SECONDARY
            },
            ..eq_rof2::pod::zeroed()
        };
        self.entity.queue_clients(
            None,
            false,
            eq_rof2::ops::OP_WearChange,
            eq_rof2::pod::bytes(&wear),
        );
        if humanoid && slot == SLOT_PRIMARY {
            self.mob_message_close(nid, 200.0, 10, 1032, "Ahh! My weapon!");
        }
        let display = self.clean_name(nid);
        self.disarm_message(client, DISARM_SUCCESS, &[&display]);
        if chance != 1000 {
            self.check_increase_skill(client, SKILL_DISARM, None, 4);
        }
    }

    fn disarm_message(&mut self, client: u16, string: u32, args: &[&[u8]]) {
        if let Some(c) = self.entity.clients.get_mut(&client) {
            if args.is_empty() {
                c.message_string(CHAT_SKILLS, string);
            } else {
                c.message_string_args(CHAT_SKILLS, string, args);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn weapon(magic: u8, no_drop: u8) -> Arc<crate::item_data::ItemData> {
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 7100;
        d.Magic = magic;
        d.NoDrop = no_drop;
        d.IDFile[..4].copy_from_slice(&[b'I' as i8, b'T' as i8, b'1' as i8, b'0' as i8]);
        Arc::new(d)
    }

    fn world(npc_level: u8) -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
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
        c.class_ = 9;
        c.level = 40;
        c.pp.skills[SKILL_DISARM] = 100;
        let client = s.entity.add_client(c);
        let mut n = Npc::new(
            Arc::new(NpcType {
                max_hp: 1000,
                current_hp: 1000,
                level: npc_level,
                bodytype: BODY_HUMANOID,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        );
        n.equipment[SLOT_PRIMARY] = Some(weapon(0, 1));
        n.loot_items.push(crate::loot::LootItem {
            charges: 3,
            ..crate::loot::LootItem::new(7100)
        });
        let npc = s.add_npc(n);
        s.entity.clients.get_mut(&client).unwrap().combat.target = Some(npc);
        crate::player_skills::cap_every_skill(&mut s, client);
        (s, client, npc)
    }

    fn packet(source: u16, target: u16, skill: u32) -> Vec<u8> {
        let mut b = u32::from(source).to_le_bytes().to_vec();
        b.extend(u32::from(target).to_le_bytes());
        b.extend(skill.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b
    }

    fn told(s: &Server, client: u16, string: u32) -> bool {
        s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(_, b)| b.windows(4).any(|w| w == string.to_le_bytes()))
    }

    /// A sure disarm: the weapon leaves the NPC (and its loot list), lands on the ground, everybody sees the
    /// hand empty and the player is told.
    #[test]
    fn a_disarmed_npc_drops_its_weapon() {
        let (mut s, client, npc) = world(30);
        s.npc_disarm(npc, client, 1000);
        let n = &s.entity.npcs[&npc];
        assert!(n.equipment[SLOT_PRIMARY].is_none());
        assert!(n.loot_items.is_empty(), "off the loot list");
        assert_eq!(s.entity.objects.len(), 1);
        let o = s.entity.objects.values().next().unwrap();
        assert_eq!(o.item.as_ref().map(|i| i.charges), Some(3));
        let name: Vec<u8> = o
            .data
            .object_name
            .iter()
            .take_while(|&&b| b != 0)
            .map(|&b| b as u8)
            .collect();
        assert_eq!(name, b"IT10_ACTORDEF");
        let c = &s.entity.clients[&client];
        assert!(
            c.outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_WearChange),
            "OP_WearChange"
        );
        assert!(told(&s, client, DISARM_SUCCESS));
    }

    /// A magic or no-drop weapon is unequipped but not dropped; an NPC with nothing in its hands fails.
    #[test]
    fn magic_weapons_vanish_and_empty_handed_npcs_fail() {
        let (mut s, client, npc) = world(30);
        s.entity.npcs.get_mut(&npc).unwrap().equipment[SLOT_PRIMARY] = Some(weapon(1, 1));
        s.npc_disarm(npc, client, 1000);
        assert!(s.entity.npcs[&npc].equipment[SLOT_PRIMARY].is_none());
        assert!(s.entity.objects.is_empty());
        s.npc_disarm(npc, client, 1000);
        assert!(told(&s, client, DISARM_FAILED));
    }

    /// The packet: the shared timer, the sender, the target, the skill value and the range are checked;
    /// the NPC hates the disarmer whether it works or not.
    #[test]
    fn the_disarm_packet_is_checked_and_angers_the_npc() {
        let (mut s, client, npc) = world(30);
        // a skill value that is not theirs
        s.handle_disarm(client, &packet(client, npc, 99));
        assert!(told(&s, client, DISARM_NO_TARGET));
        assert!(!s.entity.npcs[&npc].combat.hate.contains(client));
        // the timer (8 s) holds the next one
        s.handle_disarm(client, &packet(client, npc, 100));
        assert!(!s.entity.npcs[&npc].combat.hate.contains(client));
        crate::timer::set_for_test(19_000);
        // somebody else's id as the source
        s.handle_disarm(client, &packet(client + 1, npc, 100));
        assert!(!s.entity.npcs[&npc].combat.hate.contains(client));
        crate::timer::set_for_test(28_000);
        // the real thing: hate equal to the level, win or lose
        s.handle_disarm(client, &packet(client, npc, 100));
        assert!(s.entity.npcs[&npc].combat.hate.contains(client));
        // no Disarm skill: nothing, not even hate or the timer (upstream returns first)
        let (mut s, client, npc) = world(30);
        s.entity.clients.get_mut(&client).unwrap().pp.skills[SKILL_DISARM] = 0;
        s.handle_disarm(client, &packet(client, npc, 0));
        assert!(!s.entity.npcs[&npc].combat.hate.contains(client));
        assert!(
            !s.entity
                .clients
                .get_mut(&client)
                .unwrap()
                .combat
                .ability2
                .active()
        );
        // a feigned player cannot
        crate::timer::set_for_test(40_000);
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .remove(client);
        s.entity.clients.get_mut(&client).unwrap().combat.feigned = true;
        s.handle_disarm(client, &packet(client, npc, 100));
        assert!(!s.entity.npcs[&npc].combat.hate.contains(client));
    }

    /// `GetSkill`: the client sends the skill with its worn modifiers.
    #[test]
    fn a_disarm_modifier_counts() {
        let (mut s, client, npc) = world(30);
        crate::bonuses::wear_skill_mod(&mut s, client, SKILL_DISARM, 50);
        s.handle_disarm(client, &packet(client, npc, 150));
        assert!(s.entity.npcs[&npc].combat.hate.contains(client));
    }
}
