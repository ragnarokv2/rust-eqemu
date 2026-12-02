//! The spell effects that move their target: zone/spell_effects.cpp `SpellEffect::Gate`, `BindAffinity`,
//! `Teleport` / `Teleport2` / `GateCastersBindpoint`, `Succor` and `GateToHomeCity`, with zoning.cpp
//! `Mob::Gate`, `NPC::Gate`, `Client::GoToBind` and `Client::SetBindPoint` and zone.cpp
//! `Zone::IsSpecialBindLocation` - upstream 57a09d4.
//!
//! Not ported: the instance of a bind point (upstream keeps it for an instance that never expires;
//! here a bind in an instance is a bind in the plain zone), and the `SpellEffect::AntiGate` bonus is
//! read from the buffs as they are (any buff with the effect), not from `spellbonuses`.

use eq_rof2::ops::{OP_Action, OP_ClientUpdate, OP_Damage};
use eq_rof2::structs::emu::{Action_Struct, CombatDamage_Struct};

use crate::Server;
use crate::client::ZoneMode;
use crate::spell_data::SpellData;
use eq_rof2::pod;

pub(crate) const SE_BIND_AFFINITY: i32 = 25;
pub(crate) const SE_GATE: i32 = 26;
pub(crate) const SE_TELEPORT: i32 = 83;
pub(crate) const SE_SUCCOR: i32 = 88;
const SE_ANTI_GATE: i32 = 105;
pub(crate) const SE_TELEPORT2: i32 = 145;
pub(crate) const SE_GATE_CASTERS_BINDPOINT: i32 = 309;
pub(crate) const SE_GATE_TO_HOME_CITY: i32 = 322;

const CHAT_SPELLS: u32 = 264;
const CHAT_SPELL_FAILURE: u32 = 289;
/// "You cannot form an affinity with this area. Try a city."
const CANNOT_BIND: u32 = 105;
/// "Your gate is too unstable, and collapses."
const GATE_FAIL: u32 = 260;
/// "%1 Gates."
const GATES: u32 = 1031;
/// "The portal collapes before you can escape!"
const SUCCOR_FAIL: u32 = 5169;

/// The bind point of the home city (`GoToBind(4)`)
const HOME_BIND: usize = 4;

pub(crate) fn is_travel_effect(effect: i32) -> bool {
    matches!(
        effect,
        SE_BIND_AFFINITY
            | SE_GATE
            | SE_TELEPORT
            | SE_SUCCOR
            | SE_TELEPORT2
            | SE_GATE_CASTERS_BINDPOINT
            | SE_GATE_TO_HOME_CITY
    )
}

/// Zone::IsSpecialBindLocation: the spots outside a city where anybody may be bound.
pub(crate) fn is_special_bind_location(zone_id: u32, x: f32, y: f32) -> bool {
    let (a, b): ((f32, f32), (f32, f32)) = match zone_id {
        // northkarana
        13 => ((-234.0, -741.0), (-127.0, -525.0)),
        // oasis
        37 => ((90.0, 656.0), (-58.0, 471.0)),
        // fieldofbone
        78 => ((265.0, -2213.0), (-506.0, -1255.0)),
        // firiona
        84 => ((1065.0, -2609.0), (3511.0, -4534.0)),
        // frontiermtns
        92 => ((1554.0, -2106.0), (1206.0, -2333.0)),
        // overthere
        93 => ((3937.0, 3614.0), (2034.0, 2324.0)),
        // iceclad
        110 => ((3937.0, 3614.0), (510.0, 5365.0)),
        _ => return false,
    };
    (a.0.min(b.0)..=a.0.max(b.0)).contains(&x) && (a.1.min(b.1)..=a.1.max(b.1)).contains(&y)
}

