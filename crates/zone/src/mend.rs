//! Mend and bind wound (`client_packet.cpp` Handle_OP_Mend and Handle_OP_Bind_Wound, `Client::BindWound`).
//!
//! Mend (6 minutes between uses): a quarter of the maximum hit points come back when a roll of 0 to
//! `Character:MendAlwaysSucceedValue` (199) is under the skill (doubled with the SE_CriticalMend chance), else a
//! low skill can worsen the wounds by that much, else "You have failed to mend your wounds."
//!
//! Bind wound: the client asks with the target's id, one bandage is used up and a ten second timer runs; when it
//! ends, a bandager who did not move or feign (within 20 of the target) heals the target: skill/4 points (skill*4/10
//! from skill 200 up, or by class), at most half (70 percent for the trained) of the target's hit points, with the
//! SE_ImprovedBindWound and SE_MaxBindWound bonuses. Sitting up or standing breaks it.
//!
//! Entity ids: `Combat::bindwound_target` holds the target's id (0 = gone), scrubbed in `MobState::detach_entity`.
//!
//! Not ported: the legacy `Character:UseOldBindWound` max percent bonuses differ only in constants and are
//! included; the IPC "stand still" calls.

use crate::Server;
use eq_rof2::ops::OP_Bind_Wound;

const SKILL_BIND_WOUND: usize = 9;
/// `Chat::Skills` and NO_SKILL_WHILE_MOUNTED
const CHAT_SKILLS: u32 = 270;
const NO_SKILL_WHILE_MOUNTED: u32 = 12393;
const SKILL_MEND: usize = 32;
const MEND_REUSE: i32 = 360;
const CHAT_RED: u32 = 13;
const CHAT_LIGHT_BLUE: u32 = 4;
const CHAT_YELLOW: u32 = 15;
const MEND_CRITICAL: u32 = 349;
const MEND_SUCCESS: u32 = 350;
const MEND_WORSEN: u32 = 351;
const MEND_FAIL: u32 = 352;
const YOU_ARE_BEING_BANDAGED: u32 = 147;
const CRITICAL_MEND: i32 = 275;
const IMPROVED_BIND_WOUND: i32 = 282;
const MAX_BIND_WOUND: i32 = 269;
const ITEM_TYPE_BANDAGE: u8 = 18;
const CLASS_WARRIOR: u8 = 1;
const CLASS_CLERIC: u8 = 2;
const CLASS_ROGUE: u8 = 9;
const CLASS_MONK: u8 = 7;
const CLASS_BEASTLORD: u8 = 15;

fn bind_packet(kind: u16) -> Vec<u8> {
    // BindWound_Struct {to, unknown2, type, unknown6}
    let mut b = vec![0u8; 8];
    b[4..6].copy_from_slice(&kind.to_le_bytes());
    b
}