impl Server {
    /// One travel effect of a spell that landed on `target`. `value` is the effect's value
    /// (`CalcSpellEffectValue`: the chance of a gate).
    pub(crate) async fn travel_effect(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        i: usize,
        value: i64,
    ) {
        let f = &spell.formula;
        match f.effect_id[i] {
            SE_GATE => {
                if self.has_buff_effect(target, SE_ANTI_GATE) {
                    return;
                }
                if self.roll(value.clamp(0, 100) as i32) {
                    // `Gate(limit - 1)` takes a uint8: no limit is bind 255, which GoToBind reads as 0
                    self.gate(
                        target,
                        usize::try_from(spell.limit_value[i] - 1).unwrap_or(0),
                    );
                } else if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message_string(CHAT_SPELL_FAILURE, GATE_FAIL);
                }
            }
            SE_BIND_AFFINITY => {
                self.bind_affinity(caster, target, spell.id, f.base_value[i] - 1)
                    .await
            }
            SE_GATE_TO_HOME_CITY => self.go_to_bind_number(target, HOME_BIND),
            SE_SUCCOR => self.succor(target, spell),
            SE_TELEPORT | SE_TELEPORT2 | SE_GATE_CASTERS_BINDPOINT => {
                self.teleport_effect(caster, target, spell, i)
            }
            _ => {}
        }
    }

    /// The place a teleport or an evacuation names: `None` is this zone ("same"), else the zone id.
    fn spell_destination(&self, spell: &SpellData) -> (Option<u32>, [f32; 4]) {
        let b = &spell.formula.base_value;
        let to = [b[1] as f32, b[0] as f32, b[2] as f32, b[3] as f32];
        let zone =
            (spell.teleport_zone != "same").then(|| self.store.zone_id(&spell.teleport_zone));
        (zone, to)
    }

    /// "if(IsNPC() && target_zone != zone->GetShortName())": an NPC sent to another zone is gone,
    /// unless a client owns it (then nothing happens). True when the effect is over for this target.
    /// Upstream compares the two name pointers, so every named zone is another zone, this one too.
    fn npc_sent_away(&mut self, target: u16, zone: Option<u32>) -> bool {
        if zone.is_none() || !self.entity.npcs.contains_key(&target) {
            return false;
        }
        let owned_by_client = self.entity.npcs[&target]
            .pet
            .as_ref()
            .is_some_and(|p| self.entity.clients.contains_key(&p.owner));
        if !owned_by_client && let Some(n) = self.entity.npcs.get_mut(&target) {
            n.p_depop = true;
        }
        true
    }

    /// SpellEffect::Teleport, Teleport2 and GateCastersBindpoint.
    fn teleport_effect(&mut self, caster: u16, target: u16, spell: &SpellData, i: usize) {
        let (zone, to) = self.spell_destination(spell);
        if self.npc_sent_away(target, zone) {
            return;
        }
        let is_client = self.entity.clients.contains_key(&target);
        // Teleport Bind: to the caster's bind point
        if spell.formula.effect_id[i] == SE_GATE_CASTERS_BINDPOINT
            && let Some(c) = self.entity.clients.get(&caster)
        {
            let index = usize::try_from(spell.formula.base_value[i] - 1)
                .ok()
                .filter(|&n| n <= 4)
                .unwrap_or(0);
            let b = c.pp.binds[index];
            if is_client {
                self.move_pc(target, b.zone_id, 0, [b.x, b.y, b.z, b.heading]);
            }
            return;
        }
        if is_client {
            let (here, instance) = self
                .zone
                .as_ref()
                .map_or((0, 0), |z| (z.zone_id, z.instance_id));
            match zone {
                None => self.move_pc(target, here, instance, to),
                Some(zone) => self.move_pc(target, zone, 0, to),
            }
        } else if zone.is_none() {
            self.gm_move_npc_to(target, to);
        }
    }

    /// SpellEffect::Succor: the evacuations. In the same zone the client goes to the safe point.
    fn succor(&mut self, target: u16, spell: &SpellData) {
        let (zone, to) = self.spell_destination(spell);
        if self.npc_sent_away(target, zone) || !self.entity.clients.contains_key(&target) {
            return;
        }
        if self.roll(self.rules.i("Spells:SuccorFailChance")) {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message_string(CHAT_SPELL_FAILURE, SUCCOR_FAIL);
            }
            return;
        }
        match zone {
            None => {
                if self.rules.b("Spells:EvacClearCharmPet")
                    && let Some(pet) = self.pet_of(target)
                    && self.is_charmed(pet)
                {
                    self.fade_charm(pet);
                }
                let (here, instance) = self
                    .zone
                    .as_ref()
                    .map_or((0, 0), |z| (z.zone_id, z.instance_id));
                self.move_pc_mode(target, here, instance, to, ZoneMode::EvacToSafeCoords);
                if self.rules.b("Spells:EvacClearAggroInSameZone") {
                    self.remove_from_hate_lists(target);
                }
            }
            Some(zone) => self.move_pc(target, zone, 0, to),
        }
    }

    /// Mob::Gate: a client goes to its bind point; an NPC to where it spawned ("%1 Gates."), and one
    /// that is low on health is healed (`NPC:NPCHealOnGate`).
    pub(crate) fn gate(&mut self, id: u16, bind: usize) {
        if self.entity.clients.contains_key(&id) {
            self.go_to_bind_number(id, bind);
            return;
        }
        let Some(from) = self.combat_body(id) else {
            return;
        };
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let home = n.spawn_point;
        let name = self.clean_name(id);
        let range = self.rules.i("Range:SpellMessages") as f32;
        self.message_close_string(from, range, CHAT_SPELLS, GATES, &[&name]);
        self.gm_move_npc_to(id, home);
        let (heal, at) = (
            self.rules.b("NPC:NPCHealOnGate"),
            self.rules.r("NPC:NPCHealOnGateAmount"),
        );
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let ratio = n.current_hp as f32 * 100.0 / n.max_hp.max(1) as f32;
        if heal && ratio <= at {
            n.current_hp = (n.max_hp as f32 * (at / 100.0)) as i64;
            let packet = crate::combat::mob_health(id, n.current_hp, n.max_hp);
            self.queue_mob_health(id, &packet);
        }
    }

    /// Client::GoToBind(bind_number): bind 0 as a gate (the zone change picks the bind point), the
    /// others to their own place.
    pub(crate) fn go_to_bind_number(&mut self, id: u16, bind: usize) {
        if bind == 0 || bind > 4 {
            self.go_to_bind(id);
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let b = c.pp.binds[bind];
        self.move_pc(id, b.zone_id, b.instance_id, [b.x, b.y, b.z, b.heading]);
    }

    /// Mob::GMMove for an NPC: there at once, and everybody is told.
    fn gm_move_npc_to(&mut self, id: u16, to: [f32; 4]) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        n.position = to;
        crate::movement::teleport(n, to[0], to[1], to[2], to[3]);
        let p = crate::zone_npcs::npc_position_update(n);
        self.entity
            .queue_clients(None, false, OP_ClientUpdate, crate::pod::bytes(&p));
    }

    /// SpellEffect::BindAffinity: a client is bound where it stands. A GM (or anybody with
    /// `Character:BindAnywhere`) anywhere; otherwise the zone must allow binding, and outside a city
    /// only the caster itself, or anybody at one of the special bind spots.
    async fn bind_affinity(&mut self, caster: u16, target: u16, spell_id: u16, bind: i32) {
        let Some(z) = self.zone.as_ref() else {
            return;
        };
        let (zone_id, can_bind, is_city) = (z.zone_id, z.can_bind, z.is_city);
        let anywhere = self.rules.b("Character:BindAnywhere");
        let Some(c) = self.entity.clients.get_mut(&target) else {
            return;
        };
        let gm = c.pp.gm != 0;
        if gm {
            c.message(0, "Your GM flag allows you to bind anywhere.");
        } else if !anywhere {
            let here = c.position;
            let allowed = can_bind
                && (is_city
                    || caster == target
                    || is_special_bind_location(zone_id, here[0], here[1]));
            if !allowed {
                c.message_string(CHAT_SPELL_FAILURE, CANNOT_BIND);
                return;
            }
        }
        // the bind flash: an action and an empty damage packet to the target and its caster
        let action = Action_Struct {
            target,
            source: caster,
            level: 65,
            instrument_mod: 10,
            hit_heading: c.position[3],
            r#type: 231,
            spell: spell_id,
            effect_flag: 4,
            ..pod::zeroed()
        };
        let damage = CombatDamage_Struct {
            target,
            source: caster,
            r#type: 231,
            spellid: spell_id,
            hit_heading: c.position[3],
            ..pod::zeroed()
        };
        // Client::SetBindPoint(bind): here, in the plain zone
        let n = usize::try_from(bind).ok().filter(|&n| n < 4).unwrap_or(0);
        let here = c.position;
        let b = &mut c.pp.binds[n];
        b.zone_id = zone_id;
        b.instance_id = 0;
        [b.x, b.y, b.z, b.heading] = here;
        for id in [target, caster] {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.queue(OP_Action, pod::bytes(&action).to_vec());
                c.queue(OP_Damage, pod::bytes(&damage).to_vec());
            }
            if caster == target {
                break;
            }
        }
        // "Save()"
        self.client_save(target, 0).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_rof2::ops::{OP_FormattedMessage, OP_RequestClientZoneChange, OP_SimpleMessage};

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn spell(id: u16, effect: i32, base: i32) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.formula.effect_id = [254; 12];
        s.formula.effect_id[0] = effect;
        s.formula.formula[0] = 100;
        s.formula.base_value[0] = base;
        s.formula.target_type = 5;
        s.formula.detrimental = false;
        s
    }

    fn client(s: &mut Server, name: &[u8], at: [f32; 4]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 2;
        c.level = 30;
        c.name = name.to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 100;
        c.position = at;
        c.pp.binds[0].zone_id = 2;
        (c.pp.binds[0].x, c.pp.binds[0].y, c.pp.binds[0].z) = (10.0, 20.0, 30.0);
        s.entity.add_client(c)
    }

    fn npc(s: &mut Server, at: [f32; 4]) -> u16 {
        s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            at,
            None,
        ))
    }

    fn world() -> (Server, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let id = client(&mut s, b"Cleric", [1.0, 2.0, 3.0, 64.0]);
        (s, id)
    }

    async fn cast(s: &mut Server, caster: u16, target: u16, spell: &SpellData) {
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, target, &mob, spell).await;
    }

    /// The eqstr ids the client was sent since the last look.
    fn lines(s: &mut Server, id: u16) -> Vec<u32> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .iter()
            .filter_map(|(op, b)| {
                let at = if *op == OP_SimpleMessage {
                    0
                } else if *op == OP_FormattedMessage {
                    4
                } else {
                    return None;
                };
                Some(u32::from_le_bytes(b[at..at + 4].try_into().unwrap()))
            })
            .collect()
    }

    /// The zone change the client was asked for since the last look: zone, x, y, z.
    fn asked(s: &mut Server, id: u16) -> Option<(u16, [f32; 3])> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let found = c
            .outbox
            .iter()
            .find(|(op, _)| *op == OP_RequestClientZoneChange)
            .map(|(_, b)| {
                let f = |at: usize| f32::from_le_bytes(b[at..at + 4].try_into().unwrap());
                (u16::from_le_bytes([b[0], b[1]]), [f(8), f(4), f(12)])
            });
        c.outbox.clear();
        found
    }

    #[tokio::test]
    async fn a_gate_takes_the_client_to_its_bind_point_or_collapses() {
        let (mut s, id) = world();
        cast(&mut s, id, id, &spell(36, SE_GATE, 100)).await;
        assert_eq!(s.entity.clients[&id].zone_mode, ZoneMode::GateToBindPoint);
        assert_eq!(asked(&mut s, id), Some((2, [10.0, 20.0, 30.0])));

        // no chance: "Your gate is too unstable, and collapses."
        cast(&mut s, id, id, &spell(36, SE_GATE, 0)).await;
        assert_eq!(lines(&mut s, id), [GATE_FAIL]);
        assert_eq!(asked(&mut s, id), None);

        // a second bind point by the limit value
        let b = &mut s.entity.clients.get_mut(&id).unwrap().pp.binds[2];
        (b.zone_id, b.x, b.y, b.z) = (2, 7.0, 8.0, 9.0);
        let mut second = spell(36, SE_GATE, 100);
        second.limit_value[0] = 3;
        cast(&mut s, id, id, &second).await;
        assert_eq!(asked(&mut s, id), Some((2, [7.0, 8.0, 9.0])));
    }

    #[tokio::test]
    async fn an_anchored_client_does_not_gate() {
        let (mut s, id) = world();
        let mut anchor = spell(1100, SE_ANTI_GATE, 1);
        anchor.formula.buff_duration_formula = 3;
        anchor.formula.buff_duration = 10;
        s.spells.insert_for_test(anchor.clone());
        cast(&mut s, id, id, &anchor).await;
        assert!(s.has_buff_effect(id, SE_ANTI_GATE));
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        cast(&mut s, id, id, &spell(36, SE_GATE, 100)).await;
        assert_eq!(asked(&mut s, id), None);
    }

    #[tokio::test]
    async fn an_npc_gates_home_and_is_healed() {
        let (mut s, id) = world();
        let n = npc(&mut s, [5.0, 6.0, 7.0, 8.0]);
        {
            let n = s.entity.npcs.get_mut(&n).unwrap();
            n.position = [30.0, 30.0, 0.0, 0.0];
            n.current_hp = 10;
        }
        let mob = s.spell_mob(n).unwrap();
        s.land_spell(n, n, &mob, &spell(36, SE_GATE, 100)).await;
        let npc = &s.entity.npcs[&n];
        assert_eq!(npc.position, [5.0, 6.0, 7.0, 8.0]);
        assert_eq!(npc.current_hp, 25, "NPC:NPCHealOnGateAmount");
        assert_eq!(lines(&mut s, id), [GATES]);

        // a healthy one keeps its health
        s.entity.npcs.get_mut(&n).unwrap().current_hp = 80;
        s.land_spell(n, n, &mob, &spell(36, SE_GATE, 100)).await;
        assert_eq!(s.entity.npcs[&n].current_hp, 80);
    }

    #[tokio::test]
    async fn binding_needs_a_city_or_the_caster_s_own_hand() {
        let (mut s, id) = world();
        let other = client(&mut s, b"Friend", [40.0, 50.0, 60.0, 0.0]);
        let bind = spell(35, SE_BIND_AFFINITY, 1);

        // a zone that allows no binding
        s.zone.as_mut().unwrap().can_bind = false;
        cast(&mut s, id, id, &bind).await;
        assert_eq!(lines(&mut s, id), [CANNOT_BIND]);
        assert_eq!({ s.entity.clients[&id].pp.binds[0].x }, 10.0);

        // outside a city: yourself, nobody else
        s.zone.as_mut().unwrap().can_bind = true;
        s.zone.as_mut().unwrap().is_city = false;
        cast(&mut s, id, other, &bind).await;
        assert_eq!(lines(&mut s, other), [CANNOT_BIND]);
        assert_eq!({ s.entity.clients[&other].pp.binds[0].x }, 10.0);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        cast(&mut s, id, id, &bind).await;
        let c = &s.entity.clients[&id];
        let b = c.pp.binds[0];
        assert_eq!(
            (b.zone_id, b.x, b.y, b.z, b.heading),
            (2, 1.0, 2.0, 3.0, 64.0)
        );
        let ops: Vec<_> = c.outbox.iter().map(|(op, _)| *op).collect();
        assert!(
            ops.contains(&OP_Action) && ops.contains(&OP_Damage),
            "the bind flash"
        );

        // in a city anybody binds anybody, and the caster sees it too
        s.zone.as_mut().unwrap().is_city = true;
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        cast(&mut s, id, other, &bind).await;
        let b = s.entity.clients[&other].pp.binds[0];
        assert_eq!((b.x, b.y, b.z), (40.0, 50.0, 60.0));
        assert!(
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, b)| *op == OP_Damage && b[..2] == other.to_le_bytes())
        );

        // a GM binds anywhere
        s.zone.as_mut().unwrap().can_bind = false;
        s.entity.clients.get_mut(&other).unwrap().pp.gm = 1;
        s.entity.clients.get_mut(&other).unwrap().position = [70.0, 80.0, 90.0, 0.0];
        cast(&mut s, id, other, &bind).await;
        assert_eq!({ s.entity.clients[&other].pp.binds[0].x }, 70.0);
    }

    #[test]
    fn the_special_bind_spots() {
        assert!(is_special_bind_location(13, -200.0, -600.0));
        assert!(!is_special_bind_location(13, -100.0, -600.0));
        assert!(
            is_special_bind_location(37, 0.0, 500.0),
            "corners in any order"
        );
        assert!(!is_special_bind_location(2, 0.0, 0.0));
    }

    #[tokio::test]
    async fn a_teleport_moves_clients_and_the_npcs_of_this_zone() {
        let (mut s, id) = world();
        let mut port = spell(1338, SE_TELEPORT, 200);
        port.formula.base_value[1] = 100;
        port.formula.base_value[2] = 300;
        port.formula.base_value[3] = 16;
        port.teleport_zone = "same".into();
        cast(&mut s, id, id, &port).await;
        assert_eq!(s.entity.clients[&id].zone_mode, ZoneMode::ZoneSolicited);
        assert_eq!(asked(&mut s, id), Some((2, [100.0, 200.0, 300.0])));

        // an NPC of this zone is moved
        let n = npc(&mut s, [5.0, 6.0, 7.0, 8.0]);
        cast(&mut s, id, n, &port).await;
        assert_eq!(s.entity.npcs[&n].position, [100.0, 200.0, 300.0, 16.0]);

        // to another zone: the client is sent there, an NPC is gone, a client's pet stays
        port.teleport_zone = "qeynos2".into();
        cast(&mut s, id, id, &port).await;
        assert_eq!(asked(&mut s, id), Some((2, [100.0, 200.0, 300.0])));
        let pet = npc(&mut s, [1.0, 1.0, 1.0, 0.0]);
        s.entity.npcs.get_mut(&pet).unwrap().pet = Some(crate::pets::PetState::new(
            id,
            b"Cleric".to_vec(),
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
        cast(&mut s, id, pet, &port).await;
        cast(&mut s, id, n, &port).await;
        assert!(s.entity.npcs[&n].p_depop);
        let p = &s.entity.npcs[&pet];
        assert!(!p.p_depop && p.position == [1.0, 1.0, 1.0, 0.0]);
    }

    #[tokio::test]
    async fn teleport_bind_uses_the_caster_s_bind_point() {
        let (mut s, id) = world();
        let other = client(&mut s, b"Friend", [0.0; 4]);
        let b = &mut s.entity.clients.get_mut(&id).unwrap().pp.binds[0];
        (b.zone_id, b.x, b.y, b.z) = (2, 11.0, 12.0, 13.0);
        let mut port = spell(1400, SE_GATE_CASTERS_BINDPOINT, 1);
        port.teleport_zone = "same".into();
        cast(&mut s, id, other, &port).await;
        assert_eq!(asked(&mut s, other), Some((2, [11.0, 12.0, 13.0])));
    }

    #[tokio::test]
    async fn an_evacuation_goes_to_the_safe_point_unless_the_portal_collapses() {
        let (mut s, id) = world();
        let n = npc(&mut s, [5.0, 6.0, 7.0, 8.0]);
        s.entity
            .npcs
            .get_mut(&n)
            .unwrap()
            .combat
            .hate
            .add(id, 50, 0);
        s.rules.set("Spells:SuccorFailChance", "0");
        let mut evac = spell(1567, SE_SUCCOR, 0);
        evac.teleport_zone = "same".into();
        cast(&mut s, id, id, &evac).await;
        assert_eq!(s.entity.clients[&id].zone_mode, ZoneMode::EvacToSafeCoords);
        assert!(asked(&mut s, id).is_some());
        assert!(
            s.entity.npcs[&n].combat.hate.contains(id),
            "aggro stays by default"
        );

        s.rules.set("Spells:EvacClearAggroInSameZone", "true");
        cast(&mut s, id, id, &evac).await;
        assert!(!s.entity.npcs[&n].combat.hate.contains(id));

        s.rules.set("Spells:SuccorFailChance", "100");
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        cast(&mut s, id, id, &evac).await;
        assert_eq!(lines(&mut s, id), [SUCCOR_FAIL]);
        assert_eq!(asked(&mut s, id), None);
    }

    #[tokio::test]
    async fn the_home_city_gate() {
        let (mut s, id) = world();
        let b = &mut s.entity.clients.get_mut(&id).unwrap().pp.binds[4];
        (b.zone_id, b.x, b.y, b.z) = (2, 21.0, 22.0, 23.0);
        cast(&mut s, id, id, &spell(5824, SE_GATE_TO_HOME_CITY, 0)).await;
        assert_eq!(asked(&mut s, id), Some((2, [21.0, 22.0, 23.0])));
    }
}