impl Server {
    /// `Handle_OP_Mend`.
    pub(crate) fn handle_mend(&mut self, id: u16) {
        let reduction = self.skill_reuse_time(id, SKILL_MEND);
        if !self.has_skill(id, SKILL_MEND) {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let skill = i32::from(c.skill_value(SKILL_MEND, &self.rules) as u16);
        // pTimerMend: a persistent timer, so a zone change does not make Mend ready
        let now = crate::unix_now() as u32;
        if !c.ptimers.expired(crate::ptimer::MEND, false, now) {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
            return;
        }
        // no floor upstream (a negative time wraps): kept at 0 here
        c.ptimers.start(
            crate::ptimer::MEND,
            (MEND_REUSE - reduction).max(0) as u32,
            now,
        );
        let max = c.max_hp;
        let current = c.combat_hp();
        let mendhp = max / 4;
        let always = self.rules.i("Character:MendAlwaysSucceedValue");
        if self.roll_int(0, always) < skill {
            let critical = self.bonus_sum(id, CRITICAL_MEND) as i32;
            let mut mendhp = mendhp;
            let message = if self.roll_int(0, 99) < critical {
                mendhp *= 2;
                MEND_CRITICAL
            } else {
                MEND_SUCCESS
            };
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(CHAT_LIGHT_BLUE, message);
            }
            self.heal_exact(id, mendhp);
        } else if skill <= 75 && self.roll_int(skill, 100) < 75 && self.roll_int(1, 3) == 1 {
            // a low skill can worsen the wounds (never to death)
            let hp = if current > mendhp {
                current - mendhp
            } else {
                1
            };
            self.set_client_hp(id, hp);
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(CHAT_LIGHT_BLUE, MEND_WORSEN);
            }
        } else if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message_string(CHAT_LIGHT_BLUE, MEND_FAIL);
        }
        self.check_increase_skill(id, SKILL_MEND, None, 10);
    }

    /// `SetHP(GetHP() + amount); SendHPUpdate()` for a heal that stays under the maximum.
    pub(crate) fn heal_exact(&mut self, id: u16, amount: i64) {
        let Some((cur, max)) = self.mob_hp(id) else {
            return;
        };
        let new = (cur + amount).min(max.max(cur));
        if new > cur {
            self.set_mob_hp(id, new);
        }
    }

    /// (current, max) hit points of a client or NPC.
    pub(crate) fn mob_hp(&self, id: u16) -> Option<(i64, i64)> {
        if let Some(c) = self.entity.clients.get(&id) {
            return Some((c.combat_hp(), c.max_hp));
        }
        self.entity.npcs.get(&id).map(|n| (n.current_hp, n.max_hp))
    }

    fn set_client_hp(&mut self, id: u16, hp: i64) {
        self.set_mob_hp(id, hp);
    }

    /// `SetHP` + `SendHPUpdate`: the mob's own packet, the targeters' health and the group's.
    fn set_mob_hp(&mut self, id: u16, hp: i64) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.set_combat_hp(hp);
            let health = c.send_hp_update(false);
            self.send_health_to_targeters(id, health);
        } else if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.set_hp_recorded(hp);
            let max = n.max_hp;
            let p = crate::combat::mob_health(id, hp, max);
            self.queue_mob_health(id, &p);
        }
    }

    /// `Handle_OP_Bind_Wound`: BindWound_Struct {to: u16 ...} (8 bytes).
    pub(crate) async fn handle_bind_wound(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            return;
        }
        // not allowed while mounted
        if self.rules.b("Character:NoSkillsOnHorse")
            && self
                .entity
                .clients
                .get(&id)
                .is_some_and(|c| c.horse_id != 0)
        {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(CHAT_SKILLS, NO_SKILL_WHILE_MOUNTED);
            }
            return;
        }
        let to = u16::from_le_bytes([d[0], d[1]]);
        if self.mob_hp(to).is_none() {
            return;
        }
        self.bind_wound(id, Some(to)).await;
    }

    fn bind_out(&mut self, id: u16, kind: u16) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(OP_Bind_Wound, bind_packet(kind));
        }
    }

    /// `Client::BindWound(bindmob, start, fail = true)`: the bind under way is cancelled (the bandager sat up,
    /// stood up or moved).
    pub(crate) fn bind_wound_cancel(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.combat.bindwound.take().is_some() {
            c.combat.bindwound_target = None;
            self.bind_out(id, 7);
            self.bind_out(id, 3);
        }
    }

    /// `Client::BindWound(bindmob, start)`: starts a bind (a bandage is used) or finishes the one whose timer
    /// ran out.
    pub(crate) async fn bind_wound(&mut self, id: u16, bindmob: Option<u16>) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if c.combat.bindwound.is_none() {
            self.bind_start(id, bindmob).await;
        } else if self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|c| c.combat.bindwound.as_mut())
            .is_some_and(crate::timer::Timer::check)
        {
            self.bind_finish(id, bindmob);
        }
    }

    async fn bind_start(&mut self, id: u16, bindmob: Option<u16>) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        use crate::inventory_profile::{INV_WHERE_PERSONAL, INV_WHERE_WORN};
        let slot =
            c.items
                .inv
                .has_item_by_use(ITEM_TYPE_BANDAGE, 1, INV_WHERE_WORN | INV_WHERE_PERSONAL);
        if slot < 0 {
            self.bind_out(id, 3);
            self.bind_out(id, 7);
            return;
        }
        // the bandage is used up
        self.delete_item_in_inventory(id, slot, 1, true, true).await;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.combat.bindwound = Some(crate::timer::Timer::new(10_000));
        c.combat.bindwound_target = Some(bindmob.unwrap_or(0));
        self.bind_out(id, 3);
        match bindmob {
            None => {
                self.bind_out(id, 4);
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.combat.bindwound = None;
                    c.combat.bindwound_target = None;
                }
            }
            Some(t) if t != id => {
                if let Some(c) = self.entity.clients.get_mut(&t) {
                    c.message_string(CHAT_YELLOW, YOU_ARE_BEING_BANDAGED);
                }
            }
            _ => {}
        }
    }

    fn bind_finish(&mut self, id: u16, bindmob: Option<u16>) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.combat.bindwound = None;
            c.combat.bindwound_target = None;
        }
        let Some(t) = bindmob.filter(|&t| self.mob_hp(t).is_some()) else {
            self.bind_out(id, 5);
            return;
        };
        let (Some(a), Some(b)) = (self.combat_body(id), self.combat_body(t)) else {
            return;
        };
        if self.is_feigned(id) || crate::combat::dist_squared(a, b) > 400.0 {
            self.bind_out(id, if t != id { 6 } else { 7 });
            return;
        }
        self.bind_out(id, 1);
        self.check_increase_skill(id, SKILL_BIND_WOUND, None, 5);
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (class, level, trained, skill) = (
            c.class_,
            c.level,
            c.pp.skills[SKILL_BIND_WOUND],
            i64::from(c.skill_value(SKILL_BIND_WOUND, &self.rules) as u16),
        );
        let Some((hp, max)) = self.mob_hp(t) else {
            return;
        };
        let max_bonus = self.bonus_sum(id, MAX_BIND_WOUND);
        let bonus_percent = self.bonus_sum(id, IMPROVED_BIND_WOUND);
        if self.rules.b("Character:UseOldBindWound") {
            let mut max_percent = 50 + max_bonus;
            if class == CLASS_MONK && skill > 200 {
                max_percent = 70 + max_bonus;
            }
            let max_hp = max * max_percent / 100;
            if hp < max && hp < max_hp {
                // 0.120 per skill point, 0.60 per skill level, minimum 3
                let mut bindhps = 3;
                if skill > 200 {
                    bindhps += skill * 4 / 10;
                } else if skill >= 10 {
                    bindhps += skill / 4;
                }
                bindhps += bindhps * bonus_percent / 100;
                self.heal_exact(t, bindhps.min(max_hp - hp));
            } else {
                self.bind_too_healthy(id, t, max_percent);
            }
            return;
        }
        let mut percent_base = 50;
        if trained > 200
            && (class == CLASS_MONK
                || class == CLASS_BEASTLORD
                || (level > 50 && matches!(class, CLASS_WARRIOR | CLASS_ROGUE | CLASS_CLERIC)))
        {
            percent_base = 70;
        }
        let max_percent = (percent_base + max_bonus).clamp(0, 100);
        let max_hp = (max * max_percent / 100).min(max);
        if hp < max && hp < max_hp {
            let mut bindhps = 3;
            if percent_base >= 70 {
                bindhps = skill * 4 / 10;
            } else if skill >= 12 {
                bindhps = skill / 4;
            }
            bindhps += bindhps * bonus_percent / 100;
            bindhps = bindhps.max(3);
            self.heal_exact(t, bindhps.min(max_hp - hp));
        } else {
            self.bind_too_healthy(id, t, max_percent);
        }
    }

    fn bind_too_healthy(&mut self, id: u16, target: u16, max_percent: i64) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message(
                CHAT_YELLOW,
                &format!("You cannot bind wounds above {max_percent}% hitpoints."),
            );
        }
        if target != id
            && let Some(c) = self.entity.clients.get_mut(&target)
        {
            c.message(
                CHAT_YELLOW,
                &format!("You cannot have your wounds bound above {max_percent}% hitpoints."),
            );
        }
    }

    /// `Client::Process`: the bind timer ran out.
    pub(crate) async fn bind_wound_tick(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let target = c.combat.bindwound_target;
        let due = c
            .combat
            .bindwound
            .as_mut()
            .is_some_and(|t| t.check_reset(false));
        if due && let Some(t) = target {
            self.bind_wound(id, (t != 0).then_some(t)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_instance::{ItemInstance, Serials};
    use crate::npc_types::NpcType;

    fn world() -> (Server, u16, u16) {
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
        c.class_ = CLASS_MONK;
        c.level = 40;
        c.max_hp = 400;
        c.set_combat_hp(100);
        c.pp.skills[SKILL_MEND] = 200;
        c.pp.skills[SKILL_BIND_WOUND] = 100;
        let client = s.entity.add_client(c);
        let npc = s.add_npc(crate::npc::Npc::new(
            Arc::new(NpcType {
                max_hp: 1000,
                current_hp: 50,
                level: 30,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ));
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 50;
        crate::player_skills::cap_every_skill(&mut s, client);
        (s, client, npc)
    }

    fn told(s: &Server, id: u16, string: u32) -> bool {
        s.entity.clients[&id]
            .outbox
            .iter()
            .any(|(_, b)| b.windows(4).any(|w| w == string.to_le_bytes()))
    }

    fn bind_types(s: &Server, id: u16) -> Vec<u16> {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_Bind_Wound)
            .map(|(_, b)| u16::from_le_bytes([b[4], b[5]]))
            .collect()
    }

    fn bandage() -> ItemInstance {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 8100;
        d.ItemType = ITEM_TYPE_BANDAGE;
        ItemInstance::new(Arc::new(d), 0, &mut Serials::default())
    }

    fn hp(s: &Server, id: u16) -> i64 {
        s.mob_hp(id).unwrap().0
    }

    fn request(to: u16) -> Vec<u8> {
        let mut req = u16::to_le_bytes(to).to_vec();
        req.extend([0u8; 6]);
        req
    }

    /// `Handle_OP_Bind_Wound`: with `Character:NoSkillsOnHorse` a mounted player cannot bind wounds and is told so.
    /// Before, the mount made no difference.
    #[tokio::test]
    async fn a_mounted_player_cannot_bind_wounds() {
        let (mut s, client, npc) = world();
        s.rules.set("Character:NoSkillsOnHorse", "true");
        s.entity.clients.get_mut(&client).unwrap().horse_id = 5;
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(23, bandage());
        s.handle_bind_wound(client, &request(npc)).await;
        assert!(told(&s, client, NO_SKILL_WHILE_MOUNTED));
        assert!(bind_types(&s, client).is_empty(), "no bind started");
    }

    /// Mend heals a quarter of the maximum (sure at a high skill), waits 6 minutes, and does nothing
    /// without the skill.
    #[test]
    fn mend_heals_a_quarter_and_waits_its_timer() {
        let (mut s, client, _npc) = world();
        s.handle_mend(client);
        assert_eq!(hp(&s, client), 200);
        assert!(told(&s, client, MEND_SUCCESS));
        s.handle_mend(client);
        assert_eq!(hp(&s, client), 200, "the timer holds it");
        // the timer is one of the character's stored timers: a zone change keeps it
        let now = crate::unix_now() as u32;
        let c = s.entity.clients.get_mut(&client).unwrap();
        assert_eq!(c.ptimers.remaining(crate::ptimer::MEND, now), 360);
        assert!(
            c.ptimers
                .take_store(1, now)
                .1
                .iter()
                .any(|r| r.r#type == crate::ptimer::MEND),
            "it is written with the character"
        );
        // six minutes later
        c.ptimers.start(crate::ptimer::MEND, 360, now - 361);
        c.set_combat_hp(100);
        s.handle_mend(client);
        assert_eq!(hp(&s, client), 200, "ready again");
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .ptimers
            .clear(crate::ptimer::MEND);
        s.entity.clients.get_mut(&client).unwrap().pp.skills[SKILL_MEND] = 0;
        s.handle_mend(client);
        assert_eq!(hp(&s, client), 200, "no skill: nothing");
    }

    /// A skill of 10 fails or worsens (a quarter off, never to death) and sometimes mends.
    #[test]
    fn a_low_mend_skill_can_worsen_the_wounds() {
        let (mut s, client, _npc) = world();
        s.entity.clients.get_mut(&client).unwrap().pp.skills[SKILL_MEND] = 10;
        let mut worsened = false;
        for _ in 0..400u32 {
            s.entity
                .clients
                .get_mut(&client)
                .unwrap()
                .ptimers
                .clear(crate::ptimer::MEND);
            s.entity
                .clients
                .get_mut(&client)
                .unwrap()
                .set_combat_hp(120);
            s.handle_mend(client);
            let h = hp(&s, client);
            assert!(h >= 1);
            if h < 120 {
                assert_eq!(h, 20, "120 less a quarter of 400");
                worsened = true;
                break;
            }
        }
        assert!(worsened, "it happens now and then");
    }

    /// Bind wound: a bandage, a ten second timer, the heal when it ends: skill / 4 hit points.
    #[tokio::test]
    async fn bind_wound_uses_a_bandage_and_heals_at_the_end() {
        let (mut s, client, npc) = world();
        let req = request(npc);
        // no bandage: unlock and the failure
        s.handle_bind_wound(client, &req).await;
        assert_eq!(bind_types(&s, client), vec![3, 7]);
        // with one: it is used up, the timer runs
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(23, bandage());
        s.handle_bind_wound(client, &req).await;
        assert!(
            s.entity.clients[&client].items.inv.get(23).is_none(),
            "used up"
        );
        assert!(s.entity.clients[&client].combat.bindwound.is_some());
        s.bind_wound_tick(client).await;
        assert_eq!(hp(&s, npc), 50, "not yet");
        crate::timer::set_for_test(10_000 + 10_001);
        s.bind_wound_tick(client).await;
        assert_eq!(hp(&s, npc), 50 + 25, "skill 100 / 4");
        assert!(bind_types(&s, client).contains(&1), "bind done");
        assert!(s.entity.clients[&client].combat.bindwound.is_none());
    }

    /// `Client::BindWound` heals by `GetSkill`: a worn modifier heals more. Before, it healed by the trained
    /// value.
    #[tokio::test]
    async fn a_bind_wound_modifier_heals_more() {
        let (mut s, client, npc) = world();
        crate::bonuses::wear_skill_mod(&mut s, client, SKILL_BIND_WOUND, 20);
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(23, bandage());
        s.handle_bind_wound(client, &request(npc)).await;
        crate::timer::set_for_test(10_000 + 10_001);
        s.bind_wound_tick(client).await;
        assert_eq!(hp(&s, npc), 50 + 30, "skill 100 +20% / 4");
    }

    /// The target moving away, the bandager sitting up and the target leaving all end it without a heal.
    #[tokio::test]
    async fn bind_wound_ends_when_somebody_moves_or_leaves() {
        // too far when the timer ends
        let (mut s, client, npc) = world();
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(23, bandage());
        s.handle_bind_wound(client, &request(npc)).await;
        s.entity.npcs.get_mut(&npc).unwrap().position = [100.0, 100.0, 0.0, 0.0];
        crate::timer::set_for_test(10_000 + 10_001);
        s.bind_wound_tick(client).await;
        assert_eq!(hp(&s, npc), 50);
        assert!(bind_types(&s, client).contains(&6), "they moved");
        // the bandager sits up
        let (mut s, client, npc) = world();
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(23, bandage());
        s.handle_bind_wound(client, &request(npc)).await;
        s.bind_wound_cancel(client);
        assert!(s.entity.clients[&client].combat.bindwound.is_none());
        let types = bind_types(&s, client);
        assert_eq!(&types[types.len() - 2..], &[7, 3]);
        // the target leaves the zone: "gone" (and no stale id is kept)
        let (mut s, client, npc) = world();
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(23, bandage());
        s.handle_bind_wound(client, &request(npc)).await;
        s.remove_entity(npc, None);
        assert_eq!(s.entity.clients[&client].combat.bindwound_target, Some(0));
        crate::timer::set_for_test(10_000 + 10_001);
        s.bind_wound_tick(client).await;
        assert!(bind_types(&s, client).contains(&5), "bindmob gone");
    }

    /// `GetSkill`: a worn skill modifier counts.
    #[test]
    fn a_mend_modifier_counts() {
        let (mut s, client, _npc) = world();
        s.entity.clients.get_mut(&client).unwrap().pp.skills[SKILL_MEND] = 2;
        crate::bonuses::wear_skill_mod(&mut s, client, SKILL_MEND, 10_000);
        s.handle_mend(client);
        assert!(told(&s, client, MEND_SUCCESS), "202 is over the sure value");
    }
}
